//! Native command-code slots and footprint upgrades shared by all copies of a servant.
use super::training::{def, list, n};
use super::*;
pub const ROUTES: &[&str] = &[
    "/commandCode/unlock",
    "/commandCode/attach",
    "/commandCode/detach",
    "/card/commandCardExceed",
];
fn owner(master: &Value, tables: &Value, sid: i64) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let scope = &tables["userGame"][0]["userId"];
    let definition = def(master, &json!(sid))?;
    ensure!(
        matches!(n(definition, "type")?, 1 | 2)
            && list(tables, "userSvt").any(|r| r["svtId"] == sid
                && r["userId"] == *scope
                && r["status"]
                    .as_i64()
                    .is_some_and(|s| matches!(s, 0 | 1 | 16 | 17))),
        "owned ordinary command servant required"
    );
    Ok(scope.clone())
}
fn project(tables: &mut Value, sid: i64, field: &str, value: &Value, at: i64) -> Result<()> {
    let scope = tables["userGame"][0]["userId"].clone();
    let copies: BTreeSet<_> = list(tables, "userSvt")
        .chain(list(tables, "userSvtStorage"))
        .filter(|r| r["svtId"] == sid)
        .filter_map(|r| r["id"].as_i64())
        .collect();
    for table in ["userSvtLeader", "userSvtGrand", "userRecommendSupport"] {
        for parent in rows_mut(tables, table)? {
            let row = if table == "userRecommendSupport" {
                &mut parent["userSvtLeaderInfo"]
            } else {
                parent
            };
            if !row["userSvtId"]
                .as_i64()
                .is_some_and(|id| copies.contains(&id))
            {
                continue;
            }
            ensure!(
                row["userId"] == scope && row["svtId"] == sid && row[field].is_array(),
                "command support cache owner/schema"
            );
            row[field] = value.clone();
            row["updatedAt"] = json!(at);
        }
    }
    Ok(())
}
pub fn code(
    master: &Value,
    tables: &mut Value,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    inventory::unique_inventory(tables)?;
    inventory::unique_codes(tables)?;
    let sid = number(fields, "svtId")?;
    let idx = number(fields, "idx")?;
    ensure!(
        sid > 0 && (0..5).contains(&idx),
        "command-code card selector"
    );
    let idx = idx as usize;
    let scope = owner(master, tables, sid)?;
    let existing = list(tables, "userSvtCommandCode").find(|r| r["svtId"] == sid);
    let slots = existing
        .map(|r| {
            r["userCommandCodeIds"]
                .as_array()
                .cloned()
                .context("code slots")
        })
        .transpose()?
        .unwrap_or_else(|| vec![json!(-1); 5]);
    ensure!(
        slots.len() == 5
            && slots.iter().all(|v| v.as_i64().is_some_and(|v| v >= -1))
            && existing.is_none_or(|r| r["userId"] == scope),
        "owned five-slot code registry"
    );
    let old = slots[idx].as_i64().context("code slot")?;
    if existing.is_none() {
        rows_mut(tables, "userSvtCommandCode")?
            .push(json!({"userId":scope,"svtId":sid,"userCommandCodeIds":slots,"createdAt":at}));
    }
    let mut affected = BTreeSet::from([sid]);
    let new = match path {
        "/commandCode/unlock" => {
            ensure!(old == -1, "code slot already unlocked");
            let recipe = list(master, "mstSvtCommandCodeUnlock")
                .find(|r| r["svtId"] == sid && r["cardIdx"] == idx)
                .context("code opener recipe")?;
            progression::spend(tables, recipe, at)?;
            0
        }
        "/commandCode/detach" => {
            ensure!(old > 0, "code slot empty");
            0
        }
        "/commandCode/attach" => {
            let new = number(fields, "userCommandCodeId")?;
            let attached = number(fields, "attachedUserCommandCodeId")?;
            ensure!(
                old >= 0 && attached == old && new > 0 && new != old,
                "stale attached code or locked slot"
            );
            let code = list(tables, "userCommandCode")
                .find(|r| r["id"] == new)
                .context("command code instance")?;
            ensure!(
                code["userId"] == scope
                    && code.get("status").and_then(Value::as_i64).unwrap_or(0) <= 1
                    && code.get("status").and_then(Value::as_i64).unwrap_or(0) >= 0
                    && code.get("status2").and_then(Value::as_i64).unwrap_or(0) == 0
                    && list(master, "mstCommandCode").any(|r| r["id"] == code["commandCodeId"]),
                "owned available code required"
            );
            let mut found = false;
            for record in rows_mut(tables, "userSvtCommandCode")? {
                ensure!(
                    record["userId"] == scope
                        && record["userCommandCodeIds"]
                            .as_array()
                            .is_some_and(|a| a.len() == 5),
                    "code registry owner/schema"
                );
                let mut changed = false;
                for value in record["userCommandCodeIds"]
                    .as_array_mut()
                    .context("code registry slots")?
                {
                    if *value == new {
                        ensure!(!found, "code engraved in multiple slots");
                        found = true;
                        *value = json!(0);
                        changed = true;
                    }
                }
                if changed {
                    affected.insert(n(record, "svtId")?);
                    if record.get("updatedAt").is_some() {
                        record["updatedAt"] = json!(at);
                    }
                }
            }
            new
        }
        _ => bail!("unknown code operation"),
    };
    let row = rows_mut(tables, "userSvtCommandCode")?
        .iter_mut()
        .find(|r| r["svtId"] == sid)
        .context("code registry")?;
    row["userCommandCodeIds"][idx] = json!(new);
    if row.get("updatedAt").is_some() {
        row["updatedAt"] = json!(at);
    }
    for sid in affected {
        let record = list(tables, "userSvtCommandCode")
            .find(|r| r["svtId"] == sid)
            .context("code registry")?;
        let mut values = Vec::new();
        for (idx, id) in record["userCommandCodeIds"]
            .as_array()
            .context("code slots")?
            .iter()
            .enumerate()
        {
            if id.as_i64().is_some_and(|v| v > 0) {
                let code = list(tables, "userCommandCode")
                    .find(|r| r["id"] == *id && r["userId"] == scope)
                    .context("equipped code missing")?;
                values.push(
                    json!({"idx":idx,"commandCodeId":code["commandCodeId"],"userCommandCodeId":id}),
                );
            }
        }
        project(tables, sid, "commandCode", &json!(values), at)?;
    }
    Ok(json!({}))
}
pub fn footprint(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    let id = number(fields, "userSvtId")?;
    let idx = number(fields, "idx")?;
    ensure!((0..5).contains(&idx), "footprint card index");
    let target = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("footprint target")?
        .clone();
    let sid = n(&target, "svtId")?;
    let scope = owner(master, tables, sid)?;
    ensure!(target["userId"] == scope, "footprint target owner");
    let definition = def(master, &target["svtId"])?;
    let uses = unpack(fields.get("useItems").context("footprint uses")?)?;
    let uses = uses.as_object().context("footprint item dictionary")?;
    ensure!(
        (1..=10).contains(&uses.len()),
        "bounded footprint selection"
    );
    let mut selections = Vec::new();
    let mut amount = 0;
    for (key, value) in uses {
        let ident = key.parse::<i64>()?;
        let quantity = value.as_i64().context("footprint quantity")?;
        ensure!(
            ident > 0 && ident.to_string() == *key && (1..=25).contains(&quantity),
            "footprint item selector"
        );
        amount += quantity;
        selections.push((ident, quantity));
    }
    ensure!(amount <= 25, "footprint batch exceeds 25");
    selections.sort();
    let row = list(tables, "userSvtCommandCard").find(|r| r["svtId"] == sid);
    let mut params = row
        .map(|r| {
            r["commandCardParam"]
                .as_array()
                .cloned()
                .context("footprint params")
        })
        .transpose()?
        .unwrap_or_else(|| vec![json!(0); 5]);
    ensure!(
        params.len() == 5
            && params
                .iter()
                .all(|v| v.as_i64().is_some_and(|v| (0..=500).contains(&v)))
            && row.is_none_or(|r| r["userId"] == scope),
        "owned footprint parameters"
    );
    let idx = idx as usize;
    let mut current = params[idx].as_i64().context("footprint parameter")?;
    let mut qp = 0_i64;
    let mut rank_rows = list(master, "mstCommandCardRankParam").collect::<Vec<_>>();
    rank_rows.sort_by_key(|r| r["rankMaxParam"].as_i64().unwrap_or(0));
    for (ident, quantity) in &selections {
        let item = list(master, "mstItem")
            .find(|r| r["id"] == *ident)
            .context("footprint item")?;
        ensure!(
            item["type"] == 25 && item["value"] == 20,
            "saved footprint item required"
        );
        if let Some(classes) = item["script"]["validClassIds"].as_array() {
            ensure!(
                classes.is_empty() || classes.contains(&definition["classId"]),
                "footprint class restriction"
            );
        }
        for _ in 0..*quantity {
            ensure!(current + 20 <= 500, "footprint cap exceeded");
            let recipe = rank_rows
                .iter()
                .find(|r| r["rankMaxParam"].as_i64().is_some_and(|v| current <= v))
                .context("footprint QP rank")?;
            ensure!(
                recipe["useItemNum"] == 1 && n(recipe, "useQp")? >= 0,
                "footprint QP recipe"
            );
            qp += n(recipe, "useQp")?;
            current += 20;
        }
    }
    ensure!(
        n(&tables["userGame"][0], "qp")? >= qp,
        "footprint QP shortage"
    );
    for (ident, quantity) in selections {
        workshop::spend_item(tables, "userItem", "itemId", ident, quantity, at)?;
    }
    params[idx] = json!(current);
    if !list(tables, "userSvtCommandCard").any(|r| r["svtId"] == sid) {
        rows_mut(tables,"userSvtCommandCard")?.push(json!({"userId":scope,"svtId":sid,"commandCardParam":[0,0,0,0,0],"createdAt":at,"updatedAt":at}));
    }
    let row = rows_mut(tables, "userSvtCommandCard")?
        .iter_mut()
        .find(|r| r["svtId"] == sid)
        .context("footprint row")?;
    row["commandCardParam"] = json!(params);
    row["updatedAt"] = json!(at);
    tables["userGame"][0]["qp"] = json!(n(&tables["userGame"][0], "qp")? - qp);
    tables["userGame"][0]["updatedAt"] = json!(at);
    project(tables, sid, "commandCardParam", &json!(params), at)?;
    Ok(json!({}))
}
