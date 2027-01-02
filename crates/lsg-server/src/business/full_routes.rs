//! Source-bound native routes omitted by the historical literal inventory.
//! Proposals publish only after complete admission, through the caller's WAL commit.
use super::training::{def, exp_row, list, n, project_growth, stats};
use super::*;

pub const ROUTES: &[&str] = &[
    "/card/lockSync",
    "/card/statusSync",
    "/follow/assign",
    "/card/combineLimitSpecial",
    "/card/friendshipExceed",
    "/checkDateVersion/check",
    "/userformation/Setup",
    "/commandSpell/use",
];
pub fn nid(path: &str) -> Result<&'static str> {
    Ok(match path {
        "/card/voice" => "home",
        "/card/lockSync" => "card_locksync",
        "/card/statusSync" => "card_statussync",
        "/follow/assign" => "follow_assign",
        "/card/combineLimitSpecial" => "card_combine_limit_special",
        "/card/friendshipExceed" => "card_friendship_exceed",
        "/checkDateVersion/check" => "check_date_version",
        "/userformation/Setup" => "user_formation",
        "/commandSpell/use" => "command_spell_use",
        _ => bail!("unknown supplemental native route"),
    })
}
pub(super) fn exact(fields: &Fields, required: &[&str], optional: &[&str]) -> Result<()> {
    const TRANSPORT: &[&str] = &[
        "userId",
        "authKey",
        "authCode",
        "appVer",
        "dateVer",
        "lastAccessTime",
        "verCode",
        "dataVer",
        "idempotencyKey",
    ];
    ensure!(
        required.iter().all(|k| fields.contains_key(k))
            && fields.keys().all(|k| TRANSPORT.contains(&k.as_str())
                || required.contains(&k.as_str())
                || optional.contains(&k.as_str())),
        "exact native supplemental fields required"
    );
    Ok(())
}
fn flag(fields: &Fields, key: &str) -> Result<bool> {
    match fields.get(key) {
        None | Some(Value::Bool(false)) => Ok(false),
        Some(Value::Bool(true)) => Ok(true),
        Some(v) if v.as_i64() == Some(0) => Ok(false),
        Some(v) if v.as_i64() == Some(1) => Ok(true),
        _ => bail!("native Boolean selector required"),
    }
}
fn unique<'a>(tables: &'a Value, table: &str, key: &str, value: &Value) -> Result<&'a Value> {
    let mut found = list(tables, table).filter(|r| r[key] == *value);
    let result = found.next().context("native route reference missing")?;
    ensure!(found.next().is_none(), "native route reference ambiguous");
    Ok(result)
}
fn constant(master: &Value, key: &str) -> Result<i64> {
    n(unique(master, "mstConstant", "name", &json!(key))?, "value")
}
fn idle(tables: &Value, at: i64) -> Result<()> {
    ensure!(
        at > 0 && rows(tables, "userGame")?.len() == 1 && rows(tables, "battle")?.is_empty(),
        "idle native route account/time required"
    );
    Ok(())
}
fn ids(fields: &Fields, key: &str) -> Result<Vec<i64>> {
    let Some(value) = fields.get(key) else {
        return Ok(vec![]);
    };
    let values = value.as_array().context("native instance list required")?;
    ensure!(values.len() <= 16384, "native instance list bound");
    values
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|n| *n > 0)
                .context("native positive Int64 instance required")
        })
        .collect()
}
pub fn lock(
    master: &Value,
    tables: &mut Value,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    idle(tables, at)?;
    let (lock, unlock) = match path {
        "/card/lockSync" => {
            exact(
                fields,
                &[],
                &["lockUserSvtIds", "unlockUserSvtIds", "isStorage"],
            )?;
            ("lockUserSvtIds", "unlockUserSvtIds")
        }
        "/card/statusSync" => {
            exact(
                fields,
                &[],
                &[
                    "changeUserSvtIds",
                    "revokeUserSvtIds",
                    "isStorage",
                    "isLock",
                    "isChoice",
                ],
            )?;
            ensure!(
                flag(fields, "isLock")? && !flag(fields, "isChoice")?,
                "only explicit lock status changes supported"
            );
            ("changeUserSvtIds", "revokeUserSvtIds")
        }
        _ => bail!("native lock route required"),
    };
    let locking = ids(fields, lock)?;
    let unlocking = ids(fields, unlock)?;
    let selected: BTreeSet<_> = locking.iter().chain(&unlocking).copied().collect();
    ensure!(
        selected.len() == locking.len() + unlocking.len(),
        "duplicate or conflicting native lock instance"
    );
    inventory::unique_inventory(tables)?;
    let table = if flag(fields, "isStorage")? {
        "userSvtStorage"
    } else {
        "userSvt"
    };
    let scope = &tables["userGame"][0]["userId"];
    for id in &selected {
        let row = unique(tables, table, "id", &json!(id))?;
        ensure!(
            row["userId"] == *scope
                && matches!(n(row, "status")?, 0 | 1 | 16 | 17)
                && matches!(
                    n(def(master, &row["svtId"])?, "type")?,
                    1 | 2 | 3 | 6 | 7 | 12
                ),
            "owned ordinary lock target required"
        );
    }
    for row in rows_mut(tables, table)? {
        let id = n(row, "id")?;
        if selected.contains(&id) {
            let status = n(row, "status")?;
            row["status"] = json!(if locking.contains(&id) {
                status | 1
            } else {
                status & !1
            });
        }
    }
    Ok(json!({}))
}
/// Peer identity admission is performed against the Gateway slot registry before dispatch.
pub fn follow(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    exact(fields, &["followId"], &[])?;
    idle(tables, at)?;
    let target = number(fields, "followId")?;
    let scope = tables["userGame"][0]["userId"].clone();
    ensure!(
        target > 0 && json!(target) != scope,
        "invalid native follow target"
    );
    let rows = rows_mut(tables, "userFollow")?;
    ensure!(
        rows.iter().all(|r| r["userId"] == scope),
        "foreign native follow row"
    );
    let maximum = constant(master, "FOLLOW_NUM")?;
    ensure!(maximum > 0, "native follow maximum");
    if !rows.iter().any(|r| r["followId"] == target) {
        ensure!((rows.len() as i64) < maximum, "native follow capacity full");
        rows.push(json!({"userId":scope,"followId":target,"flag":0}));
    }
    Ok(json!({"status":"0","title":"","message":""}))
}
pub fn check_version(fields: &Fields, current: i64) -> Result<Value> {
    exact(fields, &[], &[])?;
    let stale = if let Some(version) = fields.get("dateVer") {
        let version = version
            .as_i64()
            .filter(|v| *v >= 0)
            .context("native nonnegative date version")?;
        version != current
    } else {
        false
    };
    let fail = if stale {
        json!({"action":"goto_title","csId":"offline-summon-catalog-refresh","title":crate::byo::alternate("Catalog changed"),"detail":crate::byo::alternate("Return to the title to refresh."),"errorType":0})
    } else {
        json!({})
    };
    Ok(
        json!({"response":[{"nid":"check_date_version","resCode":if stale {"99"} else {"00"},"success":{},"fail":fail}]}),
    )
}
#[test]
fn special_privilege_preserves_start_expiry_and_consumption() -> Result<()> {
    let m = json!({"mstConstant":[{"name":"COMBINE_LIMIT_SPECIAL_PRIVILEGE_ID","value":100}],"mstPrivilege":[{"id":100,"defaultNum":1,"validTime":90}]});
    let mut t = json!({"userGame":[{"userId":1,"createdAt":10}],"userPrivilege":[]});
    for at in [9, 100] {
        restore_special_privilege(&m, &mut t, at)?;
        assert!(rows(&t, "userPrivilege")?.is_empty());
    }
    restore_special_privilege(&m, &mut t, 99)?;
    assert_eq!(
        t["userPrivilege"],
        json!([{"userId":1,"privilegeId":100,"startedAt":10,"num":1}])
    );
    t["userPrivilege"][0]["num"] = json!(0);
    restore_special_privilege(&m, &mut t, 99)?;
    assert_eq!(rows(&t, "userPrivilege")?.len(), 1);
    assert_eq!(t["userPrivilege"][0]["num"], 0);
    Ok(())
}

