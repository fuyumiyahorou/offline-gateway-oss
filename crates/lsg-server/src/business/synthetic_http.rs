//! Exercise real signed handlers with a small packed catalog and disposable WAL pairs.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::Path;

fn profile(root: &Path) -> Result<Config> {
    let mut c = tests::fixture(root)?;
    c.business.slots.clear();
    c.business.economy = "canonical".into();
    let mut master = crate::synthetic::master();
    master["mstQuest"] = json!([{"id":1000000,"type":1,"flag":0}]);
    master["mstQuestPhase"] =
        json!([{"questId":1000000,"phase":1,"script":{},"friendshipExp":0,"playerExp":0}]);
    master["mstShop"] = json!([{"id":7,"baseShopId":7,"eventId":0,"shopType":13,"openedAt":1,"closedAt":4102444800_i64,"prices":[1],"payType":2,"purchaseType":10,"limitNum":1,"setNum":5}]);
    master["mstItem"] = json!([{"id":16,"type":2,"maxNum":9999},{"id":42,"type":2,"maxNum":9999},{"id":4001,"type":2,"maxNum":9999}]);
    master["mstSvt"] = json!([{"id":77,"type":1,"classId":1,"flag":0,"name":"Sample"}]);
    master["mstSvtLimit"] =
        json!([{"svtId":77,"limitCount":0,"hpBase":10,"atkBase":10,"rarity":5,"lvMax":10}]);
    master["mstSvtCoin"] = json!([{"svtId":77,"summonNum":1}]);
    master["mstGacha"] = json!([{"id":11,"extraGroupId1":9,"extraGroupId2":0,"pickupId":1}]);
    master["mstGachaPickupCollateralGroup"] = json!([{"id":5,"gachaId":11}]);
    let raw = lsg_crypto_codec::msgpack_encode(&master)?;
    std::fs::write(&c.assets.master, &raw)?;
    let dir = root.join("pack");
    pack::build(&c, &dir)?;
    let mut db = Connection::open(dir.join("runtime_master.sqlite"))?;
    let tx = db.transaction()?;
    let mut pools = vec![];
    let mut entries = vec![];
    for i in 0..4 {
        entries.push(json!({"gacha_id":11+i,"target_id":77+i,"class_id":1+i}));
        pools.push(
            json!({"gacha_id":11+i,"variant_key":"sample","pickup_target_svt_id":77+i,
 "category_weights":{"svt5":1,"svt4":1,"svt3":1,"ce5":1,"ce4":1,"ce3":1},
 "cards":[{"id":77+i,"category":"svt5","weight":1}]}),
        );
    }
    let catalog = json!({"format":"a23p3-compact-summon-v1","master_sha256":digest(&raw),"definition_sha256":"","chapter_policy_sha256":"","b_entries":entries,"chapter_pools":{},"event_pools":{},"pools":pools});
    let policy = root.join("catalog.json");
    std::fs::write(&policy, serde_json::to_vec(&catalog)?)?;
    let catalog = summon_rules::Catalog::load(&policy, &digest(&raw))?;
    let insert = |kind: &str, key: Value, v: Value| -> Result<()> {
        tx.execute(
            "INSERT OR REPLACE INTO records(kind,id,payload) VALUES(?,?,?)",
            rusqlite::params![kind, rmp_serde::to_vec(&key)?, rmp_serde::to_vec_named(&v)?],
        )?;
        Ok(())
    };
    insert("meta", json!("summon"), serde_json::to_value(catalog)?)?;
    let battle = json!({
 "runtime":{"catalog":{"groups":{}},"templates":{"setup_battle":{"battleInfo":{"raidInfo":null,"startRaidInfo":null,"superBossInfo":null}},"result_success":{}},"release":{},
 "teaching_battles":{"models":[{"key":[1000000,1],"AP_policy":{},"narrative_links":[],"dream_party":{"myDeck":{"svts":[]},"userSvt":[],"userEquipId":0}}]}},
 "drops":{"items":[],"servants":[],"aliases":{}},"chest":{},"pin":digest(&raw),"ap_quote_source_pin":"",
 "post_missions":{"details":[],"servants":{},"ember_cards":[]},"boosted":false,"difficulty":"normal"});
    insert("meta", json!("battle"), battle)?;
    let coordinate = json!(["pre-russia", 1000000, 1, 0]);
    for key in ["battle_catalog_entries", "battle_runtime_phase_resources"] {
        insert("keys", json!(key), json!([coordinate]))?;
    }
    insert("keys", json!("release_phase"), json!([]))?;
    insert(
        "battle_runtime_phase_resources",
        coordinate.clone(),
        json!({}),
    )?;
    insert(
        "battle_catalog_entries",
        coordinate,
        json!({"quest":master["mstQuest"][0],"phase":master["mstQuestPhase"][0],
 "definition":{"quest_id":1000000,"phase":1,"enemies":[{"id":2,"svtId":77,"individuality":[]}],"decks":[{"svts":[{"userSvtId":2}]}]}}),
    )?;
    tx.commit()?;
    c.business.runtime_pack = Some(dir);
    Ok(c)
}

