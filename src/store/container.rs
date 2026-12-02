use crate::export;
use anyhow::{Context, Result, bail, ensure};
use image::ImageFormat;

pub fn images(mut data: &[u8]) -> Result<Vec<(&[u8], &'static str)>> {
    let mut items = Vec::new();
    while !data.is_empty() {
        let (bytes, rest) = member(data)
            .with_context(|| format!("包内第 {} 张图片损坏或格式不受支持", items.len() + 1))?;
        let ext = export::native_extension(bytes)?;
        items.push((bytes, ext));
        data = rest;
    }
    ensure!(!items.is_empty(), "空的微信商城表情容器");
    Ok(items)
}

// Consume the declared blocks of one image. Signatures and end-marker bytes may
// also occur inside compressed pixels, comments and embedded EXIF thumbnails.
fn member(data: &[u8]) -> Result<(&[u8], &[u8])> {
    let mut rest = data;
    match image::guess_format(data)? {
        ImageFormat::Gif => gif(&mut rest)?,
        ImageFormat::Png => {
            take(&mut rest, 8)?;
            loop {
                let size = u32::from_be_bytes(take(&mut rest, 4)?.try_into()?) as usize;
                let kind = take(&mut rest, 4)?;
                take(&mut rest, size)?;
                take(&mut rest, 4)?; // CRC
                if kind == b"IEND" {
                    ensure!(size == 0, "PNG IEND 长度无效");
                    break;
                }
            }
        }
        ImageFormat::Jpeg => jpeg(&mut rest)?,
        ImageFormat::WebP => {
            take(&mut rest, 4)?;
            let len = u32::from_le_bytes(take(&mut rest, 4)?.try_into()?) as usize;
            ensure!(len >= 4, "WebP RIFF 长度无效");
            take(&mut rest, len)?;
        }
        other => bail!("不支持的商城图片类型 {other:?}"),
    }
    Ok(data.split_at(data.len() - rest.len()))
}

fn take<'a>(data: &mut &'a [u8], count: usize) -> Result<&'a [u8]> {
    let (part, rest) = data.split_at_checked(count).context("图像数据截断")?;
    *data = rest;
    Ok(part)
}

fn gif(data: &mut &[u8]) -> Result<()> {
    fn palette(data: &mut &[u8], flags: u8) -> Result<()> {
        if flags & 0x80 != 0 {
            take(data, 3 << (1 + (flags & 7)))?;
        }
        Ok(())
    }
    let flags = take(data, 13)?[10];
    palette(data, flags)?;
    loop {
        match take(data, 1)?[0] {
            0x3b => return Ok(()),
            0x21 => {
                take(data, 1)?;
            }
            0x2c => {
                let flags = take(data, 9)?[8];
                palette(data, flags)?;
                take(data, 1)?;
            }
            _ => bail!("GIF 数据块无效"),
        }
        loop {
            let count = usize::from(take(data, 1)?[0]);
            if count == 0 {
                break;
            }
            take(data, count)?;
        }
    }
}

fn jpeg(data: &mut &[u8]) -> Result<()> {
    take(data, 2)?; // SOI
    let mut scan = false;
    loop {
        if scan {
            let index = data
                .iter()
                .position(|b| *b == 0xff)
                .context("JPEG 缺少结束标记")?;
            take(data, index)?;
        }
        ensure!(take(data, 1)?[0] == 0xff, "JPEG 标记无效");
        let mut marker = take(data, 1)?[0];
        while marker == 0xff {
            marker = take(data, 1)?[0];
        }
        match marker {
            0xd9 => return Ok(()),
            0x00 | 0xd0..=0xd7 if scan => continue,
            0x01 => continue,
            0x00 | 0xd0..=0xd8 => bail!("意外的 JPEG 标记"),
            _ => {
                let size = u16::from_be_bytes(take(data, 2)?.try_into()?);
                take(
                    data,
                    usize::from(size.checked_sub(2).context("JPEG 段长度无效")?),
                )?;
                scan = marker == 0xda || (scan && marker == 0xdc);
            }
        }
    }
}
