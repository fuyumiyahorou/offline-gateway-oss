//! Local, declarative overlays. Read manifests once per candidate; commit only
//! after the complete pack and its dependent menu have been validated.
use super::*;
use sha2::{Digest, Sha256};
use std::{fs, io::Write};

use lsg_config::ModEntry as Entry;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    id: String,
    name: String,
    version: String,
    author: String,
    description: String,
    #[serde(default)]
    table_patches: Vec<Change>,
    #[serde(default)]
    asset_overrides: BTreeMap<String, String>,
    #[serde(default)]
    economy_override: BTreeMap<String, i64>,
}
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Change {
    table: String,
    key: BTreeMap<String, Value>,
    set: BTreeMap<String, Value>,
    #[serde(default)]
    insert: bool,
}
struct Item {
    manifest: Manifest,
    root: PathBuf,
    digest: [u8; 32],
}
#[derive(Default)]
pub(crate) struct Plan {
    items: BTreeMap<String, Item>,
    order: Vec<Entry>,
    revision: String,
    original: Option<String>,
    skipped: BTreeMap<String, String>,
}
fn local(root: &Path, file: &str) -> Result<PathBuf> {
    let rel = Path::new(file);
    ensure!(
        !file.is_empty()
            && !file.contains(':')
            && rel
                .components()
                .all(|p| matches!(p, std::path::Component::Normal(_))),
        "unsafe relative file"
    );
    let path = root.join(rel).canonicalize()?;
    ensure!(path.starts_with(root) && path.is_file(), "file outside mod");
    Ok(path)
}
fn valid(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn read_config(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.file_type().is_file(),
                "expected a regular configuration file"
            );
            Ok(Some(fs::read_to_string(path)?))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
impl Plan {
    pub(crate) fn scan(config: &Config) -> Result<Self> {
        let data = config
            .byo
            .layout
            .as_deref()
            .context("unified layout required")?;
        let path = config
            .byo
            .layout_config
            .as_deref()
            .context("missing layout config path")?;
        let mut p = Self::default();
        let mut hash = Sha256::new();
        let root = data.join("mods");
        if root.try_exists()? {
            let root = root.canonicalize()?;
            ensure!(root.starts_with(data.canonicalize()?), "mods outside data");
            for entry in fs::read_dir(&root)? {
                let Ok(entry) = entry else { continue };
                let id = entry.file_name().to_string_lossy().into_owned();
                if id.starts_with('.') || entry.path().is_file() {
                    continue;
                }
                let load = || -> Result<Item> {
                    ensure!(entry.file_type()?.is_dir(), "not a direct folder");
                    let dir = entry.path().canonicalize()?;
                    ensure!(
                        valid(&id) && dir.parent() == Some(root.as_path()),
                        "invalid mod folder"
                    );
                    let path = local(&dir, "mod.json")?;
                    ensure!(
                        fs::metadata(&path)?.len() <= 8 * 1024 * 1024,
                        "oversized manifest"
                    );
                    let raw = fs::read(path)?;
                    let m: Manifest = serde_json::from_slice(&raw)
                        .with_context(|| format!("invalid mod {id}"))?;
                    ensure!(
                        m.id == id && !m.name.trim().is_empty() && !m.version.trim().is_empty(),
                        "mod identity mismatch"
                    );
                    for row in &m.table_patches {
                        ensure!(
                            row.table.starts_with("mst")
                                && valid(&row.table)
                                && !row.key.is_empty()
                                && !row.set.is_empty(),
                            "invalid table change"
                        );
                        ensure!(
                            row.key.iter().all(|(k, v)| valid(k)
                                && (v.is_i64() || v.is_string())
                                && !row.set.contains_key(k.as_str())),
                            "invalid key or attempt to overwrite key"
                        );
                        ensure!(
                            row.set.keys().all(|k| valid(k) && k != "id"),
                            "invalid field"
                        );
                    }
                    for (k, v) in &m.economy_override {
                        ensure!(
                            matches!(k.as_str(), "large_success_rate" | "super_success_rate")
                                && (0..=1000).contains(v),
                            "invalid economy parameter"
                        );
                    }
                    for (route, file) in &m.asset_overrides {
                        ensure!(
                            route.starts_with("/AssetStorages/")
                                && route.split('/').skip(1).all(valid),
                            "unsafe asset route"
                        );
                        local(&dir, file)?;
                    }
                    Ok(Item {
                        manifest: m,
                        root: dir,
                        digest: Sha256::digest(raw).into(),
                    })
                };
                match load() {
                    Ok(item) => {
                        p.items.insert(id, item);
                    }
                    Err(_) => {
                        p.skipped.insert(id, "目录、清单或资源校验失败".into());
                    }
                }
            }
        }
        p.original = read_config(path)?;
        let text = p.original.as_deref().unwrap_or_default();
        hash.update([u8::from(p.original.is_some())]);
        hash.update(Sha256::digest(text.as_bytes()));
        let entries = match lsg_config::mod_order(text)? {
            Some(order) => order,
            None if data.join("mods_order.json").try_exists()? => {
                let bytes = fs::read(local(&data.canonicalize()?, "mods_order.json")?)?;
                hash.update(&bytes);
                serde_json::from_slice::<Vec<Entry>>(&bytes)?
            }
            None => Vec::new(),
        };
        let mut seen = BTreeSet::new();
        for entry in entries {
            ensure!(
                valid(&entry.id) && seen.insert(entry.id.clone()),
                "invalid or duplicate mod order"
            );
            if p.items.contains_key(&entry.id) {
                p.order.push(entry)
            }
        }
        for (id, item) in &p.items {
            hash.update(item.digest);
            if !seen.contains(id) {
                p.order.push(Entry {
                    id: id.clone(),
                    enabled: true,
                })
            }
        }
        p.revision = format!("{:x}", hash.finalize());
        Ok(p)
    }
    fn select(&mut self, v: &Value) -> Result<()> {
        ensure!(v["revision"] == self.revision, "stale mod list");
        let next: Vec<Entry> = serde_json::from_value(v["order"].clone())?;
        let ids: BTreeSet<_> = next.iter().map(|e| &e.id).collect();
        ensure!(
            ids.len() == next.len() && ids.into_iter().eq(self.items.keys()),
            "invalid mod order"
        );
        self.order = next;
        self.validate_keys()
    }
    fn validate_keys(&self) -> Result<()> {
        let mut shapes = BTreeMap::new();
        for change in self.enabled().flat_map(|m| &m.manifest.table_patches) {
            let fields = change.key.keys().collect::<Vec<_>>();
            let shape = shapes
                .entry(&change.table)
                .or_insert_with(|| fields.clone());
            ensure!(
                *shape == fields,
                "inconsistent key columns for {}",
                change.table
            );
        }
        Ok(())
    }
    fn enabled(&self) -> impl Iterator<Item = &Item> {
        self.order
            .iter()
            .filter(|e| e.enabled)
            .map(|e| &self.items[&e.id])
    }
    fn report(&self) -> Value {
        let rows:Vec<_>=self.order.iter().map(|e|{
 let m=&self.items[&e.id].manifest;
 json!({"id":e.id,"enabled":e.enabled,"name":m.name,"author":m.author,"description":m.description,"version":m.version,
 "tables":m.table_patches.iter().map(|c|&c.table).collect::<BTreeSet<_>>().len(),"rows":m.table_patches.len(),"files":m.asset_overrides.len(),"economy":m.economy_override.len()})
 }).collect();
        let mut writers: BTreeMap<(&str, String, &str), Vec<&str>> = BTreeMap::new();
        for item in self.enabled() {
            let m = &item.manifest;
            let mut add = |table, key: String, field| {
                let list = writers.entry((table, key, field)).or_default();
                if list.last() != Some(&m.id.as_str()) {
                    list.push(&m.id)
                }
            };
            for c in &m.table_patches {
                for field in c.set.keys() {
                    add(
                        c.table.as_str(),
                        serde_json::to_string(&c.key).unwrap(),
                        field.as_str(),
                    );
                }
            }
            for field in m.asset_overrides.keys() {
                add("asset_overrides", "{}".into(), field.as_str())
            }
            for field in m.economy_override.keys() {
                add("economy_override", "{}".into(), field.as_str())
            }
        }
        let conflicts:Vec<_>=writers.into_iter().filter(|(_,v)|v.len()>1).map(|((table,key,field),ids)| json!({"table":table,"key":key,"field":field,"writers":ids,"winner":ids.last()})).collect();
        json!({"skipped":self.skipped,"revision":self.revision,"mods":rows,"conflicts":conflicts})
    }
    fn persist(&self, config: &Config) -> Result<()> {
        let path = config
            .byo
            .layout_config
            .as_deref()
            .context("missing layout config path")?;
        let text =
            lsg_config::with_mod_order(self.original.as_deref().unwrap_or_default(), &self.order)?;
        let mut tmp =
            tempfile::NamedTempFile::new_in(path.parent().context("configuration directory")?)?;
        tmp.write_all(text.as_bytes())?;
        if self.original.is_some() {
            let permissions = fs::metadata(path)?.permissions();
            ensure!(!permissions.readonly(), "read-only configuration");
            tmp.as_file().set_permissions(permissions)?;
        }
        tmp.as_file().sync_all()?;
        ensure!(
            Self::scan(config)?.revision == self.revision,
            "order changed"
        );
        if self.original.is_some() {
            tmp.persist(path)?;
        } else {
            tmp.persist_noclobber(path)?;
        }
        Ok(())
    }
}
impl Change {
    fn matches(&self, row: &Value) -> bool {
        self.key.iter().all(|(k, v)| row.get(k.as_str()) == Some(v))
    }
    fn apply(&self, rows: &mut Value, strict: bool) -> Result<()> {
        let rows = rows.as_array_mut().context("expected array")?;
        let mut hits = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| self.matches(r))
            .map(|(i, _)| i);
        let index = hits.next();
        ensure!(hits.next().is_none(), "ambiguous row in {}", self.table);
        if self.insert {
            let id = self
                .key
                .get("id")
                .and_then(Value::as_i64)
                .context("new row needs id")?;
            ensure!(
                self.key.len() == 1
                    && (1_950_000_000..1_960_000_000).contains(&id)
                    && index.is_none(),
                "invalid or occupied reserved id"
            );
            if !strict && rows.is_empty() {
                return Ok(());
            }
            let sample = rows.first().context("missing row schema")?;
            ensure!(sample["id"].is_i64(), "insert requires integer id schema");
            if strict {
                ensure!(
                    sample
                        .as_object()
                        .context("schema")?
                        .keys()
                        .all(|k| k == "id" || self.set.contains_key(k)),
                    "incomplete new row"
                );
            }
            let mut row = json!({"id":id});
            for (k, v) in &self.set {
                if let Some(old) = sample.get(k.as_str()) {
                    compatible(old, v)?;
                    row[k] = v.clone();
                } else {
                    ensure!(!strict, "unknown insert field {k}")
                }
            }
            rows.push(row);
            return Ok(());
        }
        let Some(i) = index else {
            ensure!(!strict, "unknown row in {}", self.table);
            return Ok(());
        };
        let row = &mut rows[i];
        ensure!(
            !strict || row.get("id").is_none() || self.key.contains_key("id"),
            "id must be part of the key"
        );
        for (k, v) in &self.set {
            if let Some(old) = row.get_mut(k.as_str()) {
                compatible(old, v)?;
                *old = v.clone();
            } else {
                ensure!(!strict, "unknown field {k} in {}", self.table)
            }
        }
        Ok(())
    }
}
fn compatible(old: &Value, new: &Value) -> Result<()> {
    ensure!(
        old.is_null() || std::mem::discriminant(old) == std::mem::discriminant(new),
        "field type mismatch"
    );
    if old.is_i64() {
        ensure!(new.is_i64(), "expected integer")
    }
    if let (Some(a), Some(b)) = (old.as_array(), new.as_array()) {
        for (x, y) in a.iter().zip(b) {
            compatible(x, y)?
        }
    }
    Ok(())
}
fn update(db: &Connection, name: &str, changes: &[&Change]) -> Result<()> {
    use patches::{put_record, record};
    let mut rows = record(db, "table", name)?.context("unknown mod table")?;
    let mut groups = BTreeSet::new();
    let group = GROUP_KEYS
        .iter()
        .find(|(k, _)| *k == name)
        .map(|(_, field)| *field);
    for c in changes {
        if let Some(key) = group {
            ensure!(!c.set.contains_key(key), "group key cannot change")
        }
        c.apply(&mut rows, true)?;
        if let Some(key) = group {
            let row = rows
                .as_array()
                .unwrap()
                .iter()
                .find(|r| c.matches(r))
                .context("modified group key")?;
            groups.insert(row[key].as_i64().context("invalid group")?);
        }
    }
    put_record(db, "table", name, &rows)?;
    if let Some(key) = group {
        for id in groups {
            let group: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .filter(|x| x[key] == id)
                .collect();
            put_record(db, name, id, &json!(group))?;
        }
    }
    for kind in ["window", "structural"] {
        if let Some(mut view) = record(db, kind, name)? {
            for c in changes {
                c.apply(&mut view, false)?
            }
            put_record(db, kind, name, &view)?;
        }
    }
    for key in ["core", "shop"] {
        if let Some(mut part) = record(db, "meta", key)?
            && let Some(table) = part.get_mut(name)
            && table.is_array()
        {
            for c in changes {
                c.apply(table, false)?
            }
            put_record(db, "meta", key, &part)?;
        }
    }
    let data = canonical(db, "canonical", name)?;
    if !data.is_empty() {
        let mut view: Value = rmp_serde::from_slice(&data)?;
        for c in changes {
            c.apply(&mut view, false)?
        }
        put_view(db, name, &view)?;
    }
    Ok(())
}
fn canonical(db: &Connection, source: &str, name: &str) -> Result<Vec<u8>> {
    let mut stmt = db.prepare(&format!(
        "SELECT data FROM {source} WHERE name=? ORDER BY part"
    ))?;
    let mut chunks = stmt.query([name])?;
    let mut bytes = Vec::new();
    while let Some(row) = chunks.next()? {
        bytes.extend_from_slice(row.get_ref(0)?.as_blob()?);
    }
    Ok(bytes)
}
fn put_view(db: &Connection, name: &str, value: &Value) -> Result<()> {
    let mut data = Vec::new();
    lsg_crypto_codec::master_stream::write_canonical(&mut data, value)?;
    db.execute(
        "INSERT OR REPLACE INTO temp.views VALUES(?,0,?)",
        (name, data),
    )?;
    Ok(())
}
impl Plan {
    pub(super) fn auto_apply(
        mut self,
        db: &Connection,
        layer: &mut patches::Layer,
        config: &Config,
    ) -> Result<()> {
        // Retry only on failure. Each attempt starts from the unchanged official layer.
        let attempt = |plan: &Self, commit: bool| -> Result<Option<patches::Layer>> {
            let mut next = layer.clone();
            db.execute_batch("SAVEPOINT mod_candidate")?;
            let valid = plan.apply(db, &mut next, config).is_ok();
            db.execute_batch(if valid && commit {
                "RELEASE mod_candidate"
            } else {
                "ROLLBACK TO mod_candidate; RELEASE mod_candidate"
            })?;
            Ok(valid.then_some(next))
        };
        if let Some(next) = attempt(&self, true)? {
            *layer = next;
        } else {
            let requested = std::mem::take(&mut self.order);
            for mut entry in requested {
                if !entry.enabled {
                    continue;
                }
                self.order.push(entry.clone());
                if attempt(&self, false)?.is_none() {
                    self.order.pop();
                    self.skipped.insert(
                        std::mem::take(&mut entry.id),
                        "与当前主表或已加载的 Mod 不兼容".into(),
                    );
                }
            }
            self.apply(db, layer, config)?;
        }
        for id in self.skipped.keys() {
            eprintln!("Skipped Mod: {id:?}");
        }
        layer.skipped_mods = self.skipped;
        Ok(())
    }
    pub(super) fn apply(
        &self,
        db: &Connection,
        layer: &mut patches::Layer,
        config: &Config,
    ) -> Result<()> {
        if self.enabled().next().is_none() {
            return Ok(());
        }
        self.validate_keys()?;
        let mut pin = Sha256::new();
        pin.update(layer.pin.as_bytes());
        let mut tables: BTreeMap<&str, Vec<&Change>> = BTreeMap::new();
        for item in self.enabled() {
            let m = &item.manifest;
            layer.mods.push(m.id.clone());
            pin.update(item.digest);
            for c in &m.table_patches {
                tables.entry(&c.table).or_default().push(c)
            }
            for (route, file) in &m.asset_overrides {
                let bytes = fs::read(local(&item.root, file)?)?;
                ensure!(!bytes.is_empty(), "empty asset override");
                pin.update(Sha256::digest(&bytes));
                layer.mod_routes.insert(route.clone());
                layer.files.insert(route.clone(), bytes.into());
            }
            layer.economy.extend(m.economy_override.clone());
        }
        if layer.ids.is_empty() {
            patches::initialize(db)?;
        }
        for (table, changes) in tables {
            update(db, table, &changes).with_context(|| format!("mod table {table}"))?;
        }
        if !layer.economy.is_empty() {
            let mut core = patches::record(db, "meta", "core")?.context("core")?;
            core["_mod_training"] = json!(layer.economy);
            economy_rules::training_success(
                &core,
                economy_rules::Economy::parse(&config.business.economy)?,
                0,
            )?;
            patches::put_record(db, "meta", "core", &core)?;
        }
        layer.pin = format!("{:x}", pin.finalize());
        Ok(())
    }
}
// The DLC delta contains complete snapshots of some tables. Overlay only
// its differences from the base, not its stale copies of untouched fields.
fn compose(base: &Value, lower: &Value, top: &Value) -> Result<Value> {
    if top == base {
        return Ok(lower.clone());
    }
    if lower == base || lower == top {
        return Ok(top.clone());
    }
    if let (Some(a), Some(b), Some(c)) = (base.as_object(), lower.as_object(), top.as_object()) {
        let mut result = lower.clone();
        let map = result.as_object_mut().unwrap();
        for k in a.keys() {
            if !c.contains_key(k) {
                map.remove(k);
            }
        }
        for (k, v) in c {
            let next = match (a.get(k), b.get(k)) {
                (Some(old), Some(current)) => compose(old, current, v)?,
                _ => v.clone(),
            };
            map.insert(k.clone(), next);
        }
        return Ok(result);
    }
    if let (Some(a), Some(b), Some(c)) = (base.as_array(), lower.as_array(), top.as_array())
        && a.first().is_some_and(Value::is_object)
    {
        for key in ["id", "gacha_id"] {
            let by_id = |rows: &Vec<Value>| -> Option<BTreeMap<i64, usize>> {
                let index: BTreeMap<_, _> = rows
                    .iter()
                    .enumerate()
                    .map(|(i, v)| Some((v[key].as_i64()?, i)))
                    .collect::<Option<_>>()?;
                (index.len() == rows.len()).then_some(index)
            };
            if let (Some(aa), Some(bb), Some(cc)) = (by_id(a), by_id(b), by_id(c)) {
                let mut result = top.clone();
                let items = result.as_array_mut().unwrap();
                for (id, i) in bb {
                    match (aa.get(&id), cc.get(&id)) {
                        (Some(old), Some(target)) => {
                            items[*target] = compose(&a[*old], &b[i], &c[*target])?
                        }
                        (None, None) => items.push(b[i].clone()),
                        (None, Some(_)) => bail!("reserved row collides with DLC"),
                        _ => {}
                    }
                }
                return Ok(result);
            }
        }
        // Composite rows in existing packs retain their base order.
        ensure!(
            b.len() >= a.len() && c.len() >= a.len(),
            "ambiguous DLC row removal"
        );
        let mut result = top.clone();
        let items = result.as_array_mut().unwrap();
        for (i, old) in a.iter().enumerate() {
            if old != &b[i] {
                ensure!(
                    [
                        "id",
                        "lv",
                        "svtId",
                        "skillId",
                        "treaureDeviceId",
                        "questId",
                        "phase",
                        "num"
                    ]
                    .iter()
                    .all(|k| old[*k] == c[i][*k]),
                    "ambiguous DLC row order"
                );
                items[i] = compose(old, &b[i], &c[i])?;
            }
        }
        items.extend_from_slice(&b[a.len()..]);
        return Ok(result);
    }
    Ok(top.clone())
}
pub(super) fn finish_dlc(db: &Connection) -> Result<()> {
    let rows = {
        let mut s=db.prepare("SELECT u.kind,u.id FROM temp.updates u JOIN addon.records d ON d.kind=u.kind AND d.id=u.id")?;
        s.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (kind, id) in rows {
        let read = |source: &str| -> Result<Value> {
            let bytes: Vec<u8> = db
                .query_row(
                    &format!("SELECT payload FROM {source} WHERE kind=? AND id=?"),
                    (&kind, &id),
                    |r| r.get(0),
                )
                .context("DLC row collision")?;
            Ok(rmp_serde::from_slice(&bytes)?)
        };
        let value = compose(
            &read("main.records")?,
            &read("updates")?,
            &read("addon.records")?,
        )?;
        db.execute(
            "UPDATE updates SET payload=? WHERE kind=? AND id=?",
            (rmp_serde::to_vec_named(&value)?, kind, id),
        )?;
    }
    let names = {
        let mut stmt =
            db.prepare("SELECT name FROM views INTERSECT SELECT name FROM addon.canonical")?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for name in names {
        let get =
            |src| -> Result<Value> { Ok(rmp_serde::from_slice(&canonical(db, src, &name)?)?) };
        put_view(
            db,
            &name,
            &compose(
                &get("main.canonical")?,
                &get("views")?,
                &get("addon.canonical")?,
            )?,
        )?;
    }
    Ok(())
}
pub(crate) fn manage(gateway: &Mutex<Gateway>, action: &str, v: &Value) -> Result<Value> {
    let (config, mounted) = {
        let current = gateway.lock().map_err(|_| anyhow::anyhow!("busy"))?;
        (
            current.config.clone(),
            current.pack.as_ref().and_then(|p| p.dlc.clone()),
        )
    };
    let mut plan = Plan::scan(&config)?;
    if action == "mods" {
        let g = gateway.lock().map_err(|_| anyhow::anyhow!("busy"))?;
        if let Some(layer) = g.patch_layer() {
            for e in &mut plan.order {
                if let Some(reason) = layer.skipped_mods.get(&e.id) {
                    e.enabled = false;
                    plan.skipped.insert(e.id.clone(), reason.clone());
                }
            }
        }
    }
    if action != "mods" {
        plan.select(v)?;
    }
    if action != "mods_save" {
        return Ok(plan.report());
    }
    // Prepare without opening new writable slots. No live state is touched if a
    // manifest, table, dependency or resource fails to validate.
    let mut next = Pack::candidate(
        &config,
        config.business.runtime_pack.as_deref().context("runtime")?,
        Some(&plan),
        mounted,
    )?;
    let mut g = gateway.lock().map_err(|_| anyhow::anyhow!("busy"))?;
    ensure!(
        g.story_assets().map(|a| a.pin.clone()) == next.story_assets().map(|a| a.pin.clone()),
        "restart after changing DLC"
    );
    ensure!(
        g.patch_layer().context("pack")?.ids == next.patch_layer().context("pack")?.ids,
        "restart after changing patches"
    );
    plan.persist(&config)?;
    // Keep the existing authenticated connections, delivery and active selection.
    std::mem::swap(&mut next.slots, &mut g.slots);
    next.active_slot = g.active_slot;
    next.title_slot = g.title_slot;
    next.pending_delivery = g.pending_delivery.take();
    next.streaming = g.streaming;
    *g = next;
    drop(g);
    Ok(Plan::scan(&config)?.report())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Result<(tempfile::TempDir, Config, PathBuf)> {
        let tmp = tempfile::tempdir()?;
        let data = tmp.path().join("data");
        let base = data.join("base");
        fs::create_dir_all(&base)?;
        let path = base.join("runtime_master.sqlite");
        let db = Connection::open(&path)?;
        db.execute_batch("CREATE TABLE records(kind TEXT,id BLOB,payload BLOB,PRIMARY KEY(kind,id));CREATE TABLE canonical(name TEXT,part INTEGER,data BLOB);")?;
        let rows = json!([{"id":7,"cost":1,"label":"old","count":0}]);
        for (kind, k, v) in [
            ("table", "mstShopDemo", rows.clone()),
            ("structural", "mstShopDemo", rows.clone()),
            ("window", "mstShopDemo", rows.clone()),
            ("meta", "core", json!({"mstShopDemo":rows})),
            ("meta", "shop", json!({"mstShopDemo":rows})),
        ] {
            db.execute(
                "INSERT INTO records VALUES(?,?,?)",
                (kind, rmp_serde::to_vec(k)?, rmp_serde::to_vec_named(&v)?),
            )?;
        }
        db.execute(
            "INSERT INTO canonical VALUES('mstShopDemo',0,?)",
            [rmp_serde::to_vec_named(&rows)?],
        )?;
        drop(db);
        let patch = data.join("patches/hot");
        fs::create_dir_all(&patch)?;
        fs::write(
            patch.join("patch.json"),
            serde_json::to_vec(
                &json!({"id":"hot","order":1,"base_pin":expansion::hash(&path)?,"master_delta":{"mstShopDemo":[{"id":7,"cost":2,"count":8}]}}),
            )?,
        )?;
        for (id, price) in [("a", 3), ("b", 4)] {
            let dir = data.join("mods").join(id);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join("demo.bin"), id)?;
            let m = json!({"id":id,"name":id,"version":"1","author":"test","description":"demo",
 "table_patches":[{"table":"mstShopDemo","key":{"id":7},"set":{"cost":price}}],
 "asset_overrides":{"/AssetStorages/Android/demo.bin":"demo.bin"},"economy_override":{"large_success_rate":price}});
            fs::write(dir.join("mod.json"), serde_json::to_vec(&m)?)?;
        }
        let config = Config::load(&tmp.path().join("config.toml"))?;
        Ok((tmp, config, base))
    }
    #[test]
    fn discovery_skips_bad_manifests_and_rolls_back_incompatible_rows() -> Result<()> {
        let (tmp, c, master) = fixture()?;
        let folder = tmp.path().join("data/mods/bad");
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("mod.json"), "{")?;
        let mut plan = Plan::scan(&c)?;
        assert!(plan.skipped.contains_key("bad"));
        assert_eq!(plan.enabled().count(), 2);
        plan.items.get_mut("a").unwrap().manifest.table_patches[0].table = "mstMissing".into();
        let master = master.join("runtime_master.sqlite");
        let db = Connection::open(&master)?;
        let mut layer = patches::apply(&db, &tmp.path().join("data/patches"), &master, None)?;
        plan.auto_apply(&db, &mut layer, &c)?;
        assert_eq!(layer.mods, ["b"]);
        assert_eq!(layer.skipped_mods.len(), 2);
        Ok(())
    }
    #[test]
    fn legacy_order_migrates_on_save_only_and_never_overrides_toml() -> Result<()> {
        let (tmp, c, _) = fixture()?;
        let legacy = tmp.path().join("data/mods_order.json");
        let cfg = tmp.path().join("config.toml");
        let original = "# 中文说明\r\neconomy = \"超懒狗\"\r\n[network]\r\ngame_port = 8893\r\ncompanion_port = 8894\r\n";
        fs::write(&cfg, original)?;
        let json = r#"[{"id":"b","enabled":true},{"id":"a","enabled":false}]"#;
        fs::write(&legacy, json)?;
        let mut plan = Plan::scan(&c)?;
        assert_eq!(plan.order[0].id, "b");
        assert!(plan.order[0].enabled);
        assert_eq!(fs::read_to_string(&cfg)?, original);
        plan.order.reverse();
        plan.persist(&c)?;
        let updated = fs::read_to_string(&cfg)?;
        assert!(updated.starts_with(original));
        assert!(updated.contains("[mods]\r\norder = ["));
        assert_eq!(fs::read_to_string(&legacy)?, json);
        fs::write(&legacy, "invalid")?;
        let config = Config::load(&cfg)?;
        assert_eq!(Plan::scan(&config)?.order, plan.order);
        let stale = Plan::scan(&config)?;
        let edited = format!("{updated}# 用户修改\r\n");
        fs::write(&cfg, &edited)?;
        assert!(stale.persist(&config).is_err());
        assert_eq!(fs::read_to_string(&cfg)?, edited);
        Ok(())
    }

    #[test]
    fn mod_order_preserves_other_tables_and_rejects_invalid_entries() -> Result<()> {
        let (tmp, c, _) = fixture()?;
        let cfg = tmp.path().join("config.toml");
        let before = "# [mods] 示例\n[mods]\norder = [\n # 保留备注\n {id='a', enabled=true},\n] # 行尾\n[network]\ngame_port=8893\ncompanion_port=8894\n";
        fs::write(&cfg, before)?;
        let mut plan = Plan::scan(&c)?;
        assert!(plan.order[0].enabled);
        assert!(plan.order[1].enabled);
        plan.order[0].enabled = false;
        plan.persist(&c)?;
        let after = fs::read_to_string(&cfg)?;
        assert!(after.starts_with("# [mods] 示例\n[mods]\n"));
        assert!(after.contains("# 保留备注"));
        assert!(after.ends_with("] # 行尾\n[network]\ngame_port=8893\ncompanion_port=8894\n"));
        assert_eq!(Plan::scan(&c)?.order, plan.order);
        assert!(!tmp.path().join("data/mods_order.json").exists());
        for bad in [
            "[{id='a',enabled=true},{id='a',enabled=false}]",
            "[{id='a',enabled=2}]",
            "[{id='../a',enabled=true}]",
        ] {
            fs::write(&cfg, format!("[mods]\norder={bad}"))?;
            assert!(Plan::scan(&c).is_err());
        }
        Ok(())
    }

    #[test]
    fn manager_preview_persistence_order_and_restore() -> Result<()> {
        let (_tmp, c, base) = fixture()?;
        let base_pin = expansion::hash(&base.join("runtime_master.sqlite"))?;
        let mut stale = Plan::scan(&c)?;
        assert_eq!(stale.enabled().count(), 2);
        for (a, b, cost) in [("a", "b", 4), ("b", "a", 3), ("a", "b", 2)] {
            let mut plan = Plan::scan(&c)?;
            let enabled = cost != 2;
            plan.select(&json!({"revision":plan.revision,"order":[{"id":a,"enabled":enabled},{"id":b,"enabled":enabled}]}))?;
            let report = plan.report();
            let conflicts = report["conflicts"].as_array().unwrap();
            if enabled {
                assert_eq!(conflicts.len(), 3);
                let row = conflicts
                    .iter()
                    .find(|x| x["table"] == "mstShopDemo")
                    .unwrap();
                assert_eq!(row["field"], "cost");
                assert_eq!(row["key"], r#"{"id":7}"#);
                assert_eq!(row["winner"], b);
                assert_eq!(row["writers"], json!([a, b]));
            } else {
                assert!(conflicts.is_empty())
            }
            plan.persist(&c)?;
            assert!(stale.persist(&c).is_err());
            let (db, _, layer) = expansion::open(&c, &base)?;
            let expected = json!([{"id":7,"cost":cost,"count":8,"label":"old"}]);
            for kind in ["window", "table", "structural"] {
                assert_eq!(
                    patches::record(&db, kind, "mstShopDemo")?.unwrap(),
                    expected
                )
            }
            for part in ["core", "shop"] {
                assert_eq!(
                    patches::record(&db, "meta", part)?.unwrap()["mstShopDemo"],
                    expected
                )
            }
            assert_eq!(
                rmp_serde::from_slice::<Value>(&canonical(&db, "canonical", "mstShopDemo")?)?,
                expected
            );
            if enabled {
                assert_eq!(
                    &layer.files["/AssetStorages/Android/demo.bin"][..],
                    b.as_bytes()
                );
                assert_eq!(layer.economy["large_success_rate"], cost)
            } else {
                assert!(layer.files.is_empty() && layer.economy.is_empty())
            }
        }
        assert!(stale.select(&json!({"revision":stale.revision,"order":[{"id":"a","enabled":true},{"id":"a","enabled":false}]})).is_err());
        assert!(!c.runtime.root.exists());
        assert_eq!(
            expansion::hash(&base.join("runtime_master.sqlite"))?,
            base_pin
        );
        Ok(())
    }
    #[test]
    fn composite_keys_and_reserved_inserts_fail_closed() -> Result<()> {
        let mut rows = json!([{"group":1,"lv":1,"rate":3},{"group":1,"lv":2,"rate":7}]);
        let patch = |key: Value, set: Value, insert| -> Result<Change> {
            Ok(serde_json::from_value(
                json!({"table":"mstShopDemo","key":key,"set":set,"insert":insert}),
            )?)
        };
        patch(json!({"lv":1,"group":1}), json!({"rate":6}), false)?.apply(&mut rows, true)?;
        assert_eq!(rows[0]["rate"], 6);
        assert_eq!(rows[1]["rate"], 7);
        assert!(
            patch(json!({"group":1}), json!({"rate":0}), false)?
                .apply(&mut rows, true)
                .is_err()
        );
        let mut rows = json!([{"id":9,"level":1}]);
        for (id, fields) in [
            (20, json!({"level":1})),
            (1950000001, json!({"level":"one"})),
            (1950000001, json!({"wrong":1})),
        ] {
            assert!(
                patch(json!({"id":id}), fields, true)?
                    .apply(&mut rows, true)
                    .is_err()
            )
        }
        let insert = patch(json!({"id":1950000001}), json!({"level":5}), true)?;
        insert.apply(&mut rows, true)?;
        assert!(insert.apply(&mut rows, true).is_err());
        Ok(())
    }
    #[test]
    fn layered_sql_keeps_hotfix_mod_and_dlc_columns() -> Result<()> {
        let (_tmp, c, base) = fixture()?;
        let mut plan = Plan::scan(&c)?;
        plan.order[0].enabled = true;
        plan.order[1].enabled = false;
        let master = base.join("runtime_master.sqlite");
        let db = Connection::open_with_flags(&master, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY")?;
        let delta = base.join("addon.sqlite");
        let addon = Connection::open(&delta)?;
        addon.execute_batch(
            "CREATE TABLE records(kind TEXT,id BLOB,payload BLOB,PRIMARY KEY(kind,id));
          CREATE TABLE canonical(name TEXT,part INTEGER,data BLOB);",
        )?;
        let payload = rmp_serde::to_vec_named(&json!([{"id":7,"cost":1,"count":0,"label":"new"}]))?;
        addon.execute(
            "INSERT INTO records VALUES('table',?,?)",
            (rmp_serde::to_vec("mstShopDemo")?, &payload),
        )?;
        addon.execute(
            "INSERT INTO canonical VALUES('mstShopDemo',0,?)",
            [&payload],
        )?;
        drop(addon);
        db.execute("ATTACH DATABASE ? AS addon", [delta.to_str().unwrap()])?;
        let mut layer = patches::apply(
            &db,
            &c.byo.layout.as_ref().unwrap().join("patches"),
            &master,
            None,
        )?;
        plan.apply(&db, &mut layer, &c)?;
        finish_dlc(&db)?;
        db.execute_batch("PRAGMA query_only=ON")?;
        let expected = json!([{"id":7,"cost":3,"count":8,"label":"new"}]);
        assert_eq!(
            patches::record(&db, "table", "mstShopDemo")?,
            Some(expected.clone())
        );
        assert_eq!(
            rmp_serde::from_slice::<Value>(&canonical(&db, "canonical", "mstShopDemo")?)?,
            expected
        );
        plan.order[1].enabled = true;
        plan.items.get_mut("b").unwrap().manifest.table_patches[0]
            .key
            .insert("count".into(), json!(8));
        assert!(plan.validate_keys().is_err());
        Ok(())
    }
    #[test]
    fn dlc_wins_only_its_fields() -> Result<()> {
        let input = json!({"list":[{"id":1,"a":0,"b":1}]});
        let lower = json!({"list":[{"id":1,"a":2,"b":3}]});
        let dlc = json!({"list":[{"id":7},{"id":1,"a":4,"b":1}]});
        assert_eq!(
            compose(&input, &lower, &dlc)?,
            json!({"list":[{"id":7},{"id":1,"a":4,"b":3}]})
        );
        assert!(compose(&input, &json!({"list":[{"id":1},{"id":7,"a":12}]}), &dlc).is_err());
        Ok(())
    }
    #[test]
    fn isolated_key_precedence_and_global_fallback() -> Result<()> {
        let (tmp, _, _) = fixture()?;
        let data = tmp.path().join("data");
        let module = data.join("dlc/one");
        fs::create_dir_all(module.join("example"))?;
        fs::write(module.join("example/dlc.json"), "{}")?;
        for folder in [&data, &module] {
            fs::create_dir_all(folder.join("keys"))?;
            let key = folder.join("keys/hca-key.json");
            fs::write(&key, "{}")?;
            let c = Config::load(&tmp.path().join("config.toml"))?;
            assert_eq!(c.byo.dlc_media_keys[&module].as_ref(), Some(&key));
            assert_eq!(c.business.story_mounts.len(), 1);
        }
        Ok(())
    }
    #[test]
    fn local_resources_cannot_escape() -> Result<()> {
        let (_tmp, c, _) = fixture()?;
        let data = c.byo.layout.unwrap();
        let root = data.join("mods/a").canonicalize()?;
        assert!(local(&root, "../b/demo.bin").is_err());
        assert!(local(&root, "other:stream").is_err());
        Ok(())
    }
}
