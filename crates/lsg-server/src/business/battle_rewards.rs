//! Reward proposals from source-compiled effects and the frozen native party.
use super::*;
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64().with_context(|| format!("reward integer {k}"))
}
fn seal(mut v: Value) -> Result<Value> {
    v["policy_sha256"] = json!(digest(&lsg_crypto_codec::json_encode(&v)?));
    Ok(v)
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64() != Some(0.0),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
    }
}

pub(super) fn deliver(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    battle: &Value,
    frozen: &Value,
    drops: &battle_drops::Daily,
    at: i64,
) -> Result<(Value, Value)> {
    let expected_draw = if let Some(policy) = frozen.get("policy_json").and_then(Value::as_str) {
        battle_role_drops::Policy::read_frozen(policy)?.roll(n(battle, "seed")?)?
    } else {
        battle_drops::roll(&frozen["policy"], n(battle, "seed")?)?
    };
    ensure!(frozen["draw"] == expected_draw, "frozen daily loot differs");
    ensure!(
        frozen["reward_inventory_rule"] == "offline-nonfull-battle-reward-inventory-v1"
            || frozen.get("reward_inventory_rule").is_none()
                && battle["questId"] == quest_catalog::EMBER,
        "exact battle reward batch rule required"
    );
    let maximum = rows(master, "mstConstant")?
        .iter()
        .chain(master["mstConstantLong"].as_array().into_iter().flatten())
        .rev()
        .find(|r| r["name"] == "MAX_QP")
        .and_then(|r| r["value"].as_i64())
        .filter(|v| *v > 0)
        .context("maximum battle QP")?;
    let before = inventory_counts(master, tables)?;
    let limits = json!({"servant":tables["userGame"][0]["svtKeep"],"equip":tables["userGame"][0]["svtEquipKeep"]});
    let credit_qp = |tables: &mut Value, requested: i64| -> Result<i64> {
        ensure!(requested >= 0, "nonnegative phase/drop QP required");
        let game = &mut tables["userGame"][0];
        let current = n(game, "qp")?;
        ensure!((0..=maximum).contains(&current), "QP state outside cap");
        let granted = requested.min(maximum - current);
        if granted > 0 {
            game["qp"] = json!(current + granted);
            game["updatedAt"] = json!(at);
        }
        Ok(granted)
    };
    let phase = credit_qp(tables, n(&frozen["phase_qp"], "original_qp")?)?;
    if frozen.get("reward_inventory_rule").is_none()
        && battle["questId"] == quest_catalog::EMBER
        && n(&before, "servant")?
            .checked_add(27)
            .context("legacy inventory count overflow")?
            > n(&limits, "servant")?
    {
        let gifts = [json!({"type":1,"objectId":9770500,"num":27,"lv":1,"limitCount":0})];
        let origin = json!({"tables":tables,"counters":counters,"gifts":gifts,"chapter":false,"welfare_quest":true});
        let (after, counts, _, delivery) = story_delivery::issue(
            master,
            tables,
            counters,
            story_delivery::Request {
                scope: n(battle, "userId")?,
                key: (quest_catalog::EMBER, 1),
                at,
                gifts: &gifts,
                chapter: false,
                domain: "welfare",
                boosted: false,
                chapter_policy: None,
            },
        )?;
        *tables = after;
        *counters = counts;
        return Ok((
            json!([]),
            json!({"frozen":frozen,"delivered":gifts,"phase_qp_granted":phase,"welfare_delivery":delivery,"welfare_origin":origin}),
        ));
    }
    let gifts: Vec<_> = rows(&frozen["draw"], "drops")?
        .iter()
        .map(|r| r["gift"].clone())
        .collect();
    let cards: Vec<_> = gifts.iter().filter(|g| g["type"] == 1).cloned().collect();
    let reserved: Vec<_> = rows(&battle["battleInfo"], "userSvt")?
        .iter()
        .map(|r| n(r, "id"))
        .collect::<Result<_>>()?;
    let native = if cards.is_empty() {
        json!({"getSvts":[]})
    } else {
        present::grant_battle(master, tables, counters, &cards, at, &reserved)?
    };
    let mut instances = rows(&native, "getSvts")?.iter();
    let mut results = Vec::new();
    let mut gains = Vec::new();
    let mut transient = Vec::new();
    for gift in gifts {
        let kind = n(&gift, "type")?;
        let object = n(&gift, "objectId")?;
        let requested = n(&gift, "num")?;
        let alias = drops.gift_id(&gift)?;
        if kind == 16 {
            // The sealed role draw checks the transient policy. The client owns
            // collection and spending, so no inventory or result gift is issued.
            ensure!(
                frozen["policy_json"].is_string(),
                "battle item outside role draw"
            );
            transient.push(json!({"object_id":object,"wire_quantity":requested}));
            continue;
        }
        let mut ids = vec![0];
        let mut amount = if kind == 2 {
            historical::token_amount(
                master,
                n(battle, "questId")?,
                object,
                requested,
                frozen["phase_qp"]["economy_profile"] == "offline_boosted",
            )?
        } else {
            requested
        };
        if kind == 1 {
            ids = (0..requested)
                .map(|_| {
                    n(
                        instances.next().context("battle card reward missing")?,
                        "userSvtId",
                    )
                })
                .collect::<Result<_>>()?;
        } else if kind == 2 && object == 1 {
            let numerator = requested
                .checked_mul(1000 + n(&frozen["qp_bonus"], "bonus_per_mille")?)
                .context("QP bonus multiplication overflow")?;
            ensure!(numerator % 1000 == 0, "fractional QP rounding unverified");
            amount = credit_qp(tables, numerator / 1000)?;
        } else {
            ensure!(kind == 2, "ordinary daily gift type required");
            present::item_credit(master, tables, object, amount, at)?;
        }
        let mut gain = gift.clone();
        gain["num"] = json!(amount);
        gains.push(gain);
        for id in ids {
            results.push(json!({"mstGiftId":alias,"type":kind,"objectId":object,"num":if id==0{amount}else{1},"originalNum":if id==0{requested}else{1},"userSvtId":id,"isNew":false,"isGetEffect":false,"eventGroupId":0,"sellQp":0,"sellMana":0,"limitCount":0,"lv":0,"rarity":0,"isRateUp":amount>requested || object==1 && n(&frozen["qp_bonus"],"bonus_per_mille")?>0,"effectType":0,"isAdd":false}));
        }
    }
    ensure!(
        instances.next().is_none(),
        "unexpected extra battle card reward"
    );
    let after = inventory_counts(master, tables)?;
    let granted = json!({"servant":n(&after,"servant")?-n(&before,"servant")?,"equip":n(&after,"equip")?-n(&before,"equip")?});
    let mut detail = json!({"frozen":frozen,"delivered":gains,"phase_qp_granted":phase,"inventory_batch":{"version":"offline-nonfull-battle-reward-inventory-v1","before":before,"limits":limits,"granted":granted,"account_limits_changed":false,"storage_or_present_redirected":false}});
    if !transient.is_empty() {
        detail["transient_battle_items"] = json!({"wire_offered":transient,"client_collected_or_spent_count_verified":false,"permanent_inventory_credit":false});
    }
    Ok((json!(results), detail))
}
fn inventory_counts(master: &Value, tables: &Value) -> Result<Value> {
    let definitions: BTreeMap<_, _> = rows(master, "mstSvt")?
        .iter()
        .map(|r| Ok((n(r, "id")?, r)))
        .collect::<Result<_>>()?;
    let mut counts = [0_i64; 2];
    for row in rows(tables, "userSvt")? {
        if row["status"].as_i64().unwrap_or(0) & 4 != 0 {
            continue;
        }
        let definition = definitions
            .get(&n(row, "svtId")?)
            .context("reward inventory definition")?;
        match n(definition, "type")? {
            1 | 2 | 3 | 7 | 12 => counts[0] += 1,
            6 | 8 if n(definition, "flag")? & 4 == 0 => counts[1] += 1,
            _ => {}
        }
    }
    Ok(json!({"servant":counts[0],"equip":counts[1]}))
}

