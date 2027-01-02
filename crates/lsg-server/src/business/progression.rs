//! Master-driven ascension, active skills and grails; no level is granted by a cap change.
use super::training::{def, level, limit, list, n, project_growth, stats};
use super::*;
pub const ROUTES: &[&str] = &[
    "/card/combineLimit",
    "/card/combineSkill",
    "/card/combineExceed",
];
enum Growth {
    ActiveSkill,
    AscensionOrGrail,
}
fn target(master: &Value, tables: &Value, fields: &Fields, growth: Growth) -> Result<Value> {
    inventory::unique_inventory(tables)?;
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "baseUserSvtId")?;
    let row = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("progression target")?;
    let kind = n(def(master, &row["svtId"])?, "type")?;
    let status = n(row, "status")?;
    // The starter shares ordinary skill recipes, but ascension is story-driven.
    // Imported cards can carry the same signed status values accepted in battle.
    let starter = matches!(growth, Growth::ActiveSkill) && row["svtId"] == 800100 && kind == 2;
    ensure!(
        row["userId"] == tables["userGame"][0]["userId"]
            && (kind == 1 || starter)
            && (matches!(status, 0 | 1 | 16 | 17)
                || starter && matches!(status, -128 | -127 | -112 | -111)),
        "owned progression target required"
    );
    Ok(row.clone())
}
pub(super) fn spend(tables: &mut Value, recipe: &Value, at: i64) -> Result<()> {
    let qp = n(recipe, "qp")?;
    ensure!(
        qp >= 0 && n(&tables["userGame"][0], "qp")? >= qp,
        "progression QP shortage"
    );
    tables["userGame"][0]["qp"] = json!(n(&tables["userGame"][0], "qp")? - qp);
    tables["userGame"][0]["updatedAt"] = json!(at);
    let ids = recipe["itemIds"].as_array().context("recipe items")?;
    let nums = recipe["itemNums"].as_array().context("recipe quantities")?;
    ensure!(ids.len() == nums.len(), "recipe arrays differ");
    for (id, num) in ids.iter().zip(nums) {
        workshop::spend_item(
            tables,
            "userItem",
            "itemId",
            id.as_i64().context("recipe item")?,
            num.as_i64().filter(|v| *v > 0).context("recipe quantity")?,
            at,
        )?;
    }
    Ok(())
}
fn replace(tables: &mut Value, target: Value, at: i64) -> Result<()> {
    let row = rows_mut(tables, "userSvt")?
        .iter_mut()
        .find(|r| r["id"] == target["id"])
        .context("progression target")?;
    *row = target.clone();
    project_growth(tables, &target, at)
}
pub fn ascend(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    let mut target = target(master, tables, fields, Growth::AscensionOrGrail)?;
    let definition = def(master, &target["svtId"])?;
    let count = n(&target, "limitCount")?;
    ensure!(
        target["exceedCount"] == 0 && count < n(definition, "limitMax")?,
        "ascension completed or grailed"
    );
    let base = limit(master, &target)?;
    ensure!(
        n(&target, "lv")? == n(base, "lvMax")?
            && n(&target, "lv")?
                == level(
                    master,
                    n(definition, "expType")?,
                    n(&target, "exp")?,
                    n(base, "lvMax")?
                )?,
        "ascension requires current cap"
    );
    let (hp, atk) = stats(master, definition, base, &target)?;
    ensure!(
        target["hp"] == hp && target["atk"] == atk,
        "ascension stats mismatch"
    );
    let recipe = list(master, "mstCombineLimit")
        .find(|r| r["id"] == definition["combineLimitId"] && r["svtLimit"] == count)
        .context("ascension recipe")?;
    let collection = list(tables, "userSvtCollection")
        .find(|r| r["svtId"] == target["svtId"])
        .context("ascension collection")?;
    let maximum = n(collection, "maxLimitCount")?;
    ensure!(
        collection["userId"] == target["userId"]
            && maximum >= count
            && maximum <= n(definition, "limitMax")?,
        "ascension collection owner or limit"
    );
    ensure!(
        list(tables, "userSvt")
            .filter(|r| r["svtId"] == target["svtId"])
            .all(|r| r["limitCount"].as_i64().is_some_and(|c| c <= maximum)),
        "collection behind another instance"
    );
    target["limitCount"] = json!(count + 1);
    let new_limit = limit(master, &target)?;
    ensure!(
        n(new_limit, "lvMax")? > n(base, "lvMax")?
            && level(
                master,
                n(definition, "expType")?,
                n(&target, "exp")?,
                n(new_limit, "lvMax")?
            )? == n(&target, "lv")?,
        "ascension changes level without EXP"
    );
    let (hp, atk) = stats(master, definition, new_limit, &target)?;
    target["hp"] = json!(hp);
    target["atk"] = json!(atk);
    let gift = list(master, "mstCombineLimitGift")
        .find(|r| r["svtId"] == target["svtId"] && r["limitCount"] == count + 1)
        .or_else(|| {
            list(master, "mstCombineLimitGift").find(|r| {
                r["svtId"] == 0 && r["rarity"] == base["rarity"] && r["limitCount"] == count + 1
            })
        })
        .context("ascension gift definition")?;
    spend(tables, recipe, at)?;
    let collection = rows_mut(tables, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == target["svtId"])
        .context("ascension collection")?;
    collection["maxLimitCount"] = json!(maximum.max(count + 1));
    for (maximum, field) in [("maxLv", "lv"), ("maxHp", "hp"), ("maxAtk", "atk")] {
        collection[maximum] = json!(n(collection, maximum)?.max(n(&target, field)?));
    }
    collection["updatedAt"] = json!(at);
    let first = count + 1 > maximum;
    if first {
        for reward in list(master, "mstGift").filter(|r| r["id"] == gift["giftId"]) {
            ensure!(reward["type"] == 2, "ascension item gift required");
            present::item_credit(
                master,
                tables,
                n(reward, "objectId")?,
                n(reward, "num")?,
                at,
            )?;
        }
    }
    replace(tables, target, at)?;
    let mut gifts = json!({});
    if first {
        gifts[(count + 1).to_string()] = gift["giftId"].clone();
    }
    Ok(json!({"limitCountGiftIdDic":gifts,"getJoinSvts":[]}))
}
pub fn skill(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    let mut target = target(master, tables, fields, Growth::ActiveSkill)?;
    let definition = def(master, &target["svtId"])?;
    let slot = number(
        fields,
        if fields.contains_key("num") {
            "num"
        } else {
            "slot"
        },
    )?;
    let skill = number(fields, "skillId")?;
    ensure!((1..=3).contains(&slot), "active skill slot");
    let selected =
        super::support_projection::selected(master, "mstSvtSkill", &target, tables, at, slot)
            .context("active skill locked")?;
    ensure!(selected["skillId"] == skill, "wrong active skill");
    let field = format!("skillLv{slot}");
    let current = n(&target, &field)?;
    ensure!(
        (1..10).contains(&current)
            && list(master, "mstSkillLv").any(|r| r["skillId"] == skill && r["lv"] == current + 1),
        "skill capped or missing level"
    );
    let recipe = list(master, "mstCombineSkill")
        .find(|r| r["id"] == definition["combineSkillId"] && r["skillLv"] == current)
        .context("active skill recipe")?;
    spend(tables, recipe, at)?;
    target[&field] = json!(current + 1);
    let collection = rows_mut(tables, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == target["svtId"])
        .context("skill collection")?;
    ensure!(
        collection["userId"] == target["userId"],
        "skill collection owner"
    );
    if n(collection, &field)? < current + 1 {
        collection[&field] = json!(current + 1);
        collection["updatedAt"] = json!(at);
    }
    replace(tables, target, at)?;
    Ok(json!({}))
}
pub fn grail(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    let mut target = target(master, tables, fields, Growth::AscensionOrGrail)?;
    let definition = def(master, &target["svtId"])?;
    let base = limit(master, &target)?;
    ensure!(
        target["limitCount"] == definition["limitMax"],
        "grail requires final ascension"
    );
    let count = n(&target, "exceedCount")?;
    let old = list(master, "mstSvtExceed")
        .find(|r| r["rarity"] == base["rarity"] && r["exceedCount"] == count)
        .context("grail current recipe")?;
    let new = list(master, "mstSvtExceed")
        .find(|r| r["rarity"] == base["rarity"] && r["exceedCount"] == count + 1)
        .context("grail terminal cap")?;
    let old_cap = n(base, "lvMax")? + n(old, "addLvMax")?;
    let new_cap = n(base, "lvMax")? + n(new, "addLvMax")?;
    ensure!(
        old_cap < new_cap
            && new_cap <= 120
            && n(&target, "lv")? == old_cap
            && level(
                master,
                n(definition, "expType")?,
                n(&target, "exp")?,
                new_cap
            )? == old_cap,
        "grail requires current cap without changing level"
    );
    let (hp, atk) = stats(master, definition, base, &target)?;
    ensure!(
        target["hp"] == hp && target["atk"] == atk,
        "grail stats mismatch"
    );
    let collection = list(tables, "userSvtCollection")
        .find(|r| r["svtId"] == target["svtId"])
        .context("grail collection")?;
    ensure!(
        collection["userId"] == target["userId"]
            && n(collection, "maxLimitCount")? >= n(&target, "limitCount")?
            && n(collection, "maxLv")? >= n(&target, "lv")?
            && n(collection, "maxHp")? >= hp
            && n(collection, "maxAtk")? >= atk,
        "grail collection behind progression"
    );
    let mut ids = Vec::new();
    let mut nums = Vec::new();
    for consume in list(master, "mstCommonConsume").filter(|r| r["id"] == old["consumeId"]) {
        ensure!(consume["type"] == 1, "grail consume type");
        ids.push(consume["objectId"].clone());
        nums.push(consume["num"].clone());
    }
    ensure!(!ids.is_empty(), "grail consume missing");
    spend(
        tables,
        &json!({"qp":old["qp"],"itemIds":ids,"itemNums":nums}),
        at,
    )?;
    let coins = n(old, "objectNum")?;
    if coins > 0 {
        workshop::spend_item(
            tables,
            "userSvtCoin",
            "svtId",
            n(&target, "svtId")?,
            coins,
            at,
        )?;
    }
    target["exceedCount"] = json!(count + 1);
    replace(tables, target, at)?;
    Ok(json!({}))
}

