use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::Pkcs7};
use md5::{Digest, Md5};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn cli(args: &[&str], work: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_save-your-emoji"))
        .current_dir(work)
        .args(args)
        .output()
        .unwrap()
}

fn animation() -> Vec<u8> {
    let mut data = Vec::new();
    let mut encoder = gif::Encoder::new(&mut data, 1, 1, &[0, 0, 0, 255, 255, 255]).unwrap();
    for (index, delay) in [(0u8, 3), (1, 17)] {
        let mut frame = gif::Frame::from_indexed_pixels(1, 1, [index], None);
        frame.delay = delay;
        encoder.write_frame(&frame).unwrap();
    }
    drop(encoder);
    data
}

#[test]
fn qq_keeps_animation_skips_duplicates_and_continues_on_errors() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = root.join("account/nt_qq/nt_data/Emoji/personal_emoji/Ori");
    fs::create_dir_all(&src).unwrap();
    let bytes = animation();
    fs::write(src.join("wrong.jpg"), &bytes).unwrap();
    fs::write(src.join("copy.png"), &bytes).unwrap();
    fs::write(src.join("bad.gif"), b"GIF89a").unwrap();
    let args = ["qq", "account", "out"];
    assert!(!cli(&args, root).status.success());
    let mut files = root.join("out").read_dir().unwrap();
    let saved = files.next().unwrap().unwrap().path();
    assert!(files.next().is_none());
    assert_eq!(saved.extension().unwrap(), "gif");
    assert_eq!(fs::read(&saved).unwrap(), bytes);
    fs::remove_file(src.join("bad.gif")).unwrap();
    assert!(cli(&args, root).status.success());
    fs::write(&saved, b"existing").unwrap();
    assert!(!cli(&args, root).status.success());
    assert_eq!(fs::read(&saved).unwrap(), b"existing");
    assert!(
        !cli(&["qq", "account", "account/export"], root)
            .status
            .success()
    );
    assert!(!root.join("account/export").exists());
}

#[test]
fn encrypted_wechat_and_plain_input_produce_the_same_original() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let source = root.join("wxid_example_12ab/business/emoticon/Persist/0a");
    fs::create_dir_all(&source).unwrap();
    let bytes = animation();
    let key: [u8; 16] = Md5::digest(b"42wxid_exampleEMOTICON").into();
    let encrypted = cbc::Encryptor::<aes::Aes128>::new(&key.into(), &key.into())
        .encrypt_padded_vec_mut::<Pkcs7>(&bytes);
    fs::write(source.join("0a"), encrypted).unwrap();
    fs::write(root.join("seed"), "42\n").unwrap();
    let args = ["wechat", "wxid_example_12ab", "out", "--seed-file", "seed"];
    assert!(cli(&args, root).status.success());
    fs::create_dir(root.join("plain")).unwrap();
    fs::write(root.join("plain/sticker"), &bytes).unwrap();
    assert!(
        cli(&["wechat", "--decrypted", "plain", "out"], root)
            .status
            .success()
    );
    let files: Vec<_> = root.join("out").read_dir().unwrap().collect();
    assert_eq!(files.len(), 1);
    assert_eq!(fs::read(files[0].as_ref().unwrap().path()).unwrap(), bytes);
    fs::write(root.join("seed"), "43").unwrap();
    assert!(!cli(&args, root).status.success());
}

#[test]
fn store_wechat_splits_complete_images_preserves_repeats_and_retries() {
    use image::{DynamicImage, ImageFormat};
    use std::io::Cursor;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = root.join("wxid_example_12ab/business/emoticon/PersistStore/0a");
    fs::create_dir_all(&src).unwrap();
    let mut gif = animation();
    // A comment containing a trailer and another signature is not a member boundary.
    let trailer = gif.pop().unwrap();
    gif.extend_from_slice(b"\x21\xfe\x07;GIF89a\x00");
    gif.push(trailer);
    let mut members = vec![gif.clone(), gif];
    for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
        let mut buffer = Cursor::new(Vec::new());
        DynamicImage::new_rgb8(2, 3)
            .write_to(&mut buffer, format)
            .unwrap();
        let mut bytes = buffer.into_inner();
        if format == ImageFormat::Jpeg {
            // JPEG comments may contain EOI bytes, including an embedded thumbnail.
            bytes.splice(2..2, [0xff, 0xfe, 0x00, 0x06, 0xff, 0xd8, 0xff, 0xd9]);
        }
        members.push(bytes);
    }
    let key: [u8; 16] = Md5::digest(b"42wxid_exampleEMOTICON").into();
    let encrypt = |bytes: &[u8]| {
        cbc::Encryptor::<aes::Aes128>::new(&key.into(), &key.into())
            .encrypt_padded_vec_mut::<Pkcs7>(bytes)
    };
    fs::write(src.join("pack"), encrypt(&members.concat())).unwrap();
    fs::write(
        src.join("broken"),
        encrypt(&[&members[0][..], b"GIF89a"].concat()),
    )
    .unwrap();
    fs::write(root.join("seed"), "42").unwrap();
    let args = [
        "wechat",
        "--store",
        "wxid_example_12ab",
        "out",
        "--seed-file",
        "seed",
    ];
    assert!(!cli(&args, root).status.success());
    assert!(!root.join("out/wechat-broken").exists());
    for (i, ext) in ["gif", "gif", "png", "jpg", "webp"].iter().enumerate() {
        assert_eq!(
            fs::read(root.join(format!("out/wechat-pack/{:03}.{ext}", i + 1))).unwrap(),
            members[i]
        );
    }
    fs::remove_file(src.join("broken")).unwrap();
    let result = cli(&args, root);
    assert!(result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("已有相同图片 5"));
}

