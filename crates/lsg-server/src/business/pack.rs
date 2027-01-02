//! Offline compilation and read-only request-scoped model lookups.
use super::*;
use serde::de::DeserializeOwned;
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};
pub(super) fn phone_master(root: &Path) -> Result<Value> {
    let db = Connection::open_with_flags(
        root.join("runtime_master.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    read(&Arc::new(Mutex::new(db)), "meta", &"core")
}
// A read-only SQLite connection can still create WAL sidecars. Validate a
// disposable copy, and refuse non-quiescent saves instead of ignoring a WAL.
fn preview_dependency(path: &Path) -> Result<Option<String>> {
    let idle = || -> Result<()> {
        for suffix in ["-wal", "-journal"] {
            let mut side = path.as_os_str().to_owned();
            side.push(suffix);
            ensure!(
                !Path::new(&side).try_exists()?,
                "stop the gateway and checkpoint the save before inspection"
            );
        }
        Ok(())
    };
    idle()?;
    let temp = tempfile::tempdir()?;
    let shadow = temp.path().join("preview.sqlite");
    let mut input = std::fs::File::open(path)?;
    let snapshot = input.metadata()?;
    std::io::copy(&mut input, &mut std::fs::File::create(&shadow)?)?;
    idle()?;
    let after = path.metadata()?;
    ensure!(
        snapshot.len() == after.len() && snapshot.modified()? == after.modified()?,
        "save changed during inspection"
    );
    let hot = Connection::open_with_flags(shadow, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    metadata(&hot, expansion::REQUIRED)
}

#[test]
fn preview_never_opens_the_original_with_sqlite() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("slot.sqlite");
    Connection::open(&file)?.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE metadata(k TEXT PRIMARY KEY,v TEXT);",
    )?;
    let original = std::fs::read(&file)?;
    assert!(preview_dependency(&file)?.is_none());
    assert_eq!(std::fs::read_dir(tmp.path())?.count(), 1);
    assert_eq!(original, std::fs::read(&file)?);
    std::fs::write(tmp.path().join("slot.sqlite-wal"), b"pending")?;
    assert!(preview_dependency(&file).is_err());
    Ok(())
}

/// Read only pack metadata. Never open a slot, bind a port or create state.
pub fn check_byo(config: &Config) -> Result<()> {
    inspect(config, false).map(|_| ())
}
pub fn inspect(config: &Config, full: bool) -> Result<Value> {
    with_dlc_fallback(config, |c| inspect_exact(c, full)).map(|(_, v)| v)
}
pub fn with_dlc_fallback<T>(
    config: &Config,
    mut load: impl FnMut(&Config) -> Result<T>,
) -> Result<(Config, T)> {
    match load(config) {
        Ok(value) => Ok((config.clone(), value)),
        Err(error) => {
            if !config.byo.active_dlc.is_empty() {
                for variant in config.dlc_fallbacks() {
                    if let Ok(value) = load(&variant) {
                        eprintln!(
                            "DLC validation failed, skipped: {:?}",
                            variant.byo.skipped_dlc
                        );
                        return Ok((variant, value));
                    }
                }
            }
            Err(error)
        }
    }
}
fn inspect_exact(config: &Config, full: bool) -> Result<Value> {
    let dir = config
        .business
        .runtime_pack
        .as_ref()
        .context("--check-byo requires business.runtime_pack")?;
    let (conn, mounted, layer) = expansion::open(config, dir)?;
    let db = Arc::new(Mutex::new(conn));
    let h: Header = read(&db, "meta", &"header")?;
    ensure!(
        h.format == 3
            && h.lang == config.language.profile
            && h.mode == config.business.pack_economy(),
        "runtime profile mismatch"
    );
    let battle: Option<battle_engine::Engine> = read(&db, "meta", &"battle")?;
    if let Some(e) = battle {
        e.check_byo()?;
        check_pack_bindings(&db)?;
    }
    if !full {
        return Ok(Value::Null);
    }
    let expansion = mounted.unwrap_or(Value::Null);
    let slots = Gateway::published_slots(config)?;
    for entry in &slots {
        expansion::validate_dependency(preview_dependency(&entry.hot)?.as_deref(), &expansion)?;
    }
    let library = story_dlc::inspect(config)?;
    let native = crate::dlc_assets::Assets::load(config, library.as_deref())?;
    if let Some(assets) = &native {
        assets.check_routes(config, &layer)?;
    }
    let ids = library
        .as_ref()
        .map(|l| l.native_packs())
        .unwrap_or_default();
    let pools: Option<summon_rules::Catalog> = read(&db, "meta", &"summon")?;
    let extra = pools.map(|c| c.expansion_pools).unwrap_or_default();
    let bundled: bool = db.lock().map_err(|_| anyhow::anyhow!("pack"))?.query_row(
        "SELECT EXISTS(SELECT 1 FROM records WHERE kind='meta' AND id=?)",
        [rmp_serde::to_vec("history")?],
        |r| r.get(0),
    )?;
    ensure!(
        bundled == config.business.historical_events,
        "history switch and runtime must match"
    );
    let mut menu = Pack {
        native_rows: match &library {
            Some(lib) => serde_json::to_value(lib.overlay()?)?,
            None => Value::Null,
        },
        dlc: library,
        assets: native.clone(),
        readers: 0,
        history: None,
        raid_cache: Value::Null,
        layer: None,
        db,
        dir: dir.into(),
        identity: h.projection,
        quest: h.quest,
        tables: h.tables,
        patches: Arc::new(layer),
    };
    menu.mount_menu(bundled)?;
    let mut entries = Vec::new();
    if menu.native_rows["mstWar"].is_array() {
        let mut wars = menu.projected_table("mstWar")?;
        let base = wars.as_array_mut().context("wars")?;
        let added = &menu.native_rows["mstWar"];
        kaleidoscope::migrate(
            "mstWar",
            base,
            added,
            menu.readers > 0 || native.as_ref().is_some_and(|v| v.gate_art),
        )?;
        for row in base
            .iter()
            .chain(added.as_array().context("additional wars")?)
        {
            if row["id"] == 17_500_000 || row["parentWarId"] == 17_500_000 {
                entries.push(json!([row["id"], row["parentWarId"], row["bannerId"]]));
            }
        }
    }
    let layer = &menu.patches;
    Ok(
        json!({"menu":entries,"readers":menu.readers,"economy":config.business.display_economy(),"profile":h.mode,"language":h.lang,"slots":slots.len(),"patches":layer.ids,"mods":layer.mods,"skipped_mods":layer.skipped_mods,"skipped_dlc":config.byo.skipped_dlc,"dlc":config.byo.active_dlc,"economy_override":layer.economy,"asset_routes":layer.files.len(),"patch_pin":layer.pin,"story":ids,"native":native.map(|n|n.pin.clone()),"expansion":expansion,"pools":extra}),
    )
}

fn check_pack_bindings(db: &Shared) -> Result<()> {
    let get = |kind: &str, key: (&str, i64, i64, i64)| -> Result<Option<Value>> {
        let payload: Option<Vec<u8>> = db
            .lock()
            .map_err(|_| anyhow::anyhow!("pack unavailable"))?
            .query_row(
                "SELECT payload FROM records WHERE kind=? AND id=?",
                (kind, rmp_serde::to_vec(&key)?),
                |r| r.get(0),
            )
            .optional()?;
        payload
            .map(|bytes| rmp_serde::from_slice(&bytes).map_err(Into::into))
            .transpose()
    };
    if let Some(entry) = get("battle_catalog_entries", ("pre-russia", 1000003, 1, 0))? {
        for script in entry["nice"]["scripts"].as_array().into_iter().flatten() {
            ensure!(
                script["script"]
                    .as_str()
                    .and_then(|s| s.split_once("/JP/Script/"))
                    .is_some_and(|(origin, _)| origin == crate::byo::script_origin()),
                "byo.script_origin differs from tutorial narrative metadata"
            );
        }
    }
    if let Some(entry) = get("battle_extended_models", ("pre-russia", 2000411, 1, 0))? {
        let key = "offline-main-chapter_scale-source-";
        ensure!(
            entry["source"]["mechanism"]
                .as_str()
                .is_some_and(|v| v.starts_with(crate::byo::display(key))),
            "byo.labels[{key}] differs from chapter source mechanism"
        );
    }
    Ok(())
}
pub(super) type Shared = Arc<Mutex<Connection>>;
pub(super) enum Storage<'a> {
    Write(&'a Connection),
    Read(&'a Shared),
    Evict,
}
pub(super) struct Index<K, V> {
    pub(super) eager: BTreeMap<K, V>,
    keys: BTreeMap<K, OnceLock<Box<V>>>,
    source: Option<(Shared, &'static str)>,
    touched: Mutex<Vec<K>>,
}
impl<K, V> Default for Index<K, V> {
    fn default() -> Self {
        BTreeMap::new().into()
    }
}
impl<K, V> From<BTreeMap<K, V>> for Index<K, V> {
    fn from(eager: BTreeMap<K, V>) -> Self {
        Self {
            eager,
            keys: BTreeMap::new(),
            source: None,
            touched: Mutex::default(),
        }
    }
}
fn put(db: &Connection, kind: &str, key: &impl Serialize, value: &impl Serialize) -> Result<()> {
    db.prepare_cached("INSERT INTO records VALUES(?,?,?)")?
        .execute(rusqlite::params![
            kind,
            rmp_serde::to_vec(key)?,
            rmp_serde::to_vec_named(value)?
        ])?;
    Ok(())
}
pub(super) fn read<V: DeserializeOwned>(
    db: &Shared,
    kind: &str,
    key: &impl Serialize,
) -> Result<V> {
    let bytes: Vec<u8> = db
        .lock()
        .map_err(|_| anyhow::anyhow!("pack unavailable"))?
        .prepare_cached("SELECT payload FROM records WHERE kind=? AND id=?")?
        .query_row((kind, rmp_serde::to_vec(key)?), |r| r.get(0))?;
    Ok(rmp_serde::from_slice(&bytes)?)
}
impl<K: Serialize + DeserializeOwned + Ord + Clone, V: Serialize + DeserializeOwned> Index<K, V> {
    pub(super) fn storage(&mut self, io: &Storage<'_>, name: &'static str) -> Result<()> {
        match io {
            Storage::Write(db) => {
                for (k, v) in &self.eager {
                    put(db, name, k, v)?;
                }
                put(db, "keys", &name, &self.eager.keys().collect::<Vec<_>>())?;
            }
            Storage::Read(db) => {
                self.keys = read::<Vec<K>>(db, "keys", &name)?
                    .into_iter()
                    .map(|k| (k, OnceLock::new()))
                    .collect();
                self.source = Some(((*db).clone(), name));
            }
            Storage::Evict => {
                for k in self
                    .touched
                    .get_mut()
                    .map_err(|_| anyhow::anyhow!("pack cache"))?
                    .drain(..)
                {
                    if let Some(cell) = self.keys.get_mut(&k) {
                        cell.take();
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn get(&self, k: &K) -> Option<&V> {
        let Some((db, name)) = &self.source else {
            return self.eager.get(k);
        };
        let cell = self.keys.get(k)?;
        if cell.get().is_none() {
            let v = read(db, name, k).ok()?;
            if cell.set(Box::new(v)).is_ok() {
                self.touched.lock().ok()?.push(k.clone());
            }
        }
        cell.get().map(Box::as_ref)
    }
    pub(super) fn len(&self) -> usize {
        self.eager.len() + self.keys.len()
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = &K> {
        self.eager.keys().chain(self.keys.keys())
    }
    pub(super) fn owned(&self, k: &K) -> Result<V>
    where
        V: Clone,
    {
        if let Some((db, name)) = &self.source {
            read(db, name, k)
        } else {
            self.eager.get(k).cloned().context("missing pack record")
        }
    }
    pub(super) fn direct(&mut self, io: &Storage<'_>, name: &'static str) -> Result<()> {
        if let Storage::Read(db) = io {
            self.source = Some(((*db).clone(), name));
            Ok(())
        } else {
            self.storage(io, name)
        }
    }
    pub(super) fn iter(&self) -> impl Iterator<Item = (&K, &V)> {
        self.keys().filter_map(|k| Some((k, self.get(k)?)))
    }
}

#[derive(Serialize, Deserialize)]
pub struct Header {
    pub format: u32,
    master: String,
    mode: String,
    pub lang: String,
    pub projection: Value,
    quest: Option<String>,
    tables: Vec<String>,
    panel: BTreeMap<i64, (i64, i64)>,
}
pub(super) mod expansion;
pub(crate) mod mods;
pub(crate) mod patches;
const GROUP_KEYS: &[(&str, &str)] = &[
    ("mstCommonRelease", "id"),
    ("mstGift", "id"),
    ("mstSvtLimit", "svtId"),
    ("mstGachaPickup", "id"),
    ("mstGachaExtraGift", "gachaId"),
    ("mstQuest", "id"),
    ("mstQuestPhase", "questId"),
    ("mstQuestPhaseDetail", "questId"),
    ("mstQuestRelease", "questId"),
    ("mstEventQuest", "questId"),
    ("mstQuestGroup", "questId"),
    ("mstSvt", "id"),
    ("mstSpot", "id"),
    ("mstQuestAdd", "questId"),
    ("mstQuestPhaseIndividuality", "questId"),
    ("mstSkill", "id"),
    ("mstSvtPassiveSkill", "svtId"),
    ("mstSvtSkill", "svtId"),
    ("mstSvtSkillAdd", "svtId"),
    ("mstSvtLimitAdd", "svtId"),
    ("mstSvtTreasureDevice", "svtId"),
    ("mstSvtIndividuality", "svtId"),
    ("mstSvtTreasureDeviceAdd", "svtId"),
    ("mstSvtSkillRelease", "svtId"),
    ("mstSvtTreasureDeviceRelease", "svtId"),
    ("mstSvtAppendPassiveSkill", "svtId"),
    ("npcFollower", "questId"),
    ("npcSvtFollower", "id"),
];
mod projection;
pub fn repair_display(name: &str, rows: &mut Value, war: &Value) -> Result<()> {
    match name {
        "mstWarAdd" => projection::restore_terminal_rules(rows, war),
        "mstTreasureDeviceLv" => projection::starter_locked_np_display(rows),
        _ => anyhow::bail!("unexpected display table"),
    }
}
#[derive(Clone)]
pub(super) struct Pack {
    pub(crate) patches: Arc<patches::Layer>,
    pub(super) dlc: Option<Arc<story_dlc::Library>>,
    pub(crate) assets: Option<Arc<crate::dlc_assets::Assets>>,
    pub(super) native_rows: Value,
    pub(super) readers: usize,
    pub(super) history: Option<Value>,
    pub(super) raid_cache: Value,
    layer: Option<Arc<projection::Layer>>,
    db: Shared,
    pub(super) dir: PathBuf,
    pub(super) identity: Value,
    pub(super) quest: Option<String>,
    tables: Vec<String>,
}
fn columns(row: &Value, columns: &str) -> Value {
    Value::Object(
        columns
            .split_whitespace()
            .filter_map(|k| Some((k.into(), row.get(k)?.clone())))
            .collect(),
    )
}
fn core(master: &Value) -> Result<Value> {
    let mut map = json!({});
    for (key, cols) in [
        (
            "mstQuest",
            "id spotId type afterClear intervalHours displayHours",
        ),
        ("mstSpot", "id warId"),
        ("mstWar", "id lastQuestId"),
        ("mstQuestScriptMaterialNext", "questId"),
        (
            "mstSvt",
            "id name type classId expType collectionNo combineMaterialId flag",
        ),
        ("mstGacha", "id name pickupId extraGroupId1 extraGroupId2"),
        ("mstGachaPickupCollateralGroup", "id gachaId"),
        ("mstConstant", "name value"),
        ("mstConstantLong", "name value"),
    ] {
        let mut list = Vec::new();
        for row in rows(master, key)? {
            if key == "mstQuest" && !matches!(row["type"].as_i64(), Some(1 | 5)) {
                continue;
            }
            list.push(columns(row, cols));
        }
        map[key] = Value::Array(list.into());
    }
    for (table, cols) in [
        ("mstItem", "id name type maxNum value"),
        (
            "mstSvtLimit",
            "svtId limitCount hpBase atkBase hpMax atkMax lvMax rarity strParam",
        ),
    ] {
        map[table] = Value::Array(
            rows(master, table)?
                .iter()
                .filter(|r| table != "mstSvtLimit" || r["limitCount"] == 0)
                .map(|r| columns(r, cols))
                .collect(),
        );
    }
    map["npcSvtFollower"] = Value::Array(
        rows(master, "npcSvtFollower")?
            .iter()
            .filter(|r| r["id"] == 1)
            .cloned()
            .collect(),
    );
    map["npcFollower"] = Value::Array(
        rows(master, "npcFollower")?
            .iter()
            .filter(|r| {
                r["questId"] == teaching_support::QUEST || r["id"] == teaching_support::WRAPPER
            })
            .cloned()
            .collect(),
    );
    Ok(map)
}
fn dynamic(name: &str) -> bool {
    name.starts_with("mstGacha")
        || matches!(
            name,
            "mstShop"
                | "mstShopRelease"
                | "mstEventMission"
                | "mstMasterMission"
                | "mstMasterMissionDisplayInfo"
                | "mstConstant"
        )
}
pub fn build(config: &Config, dir: &Path) -> Result<()> {
    ensure!(
        config.business.runtime_pack.is_none(),
        "build requires source config"
    );
    std::fs::create_dir_all(dir)?;
    let path = dir.join("runtime_master.sqlite");
    ensure!(!path.exists(), "use a new pack directory");
    let mut g = Gateway::load(config)?;
    let stage = tempfile::NamedTempFile::new_in(dir)?.into_temp_path();
    let mut db = Connection::open(&stage)?;
    db.execute_batch("PRAGMA journal_mode=DELETE; PRAGMA cache_size=-65536; CREATE TABLE records(kind TEXT,id BLOB,payload BLOB NOT NULL,PRIMARY KEY(kind,id));")?;
    let tx = db.transaction()?;
    let proj = lsg_assets_master::Projection::load(
        &config.language.profile,
        &g.master_sha256,
        &config.language.patch,
        &config.language.glossary,
    )?;
    let tables = g.master.as_object().context("tables")?;
    let header = Header {
        format: 3,
        master: g.master_sha256.clone(),
        mode: config.business.pack_economy().to_owned(),
        lang: config.language.profile.clone(),
        projection: proj.identity.clone(),
        quest: g
            .story_engine
            .as_ref()
            .and_then(story_engine::Engine::client_projection)
            .map(|p| p.identity().into()),
        tables: tables.keys().cloned().collect(),
        panel: std::mem::take(&mut g.panel_quests),
    };
    for (k, v) in tables {
        put(&tx, "table", k, v)?;
    }
    for &(name, key) in GROUP_KEYS {
        let mut groups = BTreeMap::<i64, Vec<&Value>>::new();
        for r in g.master[name].as_array().into_iter().flatten() {
            if let Some(id) = r[key].as_i64() {
                groups.entry(id).or_default().push(r);
            }
        }
        for (k, v) in groups {
            put(&tx, name, &k, &v)?;
        }
    }
    // Reuse canonical bytes directly across account/day changes. Chunk large
    // tables so the runtime never has to materialize a whole SQLite blob.
    tx.execute_batch("CREATE TABLE canonical(name TEXT,part INTEGER,data BLOB NOT NULL,PRIMARY KEY(name,part)) WITHOUT ROWID;")?;
    let at = stamp()?;
    let quests = g
        .story_engine
        .as_ref()
        .and_then(story_engine::Engine::client_projection);
    let boosted = config.business.boosted();
    let frozen = master_view::freeze(&g.master, &proj, &g.missions, boosted, at, quests)?;
    // The untranslated view includes structural edits. Reapplying a dictionary
    // always starts here, never from a previously translated string.
    let source = master_view::freeze(
        &g.master,
        &lsg_assets_master::Projection::identity_only(Value::Null),
        &g.missions,
        boosted,
        at,
        quests,
    )?;
    put(&tx, "meta", &"glossary", &proj.dictionary())?;
    put(&tx, "meta", &"patch_index", &proj.patch_index())?;
    for name in tables.keys() {
        if let Some(rows) = proj.patch_table(name) {
            put(&tx, "patch", name, rows)?;
        }
    }
    for (name, table) in tables {
        if let Some(raw) = source.get(name) {
            put(&tx, "structural", name, raw)?;
        }
        let table = frozen.get(name).unwrap_or(table);
        if dynamic(name) {
            put(&tx, "window", name, table)?;
        }
        let mut bytes = Vec::new();
        lsg_crypto_codec::master_stream::write_canonical(&mut bytes, table)?;
        for (i, chunk) in bytes.chunks(65536).enumerate() {
            tx.prepare_cached("INSERT INTO canonical VALUES(?,?,?)")?
                .execute((name, i as i64, chunk))?;
        }
    }
    drop(source);
    drop(frozen);
    eprintln!("master indexed");
    put(&tx, "meta", &"header", &header)?;
    put(&tx, "meta", &"core", &core(&g.master)?)?;
    put(&tx, "meta", &"missions", &g.missions)?;
    put(&tx, "meta", &"names", &g.battle_names)?;
    put(&tx, "meta", &"spells", &g.command_spells)?;
    put(&tx, "meta", &"summon", &g.summon_catalog)?;
    put(&tx, "meta", &"shop", &g.workshop_master)?;
    if let Some(e) = &mut g.battle_engine {
        e.storage(&Storage::Write(&tx))?;
    }
    put(&tx, "meta", &"battle", &g.battle_engine)?;
    if let Some(e) = &mut g.story_engine {
        e.storage(&Storage::Write(&tx))?;
    }
    eprintln!("models indexed");
    g.managed_projection = Some(Arc::new(proj));
    g.streaming = true;
    for i in 0..g.slots.len() {
        g.title_slot = Some(i);
        g.gamedata(&Fields::new(), at)?;
        let (pin, wire) = g.master_wire.as_ref().context("wire")?;
        let dest = dir.join(format!("{pin}.wire"));
        let mut stage = tempfile::NamedTempFile::new_in(dir)?;
        std::io::copy(&mut std::fs::File::open(wire)?, stage.as_file_mut())?;
        stage.as_file().sync_all()?;
        stage.persist(dest)?;
    }
    let plan = g
        .story_engine
        .as_mut()
        .and_then(story_engine::Engine::take_plan);
    put(&tx, "meta", &"plan", &plan)?;
    put(&tx, "meta", &"story", &g.story_engine)?;
    tx.commit()?;
    drop(db);
    lsg_files::publish(stage, &path)?;
    Ok(())
}
struct Catalogue {
    db: Shared,
    cells: BTreeMap<String, OnceLock<Value>>,
}
impl std::fmt::Debug for Catalogue {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("runtime catalogue")
    }
}
impl serde_json::Lookup for Catalogue {
    fn group(&self, name: &str, id: i64) -> serde_json::Result<Value> {
        query_group(&self.db, name, [id]).map_err(|e| serde::de::Error::custom(e.to_string()))
    }
    fn lookup(&self, k: &str) -> Option<&Value> {
        let cell = self.cells.get(k)?;
        Some(cell.get_or_init(|| read(&self.db, "table", &k).unwrap_or(Value::Null)))
    }
}
impl Pack {
    fn catalogue(&self) -> Arc<Catalogue> {
        Arc::new(Catalogue {
            db: self.db.clone(),
            cells: self
                .tables
                .iter()
                .map(|k| (k.clone(), OnceLock::new()))
                .collect(),
        })
    }
    fn mount_menu(&mut self, bundled: bool) -> Result<()> {
        if let Some(a) = &self.assets
            && !a.gate.is_empty()
        {
            let wars = self.projected_table("mstWar")?;
            let quests = self.projected_table("mstQuest")?;
            self.readers = kaleidoscope::mount(&mut self.native_rows, &a.gate, &wars, &quests)?;
        } else if bundled
            && self.dlc.is_none()
            && self.tables.iter().any(|t| t == "mstWar")
            && self.tables.iter().any(|t| t == "mstMap")
        {
            let wars = self.projected_table("mstWar")?;
            let art = self.assets.as_ref().is_some_and(|a| a.gate_art);
            kaleidoscope::mount_archive(&mut self.native_rows, &wars, art)?;
        } else if self.dlc.is_some() && self.assets.as_ref().is_some_and(|a| a.gate_art) {
            kaleidoscope::mount(
                &mut self.native_rows,
                &Default::default(),
                &Value::Null,
                &Value::Null,
            )?;
        }
        Ok(())
    }
    pub(super) fn load(config: &Config, dir: &Path) -> Result<Gateway> {
        Self::candidate(config, dir, None, None)
    }
    fn candidate(
        config: &Config,
        dir: &Path,
        plan: Option<&mods::Plan>,
        mounted: Option<Arc<story_dlc::Library>>,
    ) -> Result<Gateway> {
        let (conn, expansion, patches) = expansion::open_order(config, dir, plan)?;
        let db = Arc::new(Mutex::new(conn));
        let mut h: Header = read(&db, "meta", &"header")?;
        if let Some(pin) = expansion {
            h.projection["story_expansion"] = json!(pin);
        }
        ensure!(
            h.format == 3
                && h.lang == config.language.profile
                && h.mode == config.business.pack_economy(),
            "runtime profile mismatch"
        );
        let bundled = db.lock().map_err(|_| anyhow::anyhow!("pack"))?.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind='meta' AND id=?)",
            [rmp_serde::to_vec("history")?],
            |row| row.get::<_, bool>(0),
        )?;
        ensure!(
            bundled == config.business.historical_events,
            "history switch and runtime must match"
        );
        let history = if bundled {
            let data: Value = read(&db, "meta", &"history")?;
            historical::validate(&data)?;
            Some(data)
        } else {
            None
        };
        let mut battle: Option<battle_engine::Engine> = read(&db, "meta", &"battle")?;
        if let Some(e) = &mut battle {
            e.storage(&Storage::Read(&db))?;
            check_pack_bindings(&db)?;
            e.private_boosted = config.business.economy == "private_boosted";
            e.apply_admission(config.business.boosted());
        }
        // Read only the global rows once. Login must not hydrate the story engine.
        #[derive(Deserialize, Default)]
        struct Snapshot {
            #[serde(default)]
            public_global_rows: Value,
        }
        #[derive(Deserialize)]
        struct Story {
            #[serde(default)]
            solomon: Snapshot,
        }
        let snapshot: Option<Story> = read(&db, "meta", &"story")?;
        let raid_cache = snapshot.map_or(Value::Null, |s| s.solomon.public_global_rows);
        let story = None;
        for entry in Gateway::published_slots(config)? {
            let hot = Connection::open_with_flags(
                &entry.hot,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            expansion::validate_dependency(
                metadata(&hot, expansion::REQUIRED)?.as_deref(),
                &h.projection["story_expansion"],
            )?;
        }
        let dlc = if plan.is_some() {
            mounted
        } else {
            story_dlc::mount(config)?
        };
        let mut native_rows = match &dlc {
            Some(lib) => serde_json::to_value(lib.overlay()?)?,
            None => Value::Null,
        };
        if let Some(lib) = &dlc
            && !lib.battle_sources().is_empty()
        {
            native_rows["mstStage"] = json!([]);
        }
        let assets = crate::dlc_assets::Assets::load(config, dlc.as_deref())?;
        if let Some(a) = &assets {
            a.check_routes(config, &patches)?;
        }
        let slots = if plan.is_some() {
            Vec::new()
        } else {
            Gateway::load_slots(config)?
        };
        let active_slot = if config.assets.micro
            && !slots.is_empty()
            && metadata(&slots[0].hot, "a25:primary")?.is_some()
        {
            Some(0)
        } else {
            None
        };
        let mut gateway = Gateway {
            config: config.clone(),
            slots,
            master_sha256: h.master,
            master: Arc::new(release_core(&db)?),
            panel_quests: h.panel,
            missions: read(&db, "meta", &"missions")?,
            battle_names: read(&db, "meta", &"names")?,
            command_spells: read(&db, "meta", &"spells")?,
            summon_catalog: read(&db, "meta", &"summon")?,
            battle_engine: battle.map(|e| e.with_difficulty(&config.business.difficulty)),
            story_engine: story,
            workshop_master: None,
            managed_projection: None,
            active_slot,
            title_slot: None,
            pending_delivery: None,
            master_wire: None,
            streaming: false,
            pack: Some(Self {
                patches: Arc::new(patches),
                assets,
                readers: 0,
                dlc,
                native_rows,
                history,
                raid_cache,
                layer: None,
                db,
                dir: dir.into(),
                identity: h.projection,
                quest: h.quest,
                tables: h.tables,
            }),
        };
        let pack = gateway.pack.as_mut().context("pack")?;
        pack.mount_menu(bundled)?;
        Ok(gateway)
    }
}
impl Gateway {
    pub(super) fn dispatch(
        &mut self,
        path: &str,
        raw: &str,
        retirement: Option<i64>,
    ) -> Result<Value> {
        let Some(pack) = &self.pack else {
            return self.execute_operation(path, raw, retirement);
        };
        if let Some(e) = &mut self.battle_engine {
            e.storage(&Storage::Evict)?;
        }
        if story_engine::ROUTES.contains(&path) || story_routes::ROUTES.contains(&path) {
            self.story_engine = read(&pack.db, "meta", &"story")?;
            if let Some(e) = &mut self.story_engine {
                e.private_boosted = self.config.business.economy == "private_boosted";
                e.storage(&Storage::Read(&pack.db))?;
            }
        }
        let mut extra = self.request_tables(pack, path, raw)?;
        if self.config.business.economy == "private_boosted"
            && (progression::ROUTES.contains(&path)
                || append::ROUTES.contains(&path)
                || costume::ROUTES.contains(&path))
        {
            for &name in progression::PRIVATE_RECIPES {
                if pack.tables.iter().any(|k| k == name) {
                    let mut table: Value = read(&pack.db, "table", &name)?;
                    progression::private_recipe(name, &mut table)?;
                    extra[name] = table;
                }
            }
        }
        if let Some(data) = &pack.history {
            extra["_history"] = data.clone();
        }
        if matches!(
            path,
            "/shop/purchase" | "/shop/resetPurchaseNum" | "/coinRoom/put"
        ) {
            self.workshop_master = read(&pack.db, "meta", &"shop")?;
            // Older packs omit group membership from their cached shop projection.
            if let Some(view) = &mut self.workshop_master
                && path == "/shop/purchase"
                && view.get("mstShopGroup").is_none()
            {
                view["mstShopGroup"] = pack.tables("mstShopGroup")?["mstShopGroup"].take();
            }
            if let (Some(view), Some(data)) = (&mut self.workshop_master, &pack.history) {
                view["_history"] = data.clone();
            }
        }
        let master = Arc::make_mut(&mut self.master);
        let map = master.as_object_mut().context("master")?;
        map.set_lookup(Some(pack.catalogue()));
        let mut old = Vec::new();
        if extra.get("_canonical").is_some() {
            extra.as_object_mut().unwrap().remove("_canonical");
            for (k, v) in std::mem::take(map).into_iter() {
                old.push((k, Some(v)));
            }
            map.set_lookup(Some(pack.catalogue()));
        }

        for (k, v) in extra.as_object_mut().context("request tables")? {
            let prior = master
                .as_object_mut()
                .context("master")?
                .insert(k.clone(), v.take());
            old.push((k.clone(), prior));
        }
        let result = self.execute_operation(path, raw, retirement);
        let master = Arc::make_mut(&mut self.master)
            .as_object_mut()
            .context("master")?;
        master.set_lookup(None);
        for (k, v) in old.into_iter().rev() {
            if let Some(v) = v {
                master.insert(k, v);
            } else {
                master.remove(&k);
            }
        }
        self.workshop_master = None;
        self.story_engine = None;
        result
    }
}

pub(super) fn group(source: &Value, table: &str, id: i64) -> Result<Vec<Value>> {
    if let Some(c) = source.as_object().and_then(|o| o.source()) {
        let Value::Array(items) = c.group(table, id)? else {
            bail!("invalid group")
        };
        return Ok(items.into_vec());
    }
    Ok(rows(source, table)?
        .iter()
        .filter(|r| r["id"] == id)
        .cloned()
        .collect())
}
// Older compact packs omit the name even for shared placeholders.
// The release gate must distinguish an actual empty name from absent data.
fn release_core(db: &Shared) -> Result<Value> {
    let mut core: Value = read(db, "meta", &"core")?;
    if let Some(quests) = core["mstQuest"].as_array_mut() {
        if let Some(row) = quests.iter_mut().find(|v| v["id"] == 5_000_300) {
            let full: Vec<Value> = read(db, "mstQuest", &5_000_300i64)?;
            ensure!(
                full.len() == 1 && full[0]["id"] == row["id"],
                "seasonal source mismatch"
            );
            for key in ["openedAt", "closedAt"] {
                row[key] = full[0][key].clone();
            }
        }
        for row in quests.iter_mut().filter(|r| {
            matches!(r["id"].as_i64(), Some(94071191 | 94071192 | 94071194))
                && r.get("name").is_none()
        }) {
            let id = row["id"].as_i64().context("placeholder id")?;
            let full: Vec<Value> = read(db, "mstQuest", &id)?;
            ensure!(
                full.len() == 1
                    && full[0]["id"] == id
                    && full[0]["type"] == row["type"]
                    && full[0]["afterClear"] == row["afterClear"],
                "unbound shared placeholder"
            );
            row["name"] = full[0]["name"].clone();
        }
    }
    Ok(core)
}
// The mobile core only retains main and equipment quests. A chapter Free
// quest can require another Free quest (e.g. Intro 93000007 -> 93000009).
// Load its definition for the release check, never its phases or rewards.
fn load_free_prerequisites(db: &Shared, map: &mut Value) -> Result<()> {
    let mut targets = BTreeSet::new();
    for release in rows(map, "mstQuestRelease")? {
        if release["type"] == 1
            && release["value"] == 0
            && release["openLimit"] == 0
            && let Some(id) = release["targetId"].as_i64()
        {
            targets.insert(id);
        }
    }
    if targets.is_empty() {
        return Ok(());
    }
    let quests = rows_mut(map, "mstQuest")?;
    for quest in quests.iter() {
        if let Some(id) = quest["id"].as_i64() {
            targets.remove(&id);
        }
    }
    if !targets.is_empty() {
        let extra = query_group(db, "mstQuest", targets)?;
        quests.extend(
            extra
                .as_array()
                .context("prerequisites")?
                .iter()
                .filter(|q| q["type"] == 2)
                .cloned(),
        );
    }
    Ok(())
}

fn skill_keys_sql(expanded: bool, layered: bool) -> &'static str {
    if layered && expanded {
        "SELECT id FROM main.records WHERE kind='mstSkill' UNION SELECT id FROM addon.records WHERE kind='mstSkill' UNION SELECT id FROM temp.updates WHERE kind='mstSkill'"
    } else if layered {
        "SELECT id FROM main.records WHERE kind='mstSkill' UNION SELECT id FROM temp.updates WHERE kind='mstSkill'"
    } else if expanded {
        "SELECT id FROM main.records WHERE kind='mstSkill' UNION SELECT id FROM addon.records WHERE kind='mstSkill'"
    } else {
        "SELECT id FROM records WHERE kind='mstSkill'"
    }
}

#[test]
fn skill_keys_cover_overrides_additions_and_unmounted_accounts() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch(
        "CREATE TABLE records(kind TEXT,id BLOB,payload BLOB,PRIMARY KEY(kind,id));
        INSERT INTO records VALUES ('mstSkill',x'01',x'00'),('other',x'02',x'00');",
    )?;
    let keys = |expanded, layered| -> Result<Vec<Vec<u8>>> {
        let mut st = db.prepare(skill_keys_sql(expanded, layered))?;
        let mut ids = st
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<Vec<u8>>>>()?;
        ids.sort();
        Ok(ids)
    };
    assert_eq!(keys(false, false)?, vec![vec![1u8]]);
    db.execute_batch("ATTACH DATABASE ':memory:' AS addon;
        CREATE TABLE addon.records(kind TEXT,id BLOB,payload BLOB,PRIMARY KEY(kind,id)) WITHOUT ROWID;
        INSERT INTO addon.records VALUES ('mstSkill',x'01',x'10'),('mstSkill',x'03',x'01'),('other',x'04',x'00');")?;
    assert_eq!(keys(true, false)?, vec![vec![1u8], vec![3u8]]);
    db.execute_batch("CREATE TEMP TABLE updates AS SELECT * FROM main.records; INSERT INTO updates VALUES ('mstSkill',x'05',x'00');")?;
    assert_eq!(keys(false, true)?, vec![vec![1u8], vec![5u8]]);
    assert_eq!(keys(true, true)?, vec![vec![1u8], vec![3u8], vec![5u8]]);
    Ok(())
}

fn query_group(db: &Shared, table: &str, ids: impl IntoIterator<Item = i64>) -> Result<Value> {
    let db = db.lock().map_err(|_| anyhow::anyhow!("pack unavailable"))?;
    let mut query = db.prepare_cached("SELECT payload FROM records WHERE kind=? AND id=?")?;
    let mut values = Vec::new();
    for id in ids.into_iter().collect::<BTreeSet<_>>() {
        if let Some(payload) = query
            .query_row((table, rmp_serde::to_vec(&id)?), |r| r.get::<_, Vec<u8>>(0))
            .optional()?
        {
            values.extend(rmp_serde::from_slice::<Vec<Value>>(&payload)?);
        }
    }
    Ok(Value::Array(values.into()))
}
impl Pack {
    fn group(&self, table: &str, ids: impl IntoIterator<Item = i64>) -> Result<Value> {
        query_group(&self.db, table, ids)
    }
    pub(super) fn tables(&self, list: &str) -> Result<Value> {
        let mut map = json!({});
        for k in list.split_whitespace() {
            if self.tables.iter().any(|name| name == k) {
                map[k] = read(&self.db, "table", &k)?;
            }
        }
        Ok(map)
    }
    pub(super) fn restore_calls(&self, battle: &mut Value) -> Result<()> {
        let entry = read(
            &self.db,
            "battle_catalog_entries",
            &("history", 94087920, 5, 0),
        )?;
        history_calls::restore(&entry, battle)
    }
    pub(super) fn draw(&self, gid: i64, pickup: i64) -> Result<Value> {
        let mut result = self.tables("mstSvtCoin")?;
        result["mstGachaExtraGift"] = self.group("mstGachaExtraGift", [gid])?;
        result["mstGachaPickup"] = self.group("mstGachaPickup", [pickup])?;
        let ids = ["mstGachaExtraGift", "mstGachaPickup"]
            .into_iter()
            .flat_map(|t| training::list(&result, t))
            .filter_map(|r| r["giftId"].as_i64());
        result["mstGift"] = self.group("mstGift", ids)?;
        Ok(result)
    }
}
impl Gateway {
    fn request_tables(&self, p: &Pack, path: &str, raw: &str) -> Result<Value> {
        match path {
            "/login/top"
            | "/home/top"
            | "/Home/RaidAutoUpdate"
            | "/gamedata/top"
            | "/checkDateVersion/check"
            | "/continue/input"
            | "/continue/decide"
            | "/continue/prepare"
            | "/signup/top"
            | "/account/regist"
            | "/present/list"
            | "/mission/top"
            | "/mission/list" => Ok(json!({})),
            "/present/receive" => {
                // The resident index contains only form zero. Load all forms for
                // selected cards, including form zero used by the card constructor.
                let fields = lsg_crypto_codec::parse_form(raw)?;
                let ids = array_field(&fields, "presentIds")?;
                ensure!(
                    (1..=100).contains(&ids.len()),
                    "present batch outside limit"
                );
                let mut v = p.tables("mstSvtExp mstCommandCode")?;
                let cards = self
                    .slots
                    .iter()
                    .flat_map(|slot| training::list(&slot.tables, "userPresentBox"))
                    .filter(|g| g["giftType"] == 1 && ids.contains(&g["presentId"]))
                    .filter_map(|g| g["objectId"].as_i64());
                v["mstSvtLimit"] = p.group("mstSvtLimit", cards)?;
                Ok(v)
            }
            "/gacha/draw" => {
                let f = lsg_crypto_codec::parse_form(raw)?;
                let gid = number(&f, "gachaId")?;
                if gid == 1 || gid == 101 {
                    return Ok(json!({"_canonical":true}));
                }
                let pickup = training::list(&self.master, "mstGacha")
                    .find(|r| r["id"] == gid)
                    .and_then(|r| r["pickupId"].as_i64())
                    .unwrap_or(0);
                p.draw(gid, pickup)
            }
            "/card/combine" => {
                let f = lsg_crypto_codec::parse_form(raw)?;
                let id = number(&f, "baseUserSvtId")?;
                let mut ids = array_field(&f, "materialUserSvtIds")?;
                ensure!(ids.len() <= 20, "training batch");
                ids.push(json!(id));
                let mut v=p.tables("mstClass mstCombineMaterial mstCombineQp mstEventSvt mstSvtExceed mstSvtExp mstSvtRarity")?;
                let cards = self
                    .slots
                    .iter()
                    .flat_map(|slot| training::list(&slot.tables, "userSvt"))
                    .filter(|r| ids.contains(&r["id"]))
                    .filter_map(|r| r["svtId"].as_i64());
                v["mstSvtLimit"] = p.group("mstSvtLimit", cards)?;
                Ok(v)
            }
            "/battle/setup" | "/battle/result" => self.encounter_tables(p, path, raw),
            _ => Ok(json!({"_canonical":true})),
        }
    }
}

// The lender's instance IDs are local to its save. Resolve them before
// merging master IDs with the borrower's deck, including the equipped CE.
fn support_actors(tables: &Value, fields: &Fields) -> Result<BTreeSet<i64>> {
    let deck = number(fields, "followerSupportDeckId")?;
    let class = number(fields, "followerClassId")?;
    let mut ids = BTreeSet::new();
    let mut include = |leader: &Value| {
        for id in [&leader["userSvtId"], &leader["equipTarget1"]["userSvtId"]] {
            if let Some(id) = id.as_i64().filter(|id| *id != 0) {
                ids.insert(id);
            }
        }
    };
    if deck == 0 {
        // The actual quest mapping and eligibility are checked by battle_support::select.
        let idx = number(fields, "recommendSupportIdx")?;
        for row in training::list(tables, "userRecommendSupport").filter(|r| r["idx"] == idx) {
            include(&row["userSvtLeaderInfo"]);
        }
    } else {
        for row in training::list(tables, "userSvtLeader")
            .filter(|r| r["supportDeckId"] == deck && r["classId"] == class)
        {
            include(row);
        }
    }
    Ok(training::list(tables, "userSvt")
        .filter(|r| r["id"].as_i64().is_some_and(|id| ids.contains(&id)))
        .filter_map(|r| r["svtId"].as_i64())
        .collect())
}

impl Gateway {
    fn encounter_tables(&self, p: &Pack, path: &str, raw: &str) -> Result<Value> {
        let f = lsg_crypto_codec::parse_form(raw)?;
        let uid = number(&f, "userId")?;
        let slot = self
            .slots
            .iter()
            .find(|s| s.identity.user_id as i64 == uid)
            .context("account")?;
        let t = &slot.tables;
        if path == "/battle/setup"
            && let Some(lib) = &p.dlc
            && let Ok(q) = u32::try_from(number(&f, "questId")?)
            && lib.contains(q)
        {
            if lib.battle(q).is_some_and(story_dlc::Battle::locked) {
                let mut phases = p.group(
                    "mstQuestPhase",
                    [i64::from(lib.source(q).context("source quest")?)],
                )?;
                phases.as_array_mut().context("source phase")?.extend(
                    rows(&p.native_rows, "mstQuestPhase")?
                        .iter()
                        .filter(|r| r["questId"] == q)
                        .cloned(),
                );
                return Ok(
                    json!({"_canonical":true,"mstQuestPhase":phases,"npcFollower":p.native_rows["npcFollower"],"npcSvtFollower":p.native_rows["npcSvtFollower"],"npcSvtEquip":p.native_rows.get("npcSvtEquip").cloned().unwrap_or(json!([]))}),
                );
            }
            return Ok(json!({"_canonical":true}));
        }
        let quest = if path == "/battle/setup" {
            number(&f, "questId")?
        } else if t["battle"].as_array().is_some_and(|rows| rows.is_empty()) {
            // A committed result clears the battle. Let the authenticated
            // operation ledger handle retries and reject unmatched requests.
            return Ok(json!({"_canonical":true}));
        } else {
            t["battle"][0]["questId"].as_i64().context("active quest")?
        };
        // These releases observe other quests' phases, group membership,
        // and opening rights. A single-quest slice cannot prove them.
        let phase = if path == "/battle/setup" {
            number(&f, "questPhase")?
        } else {
            t["battle"][0]["questPhase"]
                .as_i64()
                .context("active phase")?
        };
        if let Some(engine) = &self.battle_engine
            && engine.needs_release_tables(quest, phase)?
        {
            return Ok(json!({"_canonical":true}));
        }
        // The menu resolves replay aliases against the original master.
        // Use the same lazy, complete tables for setup and settlement:
        // a single-quest slice omits related chapter skills and release rules.
        if let Some(catalog) = self.battle_engine.as_ref().and_then(|e| e.parallel())
            && ((path == "/battle/setup" && catalog.quest(quest)?.is_some())
                || (path == "/battle/result"
                    && tutorial_completion::stage(&slot.hot)?["active_parallel_replay"]
                        .is_object()))
        {
            return Ok(json!({"_canonical":true}));
        }
        let mut map = json!({});
        let skills = {
            let db =
                p.db.lock()
                    .map_err(|_| anyhow::anyhow!("pack unavailable"))?;
            // Listing keys needs no payload precedence lookup. Probing an attached
            // WITHOUT ROWID table with large payloads once per base ID is very slow.
            let mut stmt = db.prepare_cached(skill_keys_sql(
                !p.identity["story_expansion"].is_null(),
                !p.patches.pin.is_empty(),
            ))?;
            stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?
                .map(|row| Ok(rmp_serde::from_slice::<i64>(&row?)?))
                .collect::<Result<Vec<_>>>()?
        };
        map["skillIds"] = Value::Array(skills.into_iter().map(Value::from).collect());
        // Welfare aliases persist their public ID, but settlement reads the
        // original daily quest's final phase and reward definitions.
        let mut qs = BTreeSet::from([quest, quest_catalog::source(quest)]);
        let phase = p.group("mstQuestPhase", qs.iter().copied())?;
        for row in phase.as_array().context("phases")? {
            for v in [&row["questSelect"], &row["script"]["questSelect"]] {
                qs.extend(v.as_array().into_iter().flatten().filter_map(Value::as_i64));
            }
        }
        for name in [
            "mstQuestGroup",
            "mstQuestPhase",
            "mstQuestPhaseDetail",
            "mstQuestRelease",
            "mstQuestPhaseIndividuality",
            "mstQuestAdd",
            "npcFollower",
        ] {
            map[name] = p.group(name, qs.iter().copied())?;
        }
        map["mstEventQuest"] = p.group("mstEventQuest", qs.iter().copied().chain([0]))?;
        let mut quests = p.group("mstQuest", qs.iter().copied())?;
        quests.as_array_mut().context("quests")?.extend(
            training::list(&self.master, "mstQuest")
                .filter(|r| !qs.contains(&r["id"].as_i64().unwrap_or(0)))
                .cloned(),
        );
        map["mstQuest"] = quests;
        load_free_prerequisites(&p.db, &mut map)?;
        let mut actors = BTreeSet::new();
        let deck = training::list(t, "userDeck")
            .find(|r| r["id"] == t["userGame"][0]["activeDeckId"])
            .context("deck")?;
        // A source-selected event team may have no members in common with
        // the active party. Resolve its actors before loading skills and NPs.
        let history = p.history.as_ref().is_some_and(|families| {
            families.as_array().is_some_and(|fs| {
                fs.iter()
                    .any(|f| training::list(f, "quests").any(|q| q["id"] == quest))
            })
        });
        let deck_numbers: BTreeSet<_> = training::list(&map, "mstQuestPhase")
            .flat_map(|r| ["useEventDeckNo", "initEventDeckNo"].map(|k| r["script"][k].as_i64()))
            .flatten()
            .filter(|no| *no > 0)
            .collect();
        let event_decks = training::list(t, "userEventDeck").filter(|row| {
            row["userId"] == uid
                && ((history && row["eventId"] == 0)
                    || row["deckNo"]
                        .as_i64()
                        .is_some_and(|no| deck_numbers.contains(&no)))
        });
        let ids: BTreeSet<_> = std::iter::once(deck)
            .chain(event_decks)
            .flat_map(|row| training::list(&row["deckInfo"], "svts"))
            .flat_map(|r| {
                std::iter::once(&r["userSvtId"])
                    .chain(r["userSvtEquipIds"].as_array().into_iter().flatten())
            })
            .filter_map(Value::as_i64)
            .collect();
        actors.extend(
            training::list(t, "userSvt")
                .filter(|r| r["id"].as_i64().is_some_and(|id| ids.contains(&id)))
                .filter_map(|r| r["svtId"].as_i64()),
        );
        actors.extend(
            training::list(&t["battle"][0]["battleInfo"], "userSvt")
                .filter_map(|r| r["svtId"].as_i64()),
        );
        if path == "/battle/setup"
            && matches!(number(&f, "followerType")?, 0..=2)
            && let lender = number(&f, "followerId")?
            && lender > 0
            && lender != uid
            && let Some(other) = self
                .slots
                .iter()
                .find(|s| s.identity.user_id == lender as u64)
        {
            actors.extend(support_actors(&other.tables, &f)?);
        }
        let followers = training::list(&map, "npcFollower")
            .filter_map(|r| r["leaderSvtId"].as_i64())
            .chain([1]);
        map["npcSvtFollower"] = p.group("npcSvtFollower", followers)?;
        actors.extend(training::list(&map, "npcSvtFollower").filter_map(|r| r["svtId"].as_i64()));
        // Strengthening rewards bind to the prerequisite servant, who need
        // not be on the active team. Include that servant's skill/NP rows.
        actors.extend(
            training::list(&map, "mstQuestRelease")
                .filter(|r| matches!(r["type"].as_i64(), Some(7..=9)))
                .filter_map(|r| r["targetId"].as_i64()),
        );
        for name in [
            "mstSvtSkill",
            "mstSvtSkillAdd",
            "mstSvtSkillRelease",
            "mstSvtPassiveSkill",
            "mstSvtLimitAdd",
            "mstSvtAppendPassiveSkill",
            "mstSvtIndividuality",
            "mstSvtTreasureDevice",
            "mstSvtTreasureDeviceAdd",
            "mstSvtTreasureDeviceRelease",
        ] {
            map[name] = p.group(name, actors.iter().copied())?;
        }
        let mut svts = p.group("mstSvt", actors.iter().copied())?;
        svts.as_array_mut().context("servants")?.extend(
            training::list(&self.master, "mstSvt")
                .filter(|r| !actors.contains(&r["id"].as_i64().unwrap_or(0)))
                .cloned(),
        );
        map["mstSvt"] = svts;
        map["mstItem"] = read(&p.db, "table", &"mstItem")?;
        Ok(map)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_support_loads_the_selected_servant_and_equipment() -> Result<()> {
        let tables = json!({
            "userSvt": [{"id":1,"svtId":201300},{"id":2,"svtId":9400340},{"id":3,"svtId":800100}],
            "userSvtLeader": [
                {"classId":0,"supportDeckId":1,"userSvtId":1,"equipTarget1":{"userSvtId":2}},
                {"classId":0,"supportDeckId":3,"userSvtId":3},
                {"classId":1,"supportDeckId":1,"userSvtId":3}
            ],
            "userRecommendSupport":[{"idx":2,"userSvtLeaderInfo":{"userSvtId":3}}]
        });
        let mut f: Fields = serde_json::from_value(json!({
            "followerClassId":0,"followerSupportDeckId":1,"recommendSupportIdx":2
        }))?;
        assert_eq!(
            support_actors(&tables, &f)?,
            BTreeSet::from([201300, 9400340])
        );
        f.insert("followerSupportDeckId".into(), json!(0));
        assert_eq!(support_actors(&tables, &f)?, BTreeSet::from([800100]));
        f.insert("recommendSupportIdx".into(), json!(9));
        assert!(support_actors(&tables, &f)?.is_empty());
        Ok(())
    }
    fn db() -> Result<Shared> {
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE records(kind TEXT,id BLOB,payload BLOB,PRIMARY KEY(kind,id));",
        )?;
        Ok(Arc::new(Mutex::new(db)))
    }
    #[test]
    fn packed_intro_requires_actual_danger_zone_clear() -> Result<()> {
        let db = db()?;
        let prerequisite = json!([{"id":93000009,"spotId":10007,"type":2,"afterClear":1,
            "intervalHours":0,"displayHours":0}]);
        db.lock().unwrap().execute(
            "INSERT INTO records VALUES('mstQuest',?,?)",
            (
                rmp_serde::to_vec(&93000009i64)?,
                rmp_serde::to_vec(&prerequisite)?,
            ),
        )?;
        let mut map = json!({
            "mstSpot":[{"id":10007,"warId":100}],
            "mstQuest":[{"id":93000007,"type":2,"spotId":10007,"flag":549755813888i64}],
            "mstQuestPhase":[{"questId":93000007,"phase":1}],
            "mstQuestRelease":[{"questId":93000007,"type":1,"targetId":93000009,"value":0,"openLimit":0}]
        });
        let mut tables = json!({"userGame":[{"userId":1}],"tblUserGame":[{"userId":1}],
            "userQuest":[{"userId":1,"questId":93000009,"questPhase":1,"clearNum":1,"status":0,"expireAt":0}]});
        let check = |m: &Value, t: &Value| -> Result<Value> {
            Ok(
                main_release::Gate::new(m)?.observe_free(t, 1, 93000007, 1, 1)?["predicate_value"]
                    .clone(),
            )
        };
        assert!(check(&map, &tables)?.is_null());
        load_free_prerequisites(&db, &mut map)?;
        load_free_prerequisites(&db, &mut map)?;
        assert_eq!(rows(&map, "mstQuest")?.len(), 2);
        assert_eq!(check(&map, &tables)?, true);
        tables["userQuest"][0]["clearNum"] = json!(0);
        assert_eq!(check(&map, &tables)?, false);
        tables["userQuest"] = json!([]);
        assert!(check(&map, &tables)?.is_null());
        Ok(())
    }
    #[test]
    fn lazy_index_releases_only_loaded_rows() -> Result<()> {
        let db = db()?;
        let mut source: Index<i64, Value> =
            BTreeMap::from([(1, json!({"phase":3})), (2, json!({}))]).into();
        source.storage(&Storage::Write(&db.lock().unwrap()), "models")?;
        let mut reader = Index::<i64, Value>::default();
        reader.storage(&Storage::Read(&db), "models")?;
        assert!(reader.keys.values().all(|v| v.get().is_none()));
        assert_eq!(reader.get(&1).unwrap()["phase"], 3);
        assert!(reader.get(&3).is_none());
        assert!(reader.keys[&2].get().is_none());
        reader.storage(&Storage::Evict, "models")?;
        assert!(reader.keys[&1].get().is_none());
        assert_eq!(reader.get(&1), source.get(&1));
        Ok(())
    }
    #[test]
    fn grouped_queries_are_sparse_and_deduplicated() -> Result<()> {
        let db = db()?;
        put(&db.lock().unwrap(), "gift", &7, &json!([{"id":7},{"id":7}]))?;
        let rows = query_group(&db, "gift", [7, 7, 9])?;
        assert_eq!(rows.as_array().unwrap().len(), 2);
        Ok(())
    }
}

#[cfg(feature = "runtime-audit")]
#[test]
fn gate_exchange_runtime_sweep() -> Result<()> {
    let db = Arc::new(Mutex::new(Connection::open_with_flags(
        std::env::var("GATE_AUDIT_DB")?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?));
    let mut m: Value = read(&db, "meta", &"shop")?;
    m["_history"] = read(&db, "meta", &"history")?;
    for key in ["mstEventTutorial", "mstEvent"] {
        let handle = db.lock().unwrap();
        let mut stmt = handle.prepare("SELECT data FROM canonical WHERE name=? ORDER BY part")?;
        let mut bytes = Vec::new();
        for row in stmt.query_map([key], |r| r.get::<_, Vec<u8>>(0))? {
            bytes.extend(row?);
        }
        m[key] = rmp_serde::from_slice(&bytes)?;
    }
    master_view::archive_terminal(&mut m["mstEvent"])?;
    let at = 1798400000;
    assert!(
        !rows(&m, "mstEvent")?
            .iter()
            .any(|e| e["endedAt"].as_i64().unwrap() < at
                && e["finishedAt"].as_i64().unwrap() > at
                && e["bannerId"] == 0
                && e["noticeBannerId"] == 0)
    );
    let seed = json!({"userGame":[{"userId":1,"qp":5000000,"rarePri":1000}],"battle":[],"userShop":[],"userQuest":[],"userEvent":[],"userItem":[{"userId":1,"itemId":3,"num":9999999}],"userPresentBox":[],"userSvt":[],"userSvtCollection":[]});
    let buy = |t: &mut Value, c: &mut BTreeMap<String, i64>, id: i64| -> Result<()> {
        let f = serde_json::from_value(json!({"id":id,"num":1}))?;
        workshop::purchase(&m, t, c, &f, at).with_context(|| format!("offer {id}"))?;
        Ok(())
    };
    for (event, id, q) in [
        (80249, 6000312, 1000413),
        (80300, 6000438, 1000011),
        (80372, 6000657, 3001100),
    ] {
        let mut t = seed.clone();
        let mut c = BTreeMap::new();
        let f = serde_json::from_value(json!({"eventId":event,"flagId":1}))?;
        let call = |t: &mut Value| account::edit(&m, t, "/tutorial/eventFlagSet", &f, at);
        assert!(call(&mut t).is_err());
        t["userQuest"] =
            json!([{"userId":1,"questId":q,"clearNum":1,"status":0,"expireAt":0,"questPhase":99}]);
        buy(&mut t, &mut c, id)?;
        call(&mut t)?;
        call(&mut t)?;
        assert_eq!(t["userEvent"][0]["tutorial"], 2);
        assert!(buy(&mut t, &mut c, id).is_err());
    }
    let mut unlocked_gates = 0;
    for offer in rows(&m, "mstShop")?
        .iter()
        .filter(|r| r["purchaseType"] == 6)
    {
        let id = offer["id"].as_i64().unwrap();
        let mut t = seed.clone();
        let mut c = BTreeMap::new();
        let mut clears = BTreeSet::new();
        for rule in rows(&m, "mstShopRelease")?
            .iter()
            .filter(|r| r["shopId"] == id)
        {
            let target = rule["condValues"][0].as_i64().unwrap();
            match rule["condType"].as_i64().unwrap() {
                1 | 46 => {
                    clears.insert(target);
                }
                36 => (),
                113 => {
                    for inner in rows(&m, "mstCommonRelease")?
                        .iter()
                        .filter(|r| r["id"] == target)
                    {
                        assert_eq!(inner["condType"], 1);
                        clears.insert(inner["condId"].as_i64().unwrap());
                    }
                }
                _ => anyhow::bail!("unexpected opening condition for {id}"),
            }
        }
        t["userQuest"]=Value::Array(clears.into_iter().map(|q|json!({"userId":1,"questId":q,"clearNum":1,"questPhase":99,"status":0,"expireAt":0})).collect());
        buy(&mut t, &mut c, id)?;
        assert!(workshop::owns_opening(&t, id));
        unlocked_gates += 1;
    }
    assert_eq!(unlocked_gates, 53);
    println!("verified {unlocked_gates} quest opening offers");
    let window = workshop::project_master(&m, at)?;
    let mut choices = 0;
    for gate in rows(&m, "mstShopRelease")?
        .iter()
        .filter(|r| r["condType"] == 39)
    {
        let id = gate["shopId"].as_i64().unwrap();
        let mut unlocked = seed.clone();
        unlocked["userQuest"] =
            json!([{"userId":1,"questId":1000011,"clearNum":1,"expireAt":0,"status":0}]);
        let mut stock = BTreeMap::new();
        buy(&mut unlocked, &mut stock, id)?;
        assert_eq!(unlocked["userGame"][0]["rarePri"], 997);
        let mut count = 0;
        for rule in rows(&window, "mstShopRelease")?
            .iter()
            .filter(|r| r["condType"] == 35 && r["condValues"] == json!([id]))
        {
            let product = rule["shopId"].as_i64().unwrap();
            let offer = rows(&window, "mstShop")?
                .iter()
                .find(|r| r["id"] == product)
                .unwrap();
            assert!(offer["closedAt"].as_i64().unwrap() > at);
            let mut t = unlocked.clone();
            let mut c = stock.clone();
            t["userShop"] = json!([]);
            assert!(buy(&mut t, &mut c, product).is_err());
            t = unlocked.clone();
            buy(&mut t, &mut c, product)?;
            assert_eq!(t["userPresentBox"][0]["objectId"], offer["targetIds"][0]);
            assert!(buy(&mut t, &mut c, product).is_err());
            assert!(buy(&mut t, &mut c, id).is_err());
            // Migrated saves may have the redeemed product but no opening row.
            t["userShop"]
                .as_array_mut()
                .unwrap()
                .retain(|r| r["shopId"] != id);
            assert!(buy(&mut t, &mut BTreeMap::new(), id).is_err());
            count += 1;
        }
        assert!(count > 0, "no options for {id}");
        choices += count;
    }
    assert_eq!(choices, 96);
    let live: BTreeSet<_> = rows(&m, "mstItem")?
        .iter()
        .filter(|r| r["startedAt"].as_i64().unwrap() <= at && r["endedAt"].as_i64().unwrap() > at)
        .map(|r| r["id"].as_i64().unwrap())
        .collect();
    for shop in rows(&window, "mstShop")?.iter().filter(|r| {
        r["eventId"] == 0
            && (r["shopType"] == 2 || r["shopType"] == 3)
            && r["purchaseType"] == 1
            && r["openedAt"].as_i64().unwrap() <= at
            && r["closedAt"].as_i64().unwrap() > at
    }) {
        assert!(
            rows(shop, "targetIds")?
                .iter()
                .all(|v| live.contains(&v.as_i64().unwrap()))
        );
    }
    println!("verified {choices} selection products and all projected item windows");
    let mut archive = 0;
    for r in rows(&m, "mstShop")?.iter().filter(|r| r["shopType"] == 16) {
        let mut t = seed.clone();
        let mut c = BTreeMap::new();
        buy(&mut t, &mut c, r["id"].as_i64().unwrap())?;
        assert_eq!(t["userPresentBox"][0]["objectId"], r["targetIds"][0]);
        archive += 1;
    }
    let mut ids: Vec<_> = rows(&m, "mstShop")?
        .iter()
        .filter(|r| r["eventId"] == 80292 || r["eventId"] == 80379)
        .map(|r| r["id"].as_i64().unwrap())
        .collect();
    ids.sort_by_key(|id| (*id == 80292017, *id == 80292016, *id));
    assert_eq!(ids.len(), 41);
    let mut t = seed.clone();
    let mut c = BTreeMap::new();
    t["userItem"] = json!([{"userId":1,"itemId":94050903,"num":100000},{"userId":1,"itemId":94050902,"num":100000},{"userId":1,"itemId":94071905,"num":1}]);
    t["userQuest"]=Value::Array(rows(&m,"mstShopRelease")?.iter().filter(|r|r["condType"]==1 && ids.iter().any(|id|r["shopId"]==*id)).map(|r|json!({"userId":1,"questId":r["condValues"][0],"clearNum":1,"expireAt":0,"status":0})).collect());
    for id in &ids {
        assert!(buy(&mut t, &mut c, *id).is_err());
    }
    t["userShop"] =
        json!([{"userId":1,"shopId":6000420,"num":1},{"userId":1,"shopId":6000668,"num":1}]);
    for id in ids {
        if id == 80292017 {
            let mut bad = t.clone();
            bad["userGame"][0]["qp"] = json!(0);
            let copy = bad.clone();
            let before = c.clone();
            assert!(buy(&mut bad, &mut c, id).is_err());
            assert_eq!(bad, copy);
            assert_eq!(c, before);
        }
        buy(&mut t, &mut c, id)?;
    }
    assert_eq!(t["userItem"][0]["num"], 100000);
    assert_eq!(t["userItem"][2]["num"], 1);
    assert_eq!(t["userGame"][0]["qp"], 4890000);
    assert!(buy(&mut t, &mut c, 80292017).is_err());
    buy(&mut t, &mut c, 80292000)?;
    buy(&mut t, &mut c, 80292017)?;
    assert_eq!(t["userItem"][0]["num"], 100000);
    println!("3 tutorial gates, 41 interlude offers, {archive} archive offers verified");
    Ok(())
}
#[cfg(feature = "runtime-audit")]
#[test]
fn history_pool_runtime_sweep() -> Result<()> {
    let db = Arc::new(Mutex::new(Connection::open_with_flags(
        std::env::var("GATE_AUDIT_DB")?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?));
    let data: Value = read(&db, "meta", &"history")?;
    let catalog: Option<summon_rules::Catalog> = read(&db, "meta", &"summon")?;
    let catalog = catalog.context("summon catalog")?;
    let fs = data.as_array().context("families")?;
    let master = json!({"_history":data});
    let mut mounted = 0;
    for (i, f) in fs.iter().enumerate() {
        let other = &fs[(i + 1) % fs.len()];
        let mut c = BTreeMap::new();
        historical::activate(f, &mut c)?;
        let mut pools = vec![];
        catalog.mount_history(&c, &mut pools)?;
        mounted += usize::from(!pools.is_empty());
        if f["id"] == 80442 {
            let targets: BTreeSet<_> = catalog
                .pools
                .iter()
                .filter(|pool| pools.contains(&pool.gacha_id))
                .map(|pool| pool.pickup_target_svt_id)
                .collect();
            assert_eq!(targets, BTreeSet::from([704700, 2800100, 901700, 604700]));
            assert_eq!(pools.len(), 4);
        }
        let mut progress: Vec<_> = rows(f, "quests")?
            .iter()
            .map(|q| json!({"questId":q["id"],"clearNum":1}))
            .collect();
        let last = progress.pop().context("no quests")?;
        let before = c.clone();
        historical::reconcile(&data, &json!({"userQuest":progress}), &mut c);
        assert_eq!(c, before);
        historical::activate(other, &mut c)?;
        let quest = last["questId"].as_i64().context("settled quest")?;
        progress.push(last);
        let state = json!({"userQuest":progress});
        let mut legacy = c.clone();
        historical::reconcile(&data, &state, &mut legacy);
        historical::settle(&master, quest, &state, &mut c);
        assert_eq!(c, legacy);
        for e in rows(f, "events")? {
            assert_eq!(c[&format!("history:a2:{e}")], 0);
        }
        for e in rows(other, "events")? {
            assert_eq!(c[&format!("history:a2:{e}")], 1);
        }
        let mut expected = BTreeMap::new();
        historical::activate(other, &mut expected)?;
        let mut remaining = vec![];
        let mut wanted = vec![];
        catalog.mount_history(&c, &mut remaining)?;
        catalog.mount_history(&expected, &mut wanted)?;
        assert_eq!(remaining, wanted);
    }
    println!("history families={} with pickups={mounted}", fs.len());
    assert!(mounted > 0);
    Ok(())
}

#[cfg(feature = "runtime-audit")]
#[test]
fn historical_exchange_runtime_sweep() -> Result<()> {
    let db = Arc::new(Mutex::new(Connection::open_with_flags(
        std::env::var("GATE_AUDIT_DB")?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?));
    let mut master: Value = read(&db, "meta", &"shop")?;
    master["_history"] = read(&db, "meta", &"history")?;
    sweep_exchanges(master)
}

#[cfg(all(test, feature = "runtime-audit"))]
fn sweep_exchanges(master: Value) -> Result<()> {
    let mut tested = BTreeSet::new();
    let mut guarded = 0;
    for family in rows(&master, "_history")? {
        let Some(offers) = family["shopIds"].as_array() else {
            continue;
        };
        for id in offers {
            let offer = rows(&master, "mstShop")?
                .iter()
                .find(|r| r["id"] == *id)
                .context("offer")?;
            let limit = offer["limitNum"].as_i64().context("stock")?;
            let bounded = !rows(family, "refresh")?.contains(&offer["baseShopId"]) && limit > 0;
            let qty = if bounded { limit } else { 1 };
            let pay = offer["itemIds"][0].clone();
            let cost = offer["prices"][0].as_i64().context("cost")? * qty;
            let mut tables = json!({"userGame":[{"userId":1,"qp":0,"stone":0,"freeStone":0}],
                "userItem":[{"userId":1,"itemId":pay,"num":cost+1}],
                "battle":[],"userShop":[],"userSvtCollection":[],"userCommandCode":[],
                "userSvtCoin":[],"userPresentBox":[],"userEquip":[]});
            let mut counters = BTreeMap::new();
            historical::activate(family, &mut counters)?;
            let fields = serde_json::from_value(json!({"id":id,"num":qty}))?;
            workshop::purchase(&master, &mut tables, &mut counters, &fields, 1797242000)
                .with_context(|| format!("failed offer {id}"))?;
            assert_eq!(tables["userItem"][0]["num"], 1, "payment {id}");
            assert_eq!(tables["userShop"][0]["num"], qty, "stock {id}");
            let target = &offer["targetIds"][0];
            let amount = offer["setNum"].as_i64().context("amount")? * qty;
            match offer["purchaseType"].as_i64().context("kind")? {
                1 => {
                    let item = rows(&master, "mstItem")?
                        .iter()
                        .find(|r| r["id"] == *target)
                        .context("item")?;
                    if item["type"] == 29 {
                        assert_eq!(tables["userSvtCoin"][0]["num"], amount);
                    } else if *target == 1 {
                        assert_eq!(tables["userGame"][0]["qp"], amount);
                    } else {
                        assert!(
                            rows(&tables, "userItem")?
                                .iter()
                                .any(|r| r["itemId"] == *target && r["num"] == amount)
                                || rows(&tables, "userPresentBox")?
                                    .iter()
                                    .any(|r| r["objectId"] == *target && r["num"] == amount),
                            "item {id}"
                        );
                    }
                }
                2 => assert_eq!(tables["userEquip"][0]["equipId"], *target),
                4 | 19 => {
                    assert_eq!(tables["userPresentBox"][0]["objectId"], *target);
                    assert_eq!(tables["userPresentBox"][0]["num"], amount);
                }
                14 => assert_eq!(
                    tables["userSvtCollection"][0]["costumeIds"][0],
                    -(target.as_i64().context("costume")? % 100)
                ),
                _ => anyhow::bail!("unexpected exchange {id}"),
            }
            if bounded {
                let key = format!("history:unique:shop:{}", offer["baseShopId"]);
                assert_eq!(counters[&key], limit);
                // Simulate a missing native stock record without losing the account guard.
                tables["userShop"] = json!([]);
                tables["userItem"][0]["num"] = json!(cost + 1);
                counters.retain(|k, _| k.starts_with("history:"));
                assert!(
                    workshop::purchase(&master, &mut tables, &mut counters, &fields, 1797242001)
                        .is_err()
                );
                guarded += 1;
            }
            assert!(tested.insert(id.as_i64().context("shop id")?));
        }
    }
    println!(
        "local purchased {} offers, checked {guarded} persistent stock caps",
        tested.len()
    );
    assert!(!tested.is_empty());
    Ok(())
}

#[cfg(feature = "runtime-audit")]
#[test]
fn starter_skill_runtime_sweep() -> Result<()> {
    let db = Arc::new(Mutex::new(Connection::open_with_flags(
        std::env::var("GATE_AUDIT_DB")?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?));
    let mut m = json!({});
    for key in [
        "mstSvt",
        "mstSvtSkill",
        "mstSvtSkillRelease",
        "mstSkillLv",
        "mstCombineSkill",
    ] {
        m[key] = read(&db, "table", &key)?;
    }
    let at = 1798400000;
    for form in [0, 12, 13, 17, 18, 19, 20] {
        let mut t = json!({"userGame":[{"userId":1,"qp":100000000}],
            "userSvt":[{"userId":1,"id":1,"svtId":800100,"status":-127,"limitCount":4,"dispLimitCount":form,"lv":80,"skillLv1":1,"skillLv2":1,"skillLv3":1}],
            "userSvtCollection":[{"userId":1,"svtId":800100,"skillLv1":1,"skillLv2":1,"skillLv3":1}]});
        t["userQuest"] = Value::Array(
            training::list(&m, "mstSvtSkill")
                .filter(|r| r["svtId"] == 800100 && r["condQuestId"] != 0)
                .map(|r| json!({"questId":r["condQuestId"],"questPhase":99,"clearNum":1}))
                .collect(),
        );
        let items: BTreeSet<_> = training::list(&m, "mstCombineSkill")
            .filter(|r| r["id"] == 800100)
            .flat_map(|r| training::list(r, "itemIds"))
            .filter_map(Value::as_i64)
            .collect();
        t["userItem"] = Value::Array(
            items
                .into_iter()
                .map(|id| json!({"userId":1,"itemId":id,"num":999}))
                .collect(),
        );
        for num in 1..=3 {
            let skill =
                support_projection::selected(&m, "mstSvtSkill", &t["userSvt"][0], &t, at, num)
                    .context("starter slot")?;
            let fields: Fields = serde_json::from_value(
                json!({"baseUserSvtId":1,"num":num,"skillId":skill["skillId"]}),
            )?;
            for lv in 1..10 {
                progression::skill(&m, &mut t, &fields, at)
                    .with_context(|| format!("form {form} slot {num} level {lv}"))?;
                assert_eq!(t["userSvtCollection"][0][format!("skillLv{num}")], lv + 1);
            }
            assert!(progression::skill(&m, &mut t, &fields, at).is_err());
        }
    }
    Ok(())
}

#[cfg(feature = "runtime-audit")]
#[test]
fn scripted_main_result_without_compiled_policy() -> Result<()> {
    let db = Arc::new(Mutex::new(Connection::open_with_flags(
        std::env::var("GATE_AUDIT_DB")?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?));
    let mut master = json!({});
    for table in ["mstAi", "mstAiAct", "mstAiField"] {
        master[table] = read(&db, "table", &table)?;
    }
    let key = ("pre-russia", 1000607, 4, 0);
    let mut model: battle_extended::Model = read(&db, "battle_extended_models", &key)?;
    let mut entry: Value = read(&db, "battle_catalog_entries", &key)?;
    let battle = json!({"questId":key.1,"questPhase":key.2,"battleInfo":{"enemyDeck":entry["definition"]["decks"]}});
    let report = json!({"battleResult":1,"winResult":2,"elapsedTurn":3,"reachedWave":1});
    assert!(model.result_policy().is_none());
    model.validate_result(&master, &entry, &battle, &report)?;
    for (key, value) in [
        ("winResult", 3),
        ("elapsedTurn", 0),
        ("reachedWave", 2),
        ("battleResult", 2),
    ] {
        let mut bad = report.clone();
        bad[key] = json!(value);
        assert!(
            model
                .validate_result(&master, &entry, &battle, &bad)
                .is_err()
        );
    }
    let mut wrong = entry.clone();
    wrong["definition"]["enemies"][0]["aiId"] = json!(0);
    assert!(
        model
            .validate_result(&master, &wrong, &battle, &report)
            .is_err()
    );
    entry["enemy_select"] = json!(1);
    assert!(
        model
            .validate_result(&master, &entry, &battle, &report)
            .is_err()
    );
    entry["enemy_select"] = json!(0);
    model.source["result_policy"] = json!({});
    assert!(
        model
            .validate_result(&master, &entry, &battle, &report)
            .is_err()
    );
    model
        .source
        .as_object_mut()
        .unwrap()
        .remove("result_policy");
    master["mstAiAct"] = json!([]);
    assert!(
        model
            .validate_result(&master, &entry, &battle, &report)
            .is_err()
    );
    Ok(())
}

#[cfg(feature = "runtime-audit")]
#[test]
fn historical_shop_wire_and_purchase_agree_on_expired_pack() -> Result<()> {
    let db = Arc::new(Mutex::new(Connection::open_with_flags(
        std::env::var("GATE_AUDIT_DB")?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?));
    let mut source: Value = read(&db, "meta", &"shop")?;
    let history: Value = read(&db, "meta", &"history")?;
    let mut shops = json!({});
    shops["mstShop"] = read(&db, "window", &"mstShop")?;
    let mut tables = json!({});
    for name in ["mstEvent", "mstItem", "mstEventDetail"] {
        let handle = db.lock().unwrap();
        let mut stmt = handle.prepare("SELECT data FROM canonical WHERE name=? ORDER BY part")?;
        let mut bytes = Vec::new();
        for part in stmt.query_map([name], |row| row.get::<_, Vec<u8>>(0))? {
            bytes.extend(part?);
        }
        tables[name] = rmp_serde::from_slice(&bytes)?;
    }
    let at = 1_797_242_000;
    let mut counts = BTreeMap::new();
    let mut ids = BTreeSet::new();
    for f in history.as_array().context("families")? {
        historical::activate(f, &mut counts)?;
        ids.extend(
            f["shopIds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64),
        );
    }
    let open = workshop::open_events(&history, &counts);
    let display: BTreeMap<_, _> = rows(&shops, "mstShop")?
        .iter()
        .filter_map(|r| Some((r["id"].as_i64()?, r["eventId"].as_i64()?)))
        .collect();
    let mut owners = BTreeMap::new();
    let mut item_ids = BTreeSet::new();
    for offer in rows_mut(&mut source, "mstShop")? {
        let id = offer["id"].as_i64().context("shop id")?;
        if ids.contains(&id) {
            owners.insert(id, offer["eventId"].as_i64().context("event id")?);
            offer["closedAt"] = json!(1451520000);
            item_ids.extend(rows(offer, "itemIds")?.iter().filter_map(Value::as_i64));
            if matches!(offer["purchaseType"].as_i64(), Some(1 | 18)) {
                item_ids.extend(rows(offer, "targetIds")?.iter().filter_map(Value::as_i64));
            }
        }
    }
    for row in rows_mut(&mut shops, "mstShop")? {
        if row["id"].as_i64().is_some_and(|id| ids.contains(&id)) {
            row["closedAt"] = json!(1451520000);
        }
    }
    // Force all three original deadlines in memory only. Keep the actual IDs,
    // prices, stock, and rerun ownership from the installed pack.
    for input in [&mut tables, &mut source] {
        for item in rows_mut(input, "mstItem")? {
            if item["id"].as_i64().is_some_and(|id| item_ids.contains(&id)) {
                item["endedAt"] = json!(1767139200);
            }
        }
    }
    for event in rows_mut(&mut tables, "mstEvent")? {
        if event["id"].as_i64().is_some_and(|id| open.contains(&id)) {
            event["finishedAt"] = json!(1451520000);
        }
    }
    let mut view = workshop::project_with_items(&shops, &tables, at)?;
    let window = workshop::ExchangeWindow::project(&mut view, &source, &history, &open, at)?;
    let projected = window.events(&mut tables["mstEvent"], at)?;
    let original_details = rows(&tables, "mstEventDetail")?.to_vec();
    workshop::ExchangeWindow::complete_details(&mut tables["mstEventDetail"], &projected)?;
    let details = rows(&tables, "mstEventDetail")?;
    assert!(details.starts_with(&original_details));
    for id in &projected {
        assert!(
            details.iter().any(|r| r["eventId"] == *id),
            "missing event detail {id}"
        );
    }
    eprintln!(
        "exchange events {}, added details {}",
        projected.len(),
        details.len() - original_details.len()
    );
    window.items(&mut tables["mstItem"], at)?;
    let visible: BTreeSet<_> = rows(&tables, "mstEvent")?
        .iter()
        .filter(|e| e["finishedAt"].as_i64().is_some_and(|t| t > at))
        .map(|e| e["id"].as_i64().unwrap())
        .collect();
    let mut seen = BTreeSet::new();
    for row in rows(&view, "mstShop")? {
        let id = row["id"].as_i64().context("id")?;
        if ids.contains(&id) {
            assert_eq!(row["eventId"], display[&id]);
            assert!(visible.contains(&display[&id]), "expired display for {id}");
            assert!(visible.contains(&owners[&id]), "expired event for {id}");
            assert!(row["closedAt"].as_i64().unwrap() > at);
            seen.insert(id);
        }
    }
    assert!(!ids.is_empty());
    assert_eq!(seen, ids);
    let live: BTreeSet<_> = rows(&tables, "mstItem")?
        .iter()
        .filter(|i| i["endedAt"].as_i64().is_some_and(|end| end > at))
        .filter_map(|i| i["id"].as_i64())
        .collect();
    assert!(item_ids.is_subset(&live));
    assert!(
        !rows(&tables, "mstEvent")?.iter().any(|e| e["bannerId"] == 0
            && e["noticeBannerId"] == 0
            && e["endedAt"].as_i64().is_some_and(|end| end <= at)
            && e["finishedAt"].as_i64().is_some_and(|end| end > at)
            && e["noticeAt"].as_i64().is_some_and(|start| start <= at))
    );
    println!(
        "projected {} archived exchanges and {} items",
        seen.len(),
        item_ids.len()
    );
    source["_history"] = history;
    sweep_exchanges(source)
}
