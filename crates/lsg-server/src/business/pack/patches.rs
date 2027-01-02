//! Trusted local, ordered, read-only patch inputs. All writes go to TEMP.
use super::*;
use axum::body::Bytes;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    id: String,
    order: u32,
    base_pin: String,
    #[serde(default)]
    master_delta: BTreeMap<String, Vec<Value>>,
    #[serde(default)]
    summon_delta: Vec<summon_rules::Pool>,
    #[serde(default)]
    asset_overlay: BTreeMap<String, Asset>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    file: PathBuf,
    sha256: String,
}
#[derive(Clone, Default)]
pub(crate) struct Layer {
    pub(crate) mod_routes: std::collections::BTreeSet<String>,
    pub(crate) skipped_mods: BTreeMap<String, String>,
    pub(crate) mods: Vec<String>,
    pub(crate) economy: BTreeMap<String, i64>,
    pub(crate) files: BTreeMap<String, Bytes>,
    pub(crate) pin: String,
    pub(crate) ids: Vec<String>,
}
pub(super) fn record(conn: &Connection, kind: &str, id: &str) -> Result<Option<Value>> {
    let data: Option<Vec<u8>> = conn
        .query_row(
            "SELECT payload FROM records WHERE kind=? AND id=?",
            (kind, rmp_serde::to_vec(id)?),
            |r| r.get(0),
        )
        .optional()?;
    data.map(|v| Ok(rmp_serde::from_slice(&v)?)).transpose()
}
pub(super) fn put_record(
    conn: &Connection,
    kind: &str,
    key: impl Serialize,
    value: &Value,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO temp.updates VALUES(?,?,?)",
        (
            kind,
            rmp_serde::to_vec(&key)?,
            rmp_serde::to_vec_named(value)?,
        ),
    )?;
    Ok(())
}
fn merge(table: &mut Value, changes: &[Value]) -> Result<()> {
    let rows = table.as_array_mut().context("expected table rows")?;
    let mut ids = BTreeSet::new();
    for item in changes {
        let id = item["id"].as_i64().context("integer row id required")?;
        ensure!(id > 0 && ids.insert(id), "duplicate or invalid patch row");
        let mut found = rows.iter_mut().filter(|v| v["id"] == id);
        if let Some(row) = found.next() {
            ensure!(found.next().is_none(), "ambiguous row key");
            row.as_object_mut()
                .context("row")?
                .extend(item.as_object().context("row patch")?.clone());
        } else {
            rows.push(item.clone());
        }
    }
    Ok(())
}
fn update(conn: &Connection, name: &str, changes: &[Value]) -> Result<()> {
    ensure!(
        name.starts_with("mst")
            && name.bytes().all(|c| c.is_ascii_alphanumeric())
            && !changes.is_empty(),
        "invalid master delta"
    );
    let mut table = record(conn, "table", name)?.context("unknown master table")?;
    merge(&mut table, changes)?;
    put_record(conn, "table", name, &table)?;
    // Dynamic projections and language reloads have separate row sources.
    for source in ["window", "structural"] {
        if let Some(mut view) = record(conn, source, name)? {
            merge(&mut view, changes)?;
            put_record(conn, source, name, &view)?;
        }
    }
    if (name.starts_with("mstShop") || matches!(name, "mstItem" | "mstSetItem"))
        && let Some(mut shop) = record(conn, "meta", "shop")?
        && let Some(rows) = shop.get_mut(name)
    {
        merge(rows, changes)?;
        put_record(conn, "meta", "shop", &shop)?;
    }
    let mut core = record(conn, "meta", "core")?.context("core")?;
    if let Some(rows) = core.get_mut(name) {
        merge(rows, changes)?;
        put_record(conn, "meta", "core", &core)?;
    }
    if let Some((_, field)) = super::GROUP_KEYS.iter().find(|(k, _)| *k == name) {
        ensure!(
            *field == "id",
            "composite group patches require a rebuilt pack"
        );
        for row in changes {
            let id = row["id"].as_i64().context("id")?;
            let item = table
                .as_array()
                .context("table")?
                .iter()
                .find(|r| r["id"] == id)
                .context("delta")?;
            put_record(conn, name, id, &json!([item]))?;
        }
    }
    let mut data = Vec::new();
    let mut stmt = conn.prepare("SELECT data FROM canonical WHERE name=? ORDER BY part")?;
    let mut chunks = stmt.query([name])?;
    while let Some(row) = chunks.next()? {
        data.extend_from_slice(row.get_ref(0)?.as_blob()?);
    }
    if !data.is_empty() {
        let mut view: Value = rmp_serde::from_slice(&data)?;
        merge(&mut view, changes)?;
        data.clear();
        lsg_crypto_codec::master_stream::write_canonical(&mut data, &view)?;
        conn.execute(
            "INSERT OR REPLACE INTO temp.views VALUES(?,0,?)",
            (name, data),
        )?;
    }
    Ok(())
}