#[test]
fn store_wechat_uses_catalog_caption_and_sort_order() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("plain")).unwrap();
    let bytes = animation();
    fs::write(root.join("plain/pack"), &bytes).unwrap();
    let db = rusqlite::Connection::open(root.join("db")).unwrap();
    db.execute_batch(
        "CREATE TABLE kStoreEmoticonFilesTable(md5_,package_id_,sort_order_);
        CREATE TABLE kStoreEmoticonPackageTable(package_id_,package_name_);
        CREATE TABLE kStoreEmoticonCaptionsTable(md5_,package_id_,language_,caption_);
        INSERT INTO kStoreEmoticonPackageTable VALUES ('p','小熊');",
    )
    .unwrap();
    let hash = format!("{:x}", Md5::digest(&bytes));
    db.execute(
        "INSERT INTO kStoreEmoticonFilesTable VALUES (?1,'p',7)",
        [&hash],
    )
    .unwrap();
    db.execute(
        "INSERT INTO kStoreEmoticonCaptionsTable VALUES (?1,'p','zh_CN','好/耶')",
        [&hash],
    )
    .unwrap();
    drop(db);
    assert!(
        cli(
            &[
                "wechat",
                "--store",
                "--decrypted",
                "plain",
                "out",
                "--store-db",
                "db"
            ],
            root
        )
        .status
        .success()
    );
    assert_eq!(
        fs::read(root.join("out/wechat-pack-小熊/007-001-好_耶.gif")).unwrap(),
        bytes
    );
}

#[test]
fn store_qq_decodes_blocks_and_groups_cached_originals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let market = root.join("account/nt_qq/nt_data/Emoji/marketface");
    fs::create_dir_all(market.join("123")).unwrap();
    fs::create_dir(market.join("json")).unwrap();
    let args = ["qq", "--store", "account", "out"];
    let empty = cli(&args, root);
    assert!(empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stderr).contains("没有找到已缓存"));
    let bytes = animation();
    assert!(bytes.len() > 50);
    let encoded: Vec<u8> = bytes
        .iter()
        .enumerate()
        .map(|(i, b)| if i % 50 < 20 { !b } else { *b })
        .collect();
    fs::write(market.join("123/abc"), encoded).unwrap();
    fs::write(market.join("123/abc_aio"), b"thumbnail").unwrap();
    fs::write(
        market.join("json/123_info.jtmp"),
        r#"{"name":"系列","imgs":[{"id":"ABC","name":"开心"}]}"#,
    )
    .unwrap();
    fs::create_dir(market.join("456")).unwrap();
    fs::write(market.join("456/abc"), &bytes).unwrap();
    assert!(cli(&args, root).status.success());
    assert_eq!(
        fs::read(root.join("out/qq-123-系列/001-开心.gif")).unwrap(),
        bytes
    );
    assert_eq!(root.join("out/qq-456").read_dir().unwrap().count(), 1);
    let retry = cli(&args, root);
    assert!(retry.status.success());
    assert!(String::from_utf8_lossy(&retry.stdout).contains("已有相同图片 2"));
    fs::write(market.join("123/bad"), b"garbled").unwrap();
    assert!(!cli(&args, root).status.success());
}

