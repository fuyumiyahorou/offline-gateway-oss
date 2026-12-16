//! Versioned offline Starter milestones; no EXP, training or appearance grants.
use super::*;

pub(super) fn applies(key: (i64, i64)) -> bool {
    matches!(
        key,
        (1000008, 4)
            | (1000215, 3)
            | (1000404, 2)
            | (1000624, 1)
            | (1000631, 3)
            | (1000722, 1)
            | (1000822, 1)
    )
}
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("Starter growth integer {k}"))
}
fn one<'a>(
    master: &'a Value,
    table: &str,
    predicate: impl Fn(&Value) -> bool,
) -> Result<&'a Value> {
    let selected: Vec<_> = rows(master, table)?
        .iter()
        .filter(|r| predicate(r))
        .collect();
    ensure!(
        selected.len() == 1,
        "unique Starter milestone source {table}"
    );
    Ok(selected[0])
}
pub fn apply(
    master: &Value,
    tables: &Value,
    key: (i64, i64),
    at: i64,
) -> Result<(Value, Option<Value>)> {
    let first = key == (1000008, 4);
    let (field, value, war) = match key {
        (1000008, 4) => ("treasureDeviceLv1", 1, 0),
        (1000215, 3) => ("limitCount", 1, 102),
        (1000404, 2) => ("limitCount", 2, 104),
        (1000624, 1) => ("limitCount", 3, 106),
        (1000631, 3) => ("treasureDeviceLv1", 2, 106),
        (1000722, 1) => ("limitCount", 4, 107),
        (1000822, 1) => ("treasureDeviceLv1", 3, 108),
        _ => return Ok((tables.clone(), None)),
    };
    let mut refs = json!({});
    let mut limit = None;
    let first_source = if first {
        let r = one(master, "mstSvtTreasureDevice", |r| {
            r["svtId"] == 800100 && r["num"] == 1 && r["priority"] == 101
        })?;
        ensure!(
            r["treasureDeviceId"] == 800101
                && r["condQuestId"] == key.0
                && r["condQuestPhase"] == key.1
                && r["flag"] == 32,
            "first Starter NP source differs"
        );
        Some(r)
    } else {
        let q = one(master, "mstQuest", |r| r["id"] == key.0)?;
        let phase = one(master, "mstQuestPhase", |r| {
            r["questId"] == key.0 && r["phase"] == key.1
        })?;
        let spot = one(master, "mstSpot", |r| r["id"] == q["spotId"])?;
        ensure!(
            q["type"] == 1 && spot["warId"] == war,
            "Starter milestone chapter differs"
        );
        if [(1000215, 3), (1000722, 1), (1000822, 1)].contains(&key) {
            let w = one(master, "mstWar", |r| r["id"] == war)?;
            let last = rows(master, "mstQuestPhase")?
                .iter()
                .filter(|r| r["questId"] == key.0)
                .map(|r| n(r, "phase"))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .max()
                .context("Starter terminal phase")?;
            ensure!(
                w["lastQuestId"] == key.0 && last == key.1,
                "Starter terminal milestone source differs"
            );
        } else {
            let (chapter, section) = match key.0 {
                1000404 => (4, 4),
                1000624 => (6, 15),
                1000631 => (6, 17),
                _ => bail!("unknown Starter source section"),
            };
            ensure!(
                q["chapterId"] == chapter && q["chapterSubId"] == section,
                "Starter chapter section differs"
            );
        }
        refs = json!({"quest":q,"phase":phase,"spot":spot});
        if key == (1000404, 2) {
            let r = one(master, "mstSvtSkill", |r| {
                r["svtId"] == 800100 && r["num"] == 3 && r["priority"] == 1
            })?;
            ensure!(
                r["skillId"] == 133000 && r["condLimitCount"] == 2,
                "third Starter skill source differs"
            );
            refs["skill"] = r.clone();
        }
        if key == (1000624, 1) {
            let r = one(master, "mstSvtSkill", |r| {
                r["svtId"] == 800100 && r["num"] == 1 && r["priority"] == 2
            })?;
            ensure!(
                r["skillId"] == 236000
                    && r["condQuestId"] == key.0
                    && r["condQuestPhase"] == key.1
                    && r["condLimitCount"] == 3,
                "first Starter skill upgrade source differs"
            );
            refs["skill"] = r.clone();
        }
        if key == (1000631, 3) {
            let r = one(master, "mstSvtTreasureDevice", |r| {
                r["svtId"] == 800100 && r["num"] == 1 && r["priority"] == 104
            })?;
            ensure!(
                r["treasureDeviceId"] == 800104
                    && r["condQuestId"] == key.0
                    && r["condQuestPhase"] == key.1,
                "upgraded Starter NP source differs"
            );
            refs["np"] = r.clone();
        }
        if field == "limitCount" {
            let r = one(master, "mstSvtLimit", |r| {
                r["svtId"] == 800100 && r["limitCount"] == value
            })?;
            let (cap, rarity) = match value {
                1 => (40, 3),
                2 => (60, 3),
                3 => (70, 4),
                4 => (80, 4),
                _ => bail!("unknown Starter ascension"),
            };
            ensure!(
                r["lvMax"] == cap && r["rarity"] == rarity,
                "Starter cap or rarity differs"
            );
            limit = Some(r);
            refs["limit"] = r.clone();
        }
        None
    };
    let progress: Vec<_> = rows(tables, "userQuest")?
        .iter()
        .filter(|r| r["questId"] == key.0)
        .collect();
    ensure!(
        !progress.is_empty() && (first || progress.len() == 1),
        "Starter milestone progress missing or ambiguous"
    );
    ensure!(
        n(progress[0], "clearNum")? > 0 || n(progress[0], "questPhase")? >= key.1,
        "Starter source phase must be completed"
    );
    let owned: Vec<_> = rows(tables, "userSvt")?
        .iter()
        .enumerate()
        .filter(|(_, r)| r["svtId"] == 800100)
        .collect();
    let collected: Vec<_> = rows(tables, "userSvtCollection")?
        .iter()
        .enumerate()
        .filter(|(_, r)| r["svtId"] == 800100)
        .collect();
    ensure!(
        owned.len() == 1 && collected.len() == 1,
        "unique owned Starter and collection required"
    );
    let (index, target) = owned[0];
    let (collection_index, collection) = collected[0];
    ensure!(
        first || target["userId"] == collection["userId"],
        "Starter collection owner differs"
    );
    let before = n(target, field)?;
    ensure!(
        (0..=5).contains(&before),
        "saved Starter progression outside source range"
    );
    if before >= value {
        return Ok((tables.clone(), None));
    }
    let mut proposal = target.clone();
    proposal[field] = json!(value);
    let mut changes = json!({});
    if field == "treasureDeviceLv1" {
        ensure!(
            first || before >= value - 1,
            "Starter NP milestone requires prior level"
        );
        changes["treasureDeviceLv1"] = json!(n(collection, "treasureDeviceLv1")?.max(value));
    } else {
        let limit = limit.context("Starter ascension limit")?;
        ensure!(
            target["exceedCount"] == 0 && (1..=n(limit, "lvMax")?).contains(&n(target, "lv")?),
            "incompatible Starter grail or level state"
        );
        let definition = one(master, "mstSvt", |r| r["id"] == 800100)?;
        let (hp, atk) = training::stats(master, definition, limit, &proposal)?;
        proposal["hp"] = json!(hp);
        proposal["atk"] = json!(atk);
        for (maximum, name) in [
            ("maxLimitCount", "limitCount"),
            ("maxLv", "lv"),
            ("maxHp", "hp"),
            ("maxAtk", "atk"),
        ] {
            changes[maximum] = json!(n(collection, maximum)?.max(n(&proposal, name)?));
        }
    }
    proposal["updatedAt"] = json!(at);
    let mut after = tables.clone();
    after["userSvt"][index] = proposal;
    for (k, v) in changes.as_object().context("Starter collection proposal")? {
        after["userSvtCollection"][collection_index][k] = v.clone();
    }
    after["userSvtCollection"][collection_index]["updatedAt"] = json!(at);
    let detail = if let Some(source) = first_source {
        json!({"version":crate::byo::label("offline-pre-russia-starter-growth-v2"),"offline_rule":true,"official_server_transaction_verified":false,"first_np":{"version":crate::byo::label("offline-starter-first-native-np-unlock-v1"),"source_sha256":digest(&lsg_crypto_codec::json_encode(source)?),"quest_id":key.0,"phase":key.1,"servant_id":800100,"before_level":0,"after_level":1,"source_np_id":800101,"stat_level_or_ascension_changed":false},"level_or_exp_granted":false})
    } else {
        json!({"version":crate::byo::label("offline-pre-russia-starter-growth-v2"),"offline_rule":true,"official_server_transaction_verified":false,"quest_id":key.0,"phase":key.1,"servant_id":800100,"field":field,"before":before,"after":value,"source_sha256":digest(&lsg_crypto_codec::json_encode(&refs)?),"level_or_exp_granted":false,"inventory_or_currency_granted":false,"appearance_selections_preserved":true,"skill_levels_preserved":true})
    };
    Ok((after, Some(detail)))
}

pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("Starter growth header")??)?;
    let mut cases = 0;
    let mut rejected = 0;
    let mut applied = 0;
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        let mut tables = header["slots"][n(&case, "slot")? as usize].clone();
        for (k, v) in case["overrides"]
            .as_object()
            .context("Starter fixture overrides")?
        {
            tables[k] = v.clone();
        }
        let result = apply(
            &header["master"],
            &tables,
            (n(&case, "quest")?, n(&case, "phase")?),
            n(&case, "at")?,
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected Starter rejection {cases}");
            rejected += 1;
        } else {
            let (after, detail) = result.with_context(|| format!("Starter growth case {cases}"))?;
            applied += usize::from(detail.is_some());
            let changed: Map<_, _> = after
                .as_object()
                .context("Starter growth proposal")?
                .iter()
                .filter(|(k, v)| tables.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let actual = json!({"changed":changed,"detail":detail});
            ensure!(
                actual == case["expected"],
                "Starter growth mismatch {cases}: {}",
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        cases += 1;
    }
    ensure!(
        cases > 0 && applied > 0 && rejected > 0,
        "Starter positive and negative vectors required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"applied":applied,"http_growth_verified":false}),
    )
}
