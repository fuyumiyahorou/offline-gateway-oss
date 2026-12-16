//! Source-bound ORT roster reset; no battle mechanism code or quest rewinding.
use super::training::{list, n};
use super::*;
pub const ROUTES: &[&str] = &["/event/resetDataLostBattle"];
const MODEL_SHA256: &str = "5ebb3a2a314c8ca0cb79c6711419e82a411b16096094fa81556f2e7c86bed3ac";
pub fn load(path: &std::path::Path) -> Result<Value> {
    let bytes = std::fs::read(path)?;
    ensure!(
        digest(&bytes) == MODEL_SHA256,
        "ORT reset formal source model differs"
    );
    Ok(serde_json::from_slice(&bytes)?)
}
pub fn reset(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    stage: &Value,
    model: &Value,
    at: i64,
) -> Result<Value> {
    full_routes::exact(fields, &["dataLostBattleId", "idx"], &[])?;
    let id = number(fields, "dataLostBattleId")?;
    let idx = number(fields, "idx")?;
    ensure!(
        (1..=i32::MAX as i64).contains(&id)
            && (1..=i32::MAX as i64).contains(&idx)
            && at > 0
            && stage["signed_up"] == true
            && stage["completed"] == true
            && rows(tables, "battle")?.is_empty(),
        "completed idle ORT reset account/coordinate required"
    );
    let defs: Vec<_> = list(master, "mstEventDataLostBattle")
        .filter(|r| r["id"] == id)
        .collect();
    let resets: Vec<_> = list(master, "mstEventDataLostBattleReset")
        .filter(|r| r["dataLostBattleId"] == id && r["idx"] == idx)
        .collect();
    ensure!(
        defs.len() == 1
            && resets.len() == 1
            && list(&model["formal_configuration"], "mstEventDataLostBattle").any(|r| r == defs[0])
            && list(
                &model["formal_configuration"],
                "mstEventDataLostBattleReset"
            )
            .any(|r| r == resets[0]),
        "ORT reset formal declaration differs"
    );
    let definition = defs[0];
    let release_id = n(resets[0], "commonReleaseId")?;
    let rules: Vec<_> = list(master, "mstCommonRelease")
        .filter(|r| r["id"] == release_id)
        .collect();
    let declared: Vec<_> = list(model, "reset_release_rows")
        .filter(|r| r["id"] == release_id)
        .collect();
    ensure!(
        !rules.is_empty() && rules == declared,
        "ORT reset release source differs"
    );
    let scope = &tables["userGame"][0]["userId"];
    let mut progress = BTreeSet::new();
    for row in rows(tables, "userQuest")? {
        ensure!(
            row["userId"] == *scope && progress.insert(n(row, "questId")?),
            "ORT reset owned unique progress required"
        );
    }
    if tables["userGame"][0]["syntheticTestAccount"] != true {
        ensure!(
            rules
                .iter()
                .filter(|r| matches!(r["condType"].as_i64(), Some(1 | 36 | 46 | 47)))
                .all(|r| r["condId"].as_i64().is_some_and(|q| progress.contains(&q))),
            "ORT retained reset history incomplete"
        );
    }
    let mut groups: BTreeMap<i64, Vec<bool>> = BTreeMap::new();
    for rule in rules {
        let kind = n(rule, "condType")?;
        let number = n(rule, "condNum")?;
        let admitted = match kind {
            12 => at >= number,
            228 => at < number,
            1 | 36 | 46 | 47 => {
                ensure!(
                    if matches!(kind, 46 | 47) {
                        number > 0
                    } else {
                        number == 0
                    },
                    "ORT reset native quest gate operand"
                );
                let cleared = npc_release::quest(
                    master,
                    tables,
                    n(rule, "condId")?,
                    if matches!(kind, 46 | 47) { number } else { 0 },
                    at,
                )?;
                if matches!(kind, 36 | 47) {
                    !cleared
                } else {
                    cleared
                }
            }
            _ => bail!("unsupported ORT checkpoint release predicate"),
        };
        groups
            .entry(n(rule, "condGroup")?)
            .or_default()
            .push(admitted);
    }
    ensure!(
        groups.values().any(|g| g.iter().all(|v| *v)),
        "ORT reset checkpoint condition is not satisfied"
    );
    let states: Vec<_> = rows(tables, "userEventDataLost")?
        .iter()
        .filter(|r| r["dataLostBattleId"] == id)
        .collect();
    ensure!(states.len() <= 1, "ORT account row duplicated");
    if let Some(before) = states.first() {
        let keys: BTreeSet<_> = before
            .as_object()
            .context("ORT native state")?
            .keys()
            .map(String::as_str)
            .collect();
        ensure!(
            keys == BTreeSet::from([
                "userId",
                "dataLostBattleId",
                "eventId",
                "dataLostSvtInfo",
                "restartSvtInfo",
                "createdAt",
                "updatedAt"
            ]) && before["userId"] == *scope
                && before["eventId"] == definition["eventId"],
            "ORT row scope/schema/event differs"
        );
        for key in ["createdAt", "updatedAt"] {
            ensure!(n(before, key)? >= 0, "ORT row timestamp invalid");
        }
        for (key, value) in before["dataLostSvtInfo"]
            .as_object()
            .context("ORT lost dictionary")?
        {
            let q = key.parse::<i64>()?;
            ensure!(
                q > 0
                    && key == &q.to_string()
                    && value.as_array().is_some_and(|a| a.iter().all(|v| v
                        .as_i64()
                        .is_some_and(|i| (1..=i32::MAX as i64).contains(&i)))),
                "ORT loss groups require quest IDs and master arrays"
            );
        }
        for (key, value) in before["restartSvtInfo"]
            .as_object()
            .context("ORT restart dictionary")?
        {
            let sid = key.parse::<i64>()?;
            ensure!(
                sid > 0
                    && key == &sid.to_string()
                    && value
                        .as_i64()
                        .is_some_and(|i| (0..=i32::MAX as i64).contains(&i)),
                "ORT retry dictionary native counters"
            );
        }
        let state = rows_mut(tables, "userEventDataLost")?
            .iter_mut()
            .find(|r| r["dataLostBattleId"] == id)
            .context("ORT reset state")?;
        state["dataLostSvtInfo"] = json!({});
        state["restartSvtInfo"] = json!({});
        state["updatedAt"] = json!(at);
    }
    Ok(json!({}))
}
