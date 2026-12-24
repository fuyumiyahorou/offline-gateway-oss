//! Pure data packs. Only the DLC store receives write access.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    fs,
    path::{Path, PathBuf},
};
mod runtime;
pub use runtime::{Library, attach, mount, routes};
type Flags = Map<String, Flag>;
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
enum Flag {
    Bool(bool),
    Int(i64),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Story {
    pack_id: String,
    version: String,
    title: String,
    war_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rewind_id: Option<u32>,
    scenes: Vec<Scene>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    id: String,
    spot_id: u32,
    quest_id: u32,
    script_id: u32,
    background: Option<String>,
    bgm: Option<String>,
    #[serde(default)]
    sprites: Vec<String>,
    dialogue: Vec<String>,
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    set_flags: Flags,
    #[serde(default)]
    require_flags: Flags,
    goto_scene: Option<String>,
    ending_id: Option<String>,
    battle_encounter: Option<Battle>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Battle {
    name: String,
    hp: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_quest: Option<u32>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    label: String,
    goto_scene: String,
    #[serde(default)]
    set_flags: Flags,
    #[serde(default)]
    require_flags: Flags,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    pack_id: String,
    version: String,
    title: String,
    enabled: bool,
    overlay: Value,
    sha256: Map<String, String>,
}
fn key(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn local(root: &Path, name: &str) -> Result<Vec<u8>> {
    let p = root
        .join(name)
        .canonicalize()
        .with_context(|| format!("missing {name}"))?;
    ensure!(
        p.starts_with(root.canonicalize()?) && p.is_file(),
        "invalid path {name}"
    );
    Ok(fs::read(p)?)
}
fn media(name: &str, audio: bool) -> Result<()> {
    let (stem, ext) = name.split_once('.').context("missing media extension")?;
    ensure!(
        key(stem)
            && if audio {
                matches!(ext, "ogg" | "mp3" | "wav")
            } else {
                matches!(ext, "png" | "jpg" | "webp")
            },
        "invalid media {name}"
    );
    Ok(())
}
type Files = Map<String, Vec<u8>>;
impl Story {
    fn scene(&self, id: &str) -> Result<&Scene> {
        self.scenes
            .iter()
            .find(|s| s.id == id)
            .context("unknown scene")
    }
    fn build(&self, root: &Path) -> Result<(Manifest, Files)> {
        ensure!(
            key(&self.pack_id)
                && key(&self.version.replace('.', "-"))
                && !self.title.trim().is_empty(),
            "invalid story identity"
        );
        let first = self.scenes.first().context("empty story")?;
        ensure!(first.require_flags.is_empty(), "entry must be open");
        let mut ids = Set::new();
        let mut reserve = |kind: &str, id: u32| -> Result<()> {
            ensure!(
                (1_800_000_000..1_900_000_000).contains(&id) && ids.insert(id),
                "duplicate or out of range {kind} ID {id}"
            );
            Ok(())
        };
        reserve("war", self.war_id)?;
        if let Some(id) = self.rewind_id {
            reserve("rewind", id)?;
            ensure!(!first.choices.is_empty(), "rewind requires an entry branch");
        }
        let mut names = Set::new();
        let mut files = Files::new();
        files.insert("story.json".into(), serde_json::to_vec(self)?);
        let mut spots = vec![];
        let mut quests = vec![];
        let mut releases = vec![];
        for s in &self.scenes {
            ensure!(
                key(&s.id) && names.insert(&s.id),
                "invalid or duplicate scene {}",
                s.id
            );
            reserve("spot", s.spot_id)?;
            reserve("quest", s.quest_id)?;
            reserve("script", s.script_id)?;
            ensure!(
                usize::from(!s.choices.is_empty())
                    + usize::from(s.goto_scene.is_some())
                    + usize::from(s.ending_id.is_some())
                    == 1,
                "expected one exit for {}",
                s.id
            );
            if let Some(b) = &s.battle_encounter {
                ensure!(
                    b.hp > 0 && s.goto_scene.is_some(),
                    "battle needs hp and goto_scene"
                );
            }
            if let Some(e) = &s.ending_id {
                ensure!(key(e), "invalid ending");
            }
            for target in s
                .goto_scene
                .iter()
                .chain(s.choices.iter().map(|c| &c.goto_scene))
            {
                self.scene(target)
                    .with_context(|| format!("unknown target {target}"))?;
            }
            for (name, audio) in s
                .background
                .iter()
                .chain(&s.sprites)
                .map(|n| (n, false))
                .chain(s.bgm.iter().map(|n| (n, true)))
            {
                media(name, audio)?;
                let path = format!("assets/{name}");
                if let std::collections::btree_map::Entry::Vacant(e) = files.entry(path) {
                    let bytes = local(root, e.key())?;
                    e.insert(bytes);
                }
            }
            let script = format!("scripts/{}.json", s.script_id);
            let labels: Vec<_> = s.choices.iter().map(|c| &c.label).collect();
            files.insert(script.clone(),serde_json::to_vec(&json!({"background":s.background,"sprites":s.sprites,"bgm":s.bgm,"dialogue":s.dialogue,"choices":labels,"battle":s.battle_encounter,"ending":s.ending_id}))?);
            spots.push(json!({"id":s.spot_id,"warId":self.war_id}));
            quests.push(json!({"id":s.quest_id,"spotId":s.spot_id,"scene":s.id,"scriptId":s.script_id,"script":script}));
            releases.push(json!({"questId":s.quest_id,"require_flags":s.require_flags,"choices":s.choices,"goto_scene":s.goto_scene}));
        }
        let overlay = json!({"mstWar":[{"id":self.war_id,"name":self.title,"entry":first.quest_id}],"mstSpot":spots,"mstQuest":quests,"mstQuestRelease":releases});
        let sha256 = files.iter().map(|(k, v)| (k.clone(), hash(v))).collect();
        Ok((
            Manifest {
                pack_id: self.pack_id.clone(),
                version: self.version.clone(),
                title: self.title.clone(),
                enabled: true,
                overlay,
                sha256,
            },
            files,
        ))
    }
}
pub fn compile(input: &Path, out: &Path) -> Result<PathBuf> {
    let story: Story = serde_json::from_slice(&local(input, "story.json")?)?;
    let (manifest, files) = story.build(input)?;
    let dest = out.join(&story.pack_id);
    ensure!(!dest.exists(), "destination exists");
    fs::create_dir_all(out)?;
    let stage = tempfile::tempdir_in(out)?;
    for (name, bytes) in files {
        let p = stage.path().join(name);
        fs::create_dir_all(p.parent().context("parent")?)?;
        fs::write(p, bytes)?;
    }
    fs::write(
        stage.path().join("dlc.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    fs::rename(stage.path(), &dest)?;
    Ok(dest)
}
