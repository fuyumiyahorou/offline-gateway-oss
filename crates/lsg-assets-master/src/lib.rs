//! Read-only asset mounts and text-only bilingual master projection.
pub mod voice;
use anyhow::{Context, Result, ensure};
use lsg_crypto_codec::{bounded, digest, json_encode};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub struct Projection {
    patch: Value,
    glossary: Value,
    pub identity: Value,
}
/// A request observes one immutable glossary snapshot. A changed file becomes visible
/// on the next call; existing readers keep their prior Arc, without partial updates.
pub struct HotProjection {
    source: Value,
    master_sha256: String,
    patch: PathBuf,
    glossary: PathBuf,
    current: std::sync::Mutex<Option<(String, std::sync::Arc<Value>)>>,
}
impl HotProjection {
    pub fn new(source: Value, master_sha256: String, patch: PathBuf, glossary: PathBuf) -> Self {
        Self {
            source,
            master_sha256,
            patch,
            glossary,
            current: std::sync::Mutex::new(None),
        }
    }
    pub fn view(&self, profile: &str) -> Result<std::sync::Arc<Value>> {
        let projection =
            Projection::load(profile, &self.master_sha256, &self.patch, &self.glossary)?;
        let pin = digest(&json_encode(&projection.identity)?);
        let mut current = self
            .current
            .lock()
            .map_err(|_| anyhow::anyhow!("projection lock poisoned"))?;
        if let Some((previous, value)) = current.as_ref()
            && *previous == pin
        {
            return Ok(value.clone());
        }
        let (value, _) = projection.project(&self.source, &self.source)?;
        let value = std::sync::Arc::new(value);
        *current = Some((pin, value.clone()));
        Ok(value)
    }
}
fn text<'a>(row: &'a Value, field: &str) -> Option<&'a str> {
    if let Some(child) = field.strip_prefix("script.") {
        row.get("script")?.get(child)?.as_str()
    } else {
        row.get(field)?.as_str()
    }
}
fn key(row: &Value, fields: &[String]) -> Result<String> {
    let values: Result<Vec<_>> = fields
        .iter()
        .map(|f| {
            let v = row.get(f).context("missing master key")?;
            ensure!(v.is_i64() || v.is_u64(), "noninteger master key");
            Ok(v)
        })
        .collect();
    Ok(serde_json::to_string(&values?)?)
}
fn placeholders(text: &str) -> (BTreeMap<String, usize>, Vec<String>) {
    // Same placeholder grammar as the preserved Python master projector.
    static PATTERN: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern=PATTERN.get_or_init(|| regex::Regex::new(r"\{[A-Za-z0-9_]+(?:[^{}]*)\}|%(?:\d+\$)?[-+#0 ]*(?:\d+|\*)?(?:\.(?:\d+|\*))?[hlL]?[diouxXeEfFgGaAcspn]").expect("static regex"));
    let s = text.replace("%%", "");
    let mut counts = BTreeMap::new();
    let mut ordered = Vec::new();
    for m in pattern.find_iter(&s) {
        if m.as_str().starts_with('{')
            && (s[..m.start()].ends_with('{') || s[m.end()..].starts_with('}'))
        {
            continue;
        }
        let token = m.as_str().to_string();
        *counts.entry(token.clone()).or_default() += 1;
        if token.starts_with('%') && !token.contains('$') {
            ordered.push(token);
        }
    }
    (counts, ordered)
}
impl Projection {
    /// Determine which tables must be regenerated relative to the pack.
    pub fn changed_tables(&self, old: &Value) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for dict in [old, &self.glossary] {
            if old["field_overrides"] != self.glossary["field_overrides"] {
                for row in dict["field_overrides"].as_array().into_iter().flatten() {
                    names.insert(row["table"].as_str().context("override table")?.to_string());
                }
            }
            if old["display_exact"] != self.glossary["display_exact"]
                && let Some(display) = dict.get("display_exact")
            {
                for key in display.as_object().context("display dictionary")?.keys() {
                    ensure!(
                        DISPLAY_FIELDS.contains(&key.as_str()),
                        "unauthorized display field"
                    );
                    names.insert(key.split_once('.').context("display field")?.0.to_string());
                }
            }
        }
        if ["exact_translations", "replacements", "censored_name_rules"]
            .iter()
            .any(|k| old[*k] != self.glossary[*k])
        {
            names.extend(self.affected_tables());
            names.insert("mstSvtLimitAdd".into());
        }
        if old["voice_aliases"] != self.glossary["voice_aliases"] {
            names.insert("mstSvtChange".into());
        }
        Ok(names)
    }
    pub fn for_table(&self, name: &str) -> Self {
        let mut patch = self.patch.clone();
        if let Some(tables) = patch["tables"].as_object_mut() {
            tables.retain(|k, _| k == name);
        }
        let mut glossary = self.glossary.clone();
        if let Some(rows) = glossary
            .get_mut("field_overrides")
            .and_then(Value::as_array_mut)
        {
            rows.retain(|row| row["table"] == name);
        }
        if let Some(fields) = glossary
            .get_mut("display_exact")
            .and_then(Value::as_object_mut)
        {
            fields.retain(|k, _| k.split_once('.').is_some_and(|(t, _)| t == name));
        }
        Self {
            patch,
            glossary,
            identity: self.identity.clone(),
        }
    }
    pub fn dictionary(&self) -> &Value {
        &self.glossary
    }
    pub fn identity_only(identity: Value) -> Self {
        Self {
            identity,
            patch: Value::Null,
            glossary: Value::Null,
        }
    }
    /// Tables that may change under this language snapshot. Callers can project
    /// only these tables and stream the untouched tables from the source tree.
    pub fn affected_tables(&self) -> BTreeSet<String> {
        let mut names: BTreeSet<String> = self.patch["tables"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys().cloned())
            .collect();
        for row in self.glossary["field_overrides"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(name) = row["table"].as_str() {
                names.insert(name.into());
            }
        }
        if self.glossary["exact_translations"]
            .as_object()
            .is_some_and(|m| !m.is_empty())
        {
            names.insert("mstSvtLimitAdd".into());
        }
        if let Some(scoped) = self.glossary["display_exact"].as_object() {
            names.extend(
                scoped
                    .keys()
                    .filter_map(|s| s.split_once('.').map(|(t, _)| t.to_owned())),
            );
        }
        names
    }
    pub fn load(
        profile: &str,
        master_sha256: &str,
        patch_path: &Path,
        glossary_path: &Path,
    ) -> Result<Self> {
        ensure!(["ja_JP", "zh_CN"].contains(&profile), "unknown language");
        if profile == "ja_JP" {
            return Ok(Self {
                patch: Value::Null,
                glossary: json!({}),
                identity: json!({"language_profile":"ja_JP","patch_sha256":null,"overrides_sha256":null}),
            });
        }
        let raw = std::fs::read(patch_path)?;
        let patch: Value =
            serde_json::from_slice(&bounded(flate2::read::GzDecoder::new(raw.as_slice()))?)?;
        ensure!(
            patch["schema"] == "lsg-master-text-field-patch-v1"
                && patch["master_sha256"] == master_sha256,
            "patch/master identity mismatch"
        );
        Self::with_dictionary(patch, &digest(&raw), glossary_path)
    }
    /// The pack contains the checked key policy and independent table patches.
    pub fn patch_index(&self) -> Value {
        let mut patch = json!({"table_key_policy":self.patch["table_key_policy"],"tables":{}});
        if let Some(tables) = self.patch["tables"].as_object() {
            for name in tables.keys() {
                patch["tables"][name] = Value::Null;
            }
        }
        patch
    }
    pub fn patch_table(&self, name: &str) -> Option<&Value> {
        self.patch["tables"].get(name)
    }
    pub fn set_patch_table(&mut self, name: &str, rows: Value) {
        self.patch["tables"][name] = rows;
    }
    pub fn with_dictionary(patch: Value, patch_digest: &str, glossary_path: &Path) -> Result<Self> {
        let overrides = if glossary_path.is_file() {
            std::fs::read(glossary_path)?
        } else {
            b"{}".to_vec()
        };
        let g = overrides
            .strip_prefix(&[239, 187, 191])
            .unwrap_or(&overrides);
        let glossary: Value = serde_json::from_slice(g)?;
        ensure!(
            glossary.is_object()
                && glossary
                    .get("schema")
                    .is_none_or(|s| s == "a21p5-glossary-v1"),
            "glossary schema"
        );
        let identity = json!({"language_profile":"zh_CN","patch_sha256":patch_digest,"overrides_sha256":digest(&overrides)});
        Ok(Self {
            patch,
            glossary,
            identity,
        })
    }
    fn keys(&self, table: &str) -> Result<Vec<String>> {
        let policy = &self.patch["table_key_policy"];
        let v = policy.get(table).cloned().unwrap_or_else(|| {
            if table == "mstSvtLimitAdd" {
                json!(["svtId", "limitCount"])
            } else {
                policy["default"].clone()
            }
        });
        v.as_array()
            .context("key policy")?
            .iter()
            .map(|v| Ok(v.as_str().context("key field")?.to_string()))
            .collect()
    }
    fn normalize(&self, mut value: String, original: &str) -> Result<String> {
        if let Some(rules) = self.glossary["censored_name_rules"].as_array() {
            for r in rules {
                if original.contains(r["JP"].as_str().context("JP rule")?) {
                    value = value.replace(
                        r["censored"].as_str().context("censored")?,
                        r["canonical"].as_str().context("canonical")?,
                    );
                }
            }
        }
        if let Some(rules) = self.glossary["replacements"].as_object() {
            let mut pairs: Vec<_> = rules.iter().collect();
            pairs.sort_by_key(|(k, _)| std::cmp::Reverse(k.chars().count()));
            for (old, new) in pairs {
                ensure!(!old.is_empty(), "empty replacement");
                value = value.replace(old, new.as_str().context("replacement text")?);
            }
        }
        Ok(value)
    }
    pub fn project(&self, source: &Value, view: &Value) -> Result<(Value, usize)> {
        if self.patch.is_null() {
            return Ok((view.clone(), 0));
        }
        let tables = self.patch["tables"].as_object().context("patch tables")?;
        let mut changes: BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>> =
            BTreeMap::new();
        for (table, records) in tables {
            ensure!(source.get(table).is_some(), "unknown patch table");
            let fields = self.keys(table)?;
            for record in records.as_array().context("patch rows")? {
                let k = key(&record["key"], &fields)?;
                let updates = serde_json::from_value(record["fields"].clone())?;
                ensure!(
                    changes
                        .entry(table.clone())
                        .or_default()
                        .insert(k, updates)
                        .is_none(),
                    "duplicate patch key"
                );
            }
        }
        let overrides = self.glossary["field_overrides"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for o in &overrides {
            let table = o["table"].as_str().context("override table")?;
            ensure!(source.get(table).is_some(), "unknown override table");
            let k = key(&o["key"], &self.keys(table)?)?;
            changes
                .entry(table.to_string())
                .or_default()
                .entry(k)
                .or_default()
                .insert(
                    o["field"].as_str().context("override field")?.to_string(),
                    o["value"].as_str().context("override value")?.to_string(),
                );
        }
        let exact = self.glossary["exact_translations"].as_object();
        let mut selected: BTreeSet<_> = changes.keys().cloned().collect();
        if exact.is_some_and(|e| !e.is_empty()) {
            selected.extend(tables.keys().cloned());
            if source.get("mstSvtLimitAdd").is_some() {
                selected.insert("mstSvtLimitAdd".into());
            }
        }
        let mut result = view.clone();
        let mut count = 0;
        for table in selected {
            let keys = self.keys(&table)?;
            let mut originals = BTreeMap::new();
            for row in source[&table].as_array().context("source table")? {
                ensure!(
                    originals.insert(key(row, &keys)?, row).is_none(),
                    "duplicate source key"
                );
            }
            if let Some(updates) = changes.get(&table) {
                for (k, fields) in updates {
                    let original = originals.get(k).context("unknown patch key")?;
                    for (field, value) in fields {
                        validate_field(&table, field)?;
                        let original =
                            text(original, field).context("patch must edit existing text")?;
                        ensure!(
                            placeholders(original) == placeholders(value),
                            "patch placeholders"
                        );
                    }
                }
            }
            let Some(rows) = result.get_mut(&table).and_then(Value::as_array_mut) else {
                continue;
            };
            for row in rows {
                let Ok(k) = key(row, &keys) else { continue };
                let Some(original) = originals.get(&k) else {
                    continue;
                };
                let mut updates = changes
                    .get(&table)
                    .and_then(|t| t.get(&k))
                    .cloned()
                    .unwrap_or_default();
                if let Some(exact) = exact {
                    for (field, value) in original.as_object().context("source row")? {
                        if let Some(v) = value.as_str().and_then(|v| exact.get(v)) {
                            updates.insert(
                                field.clone(),
                                v.as_str().context("exact text")?.to_string(),
                            );
                        }
                    }
                    if table == "mstSvtLimitAdd"
                        && let Some(script) = original["script"].as_object()
                    {
                        for (field, value) in script {
                            let name = format!("script.{field}");
                            if validate_field(&table, &name).is_ok()
                                && let Some(v) = value.as_str().and_then(|v| exact.get(v))
                            {
                                updates.insert(
                                    name,
                                    v.as_str().context("exact script text")?.to_string(),
                                );
                            }
                        }
                    }
                }
                for o in &overrides {
                    if o["table"] == table && key(&o["key"], &keys)? == k {
                        updates.insert(
                            o["field"].as_str().context("field")?.to_string(),
                            o["value"].as_str().context("text")?.to_string(),
                        );
                    }
                }
                for (field, value) in updates {
                    validate_field(&table, &field)?;
                    let before = text(original, &field).context("original text")?;
                    let value = self.normalize(value, before)?;
                    ensure!(
                        placeholders(before) == placeholders(&value),
                        "projected placeholders"
                    );
                    if text(row, &field).is_some_and(|t| t == before || t == value)
                        && text(row, &field) != Some(&value)
                    {
                        if let Some(child) = field.strip_prefix("script.") {
                            row["script"][child] = json!(value);
                        } else {
                            row[&field] = json!(value);
                        }
                        count += 1;
                    }
                }
            }
        }
        // Display-only additions to tables outside the legacy patch. Exact
        // original strings remain the guard even if a view has reordered rows.
        if let Some(scoped) = self.glossary.get("display_exact") {
            for (scene, translations) in scoped.as_object().context("display dictionary")? {
                ensure!(
                    DISPLAY_FIELDS.contains(&scene.as_str()),
                    "unauthorized display field"
                );
                let (table, field) = scene.split_once('.').context("display field")?;
                let ptr = format!("/{}", field.replace('.', "/"));
                let mut approved = BTreeMap::new();
                for (jp, cn) in translations.as_object().context("display entries")? {
                    let translated =
                        self.normalize(cn.as_str().context("display translation")?.to_owned(), jp)?;
                    ensure!(
                        !jp.is_empty()
                            && !translated.is_empty()
                            && placeholders(jp) == placeholders(&translated)
                            && display_tokens(jp) == display_tokens(&translated),
                        "display formatting"
                    );
                    approved.insert(jp.as_str(), translated);
                }
                let Some(rows) = result.get_mut(table).and_then(Value::as_array_mut) else {
                    continue;
                };
                let originals: BTreeSet<_> = source[table]
                    .as_array()
                    .context("display source")?
                    .iter()
                    .filter_map(|row| row.pointer(&ptr)?.as_str())
                    .filter(|s| approved.contains_key(*s))
                    .collect();
                for row in rows {
                    if let Some(Value::String(text)) = row.pointer_mut(&ptr)
                        && originals.contains(&**text)
                        && let Some(translated) = approved.get(&**text)
                        && &**text != translated
                    {
                        *text = translated.clone().into_boxed_str();
                        count += 1;
                    }
                }
            }
        }
        if self.identity["language_profile"] == "zh_CN"
            && let Some(rows) = result.get_mut("mstSvtChange")
        {
            voice::aliases(rows, &self.glossary["voice_aliases"])?;
        }
        Ok((result, count))
    }
    pub fn data_version(&self, original: u64) -> Result<u64> {
        if self.identity["language_profile"] == "ja_JP" {
            return Ok(original);
        }
        let mut identity = self.identity.clone();
        identity["source_data_version"] = json!(original);
        // Python json.dumps(sort_keys=True) retains ASCII escaping and spaces here.
        let compact = String::from_utf8(json_encode(&identity)?)?;
        let raw = compact.replace(":", ": ").replace(",", ", ");
        use lsg_crypto_codec::digest;
        let hash = digest(raw.as_bytes());
        Ok(1_000_000_000 + u64::from_str_radix(&hash[..16], 16)? % 1_000_000_000)
    }
}
const DISPLAY_FIELDS: &[&str] = &[
    "mstBoxGachaBase.detail",
    "mstShop.detail",
    "mstShopRelease.closedMessage",
    "mstShopDetail.afterMessage",
    "mstItemDropEfficiency.title",
    "mstQuestRestriction.dialogMessage",
    "mstShopDetail.message",
    "mstQuestRestriction.noticeMessage",
    "mstQuestReleaseOverwrite.overlayClosedMessage",
    "mstItemSelect.detail",
    "mstQuestHint.title",
    "mstQuestMessage.message",
    "mstShop.infoMessage",
    "mstMissionNaviTransition.title",
    "mstClosedMessage.message",
    "mstUserExp.comment",
    "mstMissionNaviQuest.title",
    "mstItem.unit",
    "mstEventMissionCondition.conditionMessage",
    "mstShop.freeShopCondMessage",
    "mstEventMission.name",
    "mstEventMission.detail",
    "mstQuestHintOverwrite.title",
    "mstShop.warningMessage",
    "mstFunc.popupText",
    "mstBankShop.numDetail",
    "mstQuestHint.message",
    "mstQuestPhaseDetail.boardMessage.text.textString",
];
fn display_tokens(s: &str) -> Vec<&str> {
    static TOKENS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    TOKENS
        .get_or_init(|| {
            regex::Regex::new(r"\{[^{}]*\}|\[[^\]\n]+\]|</?[A-Za-z][^>\n]*>|\r\n|\r|\n|\d+")
                .expect("display markers")
        })
        .find_iter(s)
        .map(|m| m.as_str())
        .collect()
}
fn validate_field(table: &str, field: &str) -> Result<()> {
    if let Some(child) = field.strip_prefix("script.") {
        ensure!(
            table == "mstSvtLimitAdd"
                && [
                    "overWriteServantName",
                    "overWriteServantBattleName",
                    "overwriteSvtDetailName",
                    "overWriteServantShortName",
                    "overWriteTDName",
                    "overwriteSvtName",
                    "overwriteSvtBattleName"
                ]
                .contains(&child),
            "unsupported nested field"
        );
    } else {
        ensure!(!field.contains('.'), "unsupported field path");
    }
    Ok(())
}
pub fn cached_master(cache: &Path, value: &Value) -> Result<PathBuf> {
    let mut plain = Vec::new();
    lsg_crypto_codec::master_stream::write_canonical(&mut plain, value)?;
    cached_master_bytes(cache, &plain)
}
/// Cache an already normalized msgpack stream without decoding another tree.
pub fn cached_master_bytes(cache: &Path, plain: &[u8]) -> Result<PathBuf> {
    let pin = digest(plain);
    std::fs::create_dir_all(cache)?;
    let path = cache.join(format!("{pin}.wire"));
    if path.exists() {
        ensure!(
            lsg_crypto_codec::decode_master(&std::fs::read(&path)?)? == plain,
            "cache corruption"
        );
        return Ok(path);
    }
    let wire = lsg_crypto_codec::encode_master(plain)?;
    let mut temp = tempfile::NamedTempFile::new_in(cache)?;
    use std::io::Write;
    temp.write_all(wire.as_bytes())?;
    temp.as_file().sync_all()?;
    lsg_files::publish(temp.into_temp_path(), &path)?;
    Ok(path)
}
pub const HISTORY_VERSION_BASE: u64 = 2_127_000_000;
pub fn allocate_version(db: &mut rusqlite::Connection, identity: &Value, base: u64) -> Result<u64> {
    ensure!(
        [
            2100000000,
            2110000000,
            2121000000,
            2122000000,
            2_123_000_000,
            2_124_000_000,
            2_125_000_000,
            2_126_000_000,
            HISTORY_VERSION_BASE
        ]
        .contains(&base),
        "version namespace"
    );
    let base = i64::try_from(base)?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS offline_summon_master_versions(date_version INTEGER PRIMARY KEY,identity TEXT NOT NULL,identity_sha256 TEXT UNIQUE NOT NULL)")?;
    let raw = String::from_utf8(json_encode(identity)?)?;
    let pin = digest(raw.as_bytes());
    use rusqlite::OptionalExtension;
    let old:Option<(i64,String)>=tx.query_row("SELECT date_version,identity FROM offline_summon_master_versions WHERE identity_sha256=?",[&pin],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let value = if let Some((v, old)) = old {
        ensure!(old == raw && v > base && v < 1 << 31, "version identity");
        v
    } else {
        let max: i64 = tx.query_row(
            "SELECT COALESCE(MAX(date_version),0) FROM offline_summon_master_versions",
            [],
            |r| r.get(0),
        )?;
        let v = base.max(max) + 1;
        ensure!(
            v < 1 << 31 && (base != 2100000000 || v < 2110000000),
            "version exhausted"
        );
        tx.execute(
            "INSERT INTO offline_summon_master_versions VALUES(?,?,?)",
            rusqlite::params![v, raw, pin],
        )?;
        v
    };
    tx.commit()?;
    Ok(value.try_into()?)
}

/// Paths are allowlisted by a manifest; never join untrusted HTTP paths onto a mount.
pub struct AssetMount {
    pub routes: BTreeMap<String, PathBuf>,
}
impl AssetMount {
    pub fn encoded_index(&self, header: &str) -> Result<Vec<u8>> {
        let mut body = format!("{header}1\n");
        for (route, path) in &self.routes {
            let payload = std::fs::read(path)?;
            let name = route.rsplit('/').next().context("asset name")?;
            ensure!(!name.is_empty(), "empty asset name");
            body.push_str(&format!(
                "{name},0,{},{},{name}\n",
                payload.len(),
                crc(&payload)
            ));
        }
        lsg_crypto_codec::encode_index(&format!("~{}\n{body}", crc(body.as_bytes())))
    }
    pub fn load(root: &Path, overlays: &[PathBuf], route_map: &Path) -> Result<Self> {
        let tsv = route_map.extension().is_some_and(|e| e == "tsv");
        let map: BTreeMap<String, String> = if tsv {
            let mut rows = csv::ReaderBuilder::new()
                .delimiter(b'\t')
                .from_path(route_map)?;
            ensure!(
                rows.headers()?.iter().eq(["route", "file"]),
                "expected route and file columns"
            );
            let mut map = BTreeMap::new();
            for row in rows.records() {
                let row = row?;
                ensure!(
                    map.insert(row[0].to_owned(), row[1].to_owned()).is_none(),
                    "duplicate route"
                );
            }
            map
        } else {
            serde_json::from_slice(&std::fs::read(route_map)?)?
        };
        let roots: Result<Vec<_>> = overlays
            .iter()
            .chain([&root.to_path_buf()])
            .map(|p| Ok(p.canonicalize()?))
            .collect();
        let roots = roots?;
        let mut routes = BTreeMap::new();
        for (route, relative) in map {
            ensure!(
                route.starts_with('/')
                    && !route.contains("..")
                    && !route.contains(['{', '}', '?', '#', '\\', '\n', '\r', ',']),
                "invalid route"
            );
            let relative = Path::new(&relative);
            ensure!(
                !relative.is_absolute()
                    && relative
                        .components()
                        .all(|c| matches!(c, std::path::Component::Normal(_))),
                "asset path traversal"
            );
            let mut selected = None;
            for mount in &roots {
                let p = mount.join(relative);
                if p.is_file() {
                    let p = p.canonicalize()?;
                    ensure!(p.starts_with(mount), "asset path escape");
                    selected = Some(p);
                    break;
                }
            }
            if let Some(p) = selected {
                routes.insert(route, p);
            } else if tsv {
                anyhow::bail!("missing asset for {route}")
            }
        }
        Ok(Self { routes })
    }
}
/// Replace only declared entries, retaining every other CSV field and LF byte.
pub fn overlay_index(text: &str, payloads: &BTreeMap<String, Vec<u8>>) -> Result<String> {
    let body = lsg_crypto_codec::validate_index(text)?;
    let mut lines = Vec::new();
    let mut seen = BTreeSet::new();
    for line in body.split_inclusive('\n') {
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .from_reader(line.as_bytes());
        let row = reader.records().next().transpose()?;
        let Some(row) = row else {
            lines.push(line.to_string());
            continue;
        };
        if let Some(payload) = row.get(4).and_then(|name| payloads.get(name)) {
            let name = row.get(4).context("asset name")?;
            ensure!(seen.insert(name.to_string()), "duplicate index name");
            let mut fields: Vec<_> = row.iter().map(str::to_string).collect();
            ensure!(fields.len() >= 5, "index fields");
            fields[2] = payload.len().to_string();
            fields[3] = crc(payload).to_string();
            ensure!(
                fields.iter().all(|f| !f.contains([',', '"', '\r', '\n'])),
                "unsupported CSV rewrite"
            );
            lines.push(fields.join(",") + if line.ends_with('\n') { "\n" } else { "" });
        } else {
            lines.push(line.to_string());
        }
    }
    ensure!(seen.len() == payloads.len(), "overlay absent from index");
    let body = lines.concat();
    Ok(format!("~{}\n{body}", crc(body.as_bytes())))
}
fn crc(data: &[u8]) -> u32 {
    let mut h = flate2::Crc::new();
    h.update(data);
    h.sum()
}
#[cfg(test)]
mod tests {
    #[test]
    fn display_strings_are_exact_scoped_and_format_guarded() -> anyhow::Result<()> {
        let source = json!({"mstShop":[{"id":1,"detail":"A{0}","script":"A{0}"}]});
        let mut p = Projection {
            patch: json!({"tables":{}}),
            identity: Value::Null,
            glossary: json!({"display_exact":{"mstShop.detail":{"A{0}":"B{0}"}}}),
        };
        let (changed, n) = p.project(&source, &source)?;
        assert_eq!(n, 1);
        assert_eq!(changed["mstShop"][0]["detail"], "B{0}");
        assert_eq!(changed["mstShop"][0]["script"], "A{0}");
        assert_eq!(p.project(&source, &changed)?.1, 0);
        p.glossary["display_exact"]["mstShop.detail"]["A{0}"] = json!("B");
        assert!(p.project(&source, &source).is_err());
        p.glossary = json!({"display_exact":{"mstShop.script":{"A{0}":"B{0}"}}});
        assert!(p.project(&source, &source).is_err());
        Ok(())
    }
    use super::*;
    #[test]
    fn hot_glossary_is_atomic_and_text_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let patch = dir.path().join("patch.gz");
        let glossary = dir.path().join("glossary.json");
        let source = json!({"mstSvt":[{"id":1,"name":"Base","value":9}],"mstSvtLimitAdd":[{"svtId":1,"limitCount":1,"script":{"overwriteSvtName":"Base"}}]});
        let p = json!({"schema":"lsg-master-text-field-patch-v1","master_sha256":"synthetic","table_key_policy":{"default":["id"]},"tables":{"mstSvt":[{"key":{"id":1},"fields":{"name":"Updated"}}],"mstSvtLimitAdd":[{"key":{"svtId":1,"limitCount":1},"fields":{"script.overwriteSvtName":"Updated"}}]}});
        std::fs::write(&patch, lsg_crypto_codec::gzip(&serde_json::to_vec(&p)?)?)?;
        std::fs::write(&glossary, b"{}")?;
        let hot = HotProjection::new(source.clone(), "synthetic".into(), patch, glossary.clone());
        let first = hot.view("zh_CN")?;
        assert_eq!(first["mstSvt"][0]["name"], "Updated");
        std::fs::write(
            &glossary,
            serde_json::to_vec(&json!({"exact_translations":{"Base":"Other"}}))?,
        )?;
        let second = hot.view("zh_CN")?;
        assert_eq!(second["mstSvt"][0]["name"], "Other");
        assert_eq!(first["mstSvt"][0]["name"], "Updated");
        assert_eq!(second["mstSvt"][0]["value"], 9);
        assert_eq!(hot.view("ja_JP")?.as_ref(), &source);
        std::fs::write(
            &glossary,
            serde_json::to_vec(
                &json!({"field_overrides":[{"table":"mstSvt","key":{"id":1},"field":"value","value":"9"}]}),
            )?,
        )?;
        assert!(hot.view("zh_CN").is_err());
        Ok(())
    }
    #[test]
    fn placeholders_and_manifest_traversal_are_rejected() -> Result<()> {
        assert_ne!(placeholders("%s %d {0}"), placeholders("%d %s {0}"));
        assert_eq!(placeholders("{{ignored}}"), placeholders(""));
        let dir = tempfile::tempdir()?;
        let manifest = dir.path().join("routes.json");
        std::fs::write(&manifest, br#"{"/asset":"../outside"}"#)?;
        assert!(AssetMount::load(dir.path(), &[], &manifest).is_err());
        Ok(())
    }
}

#[test]
fn history_version_survives_upgrade_and_fresh_ledger() -> Result<()> {
    let mut db = rusqlite::Connection::open_in_memory()?;
    let old = allocate_version(&mut db, &Value::from(0), 2_126_000_000)?;
    let version = allocate_version(&mut db, &Value::from(1), HISTORY_VERSION_BASE)?;
    assert!(version > old);
    assert_eq!(
        allocate_version(&mut db, &Value::from(1), HISTORY_VERSION_BASE)?,
        version
    );
    let mut fresh = rusqlite::Connection::open_in_memory()?;
    assert_eq!(
        allocate_version(&mut fresh, &Value::from(1), HISTORY_VERSION_BASE)?,
        version
    );
    assert!(allocate_version(&mut db, &Value::from(2), HISTORY_VERSION_BASE + 1).is_err());
    Ok(())
}
