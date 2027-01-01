//! Integer EXP and bond gains for the ordinary permanent battle context.
use super::*;
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("progression integer {k}"))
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
fn traits(actor: &Value, required: &Value, all: bool) -> Result<bool> {
    let required = required.as_array().context("trait predicate list")?;
    let present: BTreeSet<_> = actor
        .as_array()
        .context("actor trait list")?
        .iter()
        .map(|v| v.as_i64().context("actor trait integer"))
        .collect::<Result<_>>()?;
    let values: Vec<_> = required
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|v| *v != 0)
                .context("nonzero predicate trait")
        })
        .collect::<Result<_>>()?;
    if values.is_empty() {
        return Ok(true);
    }
    if present.is_empty() {
        return Ok(false);
    }
    let positive: Vec<_> = values
        .iter()
        .filter(|v| **v > 0)
        .map(|v| present.contains(v))
        .collect();
    let negative: Vec<_> = values
        .iter()
        .filter(|v| **v < 0)
        .map(|v| present.contains(&(-*v)))
        .collect();
    let combine = |v: &[bool]| {
        if all {
            v.iter().all(|v| *v)
        } else {
            v.iter().any(|v| *v)
        }
    };
    Ok((positive.is_empty() || combine(&positive)) && (negative.is_empty() || !combine(&negative)))
}
fn scaled(base: i64, rate: i64, flat: i64) -> Result<i64> {
    ensure!(
        base >= 0 && rate >= 0 && flat >= 0,
        "nonnegative reward gains required"
    );
    base.checked_mul(1000_i64.checked_add(rate).context("rate overflow")?)
        .and_then(|n| n.checked_div(1000))
        .and_then(|n| n.checked_add(flat))
        .context("integer reward gain overflow")
}

