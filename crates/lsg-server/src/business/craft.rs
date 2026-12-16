//! CE enhancement: inherited EXP is never multiplied by success.
use super::training::{def, exp_row, level, limit, list, n, stats};
use super::*;
use economy_rules::Economy;
fn inspect(master: &Value, card: &Value) -> Result<()> {
    let definition = def(master, &card["svtId"])?;
    let base = limit(master, card)?;
    ensure!(
        definition["type"] == 6
            && (0..=n(definition, "limitMax")?).contains(&n(card, "limitCount")?)
            && card["exceedCount"] == 0,
        "craft identity or limit"
    );
    ensure!(
        n(card, "lv")?
            == level(
                master,
                n(definition, "expType")?,
                n(card, "exp")?,
                n(base, "lvMax")?
            )?,
        "craft level/EXP mismatch"
    );
    let (hp, atk) = stats(master, definition, base, card)?;
    ensure!(
        card["hp"] == hp && card["atk"] == atk,
        "craft stats mismatch"
    );
    Ok(())
}
pub fn combine(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    mode: Economy,
    at: i64,
    roll: u64,
) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "baseUserSvtId")?;
    let ids = array_field(fields, "materialUserSvtIds")?
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|v| *v > 0)
                .context("craft material identity")
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        (1..=20).contains(&ids.len())
            && ids.iter().copied().collect::<BTreeSet<_>>().len() == ids.len()
            && !ids.contains(&id),
        "unique bounded craft materials"
    );
    let before = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("craft target")?
        .clone();
    ensure!(
        before["userId"] == tables["userGame"][0]["userId"]
            && matches!(n(&before, "status")?, 0 | 1 | 16 | 17),
        "craft target ownership/state"
    );
    inspect(master, &before)?;
    let definition = def(master, &before["svtId"])?;
    let base = limit(master, &before)?;
    let capped = n(&before, "lv")? == n(base, "lvMax")?;
    let unit = n(
        list(master, "mstCombineQpSvtEquip")
            .find(|r| r["rarity"] == base["rarity"] && r["lv"] == before["lv"])
            .context("craft QP recipe")?,
        "qp",
    )?;
    let mut count = n(&before, "limitCount")?;
    let limit_max = n(definition, "limitMax")?;
    let mut materials = Vec::new();
    for ident in &ids {
        let card = list(tables, "userSvt")
            .find(|r| r["id"] == *ident)
            .context("craft material missing")?;
        ensure!(
            card["userId"] == before["userId"] && card["status"] == 0,
            "locked or foreign craft material"
        );
        inspect(master, card)?;
        let source = def(master, &card["svtId"])?;
        let exp = n(
            list(master, "mstCombineMaterial")
                .find(|r| r["id"] == source["combineMaterialId"] && r["lv"] == card["lv"])
                .context("craft EXP recipe")?,
            "value",
        )?;
        let same = card["svtId"] == before["svtId"] && n(&before, "limitCount")? < limit_max;
        let enabled = !capped || same;
        let inherited = if list(master, "mstCombine")
            .any(|r| r["id"] == source["combineMaterialId"] && r["type"] == 2)
        {
            n(card, "exp")?
        } else {
            0
        };
        let increment = if same { 1 + n(card, "limitCount")? } else { 0 };
        count += increment;
        materials.push((
            *ident,
            if enabled { exp } else { 0 },
            if enabled { inherited } else { 0 },
            increment,
        ));
    }
    count = count.min(limit_max);
    ensure!(
        !capped || count > n(&before, "limitCount")?,
        "craft capped without limit-break material"
    );
    let mut target = before.clone();
    target["limitCount"] = json!(count);
    let new_limit = limit(master, &target)?;
    let maximum = n(
        exp_row(
            master,
            n(definition, "expType")?,
            n(new_limit, "lvMax")? - 1,
        )?,
        "exp",
    )?;
    let mut remaining = maximum - n(&before, "exp")?;
    ensure!(remaining >= 0, "craft EXP exceeds cap");
    ensure!(
        unit >= 0 && n(&tables["userGame"][0], "qp")? >= unit * ids.len() as i64,
        "craft QP shortage"
    );
    let success = economy_rules::training_success(master, mode, roll)?;
    let mut current_count = n(&before, "limitCount")?;
    let mut consumed = BTreeSet::new();
    let mut returned = Vec::new();
    let mut gained = 0;
    let mut base_exp = 0;
    let mut inherited_exp = 0;
    for (ident, exp, inherited, increment) in materials {
        let increment = increment.min(limit_max - current_count);
        current_count += increment;
        let potential = exp
            .checked_mul(success)
            .and_then(|v| v.checked_add(inherited))
            .context("craft EXP overflow")?;
        if increment > 0 || remaining > 0 && potential > 0 {
            let applied = remaining.min(potential);
            remaining -= applied;
            gained += applied;
            consumed.insert(ident);
            base_exp += exp;
            inherited_exp += inherited;
        } else {
            returned.push(ident);
        }
    }
    ensure!(
        !consumed.is_empty() && count == current_count,
        "craft settlement consumes no useful material"
    );
    target["exp"] = json!(n(&before, "exp")? + gained);
    target["lv"] = json!(level(
        master,
        n(definition, "expType")?,
        n(&target, "exp")?,
        n(new_limit, "lvMax")?
    )?);
    let (hp, atk) = stats(master, definition, new_limit, &target)?;
    target["hp"] = json!(hp);
    target["atk"] = json!(atk);
    let collection = rows_mut(tables, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == target["svtId"])
        .context("craft collection")?;
    ensure!(
        collection["userId"] == target["userId"],
        "foreign craft collection"
    );
    let mut changed = false;
    for (maximum, field) in [
        ("maxLv", "lv"),
        ("maxHp", "hp"),
        ("maxAtk", "atk"),
        ("maxLimitCount", "limitCount"),
    ] {
        let value = n(collection, maximum)?.max(n(&target, field)?);
        if collection[maximum] != value {
            collection[maximum] = json!(value);
            changed = true;
        }
    }
    if changed {
        collection["updatedAt"] = json!(at);
    }
    equipment(master, tables, &target, &consumed, at)?;
    let cards = rows_mut(tables, "userSvt")?;
    cards.retain(|r| !r["id"].as_i64().is_some_and(|id| consumed.contains(&id)));
    *cards
        .iter_mut()
        .find(|r| r["id"] == id)
        .context("craft target disappeared")? = target;
    tables["userGame"][0]["qp"] =
        json!(n(&tables["userGame"][0], "qp")? - unit * consumed.len() as i64);
    tables["userGame"][0]["updatedAt"] = json!(at);
    Ok(
        json!({"successResult":success,"normalExp":base_exp*success,"addTotalExp":inherited_exp,"returnedQp":unit*returned.len() as i64,"returnedUserSvtIds":returned}),
    )
}
fn equipment(
    master: &Value,
    tables: &mut Value,
    target: &Value,
    consumed: &BTreeSet<i64>,
    at: i64,
) -> Result<()> {
    for table in ["userDeck", "userEventDeck"] {
        for deck in rows_mut(tables, table)? {
            if let Some(waves) = deck["deckInfo"]["waveSvts"].as_array() {
                for wave in waves {
                    ensure!(
                        !wave["uniqueIds"].as_array().is_some_and(|a| a
                            .iter()
                            .any(|v| v.as_i64().is_some_and(|v| consumed.contains(&v)))),
                        "craft material used as wave actor"
                    );
                }
            }
            if let Some(slots) = deck["deckInfo"]["svts"].as_array_mut() {
                for slot in slots {
                    ensure!(
                        !slot["userSvtId"]
                            .as_i64()
                            .is_some_and(|v| consumed.contains(&v)),
                        "craft used as party actor"
                    );
                    let Some(equips) = slot["userSvtEquipIds"].as_array() else {
                        continue;
                    };
                    let positions: Vec<_> = equips
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| v.as_i64().is_some_and(|v| consumed.contains(&v)))
                        .map(|(i, _)| i)
                        .collect();
                    for i in positions {
                        slot["userSvtEquipIds"][i] = json!(0);
                        if slot["svtEquipIds"].as_array().is_some_and(|a| i < a.len()) {
                            slot["svtEquipIds"][i] = json!(0);
                        }
                    }
                }
            }
        }
    }
    for row in rows_mut(tables, "userSvt")? {
        if row["equipTargetId1"]
            .as_i64()
            .is_some_and(|v| consumed.contains(&v))
        {
            row["equipTargetId1"] = json!(0);
        }
    }
    let empty = json!({"addSkills":[],"atk":0,"exp":0,"hp":0,"limitCount":0,"lv":0,"skillId1":0,"skillId2":0,"skillId3":0,"skillLv1":0,"skillLv2":0,"skillLv3":0,"svtId":0,"updatedAt":0,"userId":0,"userSvtId":0});
    let skills = [1, 2, 3].map(|i| {
        support_projection::selected(master, "mstSvtSkill", target, tables, at, i)
            .map_or(json!(0), |r| r["skillId"].clone())
    });
    for table in ["userSvtLeader", "userSvtGrand"] {
        for row in rows_mut(tables, table)? {
            let mut changed = false;
            for field in ["equipTarget1", "equipTarget2", "equipTarget3"] {
                let Some(equip) = row.get_mut(field) else {
                    continue;
                };
                if !equip.is_object() {
                    continue;
                }
                if equip["userSvtId"]
                    .as_i64()
                    .is_some_and(|v| consumed.contains(&v))
                {
                    *equip = empty.clone();
                    changed = true;
                } else if equip["userSvtId"] == target["id"] {
                    ensure!(
                        equip["svtId"] == target["svtId"] && equip["userId"] == target["userId"],
                        "craft cache identity"
                    );
                    for (idx, skill) in skills.iter().enumerate() {
                        equip[format!("skillId{}", idx + 1)] = skill.clone();
                    }
                    if equip["addSkills"].is_null() {
                        equip["addSkills"] = json!([]);
                    }
                    for key in ["lv", "exp", "limitCount", "hp", "atk"] {
                        equip[key] = target[key].clone();
                    }
                    equip["updatedAt"] = json!(at);
                    changed = true;
                }
            }
            if changed {
                row["updatedAt"] = json!(at);
            }
        }
    }
    Ok(())
}