fn privilege_active(rule: &Value, start: i64, at: i64) -> bool {
    start > 0
        && at >= start
        && rule["validTime"]
            .as_i64()
            .is_some_and(|duration| at - start < duration)
}

pub(super) fn restore_special_privilege(master: &Value, tables: &mut Value, at: i64) -> Result<()> {
    let Ok(id) = constant(master, "COMBINE_LIMIT_SPECIAL_PRIVILEGE_ID") else {
        return Ok(());
    };
    if id <= 0 || list(tables, "userPrivilege").any(|r| r["privilegeId"] == id) {
        return Ok(());
    }
    let Ok(rule) = unique(master, "mstPrivilege", "id", &json!(id)) else {
        return Ok(());
    };
    let game = &tables["userGame"][0];
    let start = game["createdAt"].as_i64().unwrap_or_default();
    let owner = game["userId"].clone();
    if rule["defaultNum"] == 1
        && owner.as_i64().is_some_and(|v| v > 0)
        && privilege_active(rule, start, at)
    {
        if tables.get("userPrivilege").is_none() {
            tables["userPrivilege"] = json!([]);
        }
        rows_mut(tables, "userPrivilege")?
            .push(json!({"userId":owner,"privilegeId":id,"startedAt":start,"num":1}));
    }
    Ok(())
}

