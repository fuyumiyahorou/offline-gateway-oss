//! Replay the first tutorial battle on a disconnected copy of the stopped phone account.
use super::*;
use std::io::BufRead;
async fn send(
    app: &battle_http::Harness,
    identity: Option<&Identity>,
    path: &str,
    fields: &Value,
    key: &str,
) -> Result<(StatusCode, Value, f64)> {
    teaching_http::send_with_order(app, identity, path, fields, key, true).await
}

pub async fn verify(source: &Config) -> Result<Value> {
    let evidence = &source.validation.evidence;
    let inputs = evidence.join("phone-notice-isolated");
    let mut setup = None;
    let mut wire = None;
    for line in std::io::BufReader::new(std::fs::File::open(
        evidence.join("teaching-vectors.private.jsonl"),
    )?)
    .lines()
    {
        let row: Value = serde_json::from_str(&line?)?;
        if row["profile"] != "offline_boosted" || row["slot"] != 0 {
            continue;
        }
        if row["kind"] == "setup" && row["fields"]["questId"] == 1000000 {
            setup = Some(row["fields"].clone());
        } else if row["kind"] == "win" && setup.is_some() {
            wire = Some(row["detail"]["wire"].clone());
            break;
        }
    }
    let mut fields = setup.context("source dream setup")?;
    let wire = wire.context("source dream result")?;
    ensure!(wire.is_string(), "native result wire");
    fields["appVer"] = json!("2.138.3");
    fields["dataVer"] = json!(2121000000);
    fields["dateVer"] = json!(2121000000);
    fields["verCode"] = json!(1);
    let mut config = source.clone();
    config.business.economy = "offline_boosted".into();
    config.business.battle_runtime = Some(evidence.join("battle-runtime.private.json"));
    config.business.story_runtime = None;
    config.business.slots.clear();
    let root = evidence.join(format!(
        "phone-notice-test-{}-{}",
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
    let entry = lsg_config::BusinessSlot {
        name: "phone-isolated".into(),
        hot: config.runtime.saves.join("account.sqlite"),
        cold: config.runtime.audit.join("account.sqlite"),
    };
    let pins: Value = serde_json::from_slice(&std::fs::read(inputs.join("source-hashes.json"))?)?;
    for (base, path) in [("saves", &entry.hot), ("audit", &entry.cold)] {
        for suffix in ["", "-wal"] {
            let name = format!("{base}.sqlite{suffix}");
            let bytes = std::fs::read(inputs.join(&name))?;
            ensure!(pins[&name] == digest(&bytes), "phone snapshot changed");
            std::fs::write(
                path.with_file_name(format!("account.sqlite{suffix}")),
                bytes,
            )?;
        }
    }
    // Publish the verified pair with a marker pointing only at the new audit copy.
    std::fs::write(
        entry.hot.with_extension("complete.json"),
        serde_json::to_vec(&json!({"schema":1,"cold":entry.cold.canonicalize()?}))?,
    )?;
    config.business.slots.push(entry.clone());
    let app = battle_http::Harness::start(&config, true).await?;
    let db = lsg_store::readonly(&entry.hot)?;
    let identity: Identity =
        serde_json::from_str(&metadata(&db, "a23:identity")?.context("isolated registration")?)?;
    let stage = tutorial_completion::stage(&db)?;
    let initial = lsg_store::state(&db)?;
    let rev = revision(&db)?;
    ensure!(
        stage["signed_up"] == true
            && stage["completed"] == false
            && initial["battle"] == json!([])
            && initial["userQuest"] == json!([]),
        "unexpected phone progress"
    );
    let resume = json!({"battleId":0,"questId":1000000,"questPhase":1,"usedTurnList":[]});
    let (status, _, _) = send(
        &app,
        Some(&identity),
        "/battle/resume",
        &resume,
        "phone-idle",
    )
    .await?;
    ensure!(
        status == StatusCode::OK && revision(&db)? == rev,
        "idle first battle probe"
    );
    for (field, value) in [
        ("enemySelect", -2),
        ("questSelect", 1),
        ("itemId", 1),
        ("restartWave", 1),
        ("questPhase", 0),
        ("userEquipId", 1),
    ] {
        let mut bad = fields.clone();
        bad[field] = json!(value);
        let (status, _, _) = send(
            &app,
            Some(&identity),
            "/battle/setup",
            &bad,
            &format!("bad-{field}"),
        )
        .await?;
        ensure!(
            status == StatusCode::BAD_REQUEST
                && revision(&db)? == rev
                && lsg_store::state(&db)? == initial,
            "invalid {field} mutated the phone copy"
        );
    }
    fields["questSelect"] = json!(0);
    fields["enemySelect"] = json!(0);
    fields["activeDeckId"] = json!(1);
    let (status, reply, setup_s) = send(
        &app,
        Some(&identity),
        "/battle/setup",
        &fields,
        "phone-dream",
    )
    .await?;
    ensure!(
        status == StatusCode::OK && revision(&db)? == rev + 1,
        "dream setup failed ({status})"
    );
    let active = lsg_store::state(&db)?;
    let battle = &active["battle"][0];
    let id = battle["id"].as_i64().context("active battle ID")?;
    ensure!(
        battle["questId"] == 1000000
            && battle["questPhase"] == 1
            && !rows(&battle["battleInfo"], "enemyDeck")?.is_empty()
            && ["updated", "replaced"]
                .iter()
                .any(|k| reply["cache"][*k]["battle"][0]["id"] == id),
        "dream battle not delivered"
    );
    let (status, _, _) = send(
        &app,
        Some(&identity),
        "/battle/setup",
        &fields,
        "phone-dream",
    )
    .await?;
    ensure!(
        status == StatusCode::OK && revision(&db)? == rev + 1 && lsg_store::state(&db)? == active,
        "setup retry changed battle"
    );
    let (status, _, _) = send(
        &app,
        Some(&identity),
        "/battle/resume",
        &json!({"battleId":id,"questId":1000000,"questPhase":1,"usedTurnList":[]}),
        "phone-active",
    )
    .await?;
    ensure!(
        status == StatusCode::OK && revision(&db)? == rev + 1,
        "active dream resume"
    );
    let result = json!({"result":wire});
    let (status, _, result_s) = send(
        &app,
        Some(&identity),
        "/battle/result",
        &result,
        "phone-win",
    )
    .await?;
    let won = lsg_store::state(&db)?;
    ensure!(
        status == StatusCode::OK
            && revision(&db)? == rev + 2
            && won["battle"] == json!([])
            && rows(&won, "userQuest")?
                .iter()
                .any(|q| q["questId"] == 1000000 && q["clearNum"] == 1),
        "dream result not settled"
    );
    let (status, _, _) = send(
        &app,
        Some(&identity),
        "/battle/result",
        &result,
        "phone-win",
    )
    .await?;
    ensure!(
        status == StatusCode::OK && revision(&db)? == rev + 2 && lsg_store::state(&db)? == won,
        "dream result retry"
    );
    app.stop().await?;
    Ok(
        json!({"passed":true,"transport":"loopback-http1-tcp","derived_phone_wal":true,"quest":1000000,"phase":1,"selectors":[0,0],"activeDeckId":1,"setup_signature_order":"dotnet-invariant","negative_cases":6,"revisions":2,"resume_idle_and_active":true,"setup_seconds":setup_s,"result_seconds":result_s,"setup_and_result_retries":true,"actual_request_body_available":false,"device_retested":false,"notice_rendered_verified":false}),
    )
}
