//! Source ItemRewardPlanner for direct story gifts; callers publish the proposal atomically.
use super::*;

fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("story item integer {k}"))
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(x) => *x,
        Value::Number(x) => x.as_f64() != Some(0.0),
        Value::String(x) => !x.is_empty(),
        Value::Array(x) => !x.is_empty(),
        Value::Object(x) => !x.is_empty(),
    }
}

/// The server derives the reward from the quest, never from a client amount.
/// Only existing stone gifts on ordinary main and Free clears change.
#[derive(Clone, Copy)]
pub struct ClearRule {
    free: bool,
    fixed: Option<i64>,
}
impl From<bool> for ClearRule {
    fn from(free: bool) -> Self {
        Self { free, fixed: None }
    }
}
impl ClearRule {
    pub(super) fn for_quest(master: &Value, q: i64, private: bool, free: bool) -> Result<Self> {
        let mut rule = Self::from(free);
        if private
            && quest_war::war(master, q)?.is_some_and(
                |w| matches!(w,100..=108|201..=204|300..=311|400..=407|500|501|503|9128|9135),
            )
            && let Some(quest) = rows(master, "mstQuest")?.iter().find(|v| v["id"] == q)
        {
            rule.fixed = match n(quest, "type")? {
                1 => Some(30),
                2 => Some(60),
                _ => None,
            };
        }
        Ok(rule)
    }
    pub(super) fn scale(self, gift: &mut Value) -> Result<()> {
        let amount = n(gift, "num")?;
        let quantity = match (gift["type"].as_i64(), gift["objectId"].as_i64()) {
            (Some(2), Some(2)) => match self.fixed {
                Some(value) => {
                    ensure!(amount > 0, "positive source stone amount");
                    value
                }
                None => amount
                    .checked_mul(if self.free { 30 } else { 10 })
                    .context("stone gift overflow")?,
            },
            (Some(2), Some(4001)) => amount.checked_mul(5).context("ticket gift overflow")?,
            _ => amount,
        };
        gift["num"] = json!(quantity);
        Ok(())
    }
}

