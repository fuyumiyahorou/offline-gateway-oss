use super::*;
pub const ROUTES: &[&str] = &[
    "/mission/receive",
    "/eventMission/receive",
    "/account/regist",
    "/signup/top",
    "/profile/editName",
    "/profile/editBirth",
    "/tutorial/set",
    "/tutorial/eventSet",
    "/tutorial/eventFlagSet",
    "/tutorial/clear",
    "/tutorial/progress",
    "/continue/prepare",
    "/deck/setup",
    "/deck/editName",
    "/follower/setup",
    "/follower/editName",
    "/follower/setupRecommendSupport",
    "/userStatus/flagSet",
    "/card/favorite",
    "/present/receive",
];
pub fn nid(path: &str) -> Result<&'static str> {
    Ok(match path {
        "/storage/takein" => "storage_takein",
        "/storage/takeout" => "storage_takeout",
        "/shop/sellSvt" => "sell_svt",
        "/shop/purchase" => "purchase",
        "/item/recover" => "item_recover",
        "/battle/commandSpell" => "battle_command_spell",
        "/battle/setup" => "battle_setup",
        "/battle/result" => "battle_result",
        "/eventDeck/setup" => "event_deck_setup",
        "/battle/routeSelect" => "battle_quest_route",
        "/battle/setupScenario" => "battle_setup_scenario",
        "/battle/scenario" => "battle_scenario",
        "/battle/useContinue" => "battle_use_continue",
        "/battle/useContinueItem" => "battle_use_continue_item",
        "/shop/purchaseByStone" => "purchase_by_stone",
        "/shop/resetPurchaseNum" => "reset_purchase_num",
        "/coinRoom/put" => "coin_room_put",
        "/card/combine" => "card_combine",
        "/svtEquip/combine" => "svt_equip_combine",
        "/card/combineLimit" => "card_limit",
        "/card/combineSkill" => "card_combine_skill",
        "/card/combineExceed" => "card_combine_exceed",
        "/gacha/draw" => "gacha_draw",
        "/card/combineAppendPassiveSkill" => "card_combine_passive_skill",
        "/card/combineTd" => "card_combine_td",
        "/card/commandCardExceed" => "card_command_card_exceed",
        "/commandCode/unlock" => "command_code_unlock",
        "/commandCode/attach" => "command_code_attach",
        "/commandCode/detach" => "command_code_detach",
        "/classBoard/releaseSquare" => "class_board_release_square",
        "/classBoard/releaseLock" => "class_board_release_lock",
        "/grand/SetupSvt" => "grand_setup_svt",
        "/grand/SetupSvtEquip" => "grand_setup_svt_equip",
        "/card/combineCostume" => "card_combine_costume",
        "/card/exchangeAppendPassiveSkill" => "card_exchange_append_passive_skill",
        "/mission/receive" | "/eventMission/receive" => "event_mission_receive",
        "/account/regist" => "regist_account",
        "/signup/top" => "signup",
        "/profile/editName" => "profile_edit_name",
        "/profile/editBirth" => "profile_edit_birth",
        "/tutorial/set" => "tutorial_set",
        "/tutorial/clear" => "tutorial_clear",
        "/tutorial/progress" => "tutorial_progress",
        "/tutorial/eventSet" | "/tutorial/eventFlagSet" => "tutorial_event_flag_set",
        "/continue/prepare" => "continue_prepare",
        "/deck/setup" => "deck_setup",
        "/deck/editName" => "deck_edit_name",
        "/follower/setup" => "follower_setup",
        "/follower/editName" => "follower_edit_name",
        "/follower/setupRecommendSupport" => "follower_setup_recommend_support",
        "/userStatus/flagSet" => "user_status_flag_set",
        "/card/favorite" => "card_favorite",
        "/present/receive" => "present_receive",
        _ => bail!("unsupported endpoint"),
    })
}
fn constant(master: &Value, name: &str) -> Result<i64> {
    let found: Vec<_> = rows(master, "mstConstant")?
        .iter()
        .filter(|r| r["name"] == name)
        .collect();
    ensure!(found.len() == 1, "missing or ambiguous constant {name}");
    found[0]["value"].as_i64().context("constant value")
}
pub fn blank(master: &Value, scope: u64, code: &str, at: i64) -> Result<Value> {
    let mut tables = json!({});
    for name in "battle userQuest userItem userSvt userSvtStorage userSvtCollection userSvtCoin userEquip userDeck userSvtLeader userGacha userEvent userPresentBox userContinue userSvtAppendPassiveSkill userCommandCode userSvtCommandCode userSvtCommandCard userSvtGrand userSvtGrandGraph userClassBoard userClassBoardSquare userGrandClassBoard userGrandClassBoardSquare userBgm userScenario userQuestRoute userWar userMap userSpot userFollower userFriend tblFriend userFollow userRecommendSupport userGachaDrawLog userGachaExtraCount userGachaExtra userQuestMission beforeBirthDay exchangeSvt exchangeSvtCoinGivenNum reachedWaveInfo userAccountLinkage userClassStatistics userCoinRoom userCommandCodeCollection userEventDataLost userEventDeck userEventMap userEventMission userEventMissionConditionDetail userEventMissionFix userEventPoint userEventRaid userEventSpot userEventSuperBoss userExternalPaymentStone userGachaOverwrite userGachaPickupCollateral userGameCommon userImagePartsGroup userInterruptionQuest userLogin userNpcSvtRecord userPaymentLimit userPrivilege userQuestInfo userQuestRecord userShop userShopDaily userSupportDeck userSvtAppendPassiveSkillLv userSvtVoicePlayed".split_whitespace(){tables[name]=json!([]);}
    let mut game = json!({});
    for field in "birthDay carryOverActPoint carryOverRaidPoint rpRecoverAt exp qp favoriteUserSvtId pushUserSvtId grade commandSpellUseAt commandSpellRecoverAt svtStorageAdjust svtEquipStorageAdjust chargeStone stoneVerifiAt mana rarePri tutorial1 tutorial2 flag".split_whitespace(){game[field]=json!(0);}
    for (field, value) in [
        ("userId", json!(scope)),
        ("friendCode", json!(code)),
        ("name", json!("")),
        ("message", json!("")),
        ("genderType", json!(1)),
        ("lv", json!(1)),
        ("activeDeckId", json!(1)),
        ("mainSupportDeckId", json!(1)),
        ("eventSupportDeckId", json!(1)),
        ("fixMainSupportDeckIds", json!([])),
        ("fixEventSupportDeckIds", json!([])),
        ("actRecoverAt", json!(at)),
        ("createdAt", json!(at)),
        ("updatedAt", json!(at)),
        ("syntheticTestAccount", json!(true)),
    ] {
        game[field] = value;
    }
    for (field, name) in [
        ("actMax", "USER_ACT"),
        ("costMax", "USER_COST"),
        ("freeStone", "USER_FREE_STONE"),
        ("stone", "USER_FREE_STONE"),
        ("friendKeep", "FRIEND_NUM"),
        ("svtKeep", "MAX_USER_SVT"),
        ("svtEquipKeep", "MAX_USER_SVT_EQUIP"),
    ] {
        game[field] = json!(constant(master, name)?);
    }
    tables["userGame"] = json!([game]);
    tables["tblUserGame"] =
        json!([{"userId":scope,"friendPoint":constant(master,"USER_FRIEND_POINT")?}]);
    Ok(tables)
}
pub fn normalize_capacity(master: &Value, tables: &mut Value) -> Result<()> {
    for (field, name) in [
        ("svtKeep", "MAX_USER_SVT"),
        ("svtEquipKeep", "MAX_USER_SVT_EQUIP"),
    ] {
        tables["userGame"][0][field] = json!(constant(master, name)?);
    }
    Ok(())
}
/// Older quartz and FP draws stored only collection maxima. Never infer a
/// missing rank from partially populated progress.
pub(super) fn complete_summon_collection(row: &mut Value) -> Result<()> {
    collection::project(row)?;
    let fields = row.as_object_mut().context("summon collection object")?;

    let bond = ["friendship", "friendshipRank", "friendshipExceedCount"];
    ensure!(
        bond.iter().all(|k| !fields.contains_key(k))
            || bond
                .iter()
                .all(|k| fields.get(k).and_then(Value::as_i64).is_some()),
        "incomplete bond progression"
    );
    for key in bond.into_iter().chain([
        "maxAdjustHp",
        "maxAdjustAtk",
        "svtCommonFlag",
        "flag",
        "voicePlayed",
        "voicePlayed2",
    ]) {
        if !fields.contains_key(key) {
            fields.insert(key.into(), json!(0));
        }
    }
    for key in ["skillLv1", "skillLv2", "skillLv3", "treasureDeviceLv1"] {
        if !fields.contains_key(key) {
            fields.insert(key.into(), json!(1));
        }
    }
    for key in ["tdPlayed", "costumeIds", "releasedCostumeIds"] {
        if !fields.contains_key(key) {
            fields.insert(key.into(), json!([]));
        }
    }
    Ok(())
}

