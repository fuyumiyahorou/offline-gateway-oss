//! Grand nomination and three-slot equipment use the same owned inventory.
use super::training::{def, list, n};
use super::*;
pub const ROUTES: &[&str] = &["/grand/SetupSvt", "/grand/SetupSvtEquip"];
fn candidate<'a>(
    master: &'a Value,
    tables: &'a Value,
    gid: i64,
    id: i64,
) -> Result<(&'a Value, &'a Value)> {
    inventory::unique_inventory(tables)?;
    let graph = list(master, "mstGrandGraph")
        .find(|r| r["id"] == gid)
        .context("Grand graph")?;
    let target = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("Grand candidate")?;
    let definition = def(master, &target["svtId"])?;
    ensure!(
        target["userId"] == tables["userGame"][0]["userId"]
            && matches!(n(definition, "type")?, 1 | 2)
            && matches!(n(target, "status")?, 0 | 1 | 16 | 17),
        "ordinary owned Grand candidate"
    );
    let detail = list(master, "mstGrandGraphDetail")
        .find(|r| r["grandGraphId"] == gid && r["baseClassId"] == definition["classId"])
        .context("Grand class binding")?;
    for row in [graph, detail] {
        ensure!(
            workshop::scalar(
                master,
                tables,
                n(row, "condType")?,
                n(row, "condTargetId")?,
                n(row, "condNum")?,
                0
            )?,
            "Grand release prerequisite"
        );
    }
    ensure!(
        n(target, "lv")? >= n(graph, "condSvtLv")?
            && (1..=3).all(|i| target[format!("skillLv{i}")]
                .as_i64()
                .is_some_and(|v| v >= graph["condSkillLv"].as_i64().unwrap_or(i64::MAX))),
        "Grand level or skill qualification"
    );
    Ok((target, graph))
}
fn snapshot(master: &Value, tables: &Value, target: &Value, gid: i64, at: i64) -> Result<Value> {
    let mut row = json!({});
    for key in [
        "lv",
        "exp",
        "hp",
        "atk",
        "adjustHp",
        "adjustAtk",
        "limitCount",
        "exceedCount",
        "skillLv1",
        "skillLv2",
        "skillLv3",
        "userId",
        "svtId",
        "battleVoice",
        "commandCardLimitCount",
        "dispLimitCount",
        "iconLimitCount",
        "imageLimitCount",
        "portraitLimitCount",
        "transformVal",
    ] {
        row[key] = target[key].clone();
    }
    for(key,value)in json!({"userSvtId":target["id"],"grandGraphId":gid,"grandSvt":1,"updatedAt":at,"treasureDeviceId":0,"treasureDeviceLv":target["treasureDeviceLv1"],"skillId1":0,"skillId2":0,"skillId3":0,"classPassive":[],"appendPassiveSkill":[],"afterTransformSvtInfo":null,"imagePartsGroupInfo":[],"isSetClassBoardBaseIds":[],"randomLimitCountTargets":[],"eventSvtPoint":0,"script":{"isSetClassBoardBaseIds":[]},"equipTarget1":null,"equipTarget2":null,"equipTarget3":null}).as_object().context("Grand snapshot")? {row[key]=value.clone();}
    if let Some(unlock) =
        list(tables, "userSvtAppendPassiveSkill").find(|r| r["svtId"] == target["svtId"])
    {
        let levels =
            list(tables, "userSvtAppendPassiveSkillLv").find(|r| r["userSvtId"] == target["id"]);
        let mut values = Vec::new();
        for num in unlock["unlockNums"]
            .as_array()
            .context("Grand append unlocks")?
        {
            let mapping = list(master, "mstSvtAppendPassiveSkill")
                .find(|r| r["svtId"] == target["svtId"] && r["num"] == *num)
                .context("Grand append mapping")?;
            let level = levels
                .and_then(|r| {
                    r["appendPassiveSkillNums"]
                        .as_array()
                        .and_then(|nums| nums.iter().position(|n| n == num))
                        .map(|index| r["appendPassiveSkillLvs"][index].clone())
                })
                .unwrap_or(json!(1));
            values.push(json!({"skillId":mapping["skillId"],"skillLv":level}));
        }
        row["appendPassiveSkill"] = json!(values);
    }
    row["commandCardParam"] = list(tables, "userSvtCommandCard")
        .find(|r| r["svtId"] == target["svtId"])
        .map_or(json!([0, 0, 0, 0, 0]), |r| r["commandCardParam"].clone());
    row["commandCode"] = json!([]);
    if let Some(codes) = list(tables, "userSvtCommandCode").find(|r| r["svtId"] == target["svtId"])
    {
        for (idx, id) in codes["userCommandCodeIds"]
            .as_array()
            .context("Grand command slots")?
            .iter()
            .enumerate()
        {
            if id.as_i64().is_some_and(|v| v > 0) {
                let code = list(tables, "userCommandCode")
                    .find(|r| r["id"] == *id && r["userId"] == target["userId"])
                    .context("Grand code owner")?;
                row["commandCode"].as_array_mut().context("Grand command projection")?.push(json!({"idx":idx,"userCommandCodeId":id,"commandCodeId":code["commandCodeId"]}));
            }
        }
    }
    Ok(row)
}
pub fn setup(
    master: &Value,
    tables: &mut Value,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let scope = tables["userGame"][0]["userId"].clone();
    let mut graphs = BTreeSet::new();
    for row in rows(tables, "userSvtGrand")? {
        ensure!(
            row["userId"] == scope && graphs.insert(n(row, "grandGraphId")?),
            "Grand row ownership/identity"
        );
    }
    if path == "/grand/SetupSvt" {
        let gid = number(fields, "grandGraphId")?;
        let id = number(fields, "userSvtId")?;
        ensure!(gid > 0 && id >= 0, "Grand selectors");
        let old = list(tables, "userSvtGrand")
            .find(|r| r["grandGraphId"] == gid)
            .cloned();
        inventory::unique_inventory(tables)?;
        let graph = list(master, "mstGrandGraph")
            .find(|r| r["id"] == gid)
            .context("Grand graph")?;
        let new = if id == 0 {
            ensure!(
                workshop::scalar(
                    master,
                    tables,
                    n(graph, "condType")?,
                    n(graph, "condTargetId")?,
                    n(graph, "condNum")?,
                    0
                )?,
                "Grand removal prerequisite"
            );
            None
        } else {
            let (target, _) = candidate(master, tables, gid, id)?;
            ensure!(
                !list(tables, "userSvtGrand")
                    .any(|r| r["grandGraphId"] != gid && r["svtId"] == target["svtId"]),
                "servant nominated to another graph"
            );
            if old.as_ref().is_some_and(|r| r["userSvtId"] == id) {
                return Ok(json!({}));
            }
            Some(snapshot(master, tables, target, gid, at)?)
        };
        if old.is_some() {
            class_board::spend(
                master,
                tables,
                &[json!({"itemIds":graph["removeItemIds"],"itemNums":graph["removeItemNums"]})],
                at,
            )?;
        }
        if let Some(new) = new {
            if let Some(row) = rows_mut(tables, "userSvtGrand")?
                .iter_mut()
                .find(|r| r["grandGraphId"] == gid)
            {
                *row = new;
            } else {
                rows_mut(tables, "userSvtGrand")?.push(new);
            }
        } else {
            rows_mut(tables, "userSvtGrand")?.retain(|r| r["grandGraphId"] != gid);
        }
    } else {
        let infos = array_field(fields, "grandSvtEquipInfos")?;
        ensure!(infos.len() == 1, "one Grand equipment DTO required");
        let info = &infos[0];
        let gid = n(info, "grandGraphId")?;
        let selected = list(tables, "userSvtGrand")
            .find(|r| r["grandGraphId"] == gid && r["grandSvt"] == 1)
            .context("Grand nomination")?;
        let (target, _) = candidate(master, tables, gid, n(selected, "userSvtId")?)?;
        let ids = info["userSvtEquipIds"]
            .as_array()
            .context("Grand equipment list")?;
        let change = n(info, "equipTarget2SkillChange")?;
        ensure!(
            ids.len() <= 3
                && matches!(change, 0 | 1)
                && ids.iter().all(|v| v.as_i64().is_some_and(|v| v >= 0)),
            "Grand equipment selector"
        );
        let positives: Vec<_> = ids
            .iter()
            .filter(|v| v.as_i64().is_some_and(|v| v > 0))
            .collect();
        ensure!(
            positives
                .iter()
                .map(|v| v.to_string())
                .collect::<BTreeSet<_>>()
                .len()
                == positives.len(),
            "repeated Grand equipment"
        );
        let mut gear = Vec::new();
        for index in 0..3 {
            let id = ids.get(index).and_then(Value::as_i64).unwrap_or(0);
            if id == 0 {
                ensure!(
                    index != 1 || change == 0,
                    "Grand bond replacement requires second equipment"
                );
                gear.push(Value::Null);
                continue;
            }
            let ce = list(tables, "userSvt")
                .find(|r| r["id"] == id)
                .context("Grand equipment owner")?;
            ensure!(
                ce["userId"] == scope
                    && def(master, &ce["svtId"])?["type"] == 6
                    && matches!(n(ce, "status")?, 0 | 1 | 16 | 17),
                "Grand equipment must be owned CE"
            );
            if index == 1 {
                ensure!(
                    list(master, "mstFriendshipSvt")
                        .filter(|r| r["svtId"] == target["svtId"] && r["rank"] == 10)
                        .any(|r| list(master, "mstGift").any(|g| g["id"] == r["giftId"]
                            && g["type"] == 1
                            && g["objectId"] == ce["svtId"])),
                    "Grand second slot requires source bond CE"
                );
            }
            let mut ce = ce.clone();
            ce["userSvtId"] = json!(id);
            gear.push(ce);
        }
        let row = rows_mut(tables, "userSvtGrand")?
            .iter_mut()
            .find(|r| r["grandGraphId"] == gid)
            .context("Grand row")?;
        for (index, ce) in gear.into_iter().enumerate() {
            row[format!("equipTarget{}", index + 1)] = ce;
        }
        row["script"]["equipTarget2SkillChange"] = json!(change);
        row["updatedAt"] = json!(at);
    }
    Ok(json!({}))
}
