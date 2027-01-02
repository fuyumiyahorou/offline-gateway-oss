//! Grand qualification is account-owned. Only phase-declared positions use the board.
use super::*;

fn unique<'a>(mut iter: impl Iterator<Item = &'a Value>) -> Result<&'a Value> {
    let v = iter.next().context("missing Grand source")?;
    ensure!(iter.next().is_none(), "duplicate Grand source");
    Ok(v)
}
fn by_id<'a>(t: &'a Value, k: &str, id: &Value) -> Result<&'a Value> {
    unique(rows(t, k)?.iter().filter(|r| r["id"] == *id))
}
fn flag(script: &Value, k: &str) -> Result<bool> {
    let value = script
        .get(k)
        .map_or(Some(0), Value::as_i64)
        .context("Grand flag")?;
    Ok(i32::try_from(value)? != 0)
}
struct Binding<'a> {
    temporary: bool,
    detail: &'a Value,
    graph: &'a Value,
    gear: Option<([i64; 3], i64)>,
}
pub(super) struct Plan<'a>(BTreeMap<i64, Binding<'a>>);

pub(super) fn prepare<'a>(
    master: &'a Value,
    t: &Value,
    script: &Value,
    formation: &Value,
    deck: &mut Value,
) -> Result<Plan<'a>> {
    let enabled = flag(script, "isUseGrandBoard")?;
    let ignore = flag(script, "ignoreSyncEquipGrand")?;
    let mut positions = BTreeSet::new();
    for d in rows(formation, "definitions")?
        .iter()
        .filter(|d| d["type"] == 25)
    {
        ensure!(
            enabled && by_id(master, "mstRestriction", &d["id"])? == d,
            "Grand position restriction changed"
        );
        for v in rows(d, "targetVals")? {
            positions.insert(v.as_i64().context("Grand position")?);
        }
    }
    let mut plan = Plan(BTreeMap::new());
    let scope = &t["userGame"][0]["userId"];
    let mut used = BTreeSet::new();
    for slot in rows_mut(deck, "svts")? {
        if slot["isFollowerSvt"] == true || slot["userSvtId"] == 0 {
            continue;
        }
        let uid = n(slot, "userSvtId")?;
        let owned = by_id(t, "userSvt", &slot["userSvtId"])?;
        ensure!(
            uid > 0 && owned["userId"] == *scope && used.insert(uid),
            "Grand actor ownership"
        );
        let sid = &owned["svtId"];
        let qualifications = rows(t, "userSvtGrand")?;
        ensure!(
            qualifications.iter().all(|row| row["svtId"].is_i64()),
            "Grand qualification missing servant identity"
        );
        let mut qualified = qualifications
            .iter()
            .filter(|r| r["svtId"] == *sid && r["userSvtId"].as_i64().is_some_and(|v| v > 0));
        let qualification = qualified.next();
        ensure!(qualified.next().is_none(), "duplicate Grand qualification");
        let active = qualification.is_some() && enabled && positions.contains(&n(slot, "initPos")?);
        let ids = rows(slot, "userSvtEquipIds")?;
        let change = slot
            .get("equipTarget2SkillChange")
            .map_or(Some(0), Value::as_i64)
            .context("Grand gear change")?;
        if !active {
            ensure!(ids.len() <= 1 && change == 0, "inactive Grand equipment");
            for id in ids {
                let id = id.as_i64().context("equipment ID")?;
                ensure!(id == 0 || id > 0 && used.insert(id), "duplicate equipment");
            }
        }
        let Some(row) = qualification else { continue };
        let original = by_id(t, "userSvt", &row["userSvtId"])?;
        ensure!(
            row["grandSvt"] == 1
                && row["userId"] == *scope
                && original["userId"] == *scope
                && original["svtId"] == *sid,
            "Grand qualification owner"
        );
        let class = &by_id(master, "mstSvt", sid)?["classId"];
        let graph = by_id(master, "mstGrandGraph", &row["grandGraphId"])?;
        let detail = unique(
            rows(master, "mstGrandGraphDetail")?
                .iter()
                .filter(|r| r["grandGraphId"] == graph["id"] && r["baseClassId"] == *class),
        )?;
        let gear = if active {
            let mut full = [0_i64; 3];
            let mut change = change;
            // A complete event formation owns its three slots. Replacing them
            // with account presets can equip the same CE on several actors.
            // Legacy single-slot saves still need the account fallback.
            if ignore && ids.len() < 2 {
                change = row["script"]
                    .get("equipTarget2SkillChange")
                    .map_or(Some(0), Value::as_i64)
                    .context("Grand saved change")?;
                for (i, id) in full.iter_mut().enumerate() {
                    *id = row[format!("equipTarget{}", i + 1)]
                        .get("userSvtId")
                        .map_or(Some(0), Value::as_i64)
                        .context("Grand saved gear ID")?;
                }
            } else {
                ensure!(ids.len() <= 3, "Grand gear count");
                for (id, value) in full.iter_mut().zip(ids) {
                    *id = value.as_i64().context("Grand gear ID")?;
                }
            }
            ensure!(
                change == 0 || change == 1 && full[1] != 0,
                "Grand bond skill change"
            );
            for (i, id) in full.iter().enumerate() {
                if *id == 0 {
                    continue;
                }
                let ce = by_id(t, "userSvt", &json!(id))?;
                ensure!(
                    *id > 0
                        && used.insert(*id)
                        && ce["userId"] == *scope
                        && by_id(master, "mstSvt", &ce["svtId"])?["type"] == 6,
                    "Grand owned craft essence"
                );
                if i == 1 {
                    let gifts = rows(master, "mstGift")?;
                    ensure!(
                        rows(master, "mstFriendshipSvt")?
                            .iter()
                            .any(|f| f["svtId"] == *sid
                                && f["rank"] == 10
                                && gifts.iter().any(|g| g["id"] == f["giftId"]
                                    && g["type"] == 1
                                    && g["objectId"] == ce["svtId"])),
                        "Grand second slot requires owner bond CE"
                    );
                }
            }
            ensure!(
                rows(slot, "svtEquipIds")?.len() <= 3
                    && rows(slot, "svtEquipIds")?.iter().all(|v| *v == 0),
                "Grand unowned CE"
            );
            slot["svtEquipIds"] = json!([]);
            slot["userSvtEquipIds"] = if full[0] == 0 {
                json!([])
            } else {
                json!([full[0]])
            };
            slot["equipTarget2SkillChange"] = json!(0);
            Some((full, change))
        } else {
            None
        };
        plan.0.insert(
            uid,
            Binding {
                temporary: row["userSvtId"] != uid,
                graph,
                detail,
                gear,
            },
        );
    }
    Ok(plan)
}

