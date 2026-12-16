//! Source-priced Class Score graph releases; blank vertices only connect purchased nodes.
use super::training::{list, n};
use super::*;
pub const ROUTES: &[&str] = &["/classBoard/releaseSquare", "/classBoard/releaseLock"];
pub(super) fn spend(master: &Value, tables: &mut Value, recipes: &[Value], at: i64) -> Result<()> {
    let mut amounts: BTreeMap<i64, i64> = BTreeMap::new();
    for recipe in recipes {
        let ids = recipe["itemIds"].as_array().context("class cost items")?;
        let nums = recipe["itemNums"]
            .as_array()
            .context("class cost quantities")?;
        ensure!(
            ids.len() == nums.len()
                && ids
                    .iter()
                    .map(Value::to_string)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == ids.len(),
            "unique class cost vector"
        );
        for (id, num) in ids.iter().zip(nums) {
            let id = id.as_i64().filter(|v| *v > 0).context("class item")?;
            let num = num.as_i64().filter(|v| *v > 0).context("class quantity")?;
            ensure!(
                list(master, "mstItem").any(|r| r["id"] == id),
                "class item missing"
            );
            let amount = amounts.entry(id).or_default();
            *amount = amount.checked_add(num).context("class cost overflow")?;
            ensure!(*amount < i32::MAX as i64, "class cost overflow");
        }
    }
    for (id, amount) in amounts {
        if id == 1 {
            let game = &mut tables["userGame"][0];
            ensure!(n(game, "qp")? >= amount, "class QP shortage");
            game["qp"] = json!(n(game, "qp")? - amount);
            game["updatedAt"] = json!(at);
        } else {
            workshop::spend_item(tables, "userItem", "itemId", id, amount, at)?;
        }
    }
    Ok(())
}
fn connected(
    id: i64,
    squares: &BTreeMap<i64, &Value>,
    lines: &[&Value],
    selected: &BTreeSet<i64>,
) -> Result<bool> {
    if n(squares[&id], "flag")? & 1 != 0 {
        return Ok(true);
    }
    let mut edges: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for line in lines {
        let a = n(line, "prevSquareId")?;
        let b = n(line, "nextSquareId")?;
        ensure!(
            squares.contains_key(&a) && squares.contains_key(&b),
            "board line endpoint missing"
        );
        edges.entry(a).or_default().push(b);
        edges.entry(b).or_default().push(a);
    }
    let mut visited = BTreeSet::from([id]);
    let mut pending = edges.get(&id).cloned().unwrap_or_default();
    while let Some(next) = pending.pop() {
        if !visited.insert(next) {
            continue;
        }
        if selected.contains(&next) {
            return Ok(true);
        }
        let square = squares[&next];
        if n(square, "flag")? & 2 != 0 {
            ensure!(
                square["flag"] == 2 && square["lockId"] == 0,
                "locked blank vertex"
            );
            pending.extend(edges.get(&next).into_iter().flatten());
        }
    }
    Ok(false)
}
pub fn release(
    master: &Value,
    tables: &mut Value,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let base_id = number(fields, "classBoardBaseId")?;
    let native_ids = if fields.contains_key("squareId") {
        vec![json!(number(fields, "squareId")?)]
    } else {
        array_field(fields, "classBoardSquareIds")?
    };
    let ids = native_ids
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|v| *v > 0)
                .context("class square identity")
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        base_id > 0
            && (1..=128).contains(&ids.len())
            && ids.iter().copied().collect::<BTreeSet<_>>().len() == ids.len(),
        "bounded unique board selection"
    );
    let base = list(master, "mstClassBoardBase")
        .find(|r| r["id"] == base_id)
        .context("class board")?;
    let release = list(master, "mstConstant")
        .find(|r| r["name"] == "CLASS_BOARD_RELEASE_QUEST_ID")
        .context("board release constant")?;
    ensure!(
        workshop::scalar(master, tables, 1, n(release, "value")?, 0, 0)?
            && workshop::scalar(
                master,
                tables,
                n(base, "condType")?,
                n(base, "condTargetId")?,
                n(base, "condNum")?,
                0
            )?,
        "class board prerequisite unmet"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    let row=list(tables,"userClassBoardSquare").find(|r|r["classBoardBaseId"]==base_id).cloned().unwrap_or_else(||json!({"userId":scope,"classBoardBaseId":base_id,"classBoardSquareIds":[],"classBoardUnlockSquareIds":[],"createdAt":at,"updatedAt":at}));
    ensure!(row["userId"] == scope, "foreign class board");
    let read = |field: &str| -> Result<BTreeSet<i64>> {
        row[field]
            .as_array()
            .context("saved board squares")?
            .iter()
            .map(|v| v.as_i64().context("saved square"))
            .collect()
    };
    let mut selected = read("classBoardSquareIds")?;
    let mut unlocked = read("classBoardUnlockSquareIds")?;
    let squares = list(master, "mstClassBoardSquare")
        .filter(|r| r["classBoardBaseId"] == base_id)
        .map(|r| Ok((n(r, "id")?, r)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    ensure!(
        selected.union(&unlocked).all(|id| squares.contains_key(id)),
        "saved square missing"
    );
    let lines = list(master, "mstClassBoardLine")
        .filter(|r| r["classBoardBaseId"] == base_id)
        .collect::<Vec<_>>();
    let lock = path == "/classBoard/releaseLock";
    let mut recipes = Vec::new();
    for id in &ids {
        let square = *squares.get(id).context("requested class square")?;
        ensure!(
            !selected.contains(id)
                && matches!(n(square, "flag")?, 0 | 1)
                && matches!(n(square, "skillType")?, 0..=2),
            "class square already released or blank"
        );
        let known = selected.union(&unlocked).copied().collect();
        ensure!(
            connected(*id, &squares, &lines, &known)?,
            "class square disconnected"
        );
        if lock {
            ensure!(
                n(square, "lockId")? > 0 && !unlocked.contains(id),
                "class square has no unopened lock"
            );
            let recipe = list(master, "mstClassBoardLock")
                .find(|r| r["id"] == square["lockId"])
                .context("class lock recipe")?;
            ensure!(
                recipe["condType"] == 23
                    && recipe["condNum"] == 0
                    && list(tables, "userEventMission").any(|r| r["missionId"]
                        == recipe["condTargetId"]
                        && r["userId"] == scope
                        && r["missionProgressType"]
                            .as_i64()
                            .is_some_and(|v| v & !1 == 4)),
                "class lock mission incomplete"
            );
            recipes.push(recipe.clone());
            unlocked.insert(*id);
        } else {
            ensure!(square["lockId"] == 0, "lock requires releaseLock");
            recipes.push(square.clone());
            selected.insert(*id);
        }
    }
    spend(master, tables, &recipes, at)?;
    let mut row = row;
    let field = if lock {
        "classBoardUnlockSquareIds"
    } else {
        "classBoardSquareIds"
    };
    row[field]
        .as_array_mut()
        .context("board squares")?
        .extend(ids.into_iter().map(|id| json!(id)));
    row["updatedAt"] = json!(at);
    if let Some(old) = rows_mut(tables, "userClassBoardSquare")?
        .iter_mut()
        .find(|r| r["classBoardBaseId"] == base_id)
    {
        *old = row;
    } else {
        rows_mut(tables, "userClassBoardSquare")?.push(row);
    }
    Ok(json!({}))
}