pub(super) fn compiled(
    master: &Value,
    runtime: &battle_runtime::Runtime,
    battle: &Value,
    phase: &Value,
    pin: &str,
) -> Result<(Value, Vec<Value>)> {
    compiled_bound(master, runtime, battle, phase, pin, false)
}
pub(super) fn compiled_bound(
    master: &Value,
    runtime: &battle_runtime::Runtime,
    battle: &Value,
    phase: &Value,
    pin: &str,
    grand_party_bound: bool,
) -> Result<(Value, Vec<Value>)> {
    // Free's retained Grand proof binds repo.phases from the canonical master;
    // Catalog phase observations are a separate encounter source.
    let phase = if battle_engine::pre_free(master, n(battle, "questId")?)?
        || battle_main::applies(master, n(battle, "questId")?)?
    {
        rows(master, "mstQuestPhase")?
            .iter()
            .find(|r| r["questId"] == battle["questId"] && r["phase"] == battle["questPhase"])
            .context("canonical Free reward phase")?
    } else {
        phase
    };
    let mut view = battle.clone();
    for slot in rows_mut(&mut view["battleInfo"]["myDeck"], "svts")? {
        rows_mut(slot, "userSvtEquipIds")?.retain(|v| *v != 0);
    }
    let battle = &view;
    let info = &battle["battleInfo"];
    let actors: BTreeMap<_, _> = rows(info, "userSvt")?
        .iter()
        .map(|r| Ok((n(r, "id")?, r)))
        .collect::<Result<_>>()?;
    ensure!(
        actors.len() == rows(info, "userSvt")?.len(),
        "duplicate reward actor"
    );
    let slots = rows(&info["myDeck"], "svts")?;
    let q = n(battle, "questId")?;
    let multi = historical::family(master, q).is_some()
        && event_party::president(q)
        && !rows(&info["myDeck"], "waveSvts")?.is_empty();
    if multi {
        event_party::wave_layout(&info["myDeck"], true)?;
    }
    ensure!(
        !slots.is_empty() && (multi || slots.len() <= 6),
        "bounded reward party required"
    );
    let mut used = BTreeSet::new();
    let mut positions = BTreeSet::new();
    let mut slot_ids = BTreeSet::new();
    let mut sources = Vec::new();
    let mut all_sources = Vec::new();
    let mut rate = 0_i64;
    let mut grand = Vec::new();
    for slot in slots {
        let id = n(slot, "id")?;
        let pos = n(slot, "initPos")?;
        ensure!(
            (multi || (1..=6).contains(&id) && (1..=6).contains(&pos) && positions.insert(pos))
                && slot_ids.insert(id),
            "duplicate or invalid reward party position"
        );
        let support = slot["isFollowerSvt"]
            .as_bool()
            .context("reward support flag")?;
        let refs = std::iter::once(n(slot, "userSvtId")?)
            .chain(
                rows(slot, "userSvtEquipIds")?
                    .iter()
                    .map(|v| v.as_i64().unwrap_or(-1)),
            )
            .collect::<Vec<_>>();
        for (index, ident) in refs.iter().enumerate() {
            ensure!(
                *ident > 0 && used.insert(*ident),
                "duplicate or invalid reward actor reference"
            );
            let actor = actors.get(ident).context("reward actor absent")?;
            let sid = n(actor, "svtId")?;
            let svt = rows(master, "mstSvt")?
                .iter()
                .find(|s| s["id"] == sid)
                .context("reward actor master absent")?;
            let native_npc = support
                && slot["npcSvtType"] == 1
                && matches!(slot["followerType"].as_i64(), Some(3 | 4))
                && master["npcSvtFollower"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| r["id"] == slot["npcSvtId"] && r["svtId"] == sid);
            ensure!(
                if index > 0 {
                    svt["type"] == 6
                } else {
                    matches!(svt["type"].as_i64(), Some(1 | 2))
                        || native_npc && matches!(svt["type"].as_i64(), Some(4 | 5))
                },
                "reward actor type differs"
            );
            let mut bindings = Vec::new();
            for num in 1..=3 {
                let skill = n(actor, &format!("skillId{num}"))?;
                if skill != 0 {
                    bindings.push((
                        if index > 0 {
                            "equipment"
                        } else {
                            "active_skill"
                        },
                        skill,
                        n(actor, &format!("skillLv{num}"))?,
                    ));
                }
            }
            for skill in actor["classPassive"].as_array().into_iter().flatten() {
                bindings.push((
                    "class_passive",
                    skill.as_i64().context("class passive skill")?,
                    1,
                ));
            }
            for (ids, lvs, kind) in [
                (
                    "appendPassiveSkillIds",
                    "appendPassiveSkillLvs",
                    "append_passive",
                ),
                ("addPassive", "addPassiveLvs", "additional_passive"),
            ] {
                let ids = actor[ids].as_array().map(Vec::as_slice).unwrap_or(&[]);
                let lvs = actor[lvs].as_array().map(Vec::as_slice).unwrap_or(&[]);
                ensure!(ids.len() == lvs.len(), "reward passive skill levels differ");
                for (skill, level) in ids.iter().zip(lvs) {
                    bindings.push((
                        kind,
                        skill.as_i64().context("passive skill")?,
                        level.as_i64().context("passive level")?,
                    ));
                }
            }
            for row in actor["classBoardAddPassiveSkills"]
                .as_array()
                .into_iter()
                .flatten()
            {
                bindings.push(("class_board", n(row, "id")?, n(row, "lv")?));
            }
            let extra = actor["addSkills"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if !extra.is_empty() {
                ensure!(
                    index > 0 && svt["type"] == 6,
                    "additional reward skill source unverified"
                );
                let mut numbers = BTreeSet::new();
                for row in extra {
                    ensure!(
                        row.as_object().is_some_and(|m| m.len() == 2)
                            && n(row, "num")? > 0
                            && numbers.insert(n(row, "num")?)
                            && n(row, "skillId")? > 0,
                        "additional reward skill schema differs"
                    );
                    bindings.push(("equipment", n(row, "skillId")?, 1));
                }
            }
            for (kind, skill, level) in bindings {
                for effect in &runtime.reward_effects(skill, level, support)? {
                    all_sources.push(json!({"source_kind":kind,"source_svt_id":sid,"slot_id":id,"init_pos":pos,"support":support,"effect":effect}));
                    if effect["function_type"] != 110 {
                        continue;
                    }
                    ensure!(
                        kind == "equipment"
                            && effect["category_id"] == 40205
                            && effect["target_type"] == 0
                            && effect["apply_target"] == 3,
                        "QP bonus source/target unverified"
                    );
                    for key in [
                        "condition",
                        "traits",
                        "trait_groups",
                        "quest_traits",
                        "function_values",
                        "function_script",
                        "skill_definition_script",
                        "skill_activation_traits",
                        "options",
                    ] {
                        ensure!(!truth(&effect[key]), "conditional QP effect unverified");
                    }
                    let script = &effect["skill_script"];
                    ensure!(
                        !truth(script)
                            || script
                                .as_object()
                                .is_some_and(|o| o.len() == 1 && o.contains_key("followerVals")),
                        "QP skill script unverified"
                    );
                    ensure!(
                        effect["follower_override_applied"] == json!(truth(script) && support),
                        "QP follower override differs"
                    );
                    ensure!(
                        effect["value_prefix"] == 2
                            && n(effect, "raw_rate_count")? >= 0
                            && (!truth(&effect["individuality_value"])),
                        "fixed/negative QP rate unverified"
                    );
                    rate = rate
                        .checked_add(n(effect, "raw_rate_count")?)
                        .context("QP rate overflow")?;
                    sources.push(json!({"source_kind":kind,"source_svt_id":sid,"slot_id":id,"init_pos":pos,"support":support,"effect":effect}));
                }
            }
        }
        let actor = actors[&n(slot, "userSvtId")?];
        if truth(&actor["grandSvt"]) {
            if grand_party_bound {
                ensure!(
                    !support && actor["grandSvt"] == 1 && refs.len() <= 4,
                    "unbound Grand actor"
                );
                let third = n(actor, "equipTargetId3")?;
                if third > 0 {
                    let ce = actors.get(&third).context("third Grand CE")?;
                    let mut bond = false;
                    for i in 1..=3 {
                        let skill = n(ce, &format!("skillId{i}"))?;
                        if skill != 0
                            && runtime
                                .reward_effects(skill, n(ce, &format!("skillLv{i}"))?, false)?
                                .iter()
                                .any(|e| e["function_type"] == 111)
                        {
                            bond = true;
                        }
                    }
                    ensure!(
                        refs.contains(&third) && bond,
                        "third Grand CE needs a bond effect"
                    );
                }
                continue;
            }
            ensure!(
                actor["grandSvt"] == 1
                    && refs.len() <= 2
                    && !truth(&slot["equipTarget2SkillChange"])
                    && !truth(&actor["grandClassBoardSquareIds"])
                    && !truth(&actor["addSkills"])
                    && matches!(actor["useGrandBoard"].as_i64(), Some(0 | 1)),
                "active Grand reward needs its policy"
            );
            grand.push(json!({"actor_id":actor["id"],"svt_id":actor["svtId"],"grandSvt":1,"useGrandBoard":actor["useGrandBoard"],"bound_equipment_ids":slot["userSvtEquipIds"]}));
        }
    }
    let limit = rows(master, "mstConstant")?
        .iter()
        .chain(master["mstConstantLong"].as_array().into_iter().flatten())
        .rev()
        .find(|r| r["name"] == "MAX_QP_DROP_UP_RATIO")
        .and_then(|r| r["value"].as_i64())
        .context("QP bonus limit")?;
    ensure!(rate < limit - 1000, "QP bonus cap boundary unverified");
    let mut policy = json!({"version":"ordinary-equipment-QP-exact-v1","master_sha256":pin,"battle_id":battle["id"],"user_id":battle["userId"],"quest_id":battle["questId"],"phase":battle["questPhase"],"setup_sha256":digest(&lsg_crypto_codec::json_encode(battle)?),"bonus_per_mille":rate,"sources":sources,"base_QP_affected":false,"fixed_additional_QP":0,"fractional_rounding":"reject","cap_semantics_verified":false,"campaigns_included":false,"client_bonus_display_verified":false});
    if !grand.is_empty() {
        ensure!(
            phase["script"] == json!({})
                || historical::family(master, q).is_some()
                    && phase["script"]
                        .as_object()
                        .is_some_and(|script| script.keys().all(|key| matches!(
                            key.as_str(),
                            "resultBgmId"
                                | "formationBgmId"
                                | "novoice"
                                | "fieldMotionId"
                                | "battleEffectId"
                                | "endVoiceOff"
                                | "nonStopEndBgm"
                                | "hintTitle"
                                | "hintMessage"
                                | "hintLeftIndent"
                                | "overwriteResultBgmCondIds"
                                | "overwriteResultBgmIds"
                        ))),
            "inactive Grand phase script requires reviewed adapter"
        );
        policy["inactive_Grand_context"] = json!({"version":"frozen-phase-inactive-Grand-single-CE-v1","quest_id":battle["questId"],"phase":battle["questPhase"],"phase_sha256":digest(&lsg_crypto_codec::json_encode(phase)?),"phase_Grand_key_absent":true,"retained_Grand_actors":grand,"extra_Grand_equipment_bound":false,"actor_or_account_modified":false,"active_Grand_rewards_supported":false,"native_gate_method_sha256":{"20348":"e4e868ec95574318fdad4de3cbabbed5ad7d48a38f93ede8be5501c0ad83e246","15434":"dc95d568b9577844ef7227ff13e8c53cfda62e25aa07ce70b6b4a44b524da3eb"}});
    }
    Ok((seal(policy)?, all_sources))
}