pub fn special_ascension(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    exact(fields, &["baseUserSvtId"], &[])?;
    idle(tables, at)?;
    let instance = number(fields, "baseUserSvtId")?;
    ensure!(instance > 0, "positive native special ascension target");
    let privilege = constant(master, "COMBINE_LIMIT_SPECIAL_PRIVILEGE_ID")?;
    let scope = &tables["userGame"][0]["userId"];
    let eligibility = unique(tables, "userPrivilege", "privilegeId", &json!(privilege))?;
    let rule = unique(master, "mstPrivilege", "id", &json!(privilege))?;
    ensure!(
        privilege_active(rule, n(eligibility, "startedAt")?, at),
        "special privilege outside validity window"
    );
    ensure!(
        eligibility["userId"] == *scope && eligibility["num"] == 1,
        "existing unused special privilege required"
    );
    let mut target = unique(tables, "userSvt", "id", &json!(instance))?.clone();
    let definition = def(master, &target["svtId"])?;
    let limit_max = n(definition, "limitMax")?;
    ensure!(
        target["userId"] == *scope
            && matches!(n(&target, "status")?, 0 | 1 | 16 | 17)
            && target.get("status2").and_then(Value::as_i64).unwrap_or(0) == 0
            && definition["type"] == 1
            && (0..limit_max).contains(&n(&target, "limitCount")?)
            && target["exceedCount"] == 0,
        "ineligible native special ascension target"
    );
    let find_limit = |count| -> Result<&Value> {
        let matches: Vec<_> = list(master, "mstSvtLimit")
            .filter(|r| r["svtId"] == target["svtId"] && r["limitCount"] == count)
            .collect();
        ensure!(
            matches.len() == 1,
            "special ascension limit missing or ambiguous"
        );
        Ok(matches[0])
    };
    let final_limit = find_limit(limit_max)?;
    let level = n(find_limit(limit_max - 1)?, "lvMax")?;
    let exp = n(
        exp_row(master, n(definition, "expType")?, level - 1)?,
        "exp",
    )?;
    ensure!(
        level > 0
            && level <= n(final_limit, "lvMax")?
            && n(&target, "lv")? <= level
            && n(&target, "exp")? <= exp,
        "special ascension EXP curve/progression"
    );
    let collection = unique(tables, "userSvtCollection", "svtId", &target["svtId"])?;
    let maximum = n(collection, "maxLimitCount")?;
    ensure!(
        collection["userId"] == *scope && maximum >= n(&target, "limitCount")?,
        "special ascension collection ownership/progression"
    );
    let mut gifts = Vec::new();
    for count in maximum + 1..=limit_max {
        let mut selected: Vec<_> = list(master, "mstCombineLimitGift")
            .filter(|r| r["svtId"] == target["svtId"] && r["limitCount"] == count)
            .collect();
        if selected.is_empty() {
            selected = list(master, "mstCombineLimitGift")
                .filter(|r| {
                    r["svtId"] == 0
                        && r["rarity"] == final_limit["rarity"]
                        && r["limitCount"] == count
                })
                .collect();
        }
        ensure!(
            selected.len() == 1,
            "special ascension gift selection missing or ambiguous"
        );
        let entries: Vec<_> = list(master, "mstGift")
            .filter(|r| r["id"] == selected[0]["giftId"])
            .cloned()
            .collect();
        ensure!(!entries.is_empty(), "special ascension gift master");
        gifts.extend(entries);
    }
    target["limitCount"] = json!(limit_max);
    target["lv"] = json!(level);
    target["exp"] = json!(exp);
    let (hp, atk) = stats(master, definition, final_limit, &target)?;
    target["hp"] = json!(hp);
    target["atk"] = json!(atk);
    if target.get("updatedAt").is_some() {
        target["updatedAt"] = json!(at);
    }
    let mut proposal = tables.clone();
    *rows_mut(&mut proposal, "userSvt")?
        .iter_mut()
        .find(|r| r["id"] == instance)
        .context("special target")? = target.clone();
    let collection = rows_mut(&mut proposal, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == target["svtId"])
        .context("special collection")?;
    collection["maxLimitCount"] = json!(maximum.max(limit_max));
    for (maximum, field) in [("maxLv", "lv"), ("maxHp", "hp"), ("maxAtk", "atk")] {
        collection[maximum] = json!(n(collection, maximum)?.max(n(&target, field)?));
    }
    collection["updatedAt"] = json!(at);
    rows_mut(&mut proposal, "userPrivilege")?
        .iter_mut()
        .find(|r| r["privilegeId"] == privilege)
        .context("special privilege")?["num"] = json!(0);
    if !gifts.is_empty() {
        story_item_rewards::apply_to(master, &mut proposal, &gifts, at, false, false)?;
    }
    project_growth(&mut proposal, &target, at)?;
    *tables = proposal;
    Ok(json!({}))
}
pub fn bond_cap(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    exact(fields, &["baseUserSvtId"], &[])?;
    idle(tables, at)?;
    let instance = number(fields, "baseUserSvtId")?;
    ensure!(
        instance > 0
            && tables["userGame"][0]["syntheticTestAccount"] == true
            && constant(master, "DISABLE_FRIENDSHIP_EXCEED")? == 0,
        "independent enabled bond cap account required"
    );
    let scope = &tables["userGame"][0]["userId"];
    for (table, key) in [
        ("userSvt", "id"),
        ("userSvtCollection", "svtId"),
        ("userItem", "itemId"),
    ] {
        let mut seen = BTreeSet::new();
        for row in rows(tables, table)? {
            let id = n(row, key)?;
            ensure!(
                row["userId"] == *scope && id > 0 && seen.insert(id),
                "unique owned bond cap references required"
            );
        }
    }
    let target = unique(tables, "userSvt", "id", &json!(instance))?;
    let definition = def(master, &target["svtId"])?;
    let status = n(target, "status")?;
    let status2 = n(target, "status2")?;
    let retained = definition["id"] == 800100 && definition["type"] == 2 && json!({"lv":120,"exp":426541500,"limitCount":4,"exceedCount":17,"dispLimitCount":17,"transformVal":0,"status":-127,"status2":768}).as_object().context("retained heroine")?.iter().all(|(k,v)| target[k] == *v);
    ensure!(
        status & 2 == 0
            && (retained && status2 & 512 != 0
                || definition["type"] == 1 && matches!(status, 0 | 1 | 16 | 17) && status2 == 0),
        "ineligible bond cap servant state"
    );
    let collection = unique(tables, "userSvtCollection", "svtId", &target["svtId"])?;
    let exceed = n(collection, "friendshipExceedCount")?;
    let base = n(definition, "maxFriendshipRank")?;
    let cap = base + exceed;
    ensure!(
        (0..=100).contains(&exceed)
            && (1..=100).contains(&base)
            && cap < 15
            && collection["friendshipRank"] == cap,
        "reached supported current bond cap required"
    );
    let curve = |rank| -> Result<&Value> {
        let found: Vec<_> = list(master, "mstFriendship")
            .filter(|r| r["id"] == definition["friendshipId"] && r["rank"] == rank)
            .collect();
        ensure!(found.len() == 1, "bond cap curve missing or ambiguous");
        Ok(found[0])
    };
    let previous = n(curve(cap - 1)?, "friendship")?;
    let cost = curve(cap + 1)?;
    ensure!(
        previous >= 0
            && collection["friendship"] == previous
            && n(curve(cap)?, "friendship")? >= previous,
        "bond EXP/current cap disagreement"
    );
    let ids = cost["itemIds"].as_array().context("bond cost items")?;
    let nums = cost["itemNums"]
        .as_array()
        .context("bond cost quantities")?;
    let qp = n(cost, "qp")?;
    ensure!(
        qp > 0
            && !ids.is_empty()
            && ids.len() == nums.len()
            && ids.len() <= 16
            && ids
                .iter()
                .filter_map(Value::as_i64)
                .collect::<BTreeSet<_>>()
                .len()
                == ids.len(),
        "exact nonempty bond cap costs required"
    );
    let maximum = n(
        unique(master, "mstConstantLong", "name", &json!("MAX_QP"))?,
        "value",
    )?;
    ensure!(
        (qp..=maximum).contains(&n(&tables["userGame"][0], "qp")?),
        "insufficient or invalid bond cap QP"
    );
    let mut affected = vec![&tables["userGame"][0], collection];
    for (id, quantity) in ids.iter().zip(nums) {
        let id = id.as_i64().context("bond item integer")?;
        ensure!(
            [1000, 1001].contains(&id)
                && unique(master, "mstItem", "id", &json!(id))?["type"] == 11,
            "unreviewed bond cap cost item"
        );
        let quantity = quantity
            .as_i64()
            .filter(|n| *n > 0)
            .context("positive bond item quantity")?;
        let row = unique(tables, "userItem", "itemId", &json!(id))?;
        ensure!(n(row, "num")? >= quantity, "insufficient bond cap material");
        affected.push(row);
    }
    for row in affected {
        for key in ["createdAt", "updatedAt"] {
            ensure!(
                (0..=at).contains(&n(row, key)?),
                "bond cap time precedes owned state"
            );
        }
    }
    let sid = target["svtId"].clone();
    let mut proposal = tables.clone();
    progression::spend(&mut proposal, cost, at)?;
    let collection = rows_mut(&mut proposal, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == sid)
        .context("bond collection")?;
    collection["friendshipExceedCount"] = json!(exceed + 1);
    collection["updatedAt"] = json!(at);
    *tables = proposal;
    Ok(json!({}))
}

