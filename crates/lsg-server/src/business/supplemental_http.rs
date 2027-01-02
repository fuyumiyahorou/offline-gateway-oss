//! Signed supplemental HTTP contracts on disposable, synthetic accounts only.
use super::*;
#[path = "synthetic_http.rs"]
mod synthetic_http;
use axum::body::Body;
use tower::ServiceExt;

fn fixture(root: &std::path::Path) -> Result<Config> {
    let mut config = tests::fixture(root)?;
    config.language.profile = "ja_JP".into();
    config.business.economy = "canonical".into();
    let mut master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    master["mstSvt"] = json!([{"id":100,"type":1,"classId":1}]);
    master["mstConstant"]
        .as_array_mut()
        .context("synthetic constants")?
        .push(json!({"name":"FOLLOW_NUM","value":5}));
    std::fs::write(
        &config.assets.master,
        lsg_crypto_codec::msgpack_encode(&master)?,
    )?;
    let bootstrap = root.join("bootstrap.json");
    std::fs::write(
        &bootstrap,
        serde_json::to_vec(&json!({"response":[{"success":{"dataVer":1}}]}))?,
    )?;
    config.business.bootstrap = Some(bootstrap);
    let slot = &config.business.slots[0];
    let (mut hot, mut cold) = lsg_store::open_pair(&slot.hot, &slot.cold)?;
    let mut tables = lsg_store::state(&hot)?;
    tables["userGame"][0]["friendKeep"] = json!(10);
    tables["userSvt"] = json!([{"userId":1,"id":10,"svtId":100,"status":0}]);
    for name in [
        "userSvtStorage",
        "userSvtCollection",
        "userSvtVoicePlayed",
        "userFollow",
        "tblFriend",
        "battle",
    ] {
        tables[name] = json!([]);
    }
    let rev = revision(&hot)?;
    lsg_store::commit_operation(
        &mut hot,
        rev,
        tables.as_object().context("synthetic account")?,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &json!({"fixture":"supplemental-http"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    for value in tables
        .as_object_mut()
        .context("synthetic peer")?
        .values_mut()
    {
        for row in value.as_array_mut().into_iter().flatten() {
            if row.get("userId").is_some() {
                row["userId"] = json!(2);
            }
        }
    }
    tables["userGame"][0]["friendCode"] = json!("000000002");
    let peer = lsg_config::BusinessSlot {
        name: "synthetic-peer".into(),
        hot: config.runtime.saves.join("peer.sqlite"),
        cold: config.runtime.audit.join("peer.sqlite"),
    };
    lsg_store::create_account(&peer.hot, &peer.cold, &tables)?;
    config.business.slots.push(peer);
    Ok(config)
}
fn identity(config: &Config, index: usize) -> Result<Identity> {
    let db = lsg_store::readonly(&config.business.slots[index].hot)?;
    Ok(serde_json::from_str(
        &metadata(&db, "a23:identity")?.context("synthetic HTTP identity")?,
    )?)
}
fn request(
    identity: &Identity,
    path: &str,
    extra: Value,
    key: &str,
    bad: bool,
) -> Result<axum::http::Request<Body>> {
    let mut fields: BTreeMap<String, String> = extra
        .as_object()
        .context("synthetic fields")?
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
    fields.insert("userId".into(), identity.user_id.to_string());
    fields.insert("authKey".into(), identity.auth_key.clone());
    fields.insert("idempotencyKey".into(), key.into());
    fields.insert(
        "authCode".into(),
        if path == "/battle/setup" {
            auth::battle_setup_auth_code(&fields, &identity.secret_key)?
        } else {
            auth::auth_code(&fields, &identity.secret_key)?
        },
    );
    if bad {
        fields.insert("authCode".into(), "invalid-signature".into());
    }
    Ok(axum::http::Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(auth::encode_form(&fields)))?)
}
fn snapshot(config: &Config) -> Result<Value> {
    config
        .business
        .slots
        .iter()
        .map(|slot| -> Result<Value> {
            let db = lsg_store::readonly(&slot.hot)?;
            let counts: BTreeMap<String, i64> = db
                .prepare("SELECT k,v FROM counters")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(json!({"revision":revision(&db)?,"tables":lsg_store::state(&db)?,"counts":counts}))
        })
        .collect::<Result<Vec<_>>>()
        .map(|v| json!(v))
}
#[tokio::test]
async fn supplemental_http_rejects_bad_auth_method_and_codec_without_wal_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let app = router(&config)?;
    let identity = identity(&config, 0)?;
    let before = snapshot(&config)?;
    let paths = full_routes::ROUTES
        .iter()
        .chain(native_friends::ROUTES)
        .chain(ort_reset::ROUTES)
        .copied()
        .chain(["/card/voice", "/present/history", "/Home/RaidAutoUpdate"]);
    for path in paths {
        let response = app
            .clone()
            .oneshot(request(&identity, path, json!({}), "invalid-auth", true)?)
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method("GET")
                    .uri(path)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
        let mut unsupported = request(&identity, path, json!({}), "invalid-codec", false)?;
        unsupported
            .headers_mut()
            .insert("x-offline-codec", "unsupported".parse()?);
        let response = app.clone().oneshot(unsupported).await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(
            snapshot(&config)?,
            before,
            "{path} changed account state on refusal"
        );
    }
    Ok(())
}
#[tokio::test]
async fn supplemental_http_positive_state_cache_idempotency_and_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let mut app = router(&config)?;
    let identity = identity(&config, 0)?;
    for (index, (path, fields, nid)) in [
        (
            "/card/lockSync",
            json!({"lockUserSvtIds":[10]}),
            "card_locksync",
        ),
        (
            "/card/statusSync",
            json!({"isLock":true,"revokeUserSvtIds":[10]}),
            "card_statussync",
        ),
        ("/follow/assign", json!({"followId":2}), "follow_assign"),
        ("/card/voice", json!({"voicePlayedList":[]}), "home"),
        ("/friend/offer", json!({"targetUserId":2}), "friend_offer"),
        ("/friend/accept", json!({"targetUserId":2}), "friend_accept"),
        ("/friend/remove", json!({"targetUserId":2}), "friend_remove"),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("positive-{index}");
        let response = app
            .clone()
            .oneshot(request(&identity, path, fields.clone(), &key, false)?)
            .await?;
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024).await?;
        assert_eq!(
            status,
            StatusCode::OK,
            "{path}: {}",
            String::from_utf8_lossy(&bytes)
        );
        assert_eq!(headers["cache-control"], "no-store");
        let payload: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(payload["response"][0]["nid"], nid);
        assert_eq!(payload["response"][0]["resCode"], "00");
        let committed = snapshot(&config)?;
        let response = app
            .clone()
            .oneshot(request(&identity, path, fields.clone(), &key, false)?)
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024).await?;
        assert_eq!(snapshot(&config)?, committed, "{path} replay changed WAL");
        drop(app);
        app = router(&config)?;
        let response = app
            .clone()
            .oneshot(request(&identity, path, fields.clone(), &key, false)?)
            .await?;
        assert_eq!(response.status(), StatusCode::OK);
        axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024).await?;
        assert_eq!(
            snapshot(&config)?,
            committed,
            "{path} restarted replay changed WAL"
        );
        let response = app
            .clone()
            .oneshot(request(
                &identity,
                path,
                json!({"unknownBusiness":1}),
                "malformed",
                false,
            )?)
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            snapshot(&config)?,
            committed,
            "{path} malformed fields changed WAL"
        );
    }
    let state = snapshot(&config)?;
    assert_eq!(state[0]["tables"]["userSvt"][0]["status"], 0);
    assert_eq!(
        state[0]["tables"]["userFollow"],
        json!([{"userId":1,"followId":2,"flag":0}])
    );
    assert_eq!(state[1]["tables"]["userFollow"], json!([]));
    assert_eq!(state[0]["tables"]["tblFriend"], json!([]));
    assert_eq!(state[1]["tables"]["tblFriend"], json!([]));
    for (path, nid) in [
        ("/Home/RaidAutoUpdate", "home_raid_auto_update"),
        ("/present/history", "userdata"),
        ("/checkDateVersion/check", "check_date_version"),
    ] {
        for _ in 0..2 {
            let response = app
                .clone()
                .oneshot(request(&identity, path, json!({}), "read", false)?)
                .await?;
            assert_eq!(response.status(), StatusCode::OK);
            let payload: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024).await?,
            )?;
            assert_eq!(payload["response"][0]["nid"], nid);
            if path == "/Home/RaidAutoUpdate" {
                for name in ["mstEventRaid", "totalEventRaid"] {
                    assert!(payload["cache"]["replaced"][name].is_array());
                }
            }
            if path == "/checkDateVersion/check" {
                assert!(payload.get("cache").is_none());
            }
            assert_eq!(snapshot(&config)?, state, "{path} wrote account WAL");
        }
    }
    Ok(())
}
#[tokio::test]
async fn supplemental_summon_detail_method_query_and_scope_refusals_are_readonly() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let app = router(&config)?;
    let before = snapshot(&config)?;
    for (method, path, status) in [
        (
            "POST",
            "/webview/summonDetail?userId=1&gachaId=2",
            StatusCode::METHOD_NOT_ALLOWED,
        ),
        (
            "GET",
            "/webview/summonDetail?userId=01&gachaId=2",
            StatusCode::BAD_REQUEST,
        ),
        (
            "GET",
            "/webview/summonDetail?userId=999&gachaId=2",
            StatusCode::FORBIDDEN,
        ),
    ] {
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())?,
            )
            .await?;
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        assert_eq!(snapshot(&config)?, before);
    }
    Ok(())
}

