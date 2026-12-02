use anyhow::{Context, Result, bail, ensure};

pub enum Timing {
    Constant(u16),
    PerFrame(Vec<u16>),
}

// In the observed Windows containers, a length-prefixed Annex B packet can
// contain multiple HEVC pictures. Timing records are in presentation order.
pub struct Sticker {
    pub video: Vec<u8>,
    pub timing: Timing,
    pub width: u16,
    pub height: u16,
    pub frames: usize,
}

pub fn unpack(data: &[u8]) -> Result<Sticker> {
    let header_len = usize::from(*data.get(4).context("wxgf 头部截断")?);
    let header = data.get(..header_len).context("wxgf 头部长度无效")?;
    let unit = match header.get(6) {
        Some(0) => 1u16,
        Some(2) => 10,
        _ => bail!("未知 wxgf 时间单位"),
    };
    let flags = header
        .get(16 + usize::from(unit == 10)..)
        .context("wxgf 头部截断")?;
    let mut timing = if flags.first() == Some(&0x80) {
        let value = *flags.get(1).context("wxgf 缺少固定帧延时")?;
        Timing::Constant(u16::from(value) * 2 * unit)
    } else {
        Timing::PerFrame(Vec::new())
    };
    let mut rest = &data[header_len..];
    let mut video = Vec::new();
    while let Some(offset) = rest
        .windows(6)
        .position(|w| w[..4] == [0, 0, 0, 1] && w[4] <= 0x44 && w[4] % 2 == 0 && w[5] == 1)
    {
        let prefix_end = offset.checked_sub(4).context("缺少 HEVC 数据长度")?;
        let length = u32::from_be_bytes(rest[prefix_end..offset].try_into()?) as usize;
        let packet = rest[offset..]
            .get(..length)
            .context("wxgf 中的 HEVC 数据截断")?;
        ensure!(packet.len() >= 6, "无效的 HEVC 包长度");
        read_delays(&rest[..prefix_end], flags, unit, &mut timing)?;
        video.extend_from_slice(packet);
        rest = &rest[offset + length..];
    }
    ensure!(!video.is_empty(), "wxgf 中找不到受支持的 HEVC 数据");
    read_delays(rest, flags, unit, &mut timing)?;
    let width = u16::from_be_bytes(header[7..9].try_into()?);
    let height = u16::from_be_bytes(header[9..11].try_into()?);
    let frames = usize::from(u16::from_be_bytes(header[11..13].try_into()?)) + 1;
    ensure!(width > 0 && height > 0, "无效的 wxgf 画布尺寸");
    Ok(Sticker {
        video,
        timing,
        width,
        height,
        frames,
    })
}

fn read_delays(metadata: &[u8], flags: &[u8], unit: u16, timing: &mut Timing) -> Result<()> {
    let Timing::PerFrame(delays) = timing else {
        return Ok(());
    };
    // A frame side-data block starts with version, dimensions, then codec fields.
    // The 0x2f layout has an extra flag between the delay and block length.
    for (i, w) in metadata.windows(19).enumerate() {
        if w[..6] != [0, 0, 1, 0, 0, 0] || w[16..19] != [8, 0, 3] {
            continue;
        }
        let start = i
            .checked_sub(6 + usize::from(flags.first() == Some(&0x2f)))
            .context("wxgf 帧信息截断")?;
        let size = u32::from_be_bytes(metadata[i - 4..i].try_into()?) as usize;
        ensure!(
            size >= 19 && size <= metadata.len() - i,
            "wxgf 帧信息长度无效"
        );
        let ticks = u16::from_be_bytes(metadata[start..start + 2].try_into()?);
        // GIF stores centiseconds. Preserve even a zero delay supplied by the source.
        delays.push(((u32::from(ticks) * u32::from(unit)).div_ceil(10)) as u16);
    }
    Ok(())
}

