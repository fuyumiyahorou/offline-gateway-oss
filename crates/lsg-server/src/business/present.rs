use super::*;
pub fn item_credit(
    master: &Value,
    tables: &mut Value,
    id: i64,
    quantity: i64,
    at: i64,
) -> Result<()> {
    ensure!(
        quantity > 0 && quantity <= i32::MAX as i64,
        "invalid reward quantity"
    );
    let item = rows(master, "mstItem")?
        .iter()
        .find(|r| r["id"] == id)
        .context("unknown reward item")?;
    credit(tables, item, id, quantity, at, &wallet_limits(master))
}
fn wallet_limits(master: &Value) -> BTreeMap<&str, i64> {
    ["mstConstant", "mstConstantLong"]
        .iter()
        .flat_map(|n| master[*n].as_array().into_iter().flatten())
        .filter_map(|r| Some((r["name"].as_str()?, r["value"].as_i64()?)))
        .filter(|(key, _)| {
            matches!(
                *key,
                "MAX_QP" | "MAX_STONE" | "MAX_RARE_PRI" | "MAX_FRIENDPOINT" | "MAX_MANA"
            )
        })
        .collect()
}
fn credit(
    tables: &mut Value,
    item: &Value,
    id: i64,
    quantity: i64,
    at: i64,
    constants: &BTreeMap<&str, i64>,
) -> Result<()> {
    let cap = |name: &str| constants.get(name).copied().unwrap_or(i32::MAX as i64);
    let scope = tables["userGame"][0]["userId"].clone();
    let field = match id {
        1 => Some(("qp", "MAX_QP")),
        2 => Some(("stone", "MAX_STONE")),
        18 => Some(("rarePri", "MAX_RARE_PRI")),
        _ => None,
    };
    if let Some((field, limit)) = field {
        let before = tables["userGame"][0][field]
            .as_i64()
            .context("wallet balance")?;
        let value = before.checked_add(quantity).context("wallet overflow")?;
        ensure!(value <= cap(limit), "wallet capacity");
        tables["userGame"][0][field] = json!(value);
        tables["userGame"][0]["updatedAt"] = json!(at);
        if id == 2 {
            let free = tables["userGame"][0]["freeStone"]
                .as_i64()
                .context("free stone")?;
            tables["userGame"][0]["freeStone"] = json!(free + quantity);
        }
        if id != 18 {
            return Ok(());
        }
        if !rows(tables, "userItem")?.iter().any(|r| r["itemId"] == 18) {
            return Ok(());
        }
    }
    if id == 4 {
        let before = tables["tblUserGame"][0]["friendPoint"]
            .as_i64()
            .context("friend point balance")?;
        ensure!(
            before <= cap("MAX_FRIENDPOINT") - quantity,
            "friend point capacity"
        );
        tables["tblUserGame"][0]["friendPoint"] = json!(before + quantity);
        return Ok(());
    }
    let coins = item["type"] == 29;
    let (table, key, ident) = if coins {
        (
            "userSvtCoin",
            "svtId",
            item["value"].as_i64().context("coin servant")?,
        )
    } else {
        ("userItem", "itemId", id)
    };
    let entries = rows_mut(tables, table)?;
    if !entries.iter().any(|r| r[key] == ident) {
        entries.push(json!({"userId":scope,key:ident,"num":0,"createdAt":at,"updatedAt":at}));
    }
    let row = entries
        .iter_mut()
        .find(|r| r[key] == ident)
        .context("item")?;
    let value = row["num"]
        .as_i64()
        .context("item balance")?
        .checked_add(quantity)
        .context("item overflow")?;
    let limit = item["maxNum"]
        .as_i64()
        .filter(|v| *v > 0)
        .unwrap_or(i32::MAX as i64);
    ensure!(
        value
            <= if id == 3 {
                limit.min(cap("MAX_MANA"))
            } else {
                limit
            },
        "item capacity"
    );
    row["num"] = json!(value);
    row["updatedAt"] = json!(at);
    Ok(())
}
/// Restrict the standalone claim transaction to inputs read by receive_mode
/// and credit. Battle grants still use their full enclosing transaction.
pub(super) fn working_set(tables: &Value) -> Value {
    Value::Object(
        [
            "userGame",
            "tblUserGame",
            "userItem",
            "userSvtCoin",
            "userPresentBox",
            "userSvt",
            "userSvtStorage",
            "userCommandCode",
            "userCommandCodeCollection",
            "userSvtCollection",
        ]
        .into_iter()
        .filter_map(|name| tables.get(name).map(|v| (name.to_owned(), v.clone())))
        .collect(),
    )
}
pub fn receive(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    counters: &mut BTreeMap<String, i64>,
    at: i64,
) -> Result<Value> {
    receive_mode(master, tables, fields, counters, at, None, &BTreeMap::new())
}
pub(super) fn receive_mode(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    counters: &mut BTreeMap<String, i64>,
    at: i64,
    battle_ids: Option<&[i64]>,
    snapshots: &BTreeMap<i64, Value>,
) -> Result<Value> {
    let ids = array_field(fields, "presentIds")?;
    let requested = ids.len();
    for selector in ["itemSelectIdx", "itemSelectNum"] {
        ensure!(
            i32::try_from(number(fields, selector)?).is_ok(),
            "present selector must be Int32"
        );
    }
    ensure!(
        !ids.is_empty() && ids.len() <= 100,
        "present batch outside limit"
    );
    let ordered_ids: Vec<_> = ids
        .iter()
        .map(|v| v.as_i64().context("integer present id"))
        .collect::<Result<_>>()?;
    let ids: BTreeSet<_> = ordered_ids.iter().copied().collect();
    ensure!(
        ids.len() == requested && ids.iter().all(|id| *id > 0),
        "unique positive present ids required"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    let gifts: Vec<_> = ordered_ids
        .iter()
        .map(|id| {
            rows(tables, "userPresentBox")?
                .iter()
                .find(|r| r["presentId"] == *id)
                .cloned()
                .context("requested present is absent")
        })
        .collect::<Result<_>>()?;
    let defs: BTreeMap<_, _> = rows(master, "mstSvt")?
        .iter()
        .filter_map(|r| Some((r["id"].as_i64()?, r)))
        .collect();
    ensure!(gifts.len() == requested, "requested present is absent");
    let mut servants = 0_i64;
    let mut equips = 0_i64;
    let mut used: BTreeSet<i64> = BTreeSet::new();
    for table in ["userSvt", "userSvtStorage"] {
        for row in rows(tables, table)? {
            used.insert(row["id"].as_i64().context("card id")?);
            if table != "userSvt" || row["status"].as_i64().unwrap_or(0) & 4 != 0 {
                continue;
            }
            let def = defs
                .get(&row["svtId"].as_i64().context("card definition")?)
                .context("unknown card")?;
            match def["type"].as_i64() {
                Some(1 | 2 | 3 | 7 | 12) => servants += 1,
                Some(6 | 8) if def["flag"].as_i64().unwrap_or(0) & 4 == 0 => equips += 1,
                _ => {}
            }
        }
    }
    let servant_cap = tables["userGame"][0]["svtKeep"]
        .as_i64()
        .context("servant capacity")?;
    let equip_cap = tables["userGame"][0]["svtEquipKeep"]
        .as_i64()
        .context("equipment capacity")?;
    if let Some(reserved) = battle_ids {
        let mut budget = [0_i64; 2];
        for gift in &gifts {
            if gift["giftType"] != 1 {
                continue;
            }
            let definition = defs
                .get(&gift["objectId"].as_i64().context("battle gift object")?)
                .context("battle gift definition")?;
            ensure!(
                matches!(definition["type"].as_i64(), Some(1 | 3 | 6 | 7)),
                "ordinary battle card type required"
            );
            let quantity = gift["num"]
                .as_i64()
                .filter(|n| (1..=1000).contains(n))
                .context("bounded battle card batch")?;
            budget[usize::from(definition["type"] == 6)] += quantity;
        }
        ensure!(
            budget.iter().sum::<i64>() <= 1000
                && (budget[0] == 0 || servants < servant_cap)
                && (budget[1] == 0 || equips < equip_cap),
            "battle inventory already full before batch"
        );
        ensure!(
            reserved.iter().all(|id| *id > 0),
            "positive battle reserved IDs required"
        );
        used.extend(reserved.iter().copied());
    }
    // Foreign/imported ranges and battle-local actors must not advance
    // the persistent draw counter beyond its reserved interval.
    let first = 801_000_000_000_000_i64;
    let end = first + 1_000_000;
    let mut next_id = used
        .range(first..end)
        .next_back()
        .copied()
        .unwrap_or(first - 1)
        .max(counters.get("alloc:card").copied().unwrap_or(first - 1));
    // Cache immutable source lookups only. Process balances, inventory limits
    // and allocated identities in the original request order.
    let mut limits = None;
    let mut items = BTreeMap::new();
    let mut templates: BTreeMap<(i64, i64, i64), Value> = BTreeMap::new();
    let mut received = BTreeSet::new();
    let mut native = json!({"overflowType":0,"getSvts":[],"getCommandCodes":[],"receiveEventPointReward":null,"getSvtCoin":[],"overflowSvtCoinInfos":[]});
    for gift in gifts {
        ensure!(gift["receiveUserId"] == scope, "foreign present");
        let id = gift["objectId"].as_i64().context("gift object")?;
        let quantity = gift["num"].as_i64().context("gift quantity")?;
        ensure!(
            quantity > 0 && quantity <= i32::MAX as i64,
            "invalid gift quantity"
        );
        match gift["giftType"].as_i64().context("gift type")? {
            2 => {
                let definitions = rows(master, "mstItem")?;
                let item = items
                    .entry(id)
                    .or_insert_with(|| definitions.iter().find(|r| r["id"] == id))
                    .context("unknown reward item")?;
                credit(
                    tables,
                    item,
                    id,
                    quantity,
                    at,
                    limits.get_or_insert_with(|| wallet_limits(master)),
                )?;
                if item["type"] == 29 {
                    native["getSvtCoin"]
                        .as_array_mut()
                        .context("native coins")?
                        .push(json!({"svtId":item["value"],"itemId":id,"num":quantity}));
                }
            }
            11 => {
                ensure!(
                    rows(master, "mstCommandCode")?
                        .iter()
                        .any(|r| r["id"] == id),
                    "unknown command code"
                );
                let cap = rows(master, "mstConstant")?
                    .iter()
                    .find(|r| r["name"] == "MAX_USER_COMMAND_CODE")
                    .and_then(|r| r["value"].as_i64())
                    .context("command code capacity")?;
                ensure!(
                    rows(tables, "userCommandCode")?.len() as i64 + quantity <= cap,
                    "command code capacity exceeded"
                );
                for _ in 0..quantity {
                    let next = super::friend_gacha::next_code(tables, counters)?;
                    counters.insert("alloc:command-code".into(), next);
                    rows_mut(tables, "userCommandCode")?
                        .push(json!({"id":next,"userId":scope,"commandCodeId":id,"status":0,"status2":0,"createdAt":at,"updatedAt":at}));
                    let first = collection::code(tables, id, at)?;
                    native["getCommandCodes"]
                        .as_array_mut()
                        .context("native codes")?
                        .push(json!({"userCommandCodeId":next,"isNew":first,"isGetEffect":true}));
                }
            }
            1 => {
                let def = defs.get(&id).context("unknown gift card")?;
                let equip = [6, 8].contains(&def["type"].as_i64().context("card type")?);
                let excluded = equip && def["flag"].as_i64().unwrap_or(0) & 4 != 0;
                if battle_ids.is_none()
                    && !excluded
                    && (if equip {
                        equips + quantity > equip_cap
                    } else {
                        servants + quantity > servant_cap
                    })
                {
                    native["overflowType"] = json!(if equip { 2 } else { 1 });
                    continue;
                }
                for _ in 0..quantity {
                    next_id = next_id.checked_add(1).context("card id exhausted")?;
                    ensure!(
                        (first..end).contains(&next_id),
                        "shared battle card ID range exhausted"
                    );
                    let lv = gift["lv"].as_i64().unwrap_or(1).max(1);
                    let form = gift["limitCount"].as_i64().unwrap_or(0);
                    let key = (id, lv, form);
                    let mut card = if let Some(template) = templates.get(&key) {
                        let mut card = template.clone();
                        card["id"] = json!(next_id);
                        card
                    } else {
                        let mut card = account::card(master, scope.clone(), id, next_id, at)?;
                        // Compact battle views keep only base forms. Resolve an
                        // awarded card's exact stage without replacing party data.
                        let matches = |r: &&Value| r["svtId"] == id && r["limitCount"] == form;
                        let extra;
                        let limit =
                            if let Some(row) = rows(master, "mstSvtLimit")?.iter().find(matches) {
                                row
                            } else {
                                extra = pack::group(master, "mstSvtLimit", id)?;
                                extra.iter().find(matches).context("gift form")?
                            };
                        ensure!(
                            lv <= limit["lvMax"].as_i64().context("level max")?,
                            "gift level exceeds maximum"
                        );
                        let curve = master["mstSvtExp"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|r| r["type"] == def["expType"] && r["lv"] == lv);
                        let threshold = master["mstSvtExp"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .find(|r| r["type"] == def["expType"] && r["lv"] == lv - 1);
                        let growth = if lv == 1 {
                            0
                        } else {
                            curve.context("growth curve")?["curve"]
                                .as_i64()
                                .context("curve")?
                        };
                        card["lv"] = json!(lv);
                        card["limitCount"] = json!(form);
                        card["exp"] = if lv == 1 {
                            json!(0)
                        } else {
                            threshold.context("exp threshold")?["exp"].clone()
                        };
                        for stat in ["hp", "atk"] {
                            let base =
                                limit[format!("{stat}Base")].as_i64().context("base stat")?;
                            let max = limit[format!("{stat}Max")].as_i64().context("max stat")?;
                            card[stat] = json!(base + (max - base) * growth / 1000);
                        }
                        templates.insert(key, card.clone());
                        card
                    };
                    if let Some(s) = snapshots.get(&gift["presentId"].as_i64().context("gift id")?)
                    {
                        ensure!(
                            quantity == 1
                                && s["svtId"] == id
                                && s["lv"] == lv
                                && s["limitCount"] == form
                                && def["type"] == 1,
                            "snapshot mismatch"
                        );
                        for field in ["skillLv1", "skillLv2", "skillLv3"] {
                            ensure!(
                                s[field].as_i64().is_some_and(|v| (1..=10).contains(&v)),
                                "skill level"
                            );
                            card[field] = s[field].clone();
                        }
                        ensure!(
                            s["treasureDeviceLv"]
                                .as_i64()
                                .is_some_and(|v| (1..=5).contains(&v)),
                            "np level"
                        );
                        card["treasureDeviceLv1"] = s["treasureDeviceLv"].clone();
                    }
                    let first = matches!(def["type"].as_i64().context("card type")?, 1 | 2 | 6)
                        && collection::card(tables, &card, at)?;
                    rows_mut(tables, "userSvt")?.push(card);
                    counters.insert("alloc:card".into(), next_id);
                    native["getSvts"]
                        .as_array_mut()
                        .context("native cards")?
                        .push(json!({"userSvtId":next_id,"isNew":first,"isGetEffect":true,"presentDialogMessageId":0}));
                }
                if !excluded {
                    if equip {
                        equips += quantity;
                    } else {
                        servants += quantity;
                    }
                }
            }
            _ => bail!("gift type requires a supported reward adapter"),
        }
        received.insert(gift["presentId"].as_i64().context("present id")?);
    }
    rows_mut(tables, "userPresentBox")?.retain(|r| {
        !r["presentId"]
            .as_i64()
            .is_some_and(|i| received.contains(&i))
    });
    Ok(native)
}
#[test]
fn corridor_claim_is_exact_and_never_copies_passives() -> Result<()> {
    let master = json!({"mstSvt":[{"id":100100,"type":1,"expType":5}],
       "mstSvtLimit":[{"svtId":100100,"limitCount":0,"hpBase":1,"atkBase":2},
       {"svtId":100100,"limitCount":3,"lvMax":80,"hpBase":1000,"hpMax":9000,"atkBase":500,"atkMax":6500}],
       "mstSvtExp":[{"type":5,"lv":59,"exp":765432},{"type":5,"lv":60,"curve":750}]});
    let mut t = json!({"userGame":[{"userId":7,"svtKeep":0,"svtEquipKeep":1}],"userSvt":[],"userSvtStorage":[],"userSvtCollection":[],
      "userPresentBox":[{"presentId":17,"receiveUserId":7,"objectId":100100,"num":1,"giftType":1,"lv":60,"limitCount":3}]});
    let f =
        serde_json::from_value(json!({"presentIds":[17],"itemSelectIdx":-1,"itemSelectNum":0}))?;
    let s = BTreeMap::from([(
        17,
        json!({"svtId":100100,"lv":60,"limitCount":3,"skillLv1":8,"skillLv2":7,"skillLv3":6,"treasureDeviceLv":2,"classPassive":[990015]}),
    )]);
    let mut c = BTreeMap::new();
    let claim =
        |t: &mut Value, c: &mut BTreeMap<_, _>| receive_mode(&master, t, &f, c, 123, None, &s);
    assert_eq!(claim(&mut t, &mut c)?["overflowType"], 1);
    assert_eq!(t["userPresentBox"][0]["presentId"], 17);
    t["userGame"][0]["svtKeep"] = json!(2);
    claim(&mut t, &mut c)?;
    assert!(claim(&mut t, &mut c).is_err());
    let a = &t["userSvt"][0];
    for (k, n) in [
        ("lv", 60),
        ("limitCount", 3),
        ("skillLv1", 8),
        ("skillLv2", 7),
        ("skillLv3", 6),
        ("treasureDeviceLv1", 2),
        ("exp", 765432),
        ("hp", 7000),
        ("atk", 5000),
    ] {
        assert_eq!(a[k], n);
    }
    assert!(a.get("classPassive").is_none());
    for (k, n) in [
        ("status", 2),
        ("getNum", 1),
        ("totalGetNum", 1),
        ("maxLv", 60),
        ("maxLimitCount", 3),
    ] {
        assert_eq!(t["userSvtCollection"][0][k], n);
    }
    Ok(())
}

pub fn grant(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    gifts: &[Value],
    at: i64,
) -> Result<Value> {
    grant_mode(master, tables, counters, gifts, at, None)
}
pub(super) fn grant_battle(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    gifts: &[Value],
    at: i64,
    battle_ids: &[i64],
) -> Result<Value> {
    grant_mode(master, tables, counters, gifts, at, Some(battle_ids))
}
fn grant_mode(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    gifts: &[Value],
    at: i64,
    battle_ids: Option<&[i64]>,
) -> Result<Value> {
    let original = tables["userPresentBox"].clone();
    let scope = tables["userGame"][0]["userId"].clone();
    let temporary:Vec<_>=gifts.iter().enumerate().map(|(i,g)|json!({"presentId":i64::MAX-i as i64,"receiveUserId":scope,"objectId":g["objectId"],"num":g["num"],"giftType":g["type"],"lv":g.get("lv").cloned().unwrap_or(json!(1)),"limitCount":g.get("limitCount").cloned().unwrap_or(json!(0))})).collect();
    let ids: Vec<_> = temporary.iter().map(|r| r["presentId"].clone()).collect();
    tables["userPresentBox"] = json!(temporary);
    let fields =
        serde_json::from_value(json!({"presentIds":ids,"itemSelectIdx":-1,"itemSelectNum":0}))?;
    let native = receive_mode(
        master,
        tables,
        &fields,
        counters,
        at,
        battle_ids,
        &BTreeMap::new(),
    )?;
    ensure!(
        rows(tables, "userPresentBox")?.is_empty(),
        "reward inventory capacity exceeded"
    );
    tables["userPresentBox"] = original;
    Ok(native)
}
