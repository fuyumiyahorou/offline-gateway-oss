//! Owned chapter passives from story_chapter_passives and passive_event_release.
//! The ordinary QP receipt seals the complete prepared battle at setup and win.
use super::*;
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("chapter passive integer {k}"))
}
fn nonnegative(v: &Value, k: &str) -> Result<i64> {
    let value = n(v, k)?;
    ensure!(value >= 0, "negative chapter passive {k}");
    Ok(value)
}
fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(v) => !v,
        Value::Number(v) => v.as_i64() == Some(0),
        Value::String(v) => v.is_empty(),
        Value::Array(v) => v.is_empty(),
        Value::Object(v) => v.is_empty(),
    }
}
fn unique<'a>(mut values: impl Iterator<Item = &'a Value>) -> Result<Option<&'a Value>> {
    let value = values.next();
    ensure!(
        values.next().is_none(),
        "duplicate chapter passive source/progress"
    );
    Ok(value)
}
fn one<'a>(m: &'a Value, table: &str, key: &str, id: i64) -> Result<&'a Value> {
    unique(rows(m, table)?.iter().filter(|r| r[key] == id))?
        .with_context(|| format!("missing chapter {table}:{id}"))
}
fn shapes(event: i64) -> Result<&'static [(i64, i64, i64)]> {
    Ok(match event {
        80044 => &[
            (960557, 97, 0),
            (970516, 21721, 2903),
            (970734, 22830, 2997),
            (970741, 22830, 2997),
        ],
        80059 => &[(960837, 97, 0)],
        80072 => &[(961154, 97, 0)],
        80077 => &[(961248, 97, 0)],
        _ => bail!("exact four chapter bond source families required"),
    })
}
fn sources(m: &Value, event: i64) -> Result<Vec<&Value>> {
    let expected = shapes(event)?;
    let e = one(m, "mstEvent", "id", event)?;
    ensure!(
        e["type"] == 12
            && e["openType"] == 1
            && ["script", "openHours", "intervalHours"]
                .iter()
                .all(|k| empty(&e[*k])),
        "unsupported chapter event source"
    );
    let source: Vec<_> = rows(m, "mstSvtPassiveSkill")?
        .iter()
        .filter(|r| r["eventId"] == event)
        .collect();
    let mut identities = BTreeSet::new();
    let mut skills = BTreeSet::new();
    for r in &source {
        ensure!(
            identities.insert((n(r, "svtId")?, n(r, "num")?, n(r, "priority")?)),
            "duplicate chapter passive priority"
        );
        skills.insert(n(r, "skillId")?);
    }
    ensure!(
        skills == expected.iter().map(|r| r.0).collect(),
        "original chapter skill family changed"
    );
    for &(skill, function, trait_id) in expected {
        let s = one(m, "mstSkill", "id", skill)?;
        ensure!(
            s["type"] == 2
                && s["maxLv"] == 1
                && empty(&s["script"])
                && empty(&s["actIndividuality"]),
            "chapter passive skill shape"
        );
        let level = unique(
            rows(m, "mstSkillLv")?
                .iter()
                .filter(|r| r["skillId"] == skill && r["lv"] == 1),
        )?
        .context("chapter passive level")?;
        ensure!(
            empty(&level["script"])
                && level["funcId"] == json!([function])
                && level["svals"]
                    == json!([format!("[2,1000,{trait_id},Target:1,EventId:{event}]")]),
            "chapter passive scalar binding"
        );
        let f = one(m, "mstFunc", "id", function)?;
        ensure!(
            f["funcType"] == 111
                && f["targetType"] == 0
                && f["applyTarget"] == 3
                && f["cond"] == 0
                && ["script", "vals", "questTvals", "overWriteTvalsList"]
                    .iter()
                    .all(|k| empty(&f[*k]))
                && f["tvals"]
                    == if trait_id == 0 {
                        json!([])
                    } else {
                        json!([trait_id])
                    },
            "chapter passive function binding"
        );
        let group = unique(
            rows(m, "mstFuncGroup")?
                .iter()
                .filter(|r| r["funcId"] == function && r["eventId"] == event),
        )?
        .context("chapter function group")?;
        ensure!(
            group["baseFuncId"] == 0 && empty(&group["script"]),
            "chapter function group shape"
        );
    }
    // Source references must exist even if a release gate short-circuits.
    release_filter(m, event)?;
    Ok(source)
}
fn release_filter(m: &Value, event: i64) -> Result<Option<&Value>> {
    one(m, "mstEvent", "id", event)?;
    let filter = unique(
        rows(m, "mstEventFilter")?
            .iter()
            .filter(|r| r["id"] == event && r["type"] == 0),
    )?;
    if let Some(r) = filter {
        for key in ["openQuestId", "closeQuestId"] {
            let q = nonnegative(r, key)?;
            if q > 0 {
                one(m, "mstQuest", "id", q)?;
            }
        }
    }
    Ok(filter)
}
fn progress(t: &Value, q: i64) -> Result<Option<&Value>> {
    let row = unique(rows(t, "userQuest")?.iter().filter(|r| r["questId"] == q))?;
    if let Some(r) = row {
        ensure!(
            rows(t, "userGame")?.len() == 1
                && r["userId"] == t["userGame"][0]["userId"]
                && r["status"] == 0
                && r["expireAt"] == 0,
            "chapter condition owner/reset state"
        );
        nonnegative(r, "clearNum")?;
        nonnegative(r, "questPhase")?;
    }
    Ok(row)
}
fn nonreset(m: &Value, q: i64) -> Result<()> {
    let r = one(m, "mstQuest", "id", q)?;
    ensure!(
        empty(&r["intervalHours"]) && empty(&r["displayHours"]),
        "resetting chapter condition unsupported"
    );
    Ok(())
}
fn clear(m: &Value, t: &Value, q: i64) -> Result<bool> {
    nonreset(m, q)?;
    ensure!(
        !rows(m, "mstQuestScriptMaterialNext")?
            .iter()
            .any(|r| r["questId"] == q),
        "material-group chapter completion requires adapter"
    );
    Ok(progress(t, q)?.is_some_and(|r| r["clearNum"].as_i64().is_some_and(|v| v > 0)))
}
fn released(m: &Value, t: &Value, event: i64, at: i64) -> Result<bool> {
    ensure!(event >= 0 && at > 0, "chapter event/time range");
    if event == 0 {
        return Ok(false);
    }
    if let Some(r) = release_filter(m, event)? {
        let open = nonnegative(r, "openQuestId")?;
        let close = nonnegative(r, "closeQuestId")?;
        if open > 0 && !clear(m, t, open)? || close > 0 && clear(m, t, close)? {
            return Ok(false);
        }
    }
    battle_party::Party::new(m, "chapter-source").event(event, t, at)
}
fn row_released(m: &Value, t: &Value, r: &Value, at: i64) -> Result<bool> {
    let script = r["script"].as_object().context("chapter foreign script")?;
    ensure!(
        script.keys().all(|k| k == "otherValidEventId"),
        "unknown passive alternate event script"
    );
    let alternate = script
        .get("otherValidEventId")
        .map_or(Some(0), Value::as_i64)
        .filter(|v| *v >= 0)
        .context("passive alternate event")?;
    let primary = nonnegative(r, "eventId")?;
    if primary == 0 && alternate == 0 {
        return Ok(true);
    }
    Ok(released(m, t, primary, at)? || released(m, t, alternate, at)?)
}
pub(super) fn prepare(m: &Value, t: &Value, battle: &mut Value, at: i64) -> Result<()> {
    let q = n(battle, "questId")?;
    let Some(event) = chapter_party::event(m, q)? else {
        return Ok(());
    };
    let source = sources(m, event)?;
    if let Some(saved) = unique(
        rows(t, "userEvent")?
            .iter()
            .filter(|r| r["eventId"] == event),
    )? {
        ensure!(
            n(saved, "flag")? & 2 == 0,
            "purchased chapter opening unsupported"
        );
    }
    let opened = released(m, t, event, at)?;
    let slots = rows(&battle["battleInfo"]["myDeck"], "svts")?.clone();
    ensure!(
        rows(&battle["battleInfo"], "userSvt")?
            .iter()
            .map(|r| n(r, "id"))
            .collect::<Result<BTreeSet<_>>>()?
            .len()
            == rows(&battle["battleInfo"], "userSvt")?.len(),
        "duplicate chapter battle actor"
    );
    // Mutate only after all source/condition/foreign-family checks succeed.
    let mut additions = Vec::new();
    for slot in &slots {
        let follower = slot["isFollowerSvt"]
            .as_bool()
            .context("chapter follower flag")?;
        if follower {
            continue;
        }
        let id = n(slot, "userSvtId")?;
        let actor = one(&battle["battleInfo"], "userSvt", "id", id)?;
        let owned = one(t, "userSvt", "id", id)?;
        ensure!(
            actor["svtId"] == owned["svtId"],
            "chapter owned type differs"
        );
        let sid = n(actor, "svtId")?;
        let collection = one(t, "userSvtCollection", "svtId", sid)?;
        let level = nonnegative(owned, "lv")?;
        let limit = nonnegative(owned, "limitCount")?;
        let rank = nonnegative(collection, "friendshipRank")?;
        let passives = rows(actor, "classPassive")?;
        let mut selected: Vec<&Value> = Vec::new();
        for r in source.iter().copied().filter(|r| r["svtId"] == sid) {
            for key in [
                "num",
                "priority",
                "skillId",
                "condQuestId",
                "condQuestPhase",
                "condLv",
                "condLimitCount",
                "condFriendshipRank",
                "startedAt",
                "endedAt",
            ] {
                nonnegative(r, key)?;
            }
            ensure!(
                !passives.contains(&r["skillId"]),
                "chapter passive already present"
            );
            ensure!(
                ["condIndividuality", "script", "commonReleaseId"]
                    .iter()
                    .all(|k| empty(&r[*k]))
                    && matches!(r["flag"].as_i64(), Some(0 | 2)),
                "unsupported chapter passive condition"
            );
            ensure!(
                !rows(m, "mstSvtPassiveSkillRelease")?
                    .iter()
                    .any(|v| ["svtId", "num", "priority"].iter().all(|k| v[*k] == r[*k])),
                "chapter passive release rows unsupported"
            );
            let condition = n(r, "condQuestId")?;
            let phase = n(r, "condQuestPhase")?;
            let passed = if condition == 0 {
                ensure!(phase == 0, "chapter phase without condition quest");
                true
            } else {
                ensure!(phase > 0, "whole-quest chapter condition needs mapping");
                nonreset(m, condition)?;
                progress(t, condition)?.is_some_and(|v| {
                    v["questPhase"]
                        .as_i64()
                        .is_some_and(|count| count - i64::from(condition == q) >= phase)
                })
            };
            if !(opened
                && n(r, "startedAt")? <= at
                && at <= n(r, "endedAt")?
                && passed
                && level >= n(r, "condLv")?
                && limit >= n(r, "condLimitCount")?
                && rank >= n(r, "condFriendshipRank")?)
            {
                continue;
            }
            if let Some(prior) = selected.iter_mut().find(|v| v["num"] == r["num"]) {
                ensure!(
                    prior["priority"] != r["priority"],
                    "duplicate chapter passive priority"
                );
                if n(r, "priority")? > n(prior, "priority")? {
                    *prior = r;
                }
            } else {
                selected.push(r);
            }
        }
        let mut foreign = BTreeSet::new();
        for r in rows(m, "mstSvtPassiveSkill")?
            .iter()
            .filter(|r| r["svtId"] == sid && r["eventId"] != 0 && r["eventId"] != event)
        {
            if n(r, "startedAt")? > at || n(r, "endedAt")? < at {
                continue;
            }
            ensure!(
                foreign.insert((n(r, "num")?, n(r, "priority")?)),
                "duplicate chapter foreign priority"
            );
            // Both referenced event sources are pinned even when the first gate opens.
            release_filter(m, n(r, "eventId")?)?;
            if let Some(alt) = r["script"]
                .get("otherValidEventId")
                .and_then(Value::as_i64)
                .filter(|v| *v > 0)
            {
                release_filter(m, alt)?;
            }
            // An unrelated live event does not activate its bonus in
            // this chapter. Never import its passives or treat it as a
            // chapter skill family solely because its dates overlap.
            let primary = n(r, "eventId")?;
            if (matches!(primary, 80044 | 80059 | 80072 | 80077)
                || r["script"]["otherValidEventId"] == event)
                && row_released(m, t, r, at)?
            {
                sources(m, primary)?;
            }
        }
        additions.push((
            id,
            selected
                .iter()
                .map(|r| r["skillId"].clone())
                .collect::<Vec<_>>(),
        ));
    }
    for (id, skills) in additions {
        let actor = rows_mut(&mut battle["battleInfo"], "userSvt")?
            .iter_mut()
            .find(|r| r["id"] == id)
            .context("chapter actor")?;
        rows_mut(actor, "classPassive")?.extend(skills);
    }
    battle["eventId"] = json!(event);
    Ok(())
}

