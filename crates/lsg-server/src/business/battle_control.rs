//! Native recovery reads. No AP, inventory, counters or victory effects.
use super::*;
pub const ROUTES: &[&str] = &["/battle/resume"];
pub fn coordinate_key(id: i64) -> String {
    format!("a23:battle:{id}:coordinates")
}
pub fn resume(
    master: &Value,
    tables: &Value,
    fields: &Fields,
    at: i64,
    completed_coordinate: Option<&Value>,
) -> Result<Value> {
    ensure!(
        fields.keys().all(|key| [
            "battleId",
            "questId",
            "questPhase",
            "usedTurnList",
            "userId",
            "authKey",
            "appVer",
            "dateVer",
            "lastAccessTime",
            "verCode",
            "idempotencyKey",
            "dataVer",
            "authCode"
        ]
        .contains(&key.as_str())),
        "native resume fields differ"
    );
    ensure!(
        rows(tables, "userGame")?.len() == 1
            && tables["userGame"][0]["userId"]
                .as_u64()
                .is_some_and(|id| id > 0),
        "owned resume account required"
    );
    let id = number(fields, "battleId")?;
    let quest = number(fields, "questId")?;
    let phase = number(fields, "questPhase")?;
    let turns = if fields.contains_key("usedTurnList") {
        array_field(fields, "usedTurnList")?
    } else {
        vec![]
    };
    let active = rows(tables, "battle")?;
    ensure!(active.len() <= 1, "ambiguous active battle");
    if let Some(battle) = active.first() {
        ensure!(
            id > 0
                && battle["id"] == id
                && battle["questId"] == quest
                && battle["questPhase"] == phase
                && battle["userId"] == tables["userGame"][0]["userId"],
            "resume must match actual owned active battle and coordinates"
        );
        ensure!(
            turns.len() <= rows(&battle["battleInfo"], "enemyDeck")?.len()
                && turns
                    .iter()
                    .all(|t| t.as_i64().is_some_and(|n| (0..=10000).contains(&n))),
            "invalid native resume turns"
        );
    } else {
        if [-1, 0].contains(&id) {
            ensure!(
                turns.is_empty()
                    && ((quest, phase) == (0, 0)
                        || rows(master, "mstQuestPhase")?
                            .iter()
                            .any(|r| r["questId"] == quest && r["phase"] == phase)),
                "exact bounded native idle probe required"
            );
        } else {
            ensure!(
                id > 0 && completed_coordinate == Some(&json!([quest, phase])),
                "unknown completed battle coordinate"
            );
        }
    }
    let mut projection = tables.clone();
    for row in rows_mut(&mut projection, "userGame")? {
        let row = row.as_object_mut().context("resume game row")?;
        row.remove("syntheticTestAccount");
        row.remove("derivedTestAccount");
    }
    let mut payload = packet("battle_resume", json!({}), projection, at);
    if active.is_empty() {
        payload["response"][0]["resCode"] = json!("99");
        payload["response"][0]["fail"] = json!({"action":"invalid_battle","csId":"offline-no-active-battle","errorType":0,"detail":crate::byo::alternate("No battle to resume."),"title":crate::byo::alternate("No active battle")});
    }
    Ok(payload)
}

pub fn verify(path: &std::path::Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let mut count = 0;
    let mut rejected = 0;
    for case in
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>()
    {
        let case = case?;
        let actual = resume(
            &case["master"],
            &case["tables"],
            case["fields"].as_object().context("resume fields")?,
            case["at"].as_i64().context("resume clock")?,
            case.get("completed_coordinate").filter(|v| !v.is_null()),
        );
        if case["rejected"] == true {
            ensure!(actual.is_err(), "resume expected refusal {}", case["label"]);
            rejected += 1;
        } else {
            let actual = actual.with_context(|| format!("resume {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "resume mismatch {}: {}",
                case["label"],
                super::first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        count += 1;
    }
    ensure!(count > 0, "empty resume vectors");
    Ok(json!({"passed":true,"cases":count,"rejected":rejected,"complete_masters_decoded":0}))
}

pub fn verify_codec(path: &std::path::Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let mut count = 0;
    let mut rejected = 0;
    for case in
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>()
    {
        let case = case?;
        let actual =
            lsg_crypto_codec::battle::decode_result(case["wire"].as_str().context("battle wire")?);
        if case["rejected"] == true {
            ensure!(
                actual.is_err(),
                "expected battle codec refusal {}",
                case["label"]
            );
            rejected += 1;
        } else {
            ensure!(
                actual.with_context(|| format!("battle codec {}", case["label"]))?
                    == case["expected"],
                "battle codec mismatch {}",
                case["label"]
            );
        }
        count += 1;
    }
    ensure!(count > 0, "empty battle wire vectors");
    Ok(json!({"passed":true,"cases":count,"rejected":rejected,"complete_masters_decoded":0}))
}
