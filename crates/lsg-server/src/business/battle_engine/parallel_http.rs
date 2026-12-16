//! Native HTTP replay acceptance on disposable copies of completed accounts.
use super::*;
use std::io::BufRead;
use teaching_http::send;
fn rescope(v: &mut Value, old: i64, new: i64) {
    match v {
        Value::Array(a) => {
            for v in a {
                rescope(v, old, new)
            }
        }
        Value::Object(m) => {
            for (k, v) in m {
                if ["userId", "receiveUserId", "account"].contains(&k.as_str()) && *v == old {
                    *v = json!(new)
                } else {
                    rescope(v, old, new)
                }
            }
        }
        _ => {}
    }
}
pub async fn verify(source: &Config, rights: bool) -> Result<Value> {
    run(source, rights, false).await
}
pub async fn verify_scenarios(source: &Config) -> Result<Value> {
    run(source, false, true).await
}
async fn run(source: &Config, rights: bool, scenarios: bool) -> Result<Value> {
    use base64::Engine as _;
    let party_case =
        |case: &Value| rights && matches!(case["war_id"].as_i64(), Some(201 | 202 | 204 | 310));
    let vectors: Vec<Value> = std::io::BufReader::new(std::fs::File::open(
        source.validation.evidence.join(if scenarios {
            "parallel-scenarios.private.jsonl"
        } else if rights {
            "parallel-rights-vectors.private.jsonl"
        } else {
            "parallel-battle-vectors.private.jsonl"
        }),
    )?)
    .lines()
    .map(|l| -> Result<Value> { Ok(serde_json::from_str(&l?)?) })
    .collect::<Result<_>>()?;
    ensure!(
        vectors
            .last()
            .is_some_and(|r| r["kind"] == "footer" && r["complete"] == true),
        "complete source replay batch required"
    );
    let mut evidence = Vec::new();
    let mut performance_failures = Vec::new();
    if scenarios {
        let expected: BTreeSet<_> = [
            (309, 3001100, 1),
            (309, 3001101, 1),
            (400, 4000000, 1),
            (400, 4000199, 1),
            (401, 4000100, 1),
            (406, 4000600, 1),
            (406, 4000600, 2),
            (500, 5000000, 1),
        ]
        .into_iter()
        .collect();
        for profile in ["canonical", "offline_boosted"] {
            let mut seen = BTreeSet::new();
            for case in vectors.iter().filter(|v| v["profile"] == profile) {
                ensure!(
                    case["scenario"] == true
                        && case["kind"] == "chain"
                        && seen.insert((
                            case["war_id"].as_i64().context("war")?,
                            case["quest"].as_i64().context("quest")?,
                            case["phase"].as_i64().context("phase")?
                        )),
                    "unique replay scenario"
                );
            }
            ensure!(seen == expected, "incomplete replay scenario coverage");
        }
    }
    for profile in ["canonical", "offline_boosted"] {
        let cases: Vec<_> = vectors
            .iter()
            .filter(|r| r["kind"] == "chain" && r["profile"] == profile)
            .collect();
        ensure!(!cases.is_empty(), "both replay economies");
        let root = source.validation.evidence.join(format!(
            "parallel-http-{}-{}-{}",
            stamp()?,
            economy_rules::random_below(1000000)?,
            profile
        ));
        let mut config = source.clone();
        config.business.economy = profile.into();
        config.business.slots.clear();
        config.runtime.root = root.clone();
        config.runtime.saves = root.join("saves");
        config.runtime.audit = root.join("audit");
        config.runtime.cache = root.join("cache");
        config.runtime.bookmarks = root.join("bookmarks");
        config.runtime.errors = root.join("errors");
        config.runtime.transfers = root.join("transfers");
        for path in [
            &config.runtime.saves,
            &config.runtime.audit,
            &config.runtime.cache,
            &config.runtime.bookmarks,
            &config.runtime.errors,
            &config.runtime.transfers,
        ] {
            std::fs::create_dir_all(path)?;
        }
        for (index, case) in cases.iter().enumerate() {
            let mut tables = case["before"].clone();
            let old = tables["userGame"][0]["userId"]
                .as_i64()
                .context("source replay account")?;
            let new = 791000000 + index as i64;
            rescope(&mut tables, old, new);
            tables["userGame"][0]["friendCode"] = json!(new.to_string());
            let mut stage = case["stage"].clone();
            rescope(&mut stage, old, new);
            if party_case(case) {
                stage["parallel_story_replay"]["chapters"][case["war_id"].to_string()]["rounds"]
                    ["1"]["mechanism_tables"]["userEventDeck"] = json!([]);
            }
            let slot = lsg_config::BusinessSlot {
                name: format!("replay-{index}"),
                hot: config.runtime.saves.join(format!("{index}.sqlite")),
                cold: config.runtime.audit.join(format!("{index}.sqlite")),
            };
            lsg_store::create_account(&slot.hot, &slot.cold, &tables)?;
            let (mut hot, mut cold) = lsg_store::open_pair(&slot.hot, &slot.cold)?;
            lsg_store::commit_operation(
                &mut hot,
                0,
                &Map::new(),
                &BTreeMap::from([(
                    tutorial_completion::STAGE.into(),
                    serde_json::to_string(&stage)?,
                )]),
                &BTreeMap::new(),
                &json!({"fixture":"derived canonical chapter complete, earlier replay cursors"}),
            )?;
            lsg_store::flush_audit(&mut hot, &mut cold)?;
            config.business.slots.push(slot);
        }
        let app = battle_http::Harness::start(&config, true).await?;
        for (index, case) in cases.iter().enumerate() {
            let entry = &config.business.slots[index];
            let db = lsg_store::readonly(&entry.hot)?;
            let identity: Identity = serde_json::from_str(
                &metadata(&db, "a23:identity")?.context("derived replay identity")?,
            )?;
            let (status, _, _) =
                send(&app, Some(&identity), "/login/top", &json!({}), "login").await?;
            ensure!(status == StatusCode::OK, "replay login");
            let before = lsg_store::state(&db)?;
            if scenarios {
                let rev = revision(&db)?;
                let q = case["quest"].as_i64().context("replay source quest")?;
                let p = case["phase"].as_i64().context("replay phase")?;
                let war = case["war_id"].to_string();
                let probe = json!({"questId":case["fields"]["questId"],"questPhase":p});
                let (status, _, setup_s) = send(
                    &app,
                    Some(&identity),
                    "/battle/setupScenario",
                    &probe,
                    "probe",
                )
                .await?;
                ensure!(
                    (status == StatusCode::OK) == (case["admitted"] == true)
                        && (status == StatusCode::OK || status == StatusCode::BAD_REQUEST)
                        && revision(&db)? == rev
                        && lsg_store::state(&db)? == before,
                    "source scenario admission differs for {q}/{p}"
                );
                let (status, payload, result_s) = send(
                    &app,
                    Some(&identity),
                    "/battle/scenario",
                    &case["fields"],
                    "complete",
                )
                .await?;
                let after = lsg_store::state(&db)?;
                if case["rejected"] == true {
                    ensure!(
                        status == StatusCode::BAD_REQUEST
                            && revision(&db)? == rev
                            && after == before,
                        "source scenario rejection differs for {q}/{p}"
                    );
                    evidence.push(json!({"profile":profile,"war":case["war_id"],"quest":q,"phase":p,"rejected":true,"zero_write":true}));
                    continue;
                }
                ensure!(
                    status == StatusCode::OK
                        && revision(&db)? == rev + 1
                        && payload["response"][0]["nid"] == "battle_scenario",
                    "source scenario completion differs for {q}/{p}"
                );
                let mut expected = before.clone();
                for field in ["stone", "freeStone"] {
                    let delta = case["expected_win"]["userGame"][0][field]
                        .as_i64()
                        .context("source reward")?
                        - case["before"]["userGame"][0][field]
                            .as_i64()
                            .context("source balance")?;
                    expected["userGame"][0][field] =
                        json!(before["userGame"][0][field].as_i64().context("balance")? + delta);
                }
                if case["expected_win"]["userGame"][0]["updatedAt"]
                    != case["before"]["userGame"][0]["updatedAt"]
                {
                    expected["userGame"][0]["updatedAt"] =
                        after["userGame"][0]["updatedAt"].clone();
                }
                ensure!(
                    after == expected,
                    "scenario canonical tables or resources differ for {q}/{p}"
                );
                let journal = tutorial_completion::stage(&db)?;
                let round = &journal["parallel_story_replay"]["chapters"][&war]["rounds"]["1"];
                let target = &case["expected_journal"]["chapters"][&war]["rounds"]["1"];
                ensure!(
                    round["phases"] == target["phases"]
                        && round["routes"] == target["routes"]
                        && round["rewards"].get(format!("{q}/{p}")).is_some(),
                    "scenario cursor or reward receipt differs"
                );
                for (key, want) in [
                    ("complete", StatusCode::OK),
                    ("duplicate", StatusCode::BAD_REQUEST),
                ] {
                    let (status, _, _) = send(
                        &app,
                        Some(&identity),
                        "/battle/scenario",
                        &case["fields"],
                        key,
                    )
                    .await?;
                    ensure!(
                        status == want
                            && revision(&db)? == rev + 1
                            && lsg_store::state(&db)? == after,
                        "replay scenario retry or duplicate changed canonical history"
                    );
                }
                evidence.push(json!({"profile":profile,"war":case["war_id"],"quest":q,"phase":p,
                    "passed":true,"canonical_histories_preserved":true,"setup_seconds":setup_s,"result_seconds":result_s}));
                continue;
            }
            if party_case(case) {
                let war = case["war_id"].to_string();
                let deck = &case["stage"]["parallel_story_replay"]["chapters"][&war]["rounds"]["1"]
                    ["mechanism_tables"]["userEventDeck"][0];
                let fields = json!({"questId":case["fields"]["questId"],"phase":case["phase"],"eventId":deck["eventId"],"restartWave":0,
                    "deckInfo":STANDARD.encode(lsg_crypto_codec::msgpack_encode(&deck["deckInfo"])?),
                    "grandSvtInfo":STANDARD.encode(lsg_crypto_codec::msgpack_encode(&Value::Null)?)});
                let start = revision(&db)?;
                for _ in 0..2 {
                    let (status, _, _) = send(
                        &app,
                        Some(&identity),
                        "/eventDeck/setup",
                        &fields,
                        "round-party",
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK
                            && revision(&db)? == start + 1
                            && lsg_store::state(&db)? == before,
                        "replay party save/retry war {war} status {status}"
                    );
                }
                let stage = tutorial_completion::stage(&db)?;
                ensure!(
                    stage["parallel_story_replay"]["chapters"][&war]["rounds"]["1"]["mechanism_tables"]
                        ["userEventDeck"][0]["deckInfo"]
                        == deck["deckInfo"],
                    "saved replay deck differs"
                );
            }
            let rev = revision(&db)?;
            let (status, payload, setup_s) = send(
                &app,
                Some(&identity),
                "/battle/setup",
                &case["fields"],
                "replay-setup",
            )
            .await?;
            if case["rejected"] == true {
                ensure!(
                    status == StatusCode::BAD_REQUEST
                        && revision(&db)? == rev
                        && lsg_store::state(&db)? == before,
                    "golden replay refusal changed WAL"
                );
                evidence.push(json!({"profile":profile,"quest":case["quest"],"rejected":true,"zero_write":true}));
                continue;
            }
            ensure!(status == StatusCode::OK, "HTTP replay setup: {payload}");
            let active = lsg_store::state(&db)?;
            let battle = &active["battle"][0];
            let id = battle["id"].as_i64().context("replay battle ID")?;
            let q = case["quest"].as_i64().context("replay source quest")?;
            let p = case["phase"].as_i64().context("replay source phase")?;
            ensure!(
                revision(&db)? == rev + 1
                    && active["userQuest"] == before["userQuest"]
                    && battle["questId"] == q
                    && battle["questPhase"] == p,
                "HTTP replay canonical setup"
            );
            let delivered = ["replaced", "updated"]
                .iter()
                .find_map(|z| {
                    payload["cache"][*z]["battle"]
                        .as_array()
                        .and_then(|r| r.first())
                })
                .context("replay delivered battle")?;
            ensure!(
                delivered["questId"] == q + 1_600_000_000,
                "replay wire alias"
            );
            let (status, _, _) = send(
                &app,
                Some(&identity),
                "/battle/setup",
                &case["fields"],
                "replay-setup",
            )
            .await?;
            ensure!(
                status == StatusCode::OK
                    && revision(&db)? == rev + 1
                    && lsg_store::state(&db)? == active,
                "replay setup retry"
            );
            let (status, _, _) = send(
                &app,
                Some(&identity),
                "/battle/resume",
                &json!({"battleId":id,"questId":q+1_600_000_000,"questPhase":p}),
                "replay-resume",
            )
            .await?;
            ensure!(
                status == StatusCode::OK && revision(&db)? == rev + 1,
                "replay resume alias zero write"
            );
            ensure!(
                case["report"]["battleId"] == id,
                "source replay battle allocator changed"
            );
            let result = json!({"result":case["wire"]});
            let (status, payload, result_s) = send(
                &app,
                Some(&identity),
                "/battle/result",
                &result,
                "replay-result",
            )
            .await?;
            ensure!(status == StatusCode::OK, "HTTP replay result: {payload}");
            ensure!(
                ["replaced", "updated"]
                    .iter()
                    .any(|z| payload["cache"][*z]["userQuest"]
                        .as_array()
                        .is_some_and(|rows| rows
                            .iter()
                            .any(|r| r["questId"] == q + 1_600_000_000 && r["questPhase"] == p))),
                "replay cursor must be delivered through A19 after victory"
            );
            let after = lsg_store::state(&db)?;
            ensure!(
                revision(&db)? == rev + 2
                    && rows(&after, "battle")?.is_empty()
                    && after["userQuest"] == before["userQuest"],
                "replay result canonical state"
            );
            let stage = tutorial_completion::stage(&db)?;
            ensure!(
                stage.get("active_parallel_replay").is_none(),
                "replay result retained active ticket"
            );
            let war = case["war_id"].to_string();
            let round = &stage["parallel_story_replay"]["chapters"][&war]["rounds"]["1"];
            ensure!(
                round["phases"][q.to_string()] == p
                    && round["rewards"].get(format!("{q}/{p}")).is_some(),
                "HTTP replay reward receipt"
            );
            let (status, _, _) = send(
                &app,
                Some(&identity),
                "/battle/result",
                &result,
                "replay-result",
            )
            .await?;
            ensure!(
                status == StatusCode::OK
                    && revision(&db)? == rev + 2
                    && lsg_store::state(&db)? == after,
                "replay result retry duplicated reward"
            );
            let (status, _, _) = send(
                &app,
                Some(&identity),
                "/battle/setup",
                &case["fields"],
                "replay-duplicate-phase",
            )
            .await?;
            ensure!(
                status == StatusCode::BAD_REQUEST
                    && revision(&db)? == rev + 2
                    && lsg_store::state(&db)? == after,
                "replay phase duplicate not rejected atomically"
            );
            let bookmark = lsg_store::bookmark(
                &entry.hot,
                &config.runtime.bookmarks.join(format!("{index}.sqlite")),
            )?;
            let reset = json!({"questId":1_700_000_000+case["war_id"].as_i64().context("replay war")?,"questPhase":1,"routeSelect":[]});
            let (status, payload, _) = send(
                &app,
                Some(&identity),
                "/battle/scenario",
                &reset,
                "replay-round-two",
            )
            .await?;
            ensure!(status == StatusCode::OK, "HTTP replay reset: {payload}");
            let second = tutorial_completion::stage(&db)?;
            let chapter = &second["parallel_story_replay"]["chapters"][&war];
            ensure!(
                chapter["round"] == 2
                    && chapter["rounds"]["1"] == *round
                    && lsg_store::state(&db)? == after,
                "replay reset must retain prior round and canonical resources"
            );
            for (operation, seconds, limit) in [
                ("setup", setup_s, 0.5),
                ("result", result_s, 0.5),
                ("bookmark", bookmark.seconds, 0.1),
            ] {
                if seconds >= limit {
                    performance_failures.push(json!({"profile":profile,"quest":q,"operation":operation,"seconds":seconds,"limit_seconds":limit}));
                }
            }
            evidence.push(json!({"profile":profile,"quest":q,"phase":p,"war":case["war_id"],"passed":true,"canonical_histories_preserved":true,"reset_retains_rounds":true,"setup_seconds":setup_s,"result_seconds":result_s,"bookmark_seconds":bookmark.seconds}));
        }
        app.stop().await?;
    }
    let receipt = json!({"passed":performance_failures.is_empty(),"functional_passed":true,"performance_passed":performance_failures.is_empty(),"performance_failures":performance_failures,"evidence":evidence,"transport":"loopback-http1-tcp","derived_only":true,"source_master_instances_serial":true,"scope_limited":true});
    std::fs::write(
        source.validation.evidence.join(if scenarios {
            "parallel-scenarios-http-acceptance.json"
        } else if rights {
            "parallel-rights-http-acceptance.json"
        } else {
            "parallel-http-acceptance.json"
        }),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    ensure!(
        performance_failures.is_empty(),
        "replay HTTP functionality passed; {} latency gates failed",
        performance_failures.len()
    );
    Ok(receipt)
}
