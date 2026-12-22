//! Lifetime-once tutorial eleven; separate from pickup pity and servant coins.
use super::training::{list, n};
use super::*;

pub(super) fn include_pending(
    active: &mut Vec<i64>,
    stage: &Value,
    tables: &Value,
    counters: &BTreeMap<String, i64>,
) {
    if stage["completed"] == false
        && !active.contains(&101)
        && counters
            .get("tutorial:gacha101:draws")
            .copied()
            .unwrap_or(0)
            == 0
        && !list(tables, "userGacha")
            .any(|r| r["gachaId"] == 101 && r["num"].as_i64().is_some_and(|n| n > 0))
    {
        active.push(101);
    }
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
    ensure!(
        number(fields, "gachaId")? == 101
            && number(fields, "gachaSubId")? == 0
            && number(fields, "num")? == 11
            && number(fields, "ticketItemId")? == 0
            && number(fields, "shopIdIndex")? == 2,
        "tutorial eleven selector required"
    );
    ensure!(
        !list(tables, "battle").any(|_| true)
            && counters
                .get("tutorial:gacha101:draws")
                .copied()
                .unwrap_or(0)
                == 0
            && !list(tables, "userGacha")
                .any(|r| r["gachaId"] == 101 && r["num"].as_i64().is_some_and(|v| v > 0)),
        "tutorial summon already used or battle active"
    );
    ensure!(
        list(tables, "userQuest")
            .any(|r| r["questId"] == 1000002 && r["clearNum"].as_i64().is_some_and(|v| v > 0)),
        "tutorial teaching battle clear required"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    let game = &mut tables["userGame"][0];
    ensure!(n(game, "freeStone")? >= 30, "tutorial free stone shortage");
    game["freeStone"] = json!(n(game, "freeStone")? - 30);
    game["stone"] = json!(n(game, "freeStone")? + n(game, "chargeStone")?);
    let mut id = list(tables, "userSvt")
        .chain(list(tables, "userSvtStorage"))
        .filter_map(|r| r["id"].as_i64())
        .max()
        .unwrap_or(1)
        .max(counters.get("tutorial:card_id").copied().unwrap_or(1));
    ensure!(id <= i64::MAX - 12, "tutorial card id exhausted");
    id += 1;
    let mut infos = Vec::new();
    for position in 0..11 {
        let category = if position < 2 {
            if position == 0 { "svt4" } else { "ce4" }
        } else {
            let mut ticket = rng(1000)?;
            ensure!(ticket < 1000, "tutorial RNG ticket");
            let mut found = None;
            for pair in catalog.tutorial["weights"]
                .as_array()
                .context("tutorial categories")?
            {
                let weight = pair[1].as_u64().context("tutorial category weight")?;
                if ticket < weight {
                    found = pair[0].as_str();
                    break;
                }
                ticket -= weight;
            }
            found.context("tutorial category distribution")?
        };
        let members = catalog.tutorial["categories"][category]
            .as_array()
            .context("tutorial category members")?;
        let ticket = rng(members.len() as u64)? as usize;
        let sid = members
            .get(ticket)
            .and_then(Value::as_i64)
            .context("tutorial member ticket")?;
        let instance = account::card(master, scope.clone(), sid, id, at)?;
        let first = !list(tables, "userSvtCollection").any(|r| r["svtId"] == sid);
        if first {
            rows_mut(tables,"userSvtCollection")?.push(json!({"userId":scope,"svtId":sid,"maxLv":1,"maxLimitCount":0,"maxHp":instance["hp"],"maxAtk":instance["atk"],"maxAdjustHp":0,"maxAdjustAtk":0,"skillLv1":1,"skillLv2":1,"skillLv3":1,"treasureDeviceLv1":1,"svtCommonFlag":0,"friendship":0,"friendshipRank":0,"friendshipExceedCount":0,"flag":0,"status":0,"voicePlayed":0,"voicePlayed2":0,"tdPlayed":[],"costumeIds":[],"createdAt":at,"updatedAt":at}));
        }
        rows_mut(tables, "userSvt")?.push(instance);
        let kind = n(super::training::def(master, &json!(sid))?, "type")?;
        infos.push(json!({"isNew":first,"userSvtId":id,"type":kind,"objectId":sid,"num":1,"limitCount":0,"sellQp":0,"sellMana":0,"svtCoinNum":0}));
        id += 1;
    }
    let mut counts = [0_i64; 2];
    for r in list(tables, "userSvt") {
        let kind = n(super::training::def(master, &r["svtId"])?, "type")?;
        counts[usize::from(kind == 6)] += 1;
    }
    ensure!(
        counts[0] <= n(&tables["userGame"][0], "svtKeep")?
            && counts[1] <= n(&tables["userGame"][0], "svtEquipKeep")?,
        "tutorial inventory capacity"
    );
    let mana = list(tables, "userItem")
        .find(|r| r["itemId"] == 3)
        .map(|r| n(r, "num"))
        .transpose()?
        .unwrap_or(0);
    ensure!(
        n(&tables["userGame"][0], "mana")? == mana,
        "tutorial Mana wallet/item mirror"
    );
    present::item_credit(master, tables, 3, 100, at)?;
    tables["userGame"][0]["mana"] = json!(mana + 100);
    tables["userGame"][0]["updatedAt"] = json!(at);
    rows_mut(tables,"userGacha")?.push(json!({"userId":scope,"gachaId":101,"num":1,"freeDrawAt":0,"status":0,"createdAt":at,"updatedAt":at}));
    counters.insert("tutorial:gacha101:draws".into(), 1);
    counters.insert("tutorial:card_id".into(), id - 1);
    Ok(
        json!({"gachaInfos":infos,"canRankUpClassIds":[],"overflowSvtCoinInfos":[],"extraGiftIds":[327],"gachaExtraGifts":[{"giftId":327,"gachaExtraGiftBonusType":1,"gachaExtraGiftResultType":1}]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn friendship_draw_does_not_replace_tutorial_evidence() {
        for (done, pool, used, visible) in [
            (false, 1, 0, true),
            (true, 1, 0, false),
            (false, 101, 0, false),
            (false, 1, 1, false),
        ] {
            let mut active = vec![20001];
            for _ in 0..2 {
                include_pending(
                    &mut active,
                    &json!({"completed":done}),
                    &json!({"userGacha":[{"gachaId":pool,"num":10}]}),
                    &BTreeMap::from([("tutorial:gacha101:draws".into(), used)]),
                );
            }
            assert_eq!(
                active.iter().filter(|id| **id == 101).count(),
                usize::from(visible)
            );
        }
    }
}
