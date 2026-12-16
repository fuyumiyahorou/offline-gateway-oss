//! A21.5 native 2.139.3 keyed and positional result snapshot consumers.
use super::*;
fn references(value: &Value, out: &mut BTreeSet<i64>) {
    match value {
        Value::Object(map) => {
            if let Some(id) = map.get("userSvtId").and_then(Value::as_i64) {
                out.insert(id);
                if let Some(ids) = map.get("userSvtEquipIds").and_then(Value::as_array) {
                    out.extend(ids.iter().filter_map(Value::as_i64));
                }
            }
            for value in map.values() {
                references(value, out);
            }
        }
        Value::Array(values) => {
            for value in values {
                references(value, out);
            }
        }
        _ => {}
    }
}
pub(super) fn project(success: &mut Value, after: &Value, battle: &Value) -> Result<()> {
    let old_cards = rows(success, "oldUserSvt")?;
    let old_collections = rows(success, "oldUserSvtCollection")?;
    let old_quests = rows(success, "oldUserQuest")?;
    let mut participants = BTreeSet::new();
    references(&success["myDeck"], &mut participants);
    for (name, value) in battle["battleInfo"]
        .as_object()
        .context("snapshot battle info")?
    {
        if name.to_ascii_lowercase().contains("mydeck") {
            references(value, &mut participants);
        }
    }
    let current_cards: BTreeMap<_, _> = rows(after, "userSvt")?
        .iter()
        .filter_map(|r| Some((r["id"].as_i64()?, r)))
        .collect();
    let old_ids: BTreeSet<_> = old_cards.iter().filter_map(|r| r["id"].as_i64()).collect();
    let mut related: BTreeSet<_> = old_cards
        .iter()
        .filter(|r| {
            r["id"]
                .as_i64()
                .is_some_and(|id| participants.contains(&id))
        })
        .filter_map(|r| r["svtId"].as_i64())
        .collect();
    related.extend(
        current_cards
            .iter()
            .filter(|(id, _)| !old_ids.contains(id))
            .filter_map(|(_, r)| r["svtId"].as_i64()),
    );
    let current_collections: BTreeMap<_, _> = rows(after, "userSvtCollection")?
        .iter()
        .filter_map(|r| Some((r["svtId"].as_i64()?, r)))
        .collect();
    related.extend(
        old_collections
            .iter()
            .filter(|r| {
                r["svtId"]
                    .as_i64()
                    .is_some_and(|id| current_collections.get(&id) != Some(r))
            })
            .filter_map(|r| r["svtId"].as_i64()),
    );
    for name in [
        "rewardInfos",
        "resultDropInfos",
        "friendshipRewardInfos",
        "getJoinSvts",
    ] {
        for row in success[name].as_array().into_iter().flatten() {
            if row["type"] == 1
                && let Some(id) = row["objectId"].as_i64().filter(|id| *id != 0)
            {
                related.insert(id);
            }
            if let Some(id) = row["svtId"].as_i64().filter(|id| *id != 0) {
                related.insert(id);
            }
            if let Some(row) = row["userSvtId"]
                .as_i64()
                .and_then(|id| current_cards.get(&id))
                && let Some(id) = row["svtId"].as_i64()
            {
                related.insert(id);
            }
        }
    }
    let mut retained: BTreeSet<_> = old_cards
        .iter()
        .filter(|r| {
            r["id"].as_i64().is_some_and(|id| {
                participants.contains(&id)
                    || related.contains(&r["svtId"].as_i64().unwrap_or(-1))
                    || current_cards.get(&id) != Some(r)
            })
        })
        .filter_map(|r| r["id"].as_i64())
        .collect();
    if let Some(first) = old_cards.first() {
        retained.insert(first["id"].as_i64().context("first native old card")?);
    }
    let cards: Vec<_> = old_cards
        .iter()
        .filter(|r| r["id"].as_i64().is_some_and(|id| retained.contains(&id)))
        .cloned()
        .collect();
    let mut retained: BTreeSet<_> = old_collections
        .iter()
        .filter_map(|r| {
            let id = r["svtId"].as_i64()?;
            (related.contains(&id) || current_collections.get(&id).copied() != Some(r))
                .then_some(id)
        })
        .collect();
    for row in old_collections {
        if retained.len() >= old_collections.len().min(2) {
            break;
        }
        retained.insert(
            row["svtId"]
                .as_i64()
                .context("native old collection identity")?,
        );
    }
    let collections: Vec<_> = old_collections
        .iter()
        .filter(|r| r["svtId"].as_i64().is_some_and(|id| retained.contains(&id)))
        .cloned()
        .collect();
    let current_quests: BTreeMap<_, _> = rows(after, "userQuest")?
        .iter()
        .filter_map(|r| Some((r["questId"].as_i64()?, r)))
        .collect();
    let mut quests: Vec<_> = old_quests
        .iter()
        .filter(|r| r["questId"] == battle["questId"])
        .cloned()
        .collect();
    ensure!(
        quests.len() == 1,
        "one pre-battle selected quest snapshot required"
    );
    quests.extend(
        old_quests
            .iter()
            .filter(|r| {
                r["questId"] != battle["questId"]
                    && r["questId"]
                        .as_i64()
                        .is_some_and(|id| current_quests.get(&id) != Some(r))
            })
            .cloned(),
    );
    success["oldUserSvt"] = json!(cards);
    success["oldUserSvtCollection"] = json!(collections);
    success["oldUserQuest"] = json!(quests);
    Ok(())
}
