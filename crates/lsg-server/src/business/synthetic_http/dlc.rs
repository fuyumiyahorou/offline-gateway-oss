use super::*;
use std::fs;
use tower::ServiceExt;
const DEMO: &str = "demo-branching-story";
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
fn source() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/demo-branching-story"
    ))
}
async fn request(
    app: &Router,
    path: &str,
    token: &str,
    body: Value,
    status: u16,
) -> Result<Vec<u8>> {
    let req = axum::http::Request::builder()
        .uri(path)
        .header("host", "localhost")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .method(if body.is_null() { "GET" } else { "POST" })
        .body(if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        })?;
    let r = app.clone().oneshot(req).await?;
    assert_eq!(r.status().as_u16(), status, "{path} {body}");
    Ok(axum::body::to_bytes(r.into_body(), 1 << 24).await?.to_vec())
}
async fn act(app: &Router, token: &str, body: Value, status: u16) -> Result<Value> {
    let data = request(
        app,
        &format!("/story-dlc/{DEMO}/control"),
        token,
        body,
        status,
    )
    .await?;
    if status != 200 {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&data)?)
}
async fn master(app: &Router) -> Result<Value> {
    let top: Value =
        serde_json::from_slice(&request(app, "/gamedata/top", "", Value::Null, 200).await?)?;
    lsg_crypto_codec::msgpack_decode(&lsg_crypto_codec::decode_master(
        top["response"][0]["success"]["master"]
            .as_str()
            .context("wire")?
            .as_bytes(),
    )?)
}
#[tokio::test]
async fn mounted_story_roundtrip() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut c, _) = registered(root).await?;
    fs::create_dir_all(&c.assets.root)?;
    c.assets.overlays = vec![c.assets.root.clone()];
    c.assets.route_map = root.join("routes.sqlite");
    Connection::open(&c.assets.route_map)?
        .execute_batch("CREATE TABLE files(name,overlay); CREATE TABLE aliases(name,hash);")?;
    fs::write(&c.assets.index, "sample index")?;
    let base = crate::router(&c)?;
    request(&base, "/story-dlc/catalog", "", Value::Null, 404).await?;
    let projection = master(&base).await?;
    drop(base);
    assert!(!c.runtime.root.join("story-dlc").exists());
    let paths = [
        c.runtime.saves.join("account-000000001.sqlite"),
        c.runtime.audit.join("account-000000001.sqlite"),
        root.join("pack/runtime_master.sqlite"),
        c.assets.route_map.clone(),
        c.assets.index.clone(),
    ];
    let snapshot = || {
        paths
            .iter()
            .map(fs::read)
            .collect::<std::io::Result<Vec<_>>>()
    };
    let before = snapshot()?;
    let dir = story_dlc::compile(source(), &root.join("dlc"))?;
    c.business.story_mounts.push(dir.clone());
    for (id, t) in [("1", A), ("2", B)] {
        c.business
            .story_accounts
            .insert(id.into(), digest(t.as_bytes()));
    }
    let app = crate::router(&c)?;
    let combined: Value =
        serde_json::from_slice(&request(&app, "/story-dlc/master", "", Value::Null, 200).await?)?;
    for id in [51, 1800000011] {
        assert!(
            combined["mstQuest"]
                .as_array()
                .unwrap()
                .iter()
                .any(|q| q["id"] == id)
        );
    }
    assert_eq!(
        combined["mstQuestRelease"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["require_flags"]["trust"],
        2
    );
    let catalog: Value =
        serde_json::from_slice(&request(&app, "/story-dlc/catalog", "", Value::Null, 200).await?)?;
    assert_eq!(
        catalog[0]["overlay"]["mstQuest"].as_array().unwrap().len(),
        4
    );
    assert_eq!(catalog[0]["overlay"]["mstWar"][0]["entry"], 1800000011);
    request(&app, "/story-dlc", "", Value::Null, 200).await?;
    let view = json!({"action":"view"});
    act(&app, "", view.clone(), 401).await?;
    let initial = act(&app, A, view.clone(), 200).await?;
    let script: Value = serde_json::from_slice(
        &request(
            &app,
            &format!("/story-dlc/{DEMO}/scripts/1800000021.json"),
            "",
            Value::Null,
            200,
        )
        .await?,
    )?;
    assert_eq!(script["choices"][1], "B. Follow the bell");
    let pick = json!({"action":"choose","index":0,"revision":0});
    let bad = act(&app, A, pick.clone(), 200).await?;
    assert_eq!(bad["run"]["flags"]["sail"], false);
    assert_eq!(bad["endings"], json!(["bad"]));
    act(&app, A, pick, 409).await?;
    assert_eq!(act(&app, B, view.clone(), 200).await?, initial);
    drop(app);
    let app = crate::router(&c)?;
    let back = act(
        &app,
        A,
        json!({"action":"load","slot":"auto-pier","revision":1}),
        200,
    )
    .await?;
    assert_eq!(back["run"], initial["run"]);
    assert_eq!(back["endings"], bad["endings"]);
    let reef = act(
        &app,
        A,
        json!({"action":"choose","index":1,"revision":2}),
        200,
    )
    .await?;
    assert_eq!(reef["run"]["flags"]["trust"], 2);
    act(&app, A, json!({"action":"advance","revision":3}), 409).await?;
    act(
        &app,
        A,
        json!({"action":"save","slot":"reef","revision":3}),
        200,
    )
    .await?;
    let fight = act(&app, A, json!({"action":"strike","revision":4}), 200).await?;
    assert_eq!(fight["run"]["hp"], 1);
    let end = act(&app, A, json!({"action":"strike","revision":5}), 200).await?;
    assert_eq!(end["run"]["scene"], "dawn");
    assert_eq!(
        end["run"]["completed"],
        json!([1800000011, 1800000013, 1800000014])
    );
    assert_eq!(end["endings"], json!(["bad", "true"]));
    let restore = act(
        &app,
        A,
        json!({"action":"load","slot":"reef","revision":6}),
        200,
    )
    .await?;
    assert_eq!(restore["run"], reef["run"]);
    assert_eq!(restore["endings"], end["endings"]);
    drop(app);
    assert!(before == snapshot()?);
    c.business.story_mounts.clear();
    fs::rename(&dir, root.join("removed"))?;
    let base = crate::router(&c)?;
    request(&base, "/story-dlc/catalog", "", Value::Null, 404).await?;
    assert_eq!(master(&base).await?, projection);
    assert_eq!(
        request(&base, "/AssetStorage.txt", "", Value::Null, 200).await?,
        b"sample index"
    );
    drop(base);
    assert!(before == snapshot()?);
    Ok(())
}
#[test]
fn refuses_master_collisions_and_changed_scripts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut c = profile(root)?;
    let demo = story_dlc::compile(source(), &root.join("dlc"))?;
    c.business.story_mounts.push(demo.clone());
    c.business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let db = Connection::open(root.join("pack/runtime_master.sqlite"))?;
    for (name, id) in [
        ("mstWar", 1800000000),
        ("mstSpot", 1800000001),
        ("mstQuest", 1800000011),
        ("mstScript", 1800000021),
    ] {
        let tx = db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO records VALUES('table',?,?)",
            (
                rmp_serde::to_vec(name)?,
                rmp_serde::to_vec_named(&json!([{"id":id}]))?,
            ),
        )?;
        tx.commit()?;
        let err = story_dlc::attach(Router::new(), &c)
            .err()
            .context("collision accepted")?
            .to_string();
        assert!(err.contains(name) && err.contains(&id.to_string()), "{err}");
        db.execute(
            "UPDATE records SET payload=? WHERE kind='table' AND id=?",
            (rmp_serde::to_vec(&json!([]))?, rmp_serde::to_vec(name)?),
        )?;
    }
    c.business.story_mounts.push(demo.clone());
    assert!(story_dlc::attach(Router::new(), &c).is_err());
    c.business.story_mounts.pop();
    fs::write(demo.join("scripts/1800000021.json"), "{}")?;
    assert!(
        story_dlc::attach(Router::new(), &c)
            .err()
            .unwrap()
            .to_string()
            .contains("SHA-256")
    );
    let path = demo.join("dlc.json");
    let mut m: Value = serde_json::from_slice(&fs::read(&path)?)?;
    m["enabled"] = json!(false);
    fs::write(path, serde_json::to_vec(&m)?)?;
    let _disabled = story_dlc::attach(Router::new(), &c)?;
    assert!(!c.runtime.root.join("story-dlc").exists());
    Ok(())
}
#[tokio::test]
async fn separate_packs_and_verified_media() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut c = profile(root)?;
    let out = root.join("dlc");
    let demo = story_dlc::compile(source(), &out)?;
    let input = root.join("input");
    fs::create_dir_all(input.join("assets"))?;
    let mut ir: Value = serde_json::from_str(
        &fs::read_to_string(source().join("story.json"))?
            .replace(DEMO, "second")
            .replace("18000000", "18100000"),
    )?;
    ir["scenes"][0]["background"] = json!("../escape.png");
    fs::write(input.join("story.json"), serde_json::to_vec(&ir)?)?;
    assert!(story_dlc::compile(&input, &out).is_err());
    ir["scenes"][0]["background"] = json!("light.png");
    fs::write(input.join("story.json"), serde_json::to_vec(&ir)?)?;
    fs::write(input.join("assets/light.png"), b"fixture")?;
    let second = story_dlc::compile(&input, &out)?;
    c.business.story_mounts = vec![demo, second.clone()];
    c.business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let app = story_dlc::attach(Router::new(), &c)?;
    fs::write(second.join("assets/light.png"), b"changed")?;
    assert_eq!(
        request(
            &app,
            "/story-dlc/second/assets/light.png",
            "",
            Value::Null,
            200
        )
        .await?,
        b"fixture"
    );
    act(
        &app,
        A,
        json!({"action":"choose","index":0,"revision":0}),
        200,
    )
    .await?;
    let other: Value = serde_json::from_slice(
        &request(
            &app,
            "/story-dlc/second/control",
            A,
            json!({"action":"view"}),
            200,
        )
        .await?,
    )?;
    assert_eq!(other["endings"], json!([]));
    assert_eq!(other["revision"], 0);
    assert!(story_dlc::attach(Router::new(), &c).is_err());
    Ok(())
}

