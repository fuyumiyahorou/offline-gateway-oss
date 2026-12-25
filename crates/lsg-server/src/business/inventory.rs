//! Native inventory moves and sales; proposals commit through the gateway WAL transaction.
use super::*;

pub const ROUTES: &[&str] = &["/storage/takein", "/storage/takeout", "/shop/sellSvt"];

fn definition(master: &Value, sid: &Value) -> Result<Value> {
    Ok(rows(master, "mstSvt")?
        .iter()
        .find(|r| r["id"] == *sid)
        .context("unknown inventory definition")?
        .clone())
}
fn constant(master: &Value, name: &str) -> Result<i64> {
    rows(master, "mstConstant")?
        .iter()
        .find(|r| r["name"] == name)
        .and_then(|r| r["value"].as_i64())
        .context("inventory constant")
}
fn integer(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("inventory integer {key}"))
}
// Actor and equipment instances share one inventory. Command codes,
// definitions and formation positions each have their own namespace.
pub(super) fn unique_inventory(tables: &Value) -> Result<()> {
    let mut seen = BTreeSet::new();
    for row in training::list(tables, "userSvt").chain(training::list(tables, "userSvtStorage")) {
        let id = integer(row, "id")?;
        ensure!(id > 0 && seen.insert(id), "ambiguous inventory instance");
    }
    Ok(())
}

pub(super) fn unique_codes(tables: &Value) -> Result<()> {
    let mut seen = BTreeSet::new();
    for row in training::list(tables, "userCommandCode") {
        let id = integer(row, "id")?;
        ensure!(id > 0 && seen.insert(id), "ambiguous command code instance");
    }
    Ok(())
}

fn nested_reference(value: &Value, id: i64) -> bool {
    match value {
        Value::Object(o) => {
            [
                "userSvtId",
                "userSvtEquipId",
                "equipTargetId1",
                "equipTargetId2",
                "equipTargetId3",
            ]
            .iter()
            .any(|k| o.get(k).is_some_and(|v| *v == id))
                || o.values().any(|v| nested_reference(v, id))
        }
        Value::Array(a) => a.iter().any(|v| nested_reference(v, id)),
        _ => false,
    }
}
// Wave links are local slot numbers, not owned card instances. Actual
// actor and equipment references are checked on the slots themselves.
pub(super) fn validate_wave_links(info: &Value) -> Result<()> {
    for wave in info["waveSvts"].as_array().into_iter().flatten() {
        let o = wave.as_object().context("wave schema")?;
        ensure!(
            o.len() == 2 && o.contains_key("wave") && o.contains_key("uniqueIds"),
            "unknown wave schema"
        );
        for link in rows(wave, "uniqueIds")? {
            ensure!(
                link.as_i64().is_some_and(|v| v > 0)
                    && rows(info, "svts")?.iter().any(|slot| slot["id"] == *link),
                "unresolved wave slot"
            );
        }
    }
    Ok(())
}

#[test]
fn wave_slot_numbers_do_not_reserve_inventory_ids() -> Result<()> {
    let mut t = json!({"userEventDeck":[{"deckInfo":{
        "waveSvts":[{"wave":1,"uniqueIds":[7]}],
        "svts":[{"id":7,"userSvtId":101,"userSvtEquipIds":[202]}]
    }}]});
    unassigned(&t, 7)?;
    assert!(unassigned(&t, 101).is_err());
    assert!(unassigned(&t, 202).is_err());
    t["userEventDeck"][0]["deckInfo"]["waveSvts"][0]["uniqueIds"][0] = json!(8);
    assert!(unassigned(&t, 7).is_err());
    Ok(())
}

