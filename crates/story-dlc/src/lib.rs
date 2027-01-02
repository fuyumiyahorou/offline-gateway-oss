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
mod beacon;
mod encounter;
pub use encounter::{Battle, Enemy, Guest};
mod runtime;
mod timeline;
pub use runtime::{Encounter, Library, WAR, attach, inspect, mount, routes};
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native: Option<Native>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    persistent_flags: Vec<String>,

    scenes: Vec<Scene>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scene {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    display_title: Option<String>,
    spot_id: u32,
    quest_id: u32,
    script_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    avg: Option<Stage>,
    background: Option<String>,
    bgm: Option<String>,
    #[serde(default)]
    sprites: Vec<String>,
    dialogue: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    timeline: Vec<timeline::Event>,
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    set_flags: Flags,
    #[serde(default)]
    require_flags: Flags,
    goto_scene: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    branches: Vec<Branch>,
    ending_id: Option<String>,
    battle_encounter: Option<Battle>,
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
struct Branch {
    require_flags: Flags,
    goto_scene: String,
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
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Native {
    script_base: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    banner: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Actor {
    id: u32,
    face: u16,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct Stage {
    background: Option<u32>,
    sprites: Vec<Actor>,
    bgm: Option<String>,
    se: Option<String>,
    transition: Option<String>,
}

// The native message renderer does not wrap runs of Latin text.
// Limit each page to two lines and preserve word boundaries where possible.
fn pages(text: &str) -> Vec<String> {
    let mut rest = text.trim();
    let mut rows = Vec::new();
    while !rest.is_empty() {
        let mut width = 0;
        let mut split = rest.len();
        let mut space = None;
        for (offset, ch) in rest.char_indices() {
            if ch == '\n' {
                split = offset;
                break;
            }
            if ch.is_whitespace() {
                space = Some(offset);
            }
            width += if ch.is_ascii() && !ch.is_ascii_uppercase() {
                1
            } else {
                2
            };
            if width > 43 {
                split = space.unwrap_or(offset);
                break;
            }
        }
        rows.push(rest[..split].trim_end());
        rest = rest[split..].trim_start();
    }
    rows.chunks(2).map(|pair| pair.join("[r]")).collect()
}
fn avg(scene: Option<&Scene>) -> Result<Vec<u8>> {
    let default = Stage::default();
    let stage = scene.and_then(|s| s.avg.as_ref()).unwrap_or(&default);
    let mut lines = vec![format!("[scene {}]", stage.background.unwrap_or(10000))];
    ensure!(stage.sprites.len() <= 3, "at most three actors");
    for (i, a) in stage.sprites.iter().enumerate() {
        let letter = ['A', 'B', 'C'][i];
        let pos = if stage.sprites.len() == 1 {
            1
        } else {
            [0, 2, 1][i]
        };
        lines.extend([
            format!("[charaSet {letter} {} 0 Actor{letter}]", a.id),
            format!("[charaFace {letter} {}]", a.face),
            format!("[charaFadein {letter} 0 {pos}]"),
        ]);
    }
    for (cmd, track) in [("bgm", &stage.bgm), ("se", &stage.se)] {
        if let Some(id) = track {
            ensure!(key(id), "invalid sound reference");
            lines.push(format!("[{cmd} {id}]"));
        }
    }
    let fade = stage.transition.as_deref().unwrap_or("black");
    ensure!(matches!(fade, "black" | "white"), "invalid transition");
    lines.extend([format!("[fadein {fade} 0.4]"), "[wait fade]".into()]);
    let literal = |s: &str| -> Result<()> {
        ensure!(
            !s.trim().is_empty()
                && !s.contains(['[', ']', '＠'])
                && !s.starts_with('？')
                && !s.chars().any(char::is_control),
            "unsafe AVG literal"
        );
        Ok(())
    };
    if let Some(s) = scene {
        let mut events = s.timeline.iter().peekable();
        let mut speaker = String::new();
        let mut active_voice: Option<String> = None;
        for i in 0..=s.dialogue.len() {
            if i > 0
                && let Some(cue) = active_voice.take()
            {
                lines.push(format!("[voiceStop {cue}]"));
            }
            while let Some(event) = events.next_if(|e| e.at == i) {
                if i > 0 {
                    lines.push("[messageOff]".into());
                }
                if let timeline::Cue::Voice { bank, cue, .. } = &event.action {
                    if let Some(previous) = active_voice.take() {
                        lines.push(format!("[voiceStop {previous}]"));
                    }
                    active_voice = Some(format!("{bank}_{cue}"));
                }
                event.action.compile(&mut lines, &mut speaker)?;
            }
            let Some(text) = s.dialogue.get(i) else { break };
            for row in text.split('\n') {
                literal(row)?;
            }
            for (part, page) in pages(text).into_iter().enumerate() {
                if part > 0
                    && let Some(cue) = active_voice.take()
                {
                    lines.push(format!("[voiceStop {cue}]"));
                }
                lines.extend([format!("＠{speaker}"), format!("{page}[k]"), String::new()]);
            }
        }
        if let Some(cue) = active_voice {
            lines.push(format!("[voiceStop {cue}]"));
        }
        for (i, c) in s.choices.iter().enumerate() {
            literal(&c.label)?;
            // The second number is the route returned by the client.
            let route = i + 1;
            lines.push(format!("？{route},{route}：{}", c.label));
        }
        if !s.choices.is_empty() {
            lines.push("？！".into());
        }
    } else {
        lines.extend(["＠".into(), "Return to the checkpoint.[k]".into()]);
    }
    lines.extend([
        "[messageOff]".into(),
        format!("[fadeout {fade} 0.4]"),
        "[wait fade]".into(),
        "[soundStopAll]".into(),
        "[end]".into(),
        String::new(),
    ]);
    Ok(lines.join("\n").into_bytes())
}
#[test]
fn native_voice_stops_at_each_page_boundary() -> Result<()> {
    let scene: Scene = serde_json::from_value(json!({
        "id":"sample","spot_id":1800000001,"quest_id":1800000002,
        "script_id":1800000003,"dialogue":["First.","Second.","Third."],
        "timeline":[
            {"at":0,"op":"voice","bank":900123,"cue":"0_B000"},
            {"at":1,"op":"voice","bank":900123,"cue":"0_B001"}
        ]
    }))?;
    let text = String::from_utf8(avg(Some(&scene))?)?;
    let first = text.find("[voice 900123_0_B000]").context("first cue")?;
    let stop_first = text
        .find("[voiceStop 900123_0_B000]")
        .context("first stop")?;
    let second = text.find("[voice 900123_0_B001]").context("second cue")?;
    let stop_second = text
        .find("[voiceStop 900123_0_B001]")
        .context("second stop")?;
    ensure!(first < stop_first && stop_first < second && second < stop_second);
    ensure!(stop_second < text.find("Third.").context("third page")?);
    Ok(())
}
#[test]
fn compiles_more_than_one_thousand_native_microchapters() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input");
    fs::create_dir(&input)?;
    let scenes: Vec<_> = (0..1001)
        .map(|i| {
            let mut scene = json!({
                "id":format!("room{i}"),
                "spot_id":1_800_100_000+i,
                "quest_id":1_800_102_000+i,
                "script_id":1_800_104_000+i,
                "dialogue":[format!("Room {i}.")]
            });
            if i == 1000 {
                scene["ending_id"] = json!("complete");
            } else {
                scene["goto_scene"] = json!(format!("room{}", i + 1));
            }
            scene
        })
        .collect();
    fs::write(
        input.join("story.json"),
        serde_json::to_vec(&json!({
            "pack_id":"many-rooms","version":"1.0","title":"Many rooms",
            "war_id":1_800_099_999,"native":{"script_base":1_900_000},
            "scenes":scenes
        }))?,
    )?;
    let compiled = compile(&input, &temp.path().join("compiled"))?;
    ensure!(
        compiled.join("avg/0190100010.txt").is_file(),
        "last native script missing"
    );
    let manifest: Value = serde_json::from_slice(&fs::read(compiled.join("dlc.json"))?)?;
    ensure!(
        manifest["overlay"]["mstQuest"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1001)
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
        let mut names = std::collections::BTreeSet::new();
        ensure!(
            self.persistent_flags
                .iter()
                .all(|name| key(name) && names.insert(name)),
            "invalid or duplicate persistent flag"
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
            ensure!(
                self.scenes.iter().any(|s| !s.choices.is_empty()),
                "rewind requires a branch"
            );
        }
        let mut names = Set::new();
        let mut files = Files::new();
        files.insert("story.json".into(), serde_json::to_vec(self)?);
        if let Some(native) = &self.native {
            let (path, png) = if let Some(name) = &native.banner {
                media(name, false)?;
                ensure!(name.ends_with(".png"), "native banner extension");
                let path = format!("assets/{name}");
                let data = local(root, &path)?;
                (path, data)
            } else {
                ("assets/beacon.png".to_owned(), beacon::render()?)
            };
            ensure!(
                png.starts_with(b"\x89PNG\r\n\x1a\n")
                    && png.get(12..26)
                        == Some(&b"IHDR\x00\x00\x01\xc2\x00\x00\x00\x86\x08\x06"[..]),
                "expected 450x134 RGBA8 banner"
            );
            files.insert(path, png);
            for (offset, scene) in self
                .scenes
                .iter()
                .map(Some)
                .chain(self.rewind_id.map(|_| None))
                .enumerate()
            {
                let id = native
                    .script_base
                    .checked_add(u32::try_from(offset)?)
                    .context("script overflow")?;
                ensure!((1_900_000..2_000_000).contains(&id), "native script range");
                files.insert(format!("avg/{id:08}10.txt"), avg(scene)?);
            }
        }
        let mut images = Map::new();
        let mut spots = vec![];
        let mut quests = vec![];
        let mut releases = vec![];
        for s in &self.scenes {
            ensure!(
                key(&s.id) && names.insert(&s.id),
                "invalid or duplicate scene {}",
                s.id
            );
            ensure!(
                self.native.is_some() || s.timeline.is_empty(),
                "timeline requires native pack"
            );
            timeline::collect(s, root, &mut files, &mut images)?;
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
                b.validate()?;
                ensure!(
                    self.native.is_none() || matches!(b.source_quest, Some(1..=1_799_999_999)),
                    "native battle requires a source quest"
                );
                ensure!(
                    b.hp > 0 && s.goto_scene.is_some(),
                    "battle needs hp and goto_scene"
                );
            }
            if let Some(e) = &s.ending_id {
                ensure!(key(e), "invalid ending");
            }
            if let Some(title) = &s.display_title {
                ensure!(
                    !title.trim().is_empty()
                        && title.chars().count() <= 40
                        && !title.chars().any(char::is_control),
                    "invalid scene title"
                );
            }
            ensure!(
                s.branches.is_empty() || s.goto_scene.is_some(),
                "conditional branches require a default exit"
            );
            for branch in &s.branches {
                ensure!(!branch.require_flags.is_empty(), "unconditional branch");
            }
            for target in s
                .goto_scene
                .iter()
                .chain(s.choices.iter().map(|c| &c.goto_scene))
                .chain(s.branches.iter().map(|b| &b.goto_scene))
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
