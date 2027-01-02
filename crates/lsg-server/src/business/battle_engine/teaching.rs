//! Four source-bound tutorial phases. Ordinary main never enters this branch.
use super::*;
pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let mut engine = Engine::load(
        &config
            .validation
            .evidence
            .join("battle-runtime.private.json"),
        &master,
        &pin,
        false,
    )?;
    let catalog = summon_rules::Catalog::load(
        config
            .business
            .summon_catalog
            .as_ref()
            .context("teaching summon catalog")?,
        &pin,
    )?;
    let mut flows = BTreeMap::new();
    let mut receipts = BTreeMap::new();
    let mut counts = BTreeMap::<String, usize>::new();
    let mut header = false;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        if case["kind"] == "header" {
            ensure!(
                !header
                    && case["source_master_sha256"] == pin
                    && case["source_slots"] == 4
                    && case["models"] == 4,
                "teaching source coverage header"
            );
            header = true;
            continue;
        }
        let key = (
            case["slot"].as_u64().context("teaching source slot")?,
            case["profile"]
                .as_str()
                .context("teaching profile")?
                .to_owned(),
        );
        ensure!(
            key.0 < 4 && ["canonical", "offline_boosted"].contains(&key.1.as_str()),
            "teaching source identity"
        );
        if let Some(prior) = flows.get(&key) {
            ensure!(
                prior == &json!([case["before"], case["counters"], case["stage"]]),
                "teaching source flow is discontinuous"
            );
        } else {
            ensure!(
                case["kind"] == "signup"
                    && case["stage"]["registered"] == true
                    && case["stage"]["signed_up"] == false,
                "teaching flow must begin with actual signup"
            );
        }
        engine.boosted = key.1 == "offline_boosted";
        let mut tables = case["before"].clone();
        let mut counters: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
        let mut stage = case["stage"].clone();
        let fields = case["fields"].as_object().context("teaching fields")?;
        let at = case["at"].as_i64().context("teaching clock")?;
        let kind = case["kind"].as_str().context("teaching operation")?;
        let success = match kind {
            "signup" => {
                account::signup(&master, &mut tables, at)?;
                stage["signed_up"] = json!(true);
                json!({})
            }
            "setup" | "main_setup" => {
                let q = number(fields, "questId")?;
                let request = Setup {
                    fields,
                    at,
                    seed: if kind == "main_setup" { 5 } else { q - 999999 },
                    selection: case.get("selection"),
                };
                let meta = if kind == "main_setup" {
                    engine.setup(&master, &mut tables, &mut counters, request)?
                } else {
                    engine.setup_teaching(
                        &master,
                        &mut tables,
                        &mut counters,
                        &mut stage,
                        request,
                    )?
                };
                let receipt: Value = serde_json::from_str(
                    meta.get(&format!("a23:battle:{}:rewards", tables["battle"][0]["id"]))
                        .context("teaching frozen receipt")?,
                )?;
                receipts.insert(key.clone(), receipt);
                json!({})
            }
            "win" => engine.win_teaching(
                &master,
                &mut tables,
                &mut counters,
                &mut stage,
                Settlement {
                    report: &case["fields"],
                    receipt: receipts.get(&key).context("preceding teaching setup")?,
                    at,
                },
            )?,
            "main_win" => {
                let result = engine.win(
                    &master,
                    &mut tables,
                    &mut counters,
                    Settlement {
                        report: &case["fields"],
                        receipt: receipts.get(&key).context("post-teaching main receipt")?,
                        at,
                    },
                )?;
                ensure!(
                    result["originalPhaseClearQp"]
                        .as_i64()
                        .is_some_and(|v| v > 0),
                    "post-teaching main cannot use zero-QP tutorial rewards"
                );
                result
            }
            "gacha" => {
                let tape = rows(&case["detail"], "tape")?;
                let mut cursor = 0;
                let result = tutorial_gacha::draw(
                    &master,
                    &catalog,
                    &mut tables,
                    &mut counters,
                    fields,
                    at,
                    &mut |stop| {
                        let pair = tape.get(cursor).context("teaching RNG tape exhausted")?;
                        cursor += 1;
                        ensure!(pair[0].as_u64() == Some(stop), "teaching RNG bound differs");
                        pair[1].as_u64().context("teaching integer roll")
                    },
                )?;
                ensure!(cursor == tape.len(), "unused teaching RNG tape");
                result
            }
            "flag" => {
                ensure!(
                    counters.get("tutorial:gacha101:draws") == Some(&1),
                    "actual tutorial draw required"
                );
                account::edit(&master, &mut tables, "/tutorial/set", fields, at)?;
                json!({})
            }
            "deck" => {
                ensure!(
                    counters.get("tutorial:gacha101:draws") == Some(&1)
                        && n(&tables["userGame"][0], "tutorial1")? & 2 != 0,
                    "actual draw and flag before teaching deck"
                );
                account::edit(&master, &mut tables, "/deck/setup", fields, at)?;
                stage["teaching_deck_saved"] = json!(true);
                json!({})
            }
            "follower" => {
                teaching_support::place_front(&mut tables, &mut counters, &stage, fields)?;
                json!({})
            }
            _ => bail!("unknown teaching vector operation"),
        };
        let actual = json!({"tables":tables,"counters":counters,"stage":stage,"success":success});
        let expected = json!({"tables":case["expected"],"counters":case["expected_counters"],"stage":case["expected_stage"],"success":case["success"]});
        if actual != expected {
            std::fs::write(
                config
                    .validation
                    .evidence
                    .join("teaching-difference.private.json"),
                serde_json::to_vec(
                    &json!({"kind":kind,"slot":key.0,"profile":key.1,"actual":actual,"expected":expected}),
                )?,
            )?;
            bail!(
                "teaching {kind} differs slot {} profile {}: {}",
                key.0,
                key.1,
                first_difference(&actual, &expected, "$").unwrap_or_default()
            );
        }
        flows.insert(key, json!([tables, counters, stage]));
        *counts.entry(kind.to_owned()).or_default() += 1;
    }
    ensure!(
        header
            && flows.len() == 8
            && counts.get("setup") == Some(&32)
            && counts.get("win") == Some(&32)
            && ["signup", "gacha", "flag", "deck", "main_setup", "main_win"]
                .iter()
                .all(|k| counts.get(*k) == Some(&8))
            && flows.values().all(|v| v[2]["completed"] == true
                && v[0]["userGame"][0]["tutorial1"]
                    .as_i64()
                    .is_some_and(|f| f & 4 != 0)),
        "complete four-stage dual-profile four-slot teaching flow required"
    );
    Ok(
        json!({"passed":true,"counts":counts,"flows":flows.len(),"source_slots":4,"teaching_phases":4,"single_decoded_master":true,"HTTP_proven":false}),
    )
}
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("teaching integer {k}"))
}
pub(crate) fn applies(q: i64, p: i64) -> bool {
    (1000000..=1000003).contains(&q) && p == 1
}
// Only an admitted parallel transaction may use the introductory
// encounter models after tutorial completion.
fn replay_intro(stage: &Value, q: i64, p: i64) -> bool {
    let ticket = &stage["active_parallel_replay"];
    stage["completed"] == true && ticket["quest_id"] == q && ticket["phase"] == p && applies(q, p)
}

