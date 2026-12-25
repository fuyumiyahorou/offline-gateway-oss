//! One authenticated HTTP exchange under both gateways' exclusive locks.
use anyhow::{Context, Result, bail, ensure};
use lsg_config::Config;
use ring::aead::{self, Aad, LessSafeKey, Nonce, UnboundKey};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    io::{Read, Write},
    net::{SocketAddrV4, TcpListener, TcpStream},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;

pub(crate) const LIMIT: usize = 64 * 1024 * 1024;
#[derive(Debug, PartialEq)]
pub(crate) struct Save {
    user: i64,
    pub(crate) revision: i64,
}

pub(crate) fn inspect(path: &Path) -> Result<Save> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    ensure!(
        db.query_row("pragma integrity_check", [], |r| r.get::<_, String>(0))? == "ok",
        "integrity_check"
    );
    let state = lsg_store::state(&db)?;
    ensure!(
        state["battle"]
            .as_array()
            .context("missing battle")?
            .is_empty(),
        "unfinished battle"
    );
    let user = state["userGame"][0]["userId"].as_i64().context("userId")?;
    let identity: String =
        db.query_row("SELECT v FROM metadata WHERE k='a23:identity'", [], |r| {
            r.get(0)
        })?;
    ensure!(
        serde_json::from_str::<serde_json::Value>(&identity)?["user_id"].as_i64() == Some(user),
        "userId mismatch within save"
    );
    let revision = db
        .query_row("select v from metadata where k='revision'", [], |r| {
            r.get::<_, String>(0)
        })?
        .parse()?;
    ensure!(user > 0 && revision >= 0, "invalid save");
    ensure!(
        !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM outbox WHERE delivered=0)",
            [],
            |r| r.get::<_, bool>(0)
        )?,
        "pending audit events; finish local delivery before sync"
    );
    Ok(Save { user, revision })
}

pub(crate) fn decision(pc: &Save, phone: &Save, mode: u8) -> Result<u8> {
    ensure!(pc.user == phone.user, "userId mismatch");
    ensure!(matches!(mode, 0..=2 | 4 | 5), "invalid direction");
    if pc.revision == phone.revision {
        return Ok(0);
    }
    let newer = if pc.revision > phone.revision { 1 } else { 2 };
    ensure!(
        mode == 0 || mode == newer || mode > 3,
        "older revision blocked"
    );
    Ok(if mode > 3 { mode - 3 } else { newer })
}

