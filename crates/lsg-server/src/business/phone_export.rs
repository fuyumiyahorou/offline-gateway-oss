//! Produce a private staging tree. Never let SQLite open the live database or its SHM.
use super::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn password() -> Result<String> {
    const CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut result = String::new();
    while result.len() < 12 {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("OS entropy"))?;
        for b in bytes {
            if b < 248 && result.len() < 12 {
                result.push(CHARS[usize::from(b % 62)] as char);
            }
        }
    }
    Ok(result)
}
fn identity(id: u64, pass: &str) -> Result<String> {
    let salt = random_key()?;
    Ok(serde_json::to_string(&Identity {
        user_id: id,
        auth_key: random_key()?,
        secret_key: random_key()?,
        password_hash: password_hash(&salt, pass),
        salt,
    })?)
}
fn wal_bytes(p: &Path) -> Result<Vec<u8>> {
    match fs::read(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        other => Ok(other?),
    }
}
fn snapshot(source: &Path, target: &Path) -> Result<()> {
    let wal = source.with_extension("sqlite-wal");
    let journal = wal_bytes(&wal)?;
    let bytes = fs::read(source)?;
    ensure!(
        journal == wal_bytes(&wal)? && bytes == fs::read(source)? && journal == wal_bytes(&wal)?,
        "source changing, retry when idle"
    );
    fs::write(target, bytes)?;
    if !journal.is_empty() {
        fs::write(target.with_extension("sqlite-wal"), journal)?;
    }
    Ok(())
}
fn verify(db: &Connection) -> Result<()> {
    ensure!(
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r
            .get::<_, i32>(0))?
            == 0,
        "busy staging database"
    );
    ensure!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))? == "ok",
        "invalid staging database"
    );
    Ok(())
}
pub fn stage(config: &Config, root: &Path, slot: &str, code: Option<&str>) -> Result<PathBuf> {
    ensure!(
        matches!(slot, "slot-0" | "slot-1" | "slot-2" | "slot-3")
            || slot
                .strip_prefix("account-")
                .is_some_and(|c| c.len() == 9 && c.bytes().all(|b| b.is_ascii_digit())),
        "invalid slot"
    );
    let base = root.join("mobile-export");
    fs::create_dir_all(&base)?;
    let tmp = tempfile::Builder::new().prefix("phone-").tempdir_in(base)?;
    let hot = tmp.path().join("saves/saves");
    let cold = tmp.path().join("saves/audit");
    fs::create_dir_all(&hot)?;
    fs::create_dir_all(&cold)?;
    let name = format!("{slot}.sqlite");
    let source = config
        .business
        .slots
        .iter()
        .find(|s| s.name == slot)
        .map_or_else(|| config.runtime.saves.join(&name), |s| s.hot.clone());
    let target = hot.join(&name);
    snapshot(&source, &target)?;
    // Start with an empty audit database. Never copy private receipts to the export.
    let scratch = tempfile::tempdir_in(tmp.path())?;
    lsg_store::create_account(
        &scratch.path().join("empty.sqlite"),
        &cold.join(&name),
        &json!({}),
    )?;
    scratch.close()?;
    let original = Connection::open(&target)?;
    let rev = revision(&original)?;
    ensure!(
        !original.query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE delivered=0)",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "undelivered audit"
    );
    fs::write(
        target.with_extension("complete.json"),
        serde_json::to_vec(&json!({"schema":2,"revision":rev,"cold":name}))?,
    )?;
    if let Some(code) = code {
        ensure!(
            slot == "slot-0" && code.len() == 9 && canonical_code(code)? == code,
            "invalid new friend code"
        );
        let number = code.parse::<u64>()?;
        let state = lsg_store::state(&original)?;
        let game = &state["userGame"][0];
        let id = game["userId"].as_u64().context("support user")?;
        ensure!(
            number != 0
                && number != id
                && game["friendCode"].as_str().is_some_and(|old| old != code)
                && game["lv"].as_i64().is_some_and(|lv| lv > 0),
            "unexpected support identity"
        );
        ensure!(
            state["userSupportDeck"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
                && state["userSvtLeader"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty()),
            "missing support"
        );
        let old: Identity =
            serde_json::from_str(&metadata(&original, "a23:identity")?.context("identity")?)?;
        ensure!(old.user_id == id);
        let mut pass = password()?;
        while password_hash(&old.salt, &pass) == old.password_hash {
            pass = password()?;
        }
        original.execute_batch("PRAGMA secure_delete=ON; DELETE FROM metadata WHERE k='a23:registration-key' OR k LIKE 'a23:operation:%';")?;
        ensure!(
            original.execute(
                "UPDATE metadata SET v=? WHERE k='a23:identity'",
                [identity(id, &pass)?]
            )? == 1
        );
        original.execute(
            "INSERT OR REPLACE INTO metadata VALUES('a25:support','1')",
            [],
        )?;
        original.execute_batch("VACUUM")?;
        let master = pack::phone_master(
            config
                .business
                .runtime_pack
                .as_deref()
                .context("missing runtime pack")?,
        )?;
        let tables = account::blank(&master, number, code, stamp()?)?;
        let g = &tables["userGame"][0];
        ensure!(
            g["svtKeep"] == 1100 && g["svtEquipKeep"] == 1100,
            "unexpected capacity"
        );
        let file = format!("account-{code}.sqlite");
        let path = hot.join(&file);
        lsg_store::create_account(&path, &cold.join(&file), &tables)?;
        let db = Connection::open(path)?;
        db.execute(
            "INSERT INTO metadata(k,v) VALUES('a23:identity',?),('a25:primary','1'),(?,?)",
            (
                identity(number, &password()?)?,
                tutorial_completion::STAGE,
                serde_json::to_string(&tutorial_completion::blank_stage())?,
            ),
        )?;
        verify(&db)?;
    }
    verify(&original)?;
    drop(original);
    Ok(tmp.keep())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_password_format() -> Result<()> {
        let a = password()?;
        assert_eq!(a.len(), 12);
        assert!(a.bytes().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(a, password()?);
        Ok(())
    }
}
