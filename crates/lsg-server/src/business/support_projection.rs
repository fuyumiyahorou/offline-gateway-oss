//! Read-only support display projection; no battle state or rewards are created.
use super::*;
fn n(r: &Value, k: &str) -> i64 {
    r[k].as_i64().unwrap_or(0)
}
fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
fn quest(tables: &Value, id: i64, phase: i64) -> bool {
    list(tables, "userQuest")
        .any(|r| r["questId"] == id && n(r, "clearNum") > 0 && n(r, "questPhase") >= phase)
}
fn eligible(row: &Value, owned: &Value, tables: &Value, at: i64) -> bool {
    n(row, "startedAt") <= at
        && (n(row, "endedAt") == 0 || at < n(row, "endedAt"))
        && n(row, "condLv") <= n(owned, "lv")
        && n(row, "condLimitCount") <= n(owned, "limitCount")
        && n(row, "condFriendshipRank")
            <= list(tables, "userSvtCollection")
                .find(|r| r["svtId"] == owned["svtId"])
                .map_or(0, |r| n(r, "friendshipRank"))
        && (n(row, "condQuestId") == 0
            || quest(tables, n(row, "condQuestId"), n(row, "condQuestPhase")))
}
pub(super) fn selected<'a>(
    master: &'a Value,
    table: &str,
    owned: &Value,
    tables: &Value,
    at: i64,
    number: i64,
) -> Option<&'a Value> {
    list(master, table)
        .filter(|r| {
            r["svtId"] == owned["svtId"] && n(r, "num") == number && eligible(r, owned, tables, at)
        })
        .filter(|row| {
            if n(row, "eventId") != 0
                && !list(master, "mstEvent").any(|e| {
                    e["id"] == row["eventId"] && n(e, "startedAt") <= at && at < n(e, "endedAt")
                })
            {
                return false;
            }
            let mut groups: BTreeMap<i64, Vec<bool>> = BTreeMap::new();
            for release in list(master, &format!("{table}Release")).filter(|r| {
                r["svtId"] == owned["svtId"]
                    && n(r, "num") == number
                    && r["priority"] == row["priority"]
            }) {
                let value = match n(release, "condType") {
                    1 => quest(tables, n(release, "condTargetId"), n(release, "condNum")),
                    70 => {
                        let selection = n(owned, "dispLimitCount");
                        let count = n(owned, "limitCount");
                        let stage = if selection > 0 {
                            selection
                        } else {
                            match count {
                                0 => 1,
                                1 | 2 => 2,
                                3 | 4 => 3,
                                _ => count,
                            }
                        };
                        let form = if stage > 4 { stage } else { (stage - 1).max(0) };
                        release["condTargetId"] == owned["svtId"]
                            && (if form < 11 { form + 1 } else { form }) == n(release, "condNum")
                    }
                    _ => false,
                };
                groups
                    .entry(n(release, "condGroup"))
                    .or_default()
                    .push(value);
            }
            groups.is_empty() || groups.values().any(|g| g.iter().all(|v| *v))
        })
        .max_by_key(|r| n(r, "priority"))
}
pub fn decorate(master: &Value, tables: &Value, leader: &mut Value, at: i64) -> Result<()> {
    if n(leader, "userSvtId") == 0 {
        return Ok(());
    }
    let owned = list(tables, "userSvt")
        .find(|r| r["id"] == leader["userSvtId"])
        .context("support references unowned servant")?;
    ensure!(
        owned["userId"] == tables["userGame"][0]["userId"] && leader["userId"] == owned["userId"],
        "support ownership"
    );
    let definition = list(master, "mstSvt")
        .find(|r| r["id"] == owned["svtId"])
        .context("support servant master")?;
    let form = if owned["svtId"] == 800100 && [17, 20].contains(&n(owned, "dispLimitCount")) {
        list(master, "mstSvtLimitAdd")
            .find(|r| r["svtId"] == 800100 && r["limitCount"] == owned["dispLimitCount"])
    } else {
        None
    };
    for field in [
        "lv",
        "exp",
        "hp",
        "atk",
        "limitCount",
        "exceedCount",
        "skillLv1",
        "skillLv2",
        "skillLv3",
        "adjustHp",
        "adjustAtk",
        "dispLimitCount",
        "commandCardLimitCount",
        "iconLimitCount",
        "portraitLimitCount",
        "battleVoice",
    ] {
        leader[field] = owned.get(field).cloned().unwrap_or(json!(0));
    }
    if let Some(form) = form {
        let script = &form["script"];
        let curve = list(master, "mstSvtExp")
            .find(|r| r["type"] == script["overwriteExpType"] && r["lv"] == owned["lv"])
            .context("native form growth curve")?;
        for (field, label, adjust) in [("hp", "Hp", "adjustHp"), ("atk", "Atk", "adjustAtk")] {
            let base = script[format!("overwrite{label}Base")]
                .as_i64()
                .context("native form base")?;
            let max = script[format!("overwrite{label}Max")]
                .as_i64()
                .context("native form max")?;
            let constant = format!("STATUS_UP_ADJUST_{}", field.to_uppercase());
            let multiplier = list(master, "mstConstant")
                .find(|r| r["name"] == constant)
                .and_then(|r| r["value"].as_i64())
                .context("native stat multiplier")?;
            leader[field] = json!(
                base + (max - base) * n(curve, "curve") / 1000 + n(owned, adjust) * multiplier
            );
        }
    }
    for (field, value) in owned.as_object().context("owned servant")? {
        if field.starts_with("image") {
            leader[field] = value.clone();
        }
    }
    for i in 1..=3 {
        leader[format!("skillId{i}")] = selected(master, "mstSvtSkill", owned, tables, at, i)
            .map_or(json!(0), |r| r["skillId"].clone());
    }
    leader["treasureDeviceId"] = selected(master, "mstSvtTreasureDevice", owned, tables, at, 1)
        .map_or(json!(0), |r| r["treasureDeviceId"].clone());
    leader["treasureDeviceLv"] = owned["treasureDeviceLv1"].clone();
    let mut passives: BTreeMap<i64, &Value> = BTreeMap::new();
    for row in list(master, "mstSvtPassiveSkill").filter(|r| {
        r["svtId"] == owned["svtId"] && n(r, "eventId") == 0 && eligible(r, owned, tables, at)
    }) {
        let key = n(row, "num");
        if passives
            .get(&key)
            .is_none_or(|old| n(old, "priority") < n(row, "priority"))
        {
            passives.insert(key, row);
        }
    }
    let passive_source = form.map_or(
        &definition["classPassive"],
        |r| &r["script"]["overwriteClassPassive"],
    );
    let mut class_passive = passive_source.as_array().cloned().unwrap_or_default();
    class_passive.extend(passives.values().map(|r| r["skillId"].clone()));
    leader["classPassive"] = json!(class_passive);
    let mut append = Vec::new();
    if let Some(unlocked) =
        list(tables, "userSvtAppendPassiveSkill").find(|r| r["svtId"] == owned["svtId"])
    {
        let levels =
            list(tables, "userSvtAppendPassiveSkillLv").find(|r| r["userSvtId"] == owned["id"]);
        for num in list(unlocked, "unlockNums") {
            if let Some(def) = list(master, "mstSvtAppendPassiveSkill")
                .find(|r| r["svtId"] == owned["svtId"] && r["num"] == *num)
            {
                let lv = levels
                    .and_then(|r| {
                        list(r, "appendPassiveSkillNums")
                            .position(|v| v == num)
                            .and_then(|i| r["appendPassiveSkillLvs"].get(i))
                    })
                    .cloned()
                    .unwrap_or(json!(1));
                append.push(json!({"skillId":def["skillId"],"skillLv":lv}));
            }
        }
    }
    leader["appendPassiveSkill"] = json!(append);
    leader["grandSvt"] = json!(0);
    if let Some(grand) = list(tables, "userSvtGrand").find(|r| r["userSvtId"] == owned["id"]) {
        leader["grandSvt"] = grand["grandSvt"].clone();
        if let Some(detail) = list(master, "mstGrandGraphDetail").find(|r| {
            r["grandGraphId"] == grand["grandGraphId"] && r["baseClassId"] == definition["classId"]
        }) {
            for (field, adjust) in [("hp", "adjustHp"), ("atk", "adjustAtk")] {
                leader[field] = json!(n(owned, field) + n(detail, adjust));
            }
        }
    }
    let empty = json!({"addSkills":[],"atk":0,"exp":0,"hp":0,"limitCount":0,"lv":0,"skillId1":0,"skillId2":0,"skillId3":0,"skillLv1":0,"skillLv2":0,"skillLv3":0,"svtId":0,"updatedAt":0,"userId":0,"userSvtId":0});
    for field in ["equipTarget1", "equipTarget2", "equipTarget3"] {
        let eid = n(&leader[field], "userSvtId");
        let mut equip = empty.clone();
        if eid != 0 {
            let ce = list(tables, "userSvt")
                .find(|r| r["id"] == eid)
                .context("support references unowned equipment")?;
            for key in empty.as_object().context("equipment model")?.keys() {
                if let Some(value) = ce.get(key) {
                    equip[key] = value.clone();
                }
            }
            for i in 1..=3 {
                equip[format!("skillId{i}")] = selected(master, "mstSvtSkill", ce, tables, at, i)
                    .map_or(json!(0), |r| r["skillId"].clone());
            }
            equip["addSkills"] = json!([]);
            equip["userSvtId"] = json!(eid);
            equip["userId"] = ce["userId"].clone();
            equip["svtId"] = ce["svtId"].clone();
        }
        leader[field] = equip;
    }
    for (key, value) in [
        ("afterTransformSvtInfo", Value::Null),
        ("transformVal", json!(0)),
        ("randomLimitCountTargets", json!([])),
        ("commandCode", json!([])),
        (
            "commandCardParam",
            list(tables, "userSvtCommandCard")
                .find(|r| r["svtId"] == owned["svtId"])
                .map_or(json!([0, 0, 0, 0, 0]), |r| r["commandCardParam"].clone()),
        ),
        ("script", json!({})),
        ("eventSvtPoint", json!(0)),
        ("imagePartsGroupInfo", json!([])),
    ] {
        if leader.get(key).is_none() {
            leader[key] = value;
        }
    }
    Ok(())
}
