use anyhow::{Context, Result, bail, ensure};
use image::ImageFormat;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

use crate::wechat;

pub fn native_extension(bytes: &[u8]) -> Result<&'static str> {
    let format = image::guess_format(bytes).context("无法识别图片格式")?;
    let ext = match format {
        ImageFormat::Gif => "gif",
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::WebP => "webp",
        _ => bail!("暂不支持 {format:?}"),
    };
    // Validate before publishing; copy the original bytes including timing and metadata.
    if format == ImageFormat::Gif {
        let mut options = gif::DecodeOptions::new();
        // Some QQ GIFs have noncanonical LZW streams accepted by normal viewers.
        // Check the frame envelopes without reinterpreting or rewriting their pixels.
        options.skip_frame_decoding(true);
        let mut decoder = options.read_info(bytes)?;
        ensure!(
            decoder.read_next_frame()?.is_some(),
            "GIF has no image frames"
        );
        while decoder.read_next_frame()?.is_some() {}
    } else {
        image::load_from_memory_with_format(bytes, format)?;
    }
    Ok(ext)
}

pub fn one(
    path: &Path,
    output: &Path,
    key: Option<&[u8; 16]>,
    ffmpeg: Option<&Path>,
) -> Result<bool> {
    let mut bytes = fs::read(path)?;
    if let Some(key) = key {
        bytes = wechat::decrypt(&bytes, key)?;
    }
    let ext = if bytes.starts_with(b"wxgf") {
        let ffmpeg = ffmpeg.context("QQ 输入中遇到 wxgf")?;
        let (converted, ext) = wechat::convert(&bytes, ffmpeg)?;
        bytes = converted;
        ext
    } else {
        native_extension(&bytes)?
    };
    let digest = Sha256::digest(&bytes);
    publish(&output.join(format!("{digest:x}.{ext}")), &bytes)
}

#[derive(Default)]
pub struct Totals {
    pub saved: usize,
    pub skipped: usize,
    pub failed: usize,
}

impl Totals {
    pub fn record(&mut self, saved: bool) {
        if saved {
            self.saved += 1;
        } else {
            self.skipped += 1;
        }
    }
}

pub fn publish(destination: &Path, bytes: &[u8]) -> Result<bool> {
    // Verify an existing name before counting it as a successful duplicate.
    let check_existing = || -> Result<bool> {
        let meta = fs::symlink_metadata(destination)?;
        ensure!(
            meta.is_file() && fs::read(destination)? == bytes,
            "已有同名文件内容不同：{}",
            destination.display()
        );
        Ok(false)
    };
    match fs::symlink_metadata(destination) {
        Ok(_) => return check_existing(),
        Err(e) if e.kind() == ErrorKind::NotFound => (),
        Err(e) => return Err(e.into()),
    }
    let mut file = NamedTempFile::new_in(destination.parent().context("缺少输出目录")?)?;
    file.write_all(bytes)?;
    match file.persist_noclobber(destination) {
        Ok(_) => Ok(true),
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => check_existing(),
        Err(e) => Err(e.into()),
    }
}
