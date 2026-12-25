use anyhow::{Result, ensure};
use lsg_config::Config;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
pub fn compare(config: &Config, old: &Path) -> Result<()> {
    let bytes = fs::read(&config.assets.master)?;
    let pin = lsg_crypto_codec::digest(&bytes);
    let source = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let count = |path: &Path| -> Result<usize> {
        let p = lsg_assets_master::Projection::load("zh_CN", &pin, &config.language.patch, path)?;
        let view = Value::Object(
            p.affected_tables()
                .into_iter()
                .filter_map(|key| source.get(&key).map(|v| (key, v.clone())))
                .collect(),
        );
        Ok(p.project(&source, &view)?.1)
    };
    println!(
        "{}",
        json!({"before":count(old)?,"after":count(&config.language.glossary)?})
    );
    Ok(())
}
/// Import only a complete, trusted local export. Stage verified SQLite snapshots
/// before applying the same account and active-battle guards as regular restore.
pub fn import(c: &Config, root: &Path, id: &str) -> Result<()> {
    ensure!(!id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    let exports = root.join("exports").canonicalize()?;
    let source = exports.join(id).canonicalize()?;
    ensure!(source.parent() == Some(exports.as_path()));
    let file = |name: &str| -> Result<std::path::PathBuf> {
        let path = source.join(name).canonicalize()?;
        ensure!(path.is_file() && path.parent() == Some(source.as_path()));
        Ok(path)
    };
    let name = fs::read_to_string(file("complete")?)?;
    let manifest: Value = serde_json::from_slice(&fs::read(file("manifest.json")?)?)?;
    ensure!(
        manifest["schema"] == 1
            && manifest["slot"] == name
            && !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    );
    let dest = format!(
        "{}-import-{name}",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    let dir = root.join("backups").join(&dest);
    fs::create_dir_all(root.join("backups"))?;
    fs::create_dir(&dir)?;
    for kind in ["hot", "cold"] {
        let filename = format!("{kind}.sqlite");
        let original = file(&filename)?;
        ensure!(
            manifest[kind] == super::story_profile::digest(&original)?,
            "export checksum"
        );
        ensure!(
            !source.join(format!("{filename}-wal")).exists()
                && !source.join(format!("{filename}-journal")).exists(),
            "export must be closed"
        );
        let db = lsg_store::readonly(&original)?;
        super::companion::checked(&db)?;
        db.backup("main", dir.join(filename), None)?;
        ensure!(
            manifest[kind] == super::story_profile::digest(&original)?,
            "export changed"
        );
    }
    fs::write(dir.join("complete"), &name)?;
    if let Some(code) = name.strip_prefix("account-")
        && code.len() == 9
        && code.bytes().all(|b| b.is_ascii_digit())
        && !c.business.slots.iter().any(|s| s.name == name)
    {
        let hot = c.runtime.saves.join(format!("{name}.sqlite"));
        if !hot.with_extension("complete.json").try_exists()? {
            return install_new(c, &dir, code);
        }
    }
    restore(c, root, &dest)
}
// Only trusted, digest-checked exports can introduce a new dynamic account.
// Never infer a missing pair from a lone hot database.
fn install_new(c: &Config, dir: &Path, code: &str) -> Result<()> {
    let source = dir.join("hot.sqlite");
    let incoming = super::phone_sync::inspect(&source)?;
    let uid = code.parse::<i64>()?;
    let tables = lsg_store::state(&lsg_store::readonly(&source)?)?;
    ensure!(
        uid > 0
            && tables["userGame"][0]["userId"] == uid
            && tables["userGame"][0]["friendCode"] == code,
        "account filename mismatch"
    );
    let audit = lsg_store::readonly(&dir.join("cold.sqlite"))?;
    audit.prepare("SELECT sequence,event_key,revision,payload FROM a23_audit_events LIMIT 0")?;
    for other in lsg_server::business::Gateway::published_slots(c)? {
        let state = lsg_store::state(&lsg_store::readonly(&other.hot)?)?;
        let game = &state["userGame"][0];
        ensure!(
            game["userId"] != uid && game["friendCode"] != code,
            "account already present"
        );
    }
    let stage = |folder: &Path, db: &rusqlite::Connection| -> Result<_> {
        fs::create_dir_all(folder)?;
        let dst = folder.join(format!("account-{code}.sqlite"));
        for suffix in ["", "-wal", "-shm", "-journal"] {
            ensure!(
                !folder
                    .join(format!("account-{code}.sqlite{suffix}"))
                    .try_exists()?,
                "partial account exists"
            );
        }
        let temp = tempfile::NamedTempFile::new_in(folder)?.into_temp_path();
        db.backup("main", &temp, None)?;
        super::companion::checked(&lsg_store::readonly(&temp)?)?;
        Ok((temp, dst))
    };
    let (hot_tmp, hot) = stage(&c.runtime.saves, &lsg_store::readonly(&source)?)?;
    let (cold_tmp, cold) = stage(&c.runtime.audit, &audit)?;
    lsg_store::publish_pair(hot_tmp, cold_tmp, &hot, &cold, incoming.revision)?;
    Ok(())
}
pub fn restore(c: &Config, root: &Path, backup: &str) -> Result<()> {
    ensure!(
        backup
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !backup.is_empty()
    );
    let dir = root.join("backups").join(backup);
    let name = fs::read_to_string(dir.join("complete"))?;
    let slot = c.business.slots.iter().find(|s| s.name == name);
    let (hot, cold) = if let Some(s) = slot {
        (s.hot.clone(), s.cold.clone())
    } else {
        ensure!(
            name.starts_with("account-")
                && name[8..].bytes().all(|b| b.is_ascii_digit())
                && name.len() == 17
        );
        (
            c.runtime.saves.join(format!("{name}.sqlite")),
            c.runtime.audit.join(format!("{name}.sqlite")),
        )
    };
    let (mut hot, mut cold) = lsg_store::open_pair(&hot, &cold)?;
    let from = lsg_store::readonly(&dir.join("hot.sqlite"))?;
    super::companion::checked(&from)?;
    super::companion::checked(&lsg_store::readonly(&dir.join("cold.sqlite"))?)?;
    let current = lsg_store::state(&hot)?;
    let previous = lsg_store::state(&from)?;
    ensure!(
        current["userGame"][0]["userId"] == previous["userGame"][0]["userId"],
        "wrong account"
    );
    ensure!(
        !current["battle"].as_array().is_some_and(|a| !a.is_empty()),
        "battle active"
    );
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let protect = root.join("backups").join(format!("{stamp}-{name}"));
    fs::create_dir(&protect)?;
    for (db, file) in [(&hot, "hot.sqlite"), (&cold, "cold.sqlite")] {
        db.backup("main", protect.join(file), None)?;
        super::companion::checked(&lsg_store::readonly(&protect.join(file))?)?;
    }
    fs::write(protect.join("complete"), name)?;
    let flag = root.join("restore.pending");
    fs::write(&flag, protect.to_string_lossy().as_bytes())?;
    let apply = |db: &mut rusqlite::Connection, file: &str| -> Result<()> {
        db.restore(
            "main",
            dir.join(file),
            None::<fn(rusqlite::backup::Progress)>,
        )?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        super::companion::checked(db)
    };
    apply(&mut cold, "cold.sqlite")?;
    apply(&mut hot, "hot.sqlite")?;
    fs::rename(flag, root.join("last-restore.txt"))?;
    println!("OK. Protection snapshot {}", protect.display());
    Ok(())
}

#[test]
fn first_import_publishes_complete_pair_without_replacing_partial_data() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut c = Config::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../config.example.toml")
            .canonicalize()?,
    )?;
    c.business.slots.clear();
    c.runtime.saves = root.join("saves");
    c.runtime.audit = root.join("audit");
    let dir = root.join("exports/demo");
    fs::create_dir_all(&dir)?;
    let hot = dir.join("hot.sqlite");
    let cold = dir.join("cold.sqlite");
    lsg_store::create_account(
        &hot,
        &cold,
        &json!({"userGame":[{"userId":4,"friendCode":"000000004"}],"battle":[]}),
    )?;
    let db = rusqlite::Connection::open(&hot)?;
    db.execute(
        "INSERT INTO metadata(k,v) VALUES('a23:identity',?)",
        [json!({"user_id":4}).to_string()],
    )?;
    db.pragma_update(None, "journal_mode", "DELETE")?;
    drop(db);
    let name = "account-000000004";
    fs::write(dir.join("complete"), name)?;
    fs::write(
        dir.join("manifest.json"),
        serde_json::to_vec(
            &json!({"schema":1,"slot":name,"hot":super::story_profile::digest(&hot)?,"cold":super::story_profile::digest(&cold)?}),
        )?,
    )?;
    import(&c, root, "demo")?;
    let path = super::phone_sync::sync_path(&c, name)?;
    assert_eq!(
        lsg_store::state(&lsg_store::readonly(&path)?)?["userGame"][0]["userId"],
        4
    );
    assert!(install_new(&c, &dir, "000000004").is_err());
    Ok(())
}
#[test]
fn synthetic_pair_restore_protects_newer_revision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut c = Config::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../config.example.toml")
            .canonicalize()?,
    )?;
    c.runtime.saves = root.join("saves");
    c.runtime.audit = root.join("audit");
    let name = "account-000000001";
    let hot_path = c.runtime.saves.join(format!("{name}.sqlite"));
    let cold_path = c.runtime.audit.join(format!("{name}.sqlite"));
    let source = serde_json::json!({"userGame":[{"userId":1,"qp":2}],"battle":[]});
    lsg_store::create_account(&hot_path, &cold_path, &source)?;
    let (mut hot, mut cold) = lsg_store::open_pair(&hot_path, &cold_path)?;
    let old = root.join("backups/point");
    fs::create_dir_all(&old)?;
    lsg_store::bookmark(&hot_path, &old.join("hot.sqlite"))?;
    cold.backup("main", old.join("cold.sqlite"), None)?;
    fs::write(old.join("complete"), name)?;
    let next = serde_json::json!({"userGame":[{"userId":1,"qp":3}]});
    lsg_store::commit_operation(
        &mut hot,
        0,
        next.as_object().unwrap(),
        &Default::default(),
        &Default::default(),
        &serde_json::json!({"sample":true}),
    )?;
    assert_eq!(lsg_store::flush_audit(&mut hot, &mut cold)?, 1);
    assert_eq!(lsg_store::state(&hot)?["userGame"][0]["qp"], 3);
    drop((hot, cold));
    restore(&c, root, "point")?;
    let (hot, cold) = lsg_store::open_pair(&hot_path, &cold_path)?;
    assert_eq!(lsg_store::state(&hot)?, source);
    let saved = std::path::PathBuf::from(fs::read_to_string(root.join("last-restore.txt"))?);
    assert_eq!(
        lsg_store::state(&lsg_store::readonly(&saved.join("hot.sqlite"))?)?["userGame"][0]["qp"],
        3
    );
    super::companion::checked(&cold)?;
    Ok(())
}
