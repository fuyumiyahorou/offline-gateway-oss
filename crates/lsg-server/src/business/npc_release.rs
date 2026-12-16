use super::*;
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
pub(super) fn quest(
    master: &Value,
    tables: &Value,
    target: i64,
    phase: i64,
    at: i64,
) -> Result<bool> {
    let Some(row) = list(tables, "userQuest").find(|r| r["questId"] == target) else {
        return Ok(false);
    };
    ensure!(
        row["userId"] == tables["userGame"][0]["userId"],
        "NPC release quest owner differs"
    );
    if let Some(def) = list(master, "mstQuest").find(|r| r["id"] == target)
        && def["afterClear"] == 4
    {
        let last = row["lastStartedAt"]
            .as_i64()
            .context("resetting quest clock")?;
        let mut interval = def["intervalHours"]
            .as_i64()
            .context("resetting quest interval")?;
        let candidates: Vec<_> = list(master, "mstQuestAdd")
            .filter(|r| r["questId"] == target)
            .collect();
        let mut possible = BTreeSet::from([None]);
        for (index, candidate) in candidates.iter().enumerate() {
            if !(int(candidate, "startedAt")?..=int(candidate, "endedAt")?).contains(&at) {
                continue;
            }
            let priority = int(candidate, "priority")?;
            let replace = |old: Option<usize>| {
                old.is_none_or(|i| priority != 0 && priority > n(candidates[i], "priority"))
            };
            if !possible.iter().any(|old| replace(*old)) {
                continue;
            }
            let release = int(candidate, "commonReleaseId")?;
            let gate = if release == 0 {
                Some(true)
            } else {
                common_value(master, tables, release, at)?
            };
            if gate == Some(false) {
                continue;
            }
            let selected: BTreeSet<_> = possible
                .iter()
                .map(|old| if replace(*old) { Some(index) } else { *old })
                .collect();
            if gate == Some(true) {
                possible = selected;
            } else {
                possible.extend(selected);
            }
        }
        ensure!(
            possible.len() == 1,
            "NPC resetting quest interval override is unresolved"
        );
        if let Some(index) = possible.into_iter().next().flatten() {
            interval = int(candidates[index], "intervalHours")?;
        }
        ensure!(interval >= 0, "negative quest interval");
        if at >= last + interval * 3600 {
            return Ok(false);
        }
    }
    Ok(n(row, "status") & 2 == 0
        && if phase > 0 {
            n(row, "questPhase") >= phase
        } else {
            n(row, "clearNum") > 0
        })
}
pub(super) fn common(master: &Value, tables: &Value, target: i64, at: i64) -> Result<bool> {
    common_value(master, tables, target, at)?.context("unsupported NPC common release atom")
}
fn int(row: &Value, field: &str) -> Result<i64> {
    row[field]
        .as_i64()
        .with_context(|| format!("NPC integer {field} required"))
}
fn common_value(master: &Value, tables: &Value, target: i64, at: i64) -> Result<Option<bool>> {
    let mut groups: BTreeMap<i64, Vec<bool>> = BTreeMap::new();
    for row in list(master, "mstCommonRelease").filter(|r| r["id"] == target) {
        let kind = n(row, "condType");
        let number = n(row, "condNum");
        let value = match kind {
            12 => at >= number,
            228 => at < number,
            1 | 36 | 46 | 47 => {
                if !(if [46, 47].contains(&kind) {
                    number > 0
                } else {
                    number == 0
                }) {
                    return Ok(None);
                }
                let value = quest(
                    master,
                    tables,
                    n(row, "condId"),
                    if [46, 47].contains(&kind) { number } else { 0 },
                    at,
                )?;
                if [36, 47].contains(&kind) {
                    !value
                } else {
                    value
                }
            }
            _ => return Ok(None),
        };
        groups.entry(n(row, "condGroup")).or_default().push(value);
    }
    ensure!(!groups.is_empty(), "NPC common release definition absent");
    Ok(Some(groups.values().any(|g| g.iter().all(|v| *v))))
}

