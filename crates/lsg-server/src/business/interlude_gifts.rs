//! Permanent-story rights and first-body delivery preparation, before boxing.
use super::*;
type Proposal = (Value, BTreeMap<String, i64>, Vec<Value>, Value);
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("interlude gift integer {k}"))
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
fn owner(t: &Value, scope: i64) -> Result<()> {
    for name in ["userGame", "tblUserGame"] {
        ensure!(
            rows(t, name)?.len() == 1 && t[name][0]["userId"] == scope,
            "permanent story reward owner"
        );
    }
    Ok(())
}
fn held(t: &Value, scope: i64, sid: i64) -> bool {
    ["userSvt", "userSvtStorage"].iter().any(|name| {
        t[*name]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["svtId"] == sid)
    }) || t["userSvtCollection"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|r| {
            r["svtId"] == sid && (r["status"] == 2 || r["maxLv"].as_i64().is_some_and(|v| v > 0))
        })
        || t["userPresentBox"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["receiveUserId"] == scope && r["giftType"] == 1 && r["objectId"] == sid)
}
fn credit(master: &Value, t: &mut Value, scope: i64, id: i64, qty: i64, at: i64) -> Result<()> {
    ensure!(
        (1..=i32::MAX as i64).contains(&qty) && at > 0,
        "positive permanent reward amount and clock"
    );
    owner(t, scope)?;
    let items: Vec<_> = rows(master, "mstItem")?
        .iter()
        .filter(|r| r["id"] == id)
        .collect();
    ensure!(items.len() == 1, "unique permanent item");
    let item = items[0];
    ensure!(
        item["eventId"] == 0 && n(item, "startedAt")? <= at && at < n(item, "endedAt")?,
        "permanent reward lifetime or event differs"
    );
    let constants: BTreeMap<_, _> = ["mstConstant", "mstConstantLong"]
        .iter()
        .flat_map(|key| master[*key].as_array().into_iter().flatten())
        .filter_map(|r| Some((r["name"].as_str()?, r["value"].as_i64()?)))
        .collect();
    let cap = |name: &str| {
        constants
            .get(name)
            .copied()
            .with_context(|| format!("reward constant {name}"))
    };
    if id == 1 || id == 2 || id == 18 {
        let (field, limit) = match id {
            1 => ("qp", cap("MAX_QP")?),
            2 => ("stone", cap("MAX_STONE")?),
            _ => ("rarePri", cap("MAX_RARE_PRI")?),
        };
        let current = n(&t["userGame"][0], field)?;
        ensure!(
            current >= 0 && current <= limit - qty,
            "permanent wallet capacity"
        );
        if id == 2 {
            let game = &t["userGame"][0];
            ensure!(
                n(game, "freeStone")? >= 0
                    && n(game, "chargeStone")? >= 0
                    && n(game, "stone")? == n(game, "freeStone")? + n(game, "chargeStone")?,
                "free/paid stone balance"
            );
            let free = n(game, "freeStone")?;
            t["userGame"][0]["freeStone"] = json!(free + qty);
        }
        if id == 18 {
            let mirrors: Vec<_> = rows(t, "userItem")?
                .iter()
                .filter(|r| r["itemId"] == 18)
                .collect();
            ensure!(
                mirrors.len() <= 1 && mirrors.first().is_none_or(|r| r["num"] == current),
                "rare prism mirror differs"
            );
            if let Some(row) = rows_mut(t, "userItem")?
                .iter_mut()
                .find(|r| r["itemId"] == 18)
            {
                row["num"] = json!(current + qty);
                row["updatedAt"] = json!(at);
            }
        }
        t["userGame"][0][field] = json!(current + qty);
        t["userGame"][0]["updatedAt"] = json!(at);
        return Ok(());
    }
    let coins = item["type"] == 29;
    let (table, field, ident) = if coins {
        ("userSvtCoin", "svtId", n(item, "value")?)
    } else {
        ("userItem", "itemId", id)
    };
    if coins {
        ensure!(
            rows(master, "mstSvt")?.iter().any(|r| r["id"] == ident),
            "coin servant missing"
        );
    }
    let mut seen = BTreeSet::new();
    for row in rows(t, table)? {
        ensure!(
            row["userId"] == scope && seen.insert(n(row, field)?) && n(row, "num")? >= 0,
            "permanent reward inventory differs"
        );
    }
    let mut maximum = n(item, "maxNum")?;
    if maximum == 0 {
        maximum = i32::MAX as i64;
    }
    if id == 3 {
        maximum = maximum.min(cap("MAX_MANA")?);
    }
    let current = rows(t, table)?
        .iter()
        .find(|r| r[field] == ident)
        .map(|r| n(r, "num"))
        .transpose()?
        .unwrap_or(0);
    ensure!(
        current
            .checked_add(qty)
            .context("permanent reward overflow")?
            <= maximum,
        "permanent item capacity"
    );
    if !rows(t, table)?.iter().any(|r| r[field] == ident) {
        rows_mut(t, table)?
            .push(json!({"userId":scope,field:ident,"num":0,"createdAt":at,"updatedAt":at}));
    }
    let row = rows_mut(t, table)?
        .iter_mut()
        .find(|r| r[field] == ident)
        .context("permanent reward inventory")?;
    row["num"] = json!(current + qty);
    row["updatedAt"] = json!(at);
    Ok(())
}
pub fn prepare(
    master: &Value,
    tables: &Value,
    counters: &BTreeMap<String, i64>,
    gifts: &[Value],
    at: i64,
    boosted: bool,
) -> Result<Proposal> {
    let scope = n(&tables["userGame"][0], "userId")?;
    owner(tables, scope)?;
    ensure!(at > 0, "explicit story gift clock");
    let mut after = tables.clone();
    let mut counts = counters.clone();
    let mut remaining = Vec::new();
    let mut rights = Vec::new();
    let mut skipped = Vec::new();
    for gift in gifts {
        let mut matched = false;
        for source in rows(master, "mstGift")?
            .iter()
            .filter(|source| source["id"] == gift["id"])
        {
            if !boosted {
                if source == gift {
                    matched = true;
                    break;
                }
            } else {
                let mut source = source.clone();
                let rate = if source["type"] == 2 && source["objectId"] == 2 {
                    10
                } else if source["type"] == 2 && source["objectId"] == 4001 {
                    5
                } else {
                    1
                };
                source["num"] = json!(
                    n(&source, "num")?
                        .checked_mul(rate)
                        .context("boosted story gift overflow")?
                );
                if source == *gift {
                    matched = true;
                    break;
                }
            }
        }
        ensure!(
            matched
                && n(gift, "num")? > 0
                && ["args", "isAdd", "eventGroupId", "fromType"]
                    .iter()
                    .all(|k| !truth(&gift[*k])),
            "versioned permanent gift declaration or modifier differs"
        );
        let kind = n(gift, "type")?;
        let id = n(gift, "objectId")?;
        if kind == 6 {
            rights.push(json!({"kind":"temporary-story-servant","source":gift,"permanent_body_granted":false,"offline_rule":"source-owned-party-straight-through"}));
            continue;
        }
        if kind == 9 {
            let (sid, cid) = (id / 100, id % 100);
            let already = rows(&after, "userSvtCollection")?
                .iter()
                .find(|r| r["svtId"] == sid)
                .and_then(|r| r["costumeIds"].as_array())
                .is_some_and(|ids| {
                    ids.iter()
                        .any(|v| v.as_i64().is_some_and(|v| v.unsigned_abs() == cid as u64))
                });
            if !already {
                workshop::grant_costume_right(master, &mut after, scope, id, at)?;
            }
            rights.push(
                json!({"kind":"costume-opening-right","source":gift,"already_owned":already}),
            );
            continue;
        }
        let servant = rows(master, "mstSvt")?.iter().rev().find(|r| r["id"] == id);
        if [1, 7].contains(&kind)
            && servant.is_some_and(|r| matches!(r["type"].as_i64(), Some(1 | 7)))
        {
            ensure!(
                gift["num"] == 1 && gift["lv"] == 1 && gift["limitCount"] == 0,
                "single source permanent servant body required"
            );
            let key = format!("interlude:first-body:{id}");
            let before = counts.get(&key).copied().unwrap_or(0);
            ensure!([0, 1].contains(&before), "first-body ledger differs");
            let present = held(&after, scope, id);
            counts.insert(key, 1);
            if before != 0 || present {
                skipped.push(json!({"source":gift,"reason":"already-owned-or-pending-first-body"}));
                continue;
            }
            let mut normalized = gift.clone();
            normalized["type"] = json!(1);
            remaining.push(normalized.clone());
            rights.push(json!({"kind":"first-permanent-servant-body","source":gift,"gift":normalized,"delivered_by":"shared-story-present-box","coins_granted_before_claim":0}));
            continue;
        }
        if kind == 2 {
            let item = rows(master, "mstItem")?
                .iter()
                .rev()
                .find(|r| r["id"] == id)
                .context("saved permanent story item missing")?;
            if matches!(item["type"].as_i64(), Some(3 | 5 | 22)) {
                credit(master, &mut after, scope, id, n(gift, "num")?, at)?;
                rights.push(json!({"kind":"saved-permanent-item","source":gift,"item_id":id,"num":gift["num"]}));
                continue;
            }
            if truth(&item["eventId"]) || matches!(item["type"].as_i64(), Some(14 | 15)) {
                let owned: Vec<_> = rows(&after, "userItem")?
                    .iter()
                    .filter(|r| r["itemId"] == id)
                    .collect();
                ensure!(
                    owned.len() <= 1 && owned.iter().all(|r| r["userId"] == scope),
                    "unique owned event inventory required"
                );
                let current = owned.first().map(|r| n(r, "num")).transpose()?.unwrap_or(0);
                let mut cap = n(item, "maxNum")?;
                if cap == 0 {
                    cap = i32::MAX as i64;
                }
                let qty = n(gift, "num")?;
                ensure!(
                    current >= 0 && current <= cap - qty,
                    "story event item capacity"
                );
                if owned.is_empty() {
                    rows_mut(&mut after, "userItem")?.push(
                        json!({"userId":scope,"itemId":id,"num":0,"createdAt":at,"updatedAt":at}),
                    );
                }
                let row = rows_mut(&mut after, "userItem")?
                    .iter_mut()
                    .find(|r| r["itemId"] == id)
                    .context("event story item")?;
                row["num"] = json!(current + qty);
                row["updatedAt"] = json!(at);
                rights
                    .push(json!({"kind":"saved-event-item","source":gift,"item_id":id,"num":qty}));
                continue;
            }
        }
        ensure!(
            [1, 2, 11].contains(&kind),
            "unsupported permanent story gift type"
        );
        remaining.push(gift.clone());
    }
    Ok((
        after,
        counts,
        remaining,
        json!({"version":"offline-main-interlude-source-gifts-v1","rights":rights,"skipped":skipped,"coins_granted_before_claim":0,"source_gifts":gifts}),
    ))
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("interlude gift header")??)?;
    let mut cases = 0;
    let mut rejected = 0;
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        let slot = n(&case, "slot")? as usize;
        let mut tables = header["slots"][slot].clone();
        for (k, v) in case["overrides"]
            .as_object()
            .context("gift fixture overrides")?
        {
            tables[k] = v.clone();
        }
        let counters = serde_json::from_value(case["counters"].clone())?;
        let result = prepare(
            &header["master"],
            &tables,
            &counters,
            rows(&case, "gifts")?,
            n(&case, "at")?,
            case["boosted"] == true,
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected interlude gift rejection {cases}");
            rejected += 1;
        } else {
            let (after, counts, gifts, detail) = result?;
            let delta: Map<_, _> = after
                .as_object()
                .context("gift proposal tables")?
                .iter()
                .filter(|(k, v)| tables.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let actual = json!({"changed":delta,"counters":counts,"gifts":gifts,"detail":detail});
            ensure!(
                actual == case["expected"],
                "interlude gift mismatch case {cases}: {}",
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        cases += 1;
    }
    ensure!(cases > 0, "interlude gift vectors required");
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"full_story_delivery_verified":false}),
    )
}