pub fn unassigned(tables: &Value, id: i64) -> Result<()> {
    for name in ["userDeck", "userEventDeck"] {
        for deck in tables[name].as_array().into_iter().flatten() {
            let info = &deck["deckInfo"];
            validate_wave_links(info)?;
            for entry in info["svts"].as_array().into_iter().flatten() {
                // Guest instance numbers are owned by a different account.
                if entry["isFollowerSvt"] == true
                    || entry["npcFollowerSvtId"].as_i64().is_some_and(|v| v > 0)
                {
                    continue;
                }
                ensure!(
                    entry["userSvtId"] != id
                        && entry["userSvtEquipId"] != id
                        && !entry["userSvtEquipIds"]
                            .as_array()
                            .is_some_and(|a| a.contains(&json!(id))),
                    "card assigned to deck"
                );
            }
        }
    }
    for table in ["userSvtLeader", "userSvtGrand", "userRecommendSupport"] {
        ensure!(
            !nested_reference(&tables[table], id),
            "card assigned to support or grand"
        );
    }
    ensure!(
        !tables["userSvt"].as_array().into_iter().flatten().any(|r| [
            "equipTargetId1",
            "equipTargetId2",
            "equipTargetId3"
        ]
        .iter()
        .any(|k| r[*k] == id)),
        "equipped craft essence"
    );
    Ok(())
}
fn idle(tables: &Value) -> Result<()> {
    ensure!(
        tables["userGame"].as_array().is_some_and(|a| a.len() == 1),
        "one account required"
    );
    ensure!(
        !tables["battle"].as_array().is_some_and(|a| !a.is_empty()),
        "active battle"
    );
    Ok(())
}
fn retained_servant(master: &Value, tables: &Value, storage: bool) -> Result<()> {
    let mut found = false;
    for row in rows(tables, "userSvt")? {
        let kind = integer(&definition(master, &row["svtId"])?, "type")?;
        found |= (kind == 1 || !storage && kind == 2) && integer(row, "status")? & 4 == 0;
    }
    ensure!(found, "at least one owned servant must remain");
    Ok(())
}
const MAX_INVENTORY_SELECTION: usize = 16_384;