fn board(master: &Value, t: &Value, actor: &mut Value, graph: &Value) -> Result<()> {
    let base = &graph["classBoardBaseId"];
    let mut boards = rows(t, "userClassBoardSquare")?
        .iter()
        .filter(|r| r["classBoardBaseId"] == *base);
    let Some(board) = boards.next() else {
        return Ok(());
    };
    ensure!(boards.next().is_none(), "duplicate Grand class board");
    let mut seen = BTreeSet::new();
    for id in rows(board, "classBoardSquareIds")? {
        ensure!(
            seen.insert(id.as_i64().context("Grand square ID")?),
            "duplicate Grand square"
        );
        let square = unique(
            rows(master, "mstClassBoardSquare")?
                .iter()
                .filter(|r| r["classBoardBaseId"] == *base && r["id"] == *id),
        )?;
        let (field, table) = match n(square, "skillType")? {
            0 => continue,
            1 => ("classBoardAddPassiveSkills", "mstSkill"),
            2 => ("classBoardAddCommandSpells", "mstClassBoardCommandSpell"),
            _ => bail!("unknown Grand board effect"),
        };
        let target = &square["targetId"];
        by_id(master, table, target)?;
        let effects = rows_mut(actor, field)?;
        let level = n(square, "upSkillLv")?;
        if let Some(effect) = effects.iter_mut().find(|v| v["id"] == *target) {
            effect["lv"] = json!(
                n(effect, "lv")?
                    .checked_add(level)
                    .context("Grand skill overflow")?
            );
        } else {
            effects.push(json!({"id":target,"lv":level}));
        }
    }
    actor["grandClassBoardSquareIds"] = board["classBoardSquareIds"].clone();
    Ok(())
}