pub(super) fn apply(
    master: &Value,
    tables: &mut Value,
    battle: &Value,
    gains: &Value,
    at: i64,
) -> Result<Vec<Value>> {
    ensure!(
        at > 0 && rows(tables, "userGame")?.len() == 1,
        "one progression account required"
    );
    let constants: BTreeMap<_, _> = rows(master, "mstConstant")?
        .iter()
        .filter_map(|r| Some((r["name"].as_str()?, r["value"].as_i64()?)))
        .collect();
    let maximum = *constants.get("MAX_USER_LV").context("master level cap")?;
    let rules: BTreeMap<_, _> = rows(master, "mstUserExp")?
        .iter()
        .map(|r| Ok((n(r, "lv")?, r)))
        .collect::<Result<_>>()?;
    let mut game = tables["userGame"][0].clone();
    let original_game = game.clone();
    let mut level = n(&game, "lv")?;
    let exp = n(&game, "exp")?;
    ensure!(
        (1..=maximum).contains(&level),
        "master level outside preserved cap"
    );
    let mut unlocked = BTreeSet::new();
    let mut unlocked_max = maximum;
    for (lv, rule) in &rules {
        if n(rule, "condType")? == 0 || *lv < level {
            continue;
        }
        ensure!(
            rule["condType"] == 113 && rule["condNum"] == 0,
            "master level condition unsupported"
        );
        let releases = pack::group(master, "mstCommonRelease", n(rule, "condId")?)?;
        ensure!(
            releases.len() == 1,
            "compound master level release unsupported"
        );
        let r = &releases[0];
        ensure!(
            r["condGroup"] == 0 && r["priority"] == 0 && r["condType"] == 1 && r["condNum"] == 0,
            "master level release shape unsupported"
        );
        let quests: Vec<_> = rows(tables, "userQuest")?
            .iter()
            .filter(|q| q["questId"] == r["condId"])
            .collect();
        ensure!(quests.len() <= 1, "duplicate master level unlock quest");
        let passed = if let Some(q) = quests.first() {
            ensure!(
                q["userId"] == game["userId"] && n(q, "clearNum")? >= 0 && q["status"] == 0,
                "invalid master level unlock quest"
            );
            n(q, "clearNum")? > 0
        } else {
            false
        };
        if passed {
            unlocked.insert(*lv);
        } else {
            unlocked_max = *lv - 1;
            break;
        }
    }
    ensure!(
        unlocked_max >= level,
        "saved master level exceeds unlocked cap"
    );
    let threshold =
        |lv: i64| -> Result<i64> { n(rules.get(&lv).context("master EXP curve row")?, "exp") };
    let lower = if level > 1 { threshold(level - 1)? } else { 0 };
    let cap = threshold(maximum - 1)?;
    ensure!(
        exp >= lower && exp <= cap && (level == maximum || exp < threshold(level)?),
        "master EXP/rank disagreement"
    );
    let gain = n(gains, "master_exp")?;
    ensure!(gain >= 0, "nonnegative master EXP gain");
    let total = exp
        .checked_add(gain)
        .context("master EXP overflow")?
        .min(cap);
    let mut maxima = Vec::new();
    while level < maximum && total >= threshold(level)? {
        let target = rules
            .get(&(level + 1))
            .context("target master level rule")?;
        let unconditional = ["condType", "condId", "condNum"]
            .iter()
            .all(|k| target[*k] == 0);
        ensure!(
            (unconditional || unlocked.contains(&(level + 1))) && level < unlocked_max,
            "target master level locked"
        );
        for (field, delta) in [
            ("actMax", "addActMax"),
            ("friendKeep", "addFriendMax"),
            ("costMax", "addCostMax"),
        ] {
            game[field] = json!(
                n(&game, field)?
                    .checked_add(n(target, delta)?)
                    .context("master capacity overflow")?
            );
        }
        maxima.push(n(&game, "actMax")?);
        level += 1;
    }
    game["lv"] = json!(level);
    game["exp"] = json!(total);
    if !maxima.is_empty() {
        let initial = ap::status(&original_game, at, 300)?;
        ensure!(
            original_game["carryOverActPoint"] == 0 || initial["base"] == original_game["actMax"],
            "hidden carried AP level-up unsupported"
        );
        let mut previous = n(&initial, "total")?;
        let mut old_max = n(&original_game, "actMax")?;
        for maximum in maxima {
            ensure!(
                maximum >= old_max
                    && maximum <= i32::MAX as i64
                    && previous <= i32::MAX as i64 - maximum,
                "level AP representation overflow"
            );
            game["actMax"] = json!(maximum);
            game["actRecoverAt"] = json!(at);
            game["carryOverActPoint"] = json!(previous);
            game["updatedAt"] = json!(at);
            previous += maximum;
            old_max = maximum;
        }
    }
    if total != exp {
        game["updatedAt"] = json!(at);
    }
    tables["userGame"] = json!([game]);
    let eid = battle["battleInfo"]["userEquipId"].clone();
    let equipment = rows_mut(tables, "userEquip")?;
    ensure!(
        equipment.iter().filter(|r| r["id"] == eid).count() == 1,
        "selected progression equipment missing or duplicated"
    );
    let row = equipment
        .iter_mut()
        .find(|r| r["id"] == eid)
        .context("progression equipment")?;
    let definition = rows(master, "mstEquip")?
        .iter()
        .find(|r| r["id"] == row["equipId"])
        .context("equipment master definition")?;
    let max = n(definition, "maxLv")?;
    let mut level = n(row, "lv")?;
    let exp = n(row, "exp")?;
    ensure!((1..=max).contains(&level), "equipment level outside cap");
    let curve = |lv: i64| -> Result<i64> {
        let entries: Vec<_> = rows(master, "mstEquipExp")?
            .iter()
            .filter(|r| r["equipId"] == row["equipId"] && r["lv"] == lv)
            .collect();
        ensure!(
            entries.len() == 1,
            "equipment EXP curve missing or duplicated"
        );
        n(entries[0], "exp")
    };
    let lower = if level > 1 { curve(level - 1)? } else { 0 };
    let cap = if max > 1 { curve(max - 1)? } else { 0 };
    ensure!(
        exp >= lower && exp <= cap && (level == max || exp < curve(level)?),
        "equipment EXP/rank disagreement"
    );
    let gain = n(gains, "equipment_exp")?;
    ensure!(gain >= 0, "nonnegative equipment EXP gain");
    let total = exp
        .checked_add(gain)
        .context("equipment EXP overflow")?
        .min(cap);
    let old = level;
    while level < max && total >= curve(level)? {
        level += 1;
    }
    row["lv"] = json!(level);
    row["exp"] = json!(total);
    if gain != 0 || level != old {
        row["updatedAt"] = json!(at);
    }
    let own: BTreeMap<_, _> = rows(tables, "userSvt")?
        .iter()
        .map(|r| Ok((n(r, "id")?, n(r, "svtId")?)))
        .collect::<Result<_>>()?;
    let mut participants = Vec::new();
    let mut unique = BTreeSet::new();
    for slot in rows(&battle["battleInfo"]["myDeck"], "svts")? {
        if slot["isFollowerSvt"] == true {
            continue;
        }
        let sid = *own
            .get(&n(slot, "userSvtId")?)
            .context("owned bond participant missing")?;
        ensure!(unique.insert(sid), "duplicate bond servant type");
        participants.push(sid);
    }
    let bond_gains = gains["bond_exp"]
        .as_object()
        .context("complete bond gains")?;
    ensure!(
        bond_gains.len() == participants.len()
            && participants
                .iter()
                .all(|s| bond_gains.contains_key(&s.to_string())),
        "bond gains differ from participants"
    );
    let mut awards = Vec::new();
    for sid in participants {
        let definition = rows(master, "mstSvt")?
            .iter()
            .find(|r| r["id"] == sid)
            .context("bond master servant")?;
        let collection = rows_mut(tables, "userSvtCollection")?;
        ensure!(
            collection.iter().filter(|r| r["svtId"] == sid).count() == 1,
            "bond collection missing or duplicated"
        );
        let row = collection
            .iter_mut()
            .find(|r| r["svtId"] == sid)
            .context("bond collection")?;
        if row.get("friendshipRank").is_none() {
            account::complete_summon_collection(row)?;
        }
        let mut rank = n(row, "friendshipRank")?;
        let exp = n(row, "friendship")?;
        let exceed = n(row, "friendshipExceedCount")?;
        let cap = n(definition, "maxFriendshipRank")?
            .checked_add(exceed)
            .context("bond cap overflow")?;
        ensure!(
            rank >= 0 && rank <= cap && exceed >= 0,
            "bond rank outside unlocked cap"
        );
        let curve = |rank: i64| -> Result<i64> {
            let values: Vec<_> = rows(master, "mstFriendship")?
                .iter()
                .filter(|r| r["id"] == definition["friendshipId"] && r["rank"] == rank)
                .collect();
            ensure!(values.len() == 1, "bond curve missing or duplicated");
            n(values[0], "friendship")
        };
        let lower = if rank > 0 { curve(rank - 1)? } else { 0 };
        let maximum = curve(cap - 1)?;
        ensure!(
            exp >= lower && exp <= maximum && (rank == cap || curve(rank)? > exp),
            "bond EXP/rank disagreement"
        );
        let gain = bond_gains[&sid.to_string()]
            .as_i64()
            .filter(|v| *v >= 0)
            .context("nonnegative bond EXP gain")?;
        let total = exp
            .checked_add(gain)
            .context("bond EXP overflow")?
            .min(maximum);
        let old = rank;
        while rank < cap && total >= curve(rank)? {
            rank += 1;
            let refs: Vec<_> = rows(master, "mstFriendshipSvt")?
                .iter()
                .filter(|r| r["svtId"] == sid && r["rank"] == rank)
                .collect();
            ensure!(refs.len() <= 1, "duplicate bond gift mapping");
            if let Some(reference) = refs.first() {
                for gift in pack::group(master, "mstGift", n(reference, "giftId")?)? {
                    awards.push(json!({"svt_id":sid,"rank":rank,"gift":gift}));
                }
            }
        }
        row["friendship"] = json!(total);
        row["friendshipRank"] = json!(rank);
        if total != exp || rank != old {
            row["updatedAt"] = json!(at);
        }
    }
    Ok(awards)
}
pub(super) fn gains(
    master: &Value,
    battle: &Value,
    entry: &Value,
    sources: &[Value],
    boosted: bool,
    main: Option<&battle_main::Model>,
    pin: &str,
) -> Result<Value> {
    let phase = &entry["phase"];
    let nice = &entry["nice"];
    let q = n(battle, "questId")?;
    let extended = main.is_some_and(|m| m.is_extended());
    let free = entry["quest"]["type"] == 2
        && quest_war::war(master, q)?
            .is_some_and(|w| (100..=108).contains(&w) || (201..=204).contains(&w) || w == 300);
    let free_effect = free
        && [93000701, 93000702, 93000703].contains(&q)
        && (1..=3).contains(&n(battle, "questPhase")?)
        && phase["script"] == json!({"battleEffectId":1})
        && !truth(&nice["extraDetail"]);
    let teaching = (1000001..=1000003).contains(&q) && battle["questPhase"] == 1;
    if teaching {
        ensure!(
            phase["script"] == json!({}) && (q == 1000003 || phase["friendshipExp"] == 0),
            "teaching phase reward context"
        );
    } else if let Some(model) = main {
        model.validate_narrative(entry)?;
    } else {
        ensure!(
            (phase["script"] == json!({}) || free_effect) && !truth(&nice["scripts"])
                || entry["kind"] == "history" && historical::family(master, q).is_some(),
            "ordinary reward script needs a chapter adapter"
        );
    }
    let names: BTreeSet<_> = nice["flags"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().context("native reward flag name"))
        .collect::<Result<_>>()?;
    if !extended
        && entry["kind"] != "history"
        && (free || !names.iter().all(|n| *n == "displayLoopmark"))
    {
        let q = n(battle, "questId")?;
        let q = match q {
            quest_catalog::EMBER => 94061635,
            quest_catalog::QP => 94061640,
            _ => q,
        };
        let details: Vec<_> = master["mstQuestPhaseDetail"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["questId"] == q && r["phase"] == battle["questPhase"])
            .collect();
        ensure!(details.len() <= 1, "duplicate native reward phase detail");
        let base = n(&entry["quest"], "flag")?;
        let effective = details
            .first()
            .and_then(|r| r["flag"].as_i64())
            .unwrap_or(base);
        let flags: &[(i64, &str)] = if free {
            &[
                (32, "noDisplayRemain"),
                (262144, "chapterSubIdJapaneseNumeralsCalligraphy"),
                (549755813888, "displayLoopmark"),
            ]
        } else {
            &[
                (2_i64, "noBattle"),
                (32, "noDisplayRemain"),
                (1 << 15, "noDisplayMissionNotify"),
                (1 << 22, "supportSelectAfterScript"),
                (1 << 27, "enableFollowQuest"),
                (1 << 30, "actConsumeBattleWin"),
                (1 << 49, "notDisplayResultGetPoint"),
            ]
        };
        let allowed = flags.iter().fold(0, |v, (bit, _)| v | bit);
        let expected: BTreeSet<_> = flags
            .iter()
            .filter(|(bit, _)| (base | effective) & bit != 0)
            .map(|(_, name)| *name)
            .collect();
        ensure!(
            base >= 0 && effective >= 0 && (base | effective) & !allowed == 0 && names == expected,
            "native reward flag union differs"
        );
    }
    let constants: BTreeMap<_, _> = rows(master, "mstConstant")?
        .iter()
        .filter_map(|r| Some((r["name"].as_str()?, r["value"].as_i64()?)))
        .collect();
    ensure!(
        constants.get("STARTING_MEMBER_FRIENDSHIP_RATE") == Some(&1200)
            && constants.get("MAX_FRIEND_SHIP_UP_RATIO") == Some(&5000),
        "source bond formation/cap differs"
    );
    let chapter_event = if extended {
        Some(battle_extended::event(master, q)?)
    } else if main.is_some() {
        chapter_party::event(master, q)?
    } else {
        None
    };
    for (index, context) in [battle, &battle["battleInfo"]].into_iter().enumerate() {
        for key in [
            "eventId",
            "friendshipEventId",
            "campaignEventIds",
            "boosts",
            "campaignItems",
        ] {
            ensure!(
                !truth(&context[key])
                    || index == 0
                        && key == "eventId"
                        && chapter_event.is_some_and(|v| context[key] == v),
                "ordinary reward runtime context differs"
            );
        }
    }
    ensure!(
        !truth(&battle["battleInfo"]["useEventEquip"]),
        "event equipment needs its reward adapter"
    );
    let actors: BTreeMap<_, _> = rows(&battle["battleInfo"], "userSvt")?
        .iter()
        .map(|a| Ok((n(a, "id")?, a)))
        .collect::<Result<_>>()?;
    let slots = rows(&battle["battleInfo"]["myDeck"], "svts")?;
    let mut participants = BTreeMap::new();
    let mut rates = BTreeMap::new();
    for slot in slots {
        ensure!(
            rows(slot, "userSvtEquipIds")?
                .iter()
                .filter(|v| **v != 0)
                .count()
                <= 1
                || extended
                    && slot["isFollowerSvt"] == false
                    && actors
                        .get(&n(slot, "userSvtId")?)
                        .is_some_and(|a| a["grandSvt"] == 1),
            "ordinary multi-CE reward needs adapter"
        );
        let id = n(slot, "id")?;
        participants.insert(
            id,
            (
                slot,
                actors
                    .get(&n(slot, "userSvtId")?)
                    .context("progression actor")?,
            ),
        );
        rates.insert(id, 0_i64);
    }
    for source in sources {
        let e = &source["effect"];
        if e["function_type"] != 111 {
            continue;
        }
        // Servant quests use the native event scope directly, without the
        // historical chapter adapter that skips unrelated chapter passives.
        let chapter_effect = if extended && entry["quest"]["type"] == 3 {
            let event = chapter_event.context("servant event namespace")?;
            // An authenticated class passive for a different chapter must
            // neither multiply bond here nor admit arbitrary foreign options.
            if boosted
                && pin == workload::MASTER
                && e["options"]["EventId"].as_i64().is_some_and(|v| v != event)
                && chapter_passives::bond_effect(master, source, event)? == Some(false)
            {
                continue;
            }
            (event != 0
                && source["source_kind"] == "class_passive"
                && e["options"] == json!({"Target":1,"EventId":event}))
            .then_some(true)
        } else if let Some(event) = chapter_event {
            chapter_passives::bond_effect(master, source, event)?
        } else if main.is_some()
            && source["source_kind"] == "class_passive"
            && e["options"].get("EventId").is_some()
        {
            // Verify a chapter-bound passive before excluding it outside its chapter.
            chapter_passives::bond_effect(master, source, 0)?
        } else {
            None
        };
        if chapter_effect == Some(false) {
            continue;
        }
        ensure!(
            source["source_svt_id"] != 9401060 && source["source_kind"] != "active_skill",
            "exceptional bond source needs adapter"
        );
        let script = &e["skill_script"];
        ensure!(
            !truth(script)
                || script
                    .as_object()
                    .is_some_and(|o| o.len() == 1 && o.contains_key("followerVals"))
                    && source["support"] == e["follower_override_applied"],
            "bond level script unsupported"
        );
        for key in [
            "condition",
            "function_values",
            "skill_definition_script",
            "skill_activation_traits",
        ] {
            ensure!(!truth(&e[key]), "conditional bond skill unsupported");
        }
        let groups = &e["trait_groups"];
        ensure!(
            e["function_script"] == json!({})
                || e["function_script"] == json!({"overwriteTvals":groups}),
            "bond function script unsupported"
        );
        if truth(&e["quest_traits"]) {
            let required = rows(e, "quest_traits")?;
            ensure!(
                required.len() == 1 && required[0].as_i64().is_some_and(|v| v > 0),
                "quest bond trait predicate unsupported"
            );
            // Permanent daily aliases share the original phase traits and rewards.
            let q = quest_catalog::source(n(battle, "questId")?);
            let overrides: Vec<_> = master["mstQuestPhaseIndividuality"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["questId"] == q)
                .collect();
            let values: Vec<_> = if overrides.is_empty() {
                rows(master, "mstQuestPhase")?
                    .iter()
                    .filter(|r| r["questId"] == q)
                    .collect()
            } else {
                overrides
            };
            ensure!(!values.is_empty(), "quest bond trait phases missing");
            let mut seen = BTreeSet::new();
            for row in &values {
                ensure!(
                    seen.insert(n(row, "phase")?)
                        && rows(row, "individuality")?
                            .iter()
                            .all(|v| v.as_i64().is_some_and(|v| v > 0)),
                    "quest bond trait phases invalid"
                );
            }
            if !values.iter().any(|r| {
                r["individuality"]
                    .as_array()
                    .is_some_and(|v| v.contains(&required[0]))
            }) {
                continue;
            }
        }
        ensure!(
            e["value_prefix"] == 2
                && !truth(&e["individuality_value"])
                && n(e, "raw_rate_count")? >= 0,
            "bond rate invalid"
        );
        let options = e["options"].as_object().context("bond effect options")?;
        ensure!(
            options.keys().all(|k| k == "ApplySupportSvt"
                || chapter_effect == Some(true) && ["Target", "EventId"].contains(&k.as_str()))
                && options
                    .get("ApplySupportSvt")
                    .is_none_or(|v| matches!(v.as_i64(), Some(0 | 1))),
            "bond effect options unsupported"
        );
        ensure!(
            matches!(e["target_type"].as_i64(), Some(0 | 7)) && e["apply_target"] == 3,
            "bond target unsupported"
        );
        if source["support"] == true && options.get("ApplySupportSvt") == Some(&json!(0)) {
            continue;
        }
        for (id, (_, actor)) in &participants {
            if e["target_type"] == 0 && source["slot_id"] != *id {
                continue;
            }
            let matched = if truth(groups) {
                let mut matched = false;
                for g in groups.as_array().context("bond trait groups")? {
                    matched |= traits(&actor["individuality"], g, true)?;
                }
                matched
            } else {
                traits(&actor["individuality"], &e["traits"], false)?
            };
            if matched {
                let value = rates.get_mut(id).context("bond rate participant")?;
                *value = value
                    .checked_add(n(e, "raw_rate_count")?)
                    .context("bond rate overflow")?;
            }
        }
    }
    let multiplier = if boosted { 5 } else { 1 };
    let bond = n(phase, "friendshipExp")?;
    ensure!(
        bond >= 0 && nice["bond"] == bond,
        "source base bond differs"
    );
    let base = bond.checked_mul(multiplier).context("base bond overflow")?;
    let shared = slots
        .iter()
        .filter(|s| s["isFollowerSvt"] == true && s["id"].as_i64().is_some_and(|v| v <= 3))
        .count() as i64
        * 40;
    let mut bonds = Map::new();
    for (id, (slot, actor)) in &participants {
        if slot["isFollowerSvt"] == true {
            continue;
        }
        let sid = n(actor, "svtId")?;
        let mut gain = scaled(
            scaled(base, shared + if *id <= 3 { 200 } else { 0 }, 0)?,
            rates[id].min(5000),
            0,
        )?;
        let definition = rows(master, "mstSvt")?
            .iter()
            .find(|r| r["id"] == sid)
            .context("bond master servant")?;
        if definition["type"] == 2 {
            let status = n(actor, "status")?;
            ensure!(
                [0, 1, 16, 17].contains(&status) || sid == 800100 && status == -127,
                "heroine bond status unsupported"
            );
            if status & 128 == 0 {
                gain = 0;
            }
        }
        ensure!(
            bonds.insert(sid.to_string(), json!(gain)).is_none(),
            "duplicate owned bond servant type"
        );
    }
    let mut totals = BTreeMap::from([(101, (0_i64, 0_i64)), (112, (0_i64, 0_i64))]);
    for source in sources {
        let e = &source["effect"];
        let kind = n(e, "function_type")?;
        let Some(total) = totals.get_mut(&kind) else {
            continue;
        };
        ensure!(
            source["source_kind"] == "equipment",
            "non-equipment EXP effect unsupported"
        );
        let script = &e["skill_script"];
        ensure!(
            !truth(script)
                || script
                    .as_object()
                    .is_some_and(|o| o.len() == 1 && o.contains_key("followerVals"))
                    && source["support"] == e["follower_override_applied"],
            "EXP level script unsupported"
        );
        for key in [
            "skill_definition_script",
            "skill_activation_traits",
            "function_script",
            "condition",
            "function_values",
            "trait_groups",
            "quest_traits",
        ] {
            ensure!(!truth(&e[key]), "conditional EXP effect unsupported");
        }
        ensure!(
            e["target_type"] == 0
                && e["apply_target"] == 3
                && matches!(e["value_prefix"].as_i64(), Some(1 | 2))
                && n(e, "raw_rate_count")? >= 0
                && !truth(&e["individuality_value"])
                && !truth(&e["options"]),
            "EXP effect value/target unsupported"
        );
        let actor = participants
            .get(&n(source, "slot_id")?)
            .context("EXP effect wearer")?
            .1;
        if !traits(&actor["individuality"], &e["traits"], false)? {
            continue;
        }
        let destination = if e["value_prefix"] == 2 {
            &mut total.0
        } else {
            &mut total.1
        };
        *destination = destination
            .checked_add(n(e, "raw_rate_count")?)
            .context("EXP rate overflow")?;
    }
    let exp = n(phase, "playerExp")?
        .checked_mul(multiplier)
        .context("base EXP overflow")?;
    let master_gain = scaled(exp, totals[&101].0, totals[&101].1)?;
    let equip_gain = scaled(
        exp,
        totals[&112].0.min(
            *constants
                .get("MAX_USER_EQUIP_EXP_UP_RATIO")
                .context("equipment EXP cap")?,
        ),
        totals[&112].1,
    )?;
    Ok(json!({"master_exp":master_gain,"equipment_exp":equip_gain,"bond_exp":bonds}))
}