#[tokio::test]
async fn signed_native_story_rewind() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut c, who) = registered(root).await?;
    let file = c.runtime.saves.join("account-000000001.sqlite");
    let before = fs::read(&file)?;
    c.business
        .story_mounts
        .push(story_dlc::compile(source(), &root.join("dlc"))?);
    c.business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let app = router(&c)?;
    let native = master(&app).await?;
    for (table, key, id) in [
        ("mstWar", "id", 1800000000),
        ("mstSpot", "id", 1800000001),
        ("mstQuest", "id", 1800000015),
        ("mstQuestPhase", "questId", 1800000013),
        ("mstQuestRelease", "questId", 1800000014),
    ] {
        assert!(
            rows(&native, table)?.iter().any(|r| r[key] == id),
            "{table}"
        );
    }
    let send = |q: i64, route: Option<Vec<i64>>, key: &str| {
        let mut fields = json!({"questId":q,"questPhase":1});
        let path = if let Some(r) = route {
            fields["routeSelect"] = json!(r);
            "/battle/scenario"
        } else {
            "/battle/setupScenario"
        };
        super::super::request(&who, path, fields, key, false)
    };
    call(&app, send(1800000011, None, "setup")?).await?;
    let before_skip = act(&app, A, json!({"action":"view"}), 200).await?;
    call(&app, send(1800000011, Some(vec![]), "skip-unresolved")?).await?;
    let after_skip = act(&app, A, json!({"action":"view"}), 200).await?;
    assert_eq!(after_skip["run"]["scene"], before_skip["run"]["scene"]);
    assert_eq!(after_skip["revision"], before_skip["revision"]);
    for _ in 0..2 {
        call(&app, send(1800000011, Some(vec![1]), "a")?).await?;
    }
    call(&app, send(1800000012, Some(vec![]), "end")?).await?;
    let view = json!({"action":"view"});
    let bad = act(&app, A, view.clone(), 200).await?;
    assert_eq!(bad["endings"], json!(["bad"]));
    assert_eq!(bad["revision"], 1);
    call(&app, send(1800000015, Some(vec![]), "rewind")?).await?;
    let back = act(&app, A, view.clone(), 200).await?;
    assert_eq!(back["run"]["completed"], json!([]));
    assert_eq!(back["run"]["flags"], json!({}));
    assert_eq!(back["endings"], bad["endings"]);
    call(&app, send(1800000011, Some(vec![2]), "b")?).await?;
    let state = act(&app, A, view, 200).await?;
    assert_eq!(state["run"]["scene"], "reef");
    assert_eq!(state["run"]["flags"]["trust"], 2);
    assert!(
        call(&app, send(1800000013, Some(vec![]), "skip")?)
            .await
            .is_err()
    );
    drop(app);
    assert!(before == fs::read(file)?);
    Ok(())
}

