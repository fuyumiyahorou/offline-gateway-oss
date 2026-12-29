//! Synthetic draws and claims with deliberately overlapping ID domains.
use super::*;
use economy_rules::Economy;
const AT: i64 = 100_000;

fn fields(v: Value) -> Fields {
    serde_json::from_value(v).unwrap()
}

fn master() -> Value {
    let mut m = json!({"mstConstant":[]});
    for key in [
        "USER_ACT",
        "USER_COST",
        "USER_FREE_STONE",
        "FRIEND_NUM",
        "MAX_USER_SVT",
        "MAX_USER_SVT_EQUIP",
        "MAX_USER_COMMAND_CODE",
        "MAX_USER_SVT_STORAGE",
        "MAX_USER_SVT_EQUIP_STORAGE",
        "USER_FRIEND_POINT",
        "SAME_CLASS_MULI_EXP",
        "STATUS_UP_ADJUST_HP",
        "STATUS_UP_ADJUST_ATK",
        "LARGE_SUCCESS_RATE",
        "SUPER_SUCCESS_RATE",
    ] {
        let n = match key {
            "LARGE_SUCCESS_RATE" | "SUPER_SUCCESS_RATE" => 0,
            "STATUS_UP_ADJUST_HP" | "STATUS_UP_ADJUST_ATK" => 1,
            "SAME_CLASS_MULI_EXP" => 1000,
            _ => 10_000,
        };
        m["mstConstant"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":key,"value":n}));
    }
    for name in [
        "mstSvt",
        "mstSvtLimit",
        "mstCombineQp",
        "mstCombineQpSvtEquip",
        "mstSvtCoin",
    ] {
        m[name] = json!([]);
    }
    for id in 1..=20 {
        let rank = (id - 1) % 5 + 1;
        let kind = match id {
            1..=5 => 1,
            6..=10 => 6,
            11..=15 => 3,
            _ => 7,
        };
        m["mstSvt"].as_array_mut().unwrap().push(json!({"id":id,"type":kind,"cost":1,"classId":1,"flag":0,"expType":1,"limitMax":1,"combineLimitId":1,"combineSkillId":1,"combineMaterialId":kind,"sellQp":1,"sellMana":0,"sellRarePri":0}));
        m["mstSvtCoin"]
            .as_array_mut()
            .unwrap()
            .push(json!({"svtId":id,"summonNum":1}));
        for count in 0..=1 {
            m["mstSvtLimit"].as_array_mut().unwrap().push(json!({"svtId":id,"limitCount":count,"rarity":rank,"lvMax":2+count,"hpBase":1,"hpMax":1,"atkBase":1,"atkMax":1,"strParam":"{}"}));
        }
        for table in ["mstCombineQp", "mstCombineQpSvtEquip"] {
            m[table]
                .as_array_mut()
                .unwrap()
                .push(json!({"rarity":id,"lv":1,"qp":1}));
        }
    }
    m["mstSvtRarity"] = json!([{"rarity":1,"hpAdjustMax":1,"hpAdjustSecondMax":10,"hpAdjustThirdMax":20,"atkAdjustMax":1,"atkAdjustSecondMax":10,"atkAdjustThirdMax":20}]);
    m["mstClass"] = json!([{"id":1,"groupType":3}]);
    m["mstSvtExp"] = json!([{"type":1,"lv":1,"curve":0,"exp":10},{"type":1,"lv":2,"curve":500,"exp":20},{"type":1,"lv":3,"curve":1000,"exp":30}]);
    m["mstCombineMaterial"] = json!([{"id":1,"lv":1,"value":10},{"id":3,"lv":1,"value":10},{"id":6,"lv":1,"value":10},{"id":7,"lv":1,"value":0}]);
    m["mstCombine"] = json!([{"id":6,"type":2}]);
    m["mstItem"] = json!([{"id":1,"type":1}]);
    m["mstCommandCode"] = json!([{"id":1,"sellQp":1,"sellMana":0,"sellRarePri":0}]);
    m["mstSvtCommandCodeUnlock"] =
        json!([{"svtId":1,"cardIdx":1,"qp":1,"itemIds":[],"itemNums":[]}]);
    m["mstCombineLimit"] = json!([{"id":1,"svtLimit":0,"qp":1,"itemIds":[],"itemNums":[]}]);
    m["mstCombineLimitGift"] = json!([{"svtId":1,"limitCount":1,"giftId":1}]);
    m["mstGift"] = json!([{"id":1,"type":2,"objectId":1,"num":1}]);
    m["mstSvtSkill"] = json!([{"svtId":1,"num":1,"skillId":1,"priority":1}]);
    m["mstSkillLv"] = json!([{"skillId":1,"lv":2}]);
    m["mstCombineSkill"] = json!([{"id":1,"skillLv":1,"qp":1,"itemIds":[],"itemNums":[]}]);
    m["mstSvtTreasureDevice"] = json!([{"svtId":1,"num":1,"treasureDeviceId":1,"priority":1}]);
    m["mstTreasureDevice"] = json!([{"id":1,"maxLv":5}]);
    m["mstTreasureDeviceLv"] =
        json!([{"treaureDeviceId":1,"lv":1,"qp":1},{"treaureDeviceId":1,"lv":2,"qp":1}]);
    m
}

#[test]
fn friend_auto_sale_tracks_new_instances_and_only_enabled_ranks() -> Result<()> {
    let m = master();
    let mut t = account::blank(&m, 1, "000000001", AT)?;
    let mut c = BTreeMap::new();
    let entries:Vec<_>=(1..=21).map(|i|json!({"gift_id":i,"category":if i==21{"code"}else{"unit"},"object_id":if i==21{1}else{i},"weight":1})).collect();
    let catalog: summon_rules::Catalog = serde_json::from_value(
        json!({"format":"","master_sha256":"","definition_sha256":"","chapter_policy_sha256":"","b_entries":[],"chapter_pools":{},"event_pools":{},"pools":[],"friend_profiles":[{"active_svt4_ids":[100300],"entries":entries}]}),
    )?;
    let req = fields(
        json!({"num":21,"shopIdIndex":4,"gachaId":1,"gachaSubId":0,"ticketItemId":0,"storyAdjustIds":[],"selectBonusList":[]}),
    );
    for enabled in [false, true] {
        if enabled {
            account::edit(
                &m,
                &mut t,
                "/userStatus/flagSet",
                &fields(json!({"onFlagNumbers":[0,1,2,3,4,5,6,7,8]})),
                AT,
            )?;
        }
        let mut tickets = 0..21;
        let result = friend_gacha::draw(&m, &catalog, &mut t, &mut c, &req, AT, &mut |_| {
            tickets.next().context("roll")
        })?;
        for (i, r) in rows(&result, "gachaInfos")?.iter().enumerate() {
            let sold = enabled && matches!(i,5..=7|10..=12|15..=17);
            assert_eq!(r["sellQp"], i64::from(sold));
            assert_eq!(
                r["userSvtId"] == 0,
                sold,
                "only retained instances have a live id"
            );
        }
    }
    assert_eq!(rows(&t, "userSvt")?.len(), 31);
    assert_eq!(rows(&t, "userCommandCode")?.len(), 2);
    assert_eq!(t["userGame"][0]["qp"], 9);
    account::edit(
        &m,
        &mut t,
        "/userStatus/flagSet",
        &fields(json!({"offFlagNumbers":[0,1,2,3,4,5,6,7,8]})),
        AT,
    )?;
    assert_eq!(t["userGame"][0]["flag"], 0);
    Ok(())
}
fn acquire(m: &Value) -> Result<Value> {
    let mut t = account::blank(m, 1, "000000001", AT)?;
    let mut counters = BTreeMap::new();
    let entries:Vec<_>=(1..=21).map(|i|json!({"gift_id":i,"category":if i==21{"code"}else{"unit"},"object_id":if i==21{1}else{i},"weight":1})).collect();
    let catalogue: summon_rules::Catalog = serde_json::from_value(json!({
        "format":"","master_sha256":"","definition_sha256":"","chapter_policy_sha256":"",
        "b_entries":[],"chapter_pools":{},"event_pools":{},"pools":[],
        "friend_profiles":[{"active_svt4_ids":[100300],"entries":entries}]
    }))?;
    let req = fields(
        json!({"num":21,"shopIdIndex":4,"gachaId":1,"gachaSubId":0,"ticketItemId":0,"storyAdjustIds":[],"selectBonusList":[]}),
    );
    let mut tickets = 0_u64..21;
    let drawn = friend_gacha::draw(m, &catalogue, &mut t, &mut counters, &req, AT, &mut |_| {
        tickets.next().context("draw count")
    })?;
    assert_eq!(rows(&drawn, "gachaInfos")?.len(), 21);
    assert_eq!(t["userCommandCodeCollection"][0]["getNum"], 1);
    assert_eq!(t["userCommandCodeCollection"][0]["status"], 2);
    // A completed draw-count mission awards a second copy of each type.
    let gifts: Vec<_> = (1..=21)
        .map(|i| json!({"type":if i==21 {11}else{1},"objectId":if i==21{1}else{i},"num":1}))
        .collect();
    let policy:mission::Policy=serde_json::from_str(&json!({
        "missions":{"1":{"giftId":1}},
        "conditions":{"1":[{"missionProgressType":4,"condType":22,"targetIds":[1],"targetNum":21}]},
        "details":{"1":{"missionCondType":21,"targetIds":[1]}},
        "svts":{},"quests":[],"gachas":[1],"rarity":{},"gifts":{"1":gifts},"daily":[],"excluded":[]
    }).to_string())?;
    let claim = policy.receive(m, &mut t, &mut counters, AT, &[1], false)?;
    assert_eq!(claim["missionIds"], json!([1]));
    assert_eq!(rows(&t, "userSvt")?.len(), 40);
    assert!(
        policy
            .receive(m, &mut t, &mut counters, AT, &[1], false)
            .is_err()
    );
    let ids: Vec<_> = (1..=10).collect();
    t["userPresentBox"] = json!(
        ids.iter()
            .map(|&i| json!({"presentId":i,"receiveUserId":1,"giftType":1,"objectId":i,"num":1}))
            .collect::<Vec<_>>()
    );
    present::receive(
        m,
        &mut t,
        &fields(json!({"presentIds":ids,"itemSelectIdx":-1,"itemSelectNum":0})),
        &mut counters,
        AT,
    )?;
    assert!(rows(&t, "userPresentBox")?.is_empty());
    assert_eq!(rows(&t, "userSvt")?.len(), 50);
    assert_eq!(t["userCommandCodeCollection"][0]["getNum"], 2);
    assert_eq!(rows(&t, "userSvtCollection")?.len(), 10);
    for row in rows(&t, "userSvtCollection")? {
        assert_eq!(row["status"], 2);
        assert_eq!(row["getNum"], 3);
        assert_eq!(row["totalGetNum"], 3);
    }
    assert_eq!(rows(&t, "userCommandCode")?.len(), 2);
    assert!(rows(&t, "userQuest")?.is_empty());
    t["userGame"][0]["qp"] = json!(1000);
    Ok(t)
}

// The real draw allocators reserve high ranges. Compact only the isolated
// fixture after delivery, before any references are assigned.
fn fixture(m: &Value, source: &Value, offset: i64) -> Result<Value> {
    let mut t = source.clone();
    let id = |i: i64| (i - 1 + offset) % 50 + 1;
    for (i, row) in rows_mut(&mut t, "userSvt")?.iter_mut().enumerate() {
        assert_eq!(row["svtId"], i % 20 + 1);
        row["id"] = json!(id(i as i64 + 1));
    }
    for (i, row) in rows_mut(&mut t, "userCommandCode")?.iter_mut().enumerate() {
        row["id"] = json!(i + 1);
    }
    let party = |a: i64, e: i64| {
        let members:Vec<_>=(1..=6).map(|n|json!({"id":n,"initPos":n,"userSvtId":if n==1{id(a)}else{0},"userSvtEquipIds":[if n==1{id(e)}else{0}],"isFollowerSvt":n==2,"npcFollowerSvtId":0,"svtId":0,"svtEquipIds":[0],"equipTarget2SkillChange":0})).collect();
        json!({"userEquipId":1,"svts":members,"waveSvts":[]})
    };
    t["userEquip"] = json!([{"id":1,"userId":1,"equipId":1}]);
    t["userDeck"] =
        json!([{"id":1,"userId":1,"deckNo":1,"name":"A","cost":0,"deckInfo":party(21,26)}]);
    account::validate_deck(m, &t, &t["userDeck"][0])?;
    let mut carrier = t["userDeck"][0].clone();
    carrier["deckInfo"] = party(23, 28);
    account::validate_event_carrier(m, &t, &carrier, false, false)?;
    let slots:Vec<_>=(1..=30).map(|i|json!({"id":i,"initPos":(i-1)%3+1,"userSvtId":if i==1{id(22)}else{0},"userSvtEquipIds":[if i==1{id(27)}else{0}],"npcFollowerSvtId":0,"isFollowerSvt":false})).collect();
    let waves: Vec<_> = (0..10)
        .map(|i| json!({"wave":i+1,"uniqueIds":[3*i+1,3*i+2,3*i+3]}))
        .collect();
    let wave = json!({"svts":slots,"waveSvts":waves});
    event_party::wave_layout(&wave, false)?;
    t["userEventDeck"] = json!([{"deckNo":2,"eventId":1,"deckInfo":wave},{"deckNo":3,"eventId":2,"deckInfo":carrier["deckInfo"]}]);
    let leader = |i: i64, j: i64| json!({"userId":1,"userSvtId":id(i),"svtId":(i-1)%20+1,"commandCode":[],"equipTarget1":{"userId":1,"userSvtId":id(j),"svtId":(j-1)%20+1}});
    t["userSvtLeader"] = json!([leader(24, 29)]);
    t["userSvtGrand"] = json!([leader(25, 30)]);
    t["userRecommendSupport"] = json!([{"idx":1,"userSvtLeaderInfo":leader(42,47)}]);
    t["userSvt"][42]["status"] = json!(1);
    t["userSvt"][47]["status"] = json!(1);
    Ok(t)
}
fn sell(m: &Value, t: &mut Value, id: i64) -> Result<Value> {
    inventory::sell(
        m,
        t,
        &fields(json!({"sellData":[{"id":id,"num":1}],"sellCommandCode":[]})),
        AT,
    )
}
#[test]
fn bulk_sale_uses_inventory_bounds_and_preserves_protections() -> Result<()> {
    let m = master();
    let mut t = acquire(&m)?;
    let card = |id| json!({"userId":1,"id":id,"svtId":1,"status":0,"treasureDeviceLv1":1});
    t["userSvt"] = Value::Array((1..=756).map(card).collect());
    t["userCommandCode"] = Value::Array(
        (1..=100)
            .map(|id| json!({"userId":1,"id":id,"commandCodeId":1}))
            .collect(),
    );
    let batch = |n| Value::Array((1..=n).map(|id| json!({"id":id,"num":1})).collect());
    let submit = |t: &mut Value, cards: Value, codes: Value| {
        inventory::sell(
            &m,
            t,
            &fields(json!({"sellData":cards,"sellCommandCode":codes})),
            AT,
        )
    };
    for n in [99, 100, 755] {
        let mut copy = t.clone();
        submit(&mut copy, batch(n), json!([]))?;
        assert_eq!(rows(&copy, "userSvt")?.len(), 756 - n);
        assert_eq!(copy["userGame"][0]["qp"], 1000 + n);
        assert_eq!(rows(&copy, "userCommandCode")?.len(), 100);
    }
    let mut duplicate = batch(755);
    duplicate[754]["id"] = json!(1);
    let before = t.clone();
    assert!(submit(&mut t, duplicate, json!([])).is_err());
    assert!(submit(&mut t, batch(757), json!([])).is_err());
    assert!(submit(&mut t, json!([]), batch(101)).is_err());
    assert_eq!(t, before);
    t["userSvt"][754]["status"] = json!(1);
    let locked = t.clone();
    assert!(submit(&mut t, batch(755), batch(100)).is_err());
    assert_eq!(t, locked);
    submit(&mut t, json!([]), batch(100))?;
    assert!(rows(&t, "userCommandCode")?.is_empty());
    assert_eq!(t["userSvt"], locked["userSvt"]);
    assert_eq!(t["userGame"][0]["qp"], 1100);
    Ok(())
}

fn move_card(m: &Value, t: &mut Value, id: i64, out: bool) -> Result<Value> {
    inventory::transfer(
        m,
        t,
        if out {
            "/storage/takeout"
        } else {
            "/storage/takein"
        },
        &fields(json!({"userSvtIds":[id]})),
    )
}
fn lock(m: &Value, t: &mut Value, id: i64, storage: bool, enable: bool) -> Result<()> {
    let name = if enable {
        "lockUserSvtIds"
    } else {
        "unlockUserSvtIds"
    };
    full_routes::lock(
        m,
        t,
        "/card/lockSync",
        &fields(json!({name:[id],"isStorage":storage})),
        AT,
    )?;
    let table = if storage { "userSvtStorage" } else { "userSvt" };
    assert_eq!(
        rows(t, table)?.iter().find(|r| r["id"] == id).unwrap()["status"],
        i64::from(enable)
    );
    Ok(())
}
fn feed(m: &Value, t: &mut Value, index: usize) -> Result<Value> {
    let card = &t["userSvt"][index];
    let sid = card["svtId"].as_i64().unwrap();
    let id = card["id"].clone();
    if (6..=10).contains(&sid) {
        let req = fields(
            json!({"baseUserSvtId":t["userSvt"][if index==45 {5} else {45}]["id"],"materialUserSvtIds":[id]}),
        );
        craft::combine(m, t, &req, Economy::Canonical, AT, 999)
    } else {
        if sid >= 19 {
            let base = &mut t["userSvt"][40];
            for k in ["adjustHp", "adjustAtk"] {
                base[k] = json!(1);
            }
            for k in ["hp", "atk"] {
                base[k] = json!(2);
            }
        }
        let req = fields(
            json!({"baseUserSvtId":t["userSvt"][if index==40 {0} else {40}]["id"],"materialUserSvtIds":[id],"useQp":1,"getExp":if sid>=16{0}else{10}}),
        );
        training::combine(m, t, &req, Economy::Canonical, AT, 999)
    }
}
fn has(t: &Value, id: i64) -> bool {
    training::list(t, "userSvt").any(|r| r["id"] == id)
}

#[test]
fn sale_vacates_party_actor_but_keeps_equipment_and_guest() -> Result<()> {
    let m = master();
    let mut t = fixture(&m, &acquire(&m)?, 0)?;
    t["userDeck"][0]["deckInfo"]["svts"][1]["userSvtId"] = json!(21);
    let before = t.clone();
    let f = fields(json!({"sellData":[{"id":21,"num":1},{"id":24,"num":1}],"sellCommandCode":[]}));
    assert!(inventory::sell(&m, &mut t, &f, AT).is_err());
    assert_eq!(t, before);
    sell(&m, &mut t, 21)?;
    let slots = &t["userDeck"][0]["deckInfo"]["svts"];
    assert_eq!(slots[0]["userSvtId"], 0);
    assert_eq!(slots[0]["userSvtEquipIds"], json!([0]));
    assert_eq!(slots[1]["userSvtId"], 21);
    assert!(has(&t, 26));
    Ok(())
}
#[test]
fn sale_detaches_only_selected_party_equipment_after_validation() -> Result<()> {
    let m = master();
    let mut t = fixture(&m, &acquire(&m)?, 0)?;
    let first = &mut t["userDeck"][0]["deckInfo"]["svts"][0];
    first["svtEquipIds"] = json!([6]);
    t["userDeck"][0]["deckInfo"]["svts"][1]["userSvtEquipIds"] = json!([26]);
    let before = t.clone();
    for blocked in [24, 29, 30, 43] {
        let req = fields(
            json!({"sellData":[{"id":26,"num":1},{"id":blocked,"num":1}],"sellCommandCode":[]}),
        );
        assert!(inventory::sell(&m, &mut t, &req, AT).is_err());
        assert_eq!(t, before);
    }
    sell(&m, &mut t, 26)?;
    let slots = &t["userDeck"][0]["deckInfo"]["svts"];
    assert_eq!(slots[0]["userSvtEquipIds"], json!([0]));
    assert_eq!(slots[0]["svtEquipIds"], json!([0]));
    assert_eq!(slots[0]["userSvtId"], 21);
    assert_eq!(slots[1]["userSvtEquipIds"], json!([26]));
    assert_eq!(t["userEventDeck"], before["userEventDeck"]);
    assert!(!has(&t, 26));
    assert!(has(&t, 6));
    sell(&m, &mut t, 27)?;
    assert_eq!(
        t["userEventDeck"][0]["deckInfo"]["svts"][0]["userSvtEquipIds"],
        json!([0])
    );
    assert_eq!(
        t["userEventDeck"][0]["deckInfo"]["waveSvts"],
        before["userEventDeck"][0]["deckInfo"]["waveSvts"]
    );
    Ok(())
}

#[test]
fn every_small_number_can_be_free_assigned_or_locked() -> Result<()> {
    let m = master();
    let source = acquire(&m)?;
    let mut covered = BTreeSet::new();
    for offset in 0..50 {
        let t = fixture(&m, &source, offset)?;
        let ids: BTreeSet<_> = rows(&t, "userSvt")?
            .iter()
            .map(|r| r["id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, (1..=50).collect());
        for index in 0..50 {
            let id = t["userSvt"][index]["id"].as_i64().unwrap();
            let blocked = matches!(index, 20..=29 | 41 | 42 | 46 | 47);
            assert_eq!(
                inventory::unassigned(&t, id).is_err(),
                matches!(index, 20..=29 | 41 | 46)
            );
            let mut sold = t.clone();
            let sale = sell(&m, &mut sold, id);
            let sale_blocked = blocked && !matches!(index, 20..=22 | 25..=27);
            assert_eq!(sale.is_err(), sale_blocked, "sale {index} {id}: {sale:?}");
            assert_eq!(has(&sold, id), sale_blocked);
            let mut moved = t.clone();
            let transfer = move_card(&m, &mut moved, id, false);
            assert_eq!(
                transfer.is_err(),
                blocked && !matches!(index, 42 | 47),
                "transfer {index} {id}: {transfer:?}"
            );
            if !blocked {
                covered.insert(id);
                assert!(!has(&moved, id));
                lock(&m, &mut moved, id, true, true)?;

                move_card(&m, &mut moved, id, true)?;
                assert!(has(&moved, id));

                assert!(sell(&m, &mut moved, id).is_err());
                lock(&m, &mut moved, id, false, false)?;
            }
            let mut fed = t.clone();
            let result = feed(&m, &mut fed, index);
            assert_eq!(
                result.is_err(),
                blocked,
                "material {index} {id}: {result:?}"
            );
            assert_eq!(has(&fed, id), blocked);
            if !blocked {
                assert_eq!(fed["userGame"][0]["qp"], 999);
            }
        }
    }
    assert_eq!(covered, (1..=50).collect());
    Ok(())
}

#[test]
fn growth_and_command_codes_use_their_own_identifiers() -> Result<()> {
    let m = master();
    let source = acquire(&m)?;
    for offset in 0..50 {
        let id = |i: i64| (i - 1 + offset) % 50 + 1;
        let mut t = fixture(&m, &source, offset)?;
        t["userCommandCode"][0]["id"] = json!(id(1));
        t["userCommandCode"][1]["id"] = json!(id(2));
        for path in ["/commandCode/unlock", "/commandCode/attach"] {
            commands::code(
                &m,
                &mut t,
                path,
                &fields(
                    json!({"svtId":1,"idx":1,"userCommandCodeId":id(1),"attachedUserCommandCodeId":0}),
                ),
                AT,
            )?;
        }
        let code_sale = fields(json!({"sellData":[],"sellCommandCode":[{"id":id(1),"num":1}]}));
        assert!(inventory::sell(&m, &mut t.clone(), &code_sale, AT).is_err());
        sell(&m, &mut t.clone(), id(1))?;
        let mut upgraded = t.clone();
        let np = |material: i64| {
            fields(
                json!({"baseUserSvtId":id(41),"materialUserSvtIds":[material],"treasureDeviceId":1,"num":1}),
            )
        };
        assert!(treasure::combine(&m, &mut upgraded, &np(id(21)), AT).is_err());
        treasure::combine(&m, &mut upgraded, &np(id(1)), AT)?;
        assert!(!has(&upgraded, id(1)));
        assert_eq!(
            training::list(&upgraded, "userSvt")
                .find(|r| r["id"] == id(41))
                .unwrap()["treasureDeviceLv1"],
            2
        );
        assert_eq!(
            upgraded["userSvtCommandCode"][0]["userCommandCodeIds"][1],
            id(1)
        );
        commands::code(
            &m,
            &mut t,
            "/commandCode/detach",
            &fields(json!({"svtId":1,"idx":1})),
            AT,
        )?;
        inventory::sell(&m, &mut t, &code_sale, AT)?;
        assert!(has(&t, id(1)));
        assert_eq!(t["userCommandCode"][0]["id"], id(2));
        progression::skill(
            &m,
            &mut t,
            &fields(json!({"baseUserSvtId":id(41),"skillId":1,"num":1})),
            AT,
        )?;
        assert_eq!(t["userSvt"][40]["skillLv1"], 2);
        assert_eq!(t["userSvt"][0]["skillLv1"], 1);
        feed(&m, &mut t, 10)?;
        progression::ascend(&m, &mut t, &fields(json!({"baseUserSvtId":id(41)})), AT)?;
        let base = training::list(&t, "userSvt")
            .find(|r| r["id"] == id(41))
            .unwrap();
        assert_eq!(base["limitCount"], 1);
        assert_eq!(t["userSvt"][0]["limitCount"], 0);
    }
    Ok(())
}

#[test]
fn references_are_scoped_and_rejected_batches_do_not_consume_cards() -> Result<()> {
    let m = master();
    let mut t = fixture(&m, &acquire(&m)?, 0)?;
    let guest = &mut t["userDeck"][0]["deckInfo"]["svts"][1];
    guest["userSvtId"] = json!(1);
    guest["userSvtEquipIds"] = json!([6]);
    inventory::unassigned(&t, 1)?;
    inventory::unassigned(&t, 6)?;
    t["userSvt"][40]["equipTargetId2"] = json!(6);
    t["userSvt"][40]["equipTargetId3"] = json!(7);
    for id in [6, 7] {
        assert!(move_card(&m, &mut t.clone(), id, false).is_err());
        assert!(sell(&m, &mut t.clone(), id).is_err());
        assert!(feed(&m, &mut t.clone(), id as usize - 1).is_err());
    }
    let before = t.clone();
    assert!(
        inventory::sell(
            &m,
            &mut t,
            &fields(json!({"sellData":[{"id":1,"num":1},{"id":6,"num":1}],"sellCommandCode":[]})),
            AT
        )
        .is_err()
    );
    assert_eq!(before, t);
    assert!(
        craft::combine(
            &m,
            &mut t,
            &fields(json!({"baseUserSvtId":46,"materialUserSvtIds":[8,29]})),
            Economy::Canonical,
            AT,
            999
        )
        .is_err()
    );
    assert_eq!(before, t);
    t["userSvt"][5]["id"] = json!(1);
    assert!(sell(&m, &mut t.clone(), 1).is_err());
    assert!(move_card(&m, &mut t.clone(), 1, false).is_err());
    assert!(feed(&m, &mut t.clone(), 0).is_err());
    assert!(lock(&m, &mut t, 1, false, true).is_err());
    let mut t = before;
    t["userSvtStorage"] = json!([t["userSvt"][0]]);
    assert!(sell(&m, &mut t, 1).is_err());
    t["userSvtStorage"] = json!([]);
    t["userCommandCode"][1]["id"] = json!(1);
    assert!(
        commands::code(
            &m,
            &mut t,
            "/commandCode/unlock",
            &fields(json!({"svtId":1,"idx":1})),
            AT
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn consume_only_the_selected_copy_and_refresh_recommended_gear() -> Result<()> {
    let m = master();
    let mut t = fixture(&m, &acquire(&m)?, 0)?;
    t["userSvtAppendPassiveSkillLv"] = json!([{"userSvtId":1},{"userSvtId":21}]);
    feed(&m, &mut t, 0)?;
    assert_eq!(t["userSvtAppendPassiveSkillLv"], json!([{"userSvtId":21}]));
    assert!(has(&t, 21) && has(&t, 41) && !has(&t, 1));
    craft::combine(
        &m,
        &mut t,
        &fields(json!({"baseUserSvtId":47,"materialUserSvtIds":[7]})),
        Economy::Canonical,
        AT,
        999,
    )?;
    assert_eq!(
        t["userRecommendSupport"][0]["userSvtLeaderInfo"]["equipTarget1"]["lv"],
        2
    );
    assert!(has(&t, 47) && !has(&t, 7));
    Ok(())
}
#[test]
fn imported_numbers_do_not_poison_draw_or_claim_counters() -> Result<()> {
    let m = master();
    let mut t = fixture(&m, &acquire(&m)?, 0)?;
    t["userSvt"][0]["id"] = json!(i64::MAX);
    t["userCommandCode"][0]["id"] = json!(i64::MAX);
    let mut counters = BTreeMap::new();
    let rewards = [
        json!({"type":1,"objectId":11,"num":1}),
        json!({"type":11,"objectId":1,"num":1}),
    ];
    present::grant(&m, &mut t, &mut counters, &rewards, AT)?;
    assert_eq!(counters["alloc:card"], 801_000_000_000_000);
    assert_eq!(counters["alloc:command-code"], 801_000_002_000_000);
    assert_eq!(
        gacha::allocate(&t, &mut counters, false)?,
        801_000_000_000_001
    );
    counters.insert("alloc:card".into(), i64::MAX);
    assert!(gacha::allocate(&t, &mut counters, false).is_err());
    counters.insert("alloc:command-code".into(), i64::MAX);
    assert!(friend_gacha::next_code(&t, &counters).is_err());
    Ok(())
}

#[test]
fn locked_storage_roundtrip_keeps_sale_and_feed_protection() -> Result<()> {
    let m = master();
    for index in [42, 47] {
        let mut t = fixture(&m, &acquire(&m)?, 0)?;
        let id = index as i64 + 1;
        let original = t["userSvt"][index].clone();
        move_card(&m, &mut t, id, false)?;
        assert!(rows(&t, "userSvtStorage")?.contains(&original));
        move_card(&m, &mut t, id, true)?;
        assert!(rows(&t, "userSvt")?.contains(&original));
        assert!(sell(&m, &mut t, id).is_err());
        let last = rows(&t, "userSvt")?.len() - 1;
        assert!(feed(&m, &mut t, last).is_err());
    }
    Ok(())
}

#[test]
fn friend_result_references_only_delivered_instances() -> Result<()> {
    let m = master();
    let entries:Vec<_>=(1..=21).map(|i|json!({"gift_id":i,"category":if i==21{"code"}else{"unit"},"object_id":if i==21{1}else{i},"weight":1})).collect();
    let catalog: summon_rules::Catalog = serde_json::from_value(
        json!({"format":"","master_sha256":"","definition_sha256":"","chapter_policy_sha256":"","b_entries":[],"chapter_pools":{},"event_pools":{},"pools":[],"friend_profiles":[{"active_svt4_ids":[100300],"entries":entries}]}),
    )?;

    for (count, index) in [(1, 0), (10, 1), (100, 4)] {
        for ticket in 0..21 {
            let mut t = account::blank(&m, 1, "000000001", AT)?;
            let starter = account::card(&m, json!(1), 1, 1, AT)?;
            rows_mut(&mut t, "userSvt")?.push(starter);
            t["userGame"][0]["flag"] = json!(511);
            t["tblUserGame"][0]["friendPoint"] = json!(50000);
            let req = fields(
                json!({"num":count,"shopIdIndex":index,"gachaId":1,"gachaSubId":0,"ticketItemId":0,"storyAdjustIds":[],"selectBonusList":[]}),
            );
            let out = friend_gacha::draw(
                &m,
                &catalog,
                &mut t,
                &mut BTreeMap::new(),
                &req,
                AT,
                &mut |_| Ok(ticket),
            )?;
            let sold = matches!(ticket,5..=7|10..=12|15..=17);
            let result = rows(&out, "gachaInfos")?;
            assert_eq!(result.len(), count);
            for info in result {
                assert_eq!(info["sellQp"], i64::from(sold));
                assert_eq!(info["userSvtId"] == 0, sold);
                if !sold {
                    let table = if ticket == 20 {
                        "userCommandCode"
                    } else {
                        "userSvt"
                    };
                    assert!(
                        rows(&t, table)?
                            .iter()
                            .any(|r| r["id"] == info["userSvtId"])
                    );
                }
            }
            if ticket == 5 {
                assert_eq!(result[0]["isNew"], true);
            }
        }
    }
    Ok(())
}

#[test]
fn starter_active_skills_respect_form_unlocks_and_owned_status() -> Result<()> {
    let mut m = json!({
        "mstSvt":[{"id":800100,"type":2,"combineSkillId":7}],
        "mstSvtSkill":[{"svtId":800100,"num":1,"skillId":11,"priority":1},
            {"svtId":800100,"num":1,"skillId":12,"priority":2},
            {"svtId":800100,"num":2,"skillId":22,"priority":1},
            {"svtId":800100,"num":3,"skillId":33,"priority":1,"condLimitCount":2}],
        "mstSvtSkillRelease":[{"svtId":800100,"num":1,"priority":2,"condType":70,"condTargetId":800100,"condNum":17}],
        "mstSkillLv":[{"skillId":11,"lv":2},{"skillId":12,"lv":2},{"skillId":22,"lv":2},{"skillId":33,"lv":2}],
        "mstCombineSkill":[{"id":7,"skillLv":1,"qp":5,"itemIds":[8],"itemNums":[2]}]
    });
    let seed = json!({"userGame":[{"userId":1,"qp":15}],"userItem":[{"userId":1,"itemId":8,"num":6}],
        "userSvt":[{"id":42,"userId":1,"svtId":800100,"status":1,"limitCount":2,"skillLv1":1,"skillLv2":1,"skillLv3":1}],
        "userSvtCollection":[{"userId":1,"svtId":800100,"skillLv1":1,"skillLv2":1,"skillLv3":1}]});
    let req = |num: i64, skill: i64| fields(json!({"baseUserSvtId":42,"num":num,"skillId":skill}));
    for status in [0, 1, 16, 17, -128, -127, -112, -111] {
        let mut t = seed.clone();
        t["userSvt"][0]["status"] = json!(status);
        let first = if status < 0 {
            t["userSvt"][0]["dispLimitCount"] = json!(17);
            12
        } else {
            11
        };
        for (slot, id) in [(1, first), (2, 22), (3, 33)] {
            progression::skill(&m, &mut t, &req(slot, id), AT)?;
            for k in ["userSvt", "userSvtCollection"] {
                assert_eq!(t[k][0][format!("skillLv{slot}")], 2);
            }
        }
        assert_eq!(t["userGame"][0]["qp"], 0);
        assert_eq!(t["userItem"][0]["num"], 0);
    }
    let mut t = seed.clone();
    assert!(progression::skill(&m, &mut t, &req(1, 12), AT).is_err());
    assert!(
        progression::ascend(&m, &mut t, &req(1, 11), AT)
            .unwrap_err()
            .to_string()
            .contains("progression target")
    );
    assert!(
        progression::grail(&m, &mut t, &req(1, 11), AT)
            .unwrap_err()
            .to_string()
            .contains("progression target")
    );
    t["userSvt"][0]["limitCount"] = json!(0);
    assert!(progression::skill(&m, &mut t, &req(3, 33), AT).is_err());
    for (key, value) in [("status", 2), ("userId", 2), ("skillLv1", 10)] {
        let mut t = seed.clone();
        t["userSvt"][0][key] = json!(value);
        assert!(progression::skill(&m, &mut t, &req(1, 11), AT).is_err());
        assert_eq!(t["userGame"][0]["qp"], 15);
    }
    for r in ["mstSvt", "mstSvtSkill"] {
        for row in m[r].as_array_mut().unwrap() {
            if r == "mstSvt" {
                row["id"] = json!(123);
            } else {
                row["svtId"] = json!(123);
            }
        }
    }
    t["userSvt"][0]["svtId"] = json!(123);
    t["userSvtCollection"][0]["svtId"] = json!(123);
    assert!(progression::skill(&m, &mut t, &req(1, 11), AT).is_err());
    Ok(())
}