#[tokio::test]
async fn all_native_post_mounts_reject_unknown_codec_without_account_writes() -> Result<()> {
    // Source-reviewed native names; business parity is established separately.
    const PATHS: &[&str] = &[
        "/account/regist",
        "/accountLinkageAnx/info",
        "/battle/commandSpell",
        "/battle/result",
        "/battle/resume",
        "/battle/routeSelect",
        "/battle/scenario",
        "/battle/setup",
        "/battle/setupScenario",
        "/battle/useContinue",
        "/battle/useContinueItem",
        "/card/combine",
        "/card/combineAppendPassiveSkill",
        "/card/combineCostume",
        "/card/combineExceed",
        "/card/combineLimit",
        "/card/combineLimitSpecial",
        "/card/combineSkill",
        "/card/combineTd",
        "/card/commandCardExceed",
        "/card/exchangeAppendPassiveSkill",
        "/card/favorite",
        "/card/friendshipExceed",
        "/card/lockSync",
        "/card/statusSync",
        "/card/voice",
        "/checkDateVersion/check",
        "/classBoard/releaseLock",
        "/classBoard/releaseSquare",
        "/coinRoom/put",
        "/commandCode/attach",
        "/commandCode/detach",
        "/commandCode/unlock",
        "/commandSpell/use",
        "/continue/decide",
        "/continue/input",
        "/continue/prepare",
        "/deck/editName",
        "/deck/setup",
        "/event/resetDataLostBattle",
        "/eventDeck/setup",
        "/eventMission/receive",
        "/externalPayment/reflect",
        "/follow/assign",
        "/follower/editName",
        "/follower/list",
        "/follower/recommendSupportList",
        "/follower/setup",
        "/follower/setupRecommendSupport",
        "/friend/accept",
        "/friend/cancel",
        "/friend/offer",
        "/friend/reject",
        "/friend/remove",
        "/friend/top",
        "/gacha/draw",
        "/gacha/drawHistory",
        "/gamedata/top",
        "/grand/SetupSvt",
        "/grand/SetupSvtEquip",
        "/home/top",
        "/Home/RaidAutoUpdate",
        "/item/recover",
        "/login/top",
        "/present/history",
        "/present/list",
        "/present/receive",
        "/profile/editBirth",
        "/profile/editName",
        "/profile/top",
        "/shop/purchase",
        "/shop/purchaseByStone",
        "/shop/resetPurchaseNum",
        "/shop/sellSvt",
        "/signup/top",
        "/storage/takein",
        "/storage/takeout",
        "/svtEquip/combine",
        "/tutorial/clear",
        "/tutorial/eventFlagSet",
        "/tutorial/set",
        "/userStatus/flagSet",
        "/userformation/Setup",
    ];
    assert_eq!(PATHS.len(), 83);
    let dir = tempfile::tempdir()?;
    let config = fixture(dir.path())?;
    let app = router(&config)?;
    let identity = identity(&config, 0)?;
    let before = snapshot(&config)?;
    for path in PATHS {
        let fields = if *path == "/battle/setup" {
            json!({"useRewardAddItemIds":[],"userEquipId":0})
        } else {
            json!({})
        };
        let mut denied = request(&identity, path, fields, "native-mount", false)?;
        denied
            .headers_mut()
            .insert("x-offline-codec", "unsupported".parse()?);
        let response = app.clone().oneshot(denied).await?;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "native POST route unmounted: {path}"
        );
        axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        assert_eq!(
            snapshot(&config)?,
            before,
            "native codec refusal wrote account: {path}"
        );
    }
    Ok(())
}
