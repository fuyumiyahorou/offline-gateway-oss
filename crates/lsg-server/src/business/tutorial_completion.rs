//! Tutorial completion evidence; the public bit alone cannot authorize completion.
use super::*;
pub(super) const STAGE: &str = "a23:story-stage";
pub(super) fn blank_stage() -> Value {
    json!({"registered":false,"signed_up":false,"completed":false,"teaching_deck_saved":false})
}

// Old phone exports inherited the completed-save fallback during registration.
// Repair only the initial dream battle; the caller commits the corrected stage
// atomically with a successful setup, never on a rejected request.
pub(super) fn repair_phone_intro(
    db: &Connection,
    tables: &Value,
    stage: &mut Value,
    key: (i64, i64),
) -> Result<()> {
    if key != (1000000, 1)
        || stage["completed"] != true
        || stage["registered"] != true
        || stage["signed_up"] != true
        || stage["teaching_deck_saved"] != true
        || metadata(db, "a25:primary")?.as_deref() != Some("1")
        || metadata(db, "a23:registration-key")?.is_none()
    {
        return Ok(());
    }
    let game = &tables["userGame"][0];
    if game["lv"] == 1
        && game["tutorial1"].as_i64().is_some_and(|v| v & 6 == 0)
        && rows(tables, "battle")?.is_empty()
        && rows(tables, "userQuest")?
            .iter()
            .all(|r| r["questPhase"] == 0 && r["clearNum"] == 0)
    {
        stage["completed"] = json!(false);
        stage["teaching_deck_saved"] = json!(false);
    }
    Ok(())
}

pub(super) fn stage(db: &Connection) -> Result<Value> {
    for key in [STAGE, "new_tutorial_state", "local_support_battle_stage"] {
        if let Some(value) = metadata(db, key)? {
            return Ok(serde_json::from_str(&value)?);
        }
    }
    // An unregistered primary from a pre-fix phone export is also a blank slot.
    if metadata(db, "a25:primary")?.as_deref() == Some("1")
        && metadata(db, "a23:registration-key")?.is_none()
    {
        return Ok(blank_stage());
    }
    // Preserve the fallback for imported saves without tutorial metadata.
    Ok(json!({"registered":true,"signed_up":true,"completed":true,"teaching_deck_saved":true}))
}
pub fn ready(tables: &Value, counters: &BTreeMap<String, i64>, deck_saved: bool) -> Result<bool> {
    let game = rows(tables, "userGame")?.first().context("tutorial game")?;
    let flags = game["tutorial1"].as_i64().context("native tutorial word")?;
    let quests = rows(tables, "userQuest")?;
    Ok(counters.get("tutorial:gacha101:draws") == Some(&1)
        && flags & 2 != 0
        && deck_saved
        && [1000000, 1000001, 1000002].iter().all(|q| {
            quests.iter().any(|r| {
                r["questId"] == *q
                    && r["clearNum"].as_i64().is_some_and(|v| v > 0)
                    && r["questPhase"].as_i64().is_some_and(|v| v >= 1)
            })
        })
        && quests
            .iter()
            .any(|r| r["questId"] == 1000003 && r["questPhase"].as_i64().is_some_and(|v| v >= 1)))
}
pub fn complete(
    tables: &mut Value,
    counters: &BTreeMap<String, i64>,
    stage: &mut Value,
) -> Result<()> {
    ensure!(
        ready(tables, counters, stage["teaching_deck_saved"] == true)?,
        "actual teaching battles, summon and saved formation required"
    );
    let flags = tables["userGame"][0]["tutorial1"]
        .as_i64()
        .context("tutorial flags")?;
    tables["userGame"][0]["tutorial1"] = json!(flags | 4);
    stage["completed"] = json!(true);
    Ok(())
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut cases = 0;
    let mut rejected = 0;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let counters: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
        let mut tables = case["tables"].clone();
        let mut stage = case["stage"].clone();
        ensure!(
            ready(&tables, &counters, stage["teaching_deck_saved"] == true)? == case["ready"],
            "tutorial readiness mismatch"
        );
        let result = complete(&mut tables, &counters, &mut stage);
        if case["rejected"] == true {
            ensure!(
                result.is_err() && tables == case["tables"] && stage == case["stage"],
                "tutorial rejection changed state"
            );
            rejected += 1;
        } else {
            result?;
            ensure!(
                tables == case["expected"] && stage == case["expected_stage"],
                "tutorial completion mismatch"
            );
        }
        cases += 1;
    }
    ensure!(
        cases > 0 && rejected > 0 && rejected < cases,
        "positive and negative tutorial evidence required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"http_stage_lifecycle_verified":false}),
    )
}

#[test]
fn phone_intro_preserves_completed_saves_and_recovers_blank_export() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE metadata(k TEXT PRIMARY KEY,v TEXT NOT NULL)")?;
    let legacy = stage(&db)?;
    assert_eq!(legacy["completed"], true);
    db.execute_batch("INSERT INTO metadata VALUES('a25:primary','1')")?;
    assert_eq!(stage(&db)?, blank_stage());
    db.execute(
        "INSERT INTO metadata VALUES(?,?)",
        (STAGE, serde_json::to_string(&blank_stage())?),
    )?;
    assert_eq!(stage(&db)?, blank_stage());
    db.execute(
        "UPDATE metadata SET v=? WHERE k=?",
        (serde_json::to_string(&legacy)?, STAGE),
    )?;
    db.execute_batch("INSERT INTO metadata VALUES('a23:registration-key','fixture')")?;
    let mut state = stage(&db)?;
    let mut t = json!({"userGame":[{"lv":1,"tutorial1":0}],"battle":[],"userQuest":[]});
    let key = (1000000, 1);
    repair_phone_intro(&db, &t, &mut state, (1000001, 1))?;
    assert_eq!(state, legacy);
    t["userGame"][0]["tutorial1"] = json!(4);
    repair_phone_intro(&db, &t, &mut state, key)?;
    assert_eq!(state, legacy);
    t["userGame"][0]["tutorial1"] = json!(0);
    t["userQuest"] = json!([{"questId":1000000,"clearNum":1,"questPhase":1}]);
    repair_phone_intro(&db, &t, &mut state, key)?;
    assert_eq!(state, legacy);
    t["userQuest"] = json!([]);
    repair_phone_intro(&db, &t, &mut state, key)?;
    assert_eq!(
        state,
        json!({"registered":true,"signed_up":true,"completed":false,"teaching_deck_saved":false})
    );
    assert_eq!(stage(&db)?, legacy);
    db.execute("DELETE FROM metadata WHERE k='a25:primary'", [])?;
    let mut imported = legacy.clone();
    repair_phone_intro(&db, &t, &mut imported, key)?;
    assert_eq!(imported, legacy);
    Ok(())
}
