//! Normal FP roster, midnight-JST free ten and native card/code delivery.
use super::training::{def, list, n};
use super::*;
fn clear(tables: &Value, id: i64) -> bool {
    list(tables, "userQuest").any(|r| {
        r["questId"] == id
            && r["clearNum"].as_i64().is_some_and(|v| v > 0)
            && r["status"].as_i64().is_some_and(|v| v & 2 == 0)
            && r["expireAt"] == 0
    })
}
fn common(master: &Value, tables: &Value, id: i64) -> Result<bool> {
    let mut groups: BTreeMap<i64, Vec<bool>> = BTreeMap::new();
    for r in list(master, "mstCommonRelease").filter(|r| r["id"] == id) {
        let value = match n(r, "condType")? {
            1 => clear(tables, n(r, "condId")?),
            63 => {
                let bit = n(r, "condNum")?;
                ensure!((0..32).contains(&bit), "FP event flag bit");
                list(tables, "userEvent")
                    .find(|e| e["eventId"] == r["condId"])
                    .and_then(|e| e["scriptFlag"].as_i64())
                    .is_some_and(|v| (v as u32) & (1_u32 << bit) != 0)
            }
            _ => bail!("unsupported complete FP condition"),
        };
        groups.entry(n(r, "condGroup")?).or_default().push(value);
    }
    Ok(groups.values().any(|g| g.iter().all(|v| *v)))
}
pub(super) fn next_code(tables: &Value, counters: &BTreeMap<String, i64>) -> Result<i64> {
    let first = 801000002000000_i64;
    let end = first + 1000000;
    let id = list(tables, "userCommandCode")
        .filter_map(|r| r["id"].as_i64())
        .filter(|i| *i >= first && *i < end)
        .max()
        .unwrap_or(first - 1)
        .max(
            counters
                .get("alloc:command-code")
                .copied()
                .unwrap_or(first - 1),
        )
        .checked_add(1)
        .context("code ID overflow")?;
    ensure!(
        (first..end).contains(&id),
        "command-code allocator exhausted"
    );
    Ok(id)
}

