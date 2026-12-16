//! Fresh account HTTP progression with real signup, eleven, teaching and main handoff.
use super::*;
use std::{io::BufRead, time::Instant};
use tower::ServiceExt;
pub(super) async fn send(
    app: &battle_http::Harness,
    identity: Option<&Identity>,
    path: &str,
    fields: &Value,
    key: &str,
) -> Result<(StatusCode, Value, f64)> {
    send_with_order(app, identity, path, fields, key, false).await
}
pub(super) async fn send_with_order(
    app: &battle_http::Harness,
    identity: Option<&Identity>,
    path: &str,
    fields: &Value,
    key: &str,
    invariant_setup: bool,
) -> Result<(StatusCode, Value, f64)> {
    let mut form: BTreeMap<String, String> = fields
        .as_object()
        .context("teaching HTTP fields")?
        .iter()
        .map(|(k, v)| {
            (
                k.clone(),
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string()),
            )
        })
        .collect();
    form.insert("idempotencyKey".into(), key.into());
    static SEND_TIME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    form.insert(
        "lastAccessTime".into(),
        SEND_TIME
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            .to_string(),
    );
    if let Some(identity) = identity {
        form.insert("userId".into(), identity.user_id.to_string());
        form.insert("authKey".into(), identity.auth_key.clone());
        form.insert(
            "authCode".into(),
            if invariant_setup && path == "/battle/setup" {
                auth::battle_setup_auth_code(&form, &identity.secret_key)?
            } else {
                auth::auth_code(&form, &identity.secret_key)?
            },
        );
    }
    let request = axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(axum::body::Body::from(auth::encode_form(&form)))?;
    let started = Instant::now();
    let response = app.clone().oneshot(request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
    let seconds = started.elapsed().as_secs_f64();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({"error":String::from_utf8_lossy(&bytes)}));
    Ok((status, value, seconds))
}

type Factory = fn(&Config, Arc<Mutex<Gateway>>, String) -> Result<Router>;
type Companion = Option<(battle_http::Harness, String)>;

