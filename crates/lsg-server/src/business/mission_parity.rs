//! Source-bound mission transition parity and incremental latency gate.
use super::*;
use std::io::{BufRead, BufReader};
use std::time::Instant;

fn normalized(value: &Value) -> Result<Vec<String>> {
    let mut result = value
        .as_array()
        .context("mission row array")?
        .iter()
        .map(serde_json::to_string)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    result.sort();
    Ok(result)
}
/// Verify transitions against line-delimited output from the untouched A22 oracle.
pub fn verify(path: &std::path::Path) -> Result<Value> {
    let began = Instant::now();
    let mut lines = BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("mission vector header")??)?;
    ensure!(
        header["format"] == "a23p4b-post-battle-missions-v1",
        "mission vector format"
    );
    let master = &header["master"];
    let activity = post_battle_missions::Policy::load(master)?;
    let policy = mission::Policy::load(master)?;
    ensure!(
        serde_json::to_value(policy.extra_ids())? == header["extra_ids"],
        "2047 Extra identities differ"
    );
    ensure!(policy.extra_ids().len() == 2047, "supported Extra count");
    let mut cases = 0;
    let mut rejected = 0;
    let mut maximum = 0.0_f64;
    let mut rows = Vec::new();
    let mut scenarios = BTreeMap::<String, usize>::new();
    for line in lines {
        let row: Value = serde_json::from_str(&line?)?;
        let mut tables = row["tables"].clone();
        let mut counters: BTreeMap<String, i64> = serde_json::from_value(row["counters"].clone())?;
        let deaths: Vec<i64> = serde_json::from_value(row["defeated_unique_ids"].clone())?;
        let drops: Vec<Value> = serde_json::from_value(row["drops"].clone())?;
        let at = row["at"].as_i64().context("mission request time")?;
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("mission account scope")?;
        let daily = format!(
            "master-mission:v1:{scope}:daily:{}:victories",
            mission::day_start(at)
        );
        *counters.entry(daily).or_default() += 1;
        let timer = Instant::now();
        let result = activity.record(&tables, &counters, &row["battle"], at, &deaths, &drops);
        if row["rejected"] == true {
            ensure!(
                result.is_err(),
                "invalid deaths accepted: {}",
                row["scenario"]
            );
            rejected += 1;
        } else {
            counters = result?;
            policy.project_into(&mut tables, &counters, at)?;
            periodic::weekly_project(&mut tables, &counters, at)?;
            let seconds = timer.elapsed().as_secs_f64();
            maximum = maximum.max(seconds);
            ensure!(
                serde_json::to_value(&counters)? == row["expected_counters"],
                "mission counters differ: {} slot {} profile {} scenario {}",
                row["domain"],
                row["slot"],
                row["profile"],
                row["scenario"]
            );
            for name in [
                "userEventMission",
                "userEventMissionConditionDetail",
                "userEventMissionFix",
            ] {
                ensure!(
                    normalized(&tables[name])? == normalized(&row["expected_missions"][name])?,
                    "{name} differs: {} slot {} profile {} scenario {}",
                    row["domain"],
                    row["slot"],
                    row["profile"],
                    row["scenario"]
                );
            }
            ensure!(
                seconds < 0.08,
                "mission incremental transition latency {seconds} s >= 0.08 s"
            );
            rows.push(json!({"domain":row["domain"],"slot":row["slot"],"profile":row["profile"],"scenario":row["scenario"],"seconds":seconds}));
        }
        *scenarios
            .entry(row["scenario"].as_str().context("mission scenario")?.into())
            .or_default() += 1;
        cases += 1;
    }
    ensure!(
        cases == 72 && rejected == 24,
        "mission scenario coverage {cases}/{rejected}"
    );
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"extra_missions":2047,"weekly_missions":7,
        "scenarios":scenarios,"maximum_incremental_seconds":maximum,"rows":rows,"seconds":began.elapsed().as_secs_f64(),
        "scope":"pure transition + native three-table projection; live WAL integration checked separately"}),
    )
}