// Only fixed servant recipes change. Do not discount QP, empty entries,
// craft essences, or player-selected training cards.
pub(super) const PRIVATE_RECIPES: &[&str] = &[
    "mstCombineLimit",
    "mstCombineSkill",
    "mstCombineAppendPassiveSkill",
    "mstCombineCostume",
    "mstEventCombineCostume",
];
pub(super) fn private_recipe(name: &str, table: &mut Value) -> Result<()> {
    // Coin unlocks and grail coin counts must use the original master.
    if !PRIVATE_RECIPES.contains(&name) {
        return Ok(());
    }
    for row in table.as_array_mut().context("recipe table")? {
        if let Some(nums) = row["itemNums"].as_array_mut() {
            for num in nums {
                if num.as_i64().is_some_and(|v| v > 0) {
                    *num = json!(1);
                }
            }
        }
    }
    Ok(())
}
#[test]
fn private_materials_preserve_qp_and_free_slots() -> Result<()> {
    let mut rows = json!([{"qp":200000,"itemNums":[0,5,12],"itemIds":[0,1,2]}]);
    private_recipe("mstCombineSkill", &mut rows)?;
    assert_eq!(
        rows,
        json!([{"qp":200000,"itemNums":[0,1,1],"itemIds":[0,1,2]}])
    );
    let mut coins = json!([{"objectNum":0},{"objectNum":30}]);
    private_recipe("mstSvtExceed", &mut coins)?;
    assert_eq!(coins, json!([{"objectNum":0},{"objectNum":30}]));
    let mut unlock = json!([{"itemNums":[120]}]);
    private_recipe("mstSvtAppendPassiveSkillUnlock", &mut unlock)?;
    assert_eq!(unlock, json!([{"itemNums":[120]}]));
    Ok(())
}