pub fn master_equipment(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    exact(fields, &["deckNo", "userEquipId"], &[])?;
    idle(tables, at)?;
    let deck_no = number(fields, "deckNo")?;
    let equip_id = number(fields, "userEquipId")?;
    ensure!(
        (1..=i32::MAX as i64).contains(&deck_no)
            && equip_id > 0
            && tables["userGame"][0]["syntheticTestAccount"] == true,
        "independent ordinary equipment request required"
    );
    let scope = &tables["userGame"][0]["userId"];
    for (table, key) in [("userDeck", "id"), ("userEquip", "id"), ("userSvt", "id")] {
        let mut seen = BTreeSet::new();
        for row in rows(tables, table)? {
            let id = n(row, key)?;
            ensure!(
                id > 0 && row["userId"] == *scope && seen.insert(id),
                "unique owned master equipment references"
            );
        }
    }
    let mut numbers = BTreeSet::new();
    for row in rows(tables, "userDeck")? {
        let number = n(row, "deckNo")?;
        ensure!(
            (1..=i32::MAX as i64).contains(&number) && numbers.insert(number),
            "unique ordinary deck numbers"
        );
    }
    let old = unique(tables, "userDeck", "deckNo", &json!(deck_no))?;
    let equip = unique(tables, "userEquip", "id", &json!(equip_id))?;
    ensure!(
        equip["equipId"].as_i64().is_some()
            && list(master, "mstEquip").any(|r| r["id"] == equip["equipId"])
            && old["deckInfo"]["userEquipId"] != equip_id,
        "owned different master equipment required"
    );
    let mut proposal = old.clone();
    proposal["deckInfo"]["userEquipId"] = json!(equip_id);
    ensure!(
        account::validate_deck(master, tables, &proposal)? == proposal,
        "master equipment normalization changes unrelated data"
    );
    let transition = json!({"deck_id":old["id"],"deck_no":old["deckNo"],"before_user_equip_id":old["deckInfo"]["userEquipId"],"user_equip_id":equip_id,"owned_equipment_sha256":digest(&lsg_crypto_codec::json_encode(equip)?),"updated_deck_sha256":digest(&lsg_crypto_codec::json_encode(&proposal)?)});
    let policy = json!({"format":"a690-owned-ordinary-deck-equipment-policy-v1","account_id":scope,"master_sha256":"b21bcca549ccfbdf4b7e751df2ebcd82d5ae533d5768979c0b0f6bad78fe77a2","label":crate::byo::label("Local rules"),"model_sources":{"stage663-20261117/method-23244.asm":"239fda121b162cd097095244d4c22ce126b8e3ad96ad860550293d5cc9072f60","stage652-20261116/method-28671.asm":"6bb24d79748bdabb22933720fe0dd66bde013fc6fc1c5a6210a6669f238904e8","stage690-20261118/deployment-field-layouts.json":"aafd1cec552afb21b7d9a79c3ea062d5e8731cc58f4a54561f16653b988178a4"},"target":"unique-owned-positive-userDeck.deckNo","changed":"userDeck.deckInfo.userEquipId-only","native_route_enabled":false,"global_or_event_deck_supported":false});
    let success = json!({"format":"shared-master-equipment-result-v1","account_id":scope,"operation_at":at,"label":crate::byo::label("Local rules"),"policy_sha256":digest(&lsg_crypto_codec::json_encode(&policy)?),"transition":transition,"native_client_verified":false});
    let deck_id = old["id"].clone();
    *rows_mut(tables, "userDeck")?
        .iter_mut()
        .find(|r| r["id"] == deck_id)
        .context("master equipment deck")? = proposal;
    Ok(success)
}

