use super::*;
use tower::ServiceExt;
#[tokio::test]
async fn tutorial_http_refuses_forged_completion_summon_flag_and_early_formation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let (mut hot, mut cold) = lsg_store::open_pair(
        &config.business.slots[0].hot,
        &config.business.slots[0].cold,
    )?;
    let mut tables = lsg_store::state(&hot)?;
    tables["userGame"][0]["tutorial1"] = json!(0);
    lsg_store::commit_operation(
        &mut hot,
        0,
        json!({"userGame":tables["userGame"]})
            .as_object()
            .context("teaching fixture")?,
        &BTreeMap::from([(
            tutorial_completion::STAGE.into(),
            serde_json::to_string(
                &json!({"registered":true,"signed_up":true,"completed":false,"teaching_deck_saved":false}),
            )?,
        )]),
        &BTreeMap::new(),
        &json!({"fixture":"uncompleted teaching"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    let app = router(&config)?;
    let db = lsg_store::readonly(&config.business.slots[0].hot)?;
    let identity: Identity =
        serde_json::from_str(&metadata(&db, "a23:identity")?.context("teaching identity")?)?;
    let before = lsg_store::state(&db)?;
    let rev = revision(&db)?;
    for (path, extra) in [
        ("/tutorial/set", vec![("flagId", "101")]),
        ("/tutorial/set", vec![("flagId", "102")]),
        ("/tutorial/clear", vec![]),
        (
            "/deck/setup",
            vec![("activeDeckId", "1"), ("userDeck", "[]")],
        ),
    ] {
        let mut fields = BTreeMap::from([
            ("userId".into(), identity.user_id.to_string()),
            ("authKey".into(), identity.auth_key.clone()),
            ("idempotencyKey".into(), format!("reject-{path}-{extra:?}")),
        ]);
        fields.extend(extra.into_iter().map(|(k, v)| (k.to_owned(), v.to_owned())));
        fields.insert(
            "authCode".into(),
            auth::auth_code(&fields, &identity.secret_key)?,
        );
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri(path)
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(axum::body::Body::from(auth::encode_form(&fields)))?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        assert_eq!(revision(&db)?, rev);
        assert_eq!(lsg_store::state(&db)?, before);
    }
    Ok(())
}
#[tokio::test]
async fn client_info_http_authenticates_and_preserves_wal_across_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let (mut hot, mut cold) = lsg_store::open_pair(
        &config.business.slots[0].hot,
        &config.business.slots[0].cold,
    )?;
    let mut initial = lsg_store::state(&hot)?;
    initial["userGame"][0]["syntheticTestAccount"] = json!(true);
    initial["userGame"][0]["derivedTestAccount"] = json!(true);
    let initial_revision = revision(&hot)?;
    lsg_store::commit_operation(
        &mut hot,
        initial_revision,
        json!({"userGame":initial["userGame"],"customPreservedTable":[{"value":"unchanged"}]})
            .as_object()
            .context("info fixture")?,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &json!({"fixture":"info"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    for (path, nid, expected) in [
        (
            "/accountLinkageAnx/info",
            "account_linkage_anx_info",
            json!({"notificationType":0,"serviceError":false}),
        ),
        (
            "/externalPayment/reflect",
            "external_payment_reflect",
            json!({"externalPaymentResults":[]}),
        ),
        ("/friend/reject", "friend_reject", json!({})),
        ("/friend/cancel", "friend_cancel", json!({})),
    ] {
        for _ in 0..2 {
            let app = router(&config)?;
            let db = lsg_store::readonly(&config.business.slots[0].hot)?;
            let identity: Identity =
                serde_json::from_str(&metadata(&db, "a23:identity")?.context("info identity")?)?;
            let before = lsg_store::state(&db)?;
            let rev = revision(&db)?;
            if path == "/accountLinkageAnx/info" {
                for scope in [1, 999999999] {
                    let probe = axum::http::Request::builder()
                        .method("POST")
                        .uri(path)
                        .header("content-type", "application/x-www-form-urlencoded")
                        .body(axum::body::Body::from(format!(
                            "userId={scope}&appVer=2.139.3"
                        )))?;
                    let response = app.clone().oneshot(probe).await?;
                    assert_eq!(response.status(), StatusCode::OK);
                    let body: Value = serde_json::from_slice(
                        &axum::body::to_bytes(response.into_body(), 4096).await?,
                    )?;
                    assert_eq!(body["response"][0]["success"], expected);
                    assert_eq!(body["cache"]["replaced"], json!({}));
                    assert_eq!(revision(&db)?, rev);
                }
            }
            let request = |bad_auth: bool,
                           target: &str,
                           extra: bool|
             -> Result<axum::http::Request<axum::body::Body>> {
                let mut fields = BTreeMap::from([
                    ("userId".into(), "1".into()),
                    ("authKey".into(), identity.auth_key.clone()),
                ]);
                if path.starts_with("/friend/") {
                    fields.insert("targetUserId".into(), target.into());
                }
                if extra {
                    fields.insert("unknownBusiness".into(), "1".into());
                }
                let signature = if bad_auth {
                    "invalid".into()
                } else {
                    auth::auth_code(&fields, &identity.secret_key)?
                };
                fields.insert("authCode".into(), signature);
                Ok(axum::http::Request::builder()
                    .method("POST")
                    .uri(path)
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(axum::body::Body::from(auth::encode_form(&fields)))?)
            };
            for attempt in 0..2 {
                let response = app.clone().oneshot(request(false, "2", false)?).await?;
                assert_eq!(response.status(), StatusCode::OK);
                let value: Value = serde_json::from_slice(
                    &axum::body::to_bytes(response.into_body(), 1024 * 1024).await?,
                )?;
                assert_eq!(value["response"][0]["nid"], nid);
                assert_eq!(value["response"][0]["success"], expected);
                if attempt == 0 {
                    let projected = &value["cache"]["replaced"];
                    assert_eq!(
                        projected["customPreservedTable"],
                        before["customPreservedTable"]
                    );
                    assert_eq!(projected["userGame"][0]["userId"], 1);
                    assert!(
                        projected["userGame"][0]
                            .get("syntheticTestAccount")
                            .is_none()
                    );
                    assert!(projected["userGame"][0].get("derivedTestAccount").is_none());
                }
            }
            assert_eq!(
                app.clone()
                    .oneshot(request(true, "2", false)?)
                    .await?
                    .status(),
                StatusCode::BAD_REQUEST
            );
            if path.starts_with("/friend/") {
                for target in ["-1", "0", "1", "\"2\"", "null", "true", "1.5"] {
                    assert_eq!(
                        app.clone()
                            .oneshot(request(false, target, false)?)
                            .await?
                            .status(),
                        StatusCode::BAD_REQUEST
                    );
                }
                assert_eq!(
                    app.clone()
                        .oneshot(request(false, "2", true)?)
                        .await?
                        .status(),
                    StatusCode::BAD_REQUEST
                );
            }
            assert_eq!(lsg_store::state(&db)?, before);
            assert_eq!(revision(&db)?, rev);
            drop(app);
        }
    }
    Ok(())
}
#[tokio::test]
async fn story_route_http_is_atomic_idempotent_and_respects_stage() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let mut master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    master["mstQuest"] = json!([{"id":1000004,"spotId":9}]);
    master["mstSpot"] = json!([{"id":9,"warId":100}]);
    master["mstQuestPhase"] = json!([{"questId":1000004,"phase":1},{"questId":1000004,"phase":2}]);
    std::fs::write(
        &config.assets.master,
        lsg_crypto_codec::msgpack_encode(&master)?,
    )?;
    let (mut hot, mut cold) = lsg_store::open_pair(
        &config.business.slots[0].hot,
        &config.business.slots[0].cold,
    )?;
    lsg_store::commit_operation(&mut hot,0,json!({"battle":[],"userQuest":[{"questId":1000004,"questPhase":1,"clearNum":0}],"userQuestRoute":[]}).as_object().unwrap(),&BTreeMap::from([("new_tutorial_state".into(),"{\"completed\":true}".into())]),&BTreeMap::new(),&json!({"fixture":true}))?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    let app = router(&config)?;
    let db = lsg_store::readonly(&config.business.slots[0].hot)?;
    let id: Identity = serde_json::from_str(&metadata(&db, "a23:identity")?.context("identity")?)?;
    let transport_time = std::sync::atomic::AtomicU64::new(1);
    let request = |phase: i64, key: &str| -> Result<_> {
        let mut fields = BTreeMap::from([
            ("userId".into(), "1".into()),
            ("authKey".into(), id.auth_key.clone()),
            ("questId".into(), "1000004".into()),
            ("questPhase".into(), phase.to_string()),
            ("routeSelect".into(), "[3,2,3]".into()),
            ("idempotencyKey".into(), key.into()),
            (
                "lastAccessTime".into(),
                transport_time
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    .to_string(),
            ),
        ]);
        fields.insert("authCode".into(), auth::auth_code(&fields, &id.secret_key)?);
        Ok(axum::http::Request::builder()
            .method("POST")
            .uri("/battle/routeSelect")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(axum::body::Body::from(auth::encode_form(&fields)))?)
    };
    let set_stage = |completed: bool| -> Result<()> {
        let (mut hot, mut cold) = lsg_store::open_pair(
            &config.business.slots[0].hot,
            &config.business.slots[0].cold,
        )?;
        let rev = revision(&hot)?;
        lsg_store::commit_operation(
            &mut hot,
            rev,
            &Map::new(),
            &BTreeMap::from([(
                tutorial_completion::STAGE.into(),
                serde_json::to_string(&json!({"completed":completed}))?,
            )]),
            &BTreeMap::new(),
            &json!({"fixture":"stage"}),
        )?;
        lsg_store::flush_audit(&mut hot, &mut cold)?;
        Ok(())
    };
    set_stage(false)?;
    let blocked_revision = revision(&db)?;
    let blocked_state = lsg_store::state(&db)?;
    let response = app
        .clone()
        .oneshot(request(1, "tutorial-incomplete")?)
        .await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    assert_eq!(revision(&db)?, blocked_revision);
    assert_eq!(lsg_store::state(&db)?, blocked_state);
    set_stage(true)?;
    let before = lsg_store::state(&db)?;
    let rev = revision(&db)?;
    let response = app.clone().oneshot(request(2, "unfinished")?).await?;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    assert_eq!(lsg_store::state(&db)?, before);
    assert_eq!(revision(&db)?, rev);
    for _ in 0..2 {
        let response = app.clone().oneshot(request(1, "saved")?).await?;
        assert_eq!(response.status(), StatusCode::OK);
        let payload: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 1024 * 1024).await?,
        )?;
        for zone in ["replaced", "updated"] {
            if let Some(game) = payload["cache"][zone].get("userGame") {
                assert!(
                    game.is_array(),
                    "a partial story update must not insert a null userGame"
                );
            }
        }
    }
    assert_eq!(revision(&db)?, rev + 1);
    let after = lsg_store::state(&db)?;
    assert_eq!(after["userQuest"], before["userQuest"]);
    assert_eq!(after["userGame"], before["userGame"]);
    assert_eq!(
        after["userQuestRoute"],
        json!([{"userId":1,"questId":1000004,"routeId":3},{"userId":1,"questId":1000004,"routeId":2}])
    );
    assert_eq!(tutorial_completion::stage(&db)?["completed"], true);
    drop(app);
    let restarted = router(&config)?;
    let response = restarted.oneshot(request(1, "saved")?).await?;
    assert_eq!(response.status(), StatusCode::OK);
    axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    assert_eq!(revision(&db)?, rev + 1);
    Ok(())
}
pub(super) fn fixture(root: &std::path::Path) -> Result<Config> {
    let mut config = Config::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .context("crates directory")?
            .parent()
            .context("workspace directory")?
            .join("config.example.toml"),
    )?;
    crate::byo::synthetic();
    config.business.runtime_pack = None;
    config.runtime.root = root.join("runtime");
    config.runtime.saves = root.join("runtime/saves");
    config.runtime.audit = root.join("runtime/audit");
    config.runtime.cache = root.join("runtime/cache");
    config.runtime.bookmarks = root.join("runtime/bookmarks");
    config.runtime.errors = root.join("runtime/errors");
    config.runtime.transfers = root.join("runtime/transfers");
    config.assets.master = root.join("master.msgpack");
    // Keep all optional mounts in the same disposable profile.
    config.assets.root = root.join("assets");
    config.assets.index = root.join("index.wire");
    config.assets.route_map = root.join("routes.tsv");
    config.assets.verified_manifest = root.join("manifest.json");
    config.language.patch = root.join("patch.gz");
    config.language.glossary = root.join("glossary.json");
    config.language.banners = root.join("banners");
    config.language.profile = "ja_JP".into();
    std::fs::write(
        &config.assets.master,
        lsg_crypto_codec::msgpack_encode(
            &json!({"mstSvt":[],"mstQuest":[],"mstEventMission":[],"mstGift":[],"mstEventMissionCondition":[],"mstEventMissionConditionDetail":[],"mstSvtLimit":[],"mstConstant":[{"name":"USER_ACT","value":20},{"name":"USER_COST","value":20},{"name":"USER_FREE_STONE","value":0},{"name":"FRIEND_NUM","value":10},{"name":"MAX_USER_SVT","value":1100},{"name":"MAX_USER_SVT_EQUIP","value":1100},{"name":"USER_FRIEND_POINT","value":0}]}),
        )?,
    )?;
    let slot = lsg_config::BusinessSlot {
        name: "fixture".into(),
        hot: config.runtime.saves.join("fixture.sqlite"),
        cold: config.runtime.audit.join("fixture.sqlite"),
    };
    lsg_store::create_account(
        &slot.hot,
        &slot.cold,
        &json!({"userGame":[{"userId":1,"friendCode":"000000001","mana":8}],"userItem":[],"userSvt":[],"userEventMission":[],"userEventMissionConditionDetail":[],"userEventMissionFix":[]}),
    )?;
    config.business.enabled = true;
    config.business.slots = vec![slot];
    Ok(config)
}
#[test]
fn registration_retry_and_restart_reuse_one_identity() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let mut gateway = Gateway::load(&config)?;
    let first = gateway.execute("/account/regist", "idempotencyKey=registration-retry")?;
    let scope = first["response"][0]["success"]["userId"].clone();
    let count = gateway.slots.len();
    let rev = revision(&gateway.slots[count - 1].hot)?;
    let hot = config
        .runtime
        .saves
        .join(format!("{}.sqlite", gateway.slots[count - 1].name));
    let incoming = dir.path().join("incoming.sqlite");
    gateway.slots[count - 1]
        .hot
        .backup("main", &incoming, None)?;
    gateway.import_save(&hot, &incoming, || Ok(()))?;
    assert!(
        gateway
            .import_save(&incoming, &incoming, || panic!("foreign file"))
            .is_err()
    );
    let second = gateway.execute("/account/regist", "idempotencyKey=registration-retry")?;
    assert_eq!(second["response"][0]["success"]["userId"], scope);
    assert_eq!(gateway.slots.len(), count);
    assert_eq!(revision(&gateway.slots[count - 1].hot)?, rev);
    drop(gateway);
    let mut restarted = Gateway::load(&config)?;
    let third = restarted.execute("/account/regist", "idempotencyKey=registration-retry")?;
    assert_eq!(third["response"][0]["success"]["userId"], scope);
    assert_eq!(restarted.slots.len(), count);
    Ok(())
}
#[test]
fn wide_tutorial_preserves_bit_63_across_other_flags() -> Result<()> {
    let master = json!({"mstEventTutorial":[{"eventId":1,"flagType":127,"num":127},{"eventId":1,"flagType":65,"num":65}]});
    let mut tables = json!({"userGame":[{"userId":1}],"userEvent":[]});
    for flag in [127, 65, 127] {
        let fields = serde_json::from_value(json!({"eventId":1,"flagId":flag}))?;
        account::edit(&master, &mut tables, "/tutorial/eventFlagSet", &fields, 1)?;
    }
    assert_eq!(
        tables["userEvent"][0]["tutorial2"].as_u64(),
        Some((1_u64 << 63) | 2)
    );
    Ok(())
}
#[tokio::test]
async fn abandoned_body_does_not_advance_delivery_cache() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let app = router(&config)?;
    let db = lsg_store::readonly(&config.business.slots[0].hot)?;
    let id: Identity = serde_json::from_str(&metadata(&db, "a23:identity")?.context("identity")?)?;
    let request = |path: &str| -> Result<axum::http::Request<axum::body::Body>> {
        let mut fields = BTreeMap::from([
            ("userId".into(), "1".into()),
            ("authKey".into(), id.auth_key.clone()),
        ]);
        fields.insert("authCode".into(), auth::auth_code(&fields, &id.secret_key)?);
        Ok(axum::http::Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(axum::body::Body::from(auth::encode_form(&fields)))?)
    };
    let abandoned = app.clone().oneshot(request("/login/top")?).await?;
    assert_eq!(abandoned.status(), StatusCode::OK);
    drop(abandoned);
    let response = app.clone().oneshot(request("/home/top")?).await?;
    let full: Value =
        serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 1024 * 1024).await?)?;
    assert!(full["cache"]["replaced"].get("userGame").is_some());
    let login = app.clone().oneshot(request("/login/top")?).await?;
    axum::body::to_bytes(login.into_body(), 1024 * 1024).await?;
    let response = app.oneshot(request("/home/top")?).await?;
    let delta: Value =
        serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 1024 * 1024).await?)?;
    assert!(delta["cache"]["replaced"].get("userGame").is_none());
    Ok(())
}
#[test]
fn transfer_code_preserves_leading_zero_and_rejects_aliases() -> Result<()> {
    for code in ["000000001", "900000002"] {
        assert_eq!(canonical_code(code)?, code);
        assert_eq!(canonical_code(&format!("0{code}"))?, code);
    }
    for code in ["1", "9000000002", "00000000001", "00000000x"] {
        assert!(canonical_code(code).is_err());
    }
    Ok(())
}