// Patch the GCE fields in FFmpeg's GIF without touching its palette or pixels.
// Walking sub-blocks avoids matching marker bytes inside compressed image data.
pub fn set_gif_delays(gif: &mut [u8], timing: &Timing, expected_frames: usize) -> Result<()> {
    let packed = *gif.get(10).context("GIF 缺少头部")?;
    let table_size = |p: u8| if p & 0x80 != 0 { 3 << (1 + (p & 7)) } else { 0 };
    let mut pos = 13 + table_size(packed);
    let mut frames = 0;
    let mut has_delay = false;
    loop {
        match *gif.get(pos).context("GIF 意外结束")? {
            0x3b => break,
            0x21 => {
                let label = *gif.get(pos + 1).context("GIF 扩展截断")?;
                if label == 0xf9 {
                    let cs = match timing {
                        Timing::Constant(ms) => ms.div_ceil(10),
                        Timing::PerFrame(ds) => *ds.get(frames).context("wxgf 帧延时数量不足")?,
                    };
                    ensure!(gif.get(pos + 2) == Some(&4), "无效的 GIF 控制块");
                    gif.get_mut(pos + 4..pos + 6)
                        .context("GIF 控制块截断")?
                        .copy_from_slice(&cs.to_le_bytes());
                    has_delay = true;
                }
                pos += 2;
            }
            0x2c => {
                ensure!(has_delay, "GIF 图像帧缺少控制块");
                let p = *gif.get(pos + 9).context("GIF 图像描述符截断")?;
                pos += 11 + table_size(p);
                frames += 1;
                has_delay = false;
            }
            _ => bail!("无效的 GIF 数据块"),
        }
        loop {
            let len = *gif.get(pos).context("GIF 数据块截断")? as usize;
            pos += len + 1;
            if len == 0 {
                break;
            }
        }
    }
    ensure!(
        frames == expected_frames,
        "GIF 实际帧数 {frames} 与 wxgf 声明的 {expected_frames} 不符"
    );
    if let Timing::PerFrame(ds) = timing {
        ensure!(frames == ds.len(), "wxgf 帧数与延时数量不符");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(delay_ms: u16) -> Vec<u8> {
        let mut data = delay_ms.to_be_bytes().to_vec();
        data.extend(19u32.to_be_bytes());
        data.extend([0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 3]);
        data
    }

    #[test]
    fn variable_delays_survive_a_multiframe_packet_and_trailing_metadata() {
        let mut bytes = b"wxgf".to_vec();
        bytes.extend([17, 0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0x81, 0x44]);
        bytes.extend(record(30));
        let packet = [0, 0, 0, 1, 0x40, 1, 0xff, 0xfe];
        bytes.extend((packet.len() as u32).to_be_bytes());
        bytes.extend(packet);
        bytes.extend(record(170));
        let sticker = unpack(&bytes).unwrap();
        assert_eq!(sticker.frames, 2);
        assert_eq!(sticker.video, packet);
        let mut gif = Vec::new();
        let mut encoder = gif::Encoder::new(&mut gif, 1, 1, &[0, 0, 0, 255, 255, 255]).unwrap();
        for pixel in [0, 1] {
            let mut frame = gif::Frame::from_indexed_pixels(1, 1, [pixel], None);
            frame.delay = 4;
            encoder.write_frame(&frame).unwrap();
        }
        drop(encoder);
        set_gif_delays(&mut gif, &sticker.timing, sticker.frames).unwrap();
        let mut decoder = gif::DecodeOptions::new().read_info(&gif[..]).unwrap();
        assert_eq!(decoder.read_next_frame().unwrap().unwrap().delay, 3);
        assert_eq!(decoder.read_next_frame().unwrap().unwrap().delay, 17);
        assert!(decoder.read_next_frame().unwrap().is_none());
        assert!(set_gif_delays(&mut gif, &sticker.timing, 3).is_err());
        assert!(unpack(&bytes[..50]).is_err());
    }
}