async fn call(app: &Router, request: axum::http::Request<Body>) -> Result<Value> {
    let uri = request.uri().to_string();
    let response = app.clone().oneshot(request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8 * 1024 * 1024).await?;
    ensure!(
        status == StatusCode::OK,
        "{uri} {status} {}",
        String::from_utf8_lossy(&bytes)
    );
    let packet: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        packet["response"][0]["resCode"] == "00",
        "{uri} rejected: {}",
        packet["response"][0]["fail"]
    );
    Ok(packet["response"][0]["success"].clone())
}
async fn registered(root: &Path) -> Result<(Config, Identity)> {
    let mut c = profile(root)?;
    let app = router(&c)?;
    let bootstrap = call(
        &app,
        axum::http::Request::builder()
            .method("GET")
            .uri("/gamedata/top")
            .body(Body::empty())?,
    )
    .await?;
    let wire = bootstrap["master"].as_str().context("master wire")?;
    let view =
        lsg_crypto_codec::msgpack_decode(&lsg_crypto_codec::decode_master(wire.as_bytes())?)?;
    assert_eq!(view["mstGacha"][0]["id"], 11);
    let response = call(
        &app,
        axum::http::Request::builder()
            .method("POST")
            .uri("/account/regist")
            .body(Body::from("idempotencyKey=first"))?,
    )
    .await?;
    assert_eq!(response["userId"], "1");
    drop(app);
    let slot = lsg_config::BusinessSlot {
        name: "account-000000001".into(),
        hot: c.runtime.saves.join("account-000000001.sqlite"),
        cold: c.runtime.audit.join("account-000000001.sqlite"),
    };
    let (mut hot, mut cold) = lsg_store::open_pair(&slot.hot, &slot.cold)?;
    assert_eq!(
        hot.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?,
        "wal"
    );
    let mut tables = lsg_store::state(&hot)?;
    tables["userGame"][0]["qp"] = json!(3);
    tables["userItem"] = json!([{"userId":1,"itemId":4001,"num":1}]);
    tables["userDeck"] = json!([{"id":1,"deckInfo":{"svts":[],"userEquipId":0}}]);
    tables["userPresentBox"] = json!([{"presentId":8,"receiveUserId":1,"giftType":2,"objectId":42,"num":3,"message":"sample","createdAt":1,"lv":0,"limitCount":0}]);
    tables["userGachaPickupCollateral"] = json!([{"userId":1,"gachaPickupCollateralGroupId":5,"type":1,"rarity":5,"stackLoseNum":329,"getNum":0}]);
    let meta = BTreeMap::from([(
        tutorial_completion::STAGE.into(),
        json!({"registered":true,"signed_up":true,"completed":false,"teaching_deck_saved":false})
            .to_string(),
    )]);
    let week = periodic::week_start(stamp()?);
    let mut counts = BTreeMap::from([
        (format!("weekly-master:v1:1:{week}:metric:quests"), 5),
        ("weekly-master:v1:1:head".into(), week),
    ]);
    for name in ["man_enemies", "humanoid_enemies", "ember_cards"] {
        counts.insert(format!("weekly-master:v1:1:{week}:metric:{name}"), 0);
    }
    for id in 2003710..=2003716 {
        counts.insert(format!("weekly-master:v1:1:{week}:claim:{id}"), 0);
    }
    let rev = revision(&hot)?;
    lsg_store::commit_operation(
        &mut hot,
        rev,
        tables.as_object().unwrap(),
        &meta,
        &counts,
        &json!({"fixture":"progress"}),
    )?;
    lsg_store::flush_audit(&mut hot, &mut cold)?;
    drop((hot, cold));
    c.business.slots.push(slot);
    let user = identity(&c, 0)?;
    c.business.slots.clear();
    Ok((c, user))
}
fn current(c: &Config) -> Result<Value> {
    lsg_store::state(&lsg_store::readonly(
        &c.runtime.saves.join("account-000000001.sqlite"),
    )?)
}
#[tokio::test]
async fn signed_pity_mission_gift_and_shop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (c, who) = registered(dir.path()).await?;
    let app = router(&c)?;
    let buy = json!({"id":7,"num":1});
    let unchanged = current(&c)?;
    let bad = app
        .clone()
        .oneshot(request(&who, "/shop/purchase", buy.clone(), "bad", true)?)
        .await?;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    assert_eq!(unchanged, current(&c)?);
    for _ in 0..2 {
        call(
            &app,
            request(&who, "/shop/purchase", buy.clone(), "buy", false)?,
        )
        .await?;
    }
    let state = current(&c)?;
    assert_eq!(state["userGame"][0]["qp"], 2);
    assert_eq!(state["userGame"][0]["svtStorageAdjust"], 5);
    call(
        &app,
        request(
            &who,
            "/present/receive",
            json!({"presentIds":[8],"itemSelectIdx":0,"itemSelectNum":0}),
            "gift",
            false,
        )?,
    )
    .await?;
    let state = current(&c)?;
    assert_eq!(state["userPresentBox"], json!([]));
    assert!(training::list(&state, "userItem").any(|r| r["itemId"] == 42 && r["num"] == 3));
    call(
        &app,
        request(
            &who,
            "/mission/receive",
            json!({"missionIds":[2003715]}),
            "weekly",
            false,
        )?,
    )
    .await?;
    assert!(training::list(&current(&c)?, "userItem").any(|r| r["itemId"] == 16 && r["num"] == 3));
    let drawn=call(&app,request(&who,"/gacha/draw",json!({"gachaId":11,"gachaSubId":0,"ticketItemId":4001,"shopIdIndex":1,"num":1,"storyAdjustIds":[],"selectBonusList":""}),"draw",false)?).await?;
    assert_eq!(drawn["gachaInfos"][0]["objectId"], 77);
    let state = current(&c)?;
    assert_eq!(state["userGachaPickupCollateral"][0]["stackLoseNum"], 0);
    assert_eq!(state["userGachaPickupCollateral"][0]["getNum"], 1);
    Ok(())
}