pub(super) fn initialize(conn: &Connection) -> Result<()> {
    {
        conn.execute_batch("CREATE TEMP VIEW original AS SELECT * FROM main.records; CREATE TEMP VIEW original_view AS SELECT * FROM main.canonical;")?;
    }
    conn.execute_batch("
 CREATE TEMP TABLE updates(kind TEXT,id BLOB,payload BLOB,PRIMARY KEY(kind,id));
 CREATE TEMP TABLE views(name TEXT PRIMARY KEY,part INTEGER,data BLOB) WITHOUT ROWID;
 CREATE TEMP VIEW records AS SELECT * FROM updates UNION ALL SELECT b.kind,b.id,b.payload FROM original b WHERE NOT EXISTS(SELECT 1 FROM updates a WHERE a.kind=b.kind AND a.id=b.id);
 CREATE TEMP VIEW canonical AS SELECT * FROM views UNION ALL SELECT b.name,b.part,b.data FROM original_view b WHERE NOT EXISTS(SELECT 1 FROM views a WHERE a.name=b.name);")?;
    Ok(())
}
pub(super) fn apply(
    conn: &Connection,
    root: &Path,
    base: &Path,
    addon: Option<&Value>,
) -> Result<Layer> {
    let mut layers = Vec::new();
    let mut names = BTreeSet::new();
    let root = root.canonicalize()?;
    for entry in fs::read_dir(&root)? {
        let dir = entry?.path();
        if !dir.is_dir() || dir.file_name().unwrap().to_string_lossy().starts_with('.') {
            continue;
        }
        let dir = dir.canonicalize()?;
        let p = dir
            .join("patch.json")
            .canonicalize()
            .context("missing patch.json")?;
        ensure!(
            dir.starts_with(&root) && p.starts_with(&dir),
            "patch outside root"
        );
        let raw = fs::read(p)?;
        let m: Manifest = serde_json::from_slice(&raw)?;
        ensure!(
            !m.id.is_empty()
                && m.id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && names.insert(m.id.clone()),
            "duplicate or invalid patch id"
        );
        ensure!(
            !m.master_delta.is_empty() || !m.asset_overlay.is_empty() || !m.summon_delta.is_empty(),
            "empty patch"
        );
        layers.push((m, dir, Sha256::digest(raw)));
    }
    if layers.is_empty() {
        return Ok(Layer::default());
    }
    layers.sort_by(|a, b| a.0.order.cmp(&b.0.order).then(a.0.id.cmp(&b.0.id)));
    let base_pin = super::expansion::hash(base)?;
    initialize(conn)?;
    let mut result = Layer::default();
    let mut pin = Sha256::new();
    for (m, dir, hash) in layers {
        ensure!(m.base_pin == base_pin, "patch {} base mismatch", m.id);
        if let Some(expansion) = addon {
            let k = &expansion["key"];
            for (name, field, index) in [
                ("mstSvt", "id", 1),
                ("mstGacha", "id", 2),
                ("mstGacha", "pickupId", 3),
                ("mstGachaPickup", "id", 3),
                ("mstGachaPickupCollateralGroup", "id", 4),
                ("mstGachaPickupCollateralGroup", "gachaId", 2),
                ("mstGacha", "extraGroupId1", 5),
                ("mstGacha", "extraGroupId2", 5),
            ] {
                if let Some(changes) = m.master_delta.get(name) {
                    ensure!(
                        changes.iter().all(|r| r[field] != k[index]),
                        "patch conflicts with expansion"
                    );
                }
            }
            ensure!(
                m.summon_delta.iter().all(|p| k[2] != p.gacha_id),
                "reserved expansion pool"
            );
        }
        pin.update(hash);
        for (name, changes) in m.master_delta {
            update(conn, &name, &changes)?;
        }
        if !m.summon_delta.is_empty() {
            let mut catalog = record(conn, "meta", "summon")?.context("missing catalog")?;
            let mut ids = BTreeSet::new();
            for pool in m.summon_delta {
                ensure!(ids.insert(pool.gacha_id), "duplicate pool");
                ensure!(
                    record(conn, "meta", "core")?.context("core")?["mstGacha"]
                        .as_array()
                        .context("gacha table")?
                        .iter()
                        .any(|r| r["id"] == pool.gacha_id),
                    "missing pool master"
                );
                let pools = catalog["pools"].as_array_mut().context("pools")?;
                if let Some(v) = pools.iter_mut().find(|r| r["gacha_id"] == pool.gacha_id) {
                    *v = json!(pool)
                } else {
                    pools.push(json!(pool))
                }
            }
            let cat: summon_rules::Catalog = serde_json::from_value(catalog.clone())?;
            cat.validate_pools()?;
            put_record(conn, "meta", "summon", &catalog)?;
        }
        for (route, file) in m.asset_overlay {
            ensure!(
                route.starts_with("/AssetStorages/")
                    && route.split('/').skip(1).all(|s| !s.is_empty()
                        && s != "."
                        && s != ".."
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))),
                "unsafe asset route"
            );
            ensure!(
                file.file
                    .components()
                    .all(|x| matches!(x, std::path::Component::Normal(_))),
                "unsafe patch file"
            );
            let path = dir.join(file.file).canonicalize()?;
            ensure!(path.starts_with(&dir), "asset outside patch");
            let bytes = fs::read(path)?;
            ensure!(
                format!("{:x}", Sha256::digest(&bytes)) == file.sha256,
                "asset digest mismatch"
            );
            result.files.insert(route, Bytes::from(bytes));
        }
        result.ids.push(m.id);
    }
    result.pin = format!("{:x}", pin.finalize());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_layers_update_wire_and_core_without_mutating_base() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("base.sqlite");
        let patches = temp.path().join("patches");
        let db = Connection::open(&file)?;
        db.execute_batch("CREATE TABLE records(kind TEXT,id BLOB,payload BLOB);CREATE TABLE canonical(name TEXT,part INTEGER,data BLOB);")?;
        let rows = json!([{"id":7,"old":1}]);
        for (kind, key, value) in [
            ("table", "mstDemo", rows.clone()),
            ("window", "mstDemo", rows.clone()),
            ("structural", "mstDemo", rows.clone()),
            ("meta", "core", json!({"mstDemo":rows})),
        ] {
            db.execute(
                "INSERT INTO records VALUES(?,?,?)",
                (
                    kind,
                    rmp_serde::to_vec(key)?,
                    rmp_serde::to_vec_named(&value)?,
                ),
            )?;
        }
        db.execute(
            "INSERT INTO canonical VALUES('mstDemo',0,?)",
            [rmp_serde::to_vec_named(&rows)?],
        )?;
        drop(db);
        let pin = super::super::expansion::hash(&file)?;
        let open =
            || Connection::open_with_flags(&file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY);
        for (order, id) in [(3, "a"), (1, "b")] {
            let dir = patches.join(id);
            fs::create_dir_all(&dir)?;
            fs::write(
                dir.join("patch.json"),
                serde_json::to_vec(&json!({"id":id,"order":order,"base_pin":pin,
              "master_delta":{"mstDemo":[{"id":7,"new":order}]}}))?,
            )?;
        }
        let db = open()?;
        let layer = apply(&db, &patches, &file, None)?;
        assert_eq!(layer.ids, ["b", "a"]);
        let expected = json!([{"id":7,"old":1,"new":3}]);
        assert_eq!(record(&db, "meta", "core")?.unwrap()["mstDemo"], expected);
        for source in ["table", "window", "structural"] {
            assert_eq!(record(&db, source, "mstDemo")?.unwrap(), expected);
        }
        let bytes: Vec<u8> = db.query_row("SELECT data FROM canonical", [], |r| r.get(0))?;
        assert_eq!(rmp_serde::from_slice::<Value>(&bytes)?, expected);
        drop(db);
        assert_eq!(record(&open()?, "table", "mstDemo")?.unwrap(), rows);
        assert_eq!(super::super::expansion::hash(&file)?, pin);
        for (base, path, reason) in [
            ("wrong", "test", "base mismatch"),
            (&pin, "../x", "unsafe patch file"),
            (&pin, "asset", "digest mismatch"),
        ] {
            fs::write(patches.join("a/asset"), b"sample")?;
            fs::write(
                patches.join("a/patch.json"),
                serde_json::to_vec(&json!({"id":"a","order":0,"base_pin":base,
              "asset_overlay":{"/AssetStorages/x":{"file":path,"sha256":"bad"}}}))?,
            )?;
            assert!(
                apply(&open()?, &patches, &file, None)
                    .err()
                    .context("unexpected success")?
                    .to_string()
                    .contains(reason)
            );
        }
        Ok(())
    }

    #[test]
    fn short_layout_defaults_aliases_and_external_base() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let config = temp.path().join("config.toml");
        fs::create_dir_all(temp.path().join("data/base"))?;
        let defaults = Config::load(&config)?;
        assert_eq!(defaults.business.economy, "private_boosted");
        assert!(!defaults.runtime.root.exists());
        fs::create_dir(temp.path().join("external"))?;
        for (label, mode) in [
            ("原版", "canonical"),
            ("懒狗", "offline_boosted"),
            ("超懒狗", "private_boosted"),
        ] {
            for value in [mode, label] {
                fs::write(&config, format!("economy='{value}'\ndata_base='external'"))?;
                let c = Config::load(&config)?;
                assert_eq!(c.business.display_economy(), label);
                assert_eq!(c.business.economy, mode);
                assert!(c.assets.master.starts_with(temp.path().join("external")));
            }
        }
        fs::create_dir(temp.path().join("saves"))?;
        fs::write(&config, "data_base='saves'")?;
        assert!(Config::load(&config).is_err());
        Ok(())
    }
}