#[tokio::test]
async fn three_locked_npc_battles_use_untouched_runtime_pack() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut config, who) = registered(root).await?;
    let runtime = root.join("pack/runtime_master.sqlite");
    let before = fs::read(&runtime)?;
    let input = root.join("fixed-party");
    fs::create_dir(&input)?;
    let guest = json!({"slot":1,"svt_id":77,"level":10,"hp":500,"atk":50,
        "ascension":0,"skill_ids":[0,0,0],"skill_levels":[0,0,0],"np_id":8,"np_level":1});
    let enemy = json!({"svt_id":78,"level":1,"hp":10,"atk":1,"class_id":1,
        "skill_ids":[0,0,0],"skill_levels":[0,0,0],"np_id":0,"np_level":0,"ai_id":1});
    let mut scenes = vec![];
    for i in 0..3 {
        scenes.push(json!({"id":format!("room{i}"),"spot_id":1800000101+i,
            "quest_id":1800000111+i,"script_id":1800000121+i,
            "dialogue":[format!("Room {i}.")],
            "battle_encounter":{"name":format!("Room {i}"),"hp":1,
                "source_quest":1000000,"party_mode":"locked_npc_only",
                "npcs":[guest],"waves":[[enemy]]},
            "goto_scene":format!("room{}",i+1)}));
    }
    scenes.push(json!({"id":"room3","spot_id":1800000104,
        "quest_id":1800000114,"script_id":1800000124,
        "dialogue":["All rooms cleared."],"ending_id":"complete"}));
    fs::write(
        input.join("story.json"),
        serde_json::to_vec(&json!({
            "pack_id":"neutral-fixed-party","version":"1.0","title":"Three rooms",
            "war_id":1800000100,"scenes":scenes
        }))?,
    )?;
    config
        .business
        .story_mounts
        .push(story_dlc::compile(&input, &root.join("dlc"))?);
    config
        .business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let app = router(&config)?;
    let projected = master(&app).await?;
    for table in [
        "mstQuestPhase",
        "mstQuestPhaseDetail",
        "mstStage",
        "npcFollower",
        "npcSvtFollower",
    ] {
        let count = rows(&projected, table)?
            .iter()
            .filter(|r| {
                let quest = if table == "npcSvtFollower" {
                    0
                } else {
                    r["questId"].as_i64().unwrap_or(0)
                };
                table == "npcSvtFollower" && r["id"].as_i64().is_some_and(|id| id >= 1_900_000_000)
                    || (1800000111..=1800000113).contains(&quest)
            })
            .count();
        assert!(count >= 3, "{table}: {count}");
    }
    let library = story_dlc::mount(&config)?.context("mounted test DLC")?;
    let overlay: Value = library.overlay()?.into();
    for i in 0..3 {
        let q = 1800000111_i64 + i;
        let wrapper = rows(&overlay, "npcFollower")?
            .iter()
            .find(|r| r["questId"] == q)
            .context("guest wrapper")?;
        let slots: Vec<_> = (1..=6).map(|slot| json!({
            "id":slot,"initPos":slot,"userSvtId":0,"svtId":0,
            "userSvtEquipIds":[],"svtEquipIds":[],
            "isFollowerSvt":slot==1,
            "npcFollowerSvtId":if slot==1 { wrapper["leaderSvtId"].clone() } else { json!(0) },
            "equipTarget2SkillChange":0
        })).collect();
        let deck = json!({"svts":slots,"userEquipId":0,"waveSvts":[]});
        let form = |deck: &Value| -> Result<Value> {
            Ok(json!({
                "questId":q,"phase":1,"eventId":0,"restartWave":0,
                "deckInfo":STANDARD.encode(lsg_crypto_codec::msgpack_encode(deck)?),
                "grandSvtInfo":STANDARD.encode(lsg_crypto_codec::msgpack_encode(&json!([]))?)
            }))
        };
        let mut forged = deck.clone();
        forged["svts"][0]["userSvtId"] = json!(42);
        let bad = app
            .clone()
            .oneshot(super::super::request(
                &who,
                "/eventDeck/setup",
                form(&forged)?,
                &format!("forged-{i}"),
                false,
            )?)
            .await?;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        call(
            &app,
            super::super::request(
                &who,
                "/eventDeck/setup",
                form(&deck)?,
                &format!("deck-{i}"),
                false,
            )?,
        )
        .await?;
        let menu = exchange(
            &app,
            super::super::request(
                &who,
                "/follower/list",
                json!({"questId":q,"questPhase":1,"refresh":false}),
                &format!("support-{i}"),
                false,
            )?,
        )
        .await?;
        let choices = rows(&menu["cache"]["updated"], "npcFollower")?;
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0]["id"], wrapper["id"]);
        assert_eq!(choices[0]["questId"], q);
        assert_eq!(choices[0]["flag"], 0);
        assert!(
            rows(&menu["cache"]["updated"], "userFollower")?[0]["followerInfo"]
                .as_array()
                .is_some_and(Vec::is_empty)
        );
        let mut setup = json!({"appVer":"1.0","dataVer":1});
        for key in battle_engine::SCALARS {
            setup[*key] = json!(0);
        }
        for key in battle_engine::LISTS {
            setup[*key] = json!([]);
        }
        for key in battle_engine::MAPS {
            setup[*key] = json!({});
        }
        setup["questId"] = json!(q);
        setup["questPhase"] = json!(1);
        setup["followerId"] = wrapper["id"].clone();
        setup["followerType"] = json!(3);
        let mut foreign = setup.clone();
        foreign["followerId"] = json!(123456);
        let bad = app
            .clone()
            .oneshot(super::super::request(
                &who,
                "/battle/setup",
                foreign,
                &format!("foreign-support-{i}"),
                false,
            )?)
            .await?;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
        let packet = exchange(
            &app,
            super::super::request(&who, "/battle/setup", setup, &format!("setup-{i}"), false)?,
        )
        .await?;
        let battle = &packet["cache"]["replaced"]["battle"][0];
        assert_eq!(battle["questId"], q);
        call(
            &app,
            super::super::request(
                &who,
                "/battle/result",
                fixture_result(battle, 1)?,
                &format!("result-{i}"),
                false,
            )?,
        )
        .await?;
    }
    assert_eq!(before, fs::read(runtime)?);
    Ok(())
}

