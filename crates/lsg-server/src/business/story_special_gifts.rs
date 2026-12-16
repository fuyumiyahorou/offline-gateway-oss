//! Source C3 costume, Mystic Code and permanent-servant gift transformations.
use super::*;
type Proposal = (Value, BTreeMap<String, i64>, Vec<Value>, Value);
fn n(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("story gift integer {key}"))
}
fn hash(v: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(v)?))
}
pub fn apply(
    master: &Value,
    mut after: Value,
    mut counts: BTreeMap<String, i64>,
    key: (i64, i64),
    gifts: &[Value],
    at: i64,
) -> Result<Proposal> {
    let mut remaining = Vec::new();
    let mut rights = Vec::new();
    let mut equipment = Vec::new();
    let mut servants = Vec::new();
    if !gifts
        .iter()
        .any(|g| matches!(g["type"].as_i64(), Some(5 | 7 | 9 | 10)))
    {
        return Ok((
            after,
            counts,
            gifts.to_vec(),
            json!({"costume_rights":null,"progress_gifts":null}),
        ));
    }
    let scope = n(&after["userGame"][0], "userId")?;
    ensure!(
        rows(&after, "userGame")?.len() == 1
            && rows(&after, "tblUserGame")?.len() == 1
            && after["tblUserGame"][0]["userId"] == scope,
        "story gift account owner"
    );
    let war = quest_war::war(master, key.0)?.context("story gift chapter")?;
    ensure!(
        historical::family(master, key.0).is_some()
            || (301..=311).contains(&war)
            || (400..=407).contains(&war)
            || [500, 501, 503, 9128, 9135].contains(&war),
        "C3 special gifts outside exact chapter scope"
    );
    let quests: Vec<_> = rows(master, "mstQuest")?
        .iter()
        .filter(|r| r["id"] == key.0)
        .collect();
    let phases: Vec<_> = rows(master, "mstQuestPhase")?
        .iter()
        .filter(|r| r["questId"] == key.0)
        .collect();
    ensure!(
        quests.len() == 1 && phases.iter().any(|r| r["phase"] == key.1),
        "unique story reward phase"
    );
    let last = phases
        .iter()
        .filter_map(|r| r["phase"].as_i64())
        .max()
        .context("story final phase")?;
    let mut ids = BTreeSet::new();
    for row in &phases {
        if row["phase"] == key.1 {
            ids.insert(n(row, "giftId")?);
        }
    }
    if key.1 == last {
        ids.insert(n(quests[0], "giftId")?);
    }
    let mut declared = Vec::new();
    for id in ids {
        declared.extend(pack::group(master, "mstGift", id)?);
    }
    let mut costume_targets = BTreeSet::new();
    let mut progress_targets = BTreeSet::new();
    for gift in gifts
        .iter()
        .filter(|g| matches!(g["type"].as_i64(), Some(5 | 7 | 9 | 10)))
    {
        let kind = n(gift, "type")?;
        let target = n(gift, "objectId")?;
        ensure!(
            declared.contains(gift) && gift["num"] == 1 && gift["limitCount"] == 0,
            "exact canonical story special gift required"
        );
        if [9, 10].contains(&kind) {
            let (sid, cid) = (target / 100, target % 100);
            ensure!(
                matches!(gift["lv"].as_i64(), Some(0 | 1))
                    && target > 0
                    && cid > 0
                    && rows(master, "mstSvtCostume")?
                        .iter()
                        .filter(|r| r["svtId"] == sid && r["id"] == cid)
                        .count()
                        == 1
                    && costume_targets.insert(target),
                "duplicate or missing story costume target"
            );
        } else {
            ensure!(
                gift["lv"] == 1 && progress_targets.insert((kind, target)),
                "single level1 story progress gift required"
            );
            if kind == 5 {
                ensure!(
                    rows(master, "mstEquip")?
                        .iter()
                        .filter(|r| r["id"] == target)
                        .count()
                        == 1,
                    "missing story Mystic Code"
                );
            } else {
                let targets: Vec<_> = rows(master, "mstSvt")?
                    .iter()
                    .filter(|r| r["id"] == target)
                    .collect();
                ensure!(
                    targets.len() == 1 && targets[0]["type"] == 1,
                    "permanent story servant must be ordinary playable"
                );
            }
        }
    }
    for gift in gifts
        .iter()
        .filter(|g| matches!(g["type"].as_i64(), Some(9 | 10)))
    {
        let target = n(gift, "objectId")?;
        let (sid, cid) = (target / 100, target % 100);
        let collections: Vec<_> = rows(&after, "userSvtCollection")?
            .iter()
            .filter(|r| r["svtId"] == sid)
            .collect();
        ensure!(
            collections.len() <= 1 && collections.iter().all(|r| r["userId"] == scope),
            "story costume collection owner"
        );
        let ids = collections
            .first()
            .and_then(|r| r["costumeIds"].as_array())
            .cloned()
            .unwrap_or_default();
        let have = ids
            .iter()
            .any(|v| v.as_i64().is_some_and(|v| v.unsigned_abs() == cid as u64));
        let already = if gift["type"] == 10 {
            ids.contains(&json!(cid))
        } else {
            have
        };
        let mut detail = if have {
            json!({"svt_id":sid,"costume_id":cid,"opening_right_only":true,"servant_granted":false})
        } else {
            workshop::grant_costume_right(master, &mut after, scope, target, at)?
        };
        if gift["type"] == 10 {
            if !already {
                let row = rows_mut(&mut after, "userSvtCollection")?
                    .iter_mut()
                    .find(|r| r["svtId"] == sid)
                    .context("story costume collection")?;
                rows_mut(row, "costumeIds")?.retain(|v| *v != json!(-cid));
                rows_mut(row, "costumeIds")?.push(json!(cid));
                row["updatedAt"] = json!(at);
            }
            detail["opening_right_only"] = json!(false);
        }
        detail["gift"] = gift.clone();
        detail["gift_sha256"] = json!(hash(gift)?);
        detail["already_owned"] = json!(already);
        detail["granted"] = json!(!already);
        rights.push(detail);
    }
    for gift in gifts
        .iter()
        .filter(|g| !matches!(g["type"].as_i64(), Some(9 | 10)))
    {
        if gift["type"] == 5 {
            let target = n(gift, "objectId")?;
            let owned: Vec<_> = rows(&after, "userEquip")?
                .iter()
                .filter(|r| r["equipId"] == target)
                .collect();
            ensure!(
                owned.len() <= 1 && owned.iter().all(|r| r["userId"] == scope),
                "story Mystic Code owner"
            );
            let already = !owned.is_empty();
            let mut detail = if let Some(row) = owned.first() {
                json!({"mystic_code":row})
            } else {
                workshop::grant_master_equipment(
                    master,
                    &mut after,
                    &mut counts,
                    scope,
                    target,
                    at,
                )?
            };
            detail["gift"] = gift.clone();
            detail["gift_sha256"] = json!(hash(gift)?);
            detail["already_owned"] = json!(already);
            detail["granted"] = json!(!already);
            equipment.push(detail);
        } else if gift["type"] == 7 {
            let mut normalized = gift.clone();
            normalized["type"] = json!(1);
            remaining.push(normalized.clone());
            servants.push(json!({"original_gift":gift,"normalized_gift":normalized,"original_gift_sha256":hash(gift)?,"offline_rule":"offline-c3-permanent-story-servant-present-v1","original_event_join_transaction_claimed":false,"training_granted":false}));
        } else {
            remaining.push(gift.clone());
        }
    }
    let costume = if rights.is_empty() {
        Value::Null
    } else {
        json!({"version":"offline-c3-story-costume-gifts-v1","rights":rights,"appearance_changed":false,"owned_stats_changed":false,"duplicate_compensation_granted":false,"official_server_transaction_verified":false})
    };
    let progress = if equipment.is_empty() && servants.is_empty() {
        Value::Null
    } else {
        json!({"version":"offline-c3-declared-progress-gifts-v1","mystic_equipment":equipment,"permanent_servant_presents":servants,"duplicate_equipment_compensation_granted":false,"existing_equipment_progress_preserved":true,"official_server_transaction_verified":false})
    };
    Ok((
        after,
        counts,
        remaining,
        json!({"costume_rights":costume,"progress_gifts":progress}),
    ))
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("story gift header")??)?;
    let mut cases = 0;
    let mut rejected = 0;
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        let counters = serde_json::from_value(case["counters"].clone())?;
        let gifts = rows(&case, "gifts")?;
        let result = apply(
            &header["master"],
            case["tables"].clone(),
            counters,
            (n(&case, "quest")?, n(&case, "phase")?),
            gifts,
            n(&case, "at")?,
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected story gift rejection");
            rejected += 1;
        } else {
            let (after, counts, remaining, detail) = result?;
            let actual =
                json!({"tables":after,"counters":counts,"gifts":remaining,"detail":detail});
            ensure!(
                actual == case["expected"],
                "story special gift mismatch {}",
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        cases += 1;
    }
    ensure!(cases > 0, "story gift vectors required");
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"full_story_delivery_verified":false}),
    )
}
