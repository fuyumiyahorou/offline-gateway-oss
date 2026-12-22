//! Same-servant NP combination; selected cards after reaching the cap remain owned.
use super::training::{def, list, n};
use super::*;
pub const ROUTES: &[&str] = &["/card/combineTd"];
pub fn combine(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    inventory::unique_inventory(tables)?;
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "baseUserSvtId")?;
    let number = number(fields, "num")?;
    let treasure = super::number(fields, "treasureDeviceId")?;
    let ids = array_field(fields, "materialUserSvtIds")?
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|v| *v > 0)
                .context("NP material identity")
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        id > 0
            && (1..=3).contains(&number)
            && treasure > 0
            && (1..=4).contains(&ids.len())
            && ids.iter().copied().collect::<BTreeSet<_>>().len() == ids.len()
            && !ids.contains(&id),
        "NP selectors"
    );
    let target = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("NP target")?
        .clone();
    ensure!(
        target["userId"] == tables["userGame"][0]["userId"]
            && def(master, &target["svtId"])?["type"] == 1
            && matches!(n(&target, "status")?, 0 | 1 | 16 | 17),
        "owned ordinary NP target"
    );
    let selected = super::support_projection::selected(
        master,
        "mstSvtTreasureDevice",
        &target,
        tables,
        at,
        number,
    )
    .context("NP locked")?;
    ensure!(
        selected["treasureDeviceId"] == treasure,
        "NP selection differs"
    );
    let maximum = n(
        list(master, "mstTreasureDevice")
            .find(|r| r["id"] == treasure)
            .context("NP definition")?,
        "maxLv",
    )?;
    let field = format!("treasureDeviceLv{number}");
    let old = n(&target, &field)?;
    ensure!(
        (1..=5).contains(&maximum) && (1..maximum).contains(&old),
        "NP already capped"
    );
    let mut current = old;
    let mut consumed = BTreeSet::new();
    for ident in ids {
        let row = list(tables, "userSvt")
            .find(|r| r["id"] == ident)
            .context("NP material missing")?;
        ensure!(
            row["svtId"] == target["svtId"]
                && row["userId"] == target["userId"]
                && row["status"] == 0
                && row.get("status2").is_none_or(|v| *v == 0),
            "NP material foreign, different or locked"
        );
        ensure!(
            tables["userGame"][0]["favoriteUserSvtId"] != ident
                && tables["userGame"][0]["pushUserSvtId"] != ident,
            "favorite NP material"
        );
        inventory::unassigned(tables, ident)?;
        let value = n(row, &field)?;
        ensure!((1..=maximum).contains(&value), "NP material level");
        if current < maximum {
            consumed.insert(ident);
            current = maximum.min(current + value);
        }
    }
    let mut qp = 0_i64;
    for value in old..current {
        let cost = list(master, "mstTreasureDeviceLv")
            .find(|r| r["treaureDeviceId"] == treasure && r["lv"] == value)
            .context("NP cost")?;
        ensure!(
            list(master, "mstTreasureDeviceLv")
                .any(|r| r["treaureDeviceId"] == treasure && r["lv"] == value + 1),
            "next NP level missing"
        );
        qp = qp.checked_add(n(cost, "qp")?).context("NP cost overflow")?;
    }
    ensure!(
        qp >= 0 && n(&tables["userGame"][0], "qp")? >= qp,
        "NP QP shortage"
    );
    let collection = rows_mut(tables, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == target["svtId"])
        .context("NP collection")?;
    ensure!(
        collection["userId"] == target["userId"],
        "NP collection owner"
    );
    if number == 1 && n(collection, "treasureDeviceLv1")? < current {
        collection["treasureDeviceLv1"] = json!(current);
        collection["updatedAt"] = json!(at);
    }
    let cards = rows_mut(tables, "userSvt")?;
    cards.retain(|r| !r["id"].as_i64().is_some_and(|v| consumed.contains(&v)));
    let row = cards
        .iter_mut()
        .find(|r| r["id"] == id)
        .context("NP target")?;
    row[&field] = json!(current);
    tables["userGame"][0]["qp"] = json!(n(&tables["userGame"][0], "qp")? - qp);
    tables["userGame"][0]["updatedAt"] = json!(at);
    rows_mut(tables, "userSvtAppendPassiveSkillLv")?.retain(|r| {
        !r["userSvtId"]
            .as_i64()
            .is_some_and(|v| consumed.contains(&v))
    });
    for table in ["userSvtLeader", "userSvtGrand", "userRecommendSupport"] {
        for parent in rows_mut(tables, table)? {
            let row = if table == "userRecommendSupport" {
                &mut parent["userSvtLeaderInfo"]
            } else {
                parent
            };
            if row["userSvtId"] != id {
                continue;
            }
            ensure!(
                row["userId"] == target["userId"] && row["svtId"] == target["svtId"],
                "NP cache ownership"
            );
            if row["treasureDeviceId"] == treasure {
                row["treasureDeviceLv"] = json!(current);
                row["updatedAt"] = json!(at);
            }
        }
    }
    Ok(json!({"id":target["svtId"],"treasureDeviceLv":current,"qp":qp,"itemId":0,"itemNum":0}))
}