#[tokio::test]
async fn thousand_native_rooms_mount_and_keep_an_early_flag() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut config, _) = registered(root).await?;
    let runtime = root.join("pack/runtime_master.sqlite");
    let before = fs::read(&runtime)?;
    let input = root.join("many-rooms");
    fs::create_dir(&input)?;
    let scenes: Vec<_> = (0..1001)
        .map(|i| {
            let mut scene = json!({
                "id":format!("room{i}"),
                "spot_id":1_800_200_000+i,
                "quest_id":1_800_202_000+i,
                "script_id":1_800_204_000+i,
                "dialogue":[format!("Room {i}.")],
                "timeline":[{"at":0,"op":"native_bgm","cue":"BGM_EVENT_11"}]
            });
            if i == 0 {
                scene["set_flags"] = json!({"early_trust":2});
            }
            if i == 1000 {
                scene["require_flags"] = json!({"early_trust":2});
                scene["ending_id"] = json!("complete");
            } else {
                scene["goto_scene"] = json!(format!("room{}", i + 1));
            }
            scene
        })
        .collect();
    fs::write(
        input.join("story.json"),
        serde_json::to_vec(&json!({
            "pack_id":"many-rooms","version":"1.0","title":"Many rooms",
            "war_id":1_800_199_999,"native":{"script_base":1_910_000},
            "scenes":scenes
        }))?,
    )?;
    config
        .business
        .story_mounts
        .push(story_dlc::compile(&input, &root.join("dlc"))?);
    config
        .business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let library = story_dlc::mount(&config)?.context("large story mount")?;
    let app = story_dlc::routes(Router::new(), library);
    let projection: Value =
        serde_json::from_slice(&request(&app, "/story-dlc/master", "", Value::Null, 200).await?)?;
    assert_eq!(
        projection["mstQuest"]
            .as_array()
            .context("quests")?
            .iter()
            .filter(|row| row["id"]
                .as_i64()
                .is_some_and(|id| (1_800_202_000..=1_800_203_000).contains(&id)))
            .count(),
        1001
    );
    let route = "/story-dlc/many-rooms/control";
    let first: Value =
        serde_json::from_slice(&request(&app, route, A, json!({"action":"view"}), 200).await?)?;
    assert_eq!(first["run"]["scene"], "room0");
    for revision in 0..1000 {
        let data: Value = serde_json::from_slice(
            &request(
                &app,
                route,
                A,
                json!({"action":"advance","revision":revision}),
                200,
            )
            .await?,
        )?;
        if revision == 999 {
            assert_eq!(data["run"]["scene"], "room1000");
            assert_eq!(data["run"]["flags"]["early_trust"], 2);
            assert_eq!(data["endings"], json!(["complete"]));
        }
    }
    assert_eq!(before, fs::read(runtime)?);
    Ok(())
}

