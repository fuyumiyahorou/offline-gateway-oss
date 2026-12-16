//! Disposable four-slot authenticated TCP acceptance. Golden replay runs only after stop.
use super::*;
use std::{io::BufRead, time::Instant};
use tower::ServiceExt;
fn counts(db: &Connection) -> Result<BTreeMap<String, i64>> {
    let mut statement = db.prepare("SELECT k,v FROM counters")?;
    Ok(statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
fn set_stage(entry: &lsg_config::BusinessSlot, stage: &Value) -> Result<()> {
    let (mut hot, mut cold) = lsg_store::open_pair(&entry.hot, &entry.cold)?;
    let rev = revision(&hot)?;
    let counters = counts(&hot)?;
    lsg_store::commit_operation(
        &mut hot,
        rev,
        &Map::new(),
        &BTreeMap::from([(
            tutorial_completion::STAGE.into(),
            serde_json::to_string(stage)?,
        )]),
        &counters,
        &json!({"fixture":"canonical-story-stage"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    Ok(())
}
async fn send(
    app: &battle_http::Harness,
    identity: &Identity,
    path: &str,
    key: &str,
    case: &Value,
    bad: bool,
) -> Result<(StatusCode, Value, f64)> {
    let mut fields = BTreeMap::from([
        ("idempotencyKey".into(), key.into()),
        ("userId".into(), identity.user_id.to_string()),
        ("authKey".into(), identity.auth_key.clone()),
    ]);
    static TRANSPORT_TIME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    fields.insert(
        "lastAccessTime".into(),
        TRANSPORT_TIME
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .to_string(),
    );
    if path.starts_with("/battle/") {
        fields.insert("questId".into(), case["key"][0].to_string());
        fields.insert("questPhase".into(), case["key"][1].to_string());
    }
    if path == "/battle/scenario" {
        fields.insert("routeSelect".into(), case["choices"].to_string());
    }
    fields.insert(
        "authCode".into(),
        if bad {
            "bad".into()
        } else {
            auth::auth_code(&fields, &identity.secret_key)?
        },
    );
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(auth::encode_form(&fields)))?;
    let start = Instant::now();
    let response = app.clone().oneshot(request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
    let elapsed = start.elapsed().as_secs_f64();
    let payload = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    Ok((status, payload, elapsed))
}
pub async fn verify(source: &Config, vectors: &std::path::Path) -> Result<Value> {
    let mut lines = std::io::BufReader::new(std::fs::File::open(vectors)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("story HTTP fixture header")??)?;
    let mut samples: BTreeMap<(String, String, usize), (usize, Value)> = BTreeMap::new();
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        if case["variant"] != "ready" || case["rejected"] == true || case["admitted"] != true {
            continue;
        }
        let score = usize::from(case["expected"]["changed"]["userPresentBox"].is_array())
            + usize::from(case["expected"]["changed"]["userItem"].is_array())
            + 2 * usize::from(case["expected"]["changed"]["userSvt"].is_array());
        let key = (
            case["profile"].as_str().context("story profile")?.into(),
            case["domain"].as_str().context("story domain")?.into(),
            case["slot"].as_u64().context("story slot")? as usize,
        );
        if samples.get(&key).is_none_or(|(old, _)| score > *old) {
            samples.insert(key, (score, case));
        }
    }
    ensure!(
        samples.len() == 32,
        "four domains, four slots and two story profiles required: {}",
        samples.len()
    );
    let root = source.validation.evidence.join(format!(
        "story-http-{}",
        economy_rules::random_below(1_000_000_000)?
    ));
    std::fs::create_dir_all(&root)?;
    let captures = source
        .validation
        .evidence
        .join("story-http-captures.private.jsonl");
    ensure!(
        !captures.exists(),
        "archive previous story HTTP captures before rerun"
    );
    let mut output = std::io::BufWriter::new(std::fs::File::create(&captures)?);
    use std::io::Write;
    writeln!(
        output,
        "{}",
        json!({"kind":"header","source_master_sha256":header["source_master_sha256"]})
    )?;
    let mut evidence = Vec::new();
    for profile in ["canonical", "offline_boosted"] {
        for domain in ["pre-russia", "post-russia", "main-interlude", "servant"] {
            let mut config = source.clone();
            config.business.economy = profile.into();
            config.business.battle_runtime = None;
            config.business.summon_catalog = None;
            config.business.slots.clear();
            let batch = root.join(format!("{profile}-{domain}"));
            config.runtime.root = batch.clone();
            config.runtime.saves = batch.join("saves");
            config.runtime.audit = batch.join("audit");
            config.runtime.cache = batch.join("cache");
            config.runtime.bookmarks = batch.join("bookmarks");
            config.runtime.errors = batch.join("errors");
            config.runtime.transfers = batch.join("transfers");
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
            for slot in 0..4 {
                let case = &samples[&(profile.into(), domain.into(), slot)].1;
                let mut before = header["slots"][slot].clone();
                for (k, v) in case["overrides"]
                    .as_object()
                    .context("story HTTP overrides")?
                {
                    before[k] = v.clone();
                }
                let entry = lsg_config::BusinessSlot {
                    name: format!("story-{slot}"),
                    hot: config.runtime.saves.join(format!("slot-{slot}.sqlite")),
                    cold: config.runtime.audit.join(format!("slot-{slot}.sqlite")),
                };
                lsg_store::create_account(&entry.hot, &entry.cold, &before)?;
                let (mut hot, mut cold) = lsg_store::open_pair(&entry.hot, &entry.cold)?;
                lsg_store::commit_operation(
                    &mut hot,
                    0,
                    &Map::new(),
                    &BTreeMap::from([(
                        tutorial_completion::STAGE.into(),
                        serde_json::to_string(&case["stage"])?,
                    )]),
                    &serde_json::from_value(header["counters"][slot].clone())?,
                    &json!({"fixture":"source-derived-narrative"}),
                )?;
                lsg_store::flush_audit(&mut hot, &mut cold)?;
                config.business.slots.push(entry);
            }
            let app = battle_http::Harness::start(&config, true).await?;
            let mut peers: Vec<_> = config
                .business
                .slots
                .iter()
                .map(|s| lsg_store::readonly(&s.hot).and_then(|db| lsg_store::state(&db)))
                .collect::<Result<_>>()?;
            let mut replays = Vec::new();
            let mut batch_captures = Vec::new();
            for (slot, entry) in config.business.slots.iter().enumerate() {
                let case = &samples[&(profile.into(), domain.into(), slot)].1;
                let db = lsg_store::readonly(&entry.hot)?;
                let identity: Identity = serde_json::from_str(
                    &metadata(&db, "a23:identity")?.context("story identity")?,
                )?;
                let (status, login, _) =
                    send(&app, &identity, "/login/top", "warm-login", case, false).await?;
                ensure!(status == StatusCode::OK, "narrative warm login failed");
                let mut blocked = case["stage"].clone();
                blocked["completed"] = json!(false);
                set_stage(entry, &blocked)?;
                let blocked_rev = revision(&db)?;
                let blocked_state = lsg_store::state(&db)?;
                for path in ["/battle/setupScenario", "/battle/scenario"] {
                    let (status, _, _) =
                        send(&app, &identity, path, "tutorial-incomplete", case, false).await?;
                    ensure!(
                        status != StatusCode::OK
                            && revision(&db)? == blocked_rev
                            && lsg_store::state(&db)? == blocked_state,
                        "incomplete tutorial story operation wrote state"
                    );
                }
                set_stage(entry, &case["stage"])?;
                let before = lsg_store::state(&db)?;
                let initial = revision(&db)?;
                let initial_counts = counts(&db)?;
                let (status, _, _) = send(
                    &app,
                    &identity,
                    "/battle/scenario",
                    "bad-signature",
                    case,
                    true,
                )
                .await?;
                ensure!(
                    status != StatusCode::OK
                        && revision(&db)? == initial
                        && lsg_store::state(&db)? == before,
                    "bad signature changed narrative state"
                );
                let (status, preflight, setup_s) = send(
                    &app,
                    &identity,
                    "/battle/setupScenario",
                    "preflight",
                    case,
                    false,
                )
                .await?;
                ensure!(
                    status == StatusCode::OK
                        && revision(&db)? == initial
                        && lsg_store::state(&db)? == before,
                    "narrative preflight must be readonly"
                );
                let mut invalid = case.clone();
                invalid["choices"] = json!([0]);
                let (status, _, _) = send(
                    &app,
                    &identity,
                    "/battle/scenario",
                    "bad-route",
                    &invalid,
                    false,
                )
                .await?;
                ensure!(
                    status != StatusCode::OK
                        && revision(&db)? == initial
                        && lsg_store::state(&db)? == before,
                    "invalid route changed narrative state"
                );
                invalid["key"][1] = json!(99999);
                let (status, _, _) = send(
                    &app,
                    &identity,
                    "/battle/setupScenario",
                    "unknown-phase",
                    &invalid,
                    false,
                )
                .await?;
                ensure!(
                    status != StatusCode::OK && revision(&db)? == initial,
                    "unknown scenario phase wrote state"
                );
                let (status, payload, result_s) =
                    send(&app, &identity, "/battle/scenario", "complete", case, false).await?;
                ensure!(
                    status == StatusCode::OK,
                    "narrative HTTP completion failed {profile} {domain} slot {slot}: {payload}"
                );
                ensure!(
                    revision(&db)? == initial + 1,
                    "narrative completion must be one WAL commit"
                );
                let after = lsg_store::state(&db)?;
                let after_counts = counts(&db)?;
                let success = payload["response"][0]["success"].clone();
                ensure!(
                    payload["response"][0]["nid"] == "battle_scenario",
                    "native scenario nid differs"
                );
                let (status, retry, _) =
                    send(&app, &identity, "/battle/scenario", "complete", case, false).await?;
                ensure!(
                    status == StatusCode::OK
                        && retry["response"][0]["success"] == success
                        && revision(&db)? == initial + 1
                        && lsg_store::state(&db)? == after
                        && counts(&db)? == after_counts,
                    "narrative retry regranted or changed state"
                );
                invalid = case.clone();
                invalid["choices"] = json!([1]);
                let (status, _, _) = send(
                    &app,
                    &identity,
                    "/battle/scenario",
                    "complete",
                    &invalid,
                    false,
                )
                .await?;
                ensure!(
                    status != StatusCode::OK
                        && revision(&db)? == initial + 1
                        && lsg_store::state(&db)? == after,
                    "narrative replay payload conflict wrote state"
                );
                peers[slot] = after.clone();
                for (peer, saved) in config.business.slots.iter().zip(&peers) {
                    ensure!(
                        lsg_store::state(&lsg_store::readonly(&peer.hot)?)? == *saved,
                        "cross-slot narrative write"
                    );
                }
                replays.push((
                    slot,
                    identity,
                    case.clone(),
                    success.clone(),
                    after.clone(),
                    after_counts.clone(),
                    initial + 1,
                ));
                batch_captures.push(json!({"profile":profile,"domain":domain,"slot":slot,"key":case["key"],"choices":case["choices"],"stage":case["stage"],"before":before,"counters":initial_counts,"at":payload["cache"]["serverTime"],"after":after,"after_counters":after_counts,"success":success,"login_cache":login["cache"],"preflight_cache":preflight["cache"],"result_cache":payload["cache"]}));
                evidence.push(json!({"profile":profile,"domain":domain,"slot":slot,"quest":case["key"],"setup_seconds":setup_s,"result_seconds":result_s,"single_commit":true,"preflight_readonly":true,"failure_zero_write":true,"retry_no_reward":true,"peers_unchanged":true}));
            }
            app.stop().await?;
            let restarted = battle_http::Harness::start(&config, true).await?;
            for (slot, identity, case, success, after, after_counts, rev) in replays {
                let (status, payload, _) = send(
                    &restarted,
                    &identity,
                    "/battle/scenario",
                    "complete",
                    &case,
                    false,
                )
                .await?;
                let db = lsg_store::readonly(&config.business.slots[slot].hot)?;
                ensure!(
                    status == StatusCode::OK
                        && payload["response"][0]["success"] == success
                        && revision(&db)? == rev
                        && lsg_store::state(&db)? == after
                        && counts(&db)? == after_counts,
                    "narrative restart replay changed state"
                );
            }
            restarted.stop().await?;
            for capture in batch_captures {
                writeln!(output, "{capture}")?;
            }
            output.flush()?;
        }
    }
    Ok(
        json!({"passed":true,"cases":evidence.len(),"loopback_only":true,"fully_stopped":true,"evidence":evidence,"golden_http_comparison_pending":true}),
    )
}