fn selection(fields: &Fields, name: &str, maximum: usize, packets: bool) -> Result<Vec<i64>> {
    let values = array_field(fields, name)?;
    ensure!(values.len() <= maximum, "inventory selection exceeds bound");
    let mut ids = Vec::new();
    let mut unique = BTreeSet::new();
    for value in values {
        let id = if packets {
            ensure!(
                value.as_object().is_some_and(|o| o.len() == 2) && value["num"] == 1,
                "sale UseSvtHash required"
            );
            integer(&value, "id")?
        } else {
            value.as_i64().context("inventory identity")?
        };
        ensure!(
            id > 0 && unique.insert(id),
            "duplicate or invalid inventory identity"
        );
        ids.push(id);
    }
    Ok(ids)
}
pub fn transfer(master: &Value, tables: &mut Value, path: &str, fields: &Fields) -> Result<Value> {
    idle(tables)?;
    unique_inventory(tables)?;
    let ids = selection(fields, "userSvtIds", MAX_INVENTORY_SELECTION, false)?;
    ensure!(!ids.is_empty(), "empty storage selection");
    let takeout = path == "/storage/takeout";
    let (source, target) = if takeout {
        ("userSvtStorage", "userSvt")
    } else {
        ("userSvt", "userSvtStorage")
    };
    let scope = &tables["userGame"][0]["userId"];
    let game = &tables["userGame"][0];
    let mut selected = Vec::new();
    let mut increments = [0_i64; 2];
    for id in &ids {
        let row = rows(tables, source)?
            .iter()
            .find(|r| r["id"] == *id)
            .context("storage card missing")?;
        let def = definition(master, &row["svtId"])?;
        let kind = integer(&def, "type")?;
        ensure!(
            row["userId"] == *scope && matches!(kind, 1 | 3 | 6 | 7 | 12),
            "protected storage card"
        );
        ensure!(
            matches!(integer(row, "status")?, 0 | 16) && row["status2"] == 0,
            "locked or protected storage status"
        );
        ensure!(
            game["favoriteUserSvtId"] != *id && game["pushUserSvtId"] != *id,
            "favorite storage card"
        );
        ensure!(
            !master["mstEventSvt"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| r["svtId"] == row["svtId"] && r["script"]["isProtectedDuringEvent"] == 1),
            "event protected storage card"
        );
        unassigned(tables, *id)?;
        if matches!(kind, 1 | 3 | 7 | 12) {
            increments[0] += 1;
        } else if integer(&def, "flag")? & 4 == 0 {
            increments[1] += 1;
        }
        selected.push(row.clone());
    }
    ensure!(
        increments.iter().sum::<i64>() <= 999,
        "ordinary storage selection exceeds 999"
    );
    let mut counts = [0_i64; 2];
    for row in rows(tables, target)? {
        if integer(row, "status")? & 4 != 0 {
            continue;
        }
        let def = definition(master, &row["svtId"])?;
        match integer(&def, "type")? {
            1 | 2 | 3 | 7 | 12 => counts[0] += 1,
            6 | 8 if integer(&def, "flag")? & 4 == 0 => counts[1] += 1,
            _ => {}
        }
    }
    for (index, main, adjust, base) in [
        (0, "svtKeep", "svtStorageAdjust", "MAX_USER_SVT_STORAGE"),
        (
            1,
            "svtEquipKeep",
            "svtEquipStorageAdjust",
            "MAX_USER_SVT_EQUIP_STORAGE",
        ),
    ] {
        let limit = if takeout {
            integer(game, main)?
        } else {
            integer(game, adjust)?
                .checked_add(constant(master, base)?)
                .context("storage capacity overflow")?
        };
        ensure!(
            (0..i32::MAX as i64).contains(&limit),
            "storage capacity outside Int32"
        );
        ensure!(
            increments[index] == 0 || counts[index] + increments[index] <= limit,
            "storage destination full"
        );
    }
    let moving: BTreeSet<_> = ids.into_iter().collect();
    rows_mut(tables, source)?.retain(|r| !r["id"].as_i64().is_some_and(|id| moving.contains(&id)));
    rows_mut(tables, target)?.extend(selected);
    retained_servant(master, tables, true)?;
    Ok(json!({}))
}
// Only a confirmed sale can remove an owned card from a party. Keep
// guest slots and support settings in their separate identity domains.
fn detach_sale_equipment(master: &Value, tables: &mut Value, ids: &[i64]) -> Result<()> {
    let selected: BTreeSet<_> = ids.iter().copied().collect();
    let scope = integer(&tables["userGame"][0], "userId")?;
    let mut gear = BTreeMap::new();
    for row in rows(tables, "userSvt")? {
        let id = integer(row, "id")?;
        if selected.contains(&id) && row["userId"] == scope {
            gear.insert(id, integer(row, "svtId")?);
        }
    }
    for name in ["userDeck", "userEventDeck"] {
        for deck in tables[name].as_array_mut().into_iter().flatten() {
            let owned = deck.get("userId").is_none_or(|v| *v == scope);
            for slot in rows_mut(&mut deck["deckInfo"], "svts")? {
                if slot["isFollowerSvt"] == true
                    || slot["npcFollowerSvtId"].as_i64().unwrap_or(0) > 0
                {
                    continue;
                }
                if let Some(sid) = slot["userSvtId"].as_i64().and_then(|id| gear.get(&id)) {
                    ensure!(
                        owned
                            && definition(master, &json!(sid))?["type"] == 1
                            && slot.get("svtId").is_none_or(|v| *v == 0 || *v == *sid),
                        "invalid party actor"
                    );
                    slot["userSvtId"] = json!(0);
                    for key in ["svtId", "userSvtEquipId", "equipTarget2SkillChange"] {
                        if slot.get(key).is_some() {
                            slot[key] = json!(0);
                        }
                    }
                    for key in ["userSvtEquipIds", "svtEquipIds"] {
                        if let Some(values) = slot.get_mut(key) {
                            values
                                .as_array_mut()
                                .context("party equipment array")?
                                .fill(json!(0));
                        }
                    }
                    continue;
                }
                let Some(refs) = slot["userSvtEquipIds"].as_array() else {
                    continue;
                };
                for index in 0..refs.len() {
                    let Some(sid) = slot["userSvtEquipIds"][index]
                        .as_i64()
                        .and_then(|id| gear.get(&id))
                    else {
                        continue;
                    };
                    ensure!(
                        owned && definition(master, &json!(sid))?["type"] == 6,
                        "invalid party equipment owner or type"
                    );
                    if let Some(native) = slot["svtEquipIds"].get(index) {
                        ensure!(*native == 0 || *native == *sid, "party equipment mismatch");
                        slot["svtEquipIds"][index] = json!(0);
                    }
                    slot["userSvtEquipIds"][index] = json!(0);
                }
            }
        }
    }
    Ok(())
}

