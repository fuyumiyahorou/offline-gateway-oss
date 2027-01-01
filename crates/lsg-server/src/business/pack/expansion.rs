//! Creator-built, base-pinned story expansion. Never change the installed master.
use super::*;
use sha2::{Digest, Sha256};
use std::fs;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    story: String,
    base: String,
    delta: String,
    media: Option<String>,
    servant: i64,
    pool: i64,
    pickup: i64,
    collateral: i64,
    extra: i64,
}

fn hash(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn reserve(conn: &Connection, m: &Manifest) -> Result<()> {
    for (kind, id) in [("mstSvt", m.servant), ("mstGachaPickup", m.pickup)] {
        let used: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM main.records WHERE kind=? AND id=?)",
            (kind, rmp_serde::to_vec(&id)?),
            |r| r.get(0),
        )?;
        ensure!(!used, "expansion conflicts with {kind} {id}");
    }
    let bytes: Vec<u8> = conn.query_row(
        "SELECT payload FROM main.records WHERE kind='meta' AND id=?",
        [rmp_serde::to_vec("core")?],
        |r| r.get(0),
    )?;
    let core: Value = rmp_serde::from_slice(&bytes)?;
    for (name, field, id) in [
        ("mstSvt", "id", m.servant),
        ("mstGacha", "id", m.pool),
        ("mstGacha", "pickupId", m.pickup),
        ("mstGacha", "extraGroupId1", m.extra),
        ("mstGacha", "extraGroupId2", m.extra),
        ("mstGachaPickupCollateralGroup", "id", m.collateral),
        ("mstGachaPickupCollateralGroup", "gachaId", m.pool),
    ] {
        ensure!(
            (1..=i64::from(i32::MAX)).contains(&id)
                && !core[name]
                    .as_array()
                    .context("base catalog")?
                    .iter()
                    .any(|r| r[field] == id),
            "expansion conflict: {name}.{field} {id}"
        );
    }
    Ok(())
}

fn validate(conn: &Connection, m: &Manifest) -> Result<()> {
    let value = |table: &str, id: Vec<u8>| -> Result<Value> {
        let bytes: Vec<u8> = conn.query_row(
            "SELECT payload FROM records WHERE kind=? AND id=?",
            (table, id),
            |r| r.get(0),
        )?;
        Ok(rmp_serde::from_slice(&bytes)?)
    };
    let core = value("meta", rmp_serde::to_vec("core")?)?;
    let unique = |table: &str, field: &str, id: i64| -> Result<Value> {
        let mut rows = core[table]
            .as_array()
            .context("missing expansion table")?
            .iter()
            .filter(|r| r[field] == id);
        let row = rows.next().context("missing expansion row")?;
        ensure!(rows.next().is_none(), "duplicate expansion row");
        Ok(row.clone())
    };
    let pool = unique("mstGacha", "id", m.pool)?;
    ensure!(
        pool["pickupId"] == m.pickup
            && pool["extraGroupId1"] == m.extra
            && unique("mstGachaPickupCollateralGroup", "id", m.collateral)?["gachaId"] == m.pool,
        "expansion pool links"
    );
    let svt = value("mstSvt", rmp_serde::to_vec(&m.servant)?)?;
    ensure!(svt[0]["id"] == m.servant, "missing expansion servant");
    let cat = value("meta", rmp_serde::to_vec("summon")?)?;
    let mut matches = cat["pools"]
        .as_array()
        .context("summon pools")?
        .iter()
        .filter(|p| p["gacha_id"] == m.pool);
    let p = matches.next().context("missing expansion pool")?;
    ensure!(
        matches.next().is_none()
            && cat["expansion_pools"] == json!([m.pool])
            && p["pickup_target_svt_id"] == m.servant
            && p["cards"].as_array().is_some_and(|cards| cards
                .iter()
                .any(|c| c["id"] == m.servant && c["weight"].as_u64().unwrap_or(0) > 0)),
        "expansion pickup mismatch"
    );
    Ok(())
}

pub(super) fn open(config: &Config, dir: &Path) -> Result<(Connection, Option<String>)> {
    let base = dir.join("runtime_master.sqlite");
    let conn = Connection::open_with_flags(&base, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut pin = None;
    for story in &config.business.story_mounts {
        let Some(parent) = story.parent() else {
            continue;
        };
        let folder = parent
            .join("expansion")
            .join(story.file_name().context("story name")?);
        if !folder.try_exists()? {
            continue;
        }
        ensure!(
            pin.is_none(),
            "multiple story expansions require a combined catalog"
        );
        let folder = folder.canonicalize()?;
        ensure!(
            folder.starts_with(parent.canonicalize()?),
            "expansion outside story package"
        );
        let local = |name: &str| -> Result<PathBuf> {
            let p = folder.join(name).canonicalize()?;
            ensure!(p.starts_with(&folder), "expansion path escaped");
            Ok(p)
        };
        let m: Manifest = serde_json::from_slice(&fs::read(local("manifest.json")?)?)?;
        ensure!(
            m.format == 1 && hash(&story.join("dlc.json"))? == m.story,
            "story expansion mismatch"
        );
        ensure!(
            hash(&base)? == m.base,
            "base changed: rebuild story expansion and recheck IDs"
        );
        if let Some(expected) = &m.media {
            ensure!(
                hash(&local("media.json")?)? == *expected,
                "asset manifest mismatch"
            );
        }
        reserve(&conn, &m)?;
        let delta = local("delta.sqlite")?;
        ensure!(hash(&delta)? == m.delta, "story expansion digest");
        conn.execute_batch("PRAGMA trusted_schema=OFF")?;
        conn.execute(
            "ATTACH DATABASE ? AS addon",
            [delta.to_str().context("expansion filename")?],
        )?;
        // Keep indexed point reads on both sides. Canonical tables are replaced as a unit.
        conn.execute_batch(
            "
            CREATE TEMP VIEW records AS
            SELECT kind,id,payload FROM addon.records
            UNION ALL SELECT b.kind,b.id,b.payload FROM main.records b
            WHERE NOT EXISTS (SELECT 1 FROM addon.records a WHERE a.kind=b.kind AND a.id=b.id);
            CREATE TEMP VIEW canonical AS
            SELECT name,part,data FROM addon.canonical
            UNION ALL SELECT b.name,b.part,b.data FROM main.canonical b
            WHERE NOT EXISTS (SELECT 1 FROM addon.canonical a WHERE a.name=b.name);
        ",
        )?;
        validate(&conn, &m)?;
        pin = Some(m.delta);
    }
    conn.execute_batch("PRAGMA cache_size=-512; PRAGMA query_only=ON")?;
    Ok((conn, pin))
}
