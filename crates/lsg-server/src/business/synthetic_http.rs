//! Exercise real signed handlers with a small packed catalog and disposable WAL pairs.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::path::Path;

fn profile(root: &Path) -> Result<Config> {
    let mut c = tests::fixture(root)?;
    c.business.slots.clear();
    c.business.economy = "canonical".into();
    let mut master = crate::synthetic::master();
    master["mstQuest"] = json!([{"id":1000000,"spotId":1,"type":1,"flag":0}]);
    master["mstQuestPhase"] =
        json!([{"questId":1000000,"phase":1,"script":{},"friendshipExp":0,"playerExp":0}]);
    master["mstStage"] = json!([{"questId":1000000,"questPhase":1,"wave":1,
        "bgId":100,"bgmId":0,"script":{}}]);
    master["mstTreasureDevice"] = json!([{"id":8,"name":"Sample effect"}]);
    master["mstClass"] = json!([{"id":1,"individuality":0}]);
    master["mstSkill"] = json!([]);
    for (q, spot, war) in [(51, 1, 1001), (52, 2, 1003)] {
        master["mstSpot"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":spot,"warId":war}));
        master["mstQuest"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":q,"spotId":spot,"type":1,"flag":0}));
        master["mstQuestPhase"]
            .as_array_mut()
            .unwrap()
            .push(json!({"questId":q,"phase":1,"script":{},"friendshipExp":0,"playerExp":0}));
        for (k, v) in [(8, 1), (7, 2), (9, 3)] {
            master["mstQuestRelease"]
                .as_array_mut()
                .unwrap()
                .push(json!({"questId":q,"type":k,"targetId":77,"value":v,"openLimit":0}));
        }
    }
    master["mstShop"] = json!([{"id":7,"baseShopId":7,"eventId":0,"shopType":13,"openedAt":1,"closedAt":4102444800_i64,"prices":[1],"payType":2,"purchaseType":10,"limitNum":1,"setNum":5}]);
    master["mstItem"] = json!([{"id":16,"type":2,"maxNum":9999},{"id":42,"type":2,"maxNum":9999},{"id":4001,"type":2,"maxNum":9999}]);
    master["mstSvt"] = json!([{"id":77,"type":1,"classId":1,"flag":0,"name":"Sample",
        "battleName":"Sample","individuality":[],"classPassive":[],"deathRate":0}]);
    master["mstSvtLimit"] = json!([{"svtId":77,"limitCount":0,"hpBase":10,"atkBase":10,"hpMax":20,"atkMax":20,"rarity":5,"lvMax":10}]);
    master["mstSvtCoin"] = json!([{"svtId":77,"summonNum":1}]);
    master["mstConstant"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"MAX_MANA","value":99999}));
    master["mstConstant"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"MAX_PRESENT_BOX_NUM","value":400}));
    master["mstGachaExtraGift"] =
        json!([{"gachaId":11,"idx":1,"giftId":6},{"gachaId":11,"idx":2,"giftId":6}]);
    master["mstGift"] = json!([{"id":6,"type":2,"objectId":3,"num":1}]);
    master["mstGacha"] = json!([{"id":11,"extraGroupId1":9,"extraGroupId2":0,"pickupId":1}]);
    master["mstGachaPickupCollateralGroup"] = json!([{"id":5,"gachaId":11}]);
    master["mstConstant"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"MAX_USER_COMMAND_CODE","value":50}));
    master["mstItem"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":3,"type":2,"maxNum":99999}));
    master["mstShop"].as_array_mut().unwrap().push(json!({"id":8,"baseShopId":8,"eventId":0,"shopType":13,"openedAt":1,"closedAt":4102444800_i64,"prices":[1],"payType":2,"purchaseType":4,"targetIds":[77],"limitNum":2,"setNum":1,"defaultLimitCount":0}));
    for sid in 78..=82 {
        master["mstSvt"].as_array_mut().unwrap().push(
            json!({"id":sid,"type":if sid<80{1}else{6},"classId":1,"flag":0,"name":"Sample",
                "battleName":"Sample","individuality":[],"classPassive":[],"deathRate":0}),
        );
        master["mstSvtLimit"].as_array_mut().unwrap().push(
            json!({"svtId":sid,"limitCount":0,"hpBase":10,"atkBase":10,"hpMax":20,"atkMax":20,"rarity":3,"lvMax":10}),
        );
        master["mstSvtCoin"]
            .as_array_mut()
            .unwrap()
            .push(json!({"svtId":sid,"summonNum":1}));
    }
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
    let mut catalog = catalog;
    catalog["pools"][0]["cards"] = json!(
        ["svt5", "svt4", "svt3", "ce5", "ce4", "ce3"]
            .iter()
            .enumerate()
            .map(|(i, c)| json!({"id":77+i,"category":c,"weight":1}))
            .collect::<Vec<_>>()
    );
    catalog["friend_profiles"] = json!([{"active_svt4_ids":[100300],"entries":[{"gift_id":1,"category":"unit","object_id":77,"weight":1}]}]);
    catalog["tutorial"] = json!({"weights":[["svt4",1000]],"categories":{"svt4":[77],"ce4":[80]}});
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
 "runtime":{"catalog":{"groups":{}},"templates":{"setup_battle":{"battleInfo":{"raidInfo":null,"startRaidInfo":null,"superBossInfo":null,"myDeck":{"svts":[{"id":1,"initPos":1,"uniqueId":1,"userSvtId":0,"userSvtEquipIds":[]}]}}},"result_success":{}},"release":{},
 "teaching_battles":{"models":[{"key":[1000000,1],"AP_policy":{},"narrative_links":[],"dream_party":{"myDeck":{"svts":[]},"userSvt":[],"userEquipId":0}}]}},
 "drops":{"items":[],"servants":[],"aliases":{}},"chest":{},"pin":digest(&raw),"ap_quote_source_pin":"",
 "post_missions":{"details":[],"servants":{},"ember_cards":[]},"boosted":false,"difficulty":"normal"});
    insert("meta", json!("battle"), battle)?;
    for sid in [77, 78] {
        insert(
            "battle_runtime_named",
            json!(format!("Servants/{sid}")),
            json!({"name":format!("Servants/{sid}"),"bytes":1,"sha256":"0".repeat(64)}),
        )?;
    }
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
    Ok(exchange(app, request).await?["response"][0]["success"].clone())
}
async fn exchange(app: &Router, request: axum::http::Request<Body>) -> Result<Value> {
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
    Ok(packet)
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
    tables["userGame"][0]["stone"] = json!(100);
    tables["userGame"][0]["freeStone"] = json!(100);
    tables["tblUserGame"][0]["friendPoint"] = json!(5000);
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
    assert_eq!(state["userSvtCollection"][0]["status"], 2);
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
    let result_body = fixture_result(&battle, 1)?;
    let result = call(
        &app,
        request(&who, "/battle/result", result_body, "exit", false)?,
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

// Collection checks use the signed router and disposable account databases.
fn entry(t: &Value, sid: i64) -> &Value {
    training::list(t, "userSvtCollection")
        .find(|r| r["svtId"] == sid)
        .expect("collection row")
}
fn obtained(t: &Value, sid: i64, count: i64) {
    let r = entry(t, sid);
    assert_eq!(r["status"], 2);
    assert_eq!(r["getNum"], count);
    assert_eq!(r["totalGetNum"], count);
}
fn seed(c: &Config, change: impl FnOnce(&mut Value)) -> Result<()> {
    let name = "account-000000001.sqlite";
    let (mut h, mut cold) =
        lsg_store::open_pair(&c.runtime.saves.join(name), &c.runtime.audit.join(name))?;
    let mut t = lsg_store::state(&h)?;
    change(&mut t);
    let rev = revision(&h)?;
    lsg_store::commit_operation(
        &mut h,
        rev,
        t.as_object().unwrap(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        &json!({"fixture":"collection"}),
    )?;
    lsg_store::flush_audit(&mut h, &mut cold)?;
    Ok(())
}
fn gate(m: &Value, t: &Value, expected: bool) -> Result<()> {
    let policy: mission::Policy = serde_json::from_value(json!({
      "missions":{"1":{"giftId":1}},
      "conditions":{"1":[{"missionProgressType":4,"condType":178,"targetIds":[103],"targetNum":1}]},
      "details":{},"svts":{"77":{"type":1,"classId":1}},"quests":[],"gachas":[],"rarity":{},"gifts":{},"daily":[],"excluded":[]
    }))?;
    let progress = policy.evaluate(t, &BTreeMap::new(), stamp()?)?;
    assert_eq!(serde_json::to_value(&progress[&1])?["complete"], expected);

    let release = quest_release::ServantRelease::new(m)?;
    for q in [51, 52] {
        let observed = release.observe(t, 1, q, 1, stamp()?)?;
        assert_eq!(observed["conditions"].as_array().unwrap().len(), 3);
        assert_eq!(
            observed["predicate_value"], expected,
            "quest {q}: {observed}"
        );
    }
    Ok(())
}
fn selectors(gid: i64, num: i64) -> Value {
    json!({"gachaId":gid,"gachaSubId":0,"ticketItemId":0,"shopIdIndex":if num==11{2}else{1},"num":num,"storyAdjustIds":[],"selectBonusList":""})
}
#[tokio::test]
async fn collection_signed_summons() -> Result<()> {
    for (gid, batches) in [
        // Seven singles across six definitions force a duplicate regardless of RNG.
        (11, vec![1, 1, 1, 1, 1, 1, 1, 11, 11]),
        (11, vec![11]),
        (1, vec![1, 1]),
        (101, vec![11]),
    ] {
        let dir = tempfile::tempdir()?;
        let (c, who) = registered(dir.path()).await?;
        if gid == 101 {
            seed(
                &c,
                |t| {
                    t["userQuest"] =
                        json!([{"userId":1,"questId":1000002,"clearNum":1,"status":0,"expireAt":0}])
                },
            )?;
        }
        let app = router(&c)?;
        let mut counts = BTreeMap::new();
        for (i, num) in batches.into_iter().enumerate() {
            let key = format!("draw-{i}");
            let packet = exchange(
                &app,
                request(&who, "/gacha/draw", selectors(gid, num), &key, false)?,
            )
            .await?;
            let infos = rows(&packet["response"][0]["success"], "gachaInfos")?;
            assert_eq!(infos.len(), num as usize);
            for info in infos {
                let sid = info["objectId"].as_i64().unwrap();
                let n = counts.entry(sid).or_insert(0_i64);
                assert_eq!(info["isNew"], *n == 0);
                *n += 1;
            }
            let saved = current(&c)?;
            for (&sid, &n) in &counts {
                obtained(&saved, sid, n);
            }
            let cache = &packet["cache"];
            for info in infos {
                let sid = info["objectId"].as_i64().unwrap();
                let view = if training::list(&cache["updated"], "userSvtCollection")
                    .any(|r| r["svtId"] == sid)
                {
                    &cache["updated"]
                } else {
                    &cache["replaced"]
                };
                obtained(view, sid, counts[&sid]);
            }
            call(
                &app,
                request(&who, "/gacha/draw", selectors(gid, num), &key, false)?,
            )
            .await?;
            assert_eq!(current(&c)?, saved);
        }
    }
    Ok(())
}
#[tokio::test]
async fn collection_signed_shop_and_mail() -> Result<()> {
    for shop in [false, true] {
        let dir = tempfile::tempdir()?;
        let (c, who) = registered(dir.path()).await?;
        if !shop {
            seed(&c, |t| {
                t["userPresentBox"]=json!([1,2].map(|id|json!({"presentId":id,"receiveUserId":1,"giftType":1,"objectId":77,"num":1,"lv":1,"limitCount":0,"message":"sample","createdAt":1})))
            })?;
        }
        let app = router(&c)?;
        for count in 1..=2 {
            if shop {
                call(
                    &app,
                    request(
                        &who,
                        "/shop/purchase",
                        json!({"id":8,"num":1}),
                        &format!("buy-{count}"),
                        false,
                    )?,
                )
                .await?;
                let t = current(&c)?;
                if count == 1 {
                    assert!(rows(&t, "userSvtCollection")?.is_empty())
                } else {
                    obtained(&t, 77, 1)
                }
            }
            let t = current(&c)?;
            let id = training::list(&t, "userPresentBox")
                .find(|r| r["objectId"] == 77)
                .unwrap()["presentId"]
                .clone();
            let req = json!({"presentIds":[id],"itemSelectIdx":0,"itemSelectNum":0});
            for attempt in 0..2 {
                let pkt = exchange(
                    &app,
                    request(
                        &who,
                        "/present/receive",
                        req.clone(),
                        &format!("gift-{count}"),
                        false,
                    )?,
                )
                .await?;
                if attempt == 0 {
                    let view = &pkt["cache"];
                    let table = if view["updated"]["userSvtCollection"].is_array() {
                        &view["updated"]
                    } else {
                        &view["replaced"]
                    };
                    obtained(table, 77, count);
                }
                obtained(&current(&c)?, 77, count);
            }
        }
    }
    Ok(())
}
#[tokio::test]
async fn collection_login_restores_release_after_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (c, who) = registered(dir.path()).await?;
    let app = router(&c)?;
    call(
        &app,
        request(&who, "/gacha/draw", selectors(11, 1), "draw", false)?,
    )
    .await?;
    let data = call(
        &app,
        axum::http::Request::builder()
            .method("GET")
            .uri("/gamedata/top")
            .body(Body::empty())?,
    )
    .await?;
    let master = lsg_crypto_codec::msgpack_decode(&lsg_crypto_codec::decode_master(
        data["master"].as_str().unwrap().as_bytes(),
    )?)?;
    drop(app);
    let mut t = current(&c)?;
    gate(&master, &t, false)?;
    t["userSvtCollection"][0]["maxLimitCount"] = json!(2);
    gate(&master, &t, false)?;
    t["userSvtCollection"][0]["friendshipRank"] = json!(3);
    assert!(servant_voice::obtained(&t, 1, 77));
    gate(&master, &t, true)?;
    seed(&c, |saved| {
        let r = &mut t["userSvtCollection"][0];
        r["status"] = json!(0);
        for k in ["getNum", "totalGetNum"] {
            r.as_object_mut().unwrap().remove(k);
        }
        t["userLogin"] = json!([{"userId":1,"totalLoginCount":1,"lastLoginAt":stamp().unwrap()}]);
        *saved = t;
    })?;
    assert!(!servant_voice::obtained(&current(&c)?, 1, 77));
    gate(&master, &current(&c)?, false)?;
    for _ in 0..2 {
        let app = router(&c)?;
        let packet = exchange(
            &app,
            request(&who, "/login/top", json!({}), "login", false)?,
        )
        .await?;
        let wire = &packet["cache"]["replaced"];
        obtained(wire, 77, 1);
        assert!(servant_voice::obtained(wire, 1, 77));
        gate(&master, wire, true)?;
        let saved = current(&c)?;
        obtained(&saved, 77, 1);
        gate(&master, &saved, true)?;
        assert_eq!(entry(&saved, 77)["friendshipRank"], 3);
        assert_eq!(entry(&saved, 77)["maxLimitCount"], 2);
    }
    Ok(())
}
#[path = "synthetic_http/dlc.rs"]
mod dlc;

fn fixture_result(battle: &Value, status: i64) -> Result<Value> {
    let report = json!({"battleId":battle["id"],"battleResult":status,"winResult":1,"elapsedTurn":1,"reachedWave":1,
 "action":json!({"logs":"","dt":"","hd":"","data":""}).to_string()});
    let raw = lsg_crypto_codec::msgpack_encode(&report)?;
    let bytes = lsg_crypto_codec::rijndael::cbc(
        &lsg_crypto_codec::rijndael::pad(&raw),
        &[4; 32],
        &[8; 32],
        true,
    )?;
    Ok(json!({"result":STANDARD.encode(bytes)}))
}
