//! Saved permanent-shop predicates, stock generations and atomic coupon reset.
use super::*;
mod exchange;
pub(super) use exchange::{ExchangeWindow, open_events};
const EQUIP_ALLOC: &str = "workshop:alloc:master-equipment";
const FACE_BINDING: &str = "offline-master-face-initial-instance-binding-v1";

fn next_equipment_id(tables: &Value, counters: &BTreeMap<String, i64>) -> Result<i64> {
    let next = list(tables, "userEquip")
        .map(|r| n(r, "id"))
        .max()
        .unwrap_or(0)
        .max(counters.get(EQUIP_ALLOC).copied().unwrap_or(0))
        .checked_add(1)
        .context("mystic code allocator overflow")?;
    ensure!(next <= i32::MAX as i64, "mystic code allocator");
    Ok(next)
}

// Native terminal method 72468 starts with (instance 1, gender 2) cached
// before it has drawn a portrait. Rebind once, after teaching has finished.
pub(super) fn bind_master_face(
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    stage: &Value,
) -> Result<()> {
    let game = &tables["userGame"][0];
    if game["genderType"] != 2
        || stage["completed"] != true
        || stage
            .get("active_parallel_replay")
            .is_some_and(|v| !v.is_null() && v != false)
        || list(tables, "battle").next().is_some()
        || counters.contains_key(FACE_BINDING)
        || !list(tables, "userEquip").any(|r| r["id"] == 1 && r["equipId"] == 1)
    {
        return Ok(());
    }
    let owner = game["userId"].as_u64().context("equipment owner")?;
    let mut ids = BTreeSet::new();
    ensure!(
        list(tables, "userEquip")
            .all(|r| r["userId"] == owner && n(r, "id") > 0 && ids.insert(n(r, "id"))),
        "invalid equipment instances"
    );
    let next = next_equipment_id(tables, counters)?;
    fn rebind(v: &mut Value, owner: u64, next: i64) {
        match v {
            Value::Array(items) => {
                for item in items {
                    rebind(item, owner, next);
                }
            }
            Value::Object(fields) if fields.get("userId").is_none_or(|id| *id == owner) => {
                for (key, item) in fields.iter_mut() {
                    if key == "userEquipId" && *item == 1 {
                        *item = json!(next);
                    } else {
                        rebind(item, owner, next);
                    }
                }
            }
            _ => {}
        }
    }
    for name in ["userDeck", "userEventDeck", "userFormation", "userGame"] {
        if let Some(rows) = tables.get_mut(name) {
            rebind(rows, owner, next);
        }
    }
    let row = rows_mut(tables, "userEquip")?
        .iter_mut()
        .find(|r| r["id"] == 1)
        .context("starter equipment")?;
    row["id"] = json!(next);
    counters.insert(EQUIP_ALLOC.into(), next);
    counters.insert(FACE_BINDING.into(), next);
    Ok(())
}