#[test]
fn rewind_after_combat_preserves_the_won_encounter() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut c = profile(root)?;
    let mut ir: Value = serde_json::from_slice(&fs::read(source().join("story.json"))?)?;
    ir["scenes"].as_array_mut().unwrap().insert(
        0,
        json!({
            "id":"intro","spot_id":1800000040,"quest_id":1800000041,"script_id":1800000042,
            "dialogue":[],"battle_encounter":{"name":"Gate","hp":1,"source_quest":94061636},
            "goto_scene":"pier","set_flags":{"opened":true}
        }),
    );
    fs::write(root.join("story.json"), serde_json::to_vec(&ir)?)?;
    c.business
        .story_mounts
        .push(story_dlc::compile(root, &root.join("dlc"))?);
    c.business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let lib = story_dlc::mount(&c)?.unwrap();
    lib.scenario(1, 1800000015, "restart", Some(&[]))?;
    lib.start_battle(1, 1800000041, "gate", || {
        Ok(serde_json::from_str(r#"{"battle":{"id":42}}"#)?)
    })?;
    lib.settle_battle(1, 42, true, |_| Ok(()))?;
    lib.scenario(1, 1800000011, "A", Some(&[1]))?;
    lib.scenario(1, 1800000015, "rewind", Some(&[]))?;
    lib.scenario(1, 1800000011, "B", Some(&[2]))?;
    assert!(
        lib.quest_rows(1, 1)?
            .iter()
            .any(|q| q["questId"] == 1800000041 && q["clearNum"] == 1)
    );
    Ok(())
}

#[test]
fn frozen_encounter_rejects_stale_and_nonwinning_results() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut c = profile(root)?;
    c.business
        .story_mounts
        .push(story_dlc::compile(source(), &root.join("dlc"))?);
    c.business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let lib = story_dlc::mount(&c)?.unwrap();
    let q = 1800000013;
    let begin = |id: i64| {
        lib.start_battle(1, q, &id.to_string(), || {
            Ok(serde_json::from_str(&format!(
                r#"{{"battle":{{"id":{id}}}}}"#
            ))?)
        })
    };
    assert!(begin(1).is_err());
    lib.scenario(1, 1800000011, "branch", Some(&[2]))?;
    begin(2)?;
    assert!(lib.settle_battle(2, 2, true, |_| Ok(())).is_err());
    assert!(
        lib.settle_battle(1, 2, true, |_| anyhow::bail!("invalid action"))
            .is_err()
    );
    lib.settle_battle(1, 2, false, |_| Ok(()))?;
    assert!(lib.settle_battle(1, 2, true, |_| Ok(())).is_err());
    begin(3)?;
    lib.scenario(1, 1800000015, "rewind", Some(&[]))?;
    assert!(lib.settle_battle(1, 3, true, |_| Ok(())).is_err());
    lib.scenario(1, 1800000011, "branch2", Some(&[2]))?;
    begin(4)?;
    lib.settle_battle(1, 4, true, |_| Ok(()))?;
    lib.scenario(1, 1800000014, "end", Some(&[]))?;
    assert!(
        lib.quest_rows(1, 1)?
            .iter()
            .any(|r| r["questId"] == 1800000014 && r["clearNum"] == 1)
    );
    Ok(())
}

#[tokio::test]
async fn native_bundle_routes_index_and_unplug() -> Result<()> {
    check_native_routes(false, false).await
}

#[tokio::test]
async fn native_timeline_asset_routes_and_unplug() -> Result<()> {
    check_native_routes(true, false).await
}

#[tokio::test]
async fn signed_gate_reader_survives_restart_without_save_changes() -> Result<()> {
    check_native_routes(false, true).await
}