pub fn draw(
    master: &Value,
    catalog: &summon_rules::Catalog,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    fields: &Fields,
    at: i64,
    rng: &mut impl FnMut(u64) -> Result<u64>,
) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let count = number(fields, "num")?;
    let index = number(fields, "shopIdIndex")?;
    ensure!(
        number(fields, "gachaId")? == 1
            && number(fields, "gachaSubId")? == 0
            && number(fields, "ticketItemId")? == 0
            && (matches!(index, 0 | 1) && (1..=10).contains(&count)
                || index == 4 && (1..=100).contains(&count)),
        "native normal FP selectors"
    );
    let story = unpack(fields.get("storyAdjustIds").context("FP story selector")?)?;
    let bonus = fields.get("selectBonusList").context("FP bonus selector")?;
    ensure!(
        (story.is_null() || story == json!([])) && (bonus == "" || unpack(bonus)? == json!([])),
        "FP selectors must be empty"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    let mut active = vec![100300];
    if common(master, tables, 20060301)? {
        active.push(404200);
    }
    if clear(tables, 4000426) {
        if common(master, tables, 20100703)? || common(master, tables, 20141504)? {
            active.push(2300700);
        }
        if common(master, tables, 20100704)? || common(master, tables, 20141505)? {
            active.push(2300800);
        }
    }
    ensure!(
        active.len() == 1 || active.contains(&404200),
        "inconsistent FP qualification"
    );
    let profile = catalog
        .friend_profiles
        .iter()
        .find(|p| p.active_svt4_ids == active)
        .context("FP roster profile")?;
    let total = profile.entries.iter().try_fold(0_u64, |sum, r| {
        sum.checked_add(r.weight).context("FP weights overflow")
    })?;
    ensure!(total > 0, "FP weights missing");
    let name = "[1,\"friend-normal-offline-v1\"]";
    let marker = format!("offline-catalog-history-v1:{}:1", scope);
    if !list(tables, "userGacha").any(|r| r["gachaId"] == 1) {
        rows_mut(tables, "userGacha")?
            .push(json!({"userId":scope,"gachaId":1,"num":0,"freeDrawAt":0,"status":0}));
    }
    let row = list(tables, "userGacha")
        .find(|r| r["gachaId"] == 1)
        .context("FP row")?;
    let day = (at + 9 * 3600) / 86400;
    let free =
        count == 10 && matches!(index, 0 | 1) && (n(row, "freeDrawAt")? + 9 * 3600) / 86400 < day;
    let baseline = n(row, "num")?;
    counters.entry(name.into()).or_insert(baseline);
    counters
        .entry(format!("total-draws:{name}"))
        .or_insert(baseline);
    counters
        .entry(format!("friend-free-day:{name}"))
        .or_insert(0);
    counters
        .entry(format!("friend-free-used:{name}"))
        .or_insert(0);
    counters.insert(marker, 1);
    let mut capacities = [0_i64; 2];
    for r in list(tables, "userSvt") {
        if n(r, "status")? & 4 != 0 {
            continue;
        }
        match n(def(master, &r["svtId"])?, "type")? {
            1 | 2 | 3 | 7 | 12 => capacities[0] += 1,
            6 | 8 => capacities[1] += 1,
            _ => {}
        }
    }
    let code_cap = list(master, "mstConstant")
        .find(|r| r["name"] == "MAX_USER_COMMAND_CODE")
        .map(|r| n(r, "value"))
        .transpose()?
        .context("command code capacity")?;
    ensure!(
        capacities[0] < n(&tables["userGame"][0], "svtKeep")?
            && capacities[1] < n(&tables["userGame"][0], "svtEquipKeep")?
            && (rows(tables, "userCommandCode")?.len() as i64) < code_cap,
        "FP inventory full before batch"
    );
    if free {
        let day_key = format!("friend-free-day:{name}");
        let used_key = format!("friend-free-used:{name}");
        let previous = counters[&day_key];
        ensure!(previous <= day, "FP free clock regressed");
        ensure!(
            previous != day || counters[&used_key] == 0,
            "FP daily free quota exhausted"
        );
        counters.insert(day_key, day);
        counters.insert(used_key, 1);
    } else {
        let wallet = &mut tables["tblUserGame"][0];
        ensure!(
            n(wallet, "friendPoint")? >= count * 200,
            "insufficient friend points"
        );
        wallet["friendPoint"] = json!(n(wallet, "friendPoint")? - count * 200);
    }
    let mut infos = Vec::new();
    for _ in 0..count {
        let mut roll = rng(total)?;
        ensure!(roll < total, "FP RNG ticket");
        let entry = profile
            .entries
            .iter()
            .find(|r| {
                if roll < r.weight {
                    true
                } else {
                    roll -= r.weight;
                    false
                }
            })
            .context("FP weight exhausted")?;
        let sid = entry.object_id;
        let (instance_id, kind, first, coins) = if entry.category.starts_with("code") {
            let id = next_code(tables, counters)?;
            counters.insert("alloc:command-code".into(), id);
            rows_mut(tables, "userCommandCode")?
                .push(json!({"commandCodeId":sid,"id":id,"userId":scope,"status":0,"status2":0,"createdAt":at,"updatedAt":at}));
            let collection = rows_mut(tables, "userCommandCodeCollection")?;
            let first = !collection
                .iter()
                .any(|r| r["commandCodeId"] == sid && r["status"] == 2);
            if !collection.iter().any(|r| r["commandCodeId"] == sid) {
                collection.push(json!({"userId":scope,"commandCodeId":sid,"status":2,"getNum":0,"createdAt":at,"updatedAt":at}));
            } else if let Some(row) = collection
                .iter_mut()
                .find(|r| r["commandCodeId"] == sid && r["status"] != 2)
            {
                row["status"] = json!(2);
                row["updatedAt"] = json!(at);
            }
            (id, 11, first, 0)
        } else {
            let kind = n(def(master, &json!(sid))?, "type")?;
            let id = gacha::allocate(tables, counters, false)?;
            let mut instance = account::card(master, scope.clone(), sid, id, at)?;
            instance
                .as_object_mut()
                .context("FP card")?
                .remove("updatedAt");
            if kind != 1 {
                for field in [
                    "dispLimitCount",
                    "imageLimitCount",
                    "commandCardLimitCount",
                    "iconLimitCount",
                    "portraitLimitCount",
                ] {
                    instance[field] = json!(0);
                }
            }
            let collectible = matches!(kind, 1 | 6);
            let first =
                collectible && !list(tables, "userSvtCollection").any(|r| r["svtId"] == sid);
            if first {
                rows_mut(tables,"userSvtCollection")?.push(json!({"svtId":sid,"maxLv":1,"maxLimitCount":0,"maxHp":instance["hp"],"maxAtk":instance["atk"],"userId":scope,"createdAt":at,"updatedAt":at}));
            }
            if collectible {
                let row = rows_mut(tables, "userSvtCollection")?
                    .iter_mut()
                    .find(|r| r["svtId"] == sid)
                    .context("FP collection")?;
                let mut changed = account::complete_summon_collection(row)?;
                for (maximum, field) in [
                    ("maxLv", "lv"),
                    ("maxHp", "hp"),
                    ("maxAtk", "atk"),
                    ("maxLimitCount", "limitCount"),
                ] {
                    let value = n(row, maximum)?.max(n(&instance, field)?);
                    if row[maximum] != value {
                        row[maximum] = json!(value);
                        changed = true;
                    }
                }
                if changed {
                    row["updatedAt"] = json!(at);
                }
            }
            rows_mut(tables, "userSvt")?.push(instance);
            let mut coins = 0;
            if kind == 1 {
                coins = n(
                    list(master, "mstSvtCoin")
                        .find(|r| r["svtId"] == sid)
                        .context("FP coin definition")?,
                    "summonNum",
                )?;
                let entries = rows_mut(tables, "userSvtCoin")?;
                if !entries.iter().any(|r| r["svtId"] == sid) {
                    entries.push(
                        json!({"userId":scope,"svtId":sid,"num":0,"createdAt":at,"updatedAt":at}),
                    );
                }
                let row = entries
                    .iter_mut()
                    .find(|r| r["svtId"] == sid)
                    .context("FP coin balance")?;
                ensure!(n(row, "num")? <= 99999 - coins, "FP coin capacity");
                row["num"] = json!(n(row, "num")? + coins);
                row["updatedAt"] = json!(at);
            }
            (id, kind, first, coins)
        };
        infos.push(json!({"isNew":first,"userSvtId":instance_id,"type":kind,"objectId":sid,"num":1,"limitCount":0,"sellQp":0,"sellMana":0,"svtCoinNum":coins}));
    }
    let total_key = format!("total-draws:{name}");
    let draws = counters[&total_key] + count;
    counters.insert(total_key, draws);
    counters.insert(name.into(), draws);
    let row = rows_mut(tables, "userGacha")?
        .iter_mut()
        .find(|r| r["gachaId"] == 1)
        .context("FP native row")?;
    row["num"] = json!(draws);
    if free {
        row["freeDrawAt"] = json!(at);
    }
    Ok(
        json!({"gachaInfos":infos,"canRankUpClassIds":[],"overflowSvtCoinInfos":[],"extraGiftIds":[],"gachaExtraGifts":[]}),
    )
}
