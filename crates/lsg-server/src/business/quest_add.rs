//! Native source-order QuestAdd selection with explicit unknown release gates.
use super::*;
fn int(row: &Value, field: &str) -> Result<i64> {
    row[field]
        .as_i64()
        .with_context(|| format!("integer QuestAdd {field}"))
}
fn seal(value: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(value)?))
}
pub(super) fn select(
    source: &[&Value],
    quest: i64,
    now: i64,
    mut common: impl FnMut(i64) -> Result<Option<bool>>,
) -> Result<Value> {
    ensure!(
        quest > 0 && now >= 0,
        "positive QuestAdd coordinates and clock required"
    );
    let mut possible = BTreeSet::from([None]);
    let mut active = Vec::new();
    let mut gates = BTreeMap::new();
    for (index, row) in source.iter().enumerate() {
        ensure!(
            row["questId"] == quest,
            "QuestAdd source coordinates differ"
        );
        for field in ["priority", "openedAt", "closedAt"] {
            ensure!(
                i32::try_from(int(row, field)?).is_ok(),
                "QuestAdd native integer range"
            );
        }
        let release = int(row, "commonReleaseId")?;
        ensure!(
            (0..=i32::MAX as i64).contains(&release),
            "QuestAdd release identity range"
        );
        if !(int(row, "startedAt")?..=int(row, "endedAt")?).contains(&now) {
            continue;
        }
        active.push(index);
        let priority = int(row, "priority")?;
        let replaces = |old: Option<usize>| {
            old.is_none_or(|i| {
                priority != 0 && priority > source[i]["priority"].as_i64().unwrap_or(0)
            })
        };
        if !possible.iter().any(|old| replaces(*old)) {
            continue;
        }
        let gate = if release == 0 {
            Some(true)
        } else {
            if let std::collections::btree_map::Entry::Vacant(entry) = gates.entry(release) {
                entry.insert(common(release)?);
            }
            gates[&release]
        };
        if gate == Some(false) {
            continue;
        }
        let selected: BTreeSet<_> = possible
            .iter()
            .map(|old| if replaces(*old) { Some(index) } else { *old })
            .collect();
        if gate == Some(true) {
            possible = selected;
        } else {
            possible.extend(selected);
        }
    }
    let resolved = possible.len() == 1;
    let winner = if resolved {
        possible.first().copied().flatten()
    } else {
        None
    };
    let selected = winner.map(|i| source[i]);
    let source_sha = seal(&json!(source))?;
    let mut proof = json!({"format":"saved-quest-add-selection-v1","quest_id":quest,"checked_at":now,
        "rows_sha256":source_sha,"source_sha256":source_sha,
        "status":if !resolved {"unknown"} else if selected.is_some() {"override"} else {"base"},
        "selected_row":selected,"selected_row_sha256":selected.map(seal).transpose()?,
        "active_row_indices":active,"possible_row_indices":possible.iter().flatten().copied().collect::<Vec<_>>(),
        "base_possible":possible.contains(&None),"common_release_results":gates.into_iter().map(|(k,v)|(k.to_string(),v)).collect::<BTreeMap<_,_>>(),
        "native_method":19954,"active_interval":"inclusive"});
    proof["selection_sha256"] = json!(seal(&proof)?);
    Ok(proof)
}
