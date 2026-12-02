use aes::cipher::{BlockDecryptMut, KeyIvInit, block_padding::Pkcs7};
use anyhow::{Context, Result, ensure};
use md5::{Digest, Md5};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
    process::Command,
};
use tempfile::NamedTempFile;

use crate::wxgf;

pub fn read_key(file: &Path, wxid: Option<String>, root: &Path) -> Result<[u8; 16]> {
    let seed = if file == Path::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text)?;
        text
    } else {
        fs::read_to_string(file).context("无法读取 seed 文件")?
    };
    let seed: u32 = seed.trim().parse().context("seed 应为十进制无符号整数")?;
    let wxid = wxid
        .or_else(|| {
            let account = root
                .ancestors()
                .find_map(|p| p.file_name()?.to_str()?.strip_prefix("wxid_"))?;
            let base = account
                .rsplit_once('_')
                .filter(|(_, s)| s.len() == 4 && s.bytes().all(|c| c.is_ascii_hexdigit()))
                .map_or(account, |(base, _)| base);
            Some(format!("wxid_{base}"))
        })
        .context("无法从路径确定微信账号，请传入 --wxid")?;
    Ok(Md5::digest(format!("{seed}{wxid}EMOTICON")).into())
}

pub fn decrypt(bytes: &[u8], key: &[u8; 16]) -> Result<Vec<u8>> {
    cbc::Decryptor::<aes::Aes128>::new(key.into(), key.into())
        .decrypt_padded_vec_mut::<Pkcs7>(bytes)
        .map_err(|_| anyhow::anyhow!("解密失败，请核对 seed、wxid 和文件完整性"))
}

pub fn convert(bytes: &[u8], ffmpeg: &Path) -> Result<(Vec<u8>, &'static str)> {
    let sticker = wxgf::unpack(bytes)?;
    let mut input = NamedTempFile::new()?;
    input.write_all(&sticker.video)?;
    let invoke = |args: &[&str]| -> Result<Vec<u8>> {
        let out = Command::new(ffmpeg)
            .args([
                "-nostdin", "-v", "error", "-xerror", "-threads", "2", "-f", "hevc", "-i",
            ])
            .arg(input.path())
            .args(["-progress", "pipe:2"])
            .args(["-filter_threads", "1", "-threads", "1"])
            .args(args)
            .output()
            .with_context(|| {
                format!(
                    "无法运行 {}，请安装 FFmpeg 或指定 --ffmpeg",
                    ffmpeg.display()
                )
            })?;
        ensure!(
            out.status.success(),
            "FFmpeg 解码失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
        let report = std::str::from_utf8(&out.stderr)?;
        let frames = report
            .lines()
            .filter_map(|line| line.strip_prefix("frame="))
            .next_back()
            .context("FFmpeg 缺少解码帧数")?
            .trim()
            .parse::<usize>()?;
        ensure!(
            frames == sticker.frames,
            "FFmpeg 解码了 {frames} 帧，wxgf 声明 {} 帧",
            sticker.frames
        );
        Ok(out.stdout)
    };
    let crop = format!("crop={}:{}:0:0:exact=1", sticker.width, sticker.height);
    if sticker.frames == 1 {
        let png = invoke(&[
            "-vf",
            &crop,
            "-frames:v",
            "2",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "-",
        ])?;
        ensure!(
            png.starts_with(b"\x89PNG\r\n\x1a\n"),
            "wxgf 没有可解码的图像帧"
        );
        Ok((png, "png"))
    } else {
        let filter = format!("{crop},split[a][b];[a]palettegen[p];[b][p]paletteuse");
        let mut gif = invoke(&[
            "-vf",
            &filter,
            "-fps_mode",
            "passthrough",
            "-loop",
            "0",
            "-f",
            "gif",
            "-",
        ])?;
        wxgf::set_gif_delays(&mut gif, &sticker.timing, sticker.frames)?;
        Ok((gif, "gif"))
    }
}
