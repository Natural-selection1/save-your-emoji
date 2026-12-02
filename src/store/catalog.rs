use super::database;
use anyhow::{Context, Result};
use md5::{Digest, Md5};
use std::{
    collections::{HashMap, hash_map::Entry},
    path::Path,
};

pub struct Item {
    pub pack: Option<String>,
    pub order: i64,
    pub caption: Option<String>,
}

pub struct Catalog(HashMap<String, Option<Item>>);

impl Catalog {
    pub fn open(path: &Path, key_file: Option<&Path>) -> Result<Self> {
        let db = database::open(path, key_file)?;
        let mut stmt = db.prepare("
            SELECT f.md5_, p.package_name_, f.sort_order_, (
                SELECT c.caption_ FROM kStoreEmoticonCaptionsTable c
                WHERE c.package_id_ = f.package_id_ AND c.md5_ = f.md5_ AND c.caption_ <> ''
                ORDER BY CASE lower(replace(c.language_, '_', '-'))
                    WHEN 'zh-cn' THEN 0 WHEN 'zh-hans' THEN 1 ELSE 2 END, c.language_, c.caption_ LIMIT 1
            )
            FROM kStoreEmoticonFilesTable f
            LEFT JOIN kStoreEmoticonPackageTable p ON f.package_id_ = p.package_id_
        ").context("无法读取商城索引，请检查 emoticon.db 的表结构")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Item {
                    pack: row.get(1)?,
                    order: row.get(2)?,
                    caption: row.get(3)?,
                },
            ))
        })?;
        let mut items = HashMap::new();
        for row in rows {
            let (md5, item) = row?;
            match items.entry(md5.to_ascii_lowercase()) {
                Entry::Vacant(e) => {
                    e.insert(Some(item));
                }
                // One byte stream can occur in more than one package.
                Entry::Occupied(mut e) => {
                    e.insert(None);
                }
            }
        }
        Ok(Self(items))
    }
    pub fn get(&self, bytes: &[u8]) -> Option<&Item> {
        self.0.get(&format!("{:x}", Md5::digest(bytes)))?.as_ref()
    }
}