pub fn sell(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    idle(tables)?;
    unique_inventory(tables)?;
    // Bulk selection can include the entire inventory. Each packet must
    // still refer to a distinct instance in its own inventory namespace.
    let sale = |field, table| {
        let available = rows(tables, table)?.len();
        selection(fields, field, available.min(MAX_INVENTORY_SELECTION), true)
    };
    let cards = sale("sellData", "userSvt")?;
    let codes = sale("sellCommandCode", "userCommandCode")?;
    if !codes.is_empty() {
        unique_codes(tables)?;
    }
    ensure!(!cards.is_empty() || !codes.is_empty(), "empty sale");
    // Validate and credit the entire batch before exposing any removals.
    let destination = tables;
    let mut proposal = destination.clone();
    let tables = &mut proposal;
    detach_sale_equipment(master, tables, &cards)?;
    let scope = &tables["userGame"][0]["userId"];
    let mut gains = [0_i64; 3];
    let mut add = |def: &Value, multiplier: i64| -> Result<()> {
        for (index, field) in ["sellQp", "sellMana", "sellRarePri"].iter().enumerate() {
            let price = integer(def, field)?;
            ensure!((0..i32::MAX as i64).contains(&price), "invalid sale price");
            gains[index] = gains[index]
                .checked_add(price.checked_mul(multiplier).context("sale overflow")?)
                .context("sale overflow")?;
        }
        Ok(())
    };
    for id in &cards {
        let row = rows(tables, "userSvt")?
            .iter()
            .find(|r| r["id"] == *id)
            .context("sale card missing")?;
        ensure!(
            row["userId"] == *scope
                && matches!(integer(row, "status")?, 0 | 16)
                && row.get("status2").unwrap_or(&json!(0)) == 0,
            "locked or protected sale card"
        );
        let game = &tables["userGame"][0];
        ensure!(
            game["favoriteUserSvtId"] != *id && game["pushUserSvtId"] != *id,
            "favorite sale card"
        );
        unassigned(tables, *id)?;
        let def = definition(master, &row["svtId"])?;
        let kind = integer(&def, "type")?;
        ensure!(
            matches!(kind, 1 | 3 | 6 | 7 | 8 | 12),
            "Starter or unsupported sale card"
        );
        let combine = master["mstCombine"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["id"] == def["combineMaterialId"]);
        let multiplier = if combine.is_some_and(|r| r["type"] == 3) {
            1
        } else if kind == 1 {
            let level = integer(row, "treasureDeviceLv1")?;
            ensure!((1..=5).contains(&level), "invalid NP sale level");
            level
        } else {
            let limit = integer(row, "limitCount")?;
            ensure!((0..=4).contains(&limit), "invalid craft sale limit");
            limit + 1
        };
        add(&def, multiplier)?;
    }
    for id in &codes {
        let row = rows(tables, "userCommandCode")?
            .iter()
            .find(|r| r["id"] == *id)
            .context("sale code missing")?;
        ensure!(
            row["userId"] == *scope
                && row.get("status").unwrap_or(&json!(0)) == 0
                && row.get("status2").unwrap_or(&json!(0)) == 0,
            "locked or foreign code"
        );
        ensure!(
            !rows(tables, "userSvtCommandCode")?
                .iter()
                .any(|r| r["userCommandCodeIds"]
                    .as_array()
                    .is_some_and(|a| a.contains(&json!(id)))),
            "engraved code"
        );
        let def = rows(master, "mstCommandCode")?
            .iter()
            .find(|r| r["id"] == row["commandCodeId"])
            .context("code definition")?;
        add(def, 1)?;
    }
    let removed: BTreeSet<_> = cards.into_iter().collect();
    rows_mut(tables, "userSvt")?
        .retain(|r| !r["id"].as_i64().is_some_and(|id| removed.contains(&id)));
    retained_servant(master, tables, false)?;
    if tables.get("userSvtAppendPassiveSkillLv").is_some() {
        rows_mut(tables, "userSvtAppendPassiveSkillLv")?.retain(|r| {
            !r["userSvtId"]
                .as_i64()
                .is_some_and(|id| removed.contains(&id))
        });
    }
    rows_mut(tables, "userCommandCode")?
        .retain(|r| !r["id"].as_i64().is_some_and(|id| codes.contains(&id)));
    for (index, item) in [1, 3, 18].iter().enumerate() {
        if gains[index] > 0 {
            present::item_credit(master, tables, *item, gains[index], at)?;
        }
    }
    *destination = proposal;
    Ok(json!({}))
}