async fn start_pair(
    c: &Config,
    factory: Option<Factory>,
) -> Result<(battle_http::Harness, Companion)> {
    let Some(factory) = factory else {
        return Ok((battle_http::Harness::start(c, true).await?, None));
    };
    let gateway = Arc::new(Mutex::new(Gateway::load(c)?));
    let key = random_key()?;
    let panel = factory(c, gateway.clone(), key.clone())?;
    let game = super::super::shared_router(gateway)?;
    Ok((
        battle_http::Harness::from_router(game, true).await?,
        Some((battle_http::Harness::from_router(panel, true).await?, key)),
    ))
}
async fn panel_request(panel: &Companion, slot: usize, action: &str) -> Result<f64> {
    let (http, key) = panel.as_ref().context("companion absent")?;
    let request = axum::http::Request::post("/api")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {key}"))
        .body(axum::body::Body::from(
            json!({"action":action,"id":slot,"confirm":true}).to_string(),
        ))?;
    let start = Instant::now();
    let response = http.clone().oneshot(request).await?;
    ensure!(response.status().is_success(), "panel {action} failed");
    let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024).await?;
    let result: Value = serde_json::from_slice(&bytes)?;
    if action == "status" {
        ensure!(
            result["slots"].as_array().is_some_and(|s| s.len() == 4) && result["recent"].is_array(),
            "panel snapshot"
        );
    } else {
        ensure!(result["ok"] == true, "panel operation");
    }
    Ok(start.elapsed().as_secs_f64())
}
pub async fn verify(source: &Config) -> Result<Value> {
    run(source, None, false).await
}
pub async fn verify_with_panel(source: &Config, factory: Factory) -> Result<Value> {
    run(source, Some(factory), false).await
}
/// Prepare a fresh test account for the native client's first formation save.
pub async fn prepare_first_deck(source: &Config) -> Result<Value> {
    run(source, None, true).await
}
async fn run(source: &Config, factory: Option<Factory>, handoff: bool) -> Result<Value> {
    let mut cases = Vec::new();
    for line in std::io::BufReader::new(std::fs::File::open(
        source
            .validation
            .evidence
            .join("teaching-vectors.private.jsonl"),
    )?)
    .lines()
    {
        let case: Value = serde_json::from_str(&line?)?;
        if case["kind"] != "header" {
            cases.push(case);
        }
    }
    ensure!(
        cases.iter().filter(|r| r["kind"] == "signup").count() == 8,
        "all four fresh identities in both profiles required"
    );
    let mut profiles = Vec::new();
    for profile in ["canonical", "offline_boosted"] {
        if handoff && profile != "offline_boosted" {
            continue;
        }
        let mut config = source.clone();
        config.business.economy = profile.into();
        config.business.battle_runtime = Some(
            source
                .validation
                .evidence
                .join("battle-runtime.private.json"),
        );
        let root = source.validation.evidence.join(format!(
            "teaching-http-{}-{}",
            stamp()?,
            economy_rules::random_below(1000000)?
        ));
        config.runtime.root = root.clone();
        config.runtime.saves = root.join("saves");
        config.runtime.audit = root.join("audit");
        config.runtime.cache = root.join("cache");
        config.runtime.bookmarks = root.join("bookmarks");
        config.runtime.errors = root.join("errors");
        config.runtime.transfers = root.join("transfers");
        std::fs::create_dir(&root)?;
        for directory in [
            &config.runtime.saves,
            &config.runtime.audit,
            &config.runtime.cache,
            &config.runtime.bookmarks,
            &config.runtime.errors,
            &config.runtime.transfers,
        ] {
            std::fs::create_dir_all(directory)?;
        }
        config.business.slots.clear();
        for slot in 0..4 {
            let initial = cases
                .iter()
                .find(|r| r["profile"] == profile && r["slot"] == slot && r["kind"] == "signup")
                .context("source fresh teaching account")?;
            let entry = lsg_config::BusinessSlot {
                name: format!("teaching-slot-{slot}"),
                hot: config.runtime.saves.join(format!("{slot}.sqlite")),
                cold: config.runtime.audit.join(format!("{slot}.sqlite")),
            };
            lsg_store::create_account(&entry.hot, &entry.cold, &initial["before"])?;
            let (mut hot, mut cold) = lsg_store::open_pair(&entry.hot, &entry.cold)?;
            lsg_store::commit_operation(
                &mut hot,
                0,
                &Map::new(),
                &BTreeMap::from([(
                    tutorial_completion::STAGE.into(),
                    serde_json::to_string(
                        &json!({"registered":false,"signed_up":false,"completed":false,"teaching_deck_saved":false}),
                    )?,
                )]),
                &BTreeMap::new(),
                &json!({"fixture":"fresh source identity before registration"}),
            )?;
            lsg_store::flush_audit(&mut hot, &mut cold)?;
            config.business.slots.push(entry);
        }
        let (game, mut panel) = start_pair(&config, factory).await?;
        let mut app = Some(game);
        let mut timings = Vec::new();
        let mut evidence = Vec::new();
        for slot in 0..4 {
            let entry = &config.business.slots[slot];
            let db = lsg_store::readonly(&entry.hot)?;
            let identity: Identity = serde_json::from_str(
                &metadata(&db, "a23:identity")?.context("HTTP teaching identity")?,
            )?;
            let (status, registration, _) = send(
                app.as_ref().context("HTTP app")?,
                None,
                "/account/regist",
                &json!({"slot":entry.name}),
                &format!("register-{slot}"),
            )
            .await?;
            ensure!(
                status == StatusCode::OK
                    && registration["response"][0]["nid"] == "regist_account"
                    && tutorial_completion::stage(&db)?["registered"] == true,
                "teaching native registration failed"
            );
            let mut setup_count = 0;
            let mut wins = 0;
            let mut setup_peak = 0_f64;
            let mut result_peak = 0_f64;
            let mut preview = None;
            let mut preview_confirmed = false;
            for (index, case) in cases
                .iter()
                .filter(|r| r["profile"] == profile && r["slot"].as_u64() == Some(slot as u64))
                .enumerate()
            {
                let kind = case["kind"].as_str().context("teaching HTTP kind")?;
                let before = lsg_store::state(&db)?;
                let rev = revision(&db)?;
                if handoff && kind == "deck" {
                    let stage = tutorial_completion::stage(&db)?;
                    ensure!(
                        stage["signed_up"] == true
                            && stage["completed"] == false
                            && stage["teaching_deck_saved"] == false
                            && wins == 3
                            && rows(&before, "battle")?.is_empty()
                            && before["userDeck"][0]["deckInfo"]["svts"][1]["userSvtId"] == 0,
                        "first formation already saved or tutorial not ready"
                    );
                    let game = app.take().context("teaching checkpoint")?;
                    let (status, _, _) = send(
                        &game,
                        Some(&identity),
                        "/profile/editName",
                        &json!({"name":"OfflineTest","genderType":1,"message":""}),
                        "handoff-name",
                    )
                    .await?;
                    ensure!(
                        status == StatusCode::OK && revision(&db)? == rev + 1,
                        "name checkpoint for native transfer"
                    );
                    game.stop().await?;
                    return Ok(
                        json!({"derived_directory":root,"slot":slot,"profile":profile,
                        "revision":rev+1,"wins":wins,"stage":stage,"next":"/deck/setup"}),
                    );
                }
                let (path, fields) = match kind {
                    "signup" => ("/signup/top", json!({})),
                    "setup" | "main_setup" => ("/battle/setup", case["fields"].clone()),
                    "win" | "main_win" => {
                        ("/battle/result", json!({"result":case["detail"]["wire"]}))
                    }
                    "gacha" => ("/gacha/draw", case["fields"].clone()),
                    "flag" => ("/tutorial/set", case["fields"].clone()),
                    "follower" => ("/follower/list", case["fields"].clone()),
                    "deck" => {
                        let mut decks = before["userDeck"].clone();
                        if case["fields"]["userDeck"][0]["deckInfo"]["svts"][1]["userSvtId"]
                            .as_i64()
                            .is_some_and(|id| id > 0)
                        {
                            let owned = rows(&before, "userSvt")?
                                .iter()
                                .find(|r| {
                                    r["svtId"].as_i64().is_some_and(|id| {
                                        (100000..1000000).contains(&id) && id != 800100
                                    })
                                })
                                .context("actual summoned teaching servant")?;
                            decks[0]["deckInfo"]["svts"][1]["userSvtId"] = owned["id"].clone();
                        }
                        (
                            "/deck/setup",
                            json!({"userDeck":decks,"activeDeckId":before["userGame"][0]["activeDeckId"]}),
                        )
                    }
                    _ => bail!("unknown teaching HTTP operation"),
                };
                let key = format!("teaching-{index}");
                let game_request = send(
                    app.as_ref().context("HTTP app")?,
                    Some(&identity),
                    path,
                    &fields,
                    &key,
                );
                let stress = panel.is_some() && slot >= 2;
                let operation = if kind.ends_with("setup") {
                    "backup"
                } else if kind.ends_with("win") {
                    "verify_assets"
                } else {
                    "status"
                };
                let concurrent = async {
                    if stress {
                        let (status, other) = tokio::try_join!(
                            panel_request(&panel, slot, "status"),
                            panel_request(&panel, slot, operation)
                        )?;
                        Ok::<_, anyhow::Error>(Some([status, other]))
                    } else {
                        Ok(None)
                    }
                };
                let ((status, payload, seconds), parallel) =
                    tokio::try_join!(game_request, concurrent)?;
                if panel.is_some() {
                    let bookmark = if kind.ends_with("setup") {
                        Some(
                            lsg_store::bookmark(
                                &entry.hot,
                                &config
                                    .runtime
                                    .bookmarks
                                    .join(format!("slot-{slot}-{index}.sqlite")),
                            )?
                            .seconds,
                        )
                    } else {
                        None
                    };
                    timings.push(json!({"slot":slot,"kind":kind,"seconds":seconds,"concurrent":stress,"panel":parallel,"action":operation,"bookmark":bookmark}));
                }
                ensure!(
                    status == StatusCode::OK,
                    "teaching HTTP {kind} slot {slot} profile {profile}: {payload}"
                );
                let after = lsg_store::state(&db)?;
                if kind == "deck" {
                    let active = &after["userGame"][0]["activeDeckId"];
                    let shown = ["updated", "replaced"]
                        .iter()
                        .filter_map(|zone| payload["cache"][*zone]["userDeck"].as_array())
                        .flatten()
                        .find(|deck| deck["id"] == *active)
                        .context("missing active deck on teaching save")?;
                    let slots = rows(&shown["deckInfo"], "svts")?;
                    ensure!(
                        slots
                            .iter()
                            .any(|s| s["id"] == 3 && s["isFollowerSvt"] == true)
                            && slots
                                .iter()
                                .any(|s| s["id"] == 4 && s["isFollowerSvt"] == false),
                        "teaching save must show the guest at the front before follower selection"
                    );
                    let saved = rows(&after, "userDeck")?
                        .iter()
                        .find(|deck| deck["id"] == *active)
                        .context("active deck not persisted")?;
                    ensure!(
                        rows(&saved["deckInfo"], "svts")?
                            .iter()
                            .any(|s| s["id"] == 4 && s["isFollowerSvt"] == true),
                        "preview must not move the stored guest before selection"
                    );
                    preview = Some(shown.clone());
                }
                if kind == "follower" {
                    let shown = preview.take().context("no guest preview")?;
                    ensure!(
                        rows(&after, "userDeck")?.contains(&shown),
                        "stored formation differs from deck preview"
                    );
                    preview_confirmed = true;
                }
                ensure!(
                    revision(&db)? == rev + 1,
                    "teaching {kind} must publish one atomic WAL revision"
                );
                if kind.ends_with("setup") {
                    setup_count += 1;
                    setup_peak = setup_peak.max(seconds);
                    ensure!(
                        after["battle"].as_array().is_some_and(|r| r.len() == 1),
                        "teaching active battle lost"
                    );
                }
                if kind.ends_with("win") || kind == "win" {
                    wins += 1;
                    result_peak = result_peak.max(seconds);
                    let success = &payload["response"][0]["success"];
                    ensure!(
                        after["battle"] == json!([])
                            && success["oldUserGame"] == before["userGame"],
                        "teaching result snapshot/atomic finish"
                    );
                    if kind == "win" {
                        ensure!(
                            success["phaseClearQp"] == 0 && success["originalPhaseClearQp"] == 0,
                            "teaching cannot invent phase QP"
                        );
                    } else {
                        ensure!(
                            success["originalPhaseClearQp"]
                                .as_i64()
                                .is_some_and(|v| v > 0)
                                && success["phaseClearQp"].as_i64().is_some_and(|v| v > 0),
                            "post-teaching main entered zero-QP branch"
                        );
                    }
                    ensure!(seconds < 0.5, "teaching result latency {seconds}");
                }
                if kind == "gacha" {
                    ensure!(
                        rows(&payload["response"][0]["success"], "gachaInfos")?.len() == 11,
                        "native tutorial eleven result"
                    );
                }
                let (status, _, _) = send(
                    app.as_ref().context("HTTP app")?,
                    Some(&identity),
                    path,
                    &fields,
                    &key,
                )
                .await?;
                ensure!(
                    status == StatusCode::OK
                        && revision(&db)? == rev + 1
                        && lsg_store::state(&db)? == after,
                    "teaching {kind} retry changed resources/progress"
                );
                if kind == "win" && case["fields"]["battleId"] == 802000000000003_i64 {
                    if let Some(previous) = app.take() {
                        previous.stop().await?;
                    }
                    if let Some((old, _)) = panel.take() {
                        old.stop().await?;
                    }
                    let (next, admin) = start_pair(&config, factory).await?;
                    app = Some(next);
                    panel = admin;
                }
            }
            let stage = tutorial_completion::stage(&db)?;
            let after = lsg_store::state(&db)?;
            ensure!(
                preview_confirmed
                    && setup_count == 5
                    && wins == 5
                    && stage["completed"] == true
                    && after["userGame"][0]["tutorial1"]
                        .as_i64()
                        .is_some_and(|f| f & 6 == 6)
                    && rows(&after, "userQuest")?
                        .iter()
                        .any(|r| r["questId"] == 1000003 && r["questPhase"] == 2),
                "complete teaching and ordinary-main handoff required"
            );
            ensure!(setup_peak < 0.5, "teaching setup latency {setup_peak}");
            evidence.push(json!({"slot":slot,"passed":true,"setups":setup_count,"wins":wins,"setup_peak_seconds":setup_peak,"result_peak_seconds":result_peak,"registered_over_HTTP":true,"actual_eleven_and_saved_deck":true,"completed_tutorial":true,"normal_main_nonzero_QP":true,"restart_before_summon":true,"idempotent_every_mutation":true}));
        }
        if let Some(app) = app.take() {
            app.stop().await?;
        }
        if let Some((admin, _)) = panel.take() {
            admin.stop().await?;
        }
        profiles.push(json!({"profile":profile,"evidence":evidence,"derived_directory":root,"timings":timings}));
    }
    ensure!(!handoff, "first deck checkpoint not reached");
    Ok(
        json!({"passed":true,"profiles":profiles,"transport":"loopback-http1-tcp","fresh_master_generated_accounts":true,"source_identities":4,"serial_complete_server_shutdown":true,"original_accounts_not_reset":true,"full_milestone_accepted":false}),
    )
}
