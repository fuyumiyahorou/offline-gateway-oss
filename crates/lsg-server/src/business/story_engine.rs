//! Native narrative proposals over the account WAL snapshot and pinned source models.
use super::*;
pub const ROUTES: &[&str] = &["/battle/setupScenario", "/battle/scenario"];
fn check_story_window(quest: &Value, at: i64) -> Result<()> {
    ensure!(
        n(quest, "openedAt")? <= at && at < n(quest, "closedAt")?,
        "story outside source window"
    );
    Ok(())
}
#[test]
fn seasonal_window_is_half_open() {
    let quest = json!({"openedAt":1798729200,"closedAt":1799985599});
    for (at, ok) in [
        (1798729199, false),
        (1798729200, true),
        (1799985598, true),
        (1799985599, false),
        (1799985600, false),
    ] {
        assert_eq!(check_story_window(&quest, at).is_ok(), ok);
    }
}
const MI: &[i64] = &[8348, 8354, 9088, 9098, 9135, 9136, 9145, 9189];
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64().with_context(|| format!("story integer {k}"))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    path: std::path::PathBuf,
    sha256: String,
}
fn read(pin: &Pin) -> Result<Vec<u8>> {
    ensure!(
        pin.path.is_absolute()
            && !pin.path.components().any(|c| matches!(
                c,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )),
        "absolute story artifact path required"
    );
    let bytes = std::fs::read(&pin.path)?;
    ensure!(
        digest(&bytes) == pin.sha256,
        "story artifact source digest differs"
    );
    Ok(bytes)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    source_master_sha256: String,
    scenarios: Pin,
    templates: Pin,
    post_release: Pin,
    chapter_policies: Value,
    solomon: Value,
    heroine_policy: Value,
    #[serde(default)]
    client_projection: Option<Pin>,
}
#[derive(Serialize, Deserialize)]
pub struct Engine {
    catalog: story_scenarios::Catalog,
    chapters: Value,
    post: Value,
    solomon: Value,
    heroine: Value,
    template: Value,
    pin: String,
    #[serde(skip)]
    pub(super) private_boosted: bool,
    boosted: bool,
    client_projection: Option<quest_view::Plan>,
}
pub struct Completion<'a> {
    pub key: (i64, i64),
    pub choices: &'a Value,
    pub at: i64,
}
impl Engine {
    pub(super) fn storage(&mut self, io: &pack::Storage<'_>) -> Result<()> {
        self.catalog.storage(io)
    }
    pub fn load(path: &std::path::Path, pin: &str, boosted: bool) -> Result<Self> {
        let manifest: Manifest = serde_json::from_slice(&std::fs::read(path)?)?;
        ensure!(
            manifest.format == "a23p4-story-runtime-v1" && manifest.source_master_sha256 == pin,
            "story runtime source binding differs"
        );
        let catalog = story_scenarios::Catalog::from_reader(
            std::io::Cursor::new(read(&manifest.scenarios)?),
            pin,
        )?;
        let templates: Value = serde_json::from_slice(&read(&manifest.templates)?)?;
        let post: Value = serde_json::from_slice(&read(&manifest.post_release)?)?;
        ensure!(
            templates["source_master_sha256"] == pin
                && templates["result_success"].is_object()
                && post["source_master_sha256"] == pin,
            "story result/release source differs"
        );
        ensure!(
            manifest.chapter_policies.is_object()
                && manifest.solomon["master_sha256"] == pin
                && manifest.heroine_policy["mask"] == 1 << 26
                && manifest.heroine_policy["normal_story_clear"] == json!([1000822, 1]),
            "story auxiliary source differs"
        );
        Ok(Self {
            client_projection: manifest
                .client_projection
                .as_ref()
                .map(|file| quest_view::Plan::from_bytes(&read(file)?, pin))
                .transpose()?,
            catalog,
            chapters: manifest.chapter_policies,
            post,
            solomon: manifest.solomon,
            heroine: manifest.heroine_policy,
            template: templates["result_success"].clone(),
            pin: pin.into(),
            private_boosted: false,
            boosted,
        })
    }
    pub fn summary(&self) -> Value {
        self.catalog.summary()
    }
    pub(super) fn take_plan(&mut self) -> Option<quest_view::Plan> {
        self.client_projection.take()
    }
    pub(super) fn client_projection(&self) -> Option<&quest_view::Plan> {
        self.client_projection.as_ref()
    }
    pub(super) fn main_release_with_solomon(
        solomon: &Value,
        master: &Value,
        t: &Value,
        scope: i64,
        key: (i64, i64),
        at: i64,
    ) -> Result<Value> {
        let (q, p) = key;
        // This native narrative path has no ChapterScale battle mechanism ticket.
        ensure!(
            q != 2000411,
            "ChapterScale mandatory-Free source mechanism ticket required"
        );
        let personal = |id: i64| (1000830..1000837).contains(&id);
        let source = rows(master, "mstQuestRelease")?
            .iter()
            .filter(|r| r["questId"] == q)
            .collect::<Vec<_>>();
        let applies = personal(q)
            || rows(&solomon["groups"], "conditions")?
                .iter()
                .any(|r| r["questId"] == q)
            || source
                .iter()
                .any(|r| r["type"] == 1 && r["targetId"].as_i64().is_some_and(personal));
        let gate = main_release::Gate::new(master)?;
        let mut proof = gate.observe_native(t, scope, q, p, at, applies)?;
        if !applies {
            return Ok(proof);
        }
        ensure!(
            !rows(master, "mstQuestReleaseOverwrite")?
                .iter()
                .any(|r| r["questId"] == q),
            "Solomon release overwrite requires adapter"
        );
        let atoms = proof["atoms"]
            .as_array_mut()
            .context("Solomon release atoms")?;
        for (index, row) in source.iter().enumerate() {
            let kind = n(row, "type")?;
            let target = n(row, "targetId")?;
            if kind == 1 && personal(target) {
                ensure!(
                    row["value"] == 0 && row["openLimit"] == 0,
                    "personal Solomon final-clear predicate differs"
                );
                atoms[index] = json!(gate.progress(t, scope, target, true)?);
            } else if kind == 32 {
                ensure!(
                    rows(&solomon["groups"], "conditions")?
                        .iter()
                        .any(|r| r == *row),
                    "unreviewed Solomon group predicate"
                );
                let mut known = 0;
                let mut unknown = 0;
                let mut supported = true;
                for member in rows(&solomon["groups"], "groups")?
                    .iter()
                    .filter(|r| r["groupId"] == target && r["questId"] != q)
                {
                    let member = n(member, "questId")?;
                    supported &= gate.native_supported(t, member)?;
                    match gate.progress(t, scope, member, true)? {
                        Some(true) => known += 1,
                        None => unknown += 1,
                        _ => {}
                    }
                }
                let required = n(row, "value")?.max(1);
                atoms[index] = if !supported {
                    Value::Null
                } else if known >= required {
                    json!(true)
                } else if known + unknown < required {
                    json!(false)
                } else {
                    Value::Null
                };
            } else if kind == 28 {
                ensure!(
                    rows(&solomon["raids"], "release_rows")?
                        .iter()
                        .any(|r| r == *row),
                    "unreviewed personal raid predicate"
                );
                let day = n(row, "value")?;
                let mut selected = json!({});
                for name in ["mstEventRaid", "totalEventRaid"] {
                    let fallback = rows(&solomon["public_global_rows"], name)?
                        .iter()
                        .filter(|r| r["eventId"] == target && r["day"] == day)
                        .collect::<Vec<_>>();
                    let existing = t[name]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|r| r["eventId"] == target && r["day"] == day)
                        .collect::<Vec<_>>();
                    ensure!(
                        existing.len() <= 1 && fallback.len() == 1,
                        "unique preserved global raid cache required"
                    );
                    let value = existing.first().copied().unwrap_or(fallback[0]);
                    ensure!(
                        name != "mstEventRaid" || value == fallback[0],
                        "global raid definition differs"
                    );
                    selected[name] = value.clone();
                }
                let hp = n(&selected["mstEventRaid"], "maxHp")?;
                let damage = n(&selected["totalEventRaid"], "totalDamage")?;
                ensure!(
                    hp >= 0 && damage >= 0,
                    "native nonnegative raid totals required"
                );
                atoms[index] = json!(damage >= hp);
            }
        }
        proof["predicate_value"] = if atoms.iter().any(|v| v == false) {
            json!(false)
        } else if atoms.iter().any(Value::is_null) {
            Value::Null
        } else {
            json!(true)
        };
        Ok(proof)
    }
    pub(super) fn project_raid_cache(&self, view: &mut Value) -> Result<()> {
        project_raid_rows(view, &self.solomon["public_global_rows"])
    }
    fn domain(master: &Value, q: i64) -> Result<&'static str> {
        let war = quest_war::war(master, q)?.context("story chapter absent")?;
        Ok(if MI.contains(&war) {
            "main-interlude"
        } else if [1001, 1003, 1006].contains(&war) {
            "servant"
        } else if (100..=108).contains(&war) || (201..=204).contains(&war) || war == 300 {
            "pre-russia"
        } else {
            "post-russia"
        })
    }
    pub(super) fn fields(path: &str, fields: &Fields) -> Result<(i64, i64, Value)> {
        let setup = path == "/battle/setupScenario";
        ensure!(
            ROUTES.contains(&path)
                && fields.keys().all(|k| [
                    "questId",
                    "questPhase",
                    "userId",
                    "authKey",
                    "authCode",
                    "appVer",
                    "dateVer",
                    "lastAccessTime",
                    "verCode",
                    "idempotencyKey",
                    "dataVer"
                ]
                .contains(&k.as_str())
                    || !setup && k == "routeSelect"),
            "exact native story fields required"
        );
        let q = number(fields, "questId")?;
        let p = number(fields, "questPhase")?;
        ensure!(q > 0 && p > 0, "positive native story coordinates");
        let choices = if setup {
            json!([])
        } else {
            json!(array_field(fields, "routeSelect")?)
        };
        ensure!(
            choices.as_array().is_some_and(|v| v.len() <= 64
                && v.iter().all(|v| v
                    .as_i64()
                    .is_some_and(|n| (1..=i32::MAX as i64).contains(&n)))),
            "bounded native route choices"
        );
        Ok((q, p, choices))
    }
    /// Setup is a read-only preflight; completion re-evaluates all source facts.
    pub fn admit<'a>(
        &'a self,
        master: &Value,
        t: &Value,
        stage: &Value,
        key: (i64, i64),
        at: i64,
    ) -> Result<(&'a Value, Value)> {
        self.admit_source(master, t, stage, key, at, None)
    }
    pub(super) fn admit_source<'a>(
        &'a self,
        master: &Value,
        t: &Value,
        stage: &Value,
        key: (i64, i64),
        at: i64,
        replay: Option<&parallel_replay::Chapter>,
    ) -> Result<(&'a Value, Value)> {
        let (q, p) = key;
        ensure!(
            stage["completed"] == true && rows(t, "battle")?.is_empty(),
            "story requires idle completed tutorial account"
        );
        ensure!(
            replay.is_some()
                || !stage
                    .get("active_parallel_replay")
                    .is_some_and(|v| !v.is_null() && v != false),
            "parallel story ticket adapter required"
        );
        ensure!(
            !(850..=856).contains(&(q % 1000000)) && ![2000217, 2000317].contains(&q),
            "outside personal story scope"
        );
        ensure!(
            !rows(master, "mstQuestRelease")?
                .iter()
                .any(|r| r["questId"] == q && r["type"] == 27),
            "shared raid rounds are removed"
        );
        if q == 5_000_300 && replay.is_none() {
            let current = rows(master, "mstQuest")?
                .iter()
                .find(|x| x["id"] == q)
                .context("seasonal source")?;
            check_story_window(current, at)?;
        }
        let domain = Self::domain(master, q)?;
        let row = self.catalog.get(domain, q, p)?;
        let model = &row["model"];
        let interlude = domain == "main-interlude";
        let servant = domain == "servant";
        let history = historical::family(master, q);
        let accepted = model
            .get("accepted_narrative_policy")
            .filter(|v| !v.is_null());
        let costs = rows(model, "phase_details")?;
        let cost = costs.first().unwrap_or(&model["quest"]);
        ensure!(
            interlude
                || servant
                || history.is_some()
                || cost["consumeType"] == 1 && (accepted.is_some() || cost["actConsume"] == 0),
            "scenario cost requires canonical AP policy"
        );
        ensure!(
            history.is_some()
                || model["phase_data"]["questSelect"].is_null()
                    && (interlude
                        || servant
                        || accepted.is_some()
                        || model["phase_data"]["isNpcOnly"] == false),
            "special scenario selection requires adapter"
        );
        let prior: Vec<_> = rows(t, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == q)
            .collect();
        ensure!(prior.len() <= 1, "unique narrative quest progress");
        let before = prior
            .first()
            .map(|r| n(r, "questPhase"))
            .transpose()?
            .unwrap_or(0);
        let cleared = prior
            .first()
            .map(|r| n(r, "clearNum"))
            .transpose()?
            .unwrap_or(0);
        if servant {
            ensure!(
                !rows(master, "mstQuestPhase")?
                    .iter()
                    .any(|r| r["questId"] != q
                        && r["phase"] == p
                        && r["questSelect"]
                            .as_array()
                            .is_some_and(|v| v.contains(&json!(q)))),
                "servant branch requires original parent selection"
            );
            ensure!(
                cleared == 0 && before.checked_add(1) == Some(p)
                    || cleared > 0
                        && model["quest"]["type"] == 5
                        && model["quest"]["afterClear"] == 3
                        && model["phase_count"] == p,
                "next unfinished or source-repeatable servant phase required"
            );
        } else {
            let first = if accepted.is_some() || history.is_some() {
                rows(master, "mstQuestPhase")?
                    .iter()
                    .filter(|r| r["questId"] == q)
                    .map(|r| n(r, "phase"))
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .min()
                    .context("accepted narrative phases")?
            } else {
                1
            };
            ensure!(
                cleared == 0
                    && (before.checked_add(1) == Some(p)
                        || (accepted.is_some() || history.is_some()) && before == 0 && p == first),
                "next unfinished narrative phase required"
            );
        }
        let scope = n(&t["userGame"][0], "userId")?;
        let proof = if historical::family(master, q).is_some() {
            historical::admit(master, t, q, p)?;
            json!({"predicate_value":true})
        } else if servant {
            quest_release::ServantRelease::new(master)?.observe(t, scope, q, p, at)?
        } else if interlude {
            interlude_release(master, t, scope, key, at, replay)?
        } else if domain == "post-russia" {
            let phase = rows(&self.post, "phases")?
                .iter()
                .find(|r| r["questId"] == q && r["phase"] == p)
                .context("source-bound C3 narrative phase")?;
            story_release::PostRussia::new(master, &self.post["raid"])?
                .with_rules(workload::rules(self.boosted, &self.pin))
                .observe(scope, key, phase, t, at, None)?
        } else {
            Self::main_release_with_solomon(&self.solomon, master, t, scope, key, at)?
        };
        ensure!(
            proof["predicate_value"] == true,
            "narrative source release prerequisites absent or unknown"
        );
        if !row["AP_policy"].is_null() {
            quest_ap::apply(&t["userGame"][0], at, 300, &row["AP_policy"], "setup")?;
        }
        Ok((row, proof))
    }
    pub fn complete(
        &self,
        master: &Value,
        t: &Value,
        counts: &BTreeMap<String, i64>,
        stage: &Value,
        request: Completion<'_>,
    ) -> Result<(Value, BTreeMap<String, i64>, Value, Value)> {
        self.complete_source(master, t, counts, stage, request, None)
    }
    pub(super) fn complete_source(
        &self,
        master: &Value,
        t: &Value,
        counts: &BTreeMap<String, i64>,
        stage: &Value,
        request: Completion<'_>,
        replay: Option<&parallel_replay::Chapter>,
    ) -> Result<(Value, BTreeMap<String, i64>, Value, Value)> {
        let Completion { key, choices, at } = request;
        let (row, proof) = self.admit_source(master, t, stage, key, at, replay)?;
        let replay = replay.is_some();
        let model = &row["model"];
        let (q, p) = key;
        let last = n(model, "phase_count")?;
        let domain = Self::domain(master, q)?;
        let mut gifts = Vec::new();
        if p == last {
            gifts.extend(
                rows(&model["reward_declarations"], "quest_gifts")?
                    .iter()
                    .cloned(),
            );
        }
        gifts.extend(
            rows(&model["reward_declarations"], "phase_gifts")?
                .iter()
                .cloned(),
        );
        if replay {
            gifts = parallel_replay::rewards::gifts(master, &gifts, true)?.0;
        }
        let rule = story_item_rewards::ClearRule::for_quest(
            master,
            q,
            self.private_boosted
                && self.boosted
                && !replay
                && matches!(domain, "pre-russia" | "post-russia"),
            false,
        )?;
        if self.boosted {
            for gift in &mut gifts {
                rule.scale(gift)?;
            }
        }
        let mut entry = t.clone();
        let mut ap_detail = Value::Null;
        if !row["AP_policy"].is_null() {
            let (game, setup) =
                quest_ap::apply(&entry["userGame"][0], at, 300, &row["AP_policy"], "setup")?;
            let (game, clear) = quest_ap::apply(&game, at, 300, &row["AP_policy"], "victory")?;
            entry["userGame"] = json!([game]);
            ap_detail = json!({"policy":row["AP_policy"],"entry":setup,"completion":clear});
        }
        let scope = n(&t["userGame"][0], "userId")?;
        let war = quest_war::war(master, q)?.context("story chapter")?;
        let chapter_policy = self.chapters.get(war.to_string()).filter(|v| !v.is_null());
        let mut history_counts;
        let counts = if let Some(family) = historical::family(master, q) {
            history_counts = counts.clone();
            historical::activate(family, &mut history_counts)?;
            if p == last
                && let Some(node) = rows(family, "quests")?.iter().find(|r| r["id"] == q)
                && let Some(extra) = node["finale"].as_array()
            {
                gifts.extend(extra.iter().cloned());
            }
            historical::guard_clear(t, &mut history_counts, &mut gifts, key)?;
            &history_counts
        } else {
            counts
        };
        let (after, nxt, direct, delivery) = story_delivery::issue(
            master,
            &entry,
            counts,
            story_delivery::Request {
                scope,
                key,
                at,
                gifts: &gifts,
                chapter: !replay,
                domain: if domain == "main-interlude" {
                    "interlude"
                } else if domain == "servant" {
                    "servant"
                } else {
                    "main"
                },
                boosted: self.boosted,
                chapter_policy,
            },
        )?;
        let (mut after, _, _) =
            story_item_rewards::apply(master, &after, &direct, at, self.boosted, rule)?;
        let existing = rows(&after, "userQuest")?
            .iter()
            .position(|r| r["questId"] == q);
        if existing.is_none() {
            rows_mut(&mut after,"userQuest")?.push(json!({"userId":scope,"questId":q,"questPhase":0,"clearNum":0,"challengeNum":0,"status":0,"isNew":true,"isEternalOpen":false,"expireAt":0,"createdAt":at,"updatedAt":at,"lastStartedAt":at}));
        }
        let idx = existing.unwrap_or(rows(&after, "userQuest")?.len() - 1);
        let challenge = n(&after["userQuest"][idx], "challengeNum")?
            .checked_add(1)
            .context("narrative challenge count overflow")?;
        let progress = &mut after["userQuest"][idx];
        for (field, value) in [
            ("questPhase", json!(p)),
            ("clearNum", json!(i64::from(p == last))),
            ("challengeNum", json!(challenge)),
            ("isNew", json!(false)),
            ("updatedAt", json!(at)),
            ("lastStartedAt", json!(at)),
        ] {
            progress[field] = value;
        }
        let mut growth = Value::Null;
        if domain == "servant" {
            let (proposed, detail) =
                servant_quest_growth::apply(master, t, &after, key, at, &self.pin)?;
            after = proposed;
            growth = detail;
        } else if domain != "main-interlude" {
            let (proposed, detail) = starter_story_growth::apply(master, &after, key, at)?;
            after = proposed;
            growth = json!(detail);
        }
        if key == (1000822, 1) && domain == "pre-russia" {
            let flag = n(&after["userGame"][0], "tutorial1")?;
            let next = flag & !(1_i64 << 26);
            after["userGame"][0]["tutorial1"] = json!(next);
            if next != flag {
                after["userGame"][0]["updatedAt"] = json!(at);
            }
        }
        let routes = story_routes::save(
            master,
            &mut after,
            story_routes::Request {
                scope,
                quest: q,
                phase: p,
                choices,
                tutorial_completed: true,
                domain: if domain == "main-interlude" {
                    "interlude"
                } else if domain == "servant" {
                    "servant"
                } else {
                    "main"
                },
            },
        )?;
        let mut success = Value::Object(
            self.template
                .as_object()
                .context("native narrative result template")?
                .iter()
                .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
                .collect(),
        );
        for (k,v) in json!({"battleId":0,"battleResult":1,"freeShopIds":[],"returnRarePriShopIds":[],"oldUserGame":t["userGame"],"oldUserQuest":t["userQuest"],"oldUserSvt":t["userSvt"],"oldUserSvtCollection":t["userSvtCollection"],"oldUserEquip":[],"phaseClearQp":0,"originalPhaseClearQp":0,"friendshipExpBase":0}).as_object().context("native narrative success")? {success[k]=v.clone();}
        let display_domain = if historical::family(master, q).is_some() {
            "history"
        } else {
            domain
        };
        success["rewardInfos"]=json!(gifts.iter().filter(|g| visible_reward(display_domain,g,&delivery)).map(|g| json!({"type":g["type"],"objectId":g["objectId"],"num":g["num"],"userSvtId":0,"isNew":false,"isGetEffect":false,"limitCount":g["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null})).collect::<Vec<_>>());
        Ok((
            after,
            nxt,
            success,
            json!({"definition_sha256":model["definition_sha256"],"economy_profile":if self.boosted{"offline_boosted"}else{"canonical"},"economy_policy":if self.boosted{Some("offline-boosted-economy-v1")}else{None},"release":proof,"delivery":delivery,"growth":growth,"routes":routes,"narrative_AP":ap_detail,"battle_growth_granted":false,"heroine_policy":if key==(1000822,1){self.heroine.clone()}else{Value::Null}}),
        ))
    }
}

pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("story transition header")??)?;
    ensure!(
        header["source_master_sha256"] == pin,
        "story transition master differs"
    );
    let runtime = config
        .business
        .story_runtime
        .as_ref()
        .context("configure story runtime")?;
    let engines = [
        Engine::load(runtime, &pin, false)?,
        Engine::load(runtime, &pin, true)?,
    ];
    let mut refusals = Vec::new();
    let mut cases = 0;
    let mut admitted = 0;
    let mut completed = 0;
    let mut rejected = 0;
    let mut domains = BTreeMap::new();
    let check = |cases: usize, line: &str| -> Result<(String, bool, Option<Value>)> {
        let case: Value = serde_json::from_str(line)?;
        let selected = case["profile"].as_str().context("story economy profile")?;
        ensure!(
            ["canonical", "offline_boosted"].contains(&selected),
            "known story economy profile"
        );
        let engine = &engines[usize::from(selected == "offline_boosted")];
        let slot = n(&case, "slot")? as usize;
        let mut before = header["slots"][slot].clone();
        for (k, v) in case["overrides"]
            .as_object()
            .context("story fixture overrides")?
        {
            before[k] = v.clone();
        }
        let counts: BTreeMap<String, i64> =
            serde_json::from_value(header["counters"][slot].clone())?;
        let key = (
            case["key"][0].as_i64().context("story quest")?,
            case["key"][1].as_i64().context("story phase")?,
        );
        let at = n(&case, "at")?;
        let admission = engine.admit(&master, &before, &case["stage"], key, at);
        ensure!(
            admission.is_ok() == (case["admitted"] == true),
            "story admission differs case {cases} {key:?}: {admission:?}"
        );
        let mut refusal = None;
        let result = engine.complete(
            &master,
            &before,
            &counts,
            &case["stage"],
            Completion {
                key,
                choices: &case["choices"],
                at,
            },
        );
        if case["rejected"] == true {
            ensure!(
                result.is_err(),
                "expected narrative completion rejection {cases} {key:?}"
            );
            refusal = Some(
                json!({"key":key,"profile":selected,"slot":slot,"variant":case["variant"],"golden":case["reason"],"rust":format!("{:#}",result.err().context("missing rejection")?),"admission":case["admission_reason"],"unchanged":true}),
            );
        } else {
            let (after, nxt, mut success, _) =
                result.with_context(|| format!("story completion case {cases} {key:?}"))?;
            for name in rows(&case["expected"], "old_source_tables")? {
                let field = name.as_str().context("source old table field")?;
                let raw = field.strip_prefix("old").context("source old prefix")?;
                let table = format!("{}{}", raw[..1].to_ascii_lowercase(), &raw[1..]);
                ensure!(
                    success[field] == before[&table],
                    "native narrative old table differs {field}"
                );
                success
                    .as_object_mut()
                    .context("native success")?
                    .remove(field);
            }
            let changed: Map<_, _> = after
                .as_object()
                .context("narrative proposal")?
                .iter()
                .filter(|(k, v)| before.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let updates: BTreeMap<_, _> = nxt
                .iter()
                .filter(|(k, v)| counts.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            let deleted: Vec<_> = counts
                .keys()
                .filter(|k| !nxt.contains_key(*k))
                .cloned()
                .collect();
            let actual = json!({"changed":changed,"counter_updates":updates,"counter_deleted":deleted,"success":success,"old_source_tables":case["expected"]["old_source_tables"]});
            ensure!(
                actual == case["expected"],
                "story transition differs case {cases} {key:?}: {}",
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        Ok((
            case["domain"].as_str().context("story domain")?.to_owned(),
            admission.is_ok(),
            refusal,
        ))
    };
    // Keep the shared master and headers read-only. Limit queued JSON to one
    // small batch and reduce outcomes in source order for stable diagnostics.
    loop {
        let batch = lines
            .by_ref()
            .take(64)
            .collect::<std::io::Result<Vec<_>>>()?;
        if batch.is_empty() {
            break;
        }
        let start = cases;
        let width = batch
            .len()
            .div_ceil(workload::workers_with_default(batch.len(), 4));
        let outcomes = std::thread::scope(|scope| {
            let jobs = batch
                .chunks(width)
                .enumerate()
                .map(|(group, chunk)| {
                    let check = &check;
                    scope.spawn(move || {
                        chunk
                            .iter()
                            .enumerate()
                            .map(|(i, line)| check(start + group * width + i, line))
                            .collect::<Result<Vec<_>>>()
                    })
                })
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|job| job.join().expect("story worker"))
                .collect::<Result<Vec<_>>>()
        })?;
        for (domain, ok, refusal) in outcomes.into_iter().flatten() {
            cases += 1;
            admitted += usize::from(ok);
            *domains.entry(domain).or_insert(0) += 1;
            if let Some(reason) = refusal {
                rejected += 1;
                refusals.push(reason);
            } else {
                completed += 1;
            }
        }
    }
    ensure!(
        cases > 0 && completed > 0 && rejected > 0,
        "story transition positive and negative vectors required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"refusals":refusals,"admitted":admitted,"completed":completed,"rejected":rejected,"domains":domains,"single_decoded_master":true,"http_lifecycle_verified":false}),
    )
}

pub(super) fn interlude_release(
    master: &Value,
    t: &Value,
    scope: i64,
    key: (i64, i64),
    at: i64,
    replay: Option<&parallel_replay::Chapter>,
) -> Result<Value> {
    for name in ["userGame", "tblUserGame"] {
        ensure!(
            scope > 0 && rows(t, name)?.len() == 1 && t[name][0]["userId"] == scope,
            "interlude owner differs"
        );
    }
    ensure!(
        (1..i32::MAX as i64 + 1).contains(&at),
        "finite permanent story clock required"
    );
    let (q, p) = key;
    let war = quest_war::war(master, q)?.context("interlude chapter")?;
    ensure!(
        MI.contains(&war) && ![94050999, 94141299].contains(&q),
        "outside permanent personal story scope"
    );
    let mut progress = BTreeMap::new();
    let mut shops = BTreeMap::new();
    for r in rows(t, "userQuest")? {
        ensure!(
            r["userId"] == scope && progress.insert(n(r, "questId")?, r).is_none(),
            "unique owned interlude progress"
        );
    }
    for r in rows(t, "userShop")? {
        ensure!(
            r["userId"] == scope && shops.insert(n(r, "shopId")?, r).is_none(),
            "unique owned opening rights"
        );
    }
    let spots: BTreeMap<_, _> = rows(master, "mstSpot")?
        .iter()
        .map(|r| Ok((n(r, "id")?, n(r, "warId")?)))
        .collect::<Result<_>>()?;
    let mut quest_wars = BTreeMap::new();
    for quest in rows(master, "mstQuest")? {
        if let Some(war) = spots
            .get(&n(quest, "spotId")?)
            .filter(|war| MI.contains(war))
        {
            quest_wars.insert(n(quest, "id")?, *war);
        }
    }
    let mut offers = BTreeMap::new();
    for r in rows(master, "mstShop")?
        .iter()
        .filter(|r| r["purchaseType"] == 6 && r["payType"] == 10)
    {
        let wars: BTreeSet<_> = rows(r, "targetIds")?
            .iter()
            .filter_map(|v| v.as_i64())
            .filter_map(|id| quest_wars.get(&id).copied())
            .collect();
        for w in wars {
            ensure!(
                offers.insert(w, r).is_none(),
                "ambiguous story opening right"
            );
        }
    }
    ensure!(
        offers.len() == MI.len(),
        "complete eight-story opening rights required"
    );
    let offer = offers[&war];
    // Only the replay transaction supplies a chapter, after terminal and cursor admission.
    let chapter_ids = replay
        .map(|chapter| -> Result<_> {
            let ids = rows(&chapter.rule, "quest_ids")?;
            ensure!(
                chapter.rule["war_id"] == war && ids.contains(&json!(q)),
                "interlude replay chapter mismatch"
            );
            Ok(ids)
        })
        .transpose()?;
    let right = replay.is_some()
        || shops
            .get(&n(offer, "baseShopId")?)
            .is_some_and(|r| r["num"].as_i64().is_some_and(|v| v > 0));
    let quest = rows(master, "mstQuest")?
        .iter()
        .find(|r| r["id"] == q)
        .context("interlude quest")?;
    let excluded: BTreeSet<_> = rows(master, "mstQuestRelease")?
        .iter()
        .filter(|r| r["type"] == 27)
        .map(|r| n(r, "questId"))
        .collect::<Result<_>>()?;
    let is_excluded = |id: i64| {
        excluded.contains(&id) || [94050999, 94141299, 94071191, 94071192, 94071194].contains(&id)
    };
    ensure!(
        !is_excluded(q),
        "shared raids cannot enter permanent personal stories"
    );
    let mut observations = Vec::new();
    for r in rows(master, "mstQuestRelease")?
        .iter()
        .filter(|r| r["questId"] == q)
    {
        let kind = n(r, "type")?;
        let target = n(r, "targetId")?;
        let value = n(r, "value")?;
        let mut waived = false;
        let passed = match kind {
            1 | 46 if chapter_ids.is_some_and(|ids| !ids.contains(&json!(target))) => {
                waived = true;
                true
            }
            1 => {
                waived = is_excluded(target);
                waived
                    || progress.get(&target).is_some_and(|r| {
                        r["clearNum"].as_i64().is_some_and(|v| v > 0)
                            && r["status"].as_i64().unwrap_or(0) & 2 == 0
                            && r["expireAt"].as_i64().unwrap_or(0) == 0
                    })
            }
            2 => {
                ensure!(
                    [
                        94050905, 94050906, 94050907, 94050908, 94050909, 94050913, 94050914,
                        94050915, 94050916, 94050917, 94050918, 94050919, 94050921, 94050922,
                        94050923, 94050924, 94071905
                    ]
                    .contains(&target)
                        && rows(master, "mstItem")?
                            .iter()
                            .any(|i| i["id"] == target && i["type"] == 15),
                    "unreviewed interlude navigation item"
                );
                waived = true;
                true
            }
            35 => {
                replay.is_some()
                    || shops
                        .get(&target)
                        .is_some_and(|r| r["num"].as_i64().is_some_and(|v| v >= value.max(1)))
            }
            46 => progress.get(&target).is_some_and(|r| {
                r["clearNum"].as_i64().is_some_and(|v| v > 0)
                    || r["questPhase"].as_i64().is_some_and(|v| v >= value)
            }),
            12 => {
                waived = at >= n(quest, "closedAt")?;
                at >= n(quest, "openedAt")?
            }
            26 | 32 | 53 | 71 | 83 | 85 | 92 | 113 => {
                waived = true;
                true
            }
            _ => bail!("unreviewed permanent story release kind {kind}"),
        };
        observations.push(json!({"source":r,"satisfied":passed,"navigation_waived":waived}));
    }
    let mut body = json!({"version":"offline-main-interlude-permanent-navigation-v2-item-gates","war_id":war,"quest_id":q,"phase":p,"shop_id":offer["id"],"opening_right_owned":right,"predicate_value":right && observations.iter().all(|r| r["satisfied"]==true),"event_navigation_waived":observations.iter().any(|r| r["navigation_waived"]==true),"conditions":observations,"global_raid_state_created":false,"canonical_main_progress_modified":false});
    body["sha256"] = json!(digest(&lsg_crypto_codec::json_encode(&body)?));
    Ok(body)
}

// A present has no owned card ID until claimed. Replaying its detail with ID
// zero can strand the client in its persisted terminal reward screen.
fn boxed_card(gift: &Value, delivery: &Value) -> bool {
    gift["type"] == 1
        && delivery["grants"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|grant| {
                grant["row"]["giftType"] == 1 && grant["row"]["objectId"] == gift["objectId"]
            })
}

#[test]
fn pending_cards_are_shown_only_in_the_present_box() {
    let delivery = json!({"grants":[{"row":{"giftType":1,"objectId":123}}]});
    assert!(boxed_card(&json!({"type":1,"objectId":123}), &delivery));
    assert!(!boxed_card(&json!({"type":2,"objectId":123}), &delivery));
    assert!(!boxed_card(&json!({"type":1,"objectId":124}), &delivery));
}

fn visible_reward(domain: &str, g: &Value, delivery: &Value) -> bool {
    // Costume unlocks are already recorded in the collection. Archived
    // quests lack a live event context for the costume detail overlay.
    historical::can_display(domain, g)
        && !(domain == "servant" && g["type"] == 8)
        && !boxed_card(g, delivery)
}
#[test]
fn historical_costume_right_is_not_an_item_popup() {
    let delivery =
        json!({"costume_rights":{"rights":[{"granted":true,"gift":{"type":9,"objectId":712}}]}});
    let right = &delivery["costume_rights"]["rights"][0]["gift"];
    assert!(!visible_reward("history", right, &delivery));
    assert!(visible_reward(
        "history",
        &json!({"type":2,"objectId":2}),
        &delivery
    ));
    assert!(visible_reward("main", right, &delivery));
}

// Type 28 in both original and replay quest releases reads the global
// raid tables. Fresh accounts do not carry the archived snapshot. Match
// the fallback used by admission without persisting synthetic progress.
pub(super) fn project_raid_rows(view: &mut Value, fallback: &Value) -> Result<()> {
    for table in ["mstEventRaid", "totalEventRaid"] {
        for row in fallback[table]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["eventId"] == 80038 && r["day"].as_i64().is_some_and(|d| (1..=7).contains(&d))
            })
        {
            if view[table]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| r["eventId"] == row["eventId"] && r["day"] == row["day"])
            {
                continue;
            }
            if view[table].is_null() {
                view[table] = json!([]);
            }
            rows_mut(view, table)?.push(row.clone());
        }
    }
    Ok(())
}
#[test]
fn raid_projection_only_supplies_missing_personal_gates() -> Result<()> {
    let source = json!({"mstEventRaid":[{"eventId":80038,"day":1},{"eventId":80038,"day":8}],
        "totalEventRaid":[{"eventId":80038,"day":1,"totalDamage":20},{"eventId":80038,"day":7,"totalDamage":60},{"eventId":42,"day":2}]});
    let mut v = json!({"totalEventRaid":[{"eventId":80038,"day":1,"totalDamage":5}]});
    project_raid_rows(&mut v, &source)?;
    project_raid_rows(&mut v, &source)?;
    assert_eq!(
        v,
        json!({"mstEventRaid":[{"eventId":80038,"day":1}],"totalEventRaid":[{"eventId":80038,"day":1,"totalDamage":5},{"eventId":80038,"day":7,"totalDamage":60}]})
    );
    Ok(())
}