pub(crate) struct Slot<'a> {
    pub(crate) hot: &'a Path,
    pub(crate) bookmarks: &'a Path,
    pub(crate) name: &'a str,
}
impl Slot<'_> {
    pub(crate) fn snapshot(&self) -> Result<(Save, Vec<u8>)> {
        let db = Connection::open_with_flags(self.hot, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        ensure!(
            db.query_row("pragma wal_checkpoint(truncate)", [], |r| r
                .get::<_, i32>(0))?
                == 0,
            "busy WAL"
        );
        drop(db);
        ensure!(fs::metadata(self.hot)?.len() < (LIMIT - 64) as u64);
        Ok((inspect(self.hot)?, fs::read(self.hot)?))
    }
    pub(crate) fn stage(&self, data: &[u8]) -> Result<(Save, TempDir)> {
        // Keep temporary SQLite WAL and SHM files inside the same disposable directory.
        let dir = tempfile::tempdir_in(self.hot.parent().context("slot")?)?;
        let path = dir.path().join("incoming.sqlite");
        fs::write(&path, data)?;
        Ok((inspect(&path)?, dir))
    }
    pub(crate) fn install(&self, old: &Save, new: &Save, file: TempDir) -> Result<()> {
        ensure!(&inspect(self.hot)? == old, "destination changed");
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let backup = self
            .bookmarks
            .join(format!("{}-sync-{stamp}.sqlite", self.name));
        lsg_store::bookmark(self.hot, &backup)?;
        ensure!(&inspect(&backup)? == old);
        // Let SQLite commit or roll back the entire replacement, including WAL pages.
        let mut source = Connection::open_with_flags(
            file.path().join("incoming.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        // outbox sequence numbers identify receipts in the device-local cold DB.
        // Importing a shorter queue would reuse those keys on the next login.
        preserve_local_outbox(self.hot, &mut source)?;
        let mut target = Connection::open_with_flags(self.hot, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        target.pragma_update(None, "synchronous", "FULL")?;
        rusqlite::backup::Backup::new(&source, &mut target)?.run_to_completion(
            256,
            Duration::ZERO,
            None,
        )?;
        drop(target);
        drop(source);
        ensure!(
            &inspect(self.hot)? == new,
            "post-write verification failed; restore {backup:?}"
        );
        println!(
            "bookmark {backup:?}, revision {} -> {}, integrity_check ok",
            old.revision, new.revision
        );
        Ok(())
    }
}

fn preserve_local_outbox(hot: &Path, staged: &mut Connection) -> Result<()> {
    let local = lsg_store::readonly(hot)?;
    let mut query = local
        .prepare("SELECT sequence,revision,payload,delivered FROM outbox ORDER BY sequence")?;
    let mut rows = query.query([])?;
    let tx = staged.transaction()?;
    tx.execute("DELETE FROM outbox", [])?;
    {
        let mut insert =
            tx.prepare("INSERT INTO outbox(sequence,revision,payload,delivered) VALUES(?,?,?,1)")?;
        while let Some(row) = rows.next()? {
            ensure!(row.get::<_, i64>(3)? == 1, "pending local audit");
            insert.execute(rusqlite::params![
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

fn send(s: &mut TcpStream, key: &LessSafeKey, response: bool, mut data: Vec<u8>) -> Result<()> {
    let header = if response {
        "HTTP/1.1 200 OK"
    } else {
        "POST /sync HTTP/1.1\r\nHost: companion"
    };
    let mut iv = [0; 12];
    getrandom::fill(&mut iv).map_err(|_| anyhow::anyhow!("random nonce"))?;
    let nonce = Nonce::assume_unique_for_key(iv);
    key.seal_in_place_append_tag(nonce, Aad::from([response as u8]), &mut data)
        .map_err(|_| anyhow::anyhow!("encrypt"))?;
    write!(
        s,
        "{header}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        data.len() + iv.len()
    )?;
    s.write_all(&iv)?;
    s.write_all(&data)?;
    Ok(())
}
fn receive(s: &mut TcpStream, key: &LessSafeKey, response: bool) -> Result<Vec<u8>> {
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        ensure!(header.len() < 1024);
        let mut b = [0];
        s.read_exact(&mut b)?;
        header.push(b[0]);
    }
    let header = std::str::from_utf8(&header)?;
    ensure!(header.starts_with(if response {
        "HTTP/1.1 200 OK\r\n"
    } else {
        "POST /sync HTTP/1.1\r\n"
    }));
    let size: usize = header
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .context("length")?
        .parse()?;
    ensure!((29..=LIMIT).contains(&size));
    let mut iv = [0; 12];
    s.read_exact(&mut iv)?;
    let mut data = vec![0; size - 12];
    s.read_exact(&mut data)?;
    let len = key
        .open_in_place(
            Nonce::assume_unique_for_key(iv),
            Aad::from([response as u8]),
            &mut data,
        )
        .map_err(|_| anyhow::anyhow!("authentication failed"))?
        .len();
    data.truncate(len);
    Ok(data)
}

/// Called under gateway.lock. Never require a matching desktop user or import a probe.
pub fn upgrade_backup(config: &Config, base: &Path) -> Result<()> {
    ensure!(config.business.enabled && !config.business.slots.is_empty());
    let dest = base.join("upgrade-backup");
    fs::create_dir(&dest)?;
    let mut remaining = std::collections::BTreeSet::new();
    for entry in fs::read_dir(&config.runtime.saves)? {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "sqlite") {
            remaining.insert(path);
        }
    }
    for item in &lsg_server::business::Gateway::published_slots(config)? {
        let name = item
            .hot
            .file_stem()
            .and_then(|s| s.to_str())
            .context("slot")?;
        ensure!(
            matches!(name, "slot-0" | "slot-1" | "slot-2" | "slot-3")
                || name
                    .strip_prefix("account-")
                    .is_some_and(|s| s.len() == 9 && s.bytes().all(|b| b.is_ascii_digit()))
        );
        ensure!(
            remaining.remove(&item.hot) && !item.hot.is_symlink() && item.cold.is_file(),
            "missing or duplicate slot"
        );
        let slot = Slot {
            hot: &item.hot,
            bookmarks: &config.runtime.bookmarks,
            name,
        };
        let (identity, data) = slot.snapshot()?;
        let target = dest.join(format!("{name}.phone.sqlite"));
        let mut file = fs::File::create_new(&target)?;
        file.write_all(&data)?;
        file.sync_all()?;
        drop(file);
        ensure!(inspect(&target)? == identity);
    }
    ensure!(remaining.is_empty(), "unconfigured save detected");
    Ok(())
}

pub(crate) fn sync_path(config: &Config, name: &str) -> Result<std::path::PathBuf> {
    let fixed = name
        .strip_prefix("slot-")
        .is_some_and(|s| s.parse::<u32>().is_ok() && s.bytes().all(|b| b.is_ascii_digit()));
    let dynamic = name
        .strip_prefix("account-")
        .is_some_and(|s| s.len() == 9 && s.bytes().all(|b| b.is_ascii_digit()));
    ensure!(fixed || dynamic, "invalid slot name");
    let expected = config.runtime.saves.join(format!("{name}.sqlite"));
    let entries = if fixed {
        config.business.slots.clone()
    } else {
        lsg_server::business::Gateway::published_slots(config)?
    };
    let item = entries
        .into_iter()
        .find(|s| s.hot == expected)
        .context("unknown slot")?;
    ensure!(
        item.hot.is_file()
            && !item.hot.is_symlink()
            && item.cold.is_file()
            && !item.cold.is_symlink(),
        "incomplete save"
    );
    if dynamic {
        let marker = item.hot.with_extension("complete.json");
        ensure!(
            marker.is_file() && !marker.is_symlink(),
            "unpublished account"
        );
        lsg_store::open_pair(&item.hot, &item.cold)?;
    }
    Ok(item.hot)
}

#[test]
fn sync_accepts_only_published_dynamic_accounts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut c = Config::load(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../config.example.toml")
            .canonicalize()?,
    )?;
    c.runtime.saves = dir.path().join("saves");
    c.runtime.audit = dir.path().join("audit");
    fs::create_dir_all(&c.runtime.saves)?;
    fs::create_dir_all(&c.runtime.audit)?;
    let name = "account-000000004";
    let hot = c.runtime.saves.join(format!("{name}.sqlite"));
    let cold = c.runtime.audit.join(format!("{name}.sqlite"));
    assert!(sync_path(&c, name).is_err());
    lsg_store::create_account(
        &hot,
        &cold,
        &serde_json::json!({"userGame":[{"userId":4}],"battle":[]}),
    )?;
    assert_eq!(sync_path(&c, name)?, hot);
    for bad in [
        "account-4",
        "../account-000000004",
        "slot-+1",
        "account-000000005",
    ] {
        assert!(sync_path(&c, bad).is_err());
    }
    Ok(())
}
pub fn run(config: &Config, listen: bool) -> Result<()> {
    ensure!(config.business.enabled);
    let mut args = std::env::args().skip(3);
    let addr: SocketAddrV4 = args.next().context("address")?.parse()?;
    ensure!(addr.ip().is_private() || addr.ip().is_loopback());
    let name = args.next().context("slot")?;
    let hot = sync_path(config, &name)?;
    let slot = Slot {
        hot: &hot,
        bookmarks: &config.runtime.bookmarks,
        name: &name,
    };
    let mut secret = String::new();
    std::io::stdin().read_line(&mut secret)?;
    let secret = secret.trim();
    ensure!(secret.len() == 32 && secret.is_ascii());
    let mut raw = [0; 16];
    for (i, b) in raw.iter_mut().enumerate() {
        *b = u8::from_str_radix(&secret[i * 2..i * 2 + 2], 16)?;
    }
    let key = LessSafeKey::new(UnboundKey::new(&aead::AES_128_GCM, &raw).unwrap());
    let (local, mut bytes) = slot.snapshot()?;
    let timeout = Duration::from_secs(30);
    let mut stream = if listen {
        let socket = TcpListener::bind(addr)?;
        println!("listening");
        let (stream, peer) = socket.accept()?;
        ensure!(matches!(peer.ip(),std::net::IpAddr::V4(ip) if ip.is_private()||ip.is_loopback()));
        stream
    } else {
        TcpStream::connect_timeout(&addr.into(), timeout)?
    };
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    if listen {
        let request = receive(&mut stream, &key, false)?;
        let reply = (|| -> Result<Vec<u8>> {
            let (pc, file) = slot.stage(&request[1..])?;
            let action = decision(&pc, &local, request[0])?;
            if action == 1 {
                slot.install(&local, &pc, file)?
            }
            if action != 2 {
                bytes.clear()
            }
            bytes.insert(0, action);
            Ok(bytes)
        })();
        match reply {
            Ok(data) => send(&mut stream, &key, true, data)?,
            Err(e) => {
                send(&mut stream, &key, true, format!("!{e}").into_bytes())?;
                return Err(e);
            }
        }
    } else {
        let direction = args.next();
        let backup = direction.as_deref() == Some("backup-only");
        let mut mode = match direction.as_deref() {
            // Old listeners skip equal revisions. Send a disposable probe with a
            // distinct revision and force only the phone-to-PC direction.
            Some("backup-only") => {
                let (_, temp) = slot.stage(&bytes)?;
                let path = temp.path().join("incoming.sqlite");
                let probe = Connection::open(&path)?;
                probe.execute(
                    "UPDATE metadata SET v=? WHERE k='revision'",
                    [i64::MAX.to_string()],
                )?;
                probe.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")?;
                drop(probe);
                bytes = fs::read(path)?;
                5
            }
            Some("auto") => 0,
            Some("push-to-phone") => 1,
            Some("pull-from-phone") => 2,
            _ => bail!("direction"),
        };
        if let Some(flag) = args.next() {
            ensure!(flag == "--confirm-rollback" && !backup && mode != 0);
            mode += 3;
        }
        bytes.insert(0, mode);
        send(&mut stream, &key, false, bytes)?;
        let reply = receive(&mut stream, &key, true)?;
        if backup {
            ensure!(
                reply.first() == Some(&2),
                "phone did not provide a snapshot"
            );
            let (phone, _temp) = slot.stage(&reply[1..])?;
            ensure!(phone.user == local.user, "unexpected backup identity");
            let dest = config.runtime.root.join(format!("{name}.phone.sqlite"));
            let mut out = fs::File::create_new(&dest)?;
            out.write_all(&reply[1..])?;
            out.sync_all()?;
            drop(out);
            ensure!(inspect(&dest)? == phone, "backup verification failed");
            println!("verified phone snapshot revision {}", phone.revision);
            return Ok(());
        }
        match reply[0] {
            0 => println!("same revision; no sync"),
            1 => println!(
                "phone verified revision {}, bookmark created, integrity_check ok",
                local.revision
            ),
            2 => {
                let (phone, file) = slot.stage(&reply[1..])?;
                ensure!(decision(&local, &phone, mode)? == 2);
                slot.install(&local, &phone, file)?;
            }
            _ => bail!("{}", String::from_utf8_lossy(&reply[1..])),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn next_local_login_never_reuses_a_cold_receipt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("local.sqlite");
        let mut local = Connection::open(&path)?;
        let mut staged = Connection::open_in_memory()?;
        let mut cold = Connection::open_in_memory()?;
        cold.execute_batch(
            "CREATE TABLE a23_audit_events(event_key TEXT UNIQUE,revision INTEGER,payload TEXT)",
        )?;
        for db in [&local, &staged] {
            db.execute_batch("CREATE TABLE outbox(sequence INTEGER PRIMARY KEY,revision INTEGER,payload TEXT,delivered INTEGER DEFAULT 0); INSERT INTO outbox VALUES(1,203,'{}',1)")?;
        }
        local.execute("INSERT INTO outbox(revision,payload) VALUES(205,'{}')", [])?;
        assert!(preserve_local_outbox(&path, &mut staged).is_err());
        assert_eq!(lsg_store::flush_audit(&mut local, &mut cold)?, 1);
        preserve_local_outbox(&path, &mut staged)?;
        staged.execute("INSERT INTO outbox(revision,payload) VALUES(207,'{}')", [])?;
        assert_eq!(staged.last_insert_rowid(), 3);
        assert_eq!(lsg_store::flush_audit(&mut staged, &mut cold)?, 1);
        assert_eq!(lsg_store::flush_audit(&mut staged, &mut cold)?, 0);
        Ok(())
    }
    #[test]
    fn revisions_and_identity_are_checked_even_for_explicit_directions() {
        let pc = Save {
            user: 1,
            revision: 9,
        };
        let phone = Save {
            user: 1,
            revision: 10,
        };
        let other = Save {
            user: 2,
            revision: 9,
        };
        for mode in [0, 1, 2, 4, 5] {
            assert!(decision(&pc, &other, mode).is_err());
            assert_eq!(decision(&pc, &pc, mode).unwrap(), 0);
        }
        assert!(decision(&pc, &phone, 1).is_err());
        assert!(decision(&phone, &pc, 2).is_err());
        assert_eq!(decision(&pc, &phone, 0).unwrap(), 2);
        assert_eq!(decision(&phone, &pc, 0).unwrap(), 1);
        assert_eq!(decision(&pc, &phone, 4).unwrap(), 1);
        assert_eq!(decision(&phone, &pc, 5).unwrap(), 2);
    }
}