impl Engine {
    pub(crate) fn teaching_key(q: i64, p: i64) -> bool {
        applies(q, p)
    }
    pub(crate) fn win_teaching(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        stage: &mut Value,
        request: Settlement<'_>,
    ) -> Result<Value> {
        let Settlement {
            report,
            receipt,
            at,
        } = request;
        let battle = rows(tables, "battle")?
            .first()
            .context("active teaching battle")?
            .clone();
        let q = n(&battle, "questId")?;
        let replay = replay_intro(stage, q, n(&battle, "questPhase")?);
        ensure!(
            applies(q, n(&battle, "questPhase")?)
                && receipt["domain"] == "teaching"
                && (receipt["parallel_replay_rewards"] == true) == replay
                && (replay || (stage["completed"] == false && stage["signed_up"] == true)),
            "frozen teaching stage"
        );
        ensure!(
            receipt["setup_sha256"] == digest(&lsg_crypto_codec::json_encode(&battle)?)
                && report["battleResult"] == 1
                && report["winResult"] == 1
                && n(report, "elapsedTurn")? > 0
                && report["reachedWave"].as_u64()
                    == Some(rows(&battle["battleInfo"], "enemyDeck")?.len() as u64),
            "complete frozen teaching victory required"
        );
        let mut success = self.snapshot(tables, report)?;
        if let Some(index) = receipt.get("recommendSupportIdx") {
            success["recommendSupportIdx"] = index.clone();
        }
        let model = self.runtime.teaching_model(q)?;
        let entry = self.runtime.encounter("pre-russia", q, 1, 0)?;
        ensure!(
            receipt["AP_policy"] == model["AP_policy"],
            "teaching AP policy changed"
        );
        let quote = self.teaching_quote(master, tables, q, n(&battle, "createdAt")?)?;
        ensure!(
            receipt["AP_quote"] == json!(quote),
            "frozen teaching AP quote differs"
        );
        battle_main::validate_narrative((q, 1), rows(model, "narrative_links")?, entry)?;
        let boosted = frozen_boosted(receipt)?;
        let old = rows(tables, "userQuest")?
            .iter()
            .find(|r| r["questId"] == q)
            .context("started teaching progress")?
            .clone();
        let last = rows(master, "mstQuestPhase")?
            .iter()
            .filter(|r| r["questId"] == q)
            .filter_map(|r| r["phase"].as_i64())
            .max()
            .context("last teaching phase")?;
        let gifts = clear_gifts(master, entry, &old, 1, last)?;
        let gifts = if replay {
            parallel_replay::rewards::gifts(master, &gifts, true)?.0
        } else {
            gifts
        };
        let mut display = Vec::new();
        let mut support_sources = Vec::new();
        if q != 1000000 {
            let (_, sources) = battle_rewards::compiled(
                master,
                &self.runtime,
                &battle,
                &entry["phase"],
                &self.pin,
            )?;
            let gains = battle_progression::gains(
                master, &battle, entry, &sources, boosted, None, &self.pin,
            )?;
            support_sources = sources;
            let payable = battle_main::payable(&model["AP_policy"], quote.as_ref())?;
            tables["userGame"][0] =
                quest_ap::apply(&tables["userGame"][0], at, 300, &payable, "victory")?.0;
            let awards = battle_progression::apply(master, tables, &battle, &gains, at)?;
            // The rank-ten card and coin bundle also belongs to standard accounts.
            {
                for award in awards.into_iter().filter(|r| boosted || r["rank"] == 10) {
                    let mut gift = award["gift"].clone();
                    let rank = n(&award, "rank")?;
                    if gift["type"] == 2 && gift["objectId"] == 2 {
                        let rate = if (6..=9).contains(&rank) {
                            10
                        } else if (11..=15).contains(&rank) {
                            5
                        } else {
                            1
                        };
                        gift["num"] = json!(
                            n(&gift, "num")?
                                .checked_mul(rate)
                                .context("teaching bond gift overflow")?
                        );
                    }
                    let native =
                        present::grant(master, tables, counters, std::slice::from_ref(&gift), at)?;
                    let ids: Vec<_> = rows(&native, "getSvts")?
                        .iter()
                        .map(|r| r["userSvtId"].clone())
                        .collect();
                    let ids = if ids.is_empty() { vec![json!(0)] } else { ids };
                    for id in ids {
                        display.push(json!({"type":gift["type"],"objectId":gift["objectId"],"num":if id==0 {gift["num"].clone()} else {json!(1)},"userSvtId":id,"isNew":false,"isGetEffect":false,"limitCount":gift["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
                    }
                }
            }
        } else {
            ensure!(
                entry["phase"]["playerExp"] == 0
                    && entry["phase"]["friendshipExp"] == 0
                    && battle["battleInfo"]["userEquipId"] == 0,
                "dream battle has no owned gains"
            );
        }
        tables["userGame"][0]["updatedAt"] = json!(at);
        let progress = rows_mut(tables, "userQuest")?
            .iter_mut()
            .find(|r| r["questId"] == q)
            .context("teaching progress")?;
        progress["questPhase"] = json!(n(progress, "questPhase")?.max(1));
        progress["clearNum"] = json!(
            n(progress, "clearNum")?
                .checked_add(i64::from(last == 1))
                .context("teaching clear overflow")?
        );
        progress["isNew"] = json!(false);
        progress["status"] = json!(0);
        progress["updatedAt"] = json!(at);
        if !gifts.is_empty() {
            let (after, counts, infos) = progress_clear(
                self.private_boosted,
                master,
                tables.clone(),
                counters,
                story_delivery::Request {
                    scope: n(&battle, "userId")?,
                    key: (q, 1),
                    at,
                    gifts: &gifts,
                    chapter: false,
                    domain: "main",
                    boosted,
                    chapter_policy: None,
                },
            )?;
            *tables = after;
            *counters = counts;
            display.extend(infos);
        }
        if q == 1000003
            && battle["followerId"] == teaching_support::WRAPPER
            && battle["followerType"] == 3
        {
            teaching_support::award(master, tables, &battle, at)?;
        } else if matches!(battle["followerType"].as_i64(), Some(1..=4)) {
            battle_support::award(master, tables, &battle, &support_sources, at)?;
        }
        if !replay && q == 1000003 {
            tutorial_completion::complete(tables, counters, stage)?;
        }
        success["phaseClearQp"] = json!(0);
        success["originalPhaseClearQp"] = json!(0);
        success["friendshipExpBase"] =
            json!(n(&entry["phase"], "friendshipExp")? * if boosted { 5 } else { 1 });
        success["rewardInfos"] = json!(display);
        *counters = self.post_missions.record(
            tables,
            counters,
            &battle,
            at,
            &post_battle_missions::Policy::enemy_ids(&battle)?,
            &[],
        )?;
        tables["battle"] = json!([]);
        if let Some(stage) = stage.as_object_mut() {
            stage.remove("active_ap_quote");
            stage.remove("active_economy");
        }
        battle_snapshot::project(&mut success, tables, &battle)?;
        Ok(success)
    }
    fn teaching_quote(
        &self,
        master: &Value,
        tables: &Value,
        q: i64,
        at: i64,
    ) -> Result<Option<Value>> {
        if q == 1000000 {
            return Ok(None);
        }
        let model = self.runtime.teaching_model(q)?;
        let quest = rows(master, "mstQuest")?
            .iter()
            .find(|r| r["id"] == q)
            .context("teaching quest source")?;
        ensure!(
            rows(tables, "userQuest")?
                .iter()
                .any(|r| r["questId"] == q && r["clearNum"] == 0),
            "teaching quote requires first play"
        );
        let mut value = battle_main::source_quote(
            master,
            tables,
            quest,
            &model["AP_policy"],
            (q, 1),
            (at, n(&tables["userGame"][0], "userId")?),
            &self.ap_quote_source_pin,
        )?;
        value["version"] = json!("offline-new-tutorial-source-AP-v1");
        Ok(Some(value))
    }
    pub(crate) fn setup_teaching(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        stage: &mut Value,
        request: Setup<'_>,
    ) -> Result<BTreeMap<String, String>> {
        let Setup {
            fields,
            at,
            seed,
            selection,
        } = request;
        validate(fields)?;
        let q = number(fields, "questId")?;
        let p = number(fields, "questPhase")?;
        let replay = replay_intro(stage, q, p);
        ensure!(
            applies(q, p)
                && (replay || (stage["signed_up"] == true && stage["completed"] == false))
                && rows(tables, "battle")?.is_empty(),
            "idle signed-up teaching stage required"
        );
        ensure!(
            !rows(tables, "userQuest")?
                .iter()
                .any(|r| r["questId"] == q && r["questPhase"].as_i64().is_some_and(|v| v >= 1)),
            "teaching phase already completed"
        );
        if q > 1000000 {
            ensure!(rows(tables,"userQuest")?.iter().any(|r|r["questId"] == q-1 && r["clearNum"].as_i64().is_some_and(|v|v>0)),"previous actual teaching victory required");
        }
        if !replay && q == 1000003 {
            ensure!(
                n(&tables["userGame"][0], "tutorial1")? & 2 != 0
                    && stage["teaching_deck_saved"] == true,
                "tutorial summon flag and saved formation required"
            );
        }
        for key in ["itemId", "boostId", "campaignItemId", "restartWave"] {
            ensure!(
                number(fields, key)? == 0,
                "unsupported teaching selector/consumable"
            );
        }
        // The four tutorial phases have no selectable combat variant. The
        // native caller may use -1 for an unset selector. Neither spelling
        // changes the catalog coordinate or requests a different encounter.
        for key in ["enemySelect", "questSelect"] {
            ensure!(
                matches!(number(fields, key)?, -1 | 0),
                "teaching variant not available"
            );
        }
        ensure!(
            array_field(fields, "routeSelect")?.is_empty()
                && array_field(fields, "useRewardAddItemIds")?.is_empty(),
            "teaching branch/reward item"
        );
        let npc_support = teaching_support::selected(fields, stage);
        if let Some(selected) = selection {
            ensure!(
                !npc_support && q != 1000000,
                "temporary or dream support cannot be replaced"
            );
            battle_support::validate_request(selected, fields)?;
        } else {
            for key in [
                "followerId",
                "followerType",
                "followerClassId",
                "followerSupportDeckId",
            ] {
                ensure!(
                    number(fields, key)?
                        == if npc_support && key == "followerId" {
                            teaching_support::WRAPPER
                        } else if npc_support && key == "followerType" {
                            3
                        } else {
                            0
                        },
                    "teaching follower source required"
                );
            }
        }
        let game = &tables["userGame"][0];
        let scope = n(game, "userId")?;
        ensure!(
            [0, n(game, "activeDeckId")?].contains(&number(fields, "activeDeckId")?)
                && if replay {
                    let equip = number(fields, "userEquipId")?;
                    equip == 0 || rows(tables, "userEquip")?.iter().any(|r| r["id"] == equip)
                } else if q == 1000000 {
                    number(fields, "userEquipId")? == 0
                } else {
                    [0, 1].contains(&number(fields, "userEquipId")?)
                },
            "teaching deck/equipment selector"
        );
        let model = self.runtime.teaching_model(q)?;
        let entry = self.runtime.encounter("pre-russia", q, 1, 0)?;
        self.runtime.phase_resource_proof("pre-russia", q, 1, 0)?;
        battle_main::validate_narrative((q, 1), rows(model, "narrative_links")?, entry)?;
        let template = self.runtime.setup_template();
        let party = battle_party::Party::new(master, &self.pin);
        let mut fragment = if q == 1000000 {
            model["dream_party"].clone()
        } else {
            party.native(template, tables, at, selection)?
        };
        if npc_support {
            teaching_support::append(master, model, template, tables, &mut fragment)?;
        }
        self.runtime
            .check_resources(&party.resources(rows(&fragment, "userSvt")?)?)?;
        let mut battle = Value::Object(
            template
                .as_object()
                .context("teaching template")?
                .iter()
                .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
                .collect(),
        );
        let mut info: Map<String, Value> = template["battleInfo"]
            .as_object()
            .context("teaching info")?
            .iter()
            .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
            .collect();
        info.extend(fragment.as_object().context("teaching party")?.clone());
        info.insert(
            "dataVer".into(),
            fields
                .get("dataVer")
                .cloned()
                .context("teaching data version")?,
        );
        info.insert(
            "appVer".into(),
            fields
                .get("appVer")
                .cloned()
                .context("teaching app version")?,
        );
        info.insert("deckNo".into(), json!(1));
        battle["battleInfo"] = json!(info);
        battle =
            battle_components::populate_ordinary(&battle, &entry["definition"], &entry["quest"])?;
        for key in [
            "followerId",
            "followerType",
            "followerClassId",
            "followerSupportDeckId",
        ] {
            battle[key] = json!(number(fields, key)?);
        }
        if let Some(selected) = selection {
            battle["followerType"] = selected["follower_type"].clone();
        }
        ensure!(
            (1..=i32::MAX as i64).contains(&seed)
                && counters
                    .get(&format!("tutorial:seed:{seed}"))
                    .copied()
                    .unwrap_or(0)
                    == 0,
            "bounded unique teaching seed"
        );
        let sequence = counters
            .get("tutorial:battle_id")
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .context("teaching battle id exhausted")?;
        let id = 802000000000000_i64
            .checked_add(sequence)
            .context("teaching battle id overflow")?;
        for (key, value) in [
            ("id", id),
            ("userId", scope),
            ("createdAt", at),
            ("seed", seed),
        ] {
            battle[key] = json!(value);
        }
        battle["questFlag"] = entry["phase"]
            .get("flag")
            .unwrap_or(&entry["quest"]["flag"])
            .clone();
        let difficulty = battle_display::difficulty(&mut battle, &self.difficulty)?;
        if model["AP_policy"]["consume_at"] == "setup" {
            ap::spend(
                &mut tables["userGame"][0],
                at,
                n(&model["AP_policy"], "base_cost")?,
                300,
                true,
            )?;
        }
        let quests = rows_mut(tables, "userQuest")?;
        ensure!(
            quests.iter().filter(|r| r["questId"] == q).count() <= 1,
            "duplicate teaching progress"
        );
        if !quests.iter().any(|r| r["questId"] == q) {
            quests.push(json!({"userId":scope,"questId":q,"questPhase":0,"clearNum":0,"challengeNum":0,"status":0,"isNew":true,"isEternalOpen":false,"expireAt":0,"createdAt":at,"updatedAt":at,"lastStartedAt":at}));
        }
        let progress = quests
            .iter_mut()
            .find(|r| r["questId"] == q)
            .context("teaching progress")?;
        progress["challengeNum"] = json!(
            n(progress, "challengeNum")?
                .checked_add(1)
                .context("teaching challenge overflow")?
        );
        progress["lastStartedAt"] = json!(at);
        progress["updatedAt"] = json!(at);
        let quote = self.teaching_quote(master, tables, q, at)?;
        if let Some(value) = &quote {
            stage["active_ap_quote"] = value.clone();
        }
        if self.boosted {
            stage["active_economy"] = json!({"economy_profile":"offline_boosted","economy_policy":"offline-boosted-economy-v1"});
        }
        let mut qp = json!({"original_qp":0});
        if self.boosted {
            qp["economy_profile"] = json!("offline_boosted");
            qp["economy_policy"] = json!("offline-boosted-economy-v1");
        }
        let mut receipt = json!({"domain":"teaching","AP_policy":model["AP_policy"],"AP_quote":quote,"setup_sha256":digest(&lsg_crypto_codec::json_encode(&battle)?),"frozen":{"phase_qp":qp}});
        if replay {
            receipt["parallel_replay_rewards"] = json!(true);
        }
        if let Some(index) = selection.and_then(|s| s["recommendation"].get("idx")) {
            receipt["recommendSupportIdx"] = index.clone();
        }
        if let Some(policy) = difficulty {
            receipt["difficulty"] = policy;
        }
        let (binding, pin) = command_spells::setup_binding(&battle)?;
        let meta = BTreeMap::from([
            (binding, pin),
            (
                battle_control::coordinate_key(id),
                serde_json::to_string(&json!([q, 1]))?,
            ),
            (
                format!("a23:battle:{id}:rewards"),
                serde_json::to_string(&receipt)?,
            ),
        ]);
        tables["battle"] = json!([battle]);
        counters.insert(format!("tutorial:seed:{seed}"), 1);
        counters.insert("tutorial:battle_id".into(), sequence);
        Ok(meta)
    }
}
