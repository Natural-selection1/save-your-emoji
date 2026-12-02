use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, params};
use std::{fs, path::Path};
use tempfile::NamedTempFile;

fn raw_key(path: &Path) -> Result<String> {
    let text = fs::read_to_string(path).context("无法读取数据库密钥文件")?;
    let text = text.trim();
    let hex = text
        .strip_prefix("x'")
        .or_else(|| text.strip_prefix("X'"))
        .and_then(|s| s.strip_suffix('\''))
        .unwrap_or(text);
    ensure!(
        matches!(hex.len(), 64 | 96) && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        "数据库密钥应为 64 位十六进制字符，也可附带 32 位盐值"
    );
    Ok(format!("x'{hex}'"))
}

pub fn open(path: &Path, key_file: Option<&Path>) -> Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| format!("无法打开数据库 {}", path.display()))?;
    if let Some(file) = key_file {
        db.pragma_update(None, "key", raw_key(file)?)
            .map_err(|_| anyhow::anyhow!("无法设置数据库密钥"))?;
    }
    // SQLCipher applies the key lazily on the first page read.
    db.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
        row.get::<_, i64>(0)
    })
    .with_context(|| {
        if key_file.is_some() {
            "数据库验证失败，请核对数据库密钥、文件完整性和加密格式"
        } else {
            "无法读取明文 SQLite 库；加密库需要对应的数据库密钥"
        }
    })?;
    Ok(db)
}

pub fn decrypt(input: &Path, output: &Path, key_file: &Path) -> Result<()> {
    ensure!(
        !output.try_exists()?,
        "输出文件已存在：{}",
        output.display()
    );
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = NamedTempFile::new_in(parent).context("无法在输出目录创建临时数据库")?;
    let db = Connection::open(temp.path())?;
    // The destination is writable. Restrict the attached source to read-only
    // independently, so SQLCipher can include its committed WAL frames.
    let uri = readonly_uri(input)?;
    db.execute(
        "ATTACH DATABASE ?1 AS encrypted KEY ?2",
        params![uri, raw_key(key_file)?],
    )
    .context("无法打开加密数据库，请核对输入文件、密钥和加密格式")?;
    let tx = db.unchecked_transaction()?;
    tx.query_row("SELECT 1 FROM encrypted.sqlite_schema WHERE type='table' AND name='kStoreEmoticonPackageTable'", [], |_| Ok(()))
        .context("输入缺少微信商城表情包索引表")?;
    tx.query_row("SELECT sqlcipher_export('main', 'encrypted')", [], |_| {
        Ok(())
    })?;
    for pragma in ["user_version", "application_id"] {
        let value: i64 = tx.pragma_query_value(Some("encrypted"), pragma, |r| r.get(0))?;
        tx.pragma_update(None, pragma, value)?;
    }
    tx.commit()?;
    db.execute_batch("DETACH DATABASE encrypted")?;
    drop(db);
    let check = open(temp.path(), None)?;
    let result: String = check.pragma_query_value(None, "integrity_check", |r| r.get(0))?;
    ensure!(result == "ok", "导出的 SQLite 数据库未通过完整性校验");
    drop(check);
    temp.persist_noclobber(output)
        .context("无法保存明文数据库")?;
    Ok(())
}

fn readonly_uri(input: &Path) -> Result<String> {
    let path = std::path::absolute(input)?;
    let path = path.to_str().context("数据库路径无法表示为 UTF-8")?;
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    #[cfg(windows)]
    let path = if let Some(unc) = path.strip_prefix("//?/UNC/") {
        format!("//{unc}")
    } else {
        path.strip_prefix("//?/").unwrap_or(&path).to_owned()
    };
    let mut path = path
        .replace('%', "%25")
        .replace('?', "%3F")
        .replace('#', "%23");
    if path.starts_with("//") {
        // Leave the URI authority empty so a double slash belongs to the path.
        path.insert_str(0, "//");
    }
    Ok(format!("file:{path}?mode=ro"))
}
