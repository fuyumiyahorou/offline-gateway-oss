//! Actual TCP acceptance for daily/welfare Repeat, tea and capacity boundaries.
use super::*;
use std::io::BufRead;
use teaching_http::send;
fn rescope(value: &mut Value, old: i64, new: i64) {
    match value {
        Value::Array(rows) => {
            for row in rows {
                rescope(row, old, new);
            }
        }
        Value::Object(fields) => {
            for (key, v) in fields {
                if ["userId", "receiveUserId"].contains(&key.as_str()) && *v == old {
                    *v = json!(new);
                } else {
                    rescope(v, old, new);
                }
            }
        }
        _ => {}
    }
}
pub async fn verify(source: &Config) -> Result<Value> {
    verify_topic(source, "battle-feature").await
}
pub async fn verify_chapters(source: &Config, repeat: bool) -> Result<Value> {
    verify_topic(source, if repeat { "free-repeat" } else { "chapter" }).await
}
async fn verify_topic(source: &Config, topic: &str) -> Result<Value> {
    let chapters = topic != "battle-feature";
    let repeat = topic == "free-repeat";
    let mut translations = BTreeMap::new();
    for line in std::io::BufReader::new(std::fs::File::open(
        source
            .validation
            .evidence
            .join("battle-feature-vectors.private.jsonl"),
    )?)
    .lines()
    {
        let row: Value = serde_json::from_str(&line?)?;
        if row["kind"] == "names"
            && row["profile"] == "zh_CN"
            && row.get("glossary").is_none_or(|p| {
                p.as_str()
                    .is_some_and(|s| std::path::Path::new(s) == source.language.glossary)
            })
        {
            let old = &row["payload"]["cache"]["replaced"]["battle"][0]["battleInfo"]["userSvt"];
            let new = &row["expected"]["cache"]["replaced"]["battle"][0]["battleInfo"]["userSvt"];
            for (a, b) in old
                .as_array()
                .context("source name cases")?
                .iter()
                .zip(new.as_array().context("projected name cases")?)
            {
                for field in ["name", "battleName", "displayName"] {
                    if let (Some(id), Some(before), Some(after)) =
                        (a["svtId"].as_i64(), a[field].as_str(), b[field].as_str())
                        && before != after
                    {
                        translations.insert((id, before.to_owned()), after.to_owned());
                    }
                }
            }
        }
    }
    fn project(value: &mut Value, names: &BTreeMap<(i64, String), String>) {
        match value {
            Value::Array(rows) => {
                for r in rows {
                    project(r, names);
                }
            }
            Value::Object(fields) => {
                let sid = fields.get("svtId").and_then(Value::as_i64);
                for (key, v) in fields {
                    if ["name", "battleName", "displayName"].contains(&key.as_str())
                        && let (Some(id), Some(text)) = (sid, v.as_str())
                        && let Some(name) = names.get(&(id, text.into()))
                    {
                        *v = json!(name);
                        continue;
                    }
                    project(v, names);
                }
            }
            _ => {}
        }
    }
    let cases: Vec<Value> = std::io::BufReader::new(std::fs::File::open(
        source
            .validation
            .evidence
            .join(format!("{topic}-http.private.jsonl")),
    )?)
    .lines()
    .map(|line| -> Result<Value> { Ok(serde_json::from_str(&line?)?) })
    .collect::<Result<_>>()?;
    ensure!(
        if repeat {
            cases.len() == 4
                && ["canonical", "offline_boosted"].iter().all(|profile| {
                    [93000101, 93040101].iter().all(|q| {
                        cases.iter().any(|c| {
                            c["quest"] == *q
                                && c["profile"] == *profile
                                && c["chain"].as_array().is_some_and(|chain| {
                                    chain.len() == 3
                                        && chain.iter().all(|s| s.get("rejected").is_none())
                                })
                        })
                    })
                })
        } else if chapters {
            !cases.is_empty()
        } else {
            cases.len() == 15
        },
        "complete feature HTTP source batch required"
    );
    let mut evidence = Vec::new();
    let mut performance_failures = Vec::new();
    for profile in ["canonical", "offline_boosted"] {
        for mode in ["normal", "hp1"] {
            let selected: Vec<_> = cases
                .iter()
                .filter(|c| c["profile"] == profile && (c["scenario"] == "hp1") == (mode == "hp1"))
                .collect();
            if selected.is_empty() {
                continue;
            }
            let mut config = source.clone();
            config.business.economy = profile.into();
            config.business.difficulty = mode.into();
            let root = source.validation.evidence.join(format!(
                "feature-http-{}-{}-{}-{}",
                stamp()?,
                economy_rules::random_below(1000000)?,
                profile,
                mode
            ));
            config.runtime.root = root.clone();
            config.runtime.saves = root.join("saves");
            config.runtime.audit = root.join("audit");
            config.runtime.cache = root.join("cache");
            config.runtime.bookmarks = root.join("bookmarks");
            config.runtime.errors = root.join("errors");
            config.runtime.transfers = root.join("transfers");
            for dir in [
                &config.runtime.saves,
                &config.runtime.audit,
                &config.runtime.cache,
                &config.runtime.bookmarks,
                &config.runtime.errors,
                &config.runtime.transfers,
            ] {
                std::fs::create_dir_all(dir)?;
            }
            config.business.battle_runtime = Some(
                source
                    .validation
                    .evidence
                    .join("battle-runtime.private.json"),
            );
            config.business.slots.clear();
            for (index, case) in selected.iter().enumerate() {
                let entry = lsg_config::BusinessSlot {
                    name: format!("feature-{index}"),
                    hot: config.runtime.saves.join(format!("{index}.sqlite")),
                    cold: config.runtime.audit.join(format!("{index}.sqlite")),
                };
                let legacy = case["scenario"] == "legacy-full";
                let mut tables = if legacy {
                    case["chain"][0]["setup"].clone()
                } else {
                    case["initial"].clone()
                };
                let old = tables["userGame"][0]["userId"]
                    .as_i64()
                    .context("fixture scope")?;
                // A restored active receipt binds its original account scope.
                // Keep that scope only inside this derived evidence database.
                let new = if legacy {
                    old
                } else {
                    790000000 + index as i64
                };
                rescope(&mut tables, old, new);
                tables["userGame"][0]["friendCode"] = json!(new.to_string());
                lsg_store::create_account(&entry.hot, &entry.cold, &tables)?;
                if legacy {
                    let battle = &tables["battle"][0];
                    let id = battle["id"].as_i64().context("legacy active ID")?;
                    let (seal_key, seal) = command_spells::setup_binding(battle)?;
                    let meta = BTreeMap::from([
                        (seal_key, seal),
                        (
                            battle_control::coordinate_key(id),
                            serde_json::to_string(&json!([
                                battle["questId"],
                                battle["questPhase"]
                            ]))?,
                        ),
                        (
                            format!("a23:battle:{id}:rewards"),
                            serde_json::to_string(&case["chain"][0]["receipt"])?,
                        ),
                    ]);
                    let counts =
                        serde_json::from_value(case["chain"][0]["setup_counters"].clone())?;
                    let (mut hot, mut cold) = lsg_store::open_pair(&entry.hot, &entry.cold)?;
                    lsg_store::commit_operation(
                        &mut hot,
                        0,
                        &Map::new(),
                        &meta,
                        &counts,
                        &json!({"fixture":"restored source legacy active welfare battle"}),
                    )?;
                    lsg_store::flush_audit(&mut hot, &mut cold)?;
                }
                config.business.slots.push(entry);
            }
            let app = battle_http::Harness::start(&config, true).await?;
            for (index, case) in selected.iter().enumerate() {
                let entry = &config.business.slots[index];
                let db = lsg_store::readonly(&entry.hot)?;
                let identity: Identity = serde_json::from_str(
                    &metadata(&db, "a23:identity")?.context("HTTP identity")?,
                )?;
                let (status, _, _) =
                    send(&app, Some(&identity), "/login/top", &json!({}), "login").await?;
                ensure!(status == StatusCode::OK, "feature login failed");
                if case["scenario"] == "legacy-full" {
                    let before = lsg_store::state(&db)?;
                    let rev = revision(&db)?;
                    let step = &case["chain"][0];
                    let (status, _, _) = send(
                        &app,
                        Some(&identity),
                        "/battle/setup",
                        &case["fields"],
                        "legacy-new-refused",
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::BAD_REQUEST && revision(&db)? == rev,
                        "restored active battle cannot start twice"
                    );
                    let (status, _, _) = send(
                        &app,
                        Some(&identity),
                        "/battle/resume",
                        &json!({"battleId":before["battle"][0]["id"],"questId":before["battle"][0]["questId"],"questPhase":before["battle"][0]["questPhase"]}),
                        "legacy-resume",
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK && revision(&db)? == rev,
                        "legacy resume must be read only"
                    );
                    let result = json!({"result":step["wire"]});
                    let (status, payload, seconds) = send(
                        &app,
                        Some(&identity),
                        "/battle/result",
                        &result,
                        "legacy-result",
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK,
                        "legacy full-inventory giftbox fallback: {payload}"
                    );
                    let after = lsg_store::state(&db)?;
                    ensure!(
                        revision(&db)? == rev + 1
                            && rows(&after, "battle")?.is_empty()
                            && rows(&after, "userSvt")?.len() == rows(&before, "userSvt")?.len()
                            && rows(&after, "userPresentBox")?.len()
                                == rows(&before, "userPresentBox")?.len() + 1
                            && rows(&after, "userPresentBox")?
                                .iter()
                                .any(|r| r["objectId"] == 9770500 && r["num"] == 27),
                        "legacy fallback must box exactly 27 cards atomically"
                    );
                    let (status, _, _) = send(
                        &app,
                        Some(&identity),
                        "/battle/result",
                        &result,
                        "legacy-result",
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK
                            && revision(&db)? == rev + 1
                            && lsg_store::state(&db)? == after,
                        "legacy fallback retry duplicated giftbox grant"
                    );
                    if seconds >= 0.5 {
                        performance_failures.push(json!({"profile":profile,"scenario":"legacy-full","operation":"result","seconds":seconds,"limit_seconds":0.5}));
                    }
                    evidence.push(json!({"profile":profile,"scenario":"legacy-full","quest":case["quest"],"passed":true,"restored_active_source_battle":true,"boxed_cards":27,"result_seconds":seconds,"idempotent":true}));
                    continue;
                }
                for (turn, step) in rows(case, "chain")?.iter().enumerate() {
                    let before = lsg_store::state(&db)?;
                    let rev = revision(&db)?;
                    let key = format!("setup-{turn}");
                    let (status, payload, setup_s) = send(
                        &app,
                        Some(&identity),
                        "/battle/setup",
                        &case["fields"],
                        &key,
                    )
                    .await?;
                    if step["rejected"] == true {
                        ensure!(
                            status == StatusCode::BAD_REQUEST
                                && revision(&db)? == rev
                                && lsg_store::state(&db)? == before,
                            "golden feature refusal must leave WAL unchanged: {payload}"
                        );
                        evidence.push(json!({"profile":profile,"mode":mode,"quest":case["quest"],"scenario":case["scenario"],"rejected":true,"zero_write":true}));
                        continue;
                    }
                    ensure!(
                        status == StatusCode::OK,
                        "feature setup {} {}: {payload}",
                        case["quest"],
                        case["scenario"]
                    );
                    ensure!(
                        revision(&db)? == rev + 1,
                        "feature setup latency/revision {setup_s} quest {} scenario {}",
                        case["quest"],
                        case["scenario"]
                    );
                    if setup_s >= 0.5 {
                        performance_failures.push(json!({"profile":profile,"scenario":case["scenario"],"quest":case["quest"],"turn":turn,"operation":"setup","seconds":setup_s,"limit_seconds":0.5}));
                    }
                    let active = lsg_store::state(&db)?;
                    let battle = &active["battle"][0];
                    let id = battle["id"].as_i64().context("actual battle ID")?;
                    ensure!(
                        battle["id"] == step["report"]["battleId"],
                        "golden repeat battle ID differs"
                    );
                    let delivered = ["replaced", "updated"]
                        .iter()
                        .find_map(|zone| {
                            payload["cache"][*zone]["battle"]
                                .as_array()
                                .and_then(|rows| rows.first())
                        })
                        .context("delivered battle")?;
                    let enemy_ids: BTreeSet<_> = rows(&battle["battleInfo"], "enemyDeck")?
                        .iter()
                        .flat_map(|w| w["svts"].as_array().into_iter().flatten())
                        .filter_map(|s| s["userSvtId"].as_i64())
                        .collect();
                    for actor in rows(&battle["battleInfo"], "userSvt")? {
                        if actor["id"]
                            .as_i64()
                            .is_some_and(|id| enemy_ids.contains(&id))
                        {
                            ensure!(
                                actor["hp"].as_i64().is_some_and(|hp| if mode == "hp1" {
                                    hp == 1
                                } else {
                                    hp > 1
                                }),
                                "HTTP difficulty projection differs"
                            );
                        }
                    }
                    ensure!(delivered["id"] == id, "delivered battle identity");
                    let mut translated = battle.clone();
                    let mut name_changes = Vec::new();
                    if config.language.profile == "zh_CN" {
                        project(&mut translated, &translations);
                        // Apply the golden (actor, original text) pairs to the
                        // native slot references independently of the server.
                        let actors = rows(&battle["battleInfo"], "userSvt")?;
                        for key in ["myDeck", "enemyDeck", "shiftDeck", "callDeck"] {
                            let Some(decks) = translated["battleInfo"].get_mut(key) else {
                                continue;
                            };
                            let decks = match decks {
                                Value::Array(list) => list.as_mut_slice(),
                                deck => std::slice::from_mut(deck),
                            };
                            for deck in decks {
                                for slot in rows_mut(deck, "svts")? {
                                    if !slot["svtId"].is_null() && slot["svtId"] != 0 {
                                        continue;
                                    }
                                    let mut matches =
                                        actors.iter().filter(|a| a["id"] == slot["userSvtId"]);
                                    let Some(sid) =
                                        matches.next().and_then(|a| a["svtId"].as_i64())
                                    else {
                                        continue;
                                    };
                                    ensure!(matches.next().is_none(), "ambiguous HTTP deck actor");
                                    for field in ["name", "battleName", "displayName"] {
                                        if let Some(original) = slot[field].as_str()
                                            && let Some(text) =
                                                translations.get(&(sid, original.to_owned()))
                                        {
                                            name_changes.push(json!({"deck":key,"svtId":sid,"field":field,"before":original,"after":text}));
                                            slot[field] = json!(text);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ensure!(
                        *delivered == translated,
                        "HTTP battle-name delivery differs from golden projection"
                    );
                    let (status, _, _) = send(
                        &app,
                        Some(&identity),
                        "/battle/setup",
                        &case["fields"],
                        &key,
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK
                            && revision(&db)? == rev + 1
                            && lsg_store::state(&db)? == active,
                        "Repeat setup retry spent twice"
                    );
                    let receipt: Value = serde_json::from_str(
                        &metadata(&db, &format!("a23:battle:{id}:rewards"))?
                            .context("battle receipt")?,
                    )?;
                    if case["scenario"] == "tea" {
                        ensure!(
                            receipt["tea"]["consume_on_victory"] == true
                                && receipt["tea"]["rate"] == 2000,
                            "HTTP tea freeze missing"
                        );
                    }
                    let result = json!({"result":step["wire"]});
                    let result_key = format!("result-{turn}");
                    let (status, payload, result_s) = send(
                        &app,
                        Some(&identity),
                        "/battle/result",
                        &result,
                        &result_key,
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK,
                        "feature result {} {}: {payload}",
                        case["quest"],
                        case["scenario"]
                    );
                    ensure!(
                        revision(&db)? == rev + 2,
                        "feature result latency/revision {result_s}"
                    );
                    if result_s >= 0.5 {
                        performance_failures.push(json!({"profile":profile,"scenario":case["scenario"],"quest":case["quest"],"turn":turn,"operation":"result","seconds":result_s,"limit_seconds":0.5}));
                    }
                    let after = lsg_store::state(&db)?;
                    ensure!(
                        rows(&after, "battle")?.is_empty(),
                        "Repeat left active battle"
                    );
                    if chapters {
                        for original in rows(&case["initial"], "userSvt")? {
                            let expected = rows(&step["won"], "userSvt")?
                                .iter()
                                .find(|r| r["id"] == original["id"])
                                .context("source persistent servant")?;
                            let actual = rows(&after, "userSvt")?
                                .iter()
                                .find(|r| r["id"] == original["id"])
                                .context("HTTP persistent servant")?;
                            for field in [
                                "skillId1",
                                "skillId2",
                                "skillId3",
                                "treasureDeviceId",
                                "treasureDeviceId1",
                                "skillLv1",
                                "skillLv2",
                                "skillLv3",
                                "treasureDeviceLv",
                                "treasureDeviceLv1",
                            ] {
                                ensure!(
                                    actual.get(field) == expected.get(field),
                                    "HTTP servant ability evolution differs from source: {} {field}",
                                    original["svtId"]
                                );
                            }
                        }
                    }
                    if repeat {
                        let q = case["quest"].as_i64().context("repeat quest")?;
                        let progress = |t: &Value| -> Result<(i64, i64, i64)> {
                            let mut matched =
                                rows(t, "userQuest")?.iter().filter(|r| r["questId"] == q);
                            let v = matched.next().context("repeat progress")?;
                            ensure!(matched.next().is_none(), "duplicate repeat progress");
                            Ok((
                                v["questPhase"].as_i64().context("phase")?,
                                v["clearNum"].as_i64().context("clear count")?,
                                v["challengeNum"].as_i64().context("challenge count")?,
                            ))
                        };
                        ensure!(
                            progress(&active)? == progress(&step["setup"])?
                                && progress(&after)? == progress(&step["won"])?
                                && progress(&after)?.1 == turn as i64 + 1,
                            "repeat phase, attempt or clear count"
                        );
                        if q == 93040101 {
                            let pod = |t: &Value| -> Result<Vec<Value>> {
                                Ok(rows(t, "userItem")?
                                    .iter()
                                    .filter(|r| r["itemId"] == 49)
                                    .cloned()
                                    .collect())
                            };
                            ensure!(
                                pod(&before)? == pod(&active)? && pod(&before)? == pod(&after)?,
                                "Storm Pod balance changed"
                            );
                        }
                    }
                    if case["scenario"] == "tea" {
                        let tea_count = |tables: &Value| -> Result<i64> {
                            rows(tables, "userItem")?
                                .iter()
                                .find(|r| r["itemId"] == 94065901)
                                .and_then(|r| r["num"].as_i64())
                                .context("HTTP tea balance")
                        };
                        // Every derived case begins before its first daily battle;
                        // boosted auto-daily grants one tea in this same commit.
                        ensure!(
                            tea_count(&after)? == tea_count(&active)?,
                            "one tea consumed and one daily tea credited atomically"
                        );
                        for source_actor in rows(&step["won"], "userSvt")? {
                            if rows(&active, "userSvt")?
                                .iter()
                                .any(|r| r["id"] == source_actor["id"])
                            {
                                let actor = rows(&after, "userSvt")?
                                    .iter()
                                    .find(|r| r["id"] == source_actor["id"])
                                    .context("HTTP tea recipient")?;
                                ensure!(
                                    actor["friendship"] == source_actor["friendship"]
                                        && actor["friendshipRank"]
                                            == source_actor["friendshipRank"],
                                    "HTTP final tea bond differs from golden"
                                );
                            }
                        }
                    }
                    let mut expected_added = rows(&step["won"], "userSvt")?.len() as i64
                        - rows(&step["setup"], "userSvt")?.len() as i64;
                    if chapters {
                        let receipt: Value = serde_json::from_str(
                            &metadata(&db, &format!("a23:battle:{id}:rewards"))?
                                .context("HTTP frozen source rewards")?,
                        )?;
                        ensure!(
                            ["policy_json", "policy"]
                                .iter()
                                .any(|k| step["source_frozen"]
                                    .get(*k)
                                    .is_some_and(|p| !p.is_null() && p == &receipt["frozen"][*k])),
                            "HTTP source role policy differs from golden before random draw"
                        );
                        let cards = |f: &Value| -> Result<i64> {
                            rows(&f["draw"], "drops")?
                                .iter()
                                .filter(|d| d["gift"]["type"] == 1)
                                .try_fold(0_i64, |total, d| {
                                    total
                                        .checked_add(
                                            d["gift"]["num"]
                                                .as_i64()
                                                .context("frozen card quantity")?,
                                        )
                                        .context("card total overflow")
                                })
                        };
                        // HTTP keeps its native random seed; golden source policy and
                        // the frozen draw determine the exact batch for that seed.
                        expected_added = expected_added - cards(&step["source_frozen"])?
                            + cards(&receipt["frozen"])?;
                    }
                    let added = rows(&after, "userSvt")?.len() as i64
                        - rows(&active, "userSvt")?.len() as i64;
                    ensure!(
                        added == expected_added,
                        "HTTP card delivery differs from golden batch"
                    );
                    if case["scenario"] == "overflow" {
                        ensure!(
                            added == 27 && after["userGame"][0]["svtKeep"] == 1100,
                            "1099 -> 1126 full batch overflow"
                        );
                    }
                    let (status, _, _) = send(
                        &app,
                        Some(&identity),
                        "/battle/result",
                        &result,
                        &result_key,
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK
                            && revision(&db)? == rev + 2
                            && lsg_store::state(&db)? == after,
                        "Repeat result retry granted twice"
                    );
                    let bookmark = lsg_store::bookmark(
                        &entry.hot,
                        &config
                            .runtime
                            .bookmarks
                            .join(format!("{index}-{turn}.sqlite")),
                    )?;
                    if bookmark.seconds >= 0.1 {
                        performance_failures.push(json!({"profile":profile,"scenario":case["scenario"],"quest":case["quest"],"turn":turn,"operation":"bookmark","seconds":bookmark.seconds,"limit_seconds":0.1}));
                    }
                    evidence.push(json!({"profile":profile,"mode":mode,"quest":case["quest"],"scenario":case["scenario"],"turn":turn,"setup_seconds":setup_s,"result_seconds":result_s,"bookmark_seconds":bookmark.seconds,"added_cards":added,"name_changes":name_changes,"idempotent":true,"passed":true}));
                }
            }
            app.stop().await?;
        }
    }
    let receipt = json!({"passed":performance_failures.is_empty(),"functional_passed":true,"performance_passed":performance_failures.is_empty(),"performance_failures":performance_failures,"evidence":evidence,"transport":"loopback-http1-tcp","source":"playable-a-derived","master_instances_serial":true});
    std::fs::write(
        source
            .validation
            .evidence
            .join(format!("{topic}-http-acceptance.json")),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    ensure!(
        performance_failures.is_empty(),
        "{} HTTP functionality passed; {} latency gates failed",
        if chapters {
            "chapter"
        } else {
            "battle feature"
        },
        performance_failures.len()
    );
    Ok(receipt)
}
