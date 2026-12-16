//! Current-clock replay of source-derived proposals, separate from golden parity.
use super::*;
use std::io::BufRead;

fn balance(t: &Value, id: i64) -> i64 {
    if id == 7999 {
        return t["userPresentBox"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["giftType"] == 2
                    && r["objectId"] == id
                    && r["receiveUserId"] == t["userGame"][0]["userId"]
            })
            .filter_map(|r| r["num"].as_i64())
            .sum();
    }
    t["userItem"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["itemId"] == id)
        .and_then(|r| r["num"].as_i64())
        .unwrap_or_default()
}
fn check(
    ctx: &QuestContext,
    story: &story_engine::Engine,
    case: &Value,
    now: i64,
) -> Result<Value> {
    let master = &ctx.master;
    ensure!(
        case["master"] == ctx.pin && ctx.pin == workload::MASTER,
        "extension master mismatch"
    );
    let key: (i64, i64) = serde_json::from_value(case["key"].clone())?;
    let before = &case["tables"];
    let mut tables = before.clone();
    let mut counts: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
    let battle = &ctx.engines[1];
    let play = |tables: &mut Value, counts: &mut BTreeMap<String, i64>, at: i64| -> Result<()> {
        let seals = battle.setup(
            master,
            tables,
            counts,
            Setup {
                fields: case["fields"].as_object().context("fields")?,
                at,
                seed: case["seed"]
                    .as_i64()
                    .context("seed")?
                    .checked_add(i64::from(at != now))
                    .context("repeat seed")?,
                selection: case.get("selection"),
            },
        )?;
        let mut report = case["report"].clone();
        report["battleId"] = tables["battle"][0]["id"].clone();
        let receipt: Value = serde_json::from_str(
            seals
                .get(&format!("a23:battle:{}:rewards", report["battleId"]))
                .context("receipt")?,
        )?;
        battle.win(
            master,
            tables,
            counts,
            Settlement {
                report: &report,
                receipt: &receipt,
                at: at + 10,
            },
        )?;
        Ok(())
    };
    if case["kind"] == "story" {
        let request = || story_engine::Completion {
            key,
            choices: &case["choices"],
            at: now,
        };
        let (after, next, _, _) =
            story.complete(master, before, &counts, &case["stage"], request())?;
        ensure!(
            story
                .complete(master, &after, &next, &case["stage"], request())
                .is_err(),
            "duplicate narrative clear"
        );
        tables = after;
    } else {
        ensure!(case["kind"] == "setup", "case type");
        play(&mut tables, &mut counts, now)?;
    }
    if let Some(gauge) = case.get("gauge") {
        let target = gauge["target"].as_i64().context("target")?;
        let choice = gauge["choice"].as_i64().context("choice")?;
        let damage = gauge["expected"]
            .as_i64()
            .or_else(|| gauge["initial"].as_i64())
            .context("damage")?;
        for (condition, value) in [(172, choice), (175, damage), (176, damage)] {
            ensure!(
                personal_boss::predicate(master, &tables, condition, target, value) == Some(true),
                "personal gauge {condition} expected {value}"
            );
        }
    }
    let progress = rows(&tables, "userQuest")?
        .iter()
        .find(|r| r["questId"] == key.0)
        .context("progress")?;
    ensure!(
        progress["questPhase"] == key.1 || progress["clearNum"].as_i64().unwrap_or_default() > 0,
        "missing progress"
    );
    let quest = rows(master, "mstQuest")?
        .iter()
        .find(|r| r["id"] == key.0)
        .context("quest")?;
    let phase = rows(master, "mstQuestPhase")?
        .iter()
        .find(|r| r["questId"] == key.0 && r["phase"] == key.1)
        .context("phase")?;
    let mut awards = Vec::new();
    let items = rows(case, "items")?;
    if !items.is_empty() {
        ensure!(progress["clearNum"] == 1, "first clear");
        let expected = clear_gifts(
            master,
            &json!({"quest":quest,"phase":phase}),
            &Value::Null,
            key.1,
            key.1,
        )?;
        ensure!(expected.len() == items.len(), "bundle length");
        for (gift, item) in expected.iter().zip(items) {
            let id = item[0].as_i64().context("reward id")?;
            let amount = gift["num"].as_i64().context("amount")?;
            ensure!(
                gift["type"] == 2
                    && gift["objectId"] == id
                    && rows(master, "mstItem")?
                        .iter()
                        .any(|r| r["id"] == id && r["type"] == item[1])
                    && amount > 0
                    && balance(&tables, id) - balance(before, id) == amount,
                "reward delta {id}"
            );
            awards.push(json!([id, amount]));
        }
    }
    let repeat = quest["afterClear"] == 3 && case["kind"] == "setup" && progress["clearNum"] == 1;
    if repeat {
        let first = tables.clone();
        play(&mut tables, &mut counts, now + 20)?;
        for row in &awards {
            let id = row[0].as_i64().context("awarded item")?;
            ensure!(
                balance(&tables, id) == balance(&first, id),
                "duplicate first clear award"
            );
        }
    }
    Ok(json!({"awards":awards,"repeat":repeat,"at":now}))
}

pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    let ctx = QuestContext::load(config)?;
    let story = story_engine::Engine::load(
        config
            .business
            .story_runtime
            .as_ref()
            .context("story runtime")?,
        &ctx.pin,
        true,
    )?;
    let now = workload::verification_clock()?;
    let mut records = Vec::new();
    let mut keys = BTreeSet::new();
    let mut input = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let run = |line: &str| -> Result<Value> {
        let case: Value = serde_json::from_str(line)?;
        let result = check(&ctx, &story, &case, now);
        Ok(
            json!({"key":case["key"],"kind":case["kind"],"passed":result.is_ok(),
            "detail":result.unwrap_or_else(|e|json!(format!("{e:#}")))}),
        )
    };
    loop {
        let width = workload::workers(32);
        let lines = input
            .by_ref()
            .take(width)
            .collect::<std::io::Result<Vec<_>>>()?;
        if lines.is_empty() {
            break;
        }
        let batch = std::thread::scope(|scope| {
            let jobs = lines
                .iter()
                .map(|line| scope.spawn(|| run(line)))
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|j| {
                    j.join()
                        .map_err(|_| anyhow::anyhow!("extension worker panicked"))?
                })
                .collect::<Result<Vec<_>>>()
        })?;
        for record in batch {
            ensure!(
                keys.insert(record["key"].to_string()),
                "duplicate extension case"
            );
            records.push(record);
        }
    }
    ensure!(!records.is_empty(), "empty extension run");
    Ok(json!({"passed":records.iter().all(|r|r["passed"]==true),"records":records}))
}
