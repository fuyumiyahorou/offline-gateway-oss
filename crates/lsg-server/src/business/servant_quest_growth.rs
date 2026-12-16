//! Quest clear progress resolves upgraded abilities without granting training levels.
use super::*;
fn n(v: &Value, key: &str) -> Result<i64> {
    v[key]
        .as_i64()
        .with_context(|| format!("servant growth integer {key}"))
}
fn abilities(
    party: &battle_party::Party<'_>,
    owned: &Value,
    tables: &Value,
    at: i64,
) -> Result<Value> {
    let mut result = json!({});
    for (table, slots, field) in [
        ("mstSvtSkill", &[1, 2, 3][..], "skillId"),
        ("mstSvtTreasureDevice", &[1][..], "treasureDeviceId"),
    ] {
        for slot in slots {
            let selected = party.selected(table, owned, tables, at, *slot, false)?;
            result[format!("{field}{slot}")]=selected.map(|r| json!({"id":r[field],"priority":r["priority"],"strengthStatus":r.get("strengthStatus").unwrap_or(&json!(0)),"condQuestId":r.get("condQuestId").unwrap_or(&json!(0)),"condQuestPhase":r.get("condQuestPhase").unwrap_or(&json!(0))})).unwrap_or(Value::Null);
        }
    }
    Ok(result)
}
pub fn apply(
    master: &Value,
    before: &Value,
    after: &Value,
    key: (i64, i64),
    at: i64,
    pin: &str,
) -> Result<(Value, Value)> {
    let mut proposed = after.clone();
    let detail = apply_staged(master, before, &mut proposed, key, at, pin)?;
    Ok((proposed, detail))
}

/// The caller owns the unpublished transaction and discards it on any error.
pub(super) fn apply_staged(
    master: &Value,
    before: &Value,
    proposed: &mut Value,
    key: (i64, i64),
    at: i64,
    pin: &str,
) -> Result<Value> {
    let after = &*proposed;
    let scope = n(&after["userGame"][0], "userId")?;
    ensure!(scope > 0, "positive growth owner");
    for t in [before, after] {
        for name in ["userGame", "tblUserGame"] {
            ensure!(
                rows(t, name)?.len() == 1 && n(&t[name][0], "userId")? == scope,
                "growth account owner"
            );
        }
    }
    let mut bindings = Vec::new();
    for table in ["mstSvtSkill", "mstSvtTreasureDevice"] {
        for row in rows(master, table)?
            .iter()
            .filter(|r| r["condQuestId"] == key.0)
        {
            bindings.push(json!({"table":table,"row":row}));
        }
    }
    let cleared = |t: &Value| -> Result<bool> {
        let selected: Vec<_> = rows(t, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == key.0)
            .collect();
        ensure!(selected.len() <= 1, "unique strengthening quest progress");
        match selected.first() {
            Some(row) => Ok(n(row, "clearNum")? > 0),
            None => Ok(false),
        }
    };
    let newly = cleared(after)? && !cleared(before)?;
    let mut changes = Vec::new();
    let mut cache_changes = Vec::new();
    if newly && !bindings.is_empty() {
        let party = battle_party::Party::new(master, pin);
        let targets: BTreeSet<_> = bindings
            .iter()
            .map(|b| n(&b["row"], "svtId"))
            .collect::<Result<_>>()?;
        let previous: BTreeMap<_, _> = ["userSvt", "userSvtStorage"]
            .into_iter()
            .map(|name| rows(before, name))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .map(|r| Ok((n(r, "id")?, r)))
            .collect::<Result<_>>()?;
        for name in ["userSvt", "userSvtStorage"] {
            for index in 0..rows(proposed, name)?.len() {
                let row = &proposed[name][index];
                let sid = n(row, "svtId")?;
                if !targets.contains(&sid) {
                    continue;
                }
                let id = n(row, "id")?;
                let old = previous
                    .get(&id)
                    .context("strengthening owned servant identity missing")?;
                ensure!(
                    old["svtId"] == sid && row["userId"] == scope,
                    "strengthening owned servant identity changed"
                );
                let prior = abilities(&party, old, before, at)?;
                let current = abilities(&party, row, proposed, at)?;
                let mut levels = json!({});
                for field in ["skillLv1", "skillLv2", "skillLv3", "treasureDeviceLv1"] {
                    levels[field] = row.get(field).context("saved trained level")?.clone();
                    ensure!(
                        old.get(field) == row.get(field),
                        "strengthening must retain trained levels"
                    );
                }
                proposed[name][index]["updatedAt"] = json!(at);
                changes.push(json!({"table":name,"userSvtId":id,"svtId":sid,"before":prior,"after":current,"trained_levels":levels}));
                for cache in ["userSvtLeader", "userSvtGrand", "userRecommendSupport"] {
                    if let Some(parents) = proposed[cache].as_array_mut() {
                        for parent in parents {
                            let target = if cache == "userRecommendSupport"
                                && parent.get("userSvtLeaderInfo").is_some()
                            {
                                &mut parent["userSvtLeaderInfo"]
                            } else {
                                parent
                            };
                            if target["userId"] != scope || target["userSvtId"] != id {
                                continue;
                            }
                            let mut edits = json!({});
                            for (field, selection) in
                                current.as_object().context("resolved abilities")?
                            {
                                let native = if field == "treasureDeviceId1" {
                                    "treasureDeviceId"
                                } else {
                                    field
                                };
                                if target.get(native).is_some() {
                                    let value = if selection.is_null() {
                                        json!(0)
                                    } else {
                                        selection["id"].clone()
                                    };
                                    target[native] = value.clone();
                                    edits[native] = value;
                                }
                            }
                            cache_changes
                                .push(json!({"table":cache,"userSvtId":id,"abilities":edits}));
                        }
                    }
                }
            }
        }
        for row in rows_mut(proposed, "userSvtCollection")? {
            if targets.contains(&n(row, "svtId")?) {
                ensure!(row["userId"] == scope, "strengthening collection owner");
                row["updatedAt"] = json!(at);
            }
        }
    }
    let mut detail = json!({"version":"offline-servant-quest-ability-unlock-v1","key":[key.0,key.1],"newly_cleared":newly,"master_bindings":bindings,"owned":changes,"support_cache_changes":cache_changes,"quest_progress_is_persistent_authority":true,"trained_levels_changed":false});
    detail["sha256"] = json!(digest(&lsg_crypto_codec::json_encode(&detail)?));
    Ok(detail)
}

pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("growth header")??)?;
    let mut cases = 0;
    let mut rejected = 0;
    let mut quests = BTreeSet::new();
    let mut bound = BTreeSet::new();
    let mut owned_changes = 0;
    let mut support_changes = 0;
    let mut selected_changes = 0;
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        quests.insert(n(&case, "quest")?);
        let mut before = header["slots"][n(&case, "slot")? as usize].clone();
        for (k, v) in case["before"]
            .as_object()
            .context("growth before overrides")?
        {
            before[k] = v.clone();
        }
        let mut after = before.clone();
        for (k, v) in case["after"]
            .as_object()
            .context("growth after overrides")?
        {
            after[k] = v.clone();
        }
        let result = apply(
            &header["master"],
            &before,
            &after,
            (n(&case, "quest")?, n(&case, "phase")?),
            n(&case, "at")?,
            header["source_master_sha256"]
                .as_str()
                .context("growth source pin")?,
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected growth rejection {cases}");
            rejected += 1;
        } else {
            let (proposed, detail) = result.with_context(|| format!("growth case {cases}"))?;
            if !rows(&detail, "master_bindings")?.is_empty() {
                bound.insert(n(&case, "quest")?);
            }
            owned_changes += rows(&detail, "owned")?.len();
            support_changes += rows(&detail, "support_cache_changes")?.len();
            for owned in rows(&detail, "owned")? {
                for field in ["skillId1", "skillId2", "skillId3", "treasureDeviceId1"] {
                    if owned["before"][field] != owned["after"][field] {
                        selected_changes += 1;
                    }
                }
            }
            let changed: Map<_, _> = proposed
                .as_object()
                .context("growth proposal")?
                .iter()
                .filter(|(k, v)| after.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let actual = json!({"changed":changed,"detail":detail});
            ensure!(
                actual == case["expected"],
                "growth mismatch {cases}: {}",
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        cases += 1;
    }
    ensure!(
        cases > 0 && rejected > 0,
        "growth positive and negative vectors required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"quests":quests.len(),"bound_quests":bound.len(),"owned_changes":owned_changes,"support_cache_changes":support_changes,"selected_ability_changes":selected_changes,"http_growth_verified":false}),
    )
}