impl Plan<'_> {
    pub(super) fn complete(
        &self,
        master: &Value,
        view: &Value,
        party: &battle_party::Party<'_>,
        at: i64,
        fragment: &mut Value,
    ) -> Result<()> {
        let mut slots = rows(&fragment["myDeck"], "svts")?.clone();
        let actors = rows_mut(fragment, "userSvt")?;
        for slot in &mut slots {
            if slot["isFollowerSvt"] == true {
                continue;
            }
            let uid = n(slot, "userSvtId")?;
            let Some(b) = self.0.get(&uid) else { continue };
            let actor = actors
                .iter_mut()
                .find(|r| r["id"] == uid)
                .context("Grand actor")?;
            if !b.temporary || b.gear.is_some() {
                actor["grandSvt"] = json!(1);
                for (field, adjust, target) in [
                    ("hp", "adjustHp", "adjustGrandHp"),
                    ("atk", "adjustAtk", "adjustGrandAtk"),
                ] {
                    actor[target] = b.detail[adjust].clone();
                    actor[field] = json!(
                        n(actor, field)?
                            .checked_add(n(b.detail, adjust)?)
                            .context("Grand stat overflow")?
                    );
                }
                rows_mut(actor, "individuality")?
                    .extend(rows(b.detail, "adjustIndividuality")?.iter().cloned());
            }
            actor["useGrandBoard"] = json!(i64::from(!b.temporary && b.gear.is_some()));
            let Some((ids, change)) = b.gear else {
                continue;
            };
            if !b.temporary {
                board(master, view, actor, b.graph)?;
            }
            slot["userSvtEquipIds"] = json!(ids);
            slot["equipTarget2SkillChange"] = json!(change);
            for (i, id) in ids.iter().enumerate() {
                actor[format!("equipTargetId{}", i + 1)] = json!(id);
            }
            for (i, id) in ids.iter().enumerate() {
                if *id == 0 {
                    continue;
                }
                if !actors.iter().any(|r| r["id"] == *id) {
                    actors.push(party.actor(
                        by_id(view, "userSvt", &json!(id))?,
                        view,
                        at,
                        &[],
                        false,
                    )?);
                }
                if i == 1 && change == 1 {
                    let ce = actors
                        .iter_mut()
                        .find(|r| r["id"] == *id)
                        .context("Grand bond CE")?;
                    let skill = &unique(
                        rows(master, "mstConstant")?
                            .iter()
                            .filter(|r| r["name"] == "GRAND_FRIENDSHIP_EQUIP_SKILL_ID"),
                    )?["value"];
                    by_id(master, "mstSkill", skill)?;
                    for index in 1..=3 {
                        ce[format!("skillId{index}")] =
                            if index == 1 { skill.clone() } else { json!(0) };
                        ce[format!("skillLv{index}")] = json!(1);
                    }
                }
            }
        }
        fragment["myDeck"]["svts"] = json!(slots);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_board_loadout_does_not_import_overlapping_presets() -> Result<()> {
        let restriction = json!({"type":25,"id":1,"targetVals":[1]});
        let master = json!({"mstRestriction":[restriction],"mstSvt":[{"id":5,"classId":1},{"id":6,"type":6}],"mstGrandGraph":[{"id":9}],"mstGrandGraphDetail":[{"grandGraphId":9,"baseClassId":1}]});
        let t = json!({"userGame":[{"userId":3}],"userSvtGrand":[{"userId":3,"userSvtId":4,"svtId":5,"grandSvt":1,"grandGraphId":9,"equipTarget1":{"userSvtId":7}}],"userSvt":[{"userId":3,"id":4,"svtId":5},{"userId":3,"id":7,"svtId":6},{"userId":3,"id":8,"svtId":6},{"userId":3,"id":10,"svtId":11}]});
        let script = json!({"isUseGrandBoard":1,"ignoreSyncEquipGrand":1});
        let formation = json!({"definitions":[restriction]});
        let mut deck = json!({"svts":[{"userSvtId":4,"initPos":1,"userSvtEquipIds":[8,0,0],"svtEquipIds":[0]},{"userSvtId":10,"initPos":2,"userSvtEquipIds":[7]}]});
        let plan = prepare(&master, &t, &script, &formation, &mut deck)?;
        assert_eq!(plan.0[&4].gear, Some(([8, 0, 0], 0)));
        deck["svts"][0]["userSvtEquipIds"] = json!([7, 0, 0]);
        assert!(prepare(&master, &t, &script, &formation, &mut deck).is_err());
        Ok(())
    }
    #[test]
    fn malformed_grand_cannot_be_treated_as_unqualified() {
        let t = json!({"userSvtGrand":[{"userSvtId":4}],"userGame":[{"userId":3}],"userSvt":[{"userId":3,"id":4,"svtId":5}]});
        let mut deck = json!({"svts":[{"userSvtId":4,"initPos":1,"userSvtEquipIds":[]} ]});
        let master = json!({});
        let result = prepare(
            &master,
            &t,
            &json!({}),
            &json!({"definitions":[]}),
            &mut deck,
        );
        assert!(matches!(result, Err(e) if e.to_string().contains("servant identity")));
    }
    #[test]
    fn positions_do_not_grant_qualification() -> Result<()> {
        let restriction = json!({"type":25,"id":1,"targetVals":[1]});
        let master = json!({"mstRestriction":[restriction]});
        let t = json!({"userSvtGrand":[],"userGame":[{"userId":3}],"userSvt":[{"userId":3,"id":4,"svtId":5}]});
        let formation = json!({"definitions":[restriction]});
        let script = json!({"isUseGrandBoard":1});
        let mut deck = json!({"svts":[{"userSvtId":4,"initPos":1,"userSvtEquipIds":[]}]});
        assert!(
            prepare(&master, &t, &script, &formation, &mut deck)?
                .0
                .is_empty()
        );
        assert!(prepare(&master, &t, &json!({}), &formation, &mut deck).is_err());
        deck["svts"][0]["userSvtEquipIds"] = json!([1, 2]);
        assert!(prepare(&master, &t, &script, &formation, &mut deck).is_err());
        Ok(())
    }
    #[test]
    fn board_combines_levels_and_rejects_duplicates() -> Result<()> {
        let graph = json!({"classBoardBaseId":4});
        let master = json!({"mstClassBoardSquare":[{"classBoardBaseId":4,"id":3,"skillType":1,"targetId":8,"upSkillLv":2}],"mstSkill":[{"id":8}]});
        let mut t =
            json!({"userClassBoardSquare":[{"classBoardBaseId":4,"classBoardSquareIds":[3]}]});
        let mut actor = json!({"classBoardAddPassiveSkills":[{"id":8,"lv":1}]});
        board(&master, &t, &mut actor, &graph)?;
        assert_eq!(
            actor["classBoardAddPassiveSkills"],
            json!([{"id":8,"lv":3}])
        );
        t["userClassBoardSquare"][0]["classBoardSquareIds"] = json!([3, 3]);
        assert!(board(&master, &t, &mut actor, &graph).is_err());
        Ok(())
    }
}
