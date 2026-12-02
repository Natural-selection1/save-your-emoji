use super::{label, pack_dir, pack_id};
use crate::export::{self, Totals};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path},
};

#[derive(Deserialize)]
struct Pack {
    name: String,
    imgs: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    id: String,
    name: String,
}
pub struct QqCatalog(HashMap<String, Pack>);
impl QqCatalog {
    pub fn load(root: &Path) -> Result<Self> {
        let mut packs = HashMap::new();
        let index = root.join("json");
        if index.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            let mut paths = Vec::new();
            for entry in index.read_dir()? {
                let entry = entry?;
                if entry.file_type()?.is_file() {
                    paths.push(entry.path());
                }
            }
            paths.sort();
            for path in paths {
                if !matches!(
                    path.extension().and_then(|s| s.to_str()),
                    Some("jtmp" | "json")
                ) {
                    continue;
                }
                let stem = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let len = stem.bytes().take_while(u8::is_ascii_digit).count();
                if len == 0 {
                    continue;
                }
                let pack = fs::read(&path)
                    .map_err(anyhow::Error::from)
                    .and_then(|bytes| Ok(serde_json::from_slice(&bytes)?));
                match pack {
                    Ok(pack) => {
                        packs.insert(stem[..len].to_owned(), pack);
                    }
                    Err(err) => eprintln!("忽略无法读取的 QQ 商城索引 {}：{err}", path.display()),
                }
            }
        }
        Ok(Self(packs))
    }
    pub(super) fn export(
        &self,
        root: &Path,
        path: &Path,
        output: &Path,
        totals: &mut Totals,
    ) -> Result<()> {
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        if stem.ends_with("_aio")
            || matches!(
                ext.as_str(),
                "jtmp" | "json" | "ini" | "db" | "icon" | "thumb"
            )
        {
            return Ok(());
        }
        let relative = path.strip_prefix(root)?;
        let mut parts = relative.components();
        let Some(Component::Normal(id)) = parts.next() else {
            return Ok(());
        };
        ensure!(parts.next().is_some(), "marketface 下的图片缺少包目录");
        let mut bytes = fs::read(path)?;
        if image::guess_format(&bytes).is_err() {
            // Observed marketface encoding starts with 20 inverted bytes in each 50-byte block.
            for block in bytes.chunks_mut(50) {
                for byte in block.iter_mut().take(20) {
                    *byte = !*byte;
                }
            }
        }
        let ext = export::native_extension(&bytes).context("无法识别 QQNT 商城原图")?;
        let id = id.to_str().context("无效的包目录名")?;
        let mut name = format!("qq-{}", pack_id(id));
        let mut filename = format!("{}-{:x}", pack_id(&stem), Sha256::digest(&bytes));
        if let Some(pack) = self.0.get(id) {
            name.push('-');
            name.push_str(&label(&pack.name));
            if let Some((i, item)) = pack
                .imgs
                .iter()
                .enumerate()
                .find(|(_, item)| item.id.eq_ignore_ascii_case(&stem))
            {
                filename = format!("{:03}-{}", i + 1, label(&item.name));
            }
        }
        let dir = pack_dir(output, &name)?;
        totals.record(export::publish(
            &dir.join(format!("{filename}.{ext}")),
            &bytes,
        )?);
        Ok(())
    }
}
