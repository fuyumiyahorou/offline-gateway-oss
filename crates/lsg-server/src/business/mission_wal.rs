//! Read-only acceptance checks for task state persisted by real battle HTTP.
use super::*;
use std::io::{BufRead, BufReader};

fn selected(key: &str) -> bool {
    key.starts_with("weekly-master:v1:")
        || key.starts_with("master-mission:v1:")
        || key.starts_with("master-mission:v2:detail:")
}
fn activity_key(key: &str) -> bool {
    key.starts_with("weekly-master:v1:") || key.starts_with("master-mission:v2:detail:")
}
fn counts(db: &Connection) -> Result<BTreeMap<String, i64>> {
    Ok(db
        .prepare("SELECT k,v FROM counters")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?
        .into_iter()
        .filter(|(k, _)| selected(k))
        .collect())
}
fn task_tables(tables: &Value) -> Value {
    json!({"userGame":[{"userId":tables["userGame"][0]["userId"]}],"userEventMissionConditionDetail":tables["userEventMissionConditionDetail"]})
}
fn mission_rows(tables: &Value) -> Value {
    json!({"userEventMission":tables["userEventMission"],"userEventMissionConditionDetail":tables["userEventMissionConditionDetail"],"userEventMissionFix":tables["userEventMissionFix"]})
}
pub struct Checkpoint {
    revision: i64,
    counters: BTreeMap<String, i64>,
    tables: Value,
    rows: Value,
    battle: Option<Value>,
    drops: Vec<Value>,
}
pub fn checkpoint(db: &Connection, tables: &Value) -> Result<Checkpoint> {
    let battle = tables["battle"].as_array().and_then(|v| v.first()).cloned();
    let mut drops = Vec::new();
    if let Some(battle) = &battle {
        let key = format!("a23:battle:{}:rewards", battle["id"]);
        let receipt: Value =
            serde_json::from_str(&metadata(db, &key)?.context("WAL mission frozen rewards")?)?;
        drops = receipt["frozen"]["draw"]["drops"]
            .as_array()
            .context("WAL mission frozen loot")?
            .iter()
            .map(|r| r["gift"].clone())
            .collect();
    }
    Ok(Checkpoint {
        revision: revision(db)?,
        counters: counts(db)?,
        tables: task_tables(tables),
        rows: mission_rows(tables),
        battle,
        drops,
    })
}
pub fn unchanged(db: &Connection, tables: &Value, prior: &Checkpoint) -> Result<()> {
    ensure!(
        revision(db)? == prior.revision
            && counts(db)? == prior.counters
            && mission_rows(tables) == prior.rows,
        "mission retry/restart mutated persisted tasks or counters"
    );
    Ok(())
}
pub fn committed(
    config: &Config,
    db: &Connection,
    prior: &Checkpoint,
    tables: &Value,
) -> Result<Value> {
    let journal: String = db.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    ensure!(
        journal.eq_ignore_ascii_case("wal"),
        "mission settlement must use WAL"
    );
    ensure!(
        revision(db)? == prior.revision + 1,
        "tasks not committed with the one battle revision"
    );
    let receipt_count: i64 = db.query_row(
        "SELECT count(*) FROM outbox WHERE revision=?",
        [prior.revision + 1],
        |r| r.get(0),
    )?;
    ensure!(
        receipt_count == 1,
        "mission settlement outbox revision differs"
    );
    let line = BufReader::new(std::fs::File::open(
        config
            .validation
            .evidence
            .join("post-battle-missions-vectors.private.jsonl"),
    )?)
    .lines()
    .next()
    .context("mission sparse oracle header")??;
    let header: Value = serde_json::from_str(&line)?;
    let policy = post_battle_missions::Policy::load(&header["master"])?;
    let battle = prior.battle.as_ref().context("mission prior battle")?;
    let at = tables["userGame"][0]["updatedAt"]
        .as_i64()
        .context("persisted mission victory time")?;
    let expected = policy.record(
        &prior.tables,
        &prior.counters,
        battle,
        at,
        &post_battle_missions::Policy::enemy_ids(battle)?,
        &prior.drops,
    )?;
    let actual = counts(db)?;
    let activity = |values: &BTreeMap<String, i64>| {
        values
            .iter()
            .filter(|(k, _)| activity_key(k))
            .map(|(k, v)| (k.clone(), *v))
            .collect::<BTreeMap<_, _>>()
    };
    ensure!(
        activity(&actual) == activity(&expected),
        "WAL weekly/Extra counter result differs from parity-validated transition"
    );
    let scope = tables["userGame"][0]["userId"]
        .as_i64()
        .context("mission scope")?;
    let key = format!(
        "master-mission:v1:{scope}:daily:{}:victories",
        mission::day_start(at)
    );
    ensure!(
        actual.get(&key).copied().unwrap_or(0)
            == prior.counters.get(&key).copied().unwrap_or(0) + 1,
        "WAL daily increment differs"
    );
    let mut projection = Value::Object(Map::new());
    for key in [
        "userGame",
        "userSvtCollection",
        "userSvt",
        "userSvtStorage",
        "userQuest",
        "userClassBoardSquare",
        "userSvtGrand",
        "userGacha",
        "userEventMission",
        "userEventMissionConditionDetail",
        "userEventMissionFix",
    ] {
        projection[key] = tables.get(key).cloned().unwrap_or_else(|| json!([]));
    }
    mission::Policy::load(&header["master"])?.project_into(&mut projection, &actual, at)?;
    periodic::weekly_project(&mut projection, &actual, at)?;
    for name in [
        "userEventMission",
        "userEventMissionConditionDetail",
        "userEventMissionFix",
    ] {
        let normalize = |v: &Value| -> Result<Vec<String>> {
            let mut rows = v
                .as_array()
                .context("WAL mission rows")?
                .iter()
                .map(serde_json::to_string)
                .collect::<serde_json::Result<Vec<_>>>()?;
            rows.sort();
            Ok(rows)
        };
        ensure!(
            normalize(&projection[name])? == normalize(&tables[name])?,
            "persisted {name} not projected from committed counters"
        );
    }
    Ok(
        json!({"same_WAL_revision":true,"one_outbox_receipt":true,"weekly_and_Extra_counters_match":true,"daily_increment_once":true,"mission_rows_match_committed_counters":true,"extra_missions":2047,"weekly_missions":7,"prior_mission_records":prior.rows["userEventMission"].as_array().map_or(0,Vec::len)}),
    )
}