pub fn refuse_command_recovery(master: &Value, fields: &Fields) -> Result<Value> {
    exact(fields, &["commandSpellId"], &[])?;
    let id = number(fields, "commandSpellId")?;
    ensure!(
        (1..=i32::MAX as i64).contains(&id)
            && list(master, "mstCommandSpell")
                .any(|r| r["id"] == id && matches!(r["type"].as_i64(), Some(3 | 4)))
            && list(master, "mstRecover").any(|r| r["recoverType"] == 1),
        "saved generic command-spell AP recovery definition required"
    );
    bail!("Generic command-spell AP recovery requires an explicit additional adapter")
}

/// Streaming source-oracle comparison; the exporter serializes only needed master tables.
pub fn verify_vectors(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let start = std::time::Instant::now();
    let mut master = Value::Null;
    let mut cases = Vec::new();
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let row: Value = serde_json::from_str(&line?)?;
        if row["kind"] == "master" {
            ensure!(master.is_null(), "single sparse route master required");
            master = row["master"].clone();
            continue;
        }
        ensure!(!master.is_null(), "route master must precede cases");
        if row["kind"] == "html" {
            let pool: summon_rules::Pool = serde_json::from_value(row["pool"].clone())?;
            let body = summon_detail::render(
                &master,
                &pool,
                row["per_draw"].as_i64().context("detail vector Mana")?,
                row["title"].as_str().context("detail vector title")?,
                row["a1"] == true,
                economy_rules::Economy::Canonical,
            )?;
            ensure!(
                json!(body) == row["expected"],
                "{} HTML bytes differ",
                row["label"]
            );
        } else if row["kind"] == "ort" {
            let mut tables = row["before"].clone();
            let result = ort_reset::reset(
                &master,
                &mut tables,
                row["fields"].as_object().context("ORT vector fields")?,
                &row["stage"],
                &row["model"],
                row["at"].as_i64().context("ORT vector time")?,
            );
            if row["rejected"] == true {
                ensure!(result.is_err(), "{} ORT reset must reject", row["label"]);
            } else {
                ensure!(
                    result? == row["success"] && tables == row["expected"],
                    "{} ORT reset differs",
                    row["label"]
                );
            }
        } else if row["kind"] == "present_rows" {
            let mut result = vec![];
            let outcome = present_history::append(
                &mut result,
                row["scope"].as_i64().context("history vector scope")?,
                row["revision"]
                    .as_i64()
                    .context("history vector revision")?,
                row["at"].as_i64().context("history vector time")?,
                row["claims"].as_array().context("history vector claims")?,
            );
            if row["rejected"] == true {
                ensure!(
                    outcome.is_err(),
                    "{} present history must reject",
                    row["label"]
                );
            } else {
                outcome?;
                ensure!(
                    json!(result) == row["expected"],
                    "{} present history rows differ",
                    row["label"]
                );
            }
        } else if row["kind"] == "packet" {
            let actual = check_version(
                row["fields"].as_object().context("version vector fields")?,
                row["current"].as_i64().context("version vector current")?,
            )?;
            ensure!(actual == row["expected"], "{} packet differs", row["label"]);
        } else {
            let path = row["path"].as_str().context("route vector path")?;
            let fields = row["fields"].as_object().context("route vector fields")?;
            let at = row["at"].as_i64().context("route vector time")?;
            let mut tables = row["before"].clone();
            let outcome = match path {
                "/card/lockSync" | "/card/statusSync" => {
                    lock(&master, &mut tables, path, fields, at)
                }
                "/follow/assign" => follow(&master, &mut tables, fields, at),
                "/commandSpell/use" => refuse_command_recovery(&master, fields),
                "/card/combineLimitSpecial" => special_ascension(&master, &mut tables, fields, at),
                "/card/friendshipExceed" => bond_cap(&master, &mut tables, fields, at),
                "/userformation/Setup" => master_equipment(&master, &mut tables, fields, at),
                "/friend/offer" | "/friend/accept" | "/friend/remove" => {
                    native_friends::friendship(
                        &tables,
                        number(fields, "targetUserId")?,
                        path.ends_with("/remove"),
                        at,
                    )
                    .map(|after| {
                        tables["tblFriend"] = after;
                        if path.ends_with("/offer") {
                            json!({"status":"0","title":"","message":""})
                        } else {
                            json!({})
                        }
                    })
                }
                _ => bail!("unknown supplemental route vector"),
            };
            if row["rejected"] == true {
                ensure!(outcome.is_err(), "{} {} must reject", path, row["label"]);
            } else {
                let success = outcome.with_context(|| format!("{} {}", path, row["label"]))?;
                ensure!(
                    success == row["success"],
                    "{} {} response differs: {}",
                    path,
                    row["label"],
                    first_difference(&success, &row["success"], "$").unwrap_or_default()
                );
                ensure!(
                    tables == row["expected"],
                    "{} {} state differs: {}",
                    path,
                    row["label"],
                    first_difference(&tables, &row["expected"], "$").unwrap_or_default()
                );
            }
        }
        cases.push(json!({"path":row["path"],"label":row["label"],"slot":row["slot"],"passed":true,"rejected":row["rejected"] == true}));
    }
    Ok(json!({"passed":true,"cases":cases,"seconds":start.elapsed().as_secs_f64()}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fields(value: Value) -> Fields {
        value.as_object().unwrap().clone()
    }
    fn inventory() -> Value {
        json!({"battle":[],"userGame":[{"userId":1}],"userSvt":[{"id":10,"svtId":100,"userId":1,"status":16,"updatedAt":3}],"userSvtStorage":[],"userFollow":[]})
    }
    fn master() -> Value {
        json!({"mstSvt":[{"id":100,"type":1}],"mstConstant":[{"name":"FOLLOW_NUM","value":1}]})
    }
    #[test]
    fn lock_validates_complete_batch_before_mutation_and_preserves_non_lock_bits() {
        let mut tables = inventory();
        let before = tables.clone();
        assert!(
            lock(
                &master(),
                &mut tables,
                "/card/lockSync",
                &fields(json!({"lockUserSvtIds":[10,99]})),
                20
            )
            .is_err()
        );
        assert_eq!(tables, before);
        lock(
            &master(),
            &mut tables,
            "/card/lockSync",
            &fields(json!({"lockUserSvtIds":[10]})),
            20,
        )
        .unwrap();
        assert_eq!(tables["userSvt"][0]["status"], 17);
        assert_eq!(tables["userSvt"][0]["updatedAt"], 3);
        lock(
            &master(),
            &mut tables,
            "/card/statusSync",
            &fields(json!({"revokeUserSvtIds":[10],"isLock":true})),
            20,
        )
        .unwrap();
        assert_eq!(tables, before);
    }
    #[test]
    fn lock_rejects_conflicts_foreign_rows_and_choice_requests() {
        for request in [
            json!({"lockUserSvtIds":[10,10]}),
            json!({"lockUserSvtIds":[10],"unlockUserSvtIds":[10]}),
            json!({"isStorage":2}),
            json!({"unexpected":true}),
        ] {
            let mut tables = inventory();
            let before = tables.clone();
            assert!(
                lock(
                    &master(),
                    &mut tables,
                    "/card/lockSync",
                    &fields(request),
                    20
                )
                .is_err()
            );
            assert_eq!(tables, before);
        }
        let mut tables = inventory();
        assert!(
            lock(
                &master(),
                &mut tables,
                "/card/statusSync",
                &fields(json!({"isChoice":true,"isLock":true})),
                20
            )
            .is_err()
        );
        tables["userSvt"][0]["userId"] = json!(2);
        assert!(
            lock(
                &master(),
                &mut tables,
                "/card/lockSync",
                &fields(json!({"lockUserSvtIds":[10]})),
                20
            )
            .is_err()
        );
    }
    #[test]
    fn follow_is_unilateral_idempotent_and_capacity_bound() {
        let mut tables = inventory();
        follow(&master(), &mut tables, &fields(json!({"followId":2})), 20).unwrap();
        follow(&master(), &mut tables, &fields(json!({"followId":2})), 20).unwrap();
        assert_eq!(
            tables["userFollow"],
            json!([{"userId":1,"followId":2,"flag":0}])
        );
        let before = tables.clone();
        assert!(follow(&master(), &mut tables, &fields(json!({"followId":3})), 20).is_err());
        assert_eq!(tables, before);
    }
    #[test]
    fn version_refresh_preserves_source_no_cache_contract() {
        assert_eq!(
            check_version(&fields(json!({"dateVer":2})), 2).unwrap(),
            json!({"response":[{"nid":"check_date_version","resCode":"00","success":{},"fail":{}}]})
        );
        let stale = check_version(&fields(json!({"dateVer":1})), 2).unwrap();
        assert_eq!(stale["response"][0]["resCode"], "99");
        assert_eq!(stale["response"][0]["fail"]["action"], "goto_title");
        assert!(stale.get("cache").is_none());
        assert!(check_version(&fields(json!({"dateVer":true})), 2).is_err());
    }
}