/// Match only an original self-bond chapter scalar; foreign effects are excluded.
pub(super) fn bond_effect(m: &Value, source: &Value, event: i64) -> Result<Option<bool>> {
    let e = &source["effect"];
    let Some(foreign) = e["options"].get("EventId").and_then(Value::as_i64) else {
        return Ok(None);
    };
    let family = shapes(foreign)?;
    let skill = n(e, "skill_id")?;
    let (_, function, trait_id) = family
        .iter()
        .find(|r| r.0 == skill)
        .context("chapter effect skill family")?;
    ensure!(
        source["source_kind"] == "class_passive"
            && e["function_type"] == 111
            && e["skill_level"] == 1
            && e["follower_override_applied"] == false
            && e["options"] == json!({"Target":1,"EventId":foreign})
            && e["function_id"] == *function
            && e["target_type"] == 0
            && e["apply_target"] == 3
            && e["raw_sval"] == format!("[2,1000,{trait_id},Target:1,EventId:{foreign}]")
            && e["original_sval"] == e["raw_sval"],
        "chapter bond effect changed"
    );
    ensure!(
        rows(m, "mstSvtPassiveSkill")?
            .iter()
            .any(|r| r["eventId"] == foreign
                && r["svtId"] == source["source_svt_id"]
                && r["skillId"] == skill),
        "chapter effect not bound to original servant"
    );
    Ok(Some(foreign == event))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_uses_whole_clear_count_and_exclusive_end_time() -> Result<()> {
        let m = json!({"mstEvent":[{"id":80044,"openType":1,"script":{},"openHours":0,"intervalHours":0,"startedAt":10,"endedAt":20}],
            "mstEventFilter":[{"id":80044,"type":0,"openQuestId":1,"closeQuestId":0}],
            "mstQuest":[{"id":1,"intervalHours":0,"displayHours":0}],"mstQuestScriptMaterialNext":[]});
        let mut t = json!({"userGame":[{"userId":7}],"userEvent":[],"userQuest":[{"userId":7,"questId":1,"questPhase":99,"clearNum":0,"status":0,"expireAt":0}]});
        assert!(!released(&m, &t, 80044, 15)?);
        t["userQuest"][0]["clearNum"] = json!(1);
        assert!(released(&m, &t, 80044, 10)?);
        assert!(!released(&m, &t, 80044, 20)?);
        t["userQuest"][0]["userId"] = json!(8);
        assert!(released(&m, &t, 80044, 15).is_err());
        Ok(())
    }
    #[test]
    fn chapter_effect_requires_original_servant_binding_and_exact_scalar() -> Result<()> {
        let m = json!({"mstSvtPassiveSkill":[{"eventId":80044,"svtId":99,"skillId":960557}]});
        let mut source = json!({"source_kind":"class_passive","source_svt_id":99,"effect":{
            "skill_id":960557,"function_id":97,"function_type":111,"skill_level":1,"follower_override_applied":false,
            "options":{"Target":1,"EventId":80044},"target_type":0,"apply_target":3,
            "raw_sval":"[2,1000,0,Target:1,EventId:80044]","original_sval":"[2,1000,0,Target:1,EventId:80044]"}});
        assert_eq!(bond_effect(&m, &source, 80044)?, Some(true));
        assert_eq!(bond_effect(&m, &source, 80059)?, Some(false));
        source["source_svt_id"] = json!(100);
        assert!(bond_effect(&m, &source, 80044).is_err());
        source["source_svt_id"] = json!(99);
        source["effect"]["raw_sval"] = json!("[2,2000,0,Target:1,EventId:80044]");
        assert!(bond_effect(&m, &source, 80044).is_err());
        Ok(())
    }
}