fn mission_counter(key: &str) -> bool {
    key.starts_with("weekly-master:v1:")
        || key.starts_with("master-mission:v1:")
        || key.starts_with("master-mission:v2:detail:")
}
fn stored_counters(db: &Connection) -> Result<BTreeMap<String, i64>> {
    Ok(db
        .prepare("SELECT k,v FROM counters")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
/// Full incremental mission transaction on private imported source copies.
/// Golden scene seeding is outside the timer; all unseeded source tables stay
/// in their private local database and are never returned in the public report.
pub fn verify_wal(
    config: &Config,
    vectors: &std::path::Path,
    output_directory: &std::path::Path,
) -> Result<Value> {
    let began = Instant::now();
    ensure!(
        config
            .validation
            .sources
            .as_deref()
            .unwrap_or_default()
            .len()
            >= 2,
        "two original sources required"
    );
    ensure!(
        output_directory.is_absolute() && output_directory.starts_with(&config.validation.evidence),
        "mission benchmark must remain inside current evidence directory"
    );
    ensure!(
        !output_directory.exists(),
        "fresh mission WAL benchmark directory required"
    );
    std::fs::create_dir_all(output_directory)?;
    let mut lines = BufReader::new(std::fs::File::open(vectors)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("mission WAL vector header")??)?;
    ensure!(
        header["format"] == "a23p4b-post-battle-missions-v1",
        "mission WAL vector format"
    );
    let activity = post_battle_missions::Policy::load(&header["master"])?;
    let policy = mission::Policy::load(&header["master"])?;
    ensure!(
        policy.extra_ids().len() == 2047
            && serde_json::to_value(policy.extra_ids())? == header["extra_ids"],
        "complete Extra mission identities required"
    );
    drop(header);
    let mut pairs = Vec::new();
    let mut imports = Vec::new();
    for (index, source) in config
        .validation
        .sources
        .iter()
        .flatten()
        .take(2)
        .enumerate()
    {
        let hot = output_directory.join(format!("slot-{index}.hot.sqlite"));
        let cold = output_directory.join(format!("slot-{index}.cold.sqlite"));
        let timer = Instant::now();
        // Explicitly authorized private local complete copies; never stage,
        // publish, or emit source tables/credentials in a receipt.
        lsg_store::import(source, &hot, &cold)?;
        let (hot, cold) = lsg_store::open_pair(&hot, &cold)?;
        let original = lsg_store::state(&hot)?;
        let mission_rows = rows(&original, "userEventMission")?.len();
        let source_counters = stored_counters(&hot)?;
        let mode: String = hot.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        ensure!(mode == "wal", "imported mission benchmark must use WAL");
        if index == 0 {
            ensure!(
                mission_rows >= 1955,
                "playable-a retained mission baseline missing"
            );
        }
        imports.push(json!({"slot":if index == 0 {"playable-a"} else {"new-1"},"source_mission_rows":mission_rows,"wal":true,"import_seconds":timer.elapsed().as_secs_f64()}));
        pairs.push((hot, cold, original, source_counters));
    }
    let mut seen = BTreeSet::new();
    let mut receipts = Vec::new();
    let mut maximum = 0.0_f64;
    for line in lines {
        let row: Value = serde_json::from_str(&line?)?;
        if row["scenario"] != "victory" {
            continue;
        }
        let slot = row["slot"]
            .as_u64()
            .filter(|i| *i < 2)
            .context("mission WAL source slot")? as usize;
        let domain = row["domain"].as_str().context("mission WAL domain")?;
        let profile = row["profile"].as_str().context("mission WAL economy")?;
        ensure!(
            ["daily", "free", "main"].contains(&domain)
                && ["canonical", "offline_boosted"].contains(&profile),
            "mission WAL supported coverage key"
        );
        ensure!(
            seen.insert((slot, domain.to_owned(), profile.to_owned())),
            "duplicate mission WAL coverage key"
        );
        let (hot, cold, original, source_counters) = &mut pairs[slot];
        let seed_timer = Instant::now();
        let mut seed_counts: BTreeMap<String, i64> = source_counters
            .iter()
            .filter(|(k, _)| !mission_counter(k))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let golden_before: BTreeMap<String, i64> = serde_json::from_value(row["counters"].clone())?;
        seed_counts.extend(golden_before);
        // Isolated validation copies only. Production commits retain archives.
        hot.execute_batch("BEGIN IMMEDIATE; DELETE FROM counters; COMMIT;")?;
        let seed_revision = revision(hot)?;
        lsg_store::commit_operation(
            hot,
            seed_revision,
            row["tables"].as_object().context("golden scenario facts")?,
            &BTreeMap::new(),
            &seed_counts,
            &json!({"kind":"mission.benchmark.seed"}),
        )?;
        lsg_store::flush_audit(hot, cold)?;
        let mut tables = lsg_store::state(hot)?;
        let mut counters = stored_counters(hot)?;
        let expected_revision = revision(hot)?;
        let at = row["at"].as_i64().context("mission WAL request time")?;
        let scope = tables["userGame"][0]["userId"]
            .as_u64()
            .context("mission WAL owner")?;
        let deaths: Vec<i64> = serde_json::from_value(row["defeated_unique_ids"].clone())?;
        let drops: Vec<Value> = serde_json::from_value(row["drops"].clone())?;
        let operation = format!("mission-wal-bench-{slot}-{domain}-{profile}");
        let metadata = BTreeMap::from([(
            format!("a23p4b:mission-wal:{operation}"),
            "committed".to_owned(),
        )]);
        let seed_seconds = seed_timer.elapsed().as_secs_f64();
        let timer = Instant::now();
        counters = activity.record(&tables, &counters, &row["battle"], at, &deaths, &drops)?;
        ensure!(
            record_daily_victory(&mut counters, scope, at, &operation)?,
            "mission WAL fresh daily receipt"
        );
        policy.project_into(&mut tables, &counters, at)?;
        periodic::weekly_project(&mut tables, &counters, at)?;
        let changed = Map::from_iter(
            [
                "userEventMission",
                "userEventMissionConditionDetail",
                "userEventMissionFix",
            ]
            .map(|name| (name.to_owned(), tables[name].clone())),
        );
        let committed_revision = lsg_store::commit_operation(
            hot,
            expected_revision,
            &changed,
            &metadata,
            &counters,
            &json!({"kind":"mission.benchmark.settlement","domain":domain,"profile":profile}),
        )?;
        // Timer stops immediately after synchronous SQLite COMMIT returns.
        let seconds = timer.elapsed().as_secs_f64();
        maximum = maximum.max(seconds);
        ensure!(
            committed_revision == expected_revision + 1,
            "mission WAL one revision required"
        );
        let persisted = lsg_store::state(hot)?;
        let persisted_counts = stored_counters(hot)?;
        let selected: BTreeMap<_, _> = persisted_counts
            .iter()
            .filter(|(k, _)| mission_counter(k))
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        ensure!(
            serde_json::to_value(selected)? == row["expected_counters"],
            "mission WAL counter parity differs: slot {slot} {domain} {profile}"
        );
        for name in [
            "userEventMission",
            "userEventMissionConditionDetail",
            "userEventMissionFix",
        ] {
            ensure!(
                normalized(&persisted[name])? == normalized(&row["expected_missions"][name])?,
                "mission WAL table parity differs: {name} slot {slot} {domain} {profile}"
            );
        }
        for (name, rows) in original.as_object().context("retained source tables")? {
            if row["tables"].get(name).is_none() {
                ensure!(
                    persisted.get(name) == Some(rows),
                    "mission benchmark changed an unseeded retained table"
                );
            }
        }
        for (key, value) in source_counters.iter().filter(|(k, _)| !mission_counter(k)) {
            ensure!(
                persisted_counts.get(key) == Some(value),
                "mission benchmark changed unrelated source counter"
            );
        }
        let flush_timer = Instant::now();
        lsg_store::flush_audit(hot, cold)?;
        let cold_flush_seconds = flush_timer.elapsed().as_secs_f64();
        receipts.push(json!({"slot":if slot == 0 {"playable-a"} else {"new-1"},"domain":domain,"profile":profile,"seconds":seconds,"seed_seconds":seed_seconds,"cold_flush_seconds":cold_flush_seconds,"passed":seconds < 0.08,"golden_counter_parity":true,"golden_three_table_parity":true,"single_wal_commit":true,"unrelated_source_tables_and_counters_preserved":true}));
    }
    ensure!(
        seen.len() == 12,
        "all 12 mission WAL coverage cases required"
    );
    let report = json!({"passed":maximum < 0.08,"cases":receipts.len(),"extra_missions":2047,"weekly_missions":7,"imports":imports,"maximum_incremental_seconds":maximum,"rows":receipts,"seconds":began.elapsed().as_secs_f64(),"scope":"source-imported hot/cold copies; golden scene facts seeded outside timer; task transition, projections, counters and receipt through one synchronous WAL commit","exclusions":["source import","scenario reset and seed","input parsing and reads","cold audit flush"],"full_master_decodes":0,"sparse_mission_master_loads":1,"credentials_in_report":false});
    std::fs::write(
        output_directory.join("RECEIPT.json"),
        serde_json::to_string_pretty(&report)? + "\n",
    )?;
    ensure!(
        maximum < 0.08,
        "mission WAL incremental transaction {maximum} s >= 0.08 s"
    );
    Ok(report)
}
