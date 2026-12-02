mod export;
mod store;
mod wechat;
mod wxgf;

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};
use walkdir::WalkDir;

#[derive(Parser)]
#[command(
    version,
    about = "将 Windows QQNT 与微信的本地收藏和商城表情导出为图片"
)]
struct Cli {
    #[command(subcommand)]
    source: Source,
}

#[derive(Args)]
struct Paths {
    /// 账号目录，或当前模式对应的缓存目录
    input: PathBuf,
    /// 图片输出目录
    output: PathBuf,
}

#[derive(Subcommand)]
enum Source {
    /// 将加密的微信 emoticon.db 导出为普通 SQLite 文件
    WechatDb {
        /// 加密的 emoticon.db
        input: PathBuf,
        /// 新的明文 SQLite 文件
        output: PathBuf,
        /// 数据库原始密钥文件
        #[arg(long)]
        db_key_file: PathBuf,
    },
    /// 导出 QQNT 收藏表情或商城表情包
    Qq {
        #[command(flatten)]
        paths: Paths,
        /// 按包导出 marketface 中已缓存的商城表情
        #[arg(long)]
        store: bool,
    },
    /// 导出微信收藏表情或商城表情包
    Wechat {
        #[command(flatten)]
        paths: Paths,
        /// 按包导出 PersistStore 商城表情容器
        #[arg(long)]
        store: bool,
        /// 微信 emoticon.db，用于恢复商城表情标题及排序
        #[arg(long, requires = "store")]
        store_db: Option<PathBuf>,
        /// 加密 emoticon.db 的数据库密钥文件；账号目录下可自动定位数据库
        #[arg(long, requires = "store")]
        db_key_file: Option<PathBuf>,
        /// 十进制 seed 文件，用 - 从标准输入读取
        #[arg(
            long,
            required_unless_present = "decrypted",
            conflicts_with = "decrypted"
        )]
        seed_file: Option<PathBuf>,
        /// 微信账号的 wxid（默认从账号目录名推断）
        #[arg(long, requires = "seed_file")]
        wxid: Option<String>,
        /// 输入是此前已经解密的表情
        #[arg(long)]
        decrypted: bool,
        /// FFmpeg 可执行文件
        #[arg(long, default_value = "ffmpeg")]
        ffmpeg: PathBuf,
    },
}

fn collection(input: &Path, suffix: &Path) -> Result<PathBuf> {
    let input = input.canonicalize().context("找不到输入目录")?;
    let root = if input.ends_with(suffix.file_name().unwrap()) {
        input
    } else {
        input.join(suffix)
    };
    ensure!(root.is_dir(), "找不到表情缓存目录 {}", root.display());
    Ok(root.canonicalize()?)
}

// Resolve existing ancestors before creating anything, including symlinked parents.
fn output_path(path: &Path) -> Result<PathBuf> {
    match path.canonicalize() {
        Ok(existing) => Ok(existing),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let name = path.file_name().context("输出路径无效")?;
            Ok(output_path(path.parent().context("找不到输出目录的父目录")?)?.join(name))
        }
        Err(e) => Err(e.into()),
    }
}

fn run() -> Result<bool> {
    let (paths, root, key, ffmpeg, mode) = match Cli::parse().source {
        Source::WechatDb {
            input,
            output,
            db_key_file,
        } => {
            store::database::decrypt(&input, &output, &db_key_file)?;
            println!("明文数据库已保存到 {}", output.display());
            return Ok(true);
        }
        Source::Qq { paths, store } => {
            let root = collection(
                &paths.input,
                Path::new(if store {
                    "nt_qq/nt_data/Emoji/marketface"
                } else {
                    "nt_qq/nt_data/Emoji/personal_emoji/Ori"
                }),
            )?;
            let mode = if store {
                Some(store::Source::Qq(store::QqCatalog::load(&root)?))
            } else {
                None
            };
            (paths, root, None, None, mode)
        }
        Source::Wechat {
            paths,
            seed_file,
            store,
            store_db,
            db_key_file,
            wxid,
            decrypted,
            ffmpeg,
        } => {
            let root = if decrypted {
                paths.input.canonicalize().context("找不到已解密目录")?
            } else {
                collection(
                    &paths.input,
                    Path::new(if store {
                        "business/emoticon/PersistStore"
                    } else {
                        "business/emoticon/Persist"
                    }),
                )?
            };
            let key = seed_file
                .map(|file| wechat::read_key(&file, wxid, &root))
                .transpose()?;
            let store_db = match (store_db, db_key_file.as_ref()) {
                (None, Some(_)) => {
                    ensure!(
                        root.ends_with("business/emoticon/PersistStore"),
                        "请用 --store-db 指定加密的 emoticon.db 路径"
                    );
                    let account = root.ancestors().nth(3).context("找不到账号目录")?;
                    Some(account.join("db_storage/emoticon/emoticon.db"))
                }
                (path, _) => path,
            };
            let mode = if store {
                Some(store::Source::Wechat(
                    store_db
                        .as_deref()
                        .map(|p| store::Catalog::open(p, db_key_file.as_deref()))
                        .transpose()?,
                ))
            } else {
                None
            };
            (paths, root, key, Some(ffmpeg), mode)
        }
    };
    ensure!(root.is_dir(), "输入必须是目录");
    let source = paths.input.canonicalize()?;
    let output = output_path(&std::path::absolute(&paths.output)?)?;
    ensure!(
        !output.starts_with(&source) && !output.starts_with(&root),
        "请将输出目录放在输入目录之外"
    );
    fs::create_dir_all(&output).with_context(|| format!("无法创建 {}", output.display()))?;
    let mut totals = export::Totals::default();
    for entry in WalkDir::new(&root).follow_links(false) {
        let result = entry.map_err(anyhow::Error::from).and_then(|entry| {
            if !entry.file_type().is_file() {
                return Ok(());
            }
            let path = entry.path();
            match &mode {
                Some(source) => source.export(&root, path, &output, key.as_ref(), &mut totals),
                None => export::one(path, &output, key.as_ref(), ffmpeg.as_deref())
                    .map(|saved| totals.record(saved)),
            }
            .with_context(|| path.display().to_string())
        });
        if let Err(err) = result {
            totals.failed += 1;
            eprintln!("{err:#}");
        }
    }
    if mode.is_some() && totals.saved + totals.skipped + totals.failed == 0 {
        eprintln!("没有找到已缓存的商城表情原图：{}", root.display());
    }
    println!(
        "已导出 {}，已有相同图片 {}，失败 {}。目录 {}",
        totals.saved,
        totals.skipped,
        totals.failed,
        output.display()
    );
    Ok(totals.failed == 0)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(err) => {
            eprintln!("{err:#}");
            ExitCode::FAILURE
        }
    }
}
