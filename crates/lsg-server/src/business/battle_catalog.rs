//! Source-pinned derived encounters. Loading never decodes another master.
use super::*;
use sha2::{Digest, Sha256};
use std::{io::BufRead, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    source_master_sha256: String,
    files: Vec<Mount>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mount {
    path: std::path::PathBuf,
    sha256: String,
    kind: String,
    phases: usize,
}
#[derive(Serialize, Deserialize)]
pub struct Catalog {
    #[serde(skip)]
    entries: pack::Index<(String, i64, i64, i64), Value>,
    groups: BTreeMap<String, usize>,
}
fn sha(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn positive(value: &Value, field: &str) -> Result<i64> {
    value[field]
        .as_i64()
        .filter(|i| *i > 0)
        .with_context(|| format!("positive encounter {field}"))
}
impl Catalog {
    pub(super) fn storage(&mut self, io: &pack::Storage<'_>) -> Result<()> {
        self.entries.storage(io, "battle_catalog_entries")?;
        Ok(())
    }

    pub fn load(path: &Path, master_sha256: &str) -> Result<Self> {
        Self::from_manifest(&std::fs::read(path)?, master_sha256)
    }
    pub fn from_manifest(bytes: &[u8], master_sha256: &str) -> Result<Self> {
        let manifest: Manifest = serde_json::from_slice(bytes)?;
        ensure!(
            manifest.format == "a23p4-derived-battle-catalog-v1"
                && sha(master_sha256)
                && manifest.source_master_sha256 == master_sha256
                && !manifest.files.is_empty(),
            "battle catalog source binding differs"
        );
        let mut entries = BTreeMap::new();
        let mut groups = BTreeMap::new();
        let mut paths = BTreeSet::new();
        for mount in manifest.files {
            ensure!(
                mount.path.is_absolute()
                    && !mount.path.components().any(|c| matches!(
                        c,
                        std::path::Component::CurDir | std::path::Component::ParentDir
                    ))
                    && sha(&mount.sha256)
                    && mount.phases > 0
                    && !mount.kind.is_empty()
                    && paths.insert(mount.path.canonicalize()?),
                "invalid or duplicate encounter mount"
            );
            let mut input = std::io::BufReader::new(std::fs::File::open(&mount.path)?);
            let mut hasher = Sha256::new();
            let mut line = Vec::new();
            let mut count = 0;
            loop {
                line.clear();
                if input.read_until(b'\n', &mut line)? == 0 {
                    break;
                }
                hasher.update(&line);
                let row: Value =
                    serde_json::from_slice(&line).context("invalid encounter JSONL record")?;
                let definition = &row["definition"];
                let quest = positive(definition, "quest_id")?;
                let phase = positive(definition, "phase")?;
                let variant = row
                    .get("enemy_select")
                    .map_or(Some(0), Value::as_i64)
                    .context("integer enemy variant")?;
                ensure!(
                    variant >= 0
                        && (row["kind"] == mount.kind
                            || mount.kind == "daily-welfare"
                                && ["daily", "welfare"].iter().any(|kind| row["kind"] == *kind))
                        && row["source_master_sha256"] == master_sha256
                        && row["key"] == json!([quest, phase])
                        && row["quest"]["id"] == quest
                        && row["phase"]["questId"] == quest
                        && row["phase"]["phase"] == phase
                        && definition["source_sha"].as_str().is_some_and(sha)
                        && definition["base_cost"].as_i64().is_some_and(|i| i >= 0)
                        && definition["enemies"].is_array()
                        && definition["decks"].is_array(),
                    "encounter coordinates or source binding differs"
                );
                ensure!(
                    entries
                        .insert(
                            (
                                row["kind"].as_str().context("encounter domain")?.to_owned(),
                                quest,
                                phase,
                                variant
                            ),
                            row
                        )
                        .is_none(),
                    "duplicate encounter coordinates"
                );
                count += 1;
            }
            ensure!(
                format!("{:x}", hasher.finalize()) == mount.sha256 && count == mount.phases,
                "encounter artifact digest or count differs"
            );
            *groups.entry(mount.kind).or_default() += count;
        }
        Ok(Self {
            entries: entries.into(),
            groups,
        })
    }
    pub fn encounter(&self, kind: &str, quest: i64, phase: i64, variant: i64) -> Result<&Value> {
        self.entries
            .get(&(kind.to_owned(), quest, phase, variant))
            .context("battle encounter is not in the pinned catalog")
    }
    pub fn summary(&self) -> Value {
        let mut coordinates: BTreeMap<_, Vec<&str>> = BTreeMap::new();
        for (kind, quest, phase, variant) in self.entries.keys() {
            coordinates
                .entry((*quest, *phase, *variant))
                .or_default()
                .push(kind);
        }
        let overlaps: Vec<_> = coordinates
            .iter()
            .filter(|(_, kinds)| kinds.len() > 1)
            .map(|(key, kinds)| json!({"key":key,"domains":kinds}))
            .collect();
        json!({"passed":true,"encounters":self.entries.len(),"unique_coordinates":coordinates.len(),"domain_overlaps":overlaps,"groups":self.groups,"complete_masters_decoded":0})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_rejects_tampering_duplicate_coordinates_and_rebound_sources() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("encounters.jsonl");
        let manifest_path = dir.path().join("catalog.json");
        let pin = "a".repeat(64);
        let row = json!({"kind":"daily","key":[7,1],"source_master_sha256":pin,
            "quest":{"id":7},"phase":{"questId":7,"phase":1},
            "definition":{"quest_id":7,"phase":1,"source_sha":"b".repeat(64),
                "base_cost":0,"enemies":[],"decks":[]}});
        let save = |rows: &[Value], expected_count: usize| -> Result<()> {
            let wire = rows
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
                + "\n";
            std::fs::write(&source, &wire)?;
            std::fs::write(
                &manifest_path,
                serde_json::to_vec(&json!({
                "format":"a23p4-derived-battle-catalog-v1","source_master_sha256":pin,
                "files":[{"path":source,"kind":"daily-welfare","phases":expected_count,"sha256":digest(wire.as_bytes())}]}))?,
            )?;
            Ok(())
        };
        save(std::slice::from_ref(&row), 1)?;
        let catalog = Catalog::load(&manifest_path, &pin)?;
        assert_eq!(catalog.encounter("daily", 7, 1, 0)?, &row);
        assert!(catalog.encounter("daily", 7, 1, 1).is_err());
        assert!(catalog.encounter("welfare", 7, 1, 0).is_err());
        let mut welfare = row.clone();
        welfare["kind"] = json!("welfare");
        welfare["definition"]["base_cost"] = json!(40);
        save(&[row.clone(), welfare.clone()], 2)?;
        let both = Catalog::load(&manifest_path, &pin)?;
        assert_eq!(both.encounter("daily", 7, 1, 0)?, &row);
        assert_eq!(both.encounter("welfare", 7, 1, 0)?, &welfare);
        assert_eq!(
            both.summary()["domain_overlaps"]
                .as_array()
                .context("overlaps")?
                .len(),
            1
        );
        std::fs::write(&source, format!("{}\n ", row))?;
        assert!(Catalog::load(&manifest_path, &pin).is_err());
        save(&[row.clone(), row.clone()], 2)?;
        assert!(Catalog::load(&manifest_path, &pin).is_err());
        for field in ["key", "source_master_sha256", "definition", "phase", "kind"] {
            let mut bad = row.clone();
            bad[field] = Value::Null;
            save(&[bad], 1)?;
            assert!(Catalog::load(&manifest_path, &pin).is_err(), "{field}");
        }
        save(&[row], 2)?;
        assert!(Catalog::load(&manifest_path, &pin).is_err());
        Ok(())
    }
}