#[tokio::test]
async fn signed_battle_setup_restart_and_encrypted_victory() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (c, who) = registered(dir.path()).await?;
    let app = router(&c)?;
    let mut data = json!({"appVer":"1.0","dataVer":1});
    for k in battle_engine::SCALARS {
        data[*k] = json!(0);
    }
    for k in battle_engine::LISTS {
        data[*k] = json!([]);
    }
    for k in battle_engine::MAPS {
        data[*k] = json!({});
    }
    data["questId"] = json!(1000000);
    data["questPhase"] = json!(1);
    call(&app, request(&who, "/battle/setup", data, "enter", false)?).await?;
    drop(app);
    let battle = current(&c)?["battle"][0].clone();
    assert_eq!(battle["questId"], 1000000);
    let app = router(&c)?;
    let report = json!({"battleId":battle["id"],"battleResult":1,"winResult":1,"elapsedTurn":1,"reachedWave":1,
 "action":json!({"logs":"","dt":"","hd":"","data":""}).to_string()});
    let raw = lsg_crypto_codec::msgpack_encode(&report)?;
    let bytes = lsg_crypto_codec::rijndael::cbc(
        &lsg_crypto_codec::rijndael::pad(&raw),
        &[4; 32],
        &[8; 32],
        true,
    )?;
    let result = call(
        &app,
        request(
            &who,
            "/battle/result",
            json!({"result":STANDARD.encode(bytes)}),
            "exit",
            false,
        )?,
    )
    .await?;
    assert_eq!(result["battleResult"], 1);
    let after = current(&c)?;
    assert_eq!(after["battle"], json!([]));
    assert_eq!(after["userQuest"][0]["clearNum"], 1);
    Ok(())
}

#[tokio::test]
async fn private_staging_uses_configured_mount_and_fresh_audit() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (c, _) = registered(tmp.path()).await?;
    let dir = phone_export::stage(&c, tmp.path(), "account-000000001", None)?;
    let (hot, cold) = lsg_store::open_pair(
        &dir.join("saves/saves/account-000000001.sqlite"),
        &dir.join("saves/audit/account-000000001.sqlite"),
    )?;
    assert_eq!(lsg_store::state(&hot)?["userGame"][0]["userId"], 1);
    assert_eq!(
        cold.query_row("SELECT COUNT(*) FROM a23_audit_events", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    Ok(())
}