#[test]
fn summon_collection_preserves_bond_progress() -> Result<()> {
    let mut row = json!({"svtId":1001400,"maxLv":1});
    complete_summon_collection(&mut row)?;
    assert_eq!(row["status"], 2);
    assert_eq!(row["getNum"], 1);
    for key in ["friendship", "friendshipRank", "friendshipExceedCount"] {
        assert_eq!(row[key], 0);
    }
    row["friendship"] = json!(300);
    row["friendshipRank"] = json!(1);
    let before = row.clone();
    complete_summon_collection(&mut row)?;
    assert_eq!(row, before);
    assert!(complete_summon_collection(&mut json!({"friendship":300})).is_err());
    Ok(())
}

pub fn card(master: &Value, scope: Value, sid: i64, id: i64, at: i64) -> Result<Value> {
    let limit = rows(master, "mstSvtLimit")?
        .iter()
        .find(|r| r["svtId"] == sid && r["limitCount"] == 0)
        .context("servant initial limit")?;
    let mut result = json!({});
    for field in "adjustAtk adjustHp battleVoice randomLimitCount randomLimitCountSupport limitCountSupport dispLimitCount2 imageLimitCount2 commandCardLimitCount2 iconLimitCount2 portraitLimitCount2 randomLimitCount2 randomLimitCountSupport2 limitCountSupport2 transformVal exp status status2 condVal exceedCount equipTargetId1 limitCount".split_whitespace() { result[field]=json!(0); }
    for field in
        "lv skillLv1 skillLv2 skillLv3 treasureDeviceLv1 treasureDeviceLv2 treasureDeviceLv3"
            .split_whitespace()
    {
        result[field] = json!(1);
    }
    let definition = rows(master, "mstSvt")?
        .iter()
        .find(|r| r["id"] == sid)
        .context("servant definition")?;
    for field in [
        "dispLimitCount",
        "imageLimitCount",
        "commandCardLimitCount",
        "iconLimitCount",
        "portraitLimitCount",
    ] {
        result[field] = json!(if sid == 800100 || definition["type"] == 6 {
            0
        } else {
            1
        });
    }
    result["id"] = json!(id);
    result["userId"] = scope;
    result["svtId"] = json!(sid);
    result["hp"] = limit["hpBase"].clone();
    result["atk"] = limit["atkBase"].clone();
    result["status"] = json!(if sid == 800100 { 1 } else { 0 });
    result["createdAt"] = json!(at);
    result["updatedAt"] = json!(at);
    if sid == 800100 {
        result["treasureDeviceLv1"] = json!(0);
    }
    Ok(result)
}
pub fn signup(master: &Value, tables: &mut Value, at: i64) -> Result<()> {
    normalize_capacity(master, tables)?;
    if !rows(tables, "userSvt")?.is_empty() {
        return Ok(());
    }
    ensure!(
        rows(tables, "userDeck")?.is_empty() && rows(tables, "userEquip")?.is_empty(),
        "inconsistent blank account"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    tables["userSvt"] = json!([card(master, scope.clone(), 800100, 1, at)?]);
    let limit = rows(master, "mstSvtLimit")?
        .iter()
        .find(|r| r["svtId"] == 800100 && r["limitCount"] == 0)
        .context("Starter limit")?;
    tables["userSvtCollection"] = json!([{"userId":scope,"svtId":800100,"maxLv":1,"maxLimitCount":0,"maxHp":limit["hpBase"],"maxAtk":limit["atkBase"],"maxAdjustHp":0,"maxAdjustAtk":0,"skillLv1":1,"skillLv2":1,"skillLv3":1,"treasureDeviceLv1":0,"svtCommonFlag":0,"friendship":0,"friendshipRank":0,"friendshipExceedCount":0,"flag":0,"status":2,"voicePlayed":0,"voicePlayed2":0,"tdPlayed":[],"costumeIds":[],"releasedCostumeIds":[],"getNum":1,"totalGetNum":1,"createdAt":at,"updatedAt":at}]);
    tables["userEquip"] = json!([{"id":1,"userId":scope,"equipId":constant(master,"FIRST_EQUIP_ID")?,"lv":1,"exp":0,"skillLv1":1,"skillLv2":1,"skillLv3":1,"createdAt":at,"updatedAt":at}]);
    let slots:Vec<_>=(1..=6).map(|i|json!({"id":i,"initPos":i,"userSvtId":if i==1 {1}else{0},"svtId":0,"userSvtEquipIds":[],"svtEquipIds":[],"isFollowerSvt":i==4,"npcFollowerSvtId":0,"followerType":-1,"equipTarget2SkillChange":0})).collect();
    tables["userDeck"] = json!([{"id":1,"userId":scope,"deckNo":1,"name":"PARTY I","cost":0,"deckInfo":{"userEquipId":1,"svts":slots,"waveSvts":[]}}]);
    tables["userSvtLeader"] = json!([{"userId":scope,"classId":0,"userSvtId":1,"svtId":800100,"supportDeckId":1,"createdAt":at,"updatedAt":at}]);
    tables["userGame"][0]["userEquipId"] = json!(1);
    let mut leader = tables["userSvtLeader"][0].take();
    support_projection::decorate(master, tables, &mut leader, at)?;
    tables["userSvtLeader"][0] = leader;
    tables["userGame"][0]["favoriteUserSvtId"] = json!(1);
    tables["userGame"][0]["pushUserSvtId"] = json!(1);
    tables["userGame"][0]["updatedAt"] = json!(at);
    Ok(())
}
pub fn wallet_projection(tables: &mut Value) -> Result<()> {
    let mana = rows(tables, "userItem")?
        .iter()
        .find(|r| r["itemId"] == 3)
        .map_or(json!(0), |r| r["num"].clone());
    tables["userGame"][0]["mana"] = mana;
    Ok(())
}
pub fn login_success(tables: &Value, mut bonuses: Value) -> Value {
    let scope = &tables["userGame"][0]["userId"];
    for (key, value) in [
        ("obfuscatedAccountId", json!(format!("offline-{scope}"))),
        ("addFriendPoint", json!(0)),
        ("addRecommendSupportFriendPoint", json!(0)),
        ("addFollowFriendPoint", json!(0)),
        ("addRecommendSupportFriendPointSvtList", json!([])),
        (
            "lastChallengeQuestInfo",
            json!({"questId":tables["battle"].as_array().and_then(|a|a.first()).map_or(json!(0),|r|r["questId"].clone()),"questPhase":tables["battle"].as_array().and_then(|a|a.first()).map_or(json!(0),|r|r["questPhase"].clone())}),
        ),
    ] {
        bonuses[key] = value;
    }
    for key in [
        "topAddFriendPointSvt",
        "topAddFriendPointSvtEQ",
        "topAddFriendPointSvtGrand",
    ] {
        bonuses[key] = json!({"friendPoint":0,"svtId":0,"userSvtId":0});
    }
    if tables["userSvt"].as_array().is_some_and(Vec::is_empty) {
        bonuses["do_signup"] = json!(true);
    }
    bonuses
}
/// Normalize before fingerprinting, and again at the delivery boundary.
/// A partial change to this fixed, local set always becomes one replacement.
pub(super) fn project_banners(config: &Config, packet: &mut Value) {
    let Some(cache) = packet.get_mut("cache").and_then(Value::as_object_mut) else {
        return;
    };
    let mut supplied = false;
    for zone in ["replaced", "updated", "deleted"] {
        if let Some(rows) = cache.get_mut(zone).and_then(Value::as_object_mut) {
            supplied |= rows.remove("mstBanner").is_some();
        }
    }
    if supplied {
        packet["cache"]["replaced"]["mstBanner"] = banners(config);
    }
}
#[test]
fn terminal_snapshots_never_resend_stored_images() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path().join("data/base")).unwrap();
    let config = Config::load(&tmp.path().join("config.toml")).unwrap();
    for zone in ["replaced", "updated", "deleted"] {
        let mut packet = json!({"cache":{"replaced":{"userItem":[1]}}});
        packet["cache"][zone]["mstBanner"] = json!([{"bannerId":82072}]);
        project_banners(&config, &mut packet);
        assert_eq!(packet["cache"]["replaced"]["mstBanner"], banners(&config));
        assert_eq!(packet["cache"]["replaced"]["userItem"], json!([1]));
        assert!(!packet.to_string().contains("82072"));
    }
}
pub fn banners(_config: &Config) -> Value {
    json!((0..3).map(|i|json!({"id":i+1,"bannerId":920220121+i,"bannerPriority":i+1,"terminalBannerPriority":i+1,"condId":0,"condNum":0,"condType":0,"deviceType":0,"dialogImage":"","dialogText":"","linkBody":format!("/offline-info/{}",["disclaimer","changes","benefits"][i]),"linkType":1,"noticeAt":1,"finishedAt":2147483647,"createdAt":1,"updatedAt":1,"script":{}})).collect::<Vec<_>>())
}
fn bounded_name(value: &str, max: usize) -> Result<()> {
    ensure!(
        !value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control),
        "invalid display name"
    );
    Ok(())
}
pub fn edit(
    master: &Value,
    tables: &mut Value,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<()> {
    match path {
        "/profile/editName" => {
            let name = text(fields, "name")?;
            bounded_name(name, 12)?;
            let gender = number(fields, "genderType")?;
            ensure!((0..=2).contains(&gender), "invalid gender");
            let message = text(fields, "message")?;
            ensure!(message.chars().count() <= 1000, "message too long");
            let game = &mut tables["userGame"][0];
            game["name"] = json!(name);
            game["genderType"] = json!(gender);
            game["message"] = json!(message);
            game["updatedAt"] = json!(at);
        }
        "/profile/editBirth" => {
            let birth = number(fields, "birthDay")?;
            ensure!(
                (946684800..978307200).contains(&birth)
                    && birth % 86400 == 0
                    && tables["battle"].as_array().is_none_or(Vec::is_empty),
                "native birthday must be midnight UTC in leap year 2000"
            );
            tables["userGame"][0]["birthDay"] = json!(birth);
            tables["userGame"][0]["updatedAt"] = json!(at);
        }
        "/tutorial/set" | "/tutorial/progress" | "/tutorial/clear" => {
            let flag = if path == "/tutorial/clear" {
                102
            } else {
                number(fields, "flagId")?
            };
            ensure!(
                (100..300).contains(&flag),
                "tutorial flag outside native words"
            );
            let word = if flag < 200 { "tutorial1" } else { "tutorial2" };
            let prior = tables["userGame"][0][word]
                .as_i64()
                .context("tutorial word")?;
            tables["userGame"][0][word] =
                json!(((prior as u32) | (1_u32 << ((flag % 100) & 31))) as i32);
        }
        "/tutorial/eventSet" | "/tutorial/eventFlagSet" => {
            let event = number(fields, "eventId")?;
            let flag = number(fields, "flagId")?;
            // The 2027 trial uses its event opening flag before battle setup,
            // although the official master has no mstEventTutorial row for it.
            let trial_opening = path == "/tutorial/eventFlagSet"
                && event == 80658
                && flag == 1
                && master["mstEvent"].as_array().is_some_and(|events| {
                    events.iter().any(|row| {
                        row["id"] == event
                            && row["type"] == 12
                            && row["startedAt"].as_i64().is_some_and(|start| start <= at)
                            && row["endedAt"].as_i64().is_some_and(|end| at < end)
                    })
                })
                && master["mstQuestGroup"].as_array().is_some_and(|groups| {
                    groups.iter().any(|row| {
                        row["groupId"] == event && row["questId"] == quest_catalog::NEW_YEAR_TRIAL
                    })
                })
                && master["mstQuest"].as_array().is_some_and(|quests| {
                    quests
                        .iter()
                        .any(|row| row["id"] == quest_catalog::NEW_YEAR_TRIAL && row["type"] == 5)
                });
            ensure!(
                (1..=128).contains(&flag)
                    && (rows(master, "mstEventTutorial")?
                        .iter()
                        .any(|r| r["eventId"] == event
                            && (r["flagType"] == flag || r["num"] == flag))
                        || trial_opening
                        || (event, flag) == (80355, 1)
                        || (path == "/tutorial/eventFlagSet"
                            && flag == 1
                            && match event {
                                80249 => workshop::owns_opening(tables, 6000312),
                                80300 => workshop::owns_opening(tables, 6000438),
                                80372 => workshop::owns_opening(tables, 6000657),
                                _ => false,
                            })),
                "unknown master tutorial coordinate"
            );
            let scope = tables["userGame"][0]["userId"].clone();
            let events = rows_mut(tables, "userEvent")?;
            let mut matching = events.iter().filter(|r| r["eventId"] == event);
            if let Some(row) = matching.next() {
                ensure!(
                    row["userId"] == scope && matching.next().is_none(),
                    "foreign or duplicate tutorial row"
                );
            } else {
                events.push(json!({"userId":scope,"eventId":event,"flag":0,"scriptFlag":0,"tutorial":0,"tutorial2":0,"value":0,"createdAt":at,"updatedAt":at}));
            }
            let row = events
                .iter_mut()
                .find(|r| r["eventId"] == event)
                .context("event")?;
            let word = if flag <= 64 { "tutorial" } else { "tutorial2" };
            let old = row
                .get(word)
                .unwrap_or(&json!(0))
                .as_u64()
                .or_else(|| row[word].as_i64().map(|v| v as u64))
                .context("event tutorial word")?;
            row[word] = if flag <= 64 {
                json!(((old as u32) | (1_u32 << (flag & 31))) as i32)
            } else {
                json!(old | (1_u64 << (flag & 63)))
            };
            row["updatedAt"] = json!(at);
        }
        "/userStatus/flagSet" => {
            let allowed = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 17, 18, 19, 20, 28];
            let mut value = tables["userGame"][0]["flag"]
                .as_i64()
                .context("option word")?;
            let mut seen = BTreeSet::new();
            for name in ["onFlagNumbers", "offFlagNumbers"] {
                let flags = if fields.contains_key(name) {
                    array_field(fields, name)?
                } else {
                    vec![]
                };
                ensure!(flags.len() <= allowed.len(), "too many option flags");
                for flag in flags {
                    let f = flag.as_i64().context("option index")?;
                    ensure!(
                        allowed.contains(&f) && seen.insert(f),
                        "invalid/conflicting option index"
                    );
                    if name == "onFlagNumbers" {
                        value |= 1 << f;
                    } else {
                        value &= !(1 << f);
                    }
                }
            }
            ensure!(!seen.is_empty(), "empty option edit");
            tables["userGame"][0]["flag"] = json!(value);
            tables["userGame"][0]["updatedAt"] = json!(at);
        }
        "/deck/editName" | "/follower/editName" => {
            if path == "/follower/editName" {
                client_read_contracts::rename_support(tables, fields)?;
                return Ok(());
            }
            let support = path.starts_with("/follower/");
            let id = number(fields, if support { "supportDeckId" } else { "deckId" })?;
            let name = text(fields, "deckName")?;
            if support {
                bounded_name(name, 20)?;
            } else {
                full_routes::exact(fields, &["deckId", "deckName"], &[])?;
                ensure!(
                    !name.is_empty()
                        && name.chars().count() <= 20
                        && !name.chars().any(|c| u32::from(c) < 32),
                    "invalid deck rename"
                );
            }
            let decks = rows_mut(
                tables,
                if support {
                    "userSupportDeck"
                } else {
                    "userDeck"
                },
            )?;
            let matches: Vec<_> = decks
                .iter()
                .enumerate()
                .filter(|(_, row)| row["id"] == id || support && row["supportDeckId"] == id)
                .map(|(index, _)| index)
                .collect();
            ensure!(support || matches.len() == 1, "unknown or ambiguous deck");
            let index = *matches.first().context("unknown deck")?;
            decks[index]["name"] = json!(name);
        }
        "/deck/setup" => {
            ensure!(
                tables["battle"].as_array().is_none_or(Vec::is_empty),
                "formation locked during battle"
            );
            let edits = array_field(fields, "userDeck")?;
            let mut ids = BTreeSet::new();
            ensure!(
                !edits.is_empty() && edits.len() <= 64,
                "bounded formation edits required"
            );
            for deck in &edits {
                let id = deck["id"].as_i64().context("deck id")?;
                ensure!(ids.insert(id), "duplicate formation");
                let normalized = validate_deck(master, tables, deck)?;
                let target = rows_mut(tables, "userDeck")?
                    .iter_mut()
                    .find(|r| r["id"] == id)
                    .context("unknown formation")?;
                *target = normalized;
            }
            let active = number(fields, "activeDeckId")?;
            ensure!(
                rows(tables, "userDeck")?.iter().any(|r| r["id"] == active),
                "unknown active formation"
            );
            tables["userGame"][0]["activeDeckId"] = json!(active);
        }
        "/follower/setupRecommendSupport" => {
            recommend_setup(master, tables, fields, at)?;
        }
        "/follower/setup" => support_setup(master, tables, fields, at)?,
        "/card/favorite" => appearance(master, tables, fields, at)?,
        _ => bail!("unsupported account edit"),
    }
    Ok(())
}
pub(super) fn validate_deck(master: &Value, tables: &Value, incoming: &Value) -> Result<Value> {
    validate_event_carrier(master, tables, incoming, false, false)
}
pub(super) fn validate_event_carrier(
    master: &Value,
    tables: &Value,
    incoming: &Value,
    allow_empty: bool,
    infinite: bool,
) -> Result<Value> {
    inventory::unique_inventory(tables)?;
    let old = rows(tables, "userDeck")?
        .iter()
        .find(|r| r["id"] == incoming["id"])
        .context("unknown deck")?;
    ensure!(
        incoming["userId"] == 0 || incoming["userId"] == old["userId"],
        "foreign deck binding"
    );
    for field in ["deckNo", "name", "cost"] {
        ensure!(
            incoming[field] == old[field],
            "deck metadata must use its own edit route"
        );
    }
    let info = &incoming["deckInfo"];
    let members = info["svts"].as_array().context("formation slots")?;
    ensure!(
        members.len() == 6
            && info["waveSvts"] == json!([])
            && rows(tables, "userEquip")?
                .iter()
                .any(|r| r["id"] == info["userEquipId"]),
        "native formation or mystic code binding"
    );
    for field in ["id", "initPos"] {
        let values: Result<BTreeSet<_>> = members
            .iter()
            .map(|r| r[field].as_i64().context("slot identity"))
            .collect();
        ensure!(
            values? == BTreeSet::from([1, 2, 3, 4, 5, 6]),
            "native slot permutation required"
        );
    }
    let mut used = BTreeSet::new();
    let mut cost = 0;
    let mut count = 0;
    let mut followers = 0;
    for slot in members {
        let sid = slot["userSvtId"].as_i64().context("owned servant id")?;
        ensure!(sid >= 0, "negative owned id");
        let refs = slot["userSvtEquipIds"].as_array().context("equipped ids")?;
        let native_refs = slot["svtEquipIds"]
            .as_array()
            .context("native equipment ids")?;
        ensure!(
            refs.len() <= 1
                && native_refs.len() <= 1
                && native_refs.iter().all(|v| *v == 0)
                && slot["svtId"] == 0
                && slot["npcFollowerSvtId"] == 0
                && slot["equipTarget2SkillChange"] == 0
                && slot.get("followerType").is_none_or(|v| *v == -1),
            "ordinary owned formation fields required"
        );
        let follower = slot["isFollowerSvt"]
            .as_bool()
            .context("support placeholder flag")?;
        ensure!(
            refs.iter().all(|r| r.as_i64().is_some_and(|v| v >= 0)),
            "invalid equipment instance"
        );
        let equipped: Vec<_> = refs
            .iter()
            .filter_map(Value::as_i64)
            .filter(|id| *id != 0)
            .collect();
        if follower {
            followers += 1;
            ensure!(
                sid == 0 && equipped.is_empty(),
                "support placeholder must be empty"
            );
            continue;
        }
        if sid == 0 {
            ensure!(equipped.is_empty(), "equipment in empty slot");
            continue;
        }
        count += 1;
        for (i, id) in std::iter::once(sid).chain(equipped).enumerate() {
            ensure!(id > 0 && used.insert(id), "duplicate servant or equipment");
            let owned = rows(tables, "userSvt")?
                .iter()
                .find(|r| r["id"] == id)
                .context("formation ownership")?;
            ensure!(
                owned["userId"] == tables["userGame"][0]["userId"],
                "foreign formation card"
            );
            let def = rows(master, "mstSvt")?
                .iter()
                .find(|r| r["id"] == owned["svtId"])
                .context("formation master")?;
            ensure!(
                if i == 0 {
                    [1, 2].contains(&def["type"].as_i64().unwrap_or(0))
                } else {
                    def["type"] == 6
                },
                "formation card type"
            );
            let status = owned["status"].as_i64().context("owned status")?;
            ensure!(
                [0, 1, 16, 17].contains(&status)
                    || owned["svtId"] == 800100 && [-128, -127, -112, -111].contains(&status),
                "unavailable formation card"
            );
            let form = master["mstSvtLimitAdd"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| {
                    r["svtId"] == owned["svtId"] && r["limitCount"] == owned["dispLimitCount"]
                });
            cost += form
                .and_then(|r| r["script"]["overwriteCost"].as_i64())
                .unwrap_or(def["cost"].as_i64().context("servant cost")?);
        }
    }
    ensure!(
        (count > 0 || allow_empty)
            && followers <= 1
            && (infinite
                || cost
                    <= tables["userGame"][0]["costMax"]
                        .as_i64()
                        .context("party cost cap")?),
        "party member count or cost"
    );
    let mut normalized = old.clone();
    normalized["deckInfo"] = info.clone();
    for slot in normalized["deckInfo"]["svts"]
        .as_array_mut()
        .context("native slots")?
    {
        slot.as_object_mut().context("slot")?.remove("followerType");
    }
    Ok(normalized)
}
fn support_setup(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<()> {
    ensure!(
        tables["battle"].as_array().is_none_or(Vec::is_empty),
        "support edits require idle account"
    );
    inventory::unique_inventory(tables)?;
    let deck = number(fields, "supportDeckId")?;
    ensure!((1..=10).contains(&deck), "invalid support deck");
    let scope = tables["userGame"][0]["userId"].clone();
    let mut decks: BTreeMap<i64, Value> = rows(tables, "userSupportDeck")?
        .iter()
        .map(|r| {
            Ok((
                r["supportDeckId"].as_i64().context("support deck id")?,
                r.clone(),
            ))
        })
        .collect::<Result<_>>()?;
    let mut seen = BTreeSet::new();
    for entry in array_field(fields, "deckName")? {
        let id = entry["supportDeckId"].as_i64().context("deck id")?;
        let name = entry["name"].as_str().context("deck name")?;
        ensure!(
            (1..=10).contains(&id)
                && seen.insert(id)
                && name.chars().count() <= 24
                && !name.chars().any(char::is_control),
            "invalid support deck name"
        );
        decks.insert(id, json!({"userId":scope,"supportDeckId":id,"name":name}));
    }
    let mut leaders: BTreeMap<(i64, i64), Value> = rows(tables, "userSvtLeader")?
        .iter()
        .map(|r| {
            Ok((
                (
                    r["supportDeckId"].as_i64().context("leader deck")?,
                    r["classId"].as_i64().context("leader class")?,
                ),
                r.clone(),
            ))
        })
        .collect::<Result<_>>()?;
    let data = array_field(fields, "followerData")?;
    ensure!(data.len() <= 160, "too many support slots");
    let mut seen = BTreeSet::new();
    for r in &data {
        let did = r["supportDeckId"].as_i64().context("support deck")?;
        let class = r["classId"].as_i64().context("support class")?;
        ensure!(
            (1..=10).contains(&did) && (0..=8).contains(&class) && seen.insert((did, class)),
            "invalid/duplicate support slot"
        );
        let sid = r["userSvtId"].as_i64().context("owned servant")?;
        let eid = r["userSvtEquipId"].as_i64().context("owned equipment")?;
        if sid == 0 {
            ensure!(eid == 0, "equipment without servant");
            leaders.remove(&(did, class));
            continue;
        }
        let servant = rows(tables, "userSvt")?
            .iter()
            .find(|s| s["id"] == sid && s["userId"] == scope)
            .context("unowned support servant")?;
        let def = rows(master, "mstSvt")?
            .iter()
            .find(|d| d["id"] == servant["svtId"])
            .context("servant definition")?;
        let actual_class = def["classId"].as_i64().context("servant class")?;
        ensure!(
            [1, 2].contains(&def["type"].as_i64().context("servant type")?)
                && (class == 0 || class == actual_class || class == 8 && actual_class >= 8),
            "support class mismatch"
        );
        let empty = json!({"addSkills":[],"atk":0,"exp":0,"hp":0,"limitCount":0,"lv":0,"skillId1":0,"skillId2":0,"skillId3":0,"skillLv1":0,"skillLv2":0,"skillLv3":0,"svtId":0,"updatedAt":0,"userId":0,"userSvtId":0});
        let mut equip = empty.clone();
        if eid != 0 {
            let ce = rows(tables, "userSvt")?
                .iter()
                .find(|s| s["id"] == eid && s["userId"] == scope)
                .context("unowned support equipment")?;
            ensure!(
                rows(master, "mstSvt")?
                    .iter()
                    .any(|d| d["id"] == ce["svtId"] && d["type"] == 6),
                "support equipment type"
            );
            for key in empty.as_object().context("equipment fields")?.keys() {
                if let Some(value) = ce.get(key) {
                    equip[key] = value.clone();
                }
            }
            equip["userSvtId"] = json!(eid);
            equip["userId"] = scope.clone();
            equip["svtId"] = ce["svtId"].clone();
            equip["updatedAt"] = json!(at);
        }
        let mut leader = json!({"userId":scope,"supportDeckId":did,"classId":class,"userSvtId":sid,"svtId":servant["svtId"],"equipTarget1":equip,"createdAt":at,"updatedAt":at,"skillId1":0,"skillId2":0,"skillId3":0,"treasureDeviceId":0,"treasureDeviceLv":servant["treasureDeviceLv1"],"equipTarget2":empty,"equipTarget3":empty});
        for field in [
            "lv",
            "exp",
            "hp",
            "atk",
            "adjustHp",
            "adjustAtk",
            "limitCount",
            "exceedCount",
            "skillLv1",
            "skillLv2",
            "skillLv3",
        ] {
            leader[field] = servant.get(field).cloned().unwrap_or(json!(0));
        }
        support_projection::decorate(master, tables, &mut leader, at)?;
        leaders.insert((did, class), leader);
    }
    tables["userSupportDeck"] = json!(decks.into_values().collect::<Vec<_>>());
    tables["userSvtLeader"] = json!(leaders.into_values().collect::<Vec<_>>());
    for field in ["fixMainSupportDeckIds", "fixEventSupportDeckIds"] {
        let values = array_field(fields, field)?;
        ensure!(
            values.len() <= 3
                && values
                    .iter()
                    .all(|v| v.as_i64().is_some_and(|i| (0..=10).contains(&i))),
            "invalid fixed decks"
        );
        tables["userGame"][0][field] = json!(values);
    }
    Ok(())
}
fn recommend_setup(master: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<()> {
    let records = array_field(fields, "recommendDeckData")?;
    ensure!(records.len() <= 20, "too many recommendations");
    let scope = tables["userGame"][0]["userId"].clone();
    let mut rows: BTreeMap<i64, Value> = rows(tables, "userRecommendSupport")?
        .iter()
        .map(|r| {
            Ok((
                r["idx"].as_i64().context("recommendation index")?,
                r.clone(),
            ))
        })
        .collect::<Result<_>>()?;
    let mut seen = BTreeSet::new();
    for record in records {
        let index = record["idx"].as_i64().context("recommendation index")?;
        ensure!(
            (0..=255).contains(&index) && seen.insert(index),
            "duplicate recommendation index"
        );
        let sid = record["userSvtId"]
            .as_i64()
            .context("recommendation servant")?;
        let eid = record["userSvtEquipId"]
            .as_i64()
            .context("recommendation equipment")?;
        if sid == 0 {
            ensure!(eid == 0, "equipment without servant");
            rows.remove(&index);
            continue;
        }
        ensure!(
            master["mstQuestPhase"].as_array().is_some_and(|a| a
                .iter()
                .any(|r| r["questId"] == record["questId"] && r["phase"] == record["questPhase"])),
            "unknown recommendation quest phase"
        );
        let messages = record["adviceMessageIds"]
            .as_array()
            .context("recommendation advice")?;
        ensure!(
            messages.len() <= 10
                && messages.iter().all(|v| v
                    .as_i64()
                    .is_some_and(|n| (0..=i32::MAX as i64).contains(&n)))
                && messages
                    .iter()
                    .map(Value::to_string)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == messages.len(),
            "invalid recommendation advice"
        );
        let request = serde_json::from_value(
            json!({"supportDeckId":1,"deckName":[],"fixMainSupportDeckIds":[],"fixEventSupportDeckIds":[],"followerData":[{"supportDeckId":1,"classId":0,"userSvtId":sid,"userSvtEquipId":eid}]}),
        )?;
        let mut transient = tables.clone();
        support_setup(master, &mut transient, &request, at)?;
        let leader = transient["userSvtLeader"]
            .as_array()
            .context("leaders")?
            .iter()
            .find(|r| r["supportDeckId"] == 1 && r["classId"] == 0)
            .context("recommendation leader")?;
        rows.insert(index,json!({"userId":scope,"idx":index,"questId":record["questId"],"questPhase":record["questPhase"],"adviceMessageIds":messages,"useStatus":0,"userSvtLeaderInfo":leader}));
    }
    tables["userRecommendSupport"] = json!(rows.into_values().collect::<Vec<_>>());
    Ok(())
}
fn appearance(master: &Value, tables: &mut Value, fields: &Fields, _at: i64) -> Result<()> {
    let id = number(fields, "userSvtId")?;
    let scope = tables["userGame"][0]["userId"].clone();
    let original = rows(tables, "userSvt")?
        .iter()
        .find(|r| r["id"] == id && r["userId"] == scope)
        .context("unowned appearance target")?
        .clone();
    let sid = original["svtId"].as_i64().context("svt id")?;
    ensure!(
        tables["battle"].as_array().is_none_or(Vec::is_empty),
        "appearance locked during combat"
    );
    let definition = rows(master, "mstSvt")?
        .iter()
        .find(|r| r["id"] == sid)
        .context("unknown servant")?;
    let craft = definition["type"] == 6;
    ensure!(
        craft || definition["type"] == 1 || sid == 800100 && definition["type"] == 2,
        "appearance target type"
    );
    ensure!(
        original["status"].as_i64().unwrap_or(0) & 4 == 0,
        "unavailable card"
    );
    let collection = rows(tables, "userSvtCollection")?
        .iter()
        .find(|r| r["svtId"] == sid)
        .cloned();
    if !craft {
        ensure!(
            collection.as_ref().is_some_and(|r| r["userId"] == scope
                && r["maxLimitCount"].as_i64() >= original["limitCount"].as_i64()),
            "appearance collection ownership or progress"
        );
    }
    let channels = [
        "dispLimitCount",
        "commandCardLimitCount",
        "iconLimitCount",
        "imageLimitCount",
        "portraitLimitCount",
    ];
    let mut changed = Vec::new();
    let mut after = original.clone();
    for field in [
        "dispLimitCount",
        "commandCardLimitCount",
        "iconLimitCount",
        "imageLimitCount",
        "portraitLimitCount",
        "dispLimitCount2",
        "commandCardLimitCount2",
        "iconLimitCount2",
        "imageLimitCount2",
        "portraitLimitCount2",
        "limitCountSupport",
        "limitCountSupport2",
        "randomLimitCount",
        "randomLimitCount2",
        "randomLimitCountSupport",
        "randomLimitCountSupport2",
        "battleVoice",
        "transformVal",
    ] {
        let val = number(fields, field)?;
        ensure!(val >= 0, "negative appearance");
        if craft || !channels.contains(&field) {
            ensure!(
                original[field] == val,
                "companion appearance setting must preserve saved value"
            );
        } else if original[field] != val {
            changed.push(field);
            ensure!(
                original["transformVal"] == 0 && original["randomLimitCount"] == 0,
                "transform/random selection requires its dedicated adapter"
            );
            if val > 4 {
                ensure!(
                    collection.as_ref().is_some_and(|r| r["costumeIds"]
                        .as_array()
                        .is_some_and(|a| a.contains(&json!(val))))
                        && master["mstSvtCostume"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|r| r["svtId"] == sid && r["id"] == val)),
                    "locked costume"
                );
                for condition in master["mstSvtCostumeRelease"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| r["svtId"] == sid && r["costumeId"] == val && r["releaseType"] == 2)
                {
                    if let Some(field) = match condition["condType"].as_i64() {
                        Some(6) => Some("lv"),
                        Some(7) => Some("limitCount"),
                        _ => None,
                    } {
                        ensure!(
                            condition["condTargetId"] == sid
                                && original[field].as_i64() >= condition["condNum"].as_i64(),
                            "costume instance requirement"
                        );
                    }
                }
            } else {
                let count = original["limitCount"].as_i64().context("ascension count")?;
                let maximum = match count {
                    0 => 1,
                    1 | 2 => 2,
                    3 => 3,
                    4 => {
                        if ["imageLimitCount", "iconLimitCount"].contains(&field) {
                            4
                        } else {
                            3
                        }
                    }
                    _ => count,
                };
                ensure!(val <= maximum, "locked ordinary appearance stage");
            }
        }
        after[field] = json!(val);
    }
    let lock = number(fields, "isLock")?;
    let choice = number(fields, "isChoice")?;
    ensure!(
        [0, 1].contains(&lock) && [0, 1].contains(&choice),
        "invalid selection flag"
    );
    after["status"] =
        json!((original["status"].as_i64().context("card status")? & !17) | lock | (choice << 4));
    let common = number(fields, "svtCommonFlag")?;
    ensure!(
        if craft {
            common == 0
        } else {
            collection
                .as_ref()
                .is_some_and(|r| r["svtCommonFlag"] == common)
        },
        "common flag must preserve saved value"
    );
    for (flag, field) in [
        ("isFavorite", "favoriteUserSvtId"),
        ("isPush", "pushUserSvtId"),
    ] {
        let value = number(fields, flag)?;
        ensure!(
            (if flag == "isPush" { 0 } else { -1 }..=1).contains(&value),
            "invalid favorite flag"
        );
        if craft {
            ensure!(value <= 0, "craft cannot be a favorite servant");
            continue;
        }
        if value == 1 {
            tables["userGame"][0][field] = json!(id);
        } else if value == 0 && tables["userGame"][0][field] == id {
            tables["userGame"][0][field] = json!(0);
        }
    }
    for table in ["userSvtLeader", "userSvtGrand", "userRecommendSupport"] {
        for parent in rows_mut(tables, table)? {
            let row = if table == "userRecommendSupport" {
                parent
                    .get_mut("userSvtLeaderInfo")
                    .context("recommended leader")?
            } else {
                parent
            };
            if row["userSvtId"] == id {
                ensure!(
                    row["userId"] == scope && row["svtId"] == sid,
                    "cached appearance identity differs"
                );
                for field in &changed {
                    if row.get(*field).is_some() {
                        row[*field] = after[*field].clone();
                    }
                }
            }
        }
    }
    *rows_mut(tables, "userSvt")?
        .iter_mut()
        .find(|r| r["id"] == id)
        .context("target")? = after;
    Ok(())
}

// Item 3 is the native inventory balance. Keep the display wallet in the
// same WAL change set even when the originating route only awards an item.
pub(super) fn sync_mana(tables: &mut Value, at: i64) -> Result<()> {
    let mut items = rows(tables, "userItem")?
        .iter()
        .filter(|r| r["itemId"] == 3);
    let Some(item) = items.next() else {
        return Ok(());
    };
    let amount = item["num"].as_i64().context("mana balance")?;
    ensure!(amount >= 0 && items.next().is_none(), "invalid mana ledger");
    let game = rows_mut(tables, "userGame")?
        .first_mut()
        .context("mana owner")?;
    if game["mana"] != amount {
        game["mana"] = json!(amount);
        game["updatedAt"] = json!(at);
    }
    Ok(())
}
#[test]
fn bonus_mana_repairs_only_the_display_wallet_once() -> Result<()> {
    let mut t = json!({"userGame":[{"mana":400}],"userItem":[{"itemId":3,"num":500}]});
    sync_mana(&mut t, 2)?;
    sync_mana(&mut t, 3)?;
    assert_eq!(t["userGame"][0], json!({"mana":500,"updatedAt":2}));
    assert_eq!(t["userItem"][0]["num"], 500);
    Ok(())
}

#[test]
fn permanent_gate_tutorial_requires_its_own_purchase() -> Result<()> {
    let master = json!({"mstEventTutorial":[]});
    let mut t = json!({"userGame":[{"userId":9}],"userShop":[],"userEvent":[]});
    let path = "/tutorial/eventFlagSet";
    let call = |t: &mut Value, event: i64, flag: i64| {
        let mut fields = Fields::new();
        fields.insert("eventId".into(), json!(event));
        fields.insert("flagId".into(), json!(flag));
        edit(&master, t, path, &fields, 99)
    };
    assert!(call(&mut t, 80300, 1).is_err());
    for (user, shop, num) in [(8, 6000438, 1), (9, 6000438, 0), (9, 6000439, 1)] {
        t["userShop"] = json!([{"userId":user,"shopId":shop,"num":num}]);
        assert!(call(&mut t, 80300, 1).is_err());
    }
    t["userShop"] = json!([{"userId":9,"shopId":6000438,"num":1}]);
    assert!(call(&mut t, 80300, 1 + 1).is_err());
    assert!(call(&mut t, 80300 + 1, 1).is_err());
    assert_eq!(t["userEvent"], json!([]));
    call(&mut t, 80300, 1)?;
    let once = t.clone();
    call(&mut t, 80300, 1)?;
    assert_eq!(t, once);
    assert_eq!(t["userEvent"][0]["eventId"], 80300);
    Ok(())
}

#[test]
fn purchased_tutorial_is_scoped_and_preserves_existing_flags() -> Result<()> {
    let master = json!({"mstEventTutorial":[]});
    for (event, shop) in [(80249, 6000312), (80300, 6000438), (80372, 6000657)] {
        let fields = serde_json::from_value(json!({"eventId":event,"flagId":1}))?;
        let mut t = json!({"userGame":[{"userId":9}],"userShop":[{"userId":9,"shopId":shop,"num":1}],"userEvent":[{"userId":8,"eventId":event,"tutorial2":8}]});
        let path = "/tutorial/eventFlagSet";
        assert!(edit(&master, &mut t, path, &fields, 1).is_err());
        t["userEvent"][0]["userId"] = json!(9);
        assert!(edit(&master, &mut t, "/tutorial/eventSet", &fields, 1).is_err());
        t["userShop"][0]["num"] = json!(0);
        assert!(edit(&master, &mut t, path, &fields, 1).is_err());
        t["userShop"][0]["num"] = json!(1);
        edit(&master, &mut t, path, &fields, 1)?;
        assert_eq!(t["userEvent"][0]["tutorial"], 2);
        assert_eq!(t["userEvent"][0]["tutorial2"], 8);
    }
    Ok(())
}

#[test]
fn trial_opening_flag_requires_official_event_and_quest_link() -> Result<()> {
    let master = json!({
        "mstEventTutorial": [],
        "mstEvent": [{"id":80658,"type":12,"startedAt":1798729200_i64,"endedAt":1799985599_i64}],
        "mstQuestGroup": [{"groupId":80658,"questId":quest_catalog::NEW_YEAR_TRIAL}],
        "mstQuest": [{"id":quest_catalog::NEW_YEAR_TRIAL,"type":5}],
    });
    let base = json!({"userGame":[{"userId":9}],"userEvent":[]});
    let fields: Fields = serde_json::from_value(json!({"eventId":80658,"flagId":1}))?;
    let at = 1798730000;
    for (path, event, flag, time) in [
        ("/tutorial/eventSet", 80658, 1, at),
        ("/tutorial/eventFlagSet", 80658, 2, at),
        ("/tutorial/eventFlagSet", 80659, 1, at),
        ("/tutorial/eventFlagSet", 80658, 1, 1799985599),
    ] {
        let mut tables = base.clone();
        let bad: Fields = serde_json::from_value(json!({"eventId":event,"flagId":flag}))?;
        assert!(edit(&master, &mut tables, path, &bad, time).is_err());
        assert_eq!(tables, base);
    }
    let mut missing_link = master.clone();
    missing_link["mstQuestGroup"] = json!([]);
    let mut tables = base.clone();
    assert!(
        edit(
            &missing_link,
            &mut tables,
            "/tutorial/eventFlagSet",
            &fields,
            at
        )
        .is_err()
    );
    edit(&master, &mut tables, "/tutorial/eventFlagSet", &fields, at)?;
    assert_eq!(tables["userEvent"][0]["eventId"], 80658);
    assert_eq!(tables["userEvent"][0]["tutorial"], 2);
    Ok(())
}