async fn check_native_routes(media: bool, reader: bool) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut c, who) = registered(root).await?;
    fs::create_dir_all(&c.assets.root)?;
    c.assets.overlays = vec![c.assets.root.clone()];
    c.assets.route_map = root.join("routes.sqlite");
    let db = Connection::open(&c.assets.route_map)?;
    db.execute_batch("CREATE TABLE files(name,overlay); CREATE TABLE aliases(name,hash);")?;
    let mut body = String::from("@LocalDataVersion1,1\n");
    let mut bundles = json!({});
    let overlay = root.join("atlas");
    fs::create_dir(&overlay)?;
    let mut routes = vec![];
    for (i, name) in [
        "Banner/DownloadBanner",
        "ScriptActionEncrypt/01",
        "ScriptActionEncrypt/ScriptFileList",
    ]
    .into_iter()
    .enumerate()
    {
        let alias = format!("{}.unity3d", name.replace('/', "_"));
        let file = format!("fixture{i}.bin");
        let data = format!("neutral{i}");
        fs::write(overlay.join(&alias), &data)?;
        fs::write(c.assets.root.join(&file), "base")?;
        db.execute("INSERT INTO files VALUES(?,NULL)", [&file])?;
        db.execute("INSERT INTO aliases VALUES(?,?)", [&alias, &file])?;
        body.push_str(&format!("1,SYSTEM,4,0,{name}\n"));
        bundles[name] = json!(digest(data.as_bytes()));
        routes.push((alias, file, data));
    }
    drop(db);
    let base =
        lsg_crypto_codec::encode_index(&format!("~{}\n{body}", crc32fast::hash(body.as_bytes())))?;
    fs::write(&c.assets.index, &base)?;
    if reader {
        let path = overlay.join("overlay.json");
        let mut art = json!({
            "index":digest(&base),"packs":{},"gate_art":true,
            "bundles":{"Banner/DownloadBanner":bundles["Banner/DownloadBanner"]}
        });
        c.business.story_assets = Some(overlay.clone());
        fs::write(&path, serde_json::to_vec(&art)?)?;
        let assets = crate::dlc_assets::Assets::load(&c, None)?.context("missing menu atlas")?;
        assert!(assets.gate_art && assets.gate.is_empty());
        art["bundles"] = bundles.clone();
        fs::write(&path, serde_json::to_vec(&art)?)?;
        assert!(crate::dlc_assets::Assets::load(&c, None).is_err());
        art["packs"] = json!({"disabled":"old"});
        fs::write(&path, serde_json::to_vec(&art)?)?;
        assert!(crate::dlc_assets::Assets::load(&c, None)?.is_none());

        let labels: Vec<_> = (0..24).map(|i| format!("Reader {i}")).collect();
        fs::write(
            overlay.join("overlay.json"),
            serde_json::to_vec(&json!({
                "index":digest(&base),"packs":{},"bundles":bundles,"gate_labels":labels,
                "gate":{"1000301":[[1603000102,1800000]],"1008354":[[1694046901,1800001]],"19180064":[[94009601,1800002],{"team":2,"variant":3,"script":1800004,"title":"Second team 3"}],
                    "19180065":[[94009602,1800003],{"team":6,"variant":0,"script":1800005,"title":"Last team"}]}
            }))?,
        )?;
        c.business.story_assets = Some(overlay);
        return exercise_reader(&c, &who).await;
    }
    let mut additions = json!({});
    let mut input = source().parent().unwrap().join("demo-native");
    if media {
        let mut ir: Value = serde_json::from_slice(&fs::read(input.join("story.json"))?)?;
        input = root.join("media");
        fs::create_dir_all(input.join("assets"))?;
        ir["scenes"][0]["timeline"] = json!([
            {"op":"back","file":"day.png","id":910001,"at":0},
            {"op":"sound","file":"wind.wav","kind":"bgm","cue":"BGM_EVENT_998","at":0}
        ]);
        fs::write(input.join("story.json"), serde_json::to_vec(&ir)?)?;
        for (name, file, alias, hash, data) in [
            (
                "Back/back910001",
                "day.png",
                "Back_back910001.unity3d",
                format!("{}.bin", "a".repeat(40)),
                "neutral4",
            ),
            (
                "Audio/Bgm/BGM_EVENT_998.cpk.bytes",
                "wind.wav",
                "Audio_Bgm_BGM_EVENT_998.cpk.bytes",
                "b".repeat(32),
                "CPK demo",
            ),
        ] {
            fs::write(input.join("assets").join(file), data)?;
            fs::write(overlay.join(alias), data)?;
            additions[name] = json!(hash);
            bundles[name] = json!(digest(data.as_bytes()));
            routes.push((alias.to_owned(), hash, data.to_owned()));
        }
    } else {
        let mut ir: Value = serde_json::from_slice(&fs::read(input.join("story.json"))?)?;
        input = root.join("resident");
        fs::create_dir(&input)?;
        ir["scenes"][0]["timeline"] = json!([
            {"op":"native_bgm","cue":"Track_A","at":0},
            {"op":"native_se","cue":"Pulse","at":0},
            {"op":"stop_native_se","cue":"Pulse","at":1},
            {"op":"stop_native_bgm","cue":"Track_A","at":1}
        ]);
        fs::write(input.join("story.json"), serde_json::to_vec(&ir)?)?;
    }
    let dir = story_dlc::compile(&input, &root.join("dlc"))?;
    let text = fs::read_to_string(dir.join("avg/0190010010.txt"))?;
    assert!(
        text.contains("[r]")
            && text.contains("？1,1：A.")
            && text.contains("？2,2：B.")
            && text.ends_with("[end]\n")
    );
    c.business.story_mounts.push(dir.clone());
    let lib = story_dlc::mount(&c)?.unwrap();
    if !media {
        assert!(lib.native_media()?.is_empty());
        assert!(text.contains("[bgm Track_A 0.1]") && text.contains("[se Pulse]"));
        assert!(text.contains("[seStop Pulse 0.1]") && text.contains("[bgmStop Track_A 0.1]"));
    }
    let packs = lib.native_packs();
    let visible = || -> Result<Vec<i64>> {
        Ok(lib
            .quest_rows(1, 1)?
            .iter()
            .filter(|r| r["clearNum"] == 1)
            .filter_map(|r| r["questId"].as_i64())
            .filter(|v| *v >= 1810000021)
            .collect())
    };
    assert_eq!(visible()?, [1810000021]);
    lib.scenario(1, 1810000011, "A", Some(&[1]))?;
    assert_eq!(visible()?, [1810000022]);
    lib.scenario(1, 1810000015, "back", Some(&[]))?;
    assert_eq!(visible()?, [1810000021]);
    lib.scenario(1, 1810000011, "B", Some(&[2]))?;
    assert_eq!(visible()?, [1810000023]);
    fs::write(
        overlay.join("overlay.json"),
        serde_json::to_vec(
            &json!({"packs":packs,"index":digest(&base),"bundles":bundles,"additions":additions}),
        )?,
    )?;
    c.business.story_assets = Some(overlay.clone());
    let app = crate::router(&c)?;
    let wire = master(&app).await?;
    assert!(
        rows(&wire, "mstQuest")?
            .iter()
            .any(|r| r["scriptQuestId"] == 1900100)
    );
    let index = request(&app, "/AssetStorage.txt", "", Value::Null, 200).await?;
    let actual = lsg_crypto_codec::decode_index(&index)?;
    for (alias, file, data) in &routes {
        assert!(actual.contains(&format!("1,SYSTEM,8,{},", crc32fast::hash(data.as_bytes()))));
        for n in [alias, file] {
            let route = format!("/AssetStorages/Android/{n}");
            assert_eq!(
                request(&app, &route, "", Value::Null, 200).await?,
                data.as_bytes()
            );
        }
    }
    drop(app);
    if media {
        fs::write(overlay.join(&routes[3].0), "changed")?;
        assert!(crate::router(&c).is_err());
        fs::write(overlay.join(&routes[3].0), &routes[3].2)?;
    }
    fs::write(overlay.join(&routes[0].0), "changed")?;
    assert!(crate::router(&c).is_err());
    let path = dir.join("dlc.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path)?)?;
    manifest["enabled"] = json!(false);
    fs::write(path, serde_json::to_vec(&manifest)?)?;
    let app = crate::router(&c)?;
    assert_eq!(
        request(&app, "/AssetStorage.txt", "", Value::Null, 200).await?,
        base
    );
    let route = format!("/AssetStorages/Android/{}", routes[0].0);
    assert_eq!(request(&app, &route, "", Value::Null, 200).await?, b"base");
    assert!(
        !rows(&master(&app).await?, "mstWar")?
            .iter()
            .any(|r| r["id"] == 1810000000)
    );
    Ok(())
}