/// Validate against a sparse proposal and publish only the two writable tables.
/// Failure leaves the caller's entire proposal unchanged.
pub(super) fn apply_to(
    master: &Value,
    tables: &mut Value,
    gifts: &[Value],
    at: i64,
    boosted: bool,
    free_thirty: impl Into<ClearRule>,
) -> Result<(Value, Value)> {
    let mut input = json!({"userGame":tables["userGame"]});
    if let Some(items) = tables.get("userItem") {
        input["userItem"] = items.clone();
    }
    let (mut after, updated, infos) = apply(master, &input, gifts, at, boosted, free_thirty)?;
    let proposal = after
        .as_object_mut()
        .context("sparse story item proposal")?;
    let game = proposal.remove("userGame").context("story item userGame")?;
    let items = proposal.remove("userItem").context("story item userItem")?;
    let target = tables.as_object_mut().context("story item account")?;
    target.insert("userGame".into(), game);
    target.insert("userItem".into(), items);
    Ok((updated, infos))
}
pub fn apply(
    master: &Value,
    tables: &Value,
    gifts: &[Value],
    at: i64,
    boosted: bool,
    free_thirty: impl Into<ClearRule>,
) -> Result<(Value, Value, Value)> {
    apply_policy(
        master,
        tables,
        gifts,
        at,
        boosted,
        free_thirty,
        std::env::var("LSG_FIRST_CLEAR_ITEMS").as_deref() == Ok("1"),
    )
}
fn apply_policy(
    master: &Value,
    tables: &Value,
    gifts: &[Value],
    at: i64,
    boosted: bool,
    free_thirty: impl Into<ClearRule>,
    inventory_enabled: bool,
) -> Result<(Value, Value, Value)> {
    let rule = free_thirty.into();
    let free_thirty = rule.free;
    ensure!(
        rule.fixed.is_none() || boosted,
        "private clear requires boosted economy"
    );
    ensure!(at > 0 && gifts.len() <= 1000, "story reward timestamp/list");
    ensure!(
        !free_thirty || boosted,
        "Free 30 rule requires boosted economy"
    );
    let constants: BTreeMap<_, _> = ["mstConstant", "mstConstantLong"]
        .into_iter()
        .flat_map(|key| master[key].as_array().into_iter().flatten())
        .filter_map(|r| Some((r["name"].as_str()?, r["value"].as_i64()?)))
        .collect();
    let qp_id = *constants.get("ITEM_ID_QP").context("QP item constant")?;
    let max_qp = *constants.get("MAX_QP").context("QP capacity")?;
    let max_stone = *constants.get("MAX_STONE").context("stone capacity")?;
    ensure!(max_qp > 0, "positive preserved QP limit");
    let mut free_gifts = BTreeSet::new();
    if free_thirty {
        let quests: BTreeSet<_> = rows(master, "mstQuest")?
            .iter()
            .filter(|r| r["type"] == 2)
            .map(|r| n(r, "id"))
            .collect::<Result<_>>()?;
        for r in rows(master, "mstQuest")?
            .iter()
            .filter(|r| quests.contains(&r["id"].as_i64().unwrap_or(0)))
        {
            free_gifts.insert(n(r, "giftId")?);
        }
        for r in rows(master, "mstQuestPhase")?
            .iter()
            .filter(|r| quests.contains(&r["questId"].as_i64().unwrap_or(0)))
        {
            free_gifts.insert(n(r, "giftId")?);
        }
        free_gifts.remove(&0);
    }
    let mut after = tables.clone();
    ensure!(
        rows(&after, "userGame")?.len() == 1,
        "unambiguous story reward account"
    );
    if after.get("userItem").is_none() {
        after["userItem"] = json!([]);
    }
    let mut ids = BTreeSet::new();
    for r in rows(&after, "userItem")? {
        ensure!(ids.insert(n(r, "itemId")?), "duplicate inventory item");
    }
    ensure!(
        (0..=max_qp).contains(&n(&after["userGame"][0], "qp")?),
        "saved QP balance"
    );
    let mut changed = Vec::new();
    let mut infos = Vec::new();
    let mut game_changed = false;
    for gift in gifts {
        for key in ["id", "type", "objectId", "num", "lv", "limitCount"] {
            n(gift, key)?;
        }
        let mut matched = false;
        for raw in &pack::group(master, "mstGift", n(gift, "id")?)? {
            if rule.fixed.is_some() && raw["type"] == 2 && raw["objectId"] == 2 {
                let mut expected = raw.clone();
                rule.scale(&mut expected)?;
                if expected == *gift {
                    matched = true;
                    break;
                }
                continue;
            }
            if raw == gift {
                matched = true;
                break;
            }
            let rates: &[i64] = if boosted && raw["type"] == 2 && raw["objectId"] == 2 {
                if free_thirty && free_gifts.contains(&n(raw, "id")?) {
                    &[10, 30]
                } else {
                    &[10]
                }
            } else if boosted && raw["type"] == 2 && raw["objectId"] == 4001 {
                &[5]
            } else {
                &[]
            };
            for rate in rates {
                let mut scaled = raw.clone();
                scaled["num"] = json!(
                    n(raw, "num")?
                        .checked_mul(*rate)
                        .context("story gift scale overflow")?
                );
                if scaled == *gift {
                    matched = true;
                    break;
                }
            }
            if matched {
                break;
            }
        }
        ensure!(
            matched,
            "story gift must exactly match permitted master row"
        );
        ensure!(
            ["args", "isAdd", "eventGroupId", "fromType"]
                .iter()
                .all(|k| !truth(&gift[*k])),
            "special gift modifiers"
        );
        let requested = n(gift, "num")?;
        ensure!(
            gift["type"] == 2 && requested > 0,
            "positive item gifts only"
        );
        let item = rows(master, "mstItem")?
            .iter()
            .rev()
            .find(|r| r["id"] == gift["objectId"])
            .context("story reward item")?;
        let id = n(item, "id")?;
        let mut granted = requested;
        if id == qp_id {
            let game = &mut after["userGame"][0];
            let qp = n(game, "qp")?;
            granted = requested.min(max_qp - qp);
            game["qp"] = json!(qp + granted);
            if granted > 0 {
                game["updatedAt"] = json!(at);
                game_changed = true;
            }
        } else if id == 2 {
            ensure!(
                item["type"] == 2
                    && !truth(&item["eventId"])
                    && !truth(&item["script"])
                    && !truth(&item["isPresent"]),
                "ordinary free-stone definition"
            );
            let game = &mut after["userGame"][0];
            let total = n(game, "stone")?;
            let free = n(game, "freeStone")?;
            let paid = n(game, "chargeStone")?;
            ensure!(
                [total, free, paid]
                    .into_iter()
                    .all(|v| (0..=max_stone).contains(&v))
                    && free.checked_add(paid) == Some(total),
                "stone balances differ"
            );
            let next = total
                .checked_add(requested)
                .context("stone addition overflow")?;
            ensure!(next <= max_stone, "stone capacity overflow");
            game["stone"] = json!(next);
            game["freeStone"] = json!(free.checked_add(requested).context("free stone overflow")?);
            game["updatedAt"] = json!(at);
            game_changed = true;
        } else {
            let kind = n(item, "type")?;
            // Only master-bound inventory rows, never convert an expired
            // consumable to a different item or extend its usage period.
            let inventory = boosted
                && inventory_enabled
                && item["eventGroupId"] == 0
                && match (id, kind) {
                    (3, 5) => item["value"] == 0 && !truth(&item["script"]),
                    (100, 3) => item["value"] == 1000 && !truth(&item["script"]),
                    (200..=203, 15) => {
                        item["value"] == 0 && item["script"] == json!({"effectId":1})
                    }
                    (49, 34) => {
                        item["maxNum"] == 9
                            && item["script"] == json!({"questUseItemPriority":80,"maxNum":9})
                    }
                    (_, 30) => {
                        item["imageId"] == 94065901 && item["value"] == 0 && !truth(&item["script"])
                    }
                    _ => false,
                };
            let extra = [(16, 20), (46, 31), (103, 32)].contains(&(id, kind));
            let ticket = id == 4001 && kind == 9;
            let presentation = match id {
                51 | 53 | 6999 => item["script"] == json!({"effectId":1}),
                1000 => item["script"] == json!({"effectId":1,"itemGetEffectId":4}),
                _ => false,
            } && kind == 11
                && item["value"] == 0
                && !truth(&item["eventGroupId"]);
            // Grail Front drops and Wings of Tears reset refunds.
            // The exact source gift and quantity were checked above.
            let historical_item = item["value"] == 0
                && match (n(gift, "id")?, id, kind) {
                    (94086912 | 94087009, 7998, 12) => item["script"] == json!({"effectId":1}),
                    (94087001..=94087008, 94086901..=94086903, 15)
                    | (94144750..=94144752, 94144704, 15) => item["script"] == json!({}),
                    _ => false,
                };
            let support = !truth(&item["eventGroupId"])
                && (historical_item
                    || (kind == 12
                        && item["value"] == 0
                        && (((7001..=7007).contains(&id) || (7101..=7107).contains(&id))
                            && !truth(&item["script"])
                            || id == 7999 && item["script"] == json!({"effectId":2})))
                    || id == 80010001
                        && kind == 29
                        && item["value"] == 800100
                        && item["script"]
                            == json!({"overwriteImageIdInfo":["40142601/800102","40061901/800101"]}));
            ensure!(
                ([11, 29].contains(&kind) || extra || ticket || support || inventory)
                    && item["eventId"] == 0
                    && (!truth(&item["script"]) || support || presentation || inventory)
                    && !truth(&item["isPresent"]),
                "unsupported currency/event/present reward"
            );
            if kind == 29 {
                ensure!(
                    rows(master, "mstSvt")?
                        .iter()
                        .any(|r| r["id"] == item["value"]),
                    "servant coin target missing"
                );
            }
            let uid = after["userGame"][0]["userId"].clone();
            let owned = rows(&after, "userItem")?
                .iter()
                .position(|r| r["itemId"] == id);
            let mut row = owned.map(|i| after["userItem"][i].clone()).unwrap_or_else(
                || json!({"userId":uid,"itemId":id,"num":0,"createdAt":at,"updatedAt":at}),
            );
            let balance = n(&row, "num")?;
            ensure!(
                balance >= 0 && row["userId"] == uid,
                "reward item owner or balance"
            );
            let mut limit = n(item, "maxNum")?;
            ensure!(limit >= 0, "item capacity");
            if support {
                limit = if limit == 0 {
                    i32::MAX as i64
                } else {
                    limit.min(i32::MAX as i64)
                };
            }
            let next = balance
                .checked_add(requested)
                .context("item addition overflow")?;
            ensure!(
                limit == 0 || next <= limit,
                "item overflow requires present delivery"
            );
            row["num"] = json!(next);
            row["updatedAt"] = json!(at);
            if let Some(i) = owned {
                after["userItem"][i] = row;
            } else {
                rows_mut(&mut after, "userItem")?.push(row);
            }
            if inventory && id == 3 {
                account::wallet_projection(&mut after)?;
                after["userGame"][0]["updatedAt"] = json!(at);
                game_changed = true;
            }
            if !changed.contains(&id) {
                changed.push(id);
            }
        }
        infos.push(json!({"mstGiftId":gift["id"],"type":2,"objectId":id,"num":granted,"originalNum":requested}));
    }
    let mut updated = json!({});
    if !changed.is_empty() {
        updated["userItem"] = json!(
            changed
                .iter()
                .map(|id| rows(&after, "userItem")
                    .expect("validated item table")
                    .iter()
                    .find(|r| r["itemId"] == *id)
                    .expect("credited item")
                    .clone())
                .collect::<Vec<_>>()
        );
    }
    if game_changed {
        updated["userGame"] = after["userGame"].clone();
    }
    Ok((after, updated, json!(infos)))
}

pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("story item header")??)?;
    let mut cases = 0;
    let mut rejected = 0;
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        let mut tables = header["slots"][n(&case, "slot")? as usize].clone();
        for (k, v) in case["overrides"]
            .as_object()
            .context("story item overrides")?
        {
            tables[k] = v.clone();
        }
        let mut after = tables.clone();
        let result = apply_to(
            &header["master"],
            &mut after,
            rows(&case, "gifts")?,
            n(&case, "at")?,
            case["boosted"] == true,
            case["free_thirty"] == true,
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected story item rejection {cases}");
            ensure!(
                after == tables,
                "rejected sparse story item mutated account {cases}"
            );
            rejected += 1;
        } else {
            let (updated, infos) = result.with_context(|| format!("story item case {cases}"))?;
            let changed: Map<_, _> = after
                .as_object()
                .context("story item proposal")?
                .iter()
                .filter(|(k, v)| tables.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let actual = json!({"changed":changed,"updated":updated,"infos":infos});
            ensure!(
                actual == case["expected"],
                "story item mismatch {cases}: {}",
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        cases += 1;
    }
    ensure!(
        cases > 0 && rejected > 0,
        "positive and negative story item vectors required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"sparse_atomic_credit_verified":true,"quest_lifecycle_verified":false}),
    )
}

#[test]
fn first_clear_inventory_is_opt_in_and_atomic() -> Result<()> {
    let gifts = vec![
        json!({"id":7,"type":2,"objectId":3,"num":4,"lv":1,"limitCount":0}),
        json!({"id":7,"type":2,"objectId":49,"num":1,"lv":1,"limitCount":0}),
    ];
    let master = json!({"mstConstant":[{"name":"ITEM_ID_QP","value":1},{"name":"MAX_QP","value":100},{"name":"MAX_STONE","value":50}],"mstGift":gifts,
 "mstItem":[{"id":3,"type":5,"value":0,"eventGroupId":0,"eventId":0,"maxNum":0,"script":{}},
 {"id":49,"type":34,"eventGroupId":0,"eventId":0,"maxNum":9,"script":{"maxNum":9,"questUseItemPriority":80}}]});
    let initial =
        json!({"userGame":[{"userId":1,"qp":1}],"userItem":[{"userId":1,"itemId":49,"num":8}]});
    for (boosted, enabled) in [(false, true), (true, false)] {
        assert!(apply_policy(&master, &initial, &gifts, 1, boosted, false, enabled).is_err());
    }
    let (paid, _, _) = apply_policy(&master, &initial, &gifts, 1, true, false, true)?;
    assert_eq!(paid["userGame"][0]["mana"], 4);
    assert_eq!(paid["userItem"][0]["num"], 9);
    let mut full = paid.clone();
    assert!(apply_to(&master, &mut full, &gifts, 2, true, false).is_err());
    assert_eq!(full, paid);
    assert!(apply_policy(&master, &paid, &gifts, 2, true, false, true).is_err());
    let mut forged = gifts.clone();
    forged[0]["num"] = json!(99);
    assert!(apply_policy(&master, &initial, &forged, 1, true, false, true).is_err());
    Ok(())
}

#[test]
fn history_inventory_requires_the_source_gift_and_item() -> Result<()> {
    let initial = json!({"userGame":[{"userId":1,"qp":1}],"userItem":[]});
    for (source, id, kind, script) in [
        (94086912, 7998, 12, json!({"effectId":1})),
        (94087001, 94086901, 15, json!({})),
        (94144750, 94144704, 15, json!({})),
    ] {
        let gift = json!({"id":source,"type":2,"objectId":id,"num":3,"lv":1,"limitCount":0});
        let mut master = json!({"mstConstant":[{"name":"ITEM_ID_QP","value":1},{"name":"MAX_QP","value":100},{"name":"MAX_STONE","value":50}],
            "mstGift":[gift],"mstItem":[{"id":id,"type":kind,"value":0,"eventGroupId":0,"eventId":0,"maxNum":0,"script":script}]});
        let (paid, _, _) = apply(
            &master,
            &initial,
            std::slice::from_ref(&gift),
            1,
            true,
            false,
        )?;
        assert_eq!(paid["userItem"][0]["num"], 3);
        master["mstGift"][0]["id"] = json!(7);
        assert!(
            apply(
                &master,
                &initial,
                &[master["mstGift"][0].clone()],
                1,
                true,
                false
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
fn main_and_free_clear_stones_match_display_and_wallet() -> Result<()> {
    for (kind, boosted, private, amount) in [
        (1, false, false, 1),
        (2, false, false, 1),
        (1, true, false, 10),
        (2, true, false, 30),
        (1, true, true, 30),
        (2, true, true, 60),
    ] {
        let raw = json!({"id":7,"type":2,"objectId":2,"num":1,"lv":1,"limitCount":0});
        let master = json!({"mstQuest":[{"id":41,"spotId":8,"type":kind,"giftId":7}],"mstQuestPhase":[],"mstSpot":[{"id":8,"warId":100}],"mstGift":[raw],"mstItem":[{"id":2,"type":2}],"mstConstant":[{"name":"ITEM_ID_QP","value":1},{"name":"MAX_QP","value":99999},{"name":"MAX_STONE","value":99999}]});
        let rule = ClearRule::for_quest(&master, 41, private, boosted && kind == 2)?;
        let mut gift = raw;
        if boosted {
            rule.scale(&mut gift)?;
        }
        assert_eq!(gift["num"], amount);
        let mut wallet = json!({"userGame":[{"userId":1,"qp":0,"stone":5,"freeStone":4,"chargeStone":1}],"userItem":[]});
        let (_, infos) = apply_to(&master, &mut wallet, &[gift], 1, boosted, rule)?;
        assert_eq!(infos[0]["num"], amount);
        assert_eq!(wallet["userGame"][0]["stone"], 5 + amount);
        assert_eq!(wallet["userGame"][0]["freeStone"], 4 + amount);
    }
    Ok(())
}
