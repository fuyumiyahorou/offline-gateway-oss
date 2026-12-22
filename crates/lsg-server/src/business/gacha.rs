//! Native modern pickup settlement on the gateway's detached WAL proposal.
use super::training::{def, list, n};
use super::*;
use economy_rules::Economy;
use summon_rules::Pool;
pub const ROUTES: &[&str] = &["/gacha/draw"];
pub fn initialize(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    pool: &Pool,
) -> Result<()> {
    let gid = pool.gacha_id;
    let scope = tables["userGame"][0]["userId"].clone();
    let name = serde_json::to_string(&json!([gid, pool.variant_key]))?;
    let native = list(master, "mstGacha")
        .find(|r| r["id"] == gid)
        .context("pickup native pool")?;
    let group = list(master, "mstGachaPickupCollateralGroup").find(|r| r["gachaId"] == gid);
    ensure!(
        group.is_some() || pool.pickup_target_svt_id == 0,
        "pickup collateral group missing"
    );
    let group_id = group.map(|r| n(r, "id")).transpose()?.unwrap_or(0);
    let extra = n(native, "extraGroupId1")?;
    let marker = format!(
        "offline-catalog-history-v1:{}:{gid}",
        scope.as_i64().context("gacha owner")?
    );
    // Story unlocks extend a previously initialized pool. Seed only the new
    // member counters and preserve the shared pity and acquisition history.
    for card in pool.cards.iter().filter(|c| c.category == "svt5") {
        counters
            .entry(format!("eligible-ssr:{}", card.id))
            .or_insert(0);
    }
    // Legacy slots may already have the pool marker but only a
    // per-pool counter. Recover the shared group from the native ledger.
    let shared = list(master, "mstGacha")
        .filter(|r| r["extraGroupId1"] == extra || r["extraGroupId2"] == extra)
        .count()
        > 1;
    let count = list(tables, "userGachaExtraCount")
        .find(|r| r["extraGroupId"] == extra)
        .map(|r| n(r, "count"))
        .transpose()?
        .unwrap_or(0);
    ensure!(
        (0..=9).contains(&count),
        "invalid native single bonus progress"
    );
    if shared {
        counters
            .entry(format!("single-bonus-group:[{},{}]", scope, extra))
            .or_insert(count);
    }
    if counters.get(&marker) == Some(&1) {
        return Ok(());
    }
    let pity = list(tables, "userGachaPickupCollateral")
        .find(|r| {
            r["gachaPickupCollateralGroupId"] == group_id && r["type"] == 1 && r["rarity"] == 5
        })
        .map(|r| n(r, "stackLoseNum"))
        .transpose()?
        .unwrap_or(0);
    let total = list(tables, "userGacha")
        .find(|r| r["gachaId"] == gid)
        .map(|r| n(r, "num"))
        .transpose()?
        .unwrap_or(0);
    if pool.pickup_target_svt_id > 0 {
        counters.entry(name.clone()).or_insert(pity);
    }
    counters.entry(format!("paid-daily:{name}")).or_insert(0);
    counters
        .entry(format!("story-free-daily:{name}"))
        .or_insert(0);
    counters
        .entry(format!("total-draws:{name}"))
        .or_insert(total);
    counters.entry(format!("single-bonus:{name}")).or_insert(0);
    if !list(tables, "userGacha").any(|r| r["gachaId"] == gid) {
        rows_mut(tables, "userGacha")?
            .push(json!({"userId":scope,"gachaId":gid,"num":total,"freeDrawAt":0,"status":0}));
    }
    if !list(tables, "userGachaExtraCount").any(|r| r["extraGroupId"] == extra) {
        rows_mut(tables, "userGachaExtraCount")?
            .push(json!({"userId":scope,"extraGroupId":extra,"count":count}));
    }
    if group_id > 0
        && !list(tables, "userGachaPickupCollateral").any(|r| {
            r["gachaPickupCollateralGroupId"] == group_id && r["type"] == 1 && r["rarity"] == 5
        })
    {
        rows_mut(tables,"userGachaPickupCollateral")?.push(json!({"userId":scope,"gachaPickupCollateralGroupId":group_id,"type":1,"rarity":5,"stackLoseNum":pity,"getNum":0}));
    }
    counters.insert(marker, 1);
    Ok(())
}
pub(super) fn allocate(
    tables: &Value,
    counters: &mut BTreeMap<String, i64>,
    present: bool,
) -> Result<i64> {
    let (first, end, key, field) = if present {
        (
            801000001000000,
            801000002000000,
            "alloc:present",
            "presentId",
        )
    } else {
        (801000000000000, 801000001000000, "alloc:card", "id")
    };
    let used = if present {
        list(tables, "userPresentBox").collect::<Vec<_>>()
    } else {
        list(tables, "userSvt")
            .chain(list(tables, "userSvtStorage"))
            .collect::<Vec<_>>()
    };
    let id = used
        .iter()
        .filter_map(|r| r[field].as_i64())
        .filter(|id| *id >= first && *id < end)
        .max()
        .unwrap_or(first - 1)
        .max(counters.get(key).copied().unwrap_or(first - 1))
        .checked_add(1)
        .context("summon ID overflow")?;
    ensure!((first..end).contains(&id), "summon allocator exhausted");
    counters.insert(key.into(), id);
    Ok(id)
}
pub fn draw(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    pool: &Pool,
    fields: &Fields,
    settlement: (Economy, i64),
    rng: &mut impl FnMut(u64) -> Result<u64>,
) -> Result<Value> {
    let (mode, at) = settlement;
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let raw_count = number(fields, "num")?;
    let ticket = number(fields, "ticketItemId")?;
    let index = number(fields, "shopIdIndex")?;
    ensure!(
        number(fields, "gachaId")? == pool.gacha_id
            && number(fields, "gachaSubId")? == 0
            && matches!(
                (raw_count, ticket, index),
                (1, 0, 1) | (11, 0, 2) | (1, 4001, 1)
            ),
        "unsupported native summon selectors"
    );
    let select = fields
        .get("selectBonusList")
        .context("bonus selection required")?;
    ensure!(
        select == "" || unpack(select)? == json!([]),
        "unsupported bonus selection"
    );
    let story = unpack(
        fields
            .get("storyAdjustIds")
            .context("story selectors required")?,
    )?;
    ensure!(
        pool.gacha_id == 21001 || story.is_null() || story == json!([]),
        "pickup story selectors"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    let gid = pool.gacha_id;
    let native = list(master, "mstGacha")
        .find(|r| r["id"] == gid)
        .context("native pickup")?;
    let group = list(master, "mstGachaPickupCollateralGroup")
        .find(|r| r["gachaId"] == gid)
        .map(|r| n(r, "id"))
        .transpose()?
        .unwrap_or(0);
    ensure!(
        group > 0 || pool.pickup_target_svt_id == 0,
        "collateral group missing"
    );
    let extra = n(native, "extraGroupId1")?;
    let name = serde_json::to_string(&json!([gid, pool.variant_key]))?;
    let marker = format!(
        "offline-catalog-history-v1:{}:{gid}",
        scope.as_i64().context("gacha owner")?
    );
    ensure!(
        counters.get(&marker) == Some(&1),
        "pickup baseline must be initialized"
    );
    let mut capacity = [0_i64; 2];
    for row in list(tables, "userSvt") {
        if n(row, "status")? & 4 != 0 {
            continue;
        }
        match n(def(master, &row["svtId"])?, "type")? {
            1 | 2 | 3 | 7 | 12 => capacity[0] += 1,
            6 | 8 => capacity[1] += 1,
            _ => {}
        }
    }
    ensure!(
        capacity[0] < n(&tables["userGame"][0], "svtKeep")?
            && capacity[1] < n(&tables["userGame"][0], "svtEquipKeep")?,
        "summon inventory already full before batch"
    );
    if ticket == 4001 {
        workshop::spend_item(tables, "userItem", "itemId", 4001, 1, at)?;
    } else {
        let cost = if raw_count == 11 { 30 } else { 3 };
        let game = &mut tables["userGame"][0];
        ensure!(
            n(game, "stone")? == n(game, "freeStone")? + n(game, "chargeStone")?
                && n(game, "freeStone")? >= cost,
            "insufficient free summon stone"
        );
        game["stone"] = json!(n(game, "stone")? - cost);
        game["freeStone"] = json!(n(game, "freeStone")? - cost);
    }
    let shared = list(master, "mstGacha")
        .filter(|r| r["extraGroupId1"] == extra || r["extraGroupId2"] == extra)
        .count()
        > 1;
    let bonus_key = if shared {
        format!("single-bonus-group:[{},{}]", scope, extra)
    } else {
        format!("single-bonus:{name}")
    };
    let old_bonus = *counters.get(&bonus_key).context("single bonus baseline")?;
    ensure!(
        (0..10).contains(&old_bonus),
        "single bonus progress corrupt"
    );
    let bonus = raw_count == 1 && old_bonus == 9;
    if raw_count == 1 {
        counters.insert(bonus_key, (old_bonus + 1) % 10);
    }
    let pity_key = if mode == Economy::OfflineBoosted && pool.pickup_target_svt_id > 0 {
        "global_pickup_pity".into()
    } else {
        name.clone()
    };
    let progress = counters.get(&pity_key).copied().unwrap_or(0);
    let (mut cards, mut progress) = pool.batch(raw_count as usize, mode, progress, rng)?;
    if bonus {
        let (more, next) = pool.batch(1, mode, progress, rng)?;
        cards.extend(more);
        progress = next;
    }
    if pool.pickup_target_svt_id > 0 {
        counters.insert(pity_key, progress);
    }
    let total_key = format!("total-draws:{name}");
    let total = counters
        .get(&total_key)
        .copied()
        .context("total draw baseline")?
        .checked_add(cards.len() as i64)
        .context("draw total overflow")?;
    counters.insert(total_key, total);
    let mut infos = Vec::new();
    let mut extra_ids = Vec::new();
    let mut extras = Vec::new();
    let mut hits = 0;
    for card in cards {
        let definition = def(master, &json!(card.id))?;
        let kind = n(definition, "type")?;
        let instance_id = allocate(tables, counters, false)?;
        let mut instance = account::card(master, scope.clone(), card.id, instance_id, at)?;
        instance
            .as_object_mut()
            .context("summoned card")?
            .remove("updatedAt");
        let is_new = !list(tables, "userSvtCollection").any(|r| r["svtId"] == card.id);
        if is_new {
            rows_mut(tables,"userSvtCollection")?.push(json!({"svtId":card.id,"maxLv":1,"maxLimitCount":0,"maxHp":instance["hp"],"maxAtk":instance["atk"],"userId":scope,"createdAt":at,"updatedAt":at}));
        }
        let collection = rows_mut(tables, "userSvtCollection")?
            .iter_mut()
            .find(|r| r["svtId"] == card.id)
            .context("summon collection")?;
        let mut changed = account::complete_summon_collection(collection)?;
        for (maximum, field) in [
            ("maxLv", "lv"),
            ("maxHp", "hp"),
            ("maxAtk", "atk"),
            ("maxLimitCount", "limitCount"),
        ] {
            let value = n(collection, maximum)?.max(n(&instance, field)?);
            if collection[maximum] != value {
                collection[maximum] = json!(value);
                changed = true;
            }
        }
        if changed {
            collection["updatedAt"] = json!(at);
        }
        rows_mut(tables, "userSvt")?.push(instance);
        let mut coins = 0;
        if kind == 1 {
            let coin = list(master, "mstSvtCoin")
                .find(|r| r["svtId"] == card.id)
                .context("summon coin definition")?;
            coins = n(coin, "summonNum")?;
            let entries = rows_mut(tables, "userSvtCoin")?;
            if !entries.iter().any(|r| r["svtId"] == card.id) {
                entries.push(
                    json!({"userId":scope,"svtId":card.id,"num":0,"createdAt":at,"updatedAt":at}),
                );
            }
            let row = entries
                .iter_mut()
                .find(|r| r["svtId"] == card.id)
                .context("coin balance")?;
            ensure!(
                row["userId"] == scope && n(row, "num")? <= 99999 - coins,
                "summon coin capacity"
            );
            row["num"] = json!(n(row, "num")? + coins);
            row["updatedAt"] = json!(at);
        }
        if card.category == "svt5" {
            let key = format!("eligible-ssr:{}", card.id);
            let count = counters
                .get(&key)
                .copied()
                .context("SSR acquisition baseline")?
                + 1;
            counters.insert(key, count);
            if count >= 6 {
                ensure!(
                    rows(tables, "userPresentBox")?.len() < 400,
                    "USO present box full"
                );
                let present_id = allocate(tables, counters, true)?;
                rows_mut(tables,"userPresentBox")?.push(json!({"presentId":present_id,"receiveUserId":scope,"objectId":17,"num":1,"giftType":2,"lv":0,"limitCount":0,"isAuto":false,"fromType":0,"fromId":0,"flag":0,"message":crate::byo::label("Duplicate reward"),"messageId":0,"messageRefType":0,"createdAt":at,"updatedAt":at}));
                extra_ids.push(105);
                extras.push(
                    json!({"giftId":105,"gachaExtraGiftBonusType":2,"gachaExtraGiftResultType":2}),
                );
            }
        }
        hits += i64::from(card.id == pool.pickup_target_svt_id);
        infos.push(json!({"isNew":is_new,"userSvtId":instance_id,"type":kind,"objectId":card.id,"num":1,"limitCount":0,"sellQp":0,"sellMana":0,"svtCoinNum":coins}));
    }
    if ticket == 0 {
        let mode_index = if raw_count == 11 { 2 } else { 1 };
        let bonus = list(master, "mstGachaExtraGift")
            .find(|r| r["gachaId"] == gid && r["idx"] == mode_index)
            .context("summon Mana gift")?;
        let gift = list(master, "mstGift")
            .find(|r| r["id"] == bonus["giftId"] && r["type"] == 2 && r["objectId"] == 3)
            .context("summon Mana definition")?;
        let balance = list(tables, "userItem")
            .find(|r| r["itemId"] == 3)
            .map(|r| n(r, "num"))
            .transpose()?
            .unwrap_or(0);
        let cap = list(master, "mstConstant")
            .chain(list(master, "mstConstantLong"))
            .find(|r| r["name"] == "MAX_MANA")
            .map(|r| n(r, "value"))
            .transpose()?
            .context("Mana cap")?;
        let granted = balance < cap;
        if granted {
            present::item_credit(master, tables, 3, n(gift, "num")?, at)?;
        }
        extra_ids.insert(0, n(gift, "id")?);
        extras.insert(0,json!({"giftId":gift["id"],"gachaExtraGiftBonusType":1,"gachaExtraGiftResultType":if granted {1}else{3}}));
    }
    let row = rows_mut(tables, "userGacha")?
        .iter_mut()
        .find(|r| r["gachaId"] == gid)
        .context("native total row")?;
    row["num"] = json!(total);
    let row = rows_mut(tables, "userGachaExtraCount")?
        .iter_mut()
        .find(|r| r["extraGroupId"] == extra)
        .context("native bonus row")?;
    row["count"] = json!(if raw_count == 1 {
        (old_bonus + 1) % 10
    } else {
        old_bonus
    });
    if group > 0 {
        let row = rows_mut(tables, "userGachaPickupCollateral")?
            .iter_mut()
            .find(|r| {
                r["gachaPickupCollateralGroupId"] == group && r["type"] == 1 && r["rarity"] == 5
            })
            .context("native pity row")?;
        row["stackLoseNum"] = json!(progress);
        row["getNum"] = json!(n(row, "getNum")? + hits);
    }
    Ok(
        json!({"gachaInfos":infos,"canRankUpClassIds":[],"overflowSvtCoinInfos":[],"extraGiftIds":extra_ids,"gachaExtraGifts":extras}),
    )
}

#[test]
fn initialized_legacy_pool_recovers_shared_bonus_once() -> Result<()> {
    let master = json!({"mstGacha":[{"id":50038271,"extraGroupId1":1376},
                                    {"id":50032751,"extraGroupId1":1376}],
                        "mstGachaPickupCollateralGroup":[{"id":1271,"gachaId":50038271}]});
    let mut tables =
        json!({"userGame":[{"userId":7}],"userGachaExtraCount":[{"extraGroupId":1376,"count":8}]});
    let mut counters = BTreeMap::from([("offline-catalog-history-v1:7:50038271".to_owned(), 1)]);
    let pool = Pool {
        gacha_id: 50038271,
        variant_key: "chapter".into(),
        pickup_target_svt_id: 100100,
        category_weights: BTreeMap::new(),
        cards: vec![],
    };
    initialize(&master, &mut tables, &mut counters, &pool)?;
    let key = "single-bonus-group:[7,1376]";
    assert_eq!(counters[key], 8);
    counters.insert(key.into(), 9);
    initialize(&master, &mut tables, &mut counters, &pool)?;
    assert_eq!(counters[key], 9);
    Ok(())
}