#[tokio::test]
async fn signed_dlc_outcomes_without_account_rewards() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let (mut c, who) = registered(root).await?;
    c.business
        .story_mounts
        .push(story_dlc::compile(source(), &root.join("dlc"))?);
    c.business
        .story_accounts
        .insert("1".into(), digest(A.as_bytes()));
    let mut gateway = Gateway::load(&c)?;
    let lib = gateway.pack.as_ref().unwrap().dlc.clone().unwrap();
    gateway.slots[0].tables["userEquip"] = json!([{"id":55}]);
    let before = current(&c)?;
    let app = shared_router(Arc::new(Mutex::new(gateway)))?;
    lib.scenario(1, 1800000011, "pick", Some(&[2]))?;
    for status in [3, 2, 1] {
        let id = 803000000001000_i64 + status;
        let battle = json!({"id":id,"questId":1800000013,"questPhase":1,"battleInfo":{"userEquipId":55,"myDeck":{"svts":[]},"enemyDeck":[]}});
        lib.start_battle(1, 1800000013, &id.to_string(), || {
            Ok(serde_json::from_str(&json!({"battle":battle}).to_string())?)
        })?;
        let data = fixture_result(&battle, status)?;
        let req = super::super::request(&who, "/battle/result", data, &id.to_string(), false)?;
        let success = call(&app, req).await?;
        assert_eq!(success["battleResult"], status);
        let state = act(&app, A, json!({"action":"view"}), 200).await?;
        assert_eq!(
            state["run"]["scene"],
            if status == 1 { "dawn" } else { "reef" }
        );
        assert_eq!(
            state["endings"].as_array().unwrap().len(),
            usize::from(status == 1)
        );
        assert_eq!(before, current(&c)?);
    }
    Ok(())
}