#[test]
fn ap_recovery_is_one_wal_commit_with_replay_and_rejection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let mut master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    master["mstConstant"]
        .as_array_mut()
        .context("constants")?
        .push(json!({"name":"ONE_ACT","value":300}));
    std::fs::write(
        &config.assets.master,
        lsg_crypto_codec::msgpack_encode(&master)?,
    )?;
    let (mut hot, mut cold) = lsg_store::open_pair(
        &config.business.slots[0].hot,
        &config.business.slots[0].cold,
    )?;
    let at = stamp()?;
    let tables = json!({"userGame":[{"userId":1,"friendCode":"000000001","actMax":140,"actRecoverAt":at,"carryOverActPoint":0,"updatedAt":at,"freeStone":10,"chargeStone":20,"stone":30}],"tblUserGame":[{"userId":1,"friendPoint":0}],"userItem":[{"userId":1,"itemId":100,"num":2,"createdAt":at,"updatedAt":at}]});
    lsg_store::commit_operation(
        &mut hot,
        0,
        tables.as_object().context("tables")?,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &json!({"kind":"synthetic.test"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    let mut gateway = Gateway::load(&config)?;
    let identity = gateway.slots[0].identity.clone();
    let signed = |key: &str, num: &str| -> Result<String> {
        let mut fields = BTreeMap::from([
            ("userId".into(), "1".into()),
            ("authKey".into(), identity.auth_key.clone()),
            ("recoverId".into(), "2".into()),
            ("num".into(), num.into()),
            ("idempotencyKey".into(), key.into()),
        ]);
        fields.insert(
            "authCode".into(),
            auth::auth_code(&fields, &identity.secret_key)?,
        );
        Ok(auth::encode_form(&fields))
    };
    let first = gateway.execute("/item/recover", &signed("apple-one", "1")?)?;
    assert_eq!(first["response"][0]["nid"], "item_recover");
    assert_eq!(
        gateway.slots[0].tables["userGame"][0]["carryOverActPoint"],
        140
    );
    assert_eq!(gateway.slots[0].tables["userItem"][0]["num"], 1);
    let after = gateway.slots[0].tables.clone();
    let rev = revision(&gateway.slots[0].hot)?;
    gateway.execute("/item/recover", &signed("apple-one", "1")?)?;
    assert_eq!(gateway.slots[0].tables, after);
    assert_eq!(revision(&gateway.slots[0].hot)?, rev);
    assert!(
        gateway
            .execute("/item/recover", &signed("apple-one", "2")?)
            .is_err()
    );
    assert!(
        gateway
            .execute("/item/recover", &signed("insufficient", "99")?)
            .is_err()
    );
    assert_eq!(gateway.slots[0].tables, after);
    assert_eq!(revision(&gateway.slots[0].hot)?, rev);
    drop(gateway);
    let restarted = Gateway::load(&config)?;
    assert_eq!(restarted.slots[0].tables, after);
    assert_eq!(revision(&restarted.slots[0].hot)?, rev);
    Ok(())
}

#[test]
fn command_spell_uses_frozen_setup_and_same_wal_transaction() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let mut master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    master["mstConstant"]
        .as_array_mut()
        .context("constants")?
        .extend([
            json!({"name":"MAX_COMMAND_SPELL","value":3}),
            json!({"name":"ONE_COMMAND_SPELL","value":86400}),
            json!({"name":"COMMAND_SPELL_RECOVER_AT","value":0}),
        ]);
    master["mstCommandSpell"] = json!([
        {"id":1,"type":1,"consume":1,"funcId":[452]}, {"id":9,"type":1,"consume":1,"funcId":[464]}, {"id":2,"type":2,"consume":3,"funcId":[1]}]);
    master["mstQuest"] = json!([{"id":1000004,"spotId":70,"chapterId":100,"flag":0}]);
    master["mstQuestPhase"] = json!([{"questId":1000004,"phase":1}]);
    master["mstSpot"] = json!([{"id":70,"warId":100}]);
    std::fs::write(
        &config.assets.master,
        lsg_crypto_codec::msgpack_encode(&master)?,
    )?;
    let at = stamp()?;
    let battle = json!({"id":800000000000001_i64,"userId":1,"questId":1000004,"questPhase":1,"battleInfo":{"enemyDeck":[{"svts":[]}]}});
    let tables = json!({"userGame":[{"userId":1,"friendCode":"000000001","commandSpellUseAt":0,"commandSpellRecoverAt":0,"updatedAt":at}],"battle":[battle]});
    let (mut hot, mut cold) = lsg_store::open_pair(
        &config.business.slots[0].hot,
        &config.business.slots[0].cold,
    )?;
    let (key, pin) = command_spells::setup_binding(&battle)?;
    lsg_store::commit_operation(
        &mut hot,
        0,
        tables.as_object().context("tables")?,
        &BTreeMap::from([(key, pin)]),
        &BTreeMap::new(),
        &json!({"kind":"synthetic.frozen-setup"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    let mut gateway = Gateway::load(&config)?;
    let identity = gateway.slots[0].identity.clone();
    let signed = |key: &str, spell: &str, count: &str, bid: &str| -> Result<String> {
        let mut fields = BTreeMap::from([
            ("userId".into(), "1".into()),
            ("authKey".into(), identity.auth_key.clone()),
            ("idempotencyKey".into(), key.into()),
            ("battleId".into(), bid.into()),
            ("commandSpellId".into(), spell.into()),
            ("continueNum".into(), count.into()),
            ("usedTurnList".into(), "[1]".into()),
        ]);
        fields.insert(
            "authCode".into(),
            auth::auth_code(&fields, &identity.secret_key)?,
        );
        Ok(auth::encode_form(&fields))
    };
    let bid = "800000000000001";
    let first = gateway.execute("/battle/commandSpell", &signed("hp", "1", "1", bid)?)?;
    assert_eq!(first["response"][0]["nid"], "battle_command_spell");
    assert_eq!(gateway.slots[0].tables["battle"], json!([battle]));
    let after = gateway.slots[0].tables.clone();
    assert!(
        after["userGame"][0]["commandSpellRecoverAt"]
            .as_i64()
            .context("debt")?
            >= at + 86400
    );
    let rev = revision(&gateway.slots[0].hot)?;
    gateway.execute("/battle/commandSpell", &signed("hp", "1", "1", bid)?)?;
    assert_eq!(revision(&gateway.slots[0].hot)?, rev);
    assert_eq!(gateway.slots[0].tables, after);
    assert!(
        gateway
            .execute(
                "/battle/commandSpell",
                &signed("wrong-battle", "1", "1", "800000000000002")?
            )
            .is_err()
    );
    assert!(
        gateway
            .execute(
                "/battle/commandSpell",
                &signed("wrong-count", "1", "3", bid)?
            )
            .is_err()
    );
    assert!(
        gateway
            .execute(
                "/battle/commandSpell",
                &signed("same-key-conflict", "99", "1", bid)?
            )
            .is_err()
    );
    assert_eq!(revision(&gateway.slots[0].hot)?, rev);
    assert_eq!(gateway.slots[0].tables, after);
    drop(gateway);
    let mut restarted = Gateway::load(&config)?;
    assert_eq!(restarted.slots[0].tables, after);
    assert_eq!(revision(&restarted.slots[0].hot)?, rev);
    assert!(
        restarted
            .execute("/battle/commandSpell", &signed("stale", "1", "1", bid)?)
            .is_err()
    );
    let next = signed("second", "9", "2", bid)?;
    restarted.execute("/battle/commandSpell", &next)?;
    restarted.execute("/battle/commandSpell", &next)?;
    assert_eq!(revision(&restarted.slots[0].hot)?, rev + 1);
    assert_eq!(restarted.slots[0].tables["battle"], after["battle"]);
    Ok(())
}

#[tokio::test]
async fn resume_http_is_authenticated_readonly_and_survives_warm_cache_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let battle = json!({"id":9,"userId":1,"questId":7,"questPhase":1,"battleInfo":{"enemyDeck":[{"svts":[]}]}});
    let (mut hot, mut cold) = lsg_store::open_pair(
        &config.business.slots[0].hot,
        &config.business.slots[0].cold,
    )?;
    lsg_store::commit_operation(
        &mut hot,
        0,
        json!({"battle":[battle]})
            .as_object()
            .context("battle table")?,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &json!({"kind":"fixture.active-battle"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    let app = router(&config)?;
    let db = lsg_store::readonly(&config.business.slots[0].hot)?;
    let identity: Identity =
        serde_json::from_str(&metadata(&db, "a23:identity")?.context("identity")?)?;
    let baseline = lsg_store::state(&db)?;
    let baseline_revision = revision(&db)?;
    let request = |phase: i64, bad_auth: bool| -> Result<axum::http::Request<axum::body::Body>> {
        let mut fields = BTreeMap::from([
            ("userId".into(), "1".into()),
            ("authKey".into(), identity.auth_key.clone()),
            ("battleId".into(), "9".into()),
            ("questId".into(), "7".into()),
            ("questPhase".into(), phase.to_string()),
            ("usedTurnList".into(), "[1]".into()),
        ]);
        fields.insert(
            "authCode".into(),
            if bad_auth {
                "invalid".into()
            } else {
                auth::auth_code(&fields, &identity.secret_key)?
            },
        );
        Ok(axum::http::Request::builder()
            .method("POST")
            .uri("/battle/resume")
            .header("content-type", "application/x-www-form-urlencoded")
            .body(axum::body::Body::from(auth::encode_form(&fields)))?)
    };
    for _ in 0..2 {
        let response = app.clone().oneshot(request(1, false)?).await?;
        assert_eq!(response.status(), StatusCode::OK);
        let value: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 1024 * 1024).await?,
        )?;
        assert_eq!(value["response"][0]["nid"], "battle_resume");
        assert_eq!(value["response"][0]["resCode"], "00");
        assert_eq!(value["cache"]["replaced"]["battle"], json!([battle]));
    }
    for (phase, bad_auth) in [(2, false), (1, true)] {
        let response = app.clone().oneshot(request(phase, bad_auth)?).await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(lsg_store::state(&db)?, baseline);
    assert_eq!(revision(&db)?, baseline_revision);
    drop(app);
    let app = router(&config)?;
    let response = app.oneshot(request(1, false)?).await?;
    assert_eq!(response.status(), StatusCode::OK);
    axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    assert_eq!(lsg_store::state(&db)?, baseline);
    assert_eq!(revision(&db)?, baseline_revision);
    Ok(())
}
