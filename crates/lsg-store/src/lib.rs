//! One WAL state schema for every origin; append-only cold receipts and atomic imports.
use anyhow::{Context, Result, ensure};
use rusqlite::{
    Connection, OpenFlags, params,
    types::{Value as SqlValue, ValueRef},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

pub mod history;

const HOT_SCHEMA: &str = "
PRAGMA user_version=1;
CREATE TABLE metadata(k TEXT PRIMARY KEY,v TEXT NOT NULL);
CREATE TABLE account_tables(name TEXT PRIMARY KEY,payload TEXT NOT NULL CHECK(json_valid(payload)));
CREATE TABLE counters(k TEXT PRIMARY KEY,v INTEGER NOT NULL);
CREATE TABLE current_aux(table_name TEXT NOT NULL,ordinal INTEGER NOT NULL,cells BLOB NOT NULL,PRIMARY KEY(table_name,ordinal));
CREATE TABLE migration_schema(name TEXT PRIMARY KEY,source_schema TEXT NOT NULL,tier TEXT NOT NULL,row_count INTEGER NOT NULL);
CREATE TABLE outbox(sequence INTEGER PRIMARY KEY,revision INTEGER NOT NULL,payload TEXT NOT NULL,delivered INTEGER NOT NULL DEFAULT 0 CHECK(delivered IN(0,1)));
CREATE TABLE schema_version(version INTEGER PRIMARY KEY,description TEXT NOT NULL);
INSERT INTO schema_version VALUES(1,'unified-account-state');";
const AUX: &[&str] = &[
    "ab_catalog_current",
    "account_native_session",
    "new_tutorial_current_seal",
    "phase_clear_claims",
    "phase_clear_baselines",
    "deferred_level_rewards",
    "deferred_target_level_rewards",
    "deferred_bond_rewards",
];
#[derive(Serialize, Deserialize)]
enum Cell {
    Null,
    Integer(i64),
    Real(u64),
    Text(Vec<u8>),
    Blob(Vec<u8>),
}
impl Cell {
    fn from_ref(value: ValueRef<'_>) -> Self {
        match value {
            ValueRef::Null => Self::Null,
            ValueRef::Integer(v) => Self::Integer(v),
            ValueRef::Real(v) => Self::Real(v.to_bits()),
            ValueRef::Text(v) => Self::Text(v.to_vec()),
            ValueRef::Blob(v) => Self::Blob(v.to_vec()),
        }
    }
}
pub fn readonly(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.execute_batch("PRAGMA query_only=ON")?;
    Ok(db)
}
fn writable(path: &tempfile::TempPath) -> Result<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
    Ok(db)
}
fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
fn copy_rows(
    source: &Connection,
    dest: &Connection,
    name: &str,
    destination: &str,
) -> Result<usize> {
    let mut read = source.prepare(&format!("SELECT * FROM {} ORDER BY rowid", quote(name)))?;
    let columns = read.column_count();
    let statement = format!(
        "INSERT INTO {} VALUES({})",
        quote(destination),
        std::iter::repeat_n("?", columns)
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut write = dest.prepare(&statement)?;
    let mut rows = read.query([])?;
    let mut total = 0;
    while let Some(row) = rows.next()? {
        let values: rusqlite::Result<Vec<SqlValue>> = (0..columns).map(|i| row.get(i)).collect();
        write.execute(rusqlite::params_from_iter(values?))?;
        total += 1;
    }
    Ok(total)
}
fn copy_aux(source: &Connection, dest: &Connection, name: &str) -> Result<usize> {
    let mut s = source.prepare(&format!("SELECT * FROM {} ORDER BY rowid", quote(name)))?;
    let columns = s.column_count();
    let mut rows = s.query([])?;
    let mut total = 0;
    let mut insert = dest.prepare("INSERT INTO current_aux VALUES(?,?,?)")?;
    while let Some(row) = rows.next()? {
        let values: rusqlite::Result<Vec<_>> = (0..columns)
            .map(|i| row.get_ref(i).map(Cell::from_ref))
            .collect();
        insert.execute(params![
            name,
            i64::try_from(total)?,
            rmp_serde::to_vec(&values?)?
        ])?;
        total += 1;
    }
    Ok(total)
}
pub struct Imported {
    pub revision: i64,
    pub hot_bytes: u64,
    pub cold_rows: BTreeMap<String, usize>,
    pub seconds: f64,
}
/// Destinations are published only after both databases commit, checkpoint and fsync.
/// A partially published pair is refused by `open_pair` until the completion marker exists.
pub fn import(source: &Path, hot: &Path, cold: &Path) -> Result<Imported> {
    ensure!(
        !hot.exists() && !cold.exists() && hot != cold,
        "fresh, separate import destinations required"
    );
    let start = Instant::now();
    let input = readonly(source)?;
    input.execute_batch("BEGIN")?;
    let hot_parent = hot.parent().context("hot parent")?;
    let cold_parent = cold.parent().context("cold parent")?;
    std::fs::create_dir_all(hot_parent)?;
    std::fs::create_dir_all(cold_parent)?;
    let hot_tmp = tempfile::NamedTempFile::new_in(hot_parent)?.into_temp_path();
    let cold_tmp = tempfile::NamedTempFile::new_in(cold_parent)?.into_temp_path();
    let hot_db = writable(&hot_tmp)?;
    let cold_db = writable(&cold_tmp)?;
    hot_db.execute_batch("BEGIN IMMEDIATE")?;
    hot_db.execute_batch(HOT_SCHEMA)?;
    cold_db.execute_batch("BEGIN IMMEDIATE; PRAGMA user_version=1")?;
    cold_db
        .execute_batch("CREATE TABLE a23_metadata_history(k TEXT PRIMARY KEY,v TEXT NOT NULL)")?;
    let mut statement=input.prepare("SELECT name,sql FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?;
    let tables: Vec<(String, String)> = statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut cold_rows = BTreeMap::new();
    for (name, sql) in &tables {
        let (tier, count) = match name.as_str() {
            "metadata" => {
                let mut read = input.prepare("SELECT k,v FROM metadata ORDER BY rowid")?;
                let mut count = 0;
                for row in
                    read.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                {
                    let (k, v) = row?;
                    if k.starts_with("shared_owned_event_ack:") {
                        cold_db.execute(
                            "INSERT INTO a23_metadata_history VALUES(?,?)",
                            params![k, v],
                        )?;
                    } else {
                        hot_db.execute("INSERT INTO metadata VALUES(?,?)", params![k, v])?;
                    }
                    count += 1;
                }
                ("split", count)
            }
            "account_tables" => ("hot", copy_rows(&input, &hot_db, name, name)?),
            "ab_counter" => ("hot", copy_rows(&input, &hot_db, name, "counters")?),
            n if AUX.contains(&n) => ("hot", copy_aux(&input, &hot_db, name)?),
            _ => {
                cold_db.execute_batch(sql)?;
                let count = copy_rows(&input, &cold_db, name, name)?;
                cold_rows.insert(name.clone(), count);
                ("cold", count)
            }
        };
        hot_db.execute(
            "INSERT INTO migration_schema VALUES(?,?,?,?)",
            params![name, sql, tier, i64::try_from(count)?],
        )?;
    }
    cold_db.execute_batch("CREATE TABLE a23_audit_events(sequence INTEGER PRIMARY KEY,event_key TEXT NOT NULL UNIQUE,revision INTEGER NOT NULL,payload TEXT NOT NULL CHECK(json_valid(payload)))")?;
    let mut protected: Vec<_> = cold_rows.keys().cloned().collect();
    protected.push("a23_audit_events".into());
    protected.push("a23_metadata_history".into());
    for name in &protected {
        for op in ["UPDATE", "DELETE"] {
            cold_db.execute_batch(&format!("CREATE TRIGGER {} BEFORE {op} ON {} BEGIN SELECT RAISE(ABORT,'append-only audit'); END",quote(&format!("a23_deny_{op}_{name}")),quote(name)))?;
        }
    }
    for db in [&hot_db, &cold_db] {
        db.execute_batch("COMMIT")?;
        let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        anyhow::ensure!(busy == 0, "staged database checkpoint busy");
    }
    let revision: i64 = hot_db.query_row(
        "SELECT CAST(v AS INTEGER) FROM metadata WHERE k='revision'",
        [],
        |r| r.get(0),
    )?;
    hot_db.close().map_err(|(_, e)| e)?;
    cold_db.close().map_err(|(_, e)| e)?;
    let hot_bytes = publish_pair(hot_tmp, cold_tmp, hot, cold, revision)?;
    Ok(Imported {
        revision,
        hot_bytes,
        cold_rows,
        seconds: start.elapsed().as_secs_f64(),
    })
}
/// Publish two closed SQLite snapshots without replacing any existing file.
/// The completion marker is installed last, using the destination paths.
pub fn publish_pair(
    hot_tmp: tempfile::TempPath,
    cold_tmp: tempfile::TempPath,
    hot: &Path,
    cold: &Path,
    revision: i64,
) -> Result<u64> {
    let hot_parent = hot.parent().context("save directory")?;
    for path in [&hot_tmp, &cold_tmp] {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?
            .sync_all()?;
    }
    // Only guard files published by this attempt.
    let publish = |source: tempfile::TempPath, dest: &Path| -> Result<tempfile::TempPath> {
        lsg_files::publish(source, dest)
            .with_context(|| format!("publish database {}", dest.display()))?;
        Ok(tempfile::TempPath::try_from_path(dest)?)
    };
    let hot_bytes = std::fs::metadata(&hot_tmp)?.len();
    let mut hot_guard = publish(hot_tmp, hot)?;
    let mut cold_guard = publish(cold_tmp, cold)?;
    let complete = hot.with_extension("complete.json");
    let marker = if hot.file_name() == cold.file_name()
        && cold.parent().and_then(Path::file_name) == Some("audit".as_ref())
        && hot.parent().and_then(Path::parent) == cold.parent().and_then(Path::parent)
    {
        json!({"schema":2,"revision":revision,"cold":cold.file_name().and_then(|n|n.to_str()).context("audit filename")?})
    } else {
        json!({"schema":1,"revision":revision,"cold":cold.canonicalize()?})
    };
    let mut file = tempfile::NamedTempFile::new_in(hot_parent)?;
    use std::io::Write;
    file.write_all(&serde_json::to_vec(&marker)?)?;
    file.as_file().sync_all()?;
    lsg_files::publish(file.into_temp_path(), &complete)
        .context("publish account completion marker")?;
    hot_guard.disable_cleanup(true);
    cold_guard.disable_cleanup(true);
    Ok(hot_bytes)
}
pub fn open_pair(hot: &Path, cold: &Path) -> Result<(Connection, Connection)> {
    let marker: Value =
        serde_json::from_slice(&std::fs::read(hot.with_extension("complete.json"))?)?;
    ensure!(
        (marker["schema"] == 1 && marker["cold"] == serde_json::to_value(cold.canonicalize()?)?)
            || (marker["schema"] == 2
                && hot.file_name() == cold.file_name()
                && cold.parent().and_then(Path::file_name) == Some("audit".as_ref())
                && hot.parent().and_then(Path::parent) == cold.parent().and_then(Path::parent)
                && marker["cold"].as_str() == cold.file_name().and_then(|n| n.to_str())
                && cold
                    .canonicalize()?
                    .starts_with(cold.parent().context("audit")?.canonicalize()?)),
        "incomplete import pair"
    );
    let hot = Connection::open_with_flags(hot, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let cold = Connection::open_with_flags(cold, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    hot.execute_batch("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA cache_size=-256; PRAGMA mmap_size=67108864")?;
    cold.execute_batch("PRAGMA synchronous=FULL; PRAGMA cache_size=-256")?;
    Ok((hot, cold))
}
/// New accounts enter the same schema publication path as retained imports.
pub fn create_account(hot: &Path, cold: &Path, tables: &Value) -> Result<Imported> {
    ensure!(
        tables
            .as_object()
            .is_some_and(|t| t.values().all(Value::is_array)),
        "account table arrays required"
    );
    let parent = hot.parent().context("account directory")?;
    std::fs::create_dir_all(parent)?;
    let stage = tempfile::tempdir_in(parent)?;
    let source = stage.path().join("birth.sqlite");
    let db = Connection::open(&source)?;
    db.execute_batch("CREATE TABLE metadata(k TEXT PRIMARY KEY,v TEXT NOT NULL);INSERT INTO metadata VALUES('revision','0');CREATE TABLE account_tables(name TEXT PRIMARY KEY,payload TEXT NOT NULL);CREATE TABLE ab_counter(k TEXT PRIMARY KEY,v INTEGER NOT NULL);BEGIN IMMEDIATE;")?;
    for (name, rows) in tables.as_object().context("tables")? {
        db.execute(
            "INSERT INTO account_tables VALUES(?,?)",
            params![name, serde_json::to_string(rows)?],
        )?;
    }
    db.execute_batch("COMMIT")?;
    drop(db);
    import(&source, hot, cold)
}
pub fn state(db: &Connection) -> Result<Value> {
    let mut tables = serde_json::Map::new();
    let mut s = db.prepare("SELECT name,payload FROM account_tables ORDER BY name")?;
    for row in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (name, payload) = row?;
        tables.insert(name, serde_json::from_str(&payload)?);
    }
    Ok(Value::Object(tables))
}
pub fn summary(db: &Connection) -> Result<Value> {
    let tables = state(db)?;
    let game = tables["userGame"]
        .as_array()
        .and_then(|a| a.first())
        .context("userGame")?;
    let items = tables["userItem"].as_array().context("userItem")?;
    let item = |id: u64| {
        items
            .iter()
            .filter(|r| r["itemId"].as_u64() == Some(id))
            .map(|r| r["num"].as_i64().unwrap_or(0))
            .sum::<i64>()
    };
    let size = |name: &str| tables[name].as_array().map_or(0, Vec::len);
    let quest = tables["userQuest"]
        .as_array()
        .context("userQuest")?
        .iter()
        .filter(|r| r["clearNum"].as_i64().unwrap_or(0) > 0)
        .count();
    Ok(
        json!({"revision":db.query_row("SELECT CAST(v AS INTEGER) FROM metadata WHERE k='revision'",[],|r|r.get::<_,i64>(0))?,"userGame":game,"currencies":{"stone":game["stone"],"paid_stone":game["chargeStone"],"ticket":item(4001),"qp":game["qp"],"mana":game["mana"],"rare_mana":game["rarePri"]},"userSvt_count":size("userSvt"),"userEquip_count":size("userEquip"),"quest_cleared_count":quest,"present_box_count":size("userPresentBox"),"table_counts":tables.as_object().context("tables")?.iter().map(|(k,v)|(k.clone(),json!(v.as_array().map_or(0,Vec::len)))).collect::<serde_json::Map<_,_>>()}),
    )
}
pub fn inventory_summary(
    db: &Connection,
    master: &Value,
    exclude_bond_equips: bool,
) -> Result<Value> {
    let state = state(db)?;
    let game = &state["userGame"][0];
    let owner = game["userId"].as_u64().context("owner")?;
    let mut svts = BTreeMap::new();
    for row in master["mstSvt"].as_array().context("mstSvt")? {
        svts.insert(row["id"].as_u64().context("master svt id")?, row);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut result = serde_json::Map::new();
    for table in ["userSvt", "userSvtStorage"] {
        let (mut total, mut servant, mut equip, mut excluded) = (0, 0, 0, 0);
        for row in state[table].as_array().context("inventory rows")? {
            let id = row["id"].as_u64().context("instance id")?;
            ensure!(
                id > 0 && seen.insert(id) && row["userId"].as_u64() == Some(owner),
                "duplicate instance or inventory ownership"
            );
            let status = row["status"].as_i64().context("inventory status")?;
            ensure!(i32::try_from(status).is_ok(), "status range");
            let svt = svts
                .get(&row["svtId"].as_u64().context("svtId")?)
                .context("master reference")?;
            if status & 4 != 0 {
                continue;
            }
            total += 1;
            let kind = svt["type"].as_i64().context("svt type")?;
            if [1, 2, 3, 7, 12].contains(&kind) {
                servant += 1;
            } else if [6, 8].contains(&kind) {
                let flag = svt["flag"].as_i64().context("svt flag")?;
                if exclude_bond_equips && flag & 4 != 0 {
                    excluded += 1;
                } else {
                    equip += 1;
                }
            }
        }
        result.insert(
            table.into(),
            json!({"total":total,"servant":servant,"equip":equip,"excluded_bond_equips":excluded}),
        );
    }
    Ok(Value::Object(result))
}
fn hash_cell(hash: &mut Sha256, cell: Cell) {
    match cell {
        Cell::Null => hash.update([0]),
        Cell::Integer(v) => {
            hash.update([1]);
            hash.update(v.to_le_bytes());
        }
        Cell::Real(v) => {
            hash.update([2]);
            hash.update(v.to_le_bytes());
        }
        Cell::Text(v) => {
            hash.update([3]);
            hash.update((v.len() as u64).to_le_bytes());
            hash.update(v);
        }
        Cell::Blob(v) => {
            hash.update([4]);
            hash.update((v.len() as u64).to_le_bytes());
            hash.update(v);
        }
    }
}
fn hash_ref(hash: &mut Sha256, cell: ValueRef<'_>) {
    match cell {
        ValueRef::Null => hash.update([0]),
        ValueRef::Integer(v) => {
            hash.update([1]);
            hash.update(v.to_le_bytes());
        }
        ValueRef::Real(v) => {
            hash.update([2]);
            hash.update(v.to_bits().to_le_bytes());
        }
        ValueRef::Text(v) => {
            hash.update([3]);
            hash.update((v.len() as u64).to_le_bytes());
            hash.update(v);
        }
        ValueRef::Blob(v) => {
            hash.update([4]);
            hash.update((v.len() as u64).to_le_bytes());
            hash.update(v);
        }
    }
}
pub fn table_digest(db: &Connection, name: &str) -> Result<(usize, String)> {
    let mut hash = Sha256::new();
    let mut s = db.prepare(&format!(
        "SELECT * FROM {} ORDER BY {}",
        quote(name),
        if name == "metadata" { "k" } else { "rowid" }
    ))?;
    let columns = s.column_count();
    let mut rows = s.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        for i in 0..columns {
            hash_ref(&mut hash, row.get_ref(i)?);
        }
        count += 1;
    }
    Ok((count, format!("{:x}", hash.finalize())))
}
pub fn metadata_digest(hot: &Connection, cold: &Connection) -> Result<(usize, String)> {
    let mut values = BTreeMap::new();
    for (db, table) in [(hot, "metadata"), (cold, "a23_metadata_history")] {
        let mut s = db.prepare(&format!("SELECT k,v FROM {table}"))?;
        for row in s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (k, v) = row?;
            ensure!(values.insert(k, v).is_none(), "metadata migrated twice");
        }
    }
    let mut hash = Sha256::new();
    for (k, v) in &values {
        hash_cell(&mut hash, Cell::Text(k.as_bytes().to_vec()));
        hash_cell(&mut hash, Cell::Text(v.as_bytes().to_vec()));
    }
    Ok((values.len(), format!("{:x}", hash.finalize())))
}
pub fn imported_digest(db: &Connection, name: &str) -> Result<(usize, String)> {
    if name == "ab_counter" {
        return table_digest(db, "counters");
    }
    if !AUX.contains(&name) {
        return table_digest(db, name);
    }
    let mut hash = Sha256::new();
    let mut s = db.prepare("SELECT cells FROM current_aux WHERE table_name=? ORDER BY ordinal")?;
    let mut count = 0;
    for row in s.query_map([name], |r| r.get::<_, Vec<u8>>(0))? {
        let cells: Vec<Cell> = rmp_serde::from_slice(&row?)?;
        for cell in cells {
            hash_cell(&mut hash, cell);
        }
        count += 1;
    }
    Ok((count, format!("{:x}", hash.finalize())))
}
pub struct Bookmark {
    pub seconds: f64,
    pub bytes: u64,
    pub sha256: String,
}
/// Exact, allocation-free comparison of the pinned source and completed backup.
/// Hashing both copies made verification CPU-bound on large account payloads.
fn table_cells_equal(source: &Connection, target: &Connection, name: &str) -> Result<bool> {
    let sql = format!(
        "SELECT * FROM {} ORDER BY {}",
        quote(name),
        if name == "metadata" { "k" } else { "rowid" }
    );
    let mut left = source.prepare(&sql)?;
    let mut right = target.prepare(&sql)?;
    let columns = left.column_count();
    if columns != right.column_count() {
        return Ok(false);
    }
    let mut a = left.query([])?;
    let mut b = right.query([])?;
    loop {
        match (a.next()?, b.next()?) {
            (None, None) => return Ok(true),
            (Some(a), Some(b)) => {
                for index in 0..columns {
                    let same = match (a.get_ref(index)?, b.get_ref(index)?) {
                        (ValueRef::Null, ValueRef::Null) => true,
                        (ValueRef::Integer(a), ValueRef::Integer(b)) => a == b,
                        (ValueRef::Real(a), ValueRef::Real(b)) => a.to_bits() == b.to_bits(),
                        (ValueRef::Text(a), ValueRef::Text(b))
                        | (ValueRef::Blob(a), ValueRef::Blob(b)) => a == b,
                        _ => false,
                    };
                    if !same {
                        return Ok(false);
                    }
                }
            }
            _ => return Ok(false),
        }
    }
}
/// Pin a read transaction, back up every WAL page, verify every SQL cell and integrity, fsync.
pub fn bookmark(hot: &Path, dest: &Path) -> Result<Bookmark> {
    ensure!(!dest.exists(), "bookmark is immutable");
    let start = Instant::now();
    let source = readonly(hot)?;
    source.execute_batch("PRAGMA mmap_size=67108864; PRAGMA cache_size=-512; BEGIN")?;
    // Establish the source snapshot before backup; verification uses the exact same snapshot.
    source.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })?;
    let parent = dest.parent().context("bookmark directory")?;
    std::fs::create_dir_all(parent)?;
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    let mut target = Connection::open(tmp.path())?;
    // This database is unpublished and disposable until verification finishes.
    // One explicit sync_all below persists the completed backup before rename;
    // intermediate SQLite journal/data syncs do not add publication safety.
    target.pragma_update(None, "synchronous", "OFF")?;
    target.pragma_update(None, "journal_mode", "OFF")?;
    {
        let backup = rusqlite::backup::Backup::new(&source, &mut target)?;
        backup.run_to_completion(4096, Duration::ZERO, None)?;
    }
    drop(target);
    let bytes = tmp.as_file().metadata()?.len();
    // The completed writer is closed. Verification reads an immutable backup;
    // hashing and fsync can run during verification. Publication waits for all
    // three, including every SQL cell and the complete SQLite integrity check.
    let sha256 = std::thread::scope(|scope| -> Result<String> {
        let hashing = scope.spawn(|| -> Result<String> {
            use std::io::Read;
            let mut file = std::fs::File::open(tmp.path())?;
            let mut buffer = vec![0; 256 * 1024];
            let mut hash = Sha256::new();
            loop {
                let count = file.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                hash.update(&buffer[..count]);
            }
            Ok(format!("{:x}", hash.finalize()))
        });
        let flushing = scope.spawn(|| tmp.as_file().sync_all());
        // Both checks read the same closed, unpublished file. Each worker owns
        // its SQLite connection. The source transaction remains pinned.
        let open_snapshot = || -> Result<Connection> {
            let target = readonly(tmp.path())?;
            target.execute_batch("PRAGMA mmap_size=67108864; PRAGMA cache_size=-512")?;
            Ok(target)
        };
        let integrity = scope.spawn(move || -> Result<()> {
            let target = open_snapshot()?;
            let result: String = target.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
            ensure!(result == "ok", "bookmark integrity");
            Ok(())
        });
        let verified = (|| -> Result<()> {
            let target = open_snapshot()?;
            let mut schemas = source
                .prepare("SELECT name,sql FROM sqlite_master WHERE type='table' ORDER BY name")?;
            for row in
                schemas.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            {
                let (name, sql) = row?;
                let target_sql: String = target.query_row(
                    "SELECT sql FROM sqlite_master WHERE type='table' AND name=?",
                    [&name],
                    |r| r.get(0),
                )?;
                ensure!(
                    sql == target_sql && table_cells_equal(&source, &target, &name)?,
                    "bookmark table mismatch"
                );
            }
            Ok(())
        })();
        let hashed = hashing
            .join()
            .map_err(|_| anyhow::anyhow!("bookmark hash worker panicked"))?;
        let flushed = flushing
            .join()
            .map_err(|_| anyhow::anyhow!("bookmark fsync worker panicked"))?;
        integrity
            .join()
            .map_err(|_| anyhow::anyhow!("bookmark integrity worker panicked"))??;
        verified?;
        flushed?;
        hashed
    })?;
    lsg_files::publish(tmp.into_temp_path(), dest)?;
    Ok(Bookmark {
        seconds: start.elapsed().as_secs_f64(),
        bytes,
        sha256,
    })
}
/// CAS update and durable outbox form one hot transaction, independent of legacy origin.
pub fn replace_table(
    db: &mut Connection,
    expected_revision: i64,
    name: &str,
    rows: &Value,
    audit: &Value,
) -> Result<i64> {
    ensure!(rows.is_array(), "row list required");
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let revision: i64 = tx.query_row(
        "SELECT CAST(v AS INTEGER) FROM metadata WHERE k='revision'",
        [],
        |r| r.get(0),
    )?;
    ensure!(revision == expected_revision, "revision conflict");
    ensure!(
        tx.execute(
            "UPDATE account_tables SET payload=? WHERE name=?",
            params![
                String::from_utf8(lsg_crypto_codec::json_encode(rows)?)?,
                name
            ]
        )? == 1,
        "unknown table"
    );
    let next = revision + 1;
    tx.execute(
        "UPDATE metadata SET v=? WHERE k='revision'",
        [next.to_string()],
    )?;
    tx.execute(
        "INSERT INTO outbox(revision,payload) VALUES(?,?)",
        params![next, serde_json::to_string(audit)?],
    )?;
    tx.commit()?;
    Ok(next)
}
/// Commit a business operation across tables with a compact, durable receipt.
/// The caller supplies only changed tables; no historical payload is duplicated.
pub fn commit_operation(
    db: &mut Connection,
    expected_revision: i64,
    changes: &serde_json::Map<String, Value>,
    metadata: &BTreeMap<String, String>,
    counters: &BTreeMap<String, i64>,
    audit: &Value,
) -> Result<i64> {
    ensure!(changes.values().all(Value::is_array), "row lists required");
    ensure!(
        serde_json::to_vec(audit)?.len() <= 16384,
        "audit summary too large"
    );
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let revision: i64 = tx.query_row(
        "SELECT CAST(v AS INTEGER) FROM metadata WHERE k='revision'",
        [],
        |r| r.get(0),
    )?;
    ensure!(revision == expected_revision, "revision conflict");
    ensure!(
        !metadata.contains_key("revision"),
        "revision is managed by the store"
    );
    for (name, rows) in changes {
        tx.execute("INSERT INTO account_tables(name,payload) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET payload=excluded.payload",
            params![name, serde_json::to_string(rows)?])?;
    }
    for (key, value) in metadata {
        tx.execute(
            "INSERT INTO metadata(k,v) VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
            params![key, value],
        )?;
    }
    for (key, value) in counters {
        tx.execute(
            "INSERT INTO counters(k,v) VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
            params![key, value],
        )?;
    }
    let next = revision.checked_add(1).context("revision exhausted")?;
    tx.execute(
        "UPDATE metadata SET v=? WHERE k='revision'",
        [next.to_string()],
    )?;
    tx.execute(
        "INSERT INTO outbox(revision,payload) VALUES(?,?)",
        params![next, serde_json::to_string(audit)?],
    )?;
    tx.commit()?;
    Ok(next)
}
/// Crash between cold insert and hot acknowledgement is safe: unique key verifies the replay.
pub fn flush_audit(hot: &mut Connection, cold: &mut Connection) -> Result<usize> {
    let tx = hot.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut s = tx.prepare(
        "SELECT sequence,revision,payload FROM outbox WHERE delivered=0 ORDER BY sequence",
    )?;
    let rows: Vec<(i64, i64, String)> = s
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(s);
    let cold_tx = cold.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    for (sequence, revision, payload) in &rows {
        let key = format!("hot-outbox-{sequence}");
        cold_tx.execute(
            "INSERT OR IGNORE INTO a23_audit_events(event_key,revision,payload) VALUES(?,?,?)",
            params![key, revision, payload],
        )?;
        let prior: (i64, String) = cold_tx.query_row(
            "SELECT revision,payload FROM a23_audit_events WHERE event_key=?",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(
            prior == (*revision, payload.clone()),
            "outbox replay conflict"
        );
    }
    cold_tx.commit()?;
    for (sequence, _, _) in &rows {
        tx.execute("UPDATE outbox SET delivered=1 WHERE sequence=?", [sequence])?;
    }
    tx.commit()?;
    Ok(rows.len())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration_rolls_back_on_marker_collision_and_can_retry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let hot = dir.path().join("saves/account.sqlite");
        let cold = dir.path().join("audit/account.sqlite");
        let marker = hot.with_extension("complete.json");
        std::fs::create_dir_all(hot.parent().unwrap())?;
        std::fs::write(&marker, b"existing")?;
        let tables = json!({"sample":[{"id":1}]});
        assert!(create_account(&hot, &cold, &tables).is_err());
        assert_eq!(std::fs::read(&marker)?, b"existing");
        assert!(!hot.exists() && !cold.exists());
        std::fs::remove_file(marker)?;
        create_account(&hot, &cold, &tables)?;
        assert!(create_account(&hot, &cold, &json!({})).is_err());
        let (db, _) = open_pair(&hot, &cold)?;
        assert_eq!(state(&db)?, tables);
        Ok(())
    }

    #[test]
    fn backup_cell_verification_detects_type_value_and_row_changes() -> Result<()> {
        let source = Connection::open_in_memory()?;
        let target = Connection::open_in_memory()?;
        for db in [&source, &target] {
            db.execute_batch("CREATE TABLE sample(v); INSERT INTO sample VALUES(NULL),(7),(1.25),('same'),(x'73616d65');")?;
        }
        assert!(table_cells_equal(&source, &target, "sample")?);
        for mutation in [
            "UPDATE sample SET v=8 WHERE rowid=2",
            "UPDATE sample SET v=x'73616d65' WHERE rowid=4",
            "DELETE FROM sample WHERE rowid=5",
            "INSERT INTO sample VALUES(9)",
        ] {
            target.execute_batch("SAVEPOINT changed")?;
            target.execute_batch(mutation)?;
            assert!(
                !table_cells_equal(&source, &target, "sample")?,
                "{mutation}"
            );
            target.execute_batch("ROLLBACK TO changed; RELEASE changed")?;
        }
        assert!(table_cells_equal(&source, &target, "sample")?);
        Ok(())
    }
    fn fixture(path: &Path) -> Result<()> {
        let db = Connection::open(path)?;
        db.execute_batch("CREATE TABLE metadata(k TEXT PRIMARY KEY,v TEXT NOT NULL);INSERT INTO metadata VALUES('revision','0');CREATE TABLE account_tables(name TEXT PRIMARY KEY,payload TEXT NOT NULL);INSERT INTO account_tables VALUES('userItem','[]');CREATE TABLE ab_counter(k TEXT PRIMARY KEY,v INTEGER NOT NULL);CREATE TABLE receipts(k TEXT PRIMARY KEY,payload BLOB);INSERT INTO receipts VALUES('old',x'00ff');")?;
        Ok(())
    }
    #[test]
    fn business_commit_is_atomic_and_new_accounts_share_import_schema() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let hot = dir.path().join("hot.sqlite");
        let cold = dir.path().join("cold.sqlite");
        create_account(
            &hot,
            &cold,
            &json!({"userGame":[{"stone":2}],"userItem":[],"userPresentBox":[{"presentId":1}]}),
        )?;
        let (mut db, mut audit) = open_pair(&hot, &cold)?;
        let before = state(&db)?;
        let changes =
            serde_json::from_value(json!({"userGame":[{"stone":3}],"userPresentBox":[]}))?;
        let meta = BTreeMap::from([("operation:test".into(), "receipt".into())]);
        let counts = BTreeMap::from([("claim:test".into(), 1)]);
        assert!(
            commit_operation(
                &mut db,
                1,
                &changes,
                &meta,
                &counts,
                &json!({"kind":"claim"})
            )
            .is_err()
        );
        assert_eq!(state(&db)?, before);
        assert_eq!(
            db.query_row("SELECT count(*) FROM outbox", [], |r| r.get::<_, i64>(0))?,
            0
        );
        assert_eq!(
            commit_operation(
                &mut db,
                0,
                &changes,
                &meta,
                &counts,
                &json!({"kind":"claim"})
            )?,
            1
        );
        assert_eq!(state(&db)?["userGame"][0]["stone"], 3);
        assert_eq!(state(&db)?["userPresentBox"], json!([]));
        assert_eq!(
            db.query_row("SELECT v FROM counters WHERE k='claim:test'", [], |r| r
                .get::<_, i64>(0))?,
            1
        );
        assert_eq!(flush_audit(&mut db, &mut audit)?, 1);
        assert_eq!(flush_audit(&mut db, &mut audit)?, 0);
        assert!(audit.execute("DELETE FROM a23_audit_events", []).is_err());
        let tables: i64 = db.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(tables, 7);
        Ok(())
    }
    #[test]
    fn unified_import_wal_bookmark_cas_and_append_only_outbox() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("source.sqlite");
        let hot = dir.path().join("hot.sqlite");
        let cold = dir.path().join("cold.sqlite");
        fixture(&src)?;
        import(&src, &hot, &cold)?;
        let (mut db, mut audit) = open_pair(&hot, &cold)?;
        replace_table(
            &mut db,
            0,
            "userItem",
            &json!([{"itemId":1,"num":3}]),
            &json!({"reason":"test"}),
        )?;
        assert!(replace_table(&mut db, 0, "userItem", &json!([]), &json!({})).is_err());
        let dest = dir.path().join("bookmark.sqlite");
        let saved = bookmark(&hot, &dest)?;
        assert_eq!(saved.bytes, std::fs::metadata(&dest)?.len());
        assert_eq!(
            saved.sha256,
            lsg_crypto_codec::digest(&std::fs::read(&dest)?)
        );
        assert_eq!(state(&db)?, state(&readonly(&dest)?)?);
        assert!(bookmark(&hot, &dest).is_err());
        assert_eq!(flush_audit(&mut db, &mut audit)?, 1);
        assert_eq!(flush_audit(&mut db, &mut audit)?, 0);
        assert!(
            audit
                .execute("UPDATE receipts SET payload=x'01'", [])
                .is_err()
        );
        assert!(audit.execute("DELETE FROM a23_audit_events", []).is_err());
        assert!(import(&src, &hot, &cold).is_err());
        Ok(())
    }
}