// Seed only the disposable catalogue and WAL pair. Check both the client-visible
// projection and persisted ledgers across a cold gateway restart.
async fn exercise_reader(c: &Config, who: &Identity) -> Result<()> {
    let pack = c.business.runtime_pack.as_ref().context("pack")?;
    let db = Connection::open(pack.join("runtime_master.sqlite"))?;
    for (table, extra) in [
        (
            "mstWar",
            json!([{"id":9999},{"id":999900,"parentWarId":9999},{"id":19000000,"parentWarId":9999},
            {"id":1000301,"name":"Russia","parentWarId":999900,"bannerId":301},
            {"id":1008354,"name":"Interlude","parentWarId":999900,"bannerId":8354},
            {"id":19180064,"name":"Race","parentWarId":19002017,"bannerId":19180064},
             {"id":19180065,"name":"Escape","parentWarId":19002017,"bannerId":19180065}]),
        ),
        (
            "mstQuest",
            json!([{"id":1603000102,"name":"Main"},{"id":1694046901,"name":"Snow"},{"id":94009601,"name":"Start"},{"id":94009602,"name":"Finish"}]),
        ),
    ] {
        let raw: Vec<u8> = db.query_row(
            "SELECT data FROM canonical WHERE name=? AND part=0",
            [table],
            |r| r.get(0),
        )?;
        let mut records: Vec<Value> = rmp_serde::from_slice(&raw)?;
        records.extend(extra.as_array().unwrap().iter().cloned());
        db.execute(
            "UPDATE canonical SET data=? WHERE name=? AND part=0",
            rusqlite::params![rmp_serde::to_vec_named(&records)?, table],
        )?;
    }
    drop(db);
    let hot = c.runtime.saves.join("account-000000001.sqlite");
    let cold = c.runtime.audit.join("account-000000001.sqlite");
    let (mut db, mut audit) = lsg_store::open_pair(&hot, &cold)?;
    let mut stage = tutorial_completion::stage(&db)?;
    stage["parallel_story_replay"] = json!({"version":"offline-main-story-parallel-replay-v1",
        "account":1,"chapters":{"100":{"round":1,"rounds":{"1":{"phases":{"1000001":1},"rewards":{"1000001/1":{"at":10}}}}}}});
    let changes = json!({"userQuest":[{"userId":1,"questId":1000101,"questPhase":1,"clearNum":1},
        {"userId":1,"questId":94009601,"questPhase":1,"clearNum":1}],
        "userQuestRoute":[{"userId":1,"questId":1000101,"route":1}]});
    let rev = revision(&db)?;
    lsg_store::commit_operation(
        &mut db,
        rev,
        changes.as_object().unwrap(),
        &BTreeMap::from([(tutorial_completion::STAGE.into(), stage.to_string())]),
        &BTreeMap::from([
            ("history:cycle:7".into(), 3),
            ("history:a2:7".into(), 1),
            ("history:a2:8".into(), 0),
        ]),
        &json!({"fixture":"legacy"}),
    )?;
    lsg_store::flush_audit(&mut db, &mut audit)?;
    drop((db, audit));
    let snapshot = || -> Result<_> {
        let db = lsg_store::readonly(&hot)?;
        for (id, expected) in [(7, 1), (8, 0)] {
            let value: i64 = db.query_row(
                "SELECT v FROM counters WHERE k=?",
                [format!("history:a2:{id}")],
                |r| r.get(0),
            )?;
            assert_eq!(value, expected);
        }
        let cycle: i64 = db.query_row(
            "SELECT v FROM counters WHERE k='history:cycle:7'",
            [],
            |r| r.get(0),
        )?;
        Ok((
            revision(&db)?,
            lsg_store::state(&db)?,
            tutorial_completion::stage(&db)?,
            cycle,
        ))
    };
    let before = snapshot()?;
    assert_eq!(before.3, 3);
    for pass in 0..2 {
        let app = crate::router(c)?;
        let wire = master(&app).await?;
        let wars = rows(&wire, "mstWar")?;
        assert!(
            wars.iter()
                .any(|w| w["id"] == 17500000 && w["parentWarId"] == 0)
        );
        assert!(!wars.iter().any(|w| w["id"] == 17500005));
        for id in [999900, 19000000, 17500003, 17500004] {
            assert!(
                wars.iter()
                    .any(|w| w["id"] == id && w["parentWarId"] == 17500000)
            );
        }
        for (script, title) in [(1800004, "Second team 3"), (1800005, "Last team")] {
            assert!(
                rows(&wire, "mstQuest")?
                    .iter()
                    .any(|r| r["scriptQuestId"] == script && r["name"] == title)
            );
        }
        for (i, sid) in [1800000, 1800001, 1800002, 1800003, 1800004, 1800005]
            .into_iter()
            .enumerate()
        {
            let q = 1750000000 + i as i64;
            assert!(rows(&wire, "mstQuest")?.iter().any(|r| r["id"] == q
                && r["scriptQuestId"] == sid
                && r["flag"] == 2
                && r["giftId"] == 0
                && r["actConsume"] == 0));
            for table in ["mstQuestRelease", "mstStage"] {
                assert!(!rows(&wire, table)?.iter().any(|r| r["questId"] == q));
            }
            for path in ["/battle/setupScenario", "/battle/scenario"] {
                let mut fields = json!({"questId":q,"questPhase":1});
                if path == "/battle/scenario" {
                    fields["routeSelect"] = json!([1]);
                }
                let key = format!("read-{i}-{pass}-{path}");
                let packet = {
                    let mut req = super::super::request(who, path, fields, &key, false)?;
                    req.headers_mut().insert("host", "localhost".parse()?);
                    exchange(&app, req).await?
                };
                if path == "/battle/scenario" {
                    assert_eq!(packet["response"][0]["success"]["rewardInfos"], json!([]));
                }
                for zone in ["updated", "replaced", "deleted"] {
                    for table in [
                        "userQuest",
                        "userQuestRoute",
                        "userItem",
                        "userGame",
                        "userSvt",
                        "userEvent",
                    ] {
                        assert!(packet["cache"][zone].get(table).is_none());
                    }
                }
            }
        }
        drop(app);
        assert_eq!(snapshot()?, before);
    }
    Ok(())
}
