//! Sewing consumes the saved recipe and turns an acquired negative right positive.
use super::training::{list, n};
use super::*;
pub const ROUTES: &[&str] = &["/card/combineCostume"];
pub fn combine(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "baseUserSvtId")?;
    let costume = number(fields, "costumeId")?;
    let event = number(fields, "eventId")?;
    ensure!(id > 0 && costume > 0 && event >= 0, "costume selectors");
    let scope = tables["userGame"][0]["userId"].clone();
    let target = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("costume target")?;
    ensure!(
        target["userId"] == scope && matches!(n(target, "status")?, 0 | 1 | 16 | 17),
        "owned available costume target"
    );
    let sid = n(target, "svtId")?;
    let definition = list(master, "mstSvtCostume")
        .find(|r| r["svtId"] == sid && r["id"] == costume)
        .context("costume definition")?;
    let collection = list(tables, "userSvtCollection")
        .find(|r| r["svtId"] == sid)
        .context("costume collection")?;
    let rights = collection["costumeIds"]
        .as_array()
        .context("costume rights")?;
    ensure!(
        collection["userId"] == scope
            && rights.contains(&json!(-costume))
            && !rights.contains(&json!(costume)),
        "unopened owned costume right required"
    );
    let conditions = list(master, "mstSvtCostumeRelease")
        .filter(|r| r["svtId"] == sid && r["costumeId"] == costume)
        .collect::<Vec<_>>();
    ensure!(!conditions.is_empty(), "costume release conditions missing");
    for condition in conditions {
        ensure!(
            condition["condGroup"] == 0
                && matches!(n(condition, "releaseType")?, 1 | 2)
                && condition["script"].as_object().is_none_or(|o| o.is_empty()),
            "unsupported costume release group"
        );
        if condition["releaseType"] == 1 {
            continue;
        }
        let kind = n(condition, "condType")?;
        let value = n(condition, "condTargetId")?;
        let num = n(condition, "condNum")?;
        let opened = match kind {
            1 => value == 0 || workshop::scalar(master, tables, 1, value, num, 0)?,
            6 | 7 => {
                let field = if kind == 6 { "lv" } else { "limitCount" };
                if value == sid {
                    n(target, field)? >= num
                } else {
                    list(tables, "userSvt")
                        .chain(list(tables, "userSvtStorage"))
                        .any(|r| {
                            r["svtId"] == value
                                && r["userId"] == scope
                                && r[field].as_i64().is_some_and(|v| v >= num)
                        })
                }
            }
            98 => list(tables, "userSvtCollection").any(|r| {
                r["svtId"] == value
                    && r["userId"] == scope
                    && r["friendshipRank"].as_i64().is_some_and(|v| v >= num)
            }),
            _ => false,
        };
        ensure!(opened, "costume release condition unmet");
    }
    let recipe = if event > 0 {
        ensure!(
            list(tables, "userEvent").any(|r| r["eventId"] == event && r["userId"] == scope),
            "costume event owner"
        );
        list(master, "mstEventCombineCostume")
            .find(|r| r["eventId"] == event && r["svtId"] == sid && r["costumeId"] == costume)
    } else {
        list(master, "mstCombineCostume").find(|r| r["svtId"] == sid && r["costumeId"] == costume)
    };
    let fallback = json!({"qp":0,"itemIds":[],"itemNums":[]});
    if recipe.is_none() {
        let gifts: BTreeSet<_> = list(master, "mstGift")
            .filter(|r| {
                matches!(r["type"].as_i64(), Some(9 | 10)) && r["objectId"] == sid * 100 + costume
            })
            .filter_map(|r| r["id"].as_i64())
            .collect();
        let mut quests: BTreeSet<_> = list(master, "mstQuest")
            .filter(|r| r["giftId"].as_i64().is_some_and(|id| gifts.contains(&id)))
            .filter_map(|r| r["id"].as_i64())
            .collect();
        quests.extend(
            list(master, "mstQuestPhase")
                .filter(|r| r["giftId"].as_i64().is_some_and(|id| gifts.contains(&id)))
                .filter_map(|r| r["questId"].as_i64()),
        );
        let story = list(master, "mstQuest")
            .filter(|r| r["id"].as_i64().is_some_and(|id| quests.contains(&id)))
            .any(|q| {
                list(master, "mstSpot").any(|s| {
                    s["id"] == q["spotId"]
                        && s["warId"].as_i64().is_some_and(|id| {
                            (301..312).contains(&id)
                                || (400..408).contains(&id)
                                || [500, 501, 503, 9128, 9135].contains(&id)
                        })
                })
            });
        ensure!(
            event == 0 && n(definition, "flag")? & 16 != 0 && story,
            "costume recipe missing"
        );
    }
    progression::spend(tables, recipe.unwrap_or(&fallback), at)?;
    let collection = rows_mut(tables, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == sid)
        .context("costume collection")?;
    let rights = collection["costumeIds"]
        .as_array_mut()
        .context("costume rights")?;
    rights.retain(|v| *v != -costume);
    rights.push(json!(costume));
    collection["updatedAt"] = json!(at);
    Ok(json!({}))
}