pub fn evaluate(master: &Value, tables: &Value, wrapper: &Value, at: i64) -> Result<bool> {
    let rules: Vec<_> = list(master, "npcFollowerRelease")
        .filter(|r| {
            r["id"] == wrapper["id"]
                && r["questId"] == wrapper["questId"]
                && r["questPhase"] == wrapper["questPhase"]
        })
        .collect();
    ensure!(rules.len() <= 1, "duplicate NPC release predicate");
    let Some(row) = rules.first() else {
        return Ok(true);
    };
    let kind = n(row, "condType");
    let target = n(row, "condTargetId");
    let number = n(row, "condValue");
    Ok(match kind {
        0 => true,
        1 | 36 => {
            ensure!(number == 0, "NPC clear predicate value");
            let value = quest(master, tables, target, 0, at)?;
            if kind == 36 { !value } else { value }
        }
        92 => false,
        101 | 102 => {
            ensure!(
                list(tables, "userQuestRoute")
                    .all(|r| r["userId"] == tables["userGame"][0]["userId"]),
                "NPC route history owner differs"
            );
            let value = list(tables, "userQuestRoute")
                .any(|r| r["questId"] == target && r["routeId"] == number);
            if kind == 102 { !value } else { value }
        }
        113 => common(master, tables, target, at)?,
        _ => bail!("unsupported NPC release predicate"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Value, Value) {
        (
            json!({"mstQuest":[{"id":7,"afterClear":4,"intervalHours":24}],
            "mstQuestAdd":[],"mstCommonRelease":[]}),
            json!({"userGame":[{"userId":1}],"userQuest":[{"userId":1,"questId":7,
            "lastStartedAt":100,"status":0,"questPhase":3,"clearNum":1}]}),
        )
    }

    fn candidate(priority: i64, interval: i64, release: i64) -> Value {
        json!({"questId":7,"priority":priority,"commonReleaseId":release,
            "startedAt":200,"endedAt":3700,"openedAt":0,"closedAt":0,"intervalHours":interval})
    }

    #[test]
    fn resetting_interval_uses_native_priority_and_inclusive_window() -> Result<()> {
        let (mut master, tables) = fixture();
        master["mstQuestAdd"] =
            json!([candidate(1, 1, 0), candidate(1, 24, 0), candidate(0, 24, 0)]);
        assert!(quest(&master, &tables, 7, 0, 3699)?);
        assert!(!quest(&master, &tables, 7, 0, 3700)?);
        assert!(quest(&master, &tables, 7, 0, 3701)?);
        master["mstQuestAdd"][1]["priority"] = json!(2);
        assert!(quest(&master, &tables, 7, 0, 3700)?);
        Ok(())
    }

    #[test]
    fn unknown_gate_can_be_resolved_by_later_dominating_candidate() -> Result<()> {
        let (mut master, tables) = fixture();
        master["mstCommonRelease"] = json!([{"id":99,"condType":999,"condNum":0,"condGroup":1}]);
        master["mstQuestAdd"] = json!([candidate(1, 1, 99)]);
        assert!(quest(&master, &tables, 7, 0, 3700).is_err());
        rows_mut(&mut master, "mstQuestAdd")?.push(candidate(2, 24, 0));
        assert!(quest(&master, &tables, 7, 0, 3700)?);
        // A dominated unknown gate has no effect and is never evaluated.
        rows_mut(&mut master, "mstQuestAdd")?.push(candidate(0, 1, 123456));
        assert!(quest(&master, &tables, 7, 0, 3700)?);
        Ok(())
    }

    #[test]
    fn route_predicate_rejects_foreign_history_even_when_not_matching() -> Result<()> {
        let (mut master, mut tables) = fixture();
        let wrapper = json!({"id":9,"questId":8,"questPhase":1});
        master["npcFollowerRelease"] = json!([{"id":9,"questId":8,"questPhase":1,
            "condType":101,"condTargetId":7,"condValue":2}]);
        tables["userQuestRoute"] = json!([{"userId":1,"questId":7,"routeId":2}]);
        assert!(evaluate(&master, &tables, &wrapper, 3700)?);
        rows_mut(&mut tables, "userQuestRoute")?.push(json!({"userId":2,"questId":99,"routeId":1}));
        assert!(evaluate(&master, &tables, &wrapper, 3700).is_err());
        Ok(())
    }
}