#[test]
fn encrypted_catalog_reads_wal_and_exports_plain_sqlite() {
    use rusqlite::Connection;
    let dir = tempfile::tempdir().unwrap();
    // URI metacharacters in a backup path must be treated as literal filename bytes.
    let special = dir.path().join("我的备份 #50%");
    fs::create_dir(&special).unwrap();
    let root = special.as_path();
    let input = root.join("emoticon.db");
    let raw = "0123456789abcdef".repeat(4);
    let encrypted = Connection::open(input).unwrap();
    encrypted
        .pragma_update(None, "key", format!("x'{raw}'"))
        .unwrap();
    encrypted
        .execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
        CREATE TABLE kStoreEmoticonPackageTable(package_id_,package_name_);
        CREATE TABLE kStoreEmoticonFilesTable(md5_,package_id_,sort_order_);
        CREATE TABLE kStoreEmoticonCaptionsTable(md5_,package_id_,language_,caption_);
        PRAGMA user_version=17; PRAGMA application_id=351;
        PRAGMA wal_checkpoint(TRUNCATE);
        INSERT INTO kStoreEmoticonPackageTable VALUES ('p', '系列');",
        )
        .unwrap();
    let bytes = animation();
    let hash = format!("{:x}", Md5::digest(&bytes));
    encrypted
        .execute(
            "INSERT INTO kStoreEmoticonFilesTable VALUES (?1,'p',9)",
            [&hash],
        )
        .unwrap();
    encrypted
        .execute(
            "INSERT INTO kStoreEmoticonCaptionsTable VALUES (?1,'p','zh_CN','秀了')",
            [&hash],
        )
        .unwrap();
    assert!(fs::metadata(root.join("emoticon.db-wal")).unwrap().len() > 32);
    fs::write(root.join("key"), &raw).unwrap();
    let args = [
        "wechat-db",
        "emoticon.db",
        "plain.db",
        "--db-key-file",
        "key",
    ];
    let call = cli(&args, root);
    assert!(
        call.status.success(),
        "{}",
        String::from_utf8_lossy(&call.stderr)
    );
    assert!(!cli(&args, root).status.success());
    assert!(
        fs::read(root.join("plain.db"))
            .unwrap()
            .starts_with(b"SQLite format 3\0")
    );
    let clear = Connection::open(root.join("plain.db")).unwrap();
    assert_eq!(
        clear
            .query_row(
                "SELECT caption_ FROM kStoreEmoticonCaptionsTable",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
        "秀了"
    );
    assert_eq!(
        clear
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        17
    );
    assert_eq!(
        clear
            .pragma_query_value(None, "application_id", |r| r.get::<_, i64>(0))
            .unwrap(),
        351
    );
    let packs = root.join("packs");
    fs::create_dir(&packs).unwrap();
    fs::write(packs.join("pack"), &bytes).unwrap();
    let args = [
        "wechat",
        "--decrypted",
        "--store",
        "packs",
        "out",
        "--store-db",
        "emoticon.db",
        "--db-key-file",
        "key",
    ];
    let call = cli(&args, root);
    assert!(
        call.status.success(),
        "{}",
        String::from_utf8_lossy(&call.stderr)
    );
    assert_eq!(
        fs::read(root.join("out/wechat-pack-系列/009-001-秀了.gif")).unwrap(),
        bytes
    );
    // An explicit SQLCipher key + salt is also accepted; account mode finds the db.
    drop(encrypted);
    let account = root.join("wxid_example_12ab");
    let input_dir = account.join("business/emoticon/PersistStore/01");
    let db_dir = account.join("db_storage/emoticon");
    fs::create_dir_all(&db_dir).unwrap();
    fs::create_dir_all(&input_dir).unwrap();
    let db_bytes = fs::read(root.join("emoticon.db")).unwrap();
    fs::write(db_dir.join("emoticon.db"), &db_bytes).unwrap();
    let salt: String = db_bytes[..16].iter().map(|b| format!("{b:02x}")).collect();
    fs::write(root.join("key"), format!("x'{raw}{salt}'")).unwrap();
    fs::write(root.join("seed"), "42").unwrap();
    let image_key: [u8; 16] = Md5::digest(b"42wxid_exampleEMOTICON").into();
    let pack = cbc::Encryptor::<aes::Aes128>::new(&image_key.into(), &image_key.into())
        .encrypt_padded_vec_mut::<Pkcs7>(&bytes);
    fs::write(input_dir.join("pack"), pack).unwrap();
    let call = cli(
        &[
            "wechat",
            "--store",
            "wxid_example_12ab",
            "auto",
            "--seed-file",
            "seed",
            "--db-key-file",
            "key",
        ],
        root,
    );
    assert!(
        call.status.success(),
        "{}",
        String::from_utf8_lossy(&call.stderr)
    );
    assert_eq!(
        fs::read(root.join("auto/wechat-pack-系列/009-001-秀了.gif")).unwrap(),
        bytes
    );
    for key in [
        "fedcba9876543210".repeat(4),
        "malformed secret contents".into(),
    ] {
        fs::write(root.join("key"), &key).unwrap();
        let call = cli(
            &[
                "wechat-db",
                "emoticon.db",
                "wrong.db",
                "--db-key-file",
                "key",
            ],
            root,
        );
        assert!(!call.status.success());
        assert!(!String::from_utf8_lossy(&call.stderr).contains(&key));
        assert!(!root.join("wrong.db").exists());
    }
}
