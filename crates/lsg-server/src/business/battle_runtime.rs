//! Immutable native templates and resource metadata for the hot battle path.
//! Python is used only by the offline exporter, never by a request handler.
use super::*;
mod first_interlude;
mod map_interlude;
use sha2::{Digest, Sha256};
use std::{
    io::BufRead,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilePin {
    path: PathBuf,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourcePin {
    path: PathBuf,
    sha256: String,
    records: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    source_master_sha256: String,
    catalog: FilePin,
    templates: FilePin,
    post_release: FilePin,
    named_resources: ResourcePin,
    phase_resources: Vec<ResourcePin>,
    #[serde(default)]
    reward_effects: Option<ResourcePin>,
    #[serde(default)]
    main_battles: Option<FilePin>,
    #[serde(default)]
    teaching_battles: Option<FilePin>,
    #[serde(default)]
    extended_battles: Option<FilePin>,
    #[serde(default)]
    parallel_replay: Option<FilePin>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(Clone)]
struct Resource {
    name: String,
    #[serde(skip_serializing, default)]
    source_path: PathBuf,
    bytes: u64,
    sha256: String,
}
fn sha(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn path(value: &Path) -> Result<()> {
    ensure!(
        value.is_absolute()
            && !value.components().any(|c| matches!(
                c,
                std::path::Component::CurDir | std::path::Component::ParentDir
            )),
        "absolute runtime artifact path without traversal required"
    );
    Ok(())
}
fn read(pin: &FilePin) -> Result<Vec<u8>> {
    path(&pin.path)?;
    ensure!(sha(&pin.sha256), "runtime artifact SHA256 required");
    let bytes = std::fs::read(&pin.path)?;
    ensure!(
        digest(&bytes) == pin.sha256,
        "runtime artifact digest differs: {}",
        pin.path.display()
    );
    Ok(bytes)
}
fn resources(pin: &ResourcePin, master: &str) -> Result<BTreeMap<String, Resource>> {
    path(&pin.path)?;
    ensure!(
        sha(&pin.sha256) && pin.records > 0,
        "pinned named resource registry required"
    );
    let mut file = std::io::BufReader::new(std::fs::File::open(&pin.path)?);
    let mut hash = Sha256::new();
    let mut line = Vec::new();
    ensure!(
        file.read_until(b'\n', &mut line)? > 0,
        "resource registry header missing"
    );
    hash.update(&line);
    let header: Value = serde_json::from_slice(&line)?;
    ensure!(
        header["kind"] == "header"
            && header["format"] == "a23p4-named-battle-resources-v1"
            && header["source_master_sha256"] == master
            && header["source_sqlite_sha256"].as_str().is_some_and(sha),
        "named resource registry source differs"
    );
    let mut result = BTreeMap::new();
    loop {
        line.clear();
        if file.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        hash.update(&line);
        let row: Resource = serde_json::from_slice(&line)?;
        ensure!(
            !row.name.is_empty()
                && !row.name.starts_with('/')
                && !row.name.contains('\\')
                && !row
                    .name
                    .split('/')
                    .any(|p| p.is_empty() || [".", ".."].contains(&p))
                && sha(&row.sha256),
            "invalid named resource record"
        );
        path(&row.source_path)?;
        ensure!(
            result.insert(row.name.clone(), row).is_none(),
            "duplicate named resource record"
        );
    }
    ensure!(
        format!("{:x}", hash.finalize()) == pin.sha256 && result.len() == pin.records,
        "named resource registry digest or count differs"
    );
    Ok(result)
}
#[derive(Serialize, Deserialize)]
pub struct Runtime {
    #[serde(skip)]
    maps: map_interlude::Maps,
    #[serde(skip)]
    friendship: BTreeMap<i64, first_interlude::Phase>,
    catalog: battle_catalog::Catalog,
    templates: Value,
    release: Value,
    #[serde(skip)]
    phases: pack::Index<(i64, i64), Value>,
    #[serde(skip)]
    named: pack::Index<String, Resource>,
    #[serde(skip)]
    phase_resources: pack::Index<(String, i64, i64, i64), Value>,
    #[serde(skip)]
    reward_effects: pack::Index<(i64, i64, bool), Value>,
    main_battles: Option<battle_main::Catalog>,
    teaching_battles: Option<Value>,
    extended_battles: Option<battle_extended::Catalog>,
    parallel_replay: Option<parallel_replay::Catalog>,
}
impl Runtime {
    pub(super) fn check_byo(&self) -> Result<()> {
        crate::byo::validate_models(self.teaching_battles.as_ref())
    }
    pub(super) fn storage(&mut self, io: &pack::Storage<'_>) -> Result<()> {
        self.catalog.storage(io)?;
        if matches!(io, pack::Storage::Evict) {
            self.maps.evict();
        }
        self.phases.storage(io, "release_phase")?;
        if let Some(c) = &mut self.main_battles {
            c.storage(io)?;
        }
        if let Some(c) = &mut self.extended_battles {
            c.storage(io)?;
        }
        self.phase_resources
            .storage(io, "battle_runtime_phase_resources")?;
        self.named.direct(io, "battle_runtime_named")?;
        if let pack::Storage::Read(db) = io
            && self.catalog.encounter("servant", 91100102, 1, 0).is_ok()
        {
            self.maps.register(db, &self.catalog)?;
            for p in 1..=2 {
                if self.catalog.encounter("servant", 91100101, p, 0).is_err() {
                    match first_interlude::build(self, db, p) {
                        Ok(battle) => {
                            self.friendship.insert(p, battle);
                        }
                        Err(err) => eprintln!("friendship 91100101/{p}: {err}"),
                    }
                }
            }
        }
        self.reward_effects
            .direct(io, "battle_runtime_reward_effects")?;
        Ok(())
    }

    pub fn load(file: &Path, master: &str) -> Result<Self> {
        let manifest: Manifest = serde_json::from_slice(&std::fs::read(file)?)?;
        ensure!(
            manifest.format == "a23p4-battle-runtime-v1"
                && manifest.source_master_sha256 == master
                && sha(master),
            "battle runtime master binding differs"
        );
        let catalog = battle_catalog::Catalog::from_manifest(&read(&manifest.catalog)?, master)?;
        let templates: Value = serde_json::from_slice(&read(&manifest.templates)?)?;
        ensure!(
            templates["format"] == "a23p4-native-battle-templates-v1"
                && templates["source_master_sha256"] == master
                && templates["setup_battle"]["questId"] == 94061616
                && templates["setup_battle"]["questPhase"] == 1
                && templates["source_summary"]["battle_id_pair_matches"] == true
                && templates["source_summary"]["result_success"] == true
                && templates["setup_battle"]["battleInfo"]["userSvt"].is_array()
                && templates["setup_success"].is_object()
                && templates["result_success"].is_object(),
            "native battle template source differs"
        );
        for route in ["/login/top", "/battle/setup", "/battle/result"] {
            ensure!(
                templates["source_payload_sha256"][route]
                    .as_str()
                    .is_some_and(sha),
                "native template payload pin missing"
            );
        }
        let release: Value = serde_json::from_slice(&read(&manifest.post_release)?)?;
        ensure!(
            release["format"] == "a23p4-post-russia-release-policy-v1"
                && release["source_master_sha256"] == master
                && release["source_vectors_sha256"].as_str().is_some_and(sha)
                && release["raid"].is_object(),
            "source release policy differs"
        );
        let mut phases = BTreeMap::new();
        for row in rows(&release, "phases")? {
            let q = row["questId"]
                .as_i64()
                .filter(|i| *i > 0)
                .context("release policy quest")?;
            let p = row["phase"]
                .as_i64()
                .filter(|i| *i > 0)
                .context("release policy phase")?;
            ensure!(
                rows(row, "release_conditions")?
                    .iter()
                    .all(|r| r["questId"] == q)
                    && phases.insert((q, p), row.clone()).is_none(),
                "duplicate or rebound source release phase"
            );
        }
        ensure!(
            phases.len() == 2367,
            "complete pinned C3 release phase inventory required"
        );
        let named = resources(&manifest.named_resources, master)?;
        let mut phase_resources = BTreeMap::new();
        let mut mounts = BTreeSet::new();
        for mount in manifest.phase_resources {
            path(&mount.path)?;
            ensure!(
                sha(&mount.sha256)
                    && mount.records > 0
                    && mounts.insert(mount.path.canonicalize()?),
                "invalid or duplicate phase resource mount"
            );
            let mut input = std::io::BufReader::new(std::fs::File::open(&mount.path)?);
            let mut hash = Sha256::new();
            let mut line = Vec::new();
            let mut count = 0;
            loop {
                line.clear();
                if input.read_until(b'\n', &mut line)? == 0 {
                    break;
                }
                hash.update(&line);
                let row: Value = serde_json::from_slice(&line)?;
                let kind = row["kind"].as_str().context("phase resource domain")?;
                let quest = row["key"][0].as_i64().context("phase resource quest")?;
                let phase = row["key"][1].as_i64().context("phase resource phase")?;
                let variant = row
                    .get("enemy_select")
                    .map_or(Some(0), Value::as_i64)
                    .context("phase resource enemy variant")?;
                let encounter = catalog.encounter(kind, quest, phase, variant)?;
                ensure!(
                    row["source_master_sha256"] == master
                        && row["definition_source_sha256"] == encounter["definition"]["source_sha"]
                        && !rows(&row, "checks")?.is_empty(),
                    "phase resource/source encounter binding differs"
                );
                for check in rows(&row, "checks")? {
                    let asset: Resource = serde_json::from_value(check.clone())?;
                    path(&asset.source_path)?;
                    ensure!(
                        !asset.name.is_empty() && sha(&asset.sha256),
                        "invalid phase resource proof"
                    );
                }
                ensure!(
                    phase_resources
                        .insert((kind.to_owned(), quest, phase, variant), row)
                        .is_none(),
                    "duplicate phase resource binding"
                );
                count += 1;
            }
            ensure!(
                format!("{:x}", hash.finalize()) == mount.sha256 && count == mount.records,
                "phase resource artifact digest or count differs"
            );
        }
        ensure!(
            json!(phase_resources.len()) == catalog.summary()["encounters"],
            "complete phase resource binding required"
        );
        let mut reward_effects = BTreeMap::new();
        if let Some(pin) = manifest.reward_effects {
            path(&pin.path)?;
            ensure!(
                sha(&pin.sha256) && pin.records > 0,
                "pinned reward-effect registry required"
            );
            let mut input = std::io::BufReader::new(std::fs::File::open(&pin.path)?);
            let mut hash = Sha256::new();
            let mut line = Vec::new();
            ensure!(
                input.read_until(b'\n', &mut line)? > 0,
                "reward-effect header missing"
            );
            hash.update(&line);
            let header: Value = serde_json::from_slice(&line)?;
            ensure!(
                header["format"] == "a23p4-compiled-reward-effects-v1"
                    && header["source_master_sha256"] == master,
                "reward-effect source differs"
            );
            loop {
                line.clear();
                if input.read_until(b'\n', &mut line)? == 0 {
                    break;
                }
                hash.update(&line);
                let row: Value = serde_json::from_slice(&line)?;
                let skill = row["skill"].as_i64().context("reward skill")?;
                let level = row["level"].as_i64().context("reward skill level")?;
                let follower = row["follower"]
                    .as_bool()
                    .context("reward follower switch")?;
                ensure!(
                    (row["effects"].is_array() ^ (row["rejected"] == true))
                        && reward_effects
                            .insert((skill, level, follower), row)
                            .is_none(),
                    "invalid or duplicate reward-effect record"
                );
            }
            ensure!(
                format!("{:x}", hash.finalize()) == pin.sha256
                    && reward_effects.len() == pin.records,
                "reward-effect registry digest/count differs"
            );
        }
        let extended_battles = manifest
            .extended_battles
            .as_ref()
            .map(|file| battle_extended::Catalog::load(&read(file)?, master, &catalog))
            .transpose()?;
        let parallel_replay = manifest
            .parallel_replay
            .as_ref()
            .map(|file| parallel_replay::Catalog::load(&read(file)?, master))
            .transpose()?;
        let main_battles = manifest
            .main_battles
            .as_ref()
            .map(|file| battle_main::Catalog::load(&read(file)?, master, &catalog))
            .transpose()?;
        let teaching_battles: Option<Value> = manifest
            .teaching_battles
            .as_ref()
            .map(|file| -> Result<Value> {
                let value: Value = serde_json::from_slice(&read(file)?)?;
                ensure!(
                    value["format"] == "a23p4-native-teaching-runtime-v1"
                        && value["source_master_sha256"] == master,
                    "teaching runtime source"
                );
                let models = rows(&value, "models")?;
                ensure!(
                    models.len() == 4,
                    "all four teaching source bindings required"
                );
                let mut keys = BTreeSet::new();
                for model in models {
                    let q = model["key"][0].as_i64().context("teaching quest")?;
                    ensure!(
                        (1000000..=1000003).contains(&q) && model["key"][1] == 1 && keys.insert(q),
                        "teaching source coordinate"
                    );
                    let entry = catalog.encounter("pre-russia", q, 1, 0)?;
                    ensure!(
                        model["source_definition_sha256"]
                            == digest(&lsg_crypto_codec::json_encode(&entry["definition"])?),
                        "teaching definition differs"
                    );
                }
                Ok(value)
            })
            .transpose()?;
        crate::byo::validate_models(teaching_battles.as_ref())?;
        Ok(Self {
            maps: Default::default(),
            friendship: BTreeMap::new(),
            catalog,
            templates,
            release: release["raid"].clone(),
            phases: phases.into(),
            named: named.into(),
            phase_resources: phase_resources.into(),
            reward_effects: reward_effects.into(),
            main_battles,
            teaching_battles,
            extended_battles,
            parallel_replay,
        })
    }
    pub(super) fn panel_kinds(&self) -> BTreeMap<i64, &str> {
        self.phase_resources
            .keys()
            .map(|(kind, id, _, _)| (*id, kind.as_str()))
            .chain(self.maps.quests().map(|q| (q, "servant")))
            .chain((!self.friendship.is_empty()).then_some((91100101, "servant")))
            .collect()
    }
    fn map_phase(&self, q: i64, p: i64, variant: i64) -> Option<&first_interlude::Phase> {
        if q == 91100101 && variant == 0 {
            self.friendship.get(&p)
        } else {
            self.maps.get(self, (q, p, variant))
        }
    }
    pub fn encounter(&self, kind: &str, quest: i64, phase: i64, variant: i64) -> Result<&Value> {
        if kind == "servant"
            && let Some(f) = self.map_phase(quest, phase, variant)
        {
            return Ok(&f.entry);
        }
        self.catalog.encounter(kind, quest, phase, variant)
    }
    pub fn encounter_kind(&self, quest: i64, phase: i64, variant: i64) -> Result<&str> {
        if self.map_phase(quest, phase, variant).is_some() {
            return Ok("servant");
        }
        let mut matches = self
            .phase_resources
            .keys()
            .filter(|(_, q, p, v)| (*q, *p, *v) == (quest, phase, variant))
            .map(|(kind, _, _, _)| kind.as_str());
        let kind = matches
            .next()
            .context("source encounter missing from pinned catalog")?;
        ensure!(matches.next().is_none(), "ambiguous source encounter kind");
        self.catalog.encounter(kind, quest, phase, variant)?;
        Ok(kind)
    }
    pub(super) fn main_battles(&self) -> Result<&battle_main::Catalog> {
        self.main_battles
            .as_ref()
            .context("configure source-compiled main battle models")
    }
    pub(super) fn disable_ordered_calls(&mut self) {
        if let Some(catalog) = &mut self.extended_battles {
            catalog.disable_ordered_calls();
        }
    }
    pub(super) fn extended(&self, q: i64, p: i64, variant: i64) -> Option<&battle_extended::Model> {
        if let Some(f) = self.map_phase(q, p, variant) {
            return Some(&f.model);
        }
        self.extended_battles.as_ref().and_then(|c| {
            c.model(q, p, variant)
                .or_else(|| c.recover(&self.catalog, q, p, variant))
        })
    }
    pub fn setup_template(&self) -> &Value {
        &self.templates["setup_battle"]
    }
    pub(super) fn parallel(&self) -> Option<&parallel_replay::Catalog> {
        self.parallel_replay.as_ref()
    }
    pub(super) fn teaching_model(&self, q: i64) -> Result<&Value> {
        rows(
            self.teaching_battles
                .as_ref()
                .context("configure teaching runtime")?,
            "models",
        )?
        .iter()
        .find(|m| m["key"][0] == q)
        .context("exact teaching model required")
    }
    pub fn reward_effects(&self, skill: i64, level: i64, follower: bool) -> Result<Vec<Value>> {
        let row = self
            .reward_effects
            .owned(&(skill, level, follower))
            .context("reward skill metadata missing")?;
        ensure!(
            row["rejected"] != true,
            "source reward skill rejected: {}",
            row["reason"]
        );
        Ok(rows(&row, "effects")?.clone())
    }
    pub fn setup_success(&self) -> &Value {
        &self.templates["setup_success"]
    }
    pub fn result_success(&self) -> &Value {
        &self.templates["result_success"]
    }
    pub fn result_cache(&self) -> &Value {
        &self.templates["result_cache"]
    }
    pub fn phase_resource_proof(
        &self,
        kind: &str,
        quest: i64,
        phase: i64,
        variant: i64,
    ) -> Result<&Value> {
        if kind == "servant"
            && let Some(f) = self.map_phase(quest, phase, variant)
        {
            return Ok(&f.proof);
        }
        self.phase_resources
            .get(&(kind.to_owned(), quest, phase, variant))
            .context("missing source-bound phase resource proof")
    }
    pub fn raid_policy(&self) -> &Value {
        &self.release
    }
    pub fn release_phase(&self, quest: i64, phase: i64) -> Result<&Value> {
        self.phases
            .get(&(quest, phase))
            .context("phase outside pinned C3 release inventory")
    }
    pub fn check_resources(&self, names: &BTreeSet<String>) -> Result<()> {
        for name in names {
            ensure!(
                self.named.owned(name).is_ok(),
                "required native battle resource absent: {name}"
            );
        }
        Ok(())
    }
    pub fn resource_checks(&self, names: &BTreeSet<String>) -> Result<Vec<Value>> {
        names
            .iter()
            .map(|name| {
                let row = self
                    .named
                    .owned(name)
                    .with_context(|| format!("required native battle resource absent: {name}"))?;
                Ok(json!({"name":name,"bytes":row.bytes,"sha256":row.sha256}))
            })
            .collect()
    }
    pub fn summary(&self) -> Value {
        json!({"passed":true,"catalog":self.catalog.summary(),"release_phases":self.phases.len(),"named_resources":self.named.len(),"resource_bound_encounters":self.phase_resources.len(),"compiled_reward_effect_rows":self.reward_effects.len(),"source_summary":self.templates["source_summary"],"complete_masters_decoded":0})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_registry_refuses_corruption_duplicates_rebinding_and_bad_shapes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("resources.jsonl");
        let master = "a".repeat(64);
        let header = json!({"kind":"header","format":"a23p4-named-battle-resources-v1","source_master_sha256":master,"source_sqlite_sha256":"b".repeat(64)});
        let row = json!({"name":"Servants/1","source_path":dir.path().join("one.bundle"),"bytes":4,"sha256":"c".repeat(64)});
        let save = |head: &Value, entries: &[Value], count: usize| -> Result<ResourcePin> {
            let wire = std::iter::once(head)
                .chain(entries.iter())
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
                + "\n";
            std::fs::write(&file, &wire)?;
            Ok(ResourcePin {
                path: file.clone(),
                sha256: digest(wire.as_bytes()),
                records: count,
            })
        };
        let pin = save(&header, std::slice::from_ref(&row), 1)?;
        assert_eq!(resources(&pin, &master)?["Servants/1"].bytes, 4);
        std::fs::write(&file, format!("{}\n{}\n ", header, row))?;
        assert!(resources(&pin, &master).is_err());
        let pin = save(&header, &[row.clone(), row.clone()], 2)?;
        assert!(resources(&pin, &master).is_err());
        let pin = save(&header, std::slice::from_ref(&row), 2)?;
        assert!(resources(&pin, &master).is_err());
        let pin = save(&header, std::slice::from_ref(&row), 1)?;
        assert!(resources(&pin, &"d".repeat(64)).is_err());
        for (field, value) in [
            ("name", json!("Servants/../1")),
            ("source_path", json!("relative.bundle")),
            ("bytes", json!(-1)),
            ("sha256", json!("C".repeat(64))),
            ("extra", json!(true)),
        ] {
            let mut bad = row.clone();
            bad[field] = value;
            let pin = save(&header, &[bad], 1)?;
            assert!(resources(&pin, &master).is_err(), "{field}");
        }
        Ok(())
    }
}
