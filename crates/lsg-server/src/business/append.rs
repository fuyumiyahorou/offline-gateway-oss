//! Shared coin unlocks, per-instance append levels and native support projection.
use super::training::{def, list, n};
use super::*;
pub const ROUTES: &[&str] = &[
    "/card/combineAppendPassiveSkill",
    "/card/exchangeAppendPassiveSkill",
];
fn level_values(
    tables: &Value,
    target: &Value,
    unlocked: &[Value],
) -> Result<(Vec<Value>, Vec<Value>)> {
    let record =
        list(tables, "userSvtAppendPassiveSkillLv").find(|r| r["userSvtId"] == target["id"]);
    let Some(row) = record else {
        return Ok((vec![], vec![]));
    };
    let nums = row["appendPassiveSkillNums"]
        .as_array()
        .context("append numbers")?;
    let levels = row["appendPassiveSkillLvs"]
        .as_array()
        .context("append levels")?;
    ensure!(
        row["userId"] == target["userId"]
            && nums.len() == levels.len()
            && nums.iter().all(|v| unlocked.contains(v))
            && nums
                .iter()
                .map(Value::to_string)
                .collect::<BTreeSet<_>>()
                .len()
                == nums.len()
            && levels
                .iter()
                .all(|v| v.as_i64().is_some_and(|v| (1..=10).contains(&v))),
        "append level schema or owner"
    );
    Ok((nums.clone(), levels.clone()))
}
fn project(master: &Value, tables: &mut Value, target: &Value, at: i64) -> Result<()> {
    let unlock = list(tables, "userSvtAppendPassiveSkill")
        .find(|r| r["svtId"] == target["svtId"])
        .context("append unlock")?;
    let numbers = unlock["unlockNums"]
        .as_array()
        .context("append unlock numbers")?;
    let (nums, levels) = level_values(tables, target, numbers)?;
    let mut values = Vec::new();
    for number in numbers {
        let mapping = list(master, "mstSvtAppendPassiveSkill")
            .find(|r| r["svtId"] == target["svtId"] && r["num"] == *number)
            .context("append mapping")?;
        let level = nums
            .iter()
            .position(|n| n == number)
            .map_or(json!(1), |i| levels[i].clone());
        ensure!(
            list(master, "mstSkillLv")
                .any(|r| r["skillId"] == mapping["skillId"] && r["lv"] == level),
            "append skill level missing"
        );
        values.push(json!({"skillId":mapping["skillId"],"skillLv":level}));
    }
    let values = json!(values);
    for table in ["userSvtLeader", "userSvtGrand", "userRecommendSupport"] {
        for parent in rows_mut(tables, table)? {
            let row = if table == "userRecommendSupport" {
                &mut parent["userSvtLeaderInfo"]
            } else {
                parent
            };
            if row["userSvtId"] != target["id"] {
                continue;
            }
            ensure!(
                row["userId"] == target["userId"] && row["svtId"] == target["svtId"],
                "append cache ownership"
            );
            if row["appendPassiveSkill"] != values {
                row["appendPassiveSkill"] = values.clone();
                row["updatedAt"] = json!(at);
            }
        }
    }
    Ok(())
}
pub fn combine(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "baseUserSvtId")?;
    let number = number(fields, "skillNum")?;
    let current = super::number(fields, "currentSkillLv")?;
    ensure!(
        (100..=104).contains(&number) && (0..10).contains(&current),
        "append selector range"
    );
    let target = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("append target")?
        .clone();
    ensure!(
        target["userId"] == tables["userGame"][0]["userId"]
            && def(master, &target["svtId"])?["type"] == 1
            && matches!(n(&target, "status")?, 0 | 1 | 16 | 17),
        "eligible append target"
    );
    ensure!(
        list(tables, "userSvtCollection")
            .any(|r| r["svtId"] == target["svtId"] && r["userId"] == target["userId"]),
        "append collection owner"
    );
    let mapping = list(master, "mstSvtAppendPassiveSkill")
        .find(|r| r["svtId"] == target["svtId"] && r["num"] == number)
        .context("append skill mapping")?;
    let unlock = list(tables, "userSvtAppendPassiveSkill").find(|r| r["svtId"] == target["svtId"]);
    let unlocked = unlock
        .map(|r| {
            r["unlockNums"]
                .as_array()
                .cloned()
                .context("append unlock numbers")
        })
        .transpose()?
        .unwrap_or_default();
    ensure!(
        unlock.is_none_or(|r| r["userId"] == target["userId"])
            && unlocked
                .iter()
                .all(|v| v.as_i64().is_some_and(|v| (100..=104).contains(&v)))
            && unlocked
                .iter()
                .map(Value::to_string)
                .collect::<BTreeSet<_>>()
                .len()
                == unlocked.len(),
        "append unlock schema/owner"
    );
    if current == 0 {
        let new_unlock = unlock.is_none();
        ensure!(
            !unlocked.contains(&json!(number)),
            "append already unlocked"
        );
        let recipe = list(master, "mstSvtAppendPassiveSkillUnlock")
            .find(|r| r["svtId"] == target["svtId"] && r["num"] == number)
            .context("append coin unlock recipe")?;
        let ids = recipe["itemIds"].as_array().context("append coin IDs")?;
        let nums = recipe["itemNums"]
            .as_array()
            .context("append coin quantities")?;
        ensure!(
            ids.len() == 1 && nums.len() == 1,
            "one dedicated coin recipe required"
        );
        ensure!(
            list(master, "mstSvtCoin")
                .any(|r| r["svtId"] == target["svtId"] && r["itemId"] == ids[0])
                && list(master, "mstItem")
                    .any(|r| r["id"] == ids[0] && r["type"] == 29 && r["value"] == target["svtId"]),
            "append coin mapping differs"
        );
        let copies: Vec<_> = list(tables, "userSvt")
            .filter(|r| r["svtId"] == target["svtId"])
            .cloned()
            .collect();
        for copy in &copies {
            level_values(tables, copy, &unlocked)?;
        }
        workshop::spend_item(
            tables,
            "userSvtCoin",
            "svtId",
            n(&target, "svtId")?,
            nums[0]
                .as_i64()
                .filter(|v| *v > 0)
                .context("coin quantity")?,
            at,
        )?;
        if new_unlock {
            rows_mut(tables,"userSvtAppendPassiveSkill")?.push(json!({"svtId":target["svtId"],"userId":target["userId"],"unlockNums":[number],"exchangeNum":0}));
        } else {
            let row = rows_mut(tables, "userSvtAppendPassiveSkill")?
                .iter_mut()
                .find(|r| r["svtId"] == target["svtId"])
                .context("append unlock record")?;
            row["unlockNums"]
                .as_array_mut()
                .context("append numbers")?
                .push(json!(number));
        }
        for copy in copies {
            project(master, tables, &copy, at)?;
        }
    } else {
        ensure!(unlocked.contains(&json!(number)), "append not unlocked");
        let (mut nums, mut levels) = level_values(tables, &target, &unlocked)?;
        let position = nums.iter().position(|v| *v == number);
        let level = position.map_or(1, |i| levels[i].as_i64().unwrap_or(0));
        ensure!(
            current == level
                && list(master, "mstSkillLv")
                    .any(|r| r["skillId"] == mapping["skillId"] && r["lv"] == level + 1),
            "stale/capped append level"
        );
        let recipe = list(master, "mstCombineAppendPassiveSkill")
            .find(|r| r["svtId"] == target["svtId"] && r["num"] == number && r["skillLv"] == level)
            .or_else(|| {
                list(master, "mstCombineAppendPassiveSkill").find(|r| {
                    r["svtId"] == target["svtId"] && r["num"] == 0 && r["skillLv"] == level
                })
            })
            .context("append upgrade recipe")?;
        super::progression::spend(tables, recipe, at)?;
        if let Some(i) = position {
            levels[i] = json!(level + 1);
        } else {
            nums.push(json!(number));
            levels.push(json!(level + 1));
        }
        if !list(tables, "userSvtAppendPassiveSkillLv").any(|r| r["userSvtId"] == id) {
            rows_mut(tables,"userSvtAppendPassiveSkillLv")?.push(json!({"userSvtId":id,"userId":target["userId"],"appendPassiveSkillNums":[],"appendPassiveSkillLvs":[]}));
        }
        let record = rows_mut(tables, "userSvtAppendPassiveSkillLv")?
            .iter_mut()
            .find(|r| r["userSvtId"] == id)
            .context("append level record")?;
        record["appendPassiveSkillNums"] = json!(nums);
        record["appendPassiveSkillLvs"] = json!(levels);
        project(master, tables, &target, at)?;
    }
    Ok(json!({}))
}
pub fn exchange(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "baseUserSvtId")?;
    let source = number(fields, "baseSkillNum")?;
    let destination = number(fields, "targetSkillNum")?;
    ensure!(
        (100..=104).contains(&source)
            && (100..=104).contains(&destination)
            && source != destination,
        "distinct append slots required"
    );
    let target = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("append exchange target")?
        .clone();
    ensure!(
        target["userId"] == tables["userGame"][0]["userId"]
            && def(master, &target["svtId"])?["type"] == 1
            && matches!(n(&target, "status")?, 0 | 1 | 16 | 17)
            && target["status2"] == 0,
        "eligible append exchange target"
    );
    let sid = target["svtId"].clone();
    for num in [source, destination] {
        ensure!(
            list(master, "mstSvtAppendPassiveSkill").any(|r| r["svtId"] == sid && r["num"] == num)
                && list(master, "mstSvtAppendPassiveSkillUnlock")
                    .any(|r| r["svtId"] == sid && r["num"] == num),
            "append exchange mapping/recipe"
        );
    }
    let unlock = list(tables, "userSvtAppendPassiveSkill")
        .find(|r| r["svtId"] == sid)
        .context("append shared unlock")?;
    let unlocked = unlock["unlockNums"]
        .as_array()
        .context("append unlock numbers")?
        .clone();
    let used = n(unlock, "exchangeNum")?;
    let maximum = n(
        list(master, "mstConstant")
            .find(|r| r["name"] == "APPEND_PASSIVE_SKILL_MAX_EXCHANGE_NUM")
            .context("append exchange maximum")?,
        "value",
    )?;
    ensure!(
        unlock["userId"] == target["userId"]
            && unlocked.contains(&json!(source))
            && used >= 0
            && (maximum < 0 || used < maximum),
        "append exchange exhausted or source locked"
    );
    let copies: Vec<_> = list(tables, "userSvt")
        .chain(list(tables, "userSvtStorage"))
        .filter(|r| r["svtId"] == sid)
        .cloned()
        .collect();
    let swap = |num: i64| {
        if num == source {
            destination
        } else if num == destination {
            source
        } else {
            num
        }
    };
    let copy_ids: BTreeSet<_> = copies.iter().map(|r| n(r, "id")).collect::<Result<_>>()?;
    for copy in &copies {
        let (nums, levels) = level_values(tables, copy, &unlocked)?;
        for (num, level) in nums.iter().zip(levels) {
            let number = swap(num.as_i64().context("append number")?);
            let mapping = list(master, "mstSvtAppendPassiveSkill")
                .find(|r| r["svtId"] == sid && r["num"] == number)
                .context("moved append mapping")?;
            ensure!(
                list(master, "mstSkillLv")
                    .any(|r| r["skillId"] == mapping["skillId"] && r["lv"] == level),
                "moved append level missing"
            );
        }
    }
    let unlock = rows_mut(tables, "userSvtAppendPassiveSkill")?
        .iter_mut()
        .find(|r| r["svtId"] == sid)
        .context("append unlock")?;
    let mut changed = unlocked
        .iter()
        .map(|v| v.as_i64().map(swap).context("append unlock number"))
        .collect::<Result<Vec<_>>>()?;
    changed.sort();
    unlock["unlockNums"] = json!(changed);
    unlock["exchangeNum"] = json!(used + 1);
    if unlock.get("updatedAt").is_some() {
        unlock["updatedAt"] = json!(at);
    }
    for row in rows_mut(tables, "userSvtAppendPassiveSkillLv")?
        .iter_mut()
        .filter(|r| {
            r["userSvtId"]
                .as_i64()
                .is_some_and(|id| copy_ids.contains(&id))
        })
    {
        let nums = row["appendPassiveSkillNums"]
            .as_array()
            .context("append numbers")?;
        let levels = row["appendPassiveSkillLvs"]
            .as_array()
            .context("append levels")?;
        let mut pairs = nums
            .iter()
            .zip(levels)
            .map(|(num, lv)| Ok((swap(num.as_i64().context("append number")?), lv.clone())))
            .collect::<Result<Vec<_>>>()?;
        pairs.sort_by_key(|(n, _)| *n);
        row["appendPassiveSkillNums"] = json!(pairs.iter().map(|(n, _)| n).collect::<Vec<_>>());
        row["appendPassiveSkillLvs"] = json!(pairs.iter().map(|(_, v)| v).collect::<Vec<_>>());
        if row.get("updatedAt").is_some() {
            row["updatedAt"] = json!(at);
        }
    }
    for copy in copies {
        project(master, tables, &copy, at)?;
    }
    Ok(json!({}))
}
