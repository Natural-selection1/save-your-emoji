# save-your-emoji

把 Windows QQNT 和微信的本地收藏和商城表情包导出为普通图片。可以在 WSL 中直接读取挂载的 Windows 数据盘。输入是一个账号目录，输出是一个单独的图片目录。

## 构建

```sh
cargo build --release --locked
./target/release/save-your-emoji --help
```

在 Ubuntu/WSL 上构建数据库功能需要 C 编译器和 OpenSSL 开发库（`build-essential`、`libssl-dev`）。SQLCipher 随 Rust 依赖一起编译。

转换微信的 `wxgf` 需要带 HEVC 解码、PNG/GIF 编码和调色板滤镜的 FFmpeg（Ubuntu 可安装 `ffmpeg` 软件包）。默认从 PATH 查找，也可以用 `--ffmpeg /path/to/ffmpeg` 指定。QQ 和原生图片导出只需要 CLI。

## QQ 收藏

```sh
./target/release/save-your-emoji qq \
  '/mnt/d/你的文档/Tencent Files/QQ号' ~/Pictures/emoji/qq
```

程序读取账号下的 `nt_qq/nt_data/Emoji/personal_emoji/Ori`，也可以直接传这个 `Ori` 目录。根据文件内容识别 GIF、PNG、JPEG 和 WebP，原样复制字节并使用对应扩展名。这样即使 QQ 把动图命名为 `.jpg`，导出的 GIF 也保留原来的帧和延时。

## 微信收藏

```sh
./target/release/save-your-emoji wechat \
  '/mnt/d/你的文档/xwechat_files/wxid_example_abcd' ~/Pictures/emoji/wechat \
  --seed-file ~/wechat-seed.txt
```

已在 Windows 微信 4.2.1.11 的数据上验证。输入也可以是账号下的 `business/emoticon/Persist`。seed 文件只包含该账号已有的十进制表情 seed，传 `--seed-file -` 可从标准输入读取。程序从账号目录名推断 wxid；备份改名后，可以传 `--wxid wxid_example`。使用加密收藏需要事先取得对应 seed。

如果已有旧工具解密出的 `favorite` 目录，可以直接转换：

```sh
./target/release/save-your-emoji wechat --decrypted \
  '/mnt/c/Users/你的用户名/MOSSHome/wxemo_out/favorite' ~/Pictures/emoji/wechat
```

原生图片保留原始字节。`wxgf` 按容器画布尺寸导出，单帧为 PNG，多帧为循环 GIF。动图按容器记录的每帧延时播放。当前转换读取 HEVC 颜色数据，独立透明度数据尚未还原，带透明背景的表情可能出现底色。

## 商城表情包

在现有命令上加 `--store` 即可按包导出。输出目录可在两个平台间共用。

```sh
./target/release/save-your-emoji wechat --store \
  '/mnt/d/你的文档/xwechat_files/wxid_example_abcd' ~/Pictures/emoji/store \
  --seed-file ~/wechat-seed.txt

./target/release/save-your-emoji qq --store \
  '/mnt/d/你的文档/Tencent Files/QQ号' ~/Pictures/emoji/store
```

**微信**读取账号下的 `business/emoticon/PersistStore`，也接受该目录本身。每个容器导出到 `wechat-容器ID/`，按容器内的顺序生成 `001.gif`、`002.gif` 等。程序按 GIF、PNG、JPEG 或 WebP 的结构拆分，保留原始图片字节和重复出现的成员。整个容器结构通过验证后才开始写入。已解密的容器目录可配合 `--decrypted` 使用。

如已有解密的 SQLite 版 `emoticon.db`，可附加 `--store-db /path/to/emoticon.db`。能用原图 MD5 唯一匹配到索引的成员使用数据库排序、容器序号和表情标题命名，包目录也会附上可用的包名。缺少索引时仍可导出所有已缓存的图片。[微信商城容器与索引格式参考](https://github.com/Zoeicx/Wechat-Emoticon-Parser/blob/v4.0-plus/README_CN.md)

**QQNT**读取 `nt_qq/nt_data/Emoji/marketface`，也接受从另一台电脑复制的 `marketface` 目录，请保留下面的包 ID 子目录。程序跳过 `_aio` 缩略图，识别明文图片和已知的 QQNT 分段混淆格式。可识别的本地 `json/包ID*.jtmp` 或 `.json` 索引提供包名、表情名称和顺序。缺少索引时按包 ID 分目录，以本地资源标识和内容哈希命名。该模式只处理已有原图，空缓存会给出提示。已用构造样本验证 QQNT 解码，本机仍缺少真实的 QQ 商城缓存样本。[QQNT 商城缓存格式](https://clonewith.github.io/blog/2025/qqnt-市场表情包的存储与解码/) · [QQNT 本地索引格式](https://github.com/xyBakaQAQ/QQStickerDL)

## 微信表情数据库

如果只想保存图片，使用上面的商城导出命令即可。要恢复微信显示的包名、标题和排序，可提供已解密的 SQLite 库，或者用对应的数据库原始密钥打开加密库。前面用来读取图片的十进制 seed 只适用于图片。

已有数据库密钥时，可以在导出表情时直接读取加密索引：

```sh
./target/release/save-your-emoji wechat --store '/mnt/d/你的文档/xwechat_files/wxid_example_abcd' \
  ~/Pictures/emoji/store --seed-file ~/wechat-seed.txt --db-key-file ~/emoticon-db-key.txt
```

程序会在账号目录的 `db_storage/emoticon/emoticon.db` 查找索引。要使用单独备份的数据库，加上 `--store-db /path/to/emoticon.db` 即可。密钥文件接受 64 个十六进制字符的原始数据库密钥，也支持附带 32 个十六进制盐值的形式及 SQLCipher 的 `x'…'` 包装。微信客户端不会常规生成这个文件。

如果需要独立的明文 SQLite 副本：

```sh
./target/release/save-your-emoji wechat-db '/path/to/emoticon.db' './emoticon-plain.db' \
  --db-key-file ~/emoticon-db-key.txt
```

`wechat-db` 只读打开源库，在同一事务中导出已提交的数据，校验成功后写入新的输出文件。处理备份时，若备份包含 WAL，请保留同一快照的 `emoticon.db-wal` 和相关侧文件。已用 SQLCipher 4 测试库验证密钥、WAL、表情命名及明文导出，Windows 微信 4.2.1.11 的真实数据库尚缺少密钥验证。[SQLCipher 密钥格式与导出文档](https://www.zetetic.net/sqlcipher/sqlcipher-api/)

## 输出与重试

收藏模式下，每张图片使用导出内容的 SHA-256 命名。两个账号或平台可以共用一个输出目录。字节相同的图片只保存一份，已有的同名文件会校验内容。请把输出目录放在输入目录之外。

每次运行会报告新增、已存在和失败的数量。单个文件有问题时，程序打印路径和原因并继续处理其他文件。有任何失败时，进程退出码为 1。重跑时会重新读取输入并转换 `wxgf`，相同结果会跳过写入。

```sh
cargo test --locked
```
