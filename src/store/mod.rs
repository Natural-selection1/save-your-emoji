mod catalog;
mod container;
pub mod database;
mod qq;

use crate::{
    export::{self, Totals},
    wechat,
};
use anyhow::{Context, Result, ensure};
pub use catalog::Catalog;
use md5::{Digest, Md5};
pub use qq::QqCatalog;
use std::{fs, io::ErrorKind, path::Path};

pub enum Source {
    Qq(QqCatalog),
    Wechat(Option<Catalog>),
}

// Keep generated directory and file names portable, including names from the catalog.
fn label(raw: &str) -> String {
    let mut value: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .take(48)
        .collect();
    value.truncate(value.floor_char_boundary(64));
    value.trim_end_matches(['.', ' ']).to_owned()
}

fn pack_dir(output: &Path, name: &str) -> Result<std::path::PathBuf> {
    let path = output.join(name);
    if let Err(err) = fs::create_dir(&path)
        && err.kind() != ErrorKind::AlreadyExists
    {
        return Err(err.into());
    }
    ensure!(
        fs::symlink_metadata(&path)?.file_type().is_dir(),
        "表情包输出路径不是普通目录：{}",
        path.display()
    );
    Ok(path)
}

impl Source {
    pub fn export(
        &self,
        root: &Path,
        path: &Path,
        output: &Path,
        key: Option<&[u8; 16]>,
        totals: &mut Totals,
    ) -> Result<()> {
        match self {
            Self::Qq(catalog) => catalog.export(root, path, output, totals),
            Self::Wechat(catalog) => {
                if path
                    .extension()
                    .is_some_and(|ext| ext == "icon" || ext == "thumb")
                {
                    return Ok(());
                }
                let data = fs::read(path)?;
                let data = match key {
                    Some(key) => wechat::decrypt(&data, key)?,
                    None => data,
                };
                let id = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .context("无效的包文件名")?;
                let images = container::images(&data)?;
                let metadata: Vec<_> = images
                    .iter()
                    .map(|(bytes, _)| catalog.as_ref().and_then(|c| c.get(bytes)))
                    .collect();
                let mut name = format!("wechat-{}", pack_id(id));
                if let Some(title) = metadata.iter().flatten().find_map(|m| m.pack.as_deref()) {
                    name.push('-');
                    name.push_str(&label(title));
                }
                let dir = pack_dir(output, &name)?;
                for (index, ((bytes, ext), meta)) in images.into_iter().zip(metadata).enumerate() {
                    let ordinal = index + 1;
                    let stem = match meta {
                        Some(m) => format!(
                            "{:03}-{ordinal:03}-{}",
                            m.order,
                            label(m.caption.as_deref().unwrap_or("表情"))
                        ),
                        None => format!("{ordinal:03}"),
                    };
                    totals.record(export::publish(&dir.join(format!("{stem}.{ext}")), bytes)?);
                }
                Ok(())
            }
        }
    }
}

fn pack_id(id: &str) -> String {
    if id.len() <= 80
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return id.to_owned();
    }
    format!("{}-{:x}", label(id), Md5::digest(id.as_bytes()))
}
