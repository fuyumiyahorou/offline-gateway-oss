use super::*;
use axum::{
    Json, Router,
    extract::{Path as Route, State},
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::sync::{Arc, Mutex};

struct Pack {
    story: Story,
    manifest: Manifest,
    files: Map<String, bytes::Bytes>,
}
pub struct Library {
    master: bytes::Bytes,
    packs: Map<String, Pack>,
    accounts: Map<String, String>,
    db: Mutex<Connection>,
}
type Shared = Arc<Library>;
mod corridor;
mod native;
pub use corridor::{Encounter, WAR};

fn project(root: &Path, ids: &Map<u32, String>, packs: &Map<String, Pack>) -> Result<bytes::Bytes> {
    let mut view = json!({"mstWar":[],"mstSpot":[],"mstQuest":[],"mstQuestRelease":[]});
    let db = Connection::open_with_flags(
        root.join("runtime_master.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let mut tables = Set::new();
    let mut stmt = db.prepare("SELECT id,payload FROM records WHERE kind='table'")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = rmp_serde::from_slice(row.get_ref(0)?.as_blob()?)?;
        let primary = matches!(
            name.as_str(),
            "mstWar" | "mstSpot" | "mstQuest" | "mstScript"
        );
        tables.insert(name.clone());
        if !primary
            && !name.contains("Script")
            && !name.contains("Quest")
            && !name.contains("War")
            && name != "mstMap"
            && !name.contains("Spot")
        {
            continue;
        }
        let data: Vec<Value> =
            rmp_serde::from_slice(row.get_ref(1)?.as_blob()?).with_context(|| name.clone())?;
        for record in &data {
            for field in [
                "id",
                "warId",
                "spotId",
                "questId",
                "scriptId",
                "script",
                "bannerId",
                "mapId",
                "scriptQuestId",
            ] {
                if field == "id" && name != "mstMap" && !primary && !name.contains("Script") {
                    continue;
                }
                let v = &record[field];
                if let Some(id) = v
                    .as_u64()
                    .and_then(|n| n.try_into().ok())
                    .or_else(|| v.as_str()?.parse::<u32>().ok())
                    && let Some(pack) = ids.get(&id)
                {
                    anyhow::bail!("{pack} conflicts with {name}.{field} ID {id}");
                }
            }
        }
        if view.get(&name).is_some() {
            view[&name] = Value::Array(data);
        }
    }
    for t in ["mstWar", "mstSpot", "mstQuest"] {
        ensure!(tables.contains(t), "missing {t}");
    }
    for pack in packs.values() {
        for name in ["mstWar", "mstSpot", "mstQuest", "mstQuestRelease"] {
            view[name].as_array_mut().context("master rows")?.extend(
                pack.manifest.overlay[name]
                    .as_array()
                    .context("overlay rows")?
                    .iter()
                    .cloned(),
            );
        }
    }
    Ok(serde_json::to_vec(&view)?.into())
}

pub fn attach(router: Router, c: &lsg_config::Config) -> Result<Router> {
    Ok(match mount(c)? {
        Some(lib) => routes(router, lib),
        None => router,
    })
}
pub fn inspect(c: &lsg_config::Config) -> Result<Option<Arc<Library>>> {
    mount_impl(c, true)
}
pub fn mount(c: &lsg_config::Config) -> Result<Option<Arc<Library>>> {
    mount_impl(c, false)
}
fn mount_impl(c: &lsg_config::Config, preview: bool) -> Result<Option<Arc<Library>>> {
    let mut packs = Map::new();
    let mut ids = Map::new();
    for root in &c.business.story_mounts {
        let m: Manifest = serde_json::from_slice(&local(root, "dlc.json")?)?;
        if !m.enabled {
            continue;
        }
        let story: Story = serde_json::from_slice(&local(root, "story.json")?)?;
        let (expected, mut files) = story.build(root)?;
        ensure!(
            serde_json::to_value(&expected)? == serde_json::to_value(&m)?,
            "{} manifest or SHA-256 mismatch",
            m.pack_id
        );
        for (path, bytes) in &files {
            if !path.starts_with("assets/") {
                ensure!(
                    local(root, path)? == *bytes,
                    "{} SHA-256 mismatch: {path}",
                    m.pack_id
                );
            }
        }
        files.remove("story.json");
        if let Some(native) = &story.native {
            for offset in 0..story.scenes.len() + usize::from(story.rewind_id.is_some()) {
                let id = native.script_base + offset as u32;
                ensure!(
                    ids.insert(id, m.pack_id.clone()).is_none(),
                    "duplicate native script coordinate {id}"
                );
            }
        }
        for id in std::iter::once(story.war_id).chain(story.rewind_id).chain(
            story
                .scenes
                .iter()
                .flat_map(|s| [s.spot_id, s.quest_id, s.script_id]),
        ) {
            if let Some(other) = ids.insert(id, m.pack_id.clone()) {
                anyhow::bail!("{} conflicts with {other} ID {id}", m.pack_id)
            }
        }
        for scene in &story.scenes {
            if story.war_id == WAR && scene.battle_encounter.as_ref().is_some_and(Battle::locked) {
                let count = scene.quest_id + 1;
                ensure!(
                    ids.insert(count, m.pack_id.clone()).is_none(),
                    "fixed party restriction collision {count}"
                );
            }
        }
        ensure!(
            packs
                .insert(
                    m.pack_id.clone(),
                    Pack {
                        story,
                        manifest: m,
                        files: files.into_iter().map(|(k, v)| (k, v.into())).collect()
                    }
                )
                .is_none(),
            "duplicate pack"
        );
    }
    if packs.is_empty() {
        return Ok(None);
    }
    ensure!(
        packs
            .values()
            .all(|p| p.story.war_id != WAR || p.story.pack_id == "nameless-corridor"),
        "reserved corridor war"
    );
    let master = project(
        c.business
            .runtime_pack
            .as_deref()
            .context("story requires runtime_pack")?,
        &ids,
        &packs,
    )?;
    let mut accounts = Map::new();
    for (id, digest) in &c.business.story_accounts {
        ensure!(
            key(id)
                && digest.len() == 64
                && digest.bytes().all(|b| b.is_ascii_hexdigit())
                && accounts
                    .insert(digest.to_ascii_lowercase(), id.clone())
                    .is_none(),
            "invalid or duplicate story account token"
        );
    }
    ensure!(
        !accounts.is_empty() || c.business.enabled,
        "configure story_accounts"
    );
    let dir = c.runtime.root.join("story-dlc");
    let (db, fresh) = if preview {
        (Connection::open_in_memory()?, true)
    } else {
        fs::create_dir_all(&dir)?;
        let path = dir.join("progress.sqlite");
        let fresh = !path.try_exists()?;
        (Connection::open(path)?, fresh)
    };
    if fresh {
        db.execute_batch("BEGIN; PRAGMA application_id=1398035026;
 CREATE TABLE progress(account TEXT,pack TEXT,identity TEXT,data BLOB NOT NULL,PRIMARY KEY(account,pack)); COMMIT;")?;
    }
    ensure!(
        db.query_row("PRAGMA application_id", [], |r| r.get::<_, i64>(0))? == 1398035026,
        "foreign story database"
    );
    if let Some(pack) = packs.get("nameless-corridor") {
        ensure!(
            pack.story.war_id == WAR
                && pack.story.native.is_some()
                && pack.story.rewind_id.is_none(),
            "invalid corridor"
        );
        ensure!(
            pack.story.version == "1.2"
                && pack.story.scenes.iter().all(|s| s
                    .battle_encounter
                    .as_ref()
                    .is_none_or(|battle| battle.npcs.len() == 3)),
            "rebuild the corridor pack and overlay for three-member parties"
        );
        corridor::schema(&db)?;
    }
    let lib = Arc::new(Library {
        master,
        packs,
        accounts,
        db: Mutex::new(db),
    });
    Ok(Some(lib))
}
pub fn routes(router: Router, lib: Arc<Library>) -> Router {
    router.merge(
        Router::new()
            .route(
                "/story-dlc",
                get(|| async { Html(include_str!("player.html")) }),
            )
            .route("/story-dlc/catalog", get(catalog))
            .route(
                "/story-dlc/master",
                get(|State(lib): State<Shared>| async move {
                    ([("content-type", "application/json")], lib.master.clone())
                }),
            )
            .route("/story-dlc/{pack}/control", post(control))
            .route("/story-dlc/{pack}/{*path}", get(file))
            .with_state(lib),
    )
}
async fn catalog(State(lib): State<Shared>) -> Json<Value> {
    Json(json!(
        lib.packs
            .values()
            .filter(|p| p.story.war_id != WAR)
            .map(|p| &p.manifest)
            .collect::<Vec<_>>()
    ))
}
async fn file(
    State(lib): State<Shared>,
    Route((pack, path)): Route<(String, String)>,
) -> Result<([(&'static str, &'static str); 2], bytes::Bytes), StatusCode> {
    let data = lib
        .packs
        .get(&pack)
        .and_then(|p| p.files.get(&path))
        .ok_or(StatusCode::NOT_FOUND)?;
    let mime = match path.rsplit('.').next() {
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("ogg") => "audio/ogg",
        Some("mp3") => "audio/mpeg",
        _ => "audio/wav",
    };
    Ok((
        [
            ("content-type", mime),
            ("x-content-type-options", "nosniff"),
        ],
        data.clone(),
    ))
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct Run {
    scene: String,
    flags: Flags,
    completed: Set<u32>,
    hp: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first_branch: Option<String>,
}
#[derive(Default, Deserialize, Serialize)]
struct Progress {
    revision: u64,
    run: Run,
    slots: Map<String, Run>,
    endings: Set<String>,
    #[serde(default)]
    native_keys: Map<String, String>,
    #[serde(default)]
    encounter: Option<Value>,
}
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    View,
    Choose { index: usize },
    Advance,
    Strike,
    Save { slot: String },
    Load { slot: String },
}
#[derive(Deserialize)]
struct Request {
    revision: Option<u64>,
    #[serde(flatten)]
    action: Action,
}
fn meets(flags: &Flags, conditions: &Flags) -> bool {
    conditions.iter().all(|(k, v)| flags.get(k) == Some(v))
}
impl Progress {
    fn enter(&mut self, s: &Scene) -> Result<()> {
        ensure!(meets(&self.run.flags, &s.require_flags), "locked");
        self.run.scene = s.id.clone();
        self.run.hp = s.battle_encounter.as_ref().map_or(0, |b| b.hp);
        if !s.choices.is_empty() {
            self.slots
                .insert(format!("auto-{}", s.id), self.run.clone());
        }
        if let Some(end) = &s.ending_id {
            self.run.flags.extend(s.set_flags.clone());
            self.run.completed.insert(s.quest_id);
            self.endings.insert(end.clone());
        }
        Ok(())
    }
    fn next(&self, story: &Story, s: &Scene, choice: Option<&Choice>) -> Result<(Flags, String)> {
        let mut flags = self.run.flags.clone();
        flags.extend(s.set_flags.clone());
        let target = if let Some(c) = choice {
            ensure!(meets(&self.run.flags, &c.require_flags), "choice locked");
            flags.extend(c.set_flags.clone());
            &c.goto_scene
        } else {
            s.branches
                .iter()
                .find(|b| meets(&flags, &b.require_flags))
                .map(|b| &b.goto_scene)
                .or(s.goto_scene.as_ref())
                .context("no next scene")?
        };
        ensure!(
            meets(&flags, &story.scene(target)?.require_flags),
            "target locked"
        );
        Ok((flags, target.clone()))
    }
    fn apply(&mut self, story: &Story, req: Request) -> Result<()> {
        let s = story.scene(&self.run.scene)?;
        if matches!(req.action, Action::View) {
            return Ok(());
        }
        ensure!(req.revision == Some(self.revision), "stale request");
        ensure!(
            self.encounter.is_none() || matches!(req.action, Action::Load { .. }),
            "battle in progress"
        );
        self.encounter = None;
        self.revision += 1;
        let choice = match req.action {
            Action::View => unreachable!(),
            Action::Save { slot } => {
                ensure!(key(&slot) && !slot.starts_with("auto-"), "reserved slot");
                self.slots.insert(slot, self.run.clone());
                return Ok(());
            }
            Action::Load { slot } => {
                let mut restored = self.slots.get(&slot).context("unknown slot")?.clone();
                for name in &story.persistent_flags {
                    if let Some(value) = self.run.flags.get(name) {
                        restored.flags.insert(name.clone(), value.clone());
                    }
                }
                self.run = restored;
                return Ok(());
            }
            Action::Strike => {
                ensure!(story.native.is_none(), "native battle result required");
                ensure!(self.run.hp > 0, "no battle");
                self.run.hp -= 1;
                if self.run.hp > 0 {
                    return Ok(());
                }
                None
            }
            Action::Advance => {
                ensure!(self.run.hp == 0, "battle pending");
                None
            }
            Action::Choose { index } => Some(s.choices.get(index).context("unknown choice")?),
        };
        let (flags, target) = self.next(story, s, choice)?;
        self.run.flags = flags;
        self.run.completed.insert(s.quest_id);
        let target = story.scene(&target)?;
        if story.rewind_id.is_some()
            && story.scenes[0].choices.is_empty()
            && self.run.first_branch.is_none()
            && !target.choices.is_empty()
        {
            self.run.first_branch = Some(target.id.clone());
        }
        self.enter(target)
    }
}
fn execute(lib: &Library, account: &str, pack: &Pack, req: Request) -> Result<Value> {
    transact(lib, account, pack, |p| p.apply(&pack.story, req))
}
fn transact(
    lib: &Library,
    account: &str,
    pack: &Pack,
    change: impl FnOnce(&mut Progress) -> Result<()>,
) -> Result<Value> {
    let story = &pack.story;
    let mut db = lib
        .db
        .lock()
        .map_err(|_| anyhow::anyhow!("store unavailable"))?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let row: Option<(String, Vec<u8>)> = tx
        .query_row(
            "SELECT identity,data FROM progress WHERE account=? AND pack=?",
            (account, &story.pack_id),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let identity = &pack.manifest.sha256["story.json"];
    let mut p = Progress::default();
    let fresh = row.is_none();
    if let Some((saved, data)) = row {
        ensure!(&saved == identity, "incompatible save");
        p = serde_json::from_slice(&data)?;
    } else {
        p.enter(&story.scenes[0])?;
        if story.rewind_id.is_some() && story.scenes[0].choices.is_empty() {
            p.slots
                .insert(format!("auto-{}", p.run.scene), p.run.clone());
        }
    }
    let rev = p.revision;
    change(&mut p)?;
    if fresh || rev != p.revision {
        tx.execute(
            "INSERT OR REPLACE INTO progress VALUES(?,?,?,?)",
            (account, &story.pack_id, identity, serde_json::to_vec(&p)?),
        )?;
    }
    tx.commit()?;
    let s = story.scene(&p.run.scene)?;
    let choices: Vec<_> = s
        .choices
        .iter()
        .enumerate()
        .filter_map(|(i, c)| p.next(story, s, Some(c)).ok().map(|_| i))
        .collect();
    Ok(
        json!({"revision":p.revision,"run":p.run,"endings":p.endings,"slots":p.slots.keys().collect::<Vec<_>>(),"choices":choices,"questId":s.quest_id,"script":format!("scripts/{}.json",s.script_id)}),
    )
}
async fn control(
    State(lib): State<Shared>,
    Route(id): Route<String>,
    headers: HeaderMap,
    Json(req): Json<Request>,
) -> Result<Json<Value>, StatusCode> {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| s.len() >= 32)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let account = lib
        .accounts
        .get(&hash(token.as_bytes()))
        .cloned()
        .ok_or(StatusCode::UNAUTHORIZED)?;
    tokio::task::spawn_blocking(move || {
        let pack = lib
            .packs
            .get(&id)
            .filter(|p| p.story.war_id != WAR)
            .ok_or(StatusCode::NOT_FOUND)?;
        execute(&lib, &account, pack, req)
            .map(Json)
            .map_err(|_| StatusCode::CONFLICT)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_flag_survives_checkpoint_load() -> Result<()> {
        let story: Story = serde_json::from_value(json!({
            "pack_id":"replay","version":"1","title":"Replay","war_id":1800000000,
            "persistent_flags":["route_clear"],
            "scenes":[
                {"id":"fork","spot_id":1800000010,"quest_id":1800000011,"script_id":1800000012,
                 "dialogue":["Fork"],"choices":[
                    {"label":"Clear","goto_scene":"clear","set_flags":{"temporary":1}},
                    {"label":"Replay","goto_scene":"gate"}]},
                {"id":"clear","spot_id":1800000020,"quest_id":1800000021,"script_id":1800000022,
                 "dialogue":["Clear"],"set_flags":{"route_clear":1},"ending_id":"true"},
                {"id":"gate","spot_id":1800000030,"quest_id":1800000031,"script_id":1800000032,
                 "dialogue":["Gate"],"goto_scene":"ordinary",
                 "branches":[{"require_flags":{"route_clear":1},"goto_scene":"postclear"}]},
                {"id":"ordinary","spot_id":1800000040,"quest_id":1800000041,"script_id":1800000042,
                 "dialogue":["Ordinary"],"ending_id":"ordinary"},
                {"id":"postclear","spot_id":1800000050,"quest_id":1800000051,"script_id":1800000052,
                 "dialogue":["Postclear"],"ending_id":"postclear"}
            ]
        }))?;
        let mut progress = Progress::default();
        progress.enter(&story.scenes[0])?;
        progress.apply(
            &story,
            Request {
                revision: Some(0),
                action: Action::Choose { index: 0 },
            },
        )?;
        assert!(progress.endings.contains("true"));
        progress.apply(
            &story,
            Request {
                revision: Some(1),
                action: Action::Load {
                    slot: "auto-fork".into(),
                },
            },
        )?;
        assert!(progress.run.flags.get("route_clear") == Some(&Flag::Int(1)));
        assert!(!progress.run.flags.contains_key("temporary"));
        progress.apply(
            &story,
            Request {
                revision: Some(2),
                action: Action::Choose { index: 1 },
            },
        )?;
        progress.apply(
            &story,
            Request {
                revision: Some(3),
                action: Action::Advance,
            },
        )?;
        assert_eq!(progress.run.scene, "postclear");
        Ok(())
    }

    #[test]
    fn conditional_exit_and_checkpoint_restore_flags() -> Result<()> {
        let story: Story = serde_json::from_value(json!({
            "pack_id":"tower","version":"1","title":"Tower","war_id":1800000000,
            "rewind_id":1800000001,
            "scenes":[
                {"id":"intro","spot_id":1800000010,"quest_id":1800000011,"script_id":1800000012,"dialogue":["Start"],"goto_scene":"fork"},
                {"id":"fork","spot_id":1800000020,"quest_id":1800000021,"script_id":1800000022,"dialogue":["Choose"],"choices":[
                    {"label":"East","goto_scene":"gate","set_flags":{"key":1}},
                    {"label":"West","goto_scene":"gate"}]},
                {"id":"gate","spot_id":1800000030,"quest_id":1800000031,"script_id":1800000032,"dialogue":["Gate"],"goto_scene":"low","branches":[{"require_flags":{"key":1},"goto_scene":"high"}]},
                {"id":"high","spot_id":1800000040,"quest_id":1800000041,"script_id":1800000042,"dialogue":["High"],"ending_id":"high_end"},
                {"id":"low","spot_id":1800000050,"quest_id":1800000051,"script_id":1800000052,"dialogue":["Low"],"ending_id":"low_end"}
            ]
        }))?;
        let mut progress = Progress::default();
        progress.enter(&story.scenes[0])?;
        progress.apply(
            &story,
            Request {
                revision: Some(0),
                action: Action::Advance,
            },
        )?;
        progress.apply(
            &story,
            Request {
                revision: Some(1),
                action: Action::Choose { index: 0 },
            },
        )?;
        progress.apply(
            &story,
            Request {
                revision: Some(2),
                action: Action::Advance,
            },
        )?;
        assert_eq!(progress.run.scene, "high");
        progress.apply(
            &story,
            Request {
                revision: Some(3),
                action: Action::Load {
                    slot: "auto-fork".into(),
                },
            },
        )?;
        progress.apply(
            &story,
            Request {
                revision: Some(4),
                action: Action::Choose { index: 1 },
            },
        )?;
        progress.apply(
            &story,
            Request {
                revision: Some(5),
                action: Action::Advance,
            },
        )?;
        assert_eq!(progress.run.scene, "low");
        assert!(!progress.run.flags.contains_key("key"));
        Ok(())
    }

    #[test]
    fn native_rewind_keeps_the_first_route_choice() -> Result<()> {
        let story: Story = serde_json::from_value(json!({
            "pack_id":"route","version":"1","title":"Route","war_id":1800000000,
            "rewind_id":1800000001,
            "scenes":[
                {"id":"intro","spot_id":1800000010,"quest_id":1800000011,"script_id":1800000012,
                 "dialogue":["Start"],"goto_scene":"route_choice"},
                {"id":"route_choice","spot_id":1800000020,"quest_id":1800000021,"script_id":1800000022,
                 "dialogue":["Route"],"choices":[
                    {"label":"One","goto_scene":"later_choice"},
                    {"label":"Two","goto_scene":"later_choice"}]},
                {"id":"later_choice","spot_id":1800000030,"quest_id":1800000031,"script_id":1800000032,
                 "dialogue":["Later"],"choices":[
                    {"label":"Continue","goto_scene":"end"},
                    {"label":"Continue too","goto_scene":"end"}]},
                {"id":"end","spot_id":1800000040,"quest_id":1800000041,"script_id":1800000042,
                 "dialogue":["End"],"ending_id":"done"}
            ]
        }))?;
        let mut progress = Progress::default();
        progress.enter(&story.scenes[0])?;
        progress.apply(
            &story,
            Request {
                revision: Some(0),
                action: Action::Advance,
            },
        )?;
        assert_eq!(progress.run.first_branch.as_deref(), Some("route_choice"));
        progress.apply(
            &story,
            Request {
                revision: Some(1),
                action: Action::Choose { index: 0 },
            },
        )?;
        assert_eq!(progress.run.scene, "later_choice");
        assert_eq!(progress.run.first_branch.as_deref(), Some("route_choice"));
        progress.apply(
            &story,
            Request {
                revision: Some(2),
                action: Action::Load {
                    slot: "auto-route_choice".into(),
                },
            },
        )?;
        assert_eq!(progress.run.scene, "route_choice");
        Ok(())
    }
}