#[test]
fn portrait_rebind_is_idle_owned_and_once_only() -> Result<()> {
    let mut tables = json!({
        "userGame":[{"userId":2,"genderType":2}],
        "userEquip":[{"id":1,"userId":2,"equipId":1,"lv":4},{"id":2,"userId":2,"equipId":170}],
        "userDeck":[{"userId":2,"deckInfo":{"userEquipId":1}}],
        "userEventDeck":[{"userId":2,"userEquipId":1},{"userId":7,"userEquipId":1}],
        "battle":[{"id":99}]
    });
    let mut counters = BTreeMap::from([(EQUIP_ALLOC.into(), 5)]);
    let done = json!({"completed":true});
    bind_master_face(&mut tables, &mut counters, &done)?;
    assert_eq!(tables["userEquip"][0]["id"], 1);
    tables["battle"] = json!([]);
    bind_master_face(&mut tables, &mut counters, &json!({"completed":false}))?;
    assert_eq!(tables["userEquip"][0]["id"], 1);
    bind_master_face(&mut tables, &mut counters, &done)?;
    bind_master_face(&mut tables, &mut counters, &done)?;
    assert_eq!(
        tables["userEquip"][0],
        json!({"id":6,"userId":2,"equipId":1,"lv":4})
    );
    assert_eq!(tables["userDeck"][0]["deckInfo"]["userEquipId"], 6);
    assert_eq!(tables["userEventDeck"][0]["userEquipId"], 6);
    assert_eq!(tables["userEventDeck"][1]["userEquipId"], 1);
    assert_eq!(counters[EQUIP_ALLOC], 6);
    Ok(())
}
pub(super) fn grant_master_equipment(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    scope: i64,
    target: i64,
    at: i64,
) -> Result<Value> {
    ensure!(
        list(master, "mstEquip")
            .filter(|r| r["id"] == target)
            .count()
            == 1
            && !list(tables, "userEquip").any(|r| r["equipId"] == target),
        "mystic code owned or missing"
    );
    let next = next_equipment_id(tables, counters)?;
    let row = json!({"id":next,"userId":scope,"equipId":target,"lv":1,"exp":0,"skillLv1":1,"skillLv2":1,"skillLv3":1,"createdAt":at,"updatedAt":at});
    counters.insert(EQUIP_ALLOC.into(), next);
    rows_mut(tables, "userEquip")?.push(row.clone());
    Ok(json!({"mystic_code":row}))
}
pub(super) fn grant_costume_right(
    master: &Value,
    tables: &mut Value,
    scope: i64,
    target: i64,
    at: i64,
) -> Result<Value> {
    let (sid, costume) = (target / 100, target % 100);
    ensure!(
        costume > 0 && list(master, "mstSvt").any(|r| r["id"] == sid),
        "costume target missing"
    );
    ensure!(
        list(tables, "userSvtCollection")
            .filter(|r| r["svtId"] == sid)
            .count()
            <= 1,
        "duplicate costume collection"
    );
    if !list(tables, "userSvtCollection").any(|r| r["svtId"] == sid) {
        rows_mut(tables,"userSvtCollection")?.push(json!({"userId":scope,"svtId":sid,"maxLv":0,"maxLimitCount":0,"maxHp":0,"maxAtk":0,"maxAdjustHp":0,"maxAdjustAtk":0,"skillLv1":1,"skillLv2":1,"skillLv3":1,"treasureDeviceLv1":if sid==800100{0}else{1},"svtCommonFlag":0,"friendship":0,"friendshipRank":0,"friendshipExceedCount":0,"flag":0,"status":0,"getNum":0,"totalGetNum":0,"voicePlayed":0,"voicePlayed2":0,"tdPlayed":[],"costumeIds":[],"createdAt":at,"updatedAt":at}));
    }
    let record = rows_mut(tables, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == sid)
        .context("costume collection")?;
    if record.get("costumeIds").is_none() {
        record["costumeIds"] = json!([]);
    }
    let costumes = record["costumeIds"]
        .as_array_mut()
        .context("costume rights list")?;
    ensure!(
        !costumes.iter().any(|v| v
            .as_i64()
            .is_some_and(|v| v.unsigned_abs() == costume as u64)),
        "costume right owned"
    );
    costumes.push(json!(-costume));
    record["updatedAt"] = json!(at);
    Ok(json!({"svt_id":sid,"costume_id":costume,"opening_right_only":true,"servant_granted":false}))
}
pub const ROUTES: &[&str] = &["/shop/purchase", "/shop/resetPurchaseNum", "/coinRoom/put"];
const RESET_SHOP: i64 = 920200046;
const RESET_ITEM: i64 = 94137703;
fn n(row: &Value, key: &str) -> i64 {
    row[key].as_i64().unwrap_or(0)
}
fn list<'a>(value: &'a Value, table: &str) -> impl Iterator<Item = &'a Value> {
    value[table].as_array().into_iter().flatten()
}
fn constant(master: &Value, name: &str) -> Result<i64> {
    list(master, "mstConstant")
        .chain(list(master, "mstConstantLong"))
        .find(|r| r["name"] == name)
        .and_then(|r| r["value"].as_i64())
        .context("workshop constant")
}
fn owns(tables: &Value, sid: i64) -> bool {
    list(tables, "userSvtCollection").any(|r| r["svtId"] == sid && collection::acquired(r))
        || ["userSvt", "userSvtStorage"]
            .iter()
            .any(|name| list(tables, name).any(|r| r["svtId"] == sid))
        || list(tables, "userPresentBox").any(|r| {
            r["receiveUserId"] == tables["userGame"][0]["userId"]
                && r["giftType"] == 1
                && r["objectId"] == sid
        })
}
fn clear(tables: &Value, id: i64, phase: Option<i64>) -> bool {
    list(tables, "userQuest").any(|r| {
        r["questId"] == id
            && n(r, "status") & 2 == 0
            && (n(r, "clearNum") > 0 && n(r, "expireAt") == 0
                || phase.is_some_and(|p| n(r, "questPhase") > p))
    })
}
pub(super) fn scalar(
    master: &Value,
    tables: &Value,
    kind: i64,
    value: i64,
    num: i64,
    depth: usize,
) -> Result<bool> {
    let shop = || {
        list(tables, "userShop")
            .find(|r| r["shopId"] == value && r["userId"] == tables["userGame"][0]["userId"])
    };
    Ok(match kind {
        0 => true,
        1 => clear(tables, value, None),
        8 => owns(tables, value),
        35 => shop().is_some_and(|r| n(r, "num") >= 1),
        36 => !clear(tables, value, None),
        37 => shop().is_none_or(|r| n(r, "num") == 0),
        38 => !owns(tables, value),
        39 => list(master, "mstShop")
            .find(|r| r["eventId"] == value && r["purchaseType"] == 4)
            .is_some_and(|s| {
                list(tables, "userShop")
                    .find(|r| r["shopId"] == s["baseShopId"])
                    .is_none_or(|r| n(r, "num") == 0)
            }),
        46 => clear(tables, value, Some(num)),
        77 => !list(tables, "userEventMission")
            .any(|r| r["missionId"] == value && r["missionProgressType"] == 5),
        79 => !list(tables, "userSvtCollection")
            .filter(|r| r["svtId"] == value / 100)
            .flat_map(|r| r["costumeIds"].as_array().into_iter().flatten())
            .any(|v| v.as_i64().is_some_and(|i| i.abs() == value % 100)),
        108 => !list(tables, "userCommandCodeCollection")
            .any(|r| r["commandCodeId"] == value && r["status"] == 2),
        112 => {
            let mut total = 0;
            for r in list(tables, "userSvt").filter(|r| r["svtId"] == value) {
                let def = list(master, "mstSvt")
                    .find(|d| d["id"] == r["svtId"])
                    .context("shop servant")?;
                if n(def, "flag") & 4 == 0 {
                    total += n(r, "treasureDeviceLv1");
                }
            }
            total += list(tables, "userPresentBox")
                .filter(|r| r["giftType"] == 1 && r["objectId"] == value)
                .count() as i64;
            total <= num
        }
        113 => common(master, tables, value, depth + 1)?,
        146 => (1..=4).contains(&num) && shop().is_none_or(|r| n(r, "flag") & (1 << num) == 0),
        265 => !list(tables, "userEquip").any(|r| r["equipId"] == value),
        _ => false,
    })
}
fn common(master: &Value, tables: &Value, id: i64, depth: usize) -> Result<bool> {
    ensure!(depth < 8, "recursive shop common release");
    let mut groups: BTreeMap<i64, Vec<bool>> = BTreeMap::new();
    for r in list(master, "mstCommonRelease").filter(|r| r["id"] == id) {
        groups.entry(n(r, "condGroup")).or_default().push(scalar(
            master,
            tables,
            n(r, "condType"),
            n(r, "condId"),
            n(r, "condNum"),
            depth,
        )?);
    }
    Ok(groups.values().any(|g| g.iter().all(|b| *b)))
}
fn release(master: &Value, tables: &Value, row: &Value) -> Result<bool> {
    let values = row["condValues"]
        .as_array()
        .context("shop release values")?;
    let kind = n(row, "condType");
    let num = n(row, "condNum");
    if values.len() < 2 {
        return scalar(
            master,
            tables,
            kind,
            values.first().and_then(Value::as_i64).unwrap_or(0),
            num,
            0,
        );
    }
    let used = |value: &Value| {
        list(tables, "userShop")
            .find(|r| r["shopId"] == *value)
            .map_or(0, |r| n(r, "num"))
    };
    Ok(match kind {
        0 => true,
        35 => num > 0 && values.iter().map(used).sum::<i64>() == num,
        37 => values.iter().any(|v| used(v) == 0),
        65 => values
            .iter()
            .all(|v| v.as_i64().is_some_and(|id| !clear(tables, id, None))),
        _ => false,
    })
}
fn monthly(offer: &Value) -> bool {
    matches!(n(offer, "shopType"), 2 | 3) && n(offer, "flag") & 4096 != 0
}
fn leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}
fn days(year: i64, month: i64) -> i64 {
    match month {
        2 => {
            if leap(year) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
fn date(at: i64) -> Result<(i64, i64, i64, i64)> {
    ensure!((0..=4_102_444_800).contains(&at), "workshop calendar range");
    let mut remain = at / 86400;
    let mut year = 1970;
    while remain >= if leap(year) { 366 } else { 365 } {
        remain -= if leap(year) { 366 } else { 365 };
        year += 1;
    }
    let mut month = 1;
    while remain >= days(year, month) {
        remain -= days(year, month);
        month += 1;
    }
    Ok((year, month, remain + 1, at % 86400))
}
fn timestamp(year: i64, month: i64, day: i64, seconds: i64) -> i64 {
    let count: i64 = (1970..year)
        .map(|y| if leap(y) { 366 } else { 365 })
        .sum::<i64>()
        + (1..month).map(|m| days(year, m)).sum::<i64>()
        + day.min(days(year, month))
        - 1;
    count * 86400 + seconds
}
fn period(offer: &Value, at: i64) -> Result<(i64, i64)> {
    let end = n(offer, "closedAt") + 1;
    if at < end {
        return Ok((n(offer, "openedAt"), end));
    }
    let (_, _, anchor_day, seconds) = date(end + 9 * 3600)?;
    let (year, month, _, _) = date(at + 9 * 3600)?;
    let mut index = year * 12 + month - 1;
    if timestamp(year, month, anchor_day, seconds) - 9 * 3600 > at {
        index -= 1;
    }
    let boundary = |i: i64| timestamp(i / 12, i % 12 + 1, anchor_day, seconds) - 9 * 3600;
    Ok((boundary(index), boundary(index + 1)))
}
fn family(master: &Value, offer: &Value) -> Result<String> {
    let mut body = json!({"offer":{},"release":[]});
    for field in [
        "shopType",
        "purchaseType",
        "payType",
        "itemIds",
        "prices",
        "targetIds",
        "setNum",
        "limitNum",
        "defaultLv",
        "defaultLimitCount",
        "script",
        "anotherPayType",
        "anotherItemIds",
        "useAnotherPayCommonReleaseId",
        "freeShopCondId",
    ] {
        body["offer"][field] = offer[field].clone();
    }
    for r in list(master, "mstShopRelease").filter(|r| r["shopId"] == offer["id"]) {
        let mut r = r.clone();
        r.as_object_mut().context("shop release")?.remove("shopId");
        body["release"]
            .as_array_mut()
            .context("shop releases")?
            .push(r);
    }
    Ok(digest(&serde_json::to_vec(&body)?))
}
pub(super) fn owns_opening(tables: &Value, shop: i64) -> bool {
    let owner = &tables["userGame"][0]["userId"];
    let mut rows = list(tables, "userShop").filter(|r| r["shopId"] == shop);
    owner.as_u64().is_some_and(|id| id > 0)
        && rows
            .next()
            .is_some_and(|r| r["userId"] == *owner && n(r, "num") > 0)
        && rows.next().is_none()
}

// Permanent interludes use the event shop protocol without an archive cycle.
fn interlude_opening(row: &Value) -> Option<i64> {
    if row["shopType"] != 1 || row["baseShopId"] != row["id"] {
        return None;
    }
    match (
        n(row, "eventId"),
        n(row, "id"),
        n(row, "purchaseType"),
        n(row, "payType"),
    ) {
        (80292, 80292000..=80292016 | 80292018..=80292022 | 80292100..=80292115, 1, 6)
        | (80292, 80292017, 13, 2)
        | (80292, 80292116, 1, 2) => Some(6000420),
        (80379, 80379001 | 80379002, 5, 6) => Some(6000668),
        _ => None,
    }
}

fn reset_interlude(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    offer: &Value,
    at: i64,
) -> Result<Value> {
    let mut next = tables.clone();
    let mut ledger = counters.clone();
    let owner = next["userGame"][0]["userId"].clone();
    let mut seen = BTreeSet::new();
    let mut refund = 0_i64;
    for target in rows(offer, "targetIds")? {
        let id = target.as_i64().context("reset target")?;
        ensure!(
            seen.insert(id) && matches!(id,80292000..=80292016 | 80292018..=80292022),
            "invalid reset list"
        );
        let item = list(master, "mstShop")
            .find(|r| r["id"] == id)
            .context("reset offer")?;
        ensure!(
            interlude_opening(item) == Some(6000420)
                && item["itemIds"] == json!([94050903])
                && item["limitNum"] == 1
                && item["setNum"] == 1
                && rows(item, "targetIds")?.len() == 1,
            "invalid reset product"
        );
        let (key, count, _) = stock(master, &next, &ledger, item, at)?;
        if count == 0 {
            continue;
        }
        ensure!(owns_opening(&next, id), "invalid purchase owner");
        let product = item["targetIds"][0].as_i64().context("reset product")?;
        spend_item(&mut next, "userItem", "itemId", product, 1, at)?;
        let price = item["prices"][0]
            .as_i64()
            .filter(|p| *p > 0)
            .context("reset price")?;
        refund = refund.checked_add(price).context("refund overflow")?;
        let record = rows_mut(&mut next, "userShop")?
            .iter_mut()
            .find(|r| r["shopId"] == id && r["userId"] == owner)
            .context("reset record")?;
        record["num"] = json!(0);
        record["flag"] = json!(n(record, "flag") & !2);
        record["updatedAt"] = json!(at);
        ledger.insert(key, 0);
    }
    ensure!(seen.len() == 22 && refund > 0, "empty or incomplete reset");
    debit(&mut next, offer, 1, false, at)?;
    credit(master, &mut next, 94050903, refund, at)?;
    *tables = next;
    *counters = ledger;
    Ok(json!({}))
}
// (opening shop, permanent edition, gift reference, inventory ticket).
// The compiled shop view omits mstGift. Keep its reviewed single-item mappings
// here rather than confusing gift IDs with inventory IDs.
const SELECTIONS: [(i64, i64, i64, i64); 11] = [
    (6000104, 80009, 0, 0),
    (6000189, 80052, 94022401, 94022401),
    (6000208, 80032, 94024801, 94024801),
    (6000285, 80243, 94034606, 94034606),
    (6000385, 80279, 700195, 94046506),
    (6000506, 80317, 700233, 94056506),
    (6000617, 80366, 700317, 94067501),
    (6000766, 80427, 700427, 94081806),
    (6000897, 80463, 700581, 94093305),
    (6001059, 80528, 700747, 94141505),
    (6001232, 80605, 700893, 94154402),
];

fn selection_gate(row: &Value) -> Option<i64> {
    if row["purchaseType"] != 4 || row["limitNum"] != 1 || row["setNum"] != 1 {
        return None;
    }
    SELECTIONS.iter().find_map(|&(shop, event, _, ticket)| {
        (row["eventId"] == event
            && if ticket == 0 {
                row["shopType"] == 2 && row["payType"] == 4
            } else {
                row["shopType"] == 1 && row["payType"] == 6 && row["itemIds"] == json!([ticket])
            })
        .then_some(shop)
    })
}

fn selection_ticket(master: &Value, row: &Value) -> Result<Option<i64>> {
    let Some(&(_, event, gift, ticket)) = SELECTIONS.iter().find(|s| row["id"] == s.0) else {
        return Ok(None);
    };
    ensure!(
        row["shopType"] == 3
            && row["limitNum"] == 1
            && row["baseShopId"] == row["id"]
            && row["setNum"] == 1
            && row["payType"] == 10,
        "invalid selection gate"
    );
    if ticket == 0 {
        ensure!(
            row["purchaseType"] == 7 && row["targetIds"] == json!([event]),
            "invalid selection right"
        );
        return Ok(None);
    }
    ensure!(
        row["purchaseType"] == 5 && rows(row, "targetIds")?.len() == 1,
        "invalid selection bundle"
    );
    let parts: Vec<_> = list(master, "mstSetItem")
        .filter(|r| r["id"] == row["targetIds"][0])
        .collect();
    let kind = if ticket == 94024801 { 18 } else { 20 };
    ensure!(
        parts.len() == 2
            && parts.iter().all(|r| r["setNum"] == 1)
            && parts
                .iter()
                .any(|r| r["purchaseType"] == 7 && r["targetId"] == event)
            && parts
                .iter()
                .any(|r| r["purchaseType"] == kind && r["targetId"] == gift),
        "selection bundle mismatch"
    );
    Ok(Some(ticket))
}

fn available_items(master: &Value, at: i64) -> BTreeSet<i64> {
    list(master, "mstItem")
        .filter(|r| n(r, "startedAt") <= at && at < n(r, "endedAt"))
        .map(|r| n(r, "id"))
        .collect()
}

fn deliverable(row: &Value, available: &BTreeSet<i64>) -> bool {
    if let Some(&(_, _, _, ticket)) = SELECTIONS
        .iter()
        .find(|s| row["id"] == s.0 || row["eventId"] == s.1)
    {
        return ticket == 0 || available.contains(&ticket);
    }
    row["purchaseType"] != 1
        || list(row, "targetIds").all(|v| v.as_i64().is_some_and(|id| available.contains(&id)))
}

// Reopened seasonal consumables share stock only within one prism currency.
// Keep unique unlocks, selectable gifts, playable cards and ordinary CEs intact.
fn prism_supply(row: &Value) -> bool {
    if row["eventId"] != 0
        || newyear_limited(row)
        || n(row, "limitNum") <= 0
        || row["baseShopId"] != row["id"]
        || !matches!(
            (n(row, "shopType"), n(row, "payType")),
            (2, 4) | (3, 10) | (13, 11)
        )
        || list(row, "targetIds").count() != 1
    {
        return false;
    }
    let target = row["targetIds"][0].as_i64().unwrap_or_default();
    match n(row, "purchaseType") {
        1 => target > 0,
        4 => matches!(
            target,
            9570300 | 9670300 | 9570400 | 9670400 | 9770400 | 9770500 | 9800000..=9899999
        ),
        5 => {
            row["shopType"] == 2
                && matches!(
                    target,
                    11011
                        | 14212
                        | 11044
                        | 11078
                        | 11117
                        | 11156
                        | 11200
                        | 11234
                        | 11268
                        | 11333
                        | 11399
                        | 11471
                )
        }
        _ => false,
    }
}

fn newyear_limited(row: &Value) -> bool {
    n(row, "flag") & 2048 != 0 && n(row, "openedAt") >= 1798729200
}

#[test]
fn newyear_limited_prism_stock_and_expiry() -> Result<()> {
    let row = json!({"id":11544,"baseShopId":11544,"eventId":0,
        "shopType":2,"purchaseType":4,"payType":4,"targetIds":[9810230],
        "limitNum":10,"setNum":1,"openedAt":1798729200,
        "closedAt":1799985599,"flag":2048});
    assert!(!prism_supply(&row));
    assert_eq!(stock_limit(&row), 10);
    let master = json!({"mstShop":[row.clone()]});
    let counts = BTreeMap::new();
    offer(&master, 11544, 1798729200, &counts)?;
    assert!(offer(&master, 11544, 1799985599, &counts).is_err());
    let mut ordinary = row;
    ordinary["flag"] = json!(0);
    assert!(prism_supply(&ordinary));
    assert_eq!(stock_limit(&ordinary), 99_999);
    Ok(())
}

fn stock_limit(row: &Value) -> i64 {
    if prism_supply(row) {
        99_999
    } else {
        n(row, "limitNum")
    }
}

// Keep original IDs and monthly family keys for existing account counters.
// Never combine counters or change previously delivered inventory.
fn redundant_supplies(master: &Value, items: &Value, at: i64) -> Result<BTreeSet<i64>> {
    let mut keep = BTreeMap::new();
    let mut hidden = BTreeSet::new();
    let mut sets = BTreeMap::<i64, Vec<(i64, i64, i64)>>::new();
    for part in list(items, "mstSetItem") {
        sets.entry(n(part, "id")).or_default().push((
            n(part, "purchaseType"),
            n(part, "targetId"),
            n(part, "setNum"),
        ));
    }
    for parts in sets.values_mut() {
        parts.sort_unstable();
    }
    for row in list(master, "mstShop").filter(|r| prism_supply(r) && n(r, "openedAt") <= at) {
        if row["shopType"] == 13 && at >= n(row, "closedAt") {
            continue;
        }
        // Compare delivered goods, not prices, translated names or old
        // campaign gates. The winning row keeps its own price and gates.
        let target = row["targetIds"][0].as_i64().context("supply target")?;
        let kind = n(row, "purchaseType");
        let parts = sets.get(&target).filter(|_| kind == 5);
        let identity = (
            n(row, "shopType"),
            n(row, "payType"),
            serde_json::to_vec(&row["itemIds"])?,
            kind,
            if parts.is_some() { 0 } else { target },
            parts,
            n(row, "setNum"),
            n(row, "defaultLv").max(1),
            n(row, "defaultLimitCount"),
            serde_json::to_vec(&row["script"])?,
        );
        let regular = n(row, "flag") & 2048 == 0
            && (monthly(row) || n(row, "imageId") < 80000 || row["imageId"] == 80450);
        let rank = (
            regular,
            n(row, "closedAt") == i64::from(i32::MAX),
            monthly(row),
            n(row, "openedAt"),
            n(row, "id"),
        );
        let best = keep.entry(identity).or_insert(rank);
        if *best != rank {
            hidden.insert((*best).min(rank).4);
            *best = (*best).max(rank);
        }
    }
    Ok(hidden)
}

fn project_supply(row: &mut Value) {
    row["limitNum"] = json!(stock_limit(row));
    // Old event sprites are absent from the current item atlas. Ask the
    // client for the real item/card face, or use the standard set artwork.
    row["imageId"] = match n(row, "purchaseType") {
        5 if row["targetIds"][0] == 11011 => json!(14),
        5 if row["targetIds"][0] == 14212 => json!(80450),
        5 => json!(13),
        _ => json!(0),
    };
}

fn offer(master: &Value, id: i64, at: i64, counts: &BTreeMap<String, i64>) -> Result<Value> {
    let row = list(master, "mstShop")
        .find(|r| r["id"] == id)
        .context("shop offer")?;
    let event = n(row, "eventId");
    if row["shopType"] == 12 {
        ensure!(
            event == 0
                && id > 0
                && row["baseShopId"] == id
                && row["purchaseType"] == 4
                && row["payType"] == 13
                && row["prices"] == json!([0])
                && row["itemIds"] == json!([0])
                && row["limitNum"] == 1
                && row["setNum"] == 1
                && matches!(rows(row,"targetIds")?.as_slice(), [target] if target.as_i64().is_some_and(|v| v>0))
                && n(row, "openedAt") <= at
                && at < n(row, "closedAt"),
            "invalid free selector or period"
        );
        return Ok(row.clone());
    }
    if row["shopType"] == 16 {
        ensure!(
            event == 0
                && row["purchaseType"] == 4
                && row["setNum"] == 1
                && n(row, "baseShopId") > 0
                && n(row, "limitNum") > 0
                && ((row["payType"] == 10 && row["itemIds"] == json!([18]))
                    || (row["payType"] == 4 && row["itemIds"] == json!([0]))),
            "invalid archive exchange"
        );
        let targets = rows(row, "targetIds")?;
        ensure!(
            targets.len() == 1
                && targets[0].as_i64().is_some_and(|id| id > 0)
                && n(row, "openedAt") <= at
                && at < n(row, "closedAt"),
            "invalid archive target or period"
        );
        return Ok(row.clone());
    }
    if selection_gate(row).is_some() {
        ensure!(
            n(row, "openedAt") <= at && deliverable(row, &available_items(master, at)),
            "selection closed"
        );
        return Ok(row.clone());
    }
    if interlude_opening(row).is_some() {
        ensure!(
            n(row, "openedAt") <= at && at < n(row, "closedAt"),
            "interlude shop closed"
        );
        return Ok(row.clone());
    }
    if event > 0 && row["shopType"] == 1 {
        ensure!(
            historical::exchange_open(counts, event) && exchange::listed(&master["_history"], row),
            "inactive historical exchange"
        );
        let mut exchange = row.clone();
        ensure!(exchange::extend_offer(&mut exchange, at), "exchange closed");
        return Ok(exchange);
    }
    ensure!(
        row["eventId"] == 0
            && matches!(n(row, "shopType"), 2 | 3 | 4 | 5 | 6 | 7 | 8 | 11 | 13 | 15),
        "permanent workshop offer required"
    );
    ensure!(n(row, "openedAt") <= at, "shop not opened");
    if prism_supply(row) {
        ensure!(
            !redundant_supplies(master, master, at)?.contains(&id),
            "superseded supply"
        );
        ensure!(
            row["shopType"] != 13 || at < n(row, "closedAt"),
            "shop offer expired"
        );
    } else if monthly(row) {
        let key = family(master, row)?;
        let mut selected = (n(row, "openedAt"), id);
        for other in list(master, "mstShop")
            .filter(|r| r["eventId"] == 0 && monthly(r) && n(r, "openedAt") <= at)
        {
            if family(master, other)? == key {
                selected = selected.max((n(other, "openedAt"), n(other, "id")));
            }
        }
        ensure!(selected.1 == id, "historical monthly template");
    } else if newyear_limited(row)
        || !matches!(n(row, "shopType"), 2 | 3)
        || n(row, "limitNum") == 0
    {
        ensure!(at < n(row, "closedAt"), "shop offer expired");
    }
    Ok(row.clone())
}
fn stock(
    master: &Value,
    tables: &Value,
    counters: &BTreeMap<String, i64>,
    offer: &Value,
    at: i64,
) -> Result<(String, i64, i64)> {
    let base = &offer["baseShopId"];
    let row = list(tables, "userShop").find(|r| r["shopId"] == *base);
    let reset = row.map_or(0, |r| n(r, "resetNum"));
    ensure!(reset >= 0, "negative shop reset");
    let (key, used) = if monthly(offer) {
        let family_key = family(master, offer)?;
        let (start, end) = period(offer, at)?;
        let mut used = 0;
        for other in list(master, "mstShop").filter(|r| r["eventId"] == 0 && monthly(r)) {
            if family(master, other)? != family_key {
                continue;
            }
            if let Some(r) = list(tables, "userShop").find(|r| {
                r["shopId"] == other["baseShopId"]
                    && start <= n(r, "updatedAt")
                    && n(r, "updatedAt") < end
            }) {
                used += n(r, "num");
            }
        }
        (
            format!("workshop:stock:v1:month:{family_key}:{start}:{end}"),
            used,
        )
    } else {
        (
            format!(
                "workshop:stock:v1:lifetime:{}:{reset}",
                n(offer, "baseShopId")
            ),
            row.map_or(0, |r| n(r, "num")),
        )
    };
    let count = counters.get(&key).copied().unwrap_or(used);
    ensure!(
        count >= 0 && (stock_limit(offer) == 0 || count <= stock_limit(offer)),
        "invalid stock count"
    );
    if counters.contains_key(&key) {
        if monthly(offer) {
            let (start, end) = period(offer, at)?;
            ensure!(
                row.is_some_and(|r| start <= n(r, "updatedAt")
                    && n(r, "updatedAt") < end
                    && n(r, "num") == count),
                "monthly stock marker differs"
            );
        } else {
            ensure!(count == used, "lifetime stock marker differs");
        }
    }
    Ok((key, count, reset))
}
pub fn spend_item(
    tables: &mut Value,
    table: &str,
    field: &str,
    id: i64,
    quantity: i64,
    at: i64,
) -> Result<()> {
    ensure!(quantity >= 0, "negative item payment");
    if quantity == 0 {
        return Ok(());
    }
    let scope = tables["userGame"][0]["userId"].clone();
    let row = rows_mut(tables, table)?
        .iter_mut()
        .find(|r| r[field] == id)
        .context("payment item missing")?;
    ensure!(
        row["userId"] == scope && n(row, "num") >= quantity,
        "insufficient or foreign payment item"
    );
    row["num"] = json!(n(row, "num") - quantity);
    if row.get("updatedAt").is_some() {
        row["updatedAt"] = json!(at);
    }
    Ok(())
}
fn debit(tables: &mut Value, offer: &Value, quantity: i64, free: bool, at: i64) -> Result<()> {
    let prices = offer["prices"].as_array().context("shop prices")?;
    ensure!(
        prices.len() == 1 && prices[0].as_i64().is_some_and(|p| p >= 0),
        "single shop price required"
    );
    let kind = n(offer, "payType");
    let amount = if free || kind == 13 {
        0
    } else {
        prices[0]
            .as_i64()
            .context("shop price")?
            .checked_mul(quantity)
            .context("shop price overflow")?
    };
    ensure!(
        (0..=i32::MAX as i64).contains(&amount),
        "shop payment overflow"
    );
    if amount == 0 {
        return Ok(());
    }
    match kind {
        6 => {
            let ids = rows(offer, "itemIds")?;
            ensure!(
                offer["shopType"] == 1 && ids.len() == 1 && amount > 0,
                "event currency"
            );
            spend_item(
                tables,
                "userItem",
                "itemId",
                ids[0].as_i64().context("token")?,
                amount,
                at,
            )?;
        }
        1 => {
            let game = &mut tables["userGame"][0];
            ensure!(
                n(game, "freeStone") >= amount
                    && n(game, "stone") == n(game, "freeStone") + n(game, "chargeStone"),
                "insufficient free stone"
            );
            game["freeStone"] = json!(n(game, "freeStone") - amount);
            game["stone"] = json!(n(game, "stone") - amount);
        }
        2 => {
            let game = &mut tables["userGame"][0];
            ensure!(n(game, "qp") >= amount, "insufficient QP");
            game["qp"] = json!(n(game, "qp") - amount);
            game["updatedAt"] = json!(at);
        }
        10 => {
            let rare = n(&tables["userGame"][0], "rarePri");
            ensure!(rare >= amount, "insufficient rare prisms");
            for row in rows_mut(tables, "userItem")?
                .iter_mut()
                .filter(|r| r["itemId"] == 18)
            {
                ensure!(n(row, "num") == rare, "rare prism mirror differs");
                row["num"] = json!(rare - amount);
                row["updatedAt"] = json!(at);
            }
            tables["userGame"][0]["rarePri"] = json!(rare - amount);
            tables["userGame"][0]["updatedAt"] = json!(at);
        }
        4 | 8 | 9 | 11 => {
            let item = match kind {
                4 => 3,
                8 => 16,
                9 => {
                    ensure!(
                        offer["shopType"] == 7
                            && offer["purchaseType"] == 4
                            && offer["itemIds"] == json!([17])
                            && offer["prices"] == json!([10])
                            && quantity == 1,
                        "exact ten USO exchange required"
                    );
                    17
                }
                _ => {
                    let ids = offer["itemIds"].as_array().context("payment item")?;
                    ensure!(ids.len() == 1, "one shop payment item");
                    ids[0]
                        .as_i64()
                        .filter(|n| *n > 0)
                        .context("shop payment item")?
                }
            };
            spend_item(tables, "userItem", "itemId", item, amount, at)?;
        }
        _ => bail!("unsupported workshop payment"),
    }
    Ok(())
}
fn credit(master: &Value, tables: &mut Value, id: i64, amount: i64, at: i64) -> Result<()> {
    credit_item(master, tables, id, amount, at, None)
}
fn credit_item(
    master: &Value,
    tables: &mut Value,
    id: i64,
    amount: i64,
    at: i64,
    exchange: Option<i64>,
) -> Result<()> {
    let item = list(master, "mstItem")
        .find(|r| r["id"] == id)
        .context("shop reward item")?;
    ensure!(
        (item["eventId"] == 0 || exchange.is_some_and(|event| item["eventId"] == event))
            && exchange::item_live(item, at, exchange),
        "shop item lifetime"
    );
    if id == 4 {
        // Preserve the golden workshop ledger contract. The summon FP wallet
        // has its own tblUserGame adapter; shop item credits use userItem.
        let scope = tables["userGame"][0]["userId"].clone();
        let entries = rows_mut(tables, "userItem")?;
        if !entries.iter().any(|r| r["itemId"] == id) {
            entries.push(json!({"userId":scope,"itemId":id,"num":0,"createdAt":at,"updatedAt":at}));
        }
        let row = entries
            .iter_mut()
            .find(|r| r["itemId"] == id)
            .context("workshop FP item")?;
        let cap = if n(item, "maxNum") == 0 {
            i32::MAX as i64
        } else {
            n(item, "maxNum")
        };
        ensure!(
            amount > 0 && amount <= i32::MAX as i64 && n(row, "num") <= cap - amount,
            "shop item capacity"
        );
        row["num"] = json!(n(row, "num") + amount);
        row["updatedAt"] = json!(at);
        Ok(())
    } else {
        present::item_credit(master, tables, id, amount, at)
    }
}
fn issue(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    offer: &Value,
    quantity: i64,
    at: i64,
) -> Result<bool> {
    let mut rewards = Vec::new();
    let amount = n(offer, "setNum")
        .checked_mul(quantity)
        .context("reward overflow")?;
    ensure!(
        (1..=i32::MAX as i64).contains(&amount),
        "shop reward quantity"
    );
    for id in offer["targetIds"]
        .as_array()
        .context("shop reward targets")?
    {
        if offer["purchaseType"] == 5 {
            let mut found = false;
            for r in list(master, "mstSetItem").filter(|r| r["id"] == *id) {
                found = true;
                ensure!(r["purchaseType"] != 5, "recursive shop bundle");
                rewards.push((
                    n(r, "purchaseType"),
                    n(r, "targetId"),
                    amount
                        .checked_mul(n(r, "setNum"))
                        .context("bundle overflow")?,
                ));
            }
            ensure!(found, "shop bundle missing");
        } else {
            rewards.push((
                n(offer, "purchaseType"),
                id.as_i64().context("shop target")?,
                amount,
            ));
        }
    }
    ensure!(rewards.len() <= 99, "shop bundle bound");
    let scope = tables["userGame"][0]["userId"].clone();
    // Only offer() can admit an archived exchange, after activation and membership checks.
    let exchange = exchange::listed(&master["_history"], offer).then(|| n(offer, "eventId"));
    let mut gifted = false;
    for (kind, id, mut amount) in rewards {
        ensure!(
            (1..=i32::MAX as i64).contains(&amount),
            "shop reward quantity overflow"
        );
        let item = if matches!(kind, 1 | 18) {
            Some(
                list(master, "mstItem")
                    .find(|r| r["id"] == id && exchange::item_live(r, at, exchange))
                    .context("shop present item")?,
            )
        } else {
            None
        };
        if kind == 1 && item.is_some_and(|r| r["isPresent"] == false || r["isPresent"] == 0) {
            credit_item(master, tables, id, amount, at, exchange)?;
            continue;
        }
        ensure!(
            matches!(kind, 1 | 4 | 18 | 19 | 21),
            "shop reward needs rights adapter"
        );
        let gift_type = if kind == 19 {
            11
        } else if matches!(kind, 4 | 21) {
            1
        } else {
            2
        };
        while amount > 0 {
            let chunk = amount.min(1000);
            amount -= chunk;
            ensure!(
                (rows(tables, "userPresentBox")?.len() as i64)
                    < constant(master, "MAX_PRESENT_BOX_NUM")?,
                "shop present box full"
            );
            let next = rows(tables, "userPresentBox")?
                .iter()
                .map(|r| n(r, "presentId"))
                .filter(|id| (801000001000000..801000002000000).contains(id))
                .max()
                .unwrap_or(801000000999999)
                .max(
                    counters
                        .get("alloc:present")
                        .copied()
                        .unwrap_or(801000000999999),
                )
                + 1;
            ensure!(next < 801000002000000, "present allocator exhausted");
            counters.insert("alloc:present".into(), next);
            let level = if gift_type == 1 {
                n(offer, "defaultLv").max(1)
            } else {
                n(offer, "defaultLv")
            };
            rows_mut(tables,"userPresentBox")?.push(json!({"presentId":next,"receiveUserId":scope,"objectId":id,"num":chunk,"giftType":gift_type,"lv":level,"limitCount":offer["defaultLimitCount"],"isAuto":false,"fromType":0,"fromId":0,"flag":0,"message":crate::byo::label("Local shop"),"messageId":0,"messageRefType":0,"createdAt":at,"updatedAt":at}));
            gifted = true;
        }
    }
    Ok(gifted)
}
fn exchange_target(offer: &Value) -> Option<i64> {
    let eligible = match n(offer, "shopType") {
        7 => {
            offer["payType"] == 9
                && offer["itemIds"] == json!([17])
                && offer["prices"] == json!([10])
        }
        12 => offer["payType"] == 13 && offer["prices"] == json!([0]),
        _ => false,
    };
    if eligible
        && offer["eventId"] == 0
        && offer["purchaseType"] == 4
        && offer["setNum"] == 1
        && let [target] = offer["targetIds"].as_array()?.as_slice()
    {
        return target.as_i64().filter(|v| *v > 0);
    }
    None
}

fn pay_exchange(
    master: &Value,
    t: &mut Value,
    counts: &mut BTreeMap<String, i64>,
    base: i64,
    sid: i64,
    total: i64,
    at: i64,
) -> Result<()> {
    let key = format!("workshop:coins:v1:{base}");
    let paid = counts.get(&key).copied().unwrap_or(0);
    ensure!(paid >= 0 && total >= paid, "exchange count differs");
    if paid == total {
        return Ok(());
    }
    let amount = list(master, "mstSvtCoin")
        .find(|r| r["svtId"] == sid)
        .map(|r| n(r, "summonNum"))
        .filter(|v| *v > 0)
        .context("exchange summon coin rate")?;
    let owner = t["userGame"][0]["userId"].clone();
    let rows = rows_mut(t, "userSvtCoin")?;
    if !rows.iter().any(|r| r["svtId"] == sid) {
        rows.push(json!({"userId":owner,"svtId":sid,"num":0,"createdAt":at,"updatedAt":at}));
    }
    let row = rows
        .iter_mut()
        .find(|r| r["svtId"] == sid)
        .context("exchange coin row")?;
    let current = n(row, "num");
    ensure!(
        row["userId"] == owner && (0..=99999).contains(&current),
        "exchange coin balance"
    );
    // Defer whole grants until there is room; never block login on a full wallet.
    let grants = (total - paid).min((99999 - current) / amount);
    if grants > 0 {
        row["num"] = json!(current + grants * amount);
        row["updatedAt"] = json!(at);
        counts.insert(key, paid + grants);
    }
    Ok(())
}

pub(super) fn restore_exchange_coins(
    master: &Value,
    t: &mut Value,
    counts: &mut BTreeMap<String, i64>,
    at: i64,
) -> Result<()> {
    let pending: BTreeMap<_, _> = list(t, "userShop")
        .filter_map(|r| {
            let base = n(r, "shopId");
            let total = n(r, "num");
            // Avoid loading the full shop catalogue for unrelated purchases.
            (matches!(base,4_000_000..=4_999_999 | 80_335_001..=80_335_032)
                && r["userId"] == t["userGame"][0]["userId"]
                && total > 0
                && n(r, "resetNum") == 0
                && counts.get(&format!("workshop:stock:v1:lifetime:{base}:0")) == Some(&total)
                && counts
                    .get(&format!("workshop:coins:v1:{base}"))
                    .copied()
                    .unwrap_or(0)
                    < total)
                .then_some((base, total))
        })
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let mut targets = BTreeMap::new();
    for offer in list(master, "mstShop") {
        let base = n(offer, "baseShopId");
        if pending.contains_key(&base)
            && let Some(sid) = exchange_target(offer)
        {
            targets
                .entry(base)
                .or_insert_with(BTreeSet::new)
                .insert(sid);
        }
    }
    for (base, ids) in targets {
        if ids.len() == 1
            && let Some(&sid) = ids.first()
            && list(master, "mstSvtCoin").any(|r| r["svtId"] == sid && n(r, "summonNum") > 0)
        {
            pay_exchange(master, t, counts, base, sid, pending[&base], at)?;
        }
    }
    Ok(())
}

pub fn purchase(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "id")?;
    let quantity = number(fields, "num")?;
    ensure!((1..=10000).contains(&quantity), "shop quantity bound");
    let offer = offer(master, id, at, counters)?;
    let opening = interlude_opening(&offer).or_else(|| selection_gate(&offer));
    let ticket = selection_ticket(master, &offer)?;
    if ticket.is_some() || (offer["purchaseType"] == 1 && matches!(n(&offer, "shopType"), 2 | 3)) {
        ensure!(
            deliverable(&offer, &available_items(master, at)),
            "expired shop reward"
        );
    }
    if let Some(shop) = opening {
        ensure!(owns_opening(tables, shop), "interlude not purchased");
    }
    let selector = offer["shopType"] == 12;
    let mut quest_gate = false;
    let mut group_gate = false;
    for r in list(master, "mstShopRelease").filter(|r| r["shopId"] == id) {
        if selector && r["condType"] == 82 {
            let group = r["condValues"][0].as_i64().context("selector group")?;
            ensure!(
                !group_gate && group > 0 && r["condNum"] == 1 && r["condValues"] == json!([group]),
                "invalid selector group"
            );
            let members: BTreeSet<_> = list(master, "mstShopGroup")
                .filter(|m| m["groupId"] == group)
                .map(|m| n(m, "shopId"))
                .collect();
            ensure!(
                members.contains(&id) && !members.contains(&0),
                "missing selector membership"
            );
            ensure!(
                !list(tables, "userShop")
                    .any(|m| members.contains(&n(m, "shopId")) && n(m, "num") != 0)
                    && members.iter().all(|member| !counters
                        .contains_key(&format!("workshop:stock:v1:lifetime:{member}:0"))),
                "selector already used"
            );
            group_gate = true;
            continue;
        }
        ensure!(release(master, tables, r)?, "shop release closed");
        quest_gate |= r["condType"] == 1 && r["condValues"] == json!([1000011]);
    }
    ensure!(
        !selector || (quantity == 1 && quest_gate && group_gate),
        "incomplete selector gates"
    );
    if opening.is_some() && offer["purchaseType"] == 13 {
        ensure!(quantity == 1, "single interlude reset");
        return reset_interlude(master, tables, counters, &offer, at);
    }
    let free = n(&offer, "freeShopCondId") > 0
        && at >= n(&offer, "freeShopReleaseDate")
        && common(master, tables, n(&offer, "freeShopCondId"), 0)?;
    let (key, used, reset) = stock(master, tables, counters, &offer, at)?;
    ensure!(
        used + quantity < i32::MAX as i64
            && (stock_limit(&offer) == 0 || used + quantity <= stock_limit(&offer)),
        "shop stock exhausted"
    );
    if offer["shopType"] == 1 && matches!(n(&offer, "purchaseType"), 14 | 19) {
        let targets = rows(&offer, "targetIds")?;
        ensure!(
            targets.len() == 1 && quantity == 1 && offer["setNum"] == 1,
            "unique exchange"
        );
        let kind = if offer["purchaseType"] == 14 { 9 } else { 11 };
        let mut gifts = vec![json!({"type":kind,"objectId":targets[0],"num":1})];
        historical::guard(tables, counters, &mut gifts)?;
        ensure!(!gifts.is_empty(), "historical right already granted");
    }
    // Non-refreshable event stock survives a manual cycle reset, even
    // if the native userShop row was dropped during a save migration.
    if opening.is_none() && offer["shopType"] == 1 && n(&offer, "limitNum") > 0 {
        let family = list(master, "_history")
            .find(|f| list(f, "shopIds").any(|v| v == &offer["id"]))
            .context("missing history offer")?;
        if !list(family, "refresh").any(|v| v == &offer["baseShopId"]) {
            let key = format!("history:unique:shop:{}", n(&offer, "baseShopId"));
            let prior = counters.get(&key).copied().unwrap_or(0).max(used);
            let total = prior.checked_add(quantity).context("exchange overflow")?;
            ensure!(
                total <= n(&offer, "limitNum"),
                "historical exchange exhausted"
            );
            counters.insert(key, total);
        }
    }
    debit(tables, &offer, quantity, free, at)?;
    let base = n(&offer, "baseShopId");
    let scope = tables["userGame"][0]["userId"].clone();
    if !list(tables, "userShop").any(|r| r["shopId"] == base) {
        rows_mut(tables, "userShop")?.push(
            json!({"userId":scope,"shopId":base,"num":0,"flag":0,"resetNum":0,"updatedAt":at}),
        );
    }
    let row = rows_mut(tables, "userShop")?
        .iter_mut()
        .find(|r| r["shopId"] == base)
        .context("shop row")?;
    ensure!(row["userId"] == scope, "foreign shop row");
    row["num"] = json!(used + quantity);
    row["resetNum"] = json!(reset);
    row["updatedAt"] = json!(at);
    // Imported stock without a local receipt is not evidence of missing coins.
    if used > 0 && exchange_target(&offer).is_some() && !counters.contains_key(&key) {
        counters
            .entry(format!("workshop:coins:v1:{base}"))
            .or_insert(used);
    }
    counters.insert(key, used + quantity);
    let mut gifted = false;
    match n(&offer, "purchaseType") {
        6 | 7 | 9 | 12 => {}
        10 | 11 => {
            let field = if offer["purchaseType"] == 10 {
                "svtStorageAdjust"
            } else {
                "svtEquipStorageAdjust"
            };
            let increase = quantity
                .checked_mul(n(&offer, "setNum"))
                .context("storage expansion overflow")?;
            let before = n(&tables["userGame"][0], field);
            ensure!(
                before >= 0 && increase > 0 && before <= i32::MAX as i64 - increase,
                "storage expansion overflow"
            );
            tables["userGame"][0][field] = json!(before + increase);
            tables["userGame"][0]["updatedAt"] = json!(at);
        }
        2 => {
            ensure!(quantity == 1, "single mystic code purchase");
            for target in offer["targetIds"]
                .as_array()
                .context("mystic code targets")?
            {
                grant_master_equipment(
                    master,
                    tables,
                    counters,
                    scope.as_i64().context("workshop owner")?,
                    target.as_i64().context("mystic code identity")?,
                    at,
                )?;
            }
        }
        14 => {
            let targets = offer["targetIds"].as_array().context("costume targets")?;
            ensure!(
                quantity == 1 && targets.len() == 1,
                "single costume opening right"
            );
            grant_costume_right(
                master,
                tables,
                scope.as_i64().context("workshop owner")?,
                targets[0].as_i64().context("costume identity")?,
                at,
            )?;
        }
        5 if ticket.is_some() => {
            credit(master, tables, ticket.context("selection ticket")?, 1, at)?
        }
        _ => gifted = issue(master, tables, counters, &offer, quantity, at)?,
    }
    if let Some(sid) = exchange_target(&offer) {
        pay_exchange(master, tables, counters, base, sid, used + quantity, at)?;
    }
    if !gifted {
        let row = rows_mut(tables, "userShop")?
            .iter_mut()
            .find(|r| r["shopId"] == base)
            .context("shop row")?;
        row["flag"] = json!(n(row, "flag") | 2);
    }
    Ok(json!({}))
}
pub fn reset(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "shopId")?;
    let item = number(fields, "resetItemId")?;
    let offer = offer(master, id, at, counters)?;
    ensure!(offer["shopType"] == 13, "only pure prism shop reset");
    let definition = list(master, "mstShopReset")
        .find(|r| r["shopId"] == id && r["consumeItemId"] == item)
        .context("shop reset coupon")?;
    let (_, used, previous) = stock(master, tables, counters, &offer, at)?;
    ensure!(
        used > 0 && previous < n(definition, "resetLimitNum"),
        "shop reset exhausted"
    );
    spend_item(tables, "userItem", "itemId", item, 1, at)?;
    let row = rows_mut(tables, "userShop")?
        .iter_mut()
        .find(|r| r["shopId"] == offer["baseShopId"])
        .context("reset shop row")?;
    row["num"] = json!(0);
    row["resetNum"] = json!(previous + 1);
    row["updatedAt"] = json!(at);
    let key = format!(
        "workshop:stock:v1:lifetime:{}:{}",
        n(&offer, "baseShopId"),
        previous + 1
    );
    ensure!(
        !counters.contains_key(&key),
        "reset generation already exists"
    );
    counters.insert(key, 0);
    Ok(json!({}))
}
pub fn coin_room(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    ensure!(
        clear(
            tables,
            constant(master, "COIN_ROOM_RELEASE_QUEST_ID")?,
            None
        ),
        "grail casting quest not cleared"
    );
    let selected = array_field(fields, "itemData")?;
    ensure!(
        (1..=500).contains(&selected.len()),
        "bounded coin selection required"
    );
    let threshold = constant(master, "COIN_ROOM_MAX")?;
    let rate = constant(master, "COIN_ROOM_GET")?;
    let maximum = constant(master, "COIN_ROOM_MAX_NUM")?;
    ensure!(
        (threshold, rate, maximum) == (2000, 1, 2),
        "coin room constants differ"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    ensure!(
        rows(tables, "userCoinRoom")?.len() <= 1,
        "ambiguous coin room"
    );
    let mut room = rows(tables, "userCoinRoom")?
        .first()
        .cloned()
        .unwrap_or_else(
            || json!({"userId":scope,"cnt":0,"num":0,"totalNnum":0,"createdAt":at,"updatedAt":at}),
        );
    let opaque: Vec<_> = ["totalNum", "totalNnum"]
        .into_iter()
        .filter(|k| room.get(*k).is_some())
        .collect();
    ensure!(
        room["userId"] == scope
            && opaque.len() == 1
            && room[opaque[0]].as_i64().is_some_and(|v| v >= 0)
            && ["cnt", "num", "createdAt", "updatedAt"]
                .into_iter()
                .all(|k| room[k].as_i64().is_some_and(|v| v >= 0)),
        "coin room owner or schema"
    );
    let month = |t: i64| -> Result<String> {
        let (y, m, _, _) = date(t + 9 * 3600)?;
        Ok(format!("{y:04}-{m:02}"))
    };
    let current = month(at)?;
    let key = format!("workshop:coin-room:month:{current}");
    let used = if n(&room, "updatedAt") > 0 && month(n(&room, "updatedAt"))? == current {
        n(&room, "num")
    } else {
        0
    };
    ensure!(
        counters.get(&key).is_none_or(|v| *v == used),
        "coin room monthly counter differs"
    );
    ensure!(
        (0..threshold).contains(&n(&room, "cnt")) && (0..maximum).contains(&used),
        "coin room monthly capacity exhausted"
    );
    let mut ids = BTreeSet::new();
    let mut amount = 0_i64;
    for choice in &selected {
        ensure!(
            choice.as_object().is_some_and(|o| o.len() == 2)
                && choice["id"].as_i64().is_some_and(|v| v > 0)
                && choice["num"]
                    .as_i64()
                    .is_some_and(|v| v > 0 && v < i32::MAX as i64)
                && ids.insert(n(choice, "id")),
            "unique positive coin selections required"
        );
        amount = amount
            .checked_add(n(choice, "num"))
            .context("coin selection overflow")?;
    }
    ensure!(
        amount * rate <= (maximum - used) * threshold - n(&room, "cnt"),
        "coin selection exceeds monthly capacity"
    );
    for choice in selected {
        let mapping = list(master, "mstSvtCoin")
            .find(|r| r["itemId"] == choice["id"])
            .context("coin item mapping")?;
        spend_item(
            tables,
            "userSvtCoin",
            "svtId",
            n(mapping, "svtId"),
            n(&choice, "num"),
            at,
        )?;
    }
    let total = n(&room, "cnt") + amount * rate;
    let minted = total / threshold;
    room["cnt"] = json!(total % threshold);
    room["num"] = json!(used + minted);
    room["updatedAt"] = json!(at);
    tables["userCoinRoom"] = json!([room]);
    counters.insert(key, used + minted);
    if minted > 0 {
        credit(master, tables, 7999, minted, at)?;
    }
    Ok(json!({}))
}
pub fn boosted_master(master: &Value) -> Result<Value> {
    let mut view = master.clone();
    let template = list(master, "mstShop")
        .find(|r| r["eventId"] == 0 && r["shopType"] == 2 && r["purchaseType"] == 1)
        .context("coupon shop template")?;
    ensure!(
        !list(master, "mstShop").any(|r| r["id"] == RESET_SHOP),
        "coupon shop ID collision"
    );
    let mut coupon = template.clone();
    for (key,value) in json!({"id":RESET_SHOP,"baseShopId":RESET_SHOP,"eventId":0,"shopType":2,"purchaseType":1,"targetIds":[RESET_ITEM],"payType":4,"itemIds":[0],"prices":[100],"setNum":1,"limitNum":999999,"openedAt":1,"closedAt":2147483647,"flag":0,"priority":-3000,"freeShopCondId":0,"anotherPayType":0,"anotherItemIds":[],"useAnotherPayCommonReleaseId":0,"script":{},"defaultLv":1,"defaultLimitCount":0,"name":crate::byo::label("Restock token"),"detail":crate::byo::label("Use one token per reset.")}).as_object().context("coupon projection")? {coupon[key]=value.clone();}
    rows_mut(&mut view, "mstShop")?.push(coupon);
    const SUPPLIES: &[(i64, i64, i64)] = &[
        (1, 6999, 100),
        (1, 7999, 500),
        (1, 1000, 500),
        (4, 9570400, 100),
        (4, 9670400, 100),
        (1, 2000, 50),
        (1, 50, 1),
        (1, 94163601, 10),
        (1, 100, 10),
        (1, 94065901, 100),
    ];
    for (index, (kind, target, price)) in SUPPLIES.iter().enumerate() {
        let id = 920201000 + index as i64;
        ensure!(
            !list(master, "mstShop").any(|r| r["id"] == id),
            "supply shop ID collision"
        );
        let mut supply = template.clone();
        for (key,value) in json!({"id":id,"baseShopId":id,"eventId":0,"shopType":2,"purchaseType":kind,"targetIds":[target],"payType":4,"itemIds":[0],"prices":[price],"setNum":1,"limitNum":999999,"openedAt":1,"closedAt":2147483647,"flag":0,"priority":-2999+index as i64,"freeShopCondId":0,"anotherPayType":0,"anotherItemIds":[],"useAnotherPayCommonReleaseId":0,"script":{},"defaultLv":1,"defaultLimitCount":0}).as_object().context("supply projection")? {supply[key]=value.clone();}
        let source = list(master, if *kind == 1 { "mstItem" } else { "mstSvt" })
            .find(|r| r["id"] == *target)
            .context("supply target")?;
        supply["name"] = source["name"].clone();
        supply["detail"] = if *kind == 1 {
            source["detail"].clone()
        } else {
            json!(crate::byo::label("Supplies"))
        };
        rows_mut(&mut view, "mstShop")?.push(supply);
    }
    let mut selected: BTreeMap<(i64, i64), (i64, i64)> = BTreeMap::new();
    for row in list(master, "mstShop").filter(|r| r["eventId"] == 0 && r["shopType"] == 3) {
        let Some(targets) = row["targetIds"].as_array() else {
            continue;
        };
        if targets.len() != 1 {
            continue;
        }
        let kind = n(row, "purchaseType");
        let target = targets[0].as_i64().context("rare supply target")?;
        if SUPPLIES.iter().any(|(k, t, _)| *k == kind && *t == target) {
            let entry = selected.entry((kind, target)).or_insert((0, 0));
            *entry = (*entry).max((n(row, "openedAt"), n(row, "id")));
        }
    }
    let permanent: BTreeSet<_> = selected.values().map(|(_, id)| *id).collect();
    for row in rows_mut(&mut view, "mstShop")? {
        if row["eventId"] == 0 && row["shopType"] == 15 && matches!(n(row, "purchaseType"), 1 | 4)
            || permanent.contains(&n(row, "id"))
        {
            row["openedAt"] = json!(1);
            row["closedAt"] = json!(2147483647);
            row["limitNum"] = json!(999999);
            if permanent.contains(&n(row, "id")) {
                row["flag"] = json!(n(row, "flag") & !4096);
                row["freeShopCondId"] = json!(0);
            }
        }
    }
    rows_mut(&mut view, "mstShopRelease")?.retain(|r| !permanent.contains(&n(r, "shopId")));
    let shops: BTreeSet<_> = list(master, "mstShop")
        .filter(|r| r["eventId"] == 0 && r["shopType"] == 13 && r["purchaseType"] == 1)
        .map(|r| n(r, "id"))
        .collect();
    for row in rows_mut(&mut view, "mstShopReset")? {
        if shops.contains(&n(row, "shopId")) && row["consumeItemId"] == RESET_ITEM {
            row["resetLimitNum"] = json!(i32::MAX);
        }
    }
    for row in rows_mut(&mut view, "mstItem")? {
        if row["id"] == RESET_ITEM {
            let detail = row["detail"]
                .as_str()
                .context("coupon detail")?
                .replace(crate::byo::label("One use only"), "");
            row["detail"] = json!(detail);
        }
        if row["type"] != 29 {
            row["maxNum"] = json!(if n(row, "maxNum") == 0 {
                999999999
            } else {
                n(row, "maxNum").min(999999999)
            });
        }
        if [94163601, 94065901].contains(&n(row, "id")) {
            row["startedAt"] = json!(1);
            row["endedAt"] = json!(2147483647);
            let detail = row["detail"]
                .as_str()
                .unwrap_or("")
                .split(crate::byo::label("Expiry marker"))
                .next()
                .unwrap_or("")
                .trim_end()
                .to_owned();
            row["detail"] = json!(detail);
        }
    }
    Ok(view)
}

/// Permanent catalogue windows are presentation changes; no account counters
/// or source rows are rewritten when a month changes.
pub fn project_master(master: &Value, at: i64) -> Result<Value> {
    project_with_items(master, master, at)
}
pub(super) fn project_with_items(master: &Value, items: &Value, at: i64) -> Result<Value> {
    let mut projected = master.clone();
    let available = available_items(items, at);
    let hidden = redundant_supplies(master, items, at)?;
    let mut gates = Vec::new();
    let mut groups: BTreeMap<String, (i64, i64)> = BTreeMap::new();
    for row in list(master, "mstShop")
        .filter(|r| r["eventId"] == 0 && monthly(r) && !prism_supply(r) && n(r, "openedAt") <= at)
    {
        let key = family(master, row)?;
        let entry = groups.entry(key).or_insert((0, 0));
        *entry = (*entry).max((n(row, "openedAt"), n(row, "id")));
    }
    for row in rows_mut(&mut projected, "mstShop")? {
        if let Some(shop) = selection_gate(row) {
            if deliverable(row, &available) && list(master, "mstShop").any(|r| r["id"] == shop) {
                row["closedAt"] = json!(i32::MAX);
                gates.push((n(row, "id"), shop));
            }
            continue;
        }
        if row["eventId"] != 0
            || !matches!(n(row, "shopType"), 2 | 3 | 4 | 5 | 6 | 8 | 11 | 13 | 15)
        {
            continue;
        }
        if matches!(n(row, "shopType"), 2 | 3)
            && n(row, "openedAt") <= at
            && !deliverable(row, &available)
        {
            row["closedAt"] = json!(n(row, "closedAt").min(at - 1));
            continue;
        }
        if hidden.contains(&n(row, "id")) {
            row["closedAt"] = json!(at - 1);
            continue;
        }
        if prism_supply(row) {
            if n(row, "openedAt") > at {
                continue;
            }
            if monthly(row) {
                let (start, end) = period(row, at)?;
                row["openedAt"] = json!(start);
                row["closedAt"] = json!(end - 1);
            } else if row["shopType"] != 13 {
                row["closedAt"] = json!(i32::MAX);
            }
            project_supply(row);
        } else if monthly(row) {
            if groups
                .get(&family(master, row)?)
                .is_some_and(|(_, id)| *id == n(row, "id"))
            {
                let (start, end) = period(row, at)?;
                row["openedAt"] = json!(start);
                row["closedAt"] = json!(end - 1);
            } else {
                row["closedAt"] = json!(n(row, "closedAt").min(at - 1));
            }
        } else if n(row, "openedAt") <= at
            && matches!(n(row, "shopType"), 2 | 3)
            && n(row, "limitNum") > 0
        {
            row["closedAt"] = json!(i32::MAX);
        }
    }

    for (id, shop) in gates {
        let releases = rows_mut(&mut projected, "mstShopRelease")?;
        if !releases
            .iter()
            .any(|r| r["shopId"] == id && r["condType"] == 35 && r["condValues"] == json!([shop]))
        {
            releases.push(json!({"shopId":id,"condType":35,"condValues":[shop],"condNum":1,"priority":0,"isClosedDisp":false,"closedMessage":"","closedItemName":""}));
        }
    }
    Ok(projected)
}

#[test]
fn two_coupon_generations_preserve_storage_and_remaining_balance() -> Result<()> {
    let master = json!({"mstShop":[{"id":7,"baseShopId":7,"eventId":0,"shopType":13,"openedAt":1,"closedAt":900,"prices":[1],"payType":2,"purchaseType":10,"limitNum":1,"setNum":5}],
        "mstShopReset":[{"shopId":7,"consumeItemId":42,"resetLimitNum":2}]});
    let mut tables = json!({"userGame":[{"userId":9,"qp":3,"svtStorageAdjust":0}],"userItem":[{"userId":9,"itemId":42,"num":3}],"userShop":[],"battle":[]});
    let mut counts = BTreeMap::new();
    let buy = serde_json::from_value(json!({"id":7,"num":1}))?;
    let coupon = serde_json::from_value(json!({"shopId":7,"resetItemId":42}))?;
    for i in 0..3 {
        purchase(&master, &mut tables, &mut counts, &buy, 10 + i)?;
        assert_eq!(tables["userGame"][0]["svtStorageAdjust"], 5 * (i + 1));
        assert!(purchase(&master, &mut tables, &mut counts, &buy, 10 + i).is_err());
        let result = reset(&master, &mut tables, &mut counts, &coupon, 10 + i);
        if i < 2 {
            result?;
        } else {
            assert!(result.is_err());
        }
    }
    assert_eq!(tables["userGame"][0]["qp"], 0);
    assert_eq!(tables["userItem"][0]["num"], 1);
    assert_eq!(tables["userShop"][0]["resetNum"], 2);
    Ok(())
}

#[test]
fn exchange_receipts_are_scoped_and_resume_at_coin_capacity() -> Result<()> {
    let offer = json!({"id":4000002,"baseShopId":4000001,"eventId":0,"shopType":7,"purchaseType":4,"payType":9,"itemIds":[17],"prices":[10],"setNum":1,"targetIds":[107]});
    let m = json!({"mstShop":[offer.clone(),offer],"mstSvtCoin":[{"svtId":107,"summonNum":90}]});
    let mut t = json!({"userGame":[{"userId":9}],"userShop":[{"userId":9,"shopId":4000001,"num":2}],"userSvtCoin":[{"userId":9,"svtId":107,"num":99900}]});
    let mut c = BTreeMap::new();
    restore_exchange_coins(&m, &mut t, &mut c, 1)?;
    assert_eq!(t["userSvtCoin"][0]["num"], 99900);
    c.insert("workshop:stock:v1:lifetime:4000001:0".into(), 2);
    restore_exchange_coins(&m, &mut t, &mut c, 2)?;
    assert_eq!(t["userSvtCoin"][0]["num"], 99990);
    t["userSvtCoin"][0]["num"] = json!(0);
    for _ in 0..2 {
        restore_exchange_coins(&m, &mut t, &mut c, 3)?;
    }
    assert_eq!(t["userSvtCoin"][0]["num"], 90);
    Ok(())
}

#[test]
fn free_selector_requires_clear_and_shares_one_permanent_choice() -> Result<()> {
    let mut m = json!({"mstConstant":[{"name":"MAX_PRESENT_BOX_NUM","value":10}],"mstShop":[],"mstShopGroup":[],"mstShopRelease":[],"mstSvtCoin":[{"svtId":107,"summonNum":90}]});
    for id in [7, 8] {
        rows_mut(&mut m,"mstShop")?.push(json!({"id":id,"baseShopId":id,"eventId":0,"shopType":12,"openedAt":1,"closedAt":900,"prices":[0],"itemIds":[0],"payType":13,"purchaseType":4,"limitNum":1,"setNum":1,"targetIds":[100+id],"defaultLimitCount":0,"defaultLv":1}));
        rows_mut(&mut m, "mstShopGroup")?.push(json!({"shopId":id,"groupId":91}));
        for (kind, value) in [(1, 1000011), (82, 91)] {
            rows_mut(&mut m, "mstShopRelease")?
                .push(json!({"shopId":id,"condType":kind,"condNum":1,"condValues":[value]}));
        }
    }
    let mut t = json!({"userGame":[{"userId":9,"stone":5}],"userSvtCoin":[],"userQuest":[],"userShop":[],"battle":[],"userPresentBox":[]});
    let mut c = BTreeMap::new();
    let buy = serde_json::from_value(json!({"id":7,"num":1}))?;
    let other = serde_json::from_value(json!({"id":8,"num":1}))?;
    assert!(purchase(&m, &mut t, &mut c, &buy, 10).is_err());
    t["userQuest"] = json!([{"questId":1000011,"clearNum":1,"expireAt":0,"status":0}]);
    assert!(purchase(&m, &mut t, &mut c, &buy, 900).is_err());
    let mut missing = m.clone();
    missing["mstShopGroup"] = json!([]);
    assert!(purchase(&missing, &mut t, &mut c, &buy, 10).is_err());
    purchase(&m, &mut t, &mut c, &buy, 10)?;
    assert_eq!(t["userGame"][0]["stone"], 5);
    assert_eq!(t["userSvtCoin"][0]["num"], 90);
    assert_eq!(t["userPresentBox"][0]["objectId"], 107);
    assert!(purchase(&m, &mut t, &mut c, &buy, 10).is_err());
    assert!(purchase(&m, &mut t, &mut BTreeMap::new(), &other, 10).is_err());
    t["userShop"] = json!([]);
    assert!(purchase(&m, &mut t, &mut c, &other, 10).is_err());
    assert_eq!(rows(&t, "userPresentBox")?.len(), 1);
    Ok(())
}
#[test]
fn archive_exchange_credits_present_and_shares_stock() -> Result<()> {
    let m = json!({"mstConstant":[{"name":"MAX_PRESENT_BOX_NUM","value":10}],"mstShop":[{"id":7,"baseShopId":5,"eventId":0,"shopType":16,"openedAt":1,"closedAt":900,"prices":[3],"itemIds":[18],"payType":10,"purchaseType":4,"limitNum":1,"setNum":1,"targetIds":[101],"defaultLimitCount":4,"defaultLv":80}]});
    let mut t = json!({"userGame":[{"userId":9,"rarePri":6}],"userItem":[{"itemId":18,"num":6}],"userShop":[],"battle":[],"userPresentBox":[]});
    let mut c = BTreeMap::new();
    let buy = serde_json::from_value(json!({"id":7,"num":1}))?;
    purchase(&m, &mut t, &mut c, &buy, 10)?;
    assert_eq!(t["userGame"][0]["rarePri"], 3);
    assert_eq!(t["userItem"][0]["num"], 3);
    assert_eq!(t["userShop"][0]["shopId"], 5);
    assert_eq!(t["userPresentBox"][0]["objectId"], 101);
    assert!(purchase(&m, &mut t, &mut c, &buy, 10).is_err());
    Ok(())
}
#[test]
fn event_exchange_requires_activation_and_uses_native_stock() -> Result<()> {
    let mut master = json!({"_history":[{"events":[80],"shopIds":[7],"tokens":[901]}],
        "mstShop":[{"id":7,"baseShopId":7,"eventId":80,"shopType":1,"openedAt":1,"closedAt":900,"prices":[50],"itemIds":[901],"payType":6,"purchaseType":1,"limitNum":1,"setNum":1,"targetIds":[6517]}],
        "mstItem":[{"id":6517,"type":2,"startedAt":1,"endedAt":900,"eventId":0,"maxNum":0,"isPresent":false}]});
    let mut tables = json!({"userGame":[{"userId":9}],"userItem":[{"userId":9,"itemId":901,"num":150}],"userShop":[],"battle":[]});
    let mut counts = BTreeMap::new();
    let buy = serde_json::from_value(json!({"id":7,"num":1}))?;
    assert!(purchase(&master, &mut tables, &mut counts, &buy, 10).is_err());
    historical::activate(&master["_history"][0], &mut counts)?;
    purchase(&master, &mut tables, &mut counts, &buy, 10)?;
    assert_eq!(tables["userItem"][0]["num"], 100);
    assert_eq!(tables["userItem"][1]["num"], 1);
    assert!(purchase(&master, &mut tables, &mut counts, &buy, 10).is_err());
    tables["userShop"] = json!([]);
    counts.retain(|key, _| key.starts_with("history:"));
    assert!(purchase(&master, &mut tables, &mut counts, &buy, 10).is_err());
    assert_eq!(tables["userItem"][0]["num"], 100);
    master["_history"][0]["shopIds"] = json!([]);
    assert!(offer(&master, 7, 10, &counts).is_err());
    Ok(())
}

#[test]
fn expired_shop_rewards_stay_closed_even_after_monthly_refresh() -> Result<()> {
    let m = json!({"mstShop":[
        {"id":1,"eventId":0,"shopType":2,"purchaseType":1,"limitNum":1,"targetIds":[9],"openedAt":1,"closedAt":20},
        {"id":2,"eventId":0,"shopType":3,"purchaseType":1,"limitNum":1,"targetIds":[9],"openedAt":1,"closedAt":20,"flag":4096},
        {"id":3,"eventId":0,"shopType":2,"purchaseType":1,"limitNum":1,"targetIds":[10],"openedAt":1,"closedAt":20}],
        "mstItem":[{"id":9,"startedAt":1,"endedAt":25},{"id":10,"startedAt":1,"endedAt":100}]});
    let projected = project_master(&m, 25)?;
    assert_eq!(projected["mstShop"][0]["closedAt"], 20);
    assert_eq!(projected["mstShop"][1]["closedAt"], 20);
    assert!(projected["mstShop"][2]["closedAt"].as_i64().unwrap() > 25);
    Ok(())
}

#[test]
fn interlude_exchange_requires_owned_opening_and_uses_normal_stock() -> Result<()> {
    let m = json!({"mstShop":[{"id":80292000,"baseShopId":80292000,"eventId":80292,"shopType":1,"purchaseType":1,"limitNum":1,"setNum":1,"targetIds":[94050909],"itemIds":[94050903],"payType":6,"prices":[15000],"openedAt":1,"closedAt":999}],
      "mstItem":[{"id":94050909,"eventId":0,"type":15,"startedAt":1,"endedAt":999,"isPresent":false}]});
    let mut t = json!({"userGame":[{"userId":9}],"userShop":[{"userId":8,"shopId":6000420,"num":1}],"userItem":[{"userId":9,"itemId":94050903,"num":30000}]});
    let mut c = BTreeMap::new();
    let f = serde_json::from_value(json!({"id":80292000,"num":1}))?;
    assert!(purchase(&m, &mut t, &mut c, &f, 2).is_err());
    t["userShop"][0]["userId"] = json!(9);
    purchase(&m, &mut t, &mut c, &f, 2)?;
    assert!(purchase(&m, &mut t, &mut c, &f, 2).is_err());
    assert_eq!(t["userItem"][0]["num"], 15000);
    assert_eq!(t["userItem"][1]["num"], 1);
    Ok(())
}
