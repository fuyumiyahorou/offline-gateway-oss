use super::*;
use sha2::Digest;
fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}
fn n(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap_or(0)
}
pub fn profile(master: &Value, tables: &Value, at: i64) -> Result<Value> {
    let game = &tables["userGame"][0];
    let mut leaders: Vec<_> = list(tables, "userSvtLeader")
        .filter(|r| n(r, "userSvtId") > 0)
        .cloned()
        .collect();
    let empty = json!({"addSkills":[],"atk":0,"exp":0,"hp":0,"limitCount":0,"lv":0,"skillId1":0,"skillId2":0,"skillId3":0,"skillLv1":0,"skillLv2":0,"skillLv3":0,"svtId":0,"updatedAt":0,"userId":0,"userSvtId":0});
    let missing_command: BTreeSet<_> = leaders
        .iter()
        .filter(|r| r.get("commandCardParam").is_none())
        .map(|r| n(r, "userSvtId"))
        .collect();
    for leader in &mut leaders {
        if let Some(owned) = list(tables, "userSvt").find(|s| s["id"] == leader["userSvtId"]) {
            for field in [
                "lv",
                "exp",
                "hp",
                "atk",
                "limitCount",
                "exceedCount",
                "adjustHp",
                "adjustAtk",
                "dispLimitCount",
                "imageLimitCount",
                "commandCardLimitCount",
                "iconLimitCount",
                "portraitLimitCount",
                "battleVoice",
            ] {
                leader[field] = owned.get(field).cloned().unwrap_or(json!(0));
            }
            leader["treasureDeviceLv"] = owned["treasureDeviceLv1"].clone();
        }
        for (field, value) in [
            ("afterTransformSvtInfo", Value::Null),
            ("transformVal", json!(0)),
            ("randomLimitCountTargets", json!([])),
            ("commandCode", json!([])),
            ("commandCardParam", json!([])),
            ("script", json!({})),
            ("eventSvtPoint", json!(0)),
            ("imagePartsGroupInfo", json!([])),
            ("appendPassiveSkill", json!([])),
            ("grandSvt", json!(0)),
            ("classPassive", json!([])),
            ("skillId1", json!(0)),
            ("skillId2", json!(0)),
            ("skillId3", json!(0)),
            ("treasureDeviceId", json!(0)),
            ("equipTarget1", empty.clone()),
            ("equipTarget2", empty.clone()),
            ("equipTarget3", empty.clone()),
        ] {
            if leader.get(field).is_none() {
                leader[field] = value;
            }
        }
    }
    for leader in &mut leaders {
        if missing_command.contains(&n(leader, "userSvtId")) {
            leader
                .as_object_mut()
                .context("leader")?
                .remove("commandCardParam");
        }
        support_projection::decorate(master, tables, leader, at)?;
    }
    let mut recommendations = tables
        .get("userRecommendSupport")
        .cloned()
        .unwrap_or(json!([]));
    for row in recommendations.as_array_mut().context("recommendations")? {
        support_projection::decorate(
            master,
            tables,
            row.get_mut("userSvtLeaderInfo")
                .context("recommended leader")?,
            at,
        )?;
    }
    let available: BTreeSet<_> = leaders.iter().map(|r| n(r, "supportDeckId")).collect();
    let decks = |fixed: &str, default: &str| {
        let selected: Vec<_> = list(game, fixed)
            .filter_map(Value::as_i64)
            .filter(|v| *v > 0)
            .collect();
        if !selected.is_empty() {
            selected
        } else {
            let preferred = n(game, default).max(1);
            vec![if available.is_empty() || available.contains(&preferred) {
                preferred
            } else {
                *available.first().unwrap_or(&1)
            }]
        }
    };
    let main = decks("fixMainSupportDeckIds", "mainSupportDeckId");
    let event = decks("fixEventSupportDeckIds", "eventSupportDeckId");
    let normalized = json!({"userClassBoard":tables.get("userClassBoard").cloned().unwrap_or(json!([])),"userSvtGrand":tables.get("userSvtGrand").cloned().unwrap_or(json!([]))});
    let tables = &normalized;
    Ok(
        json!({"userId":game["userId"],"userName":game["name"],"userLv":game["lv"],"friendCode":game["friendCode"],"tutorial1":game["tutorial1"],"tutorial2":game["tutorial2"],"message":game["message"],"pushUserSvtId":game["pushUserSvtId"],"userSvtLeaderHash":leaders.iter().filter(|r|main.contains(&n(r,"supportDeckId"))).collect::<Vec<_>>(),"eventUserSvtLeaderHash":leaders.iter().filter(|r|event.contains(&n(r,"supportDeckId"))).collect::<Vec<_>>(),"userRecommendSupportHash":recommendations,"mainSupportDeckIds":main,"eventSupportDeckIds":event,"userClassBoardInfo":tables["userClassBoard"],"followerClassStatistics":[],"userSvtGrandHash":tables["userSvtGrand"]}),
    )
}
pub fn read(
    master: &Value,
    slots: &[Slot],
    index: usize,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    let tables = &slots[index].tables;
    let scope = slots[index].identity.user_id;
    if path == "/friend/top" || path == "/profile/top" {
        return client_read_contracts::profiles(master, slots, index, path, fields, at);
    }
    client_read_contracts::support_fields(fields)?;
    let friends: BTreeSet<_> = list(tables, "tblFriend")
        .filter(|r| n(r, "status") == 3)
        .map(|r| {
            if r["userId"] == scope {
                n(r, "friendId")
            } else {
                n(r, "userId")
            }
        })
        .collect();
    let quest = number(fields, "questId")?;
    let phase = number(fields, "questPhase")?;
    let source = quest_catalog::source(quest);
    let q = list(master, "mstQuest")
        .find(|r| r["id"] == source)
        .context("unknown support quest")?;
    let p = list(master, "mstQuestPhase")
        .find(|r| r["questId"] == source && r["phase"] == phase)
        .context("unknown support phase")?;
    let detail = list(master, "mstQuestPhaseDetail")
        .find(|r| r["questId"] == source && r["phase"] == phase)
        .unwrap_or(q);
    let allowed = historical::ordinary_support(
        master,
        source,
        phase,
        p["isNpcOnly"].as_bool().unwrap_or(false),
        n(detail, "flag"),
    );
    let recommended = path == "/follower/recommendSupportList";
    let mapped = list(master, "mstRecommendSupportQuest")
        .find(|r| r["questId"] == quest && r["questPhase"] == phase && n(r, "baseQuestId") > 0);
    let key = mapped.map_or((quest, phase), |r| {
        (n(r, "baseQuestId"), n(r, "baseQuestPhase"))
    });
    let mut followers = Vec::new();
    if allowed {
        for other in slots.iter().filter(|s| s.identity.user_id != scope) {
            let mut profile = profile(master, &other.tables, at)?;
            if recommended {
                let selected = list(&profile, "userRecommendSupportHash")
                    .filter(|r| r["questId"] == key.0 && r["questPhase"] == key.1)
                    .min_by_key(|r| n(r, "idx"))
                    .cloned();
                let Some(mut selected) = selected else {
                    continue;
                };
                if selected.get("useStatus").is_none() {
                    selected["useStatus"] = json!(0);
                }
                profile["userRecommendSupportHash"] = json!([selected]);
            } else if list(&profile, "userSvtLeaderHash").next().is_none()
                && list(&profile, "eventUserSvtLeaderHash").next().is_none()
            {
                continue;
            }
            if metadata(&other.hot, "a25:support")?.is_none() {
                profile
                    .as_object_mut()
                    .context("profile")?
                    .remove("friendCode");
            }
            for (key, value) in [
                (
                    "type",
                    json!(if friends.contains(&(other.identity.user_id as i64)) {
                        1
                    } else {
                        2
                    }),
                ),
                ("npcFollowerSvtId", json!(0)),
                ("npcInitIdx", json!(0)),
                ("isMySvtOrNpc", json!(false)),
                ("isFixedNpc", json!(false)),
                ("imageSvtId", json!(0)),
            ] {
                profile[key] = value;
            }
            followers.push(profile);
        }
    }
    if recommended {
        return client_read_contracts::support_packet(
            tables,
            json!({"userRecommendFollower":if followers.is_empty(){json!([])}else{json!([{"userId":scope,"expireAt":at+300,"followerInfo":followers}])}}),
            true,
            at,
        );
    }
    let wrappers: Vec<_> = list(master, "npcFollower")
        .filter(|r| {
            r["questId"] == quest
                && r["questPhase"] == phase
                && n(r, "openedAt") <= at
                && (n(r, "closedAt") <= 0 || n(r, "closedAt") >= at)
        })
        .cloned()
        .collect();
    let mut admitted = Vec::new();
    for wrapper in wrappers {
        if npc_release::evaluate(master, tables, &wrapper, at)? {
            admitted.push(wrapper);
        }
    }
    let mut wrappers = admitted;
    expose_retired_npcs(master, quest, phase, &mut wrappers);
    let fallback = wrappers.is_empty()
        && ((allowed && ((quest, phase) == (1000003, 1) || followers.is_empty()))
            || (p["isNpcOnly"] == true && history_guest(master, quest, phase)));
    if fallback {
        wrappers.push(guest_wrapper(master, quest, phase)?);
    }
    let ids: BTreeSet<_> = wrappers.iter().map(|r| n(r, "leaderSvtId")).collect();
    let equipment: BTreeSet<_> = wrappers
        .iter()
        .flat_map(|r| list(r, "svtEquipIds"))
        .filter_map(Value::as_i64)
        .collect();
    let definitions: Vec<_> = list(master, "npcSvtFollower")
        .filter(|r| ids.contains(&n(r, "id")))
        .map(|r| {
            let mut r = r.clone();
            if fallback {
                r["name"] = json!("[OFFLINE] Guest");
            }
            r
        })
        .collect();
    // An empty account list contains only quest-scoped NPCs. Reusing it
    // prevents the next quest from requesting its own guest.
    let expires = if followers.is_empty() { at } else { at + 300 };
    let mut result = client_read_contracts::support_packet(tables, json!({}), false, at)?;
    result["cache"]["updated"] = json!({"userFollower":[{"userId":scope,"isDelete":false,"expireAt":expires,"followerInfo":followers}],"npcFollower":wrappers,"npcSvtFollower":definitions,"npcSvtEquip":list(master,"npcSvtEquip").filter(|r|equipment.contains(&n(r,"id"))).collect::<Vec<_>>()});
    Ok(result)
}

// The menu and a cold resume must identify the same offline NPC.
pub(super) fn guest_wrapper(master: &Value, quest: i64, phase: i64) -> Result<Value> {
    let id = if (quest, phase) == (1000003, 1) {
        900000003
    } else {
        1_000_000_000
            + i64::from(u32::from_be_bytes(
                sha2::Sha256::digest(format!("{quest}/{phase}").as_bytes())[..4].try_into()?,
            )) % 1_000_000_000
    };
    ensure!(
        !list(master, "npcFollower").any(|r| r["id"] == id),
        "fallback NPC wrapper collides with master"
    );
    Ok(
        json!({"svtEquipIds":[],"id":id,"questId":quest,"questPhase":phase,"priority":0,"leaderSvtId":1,"flag":0,"npcScript":"{}","openedAt":0,"closedAt":0}),
    )
}

// Fixed actors are no longer placed by an event deck in a retired
// formation. Expose them as selectable NPCs only after release checks.
// Never alter the separate treasure-device flags on actor definitions.
fn expose_retired_npcs(master: &Value, quest: i64, phase: i64, wrappers: &mut [Value]) {
    if wrappers.is_empty()
        || !wrappers.iter().all(|r| r["flag"] == 4)
        || !retired_combat(master, quest, phase)
    {
        return;
    }
    for row in wrappers {
        row["flag"] = json!(0);
    }
}

#[test]
fn retired_fixed_support_is_selectable_only_in_archived_combat() {
    let m = json!({"_history":[{"tier":"T3","quests":[{"id":17,"combat":[2]}]}]});
    let mut rows = vec![json!({"id":1000,"flag":4,"leaderSvtId":12}); 6];
    expose_retired_npcs(&m, 17, 1, &mut rows);
    assert!(rows.iter().all(|r| r["flag"] == 4));
    expose_retired_npcs(&m, 17, 2, &mut rows);
    assert!(
        rows.iter()
            .all(|r| r["flag"] == 0 && r["leaderSvtId"] == 12)
    );
}

// The offline T3/T4 projection retires timed event decks. Only a phase
// without any source wrapper may use the offline guest in an NPC-only menu.
// A locked, expired or conditionally hidden NPC is not an empty source.
fn retired_combat(master: &Value, quest: i64, phase: i64) -> bool {
    historical::family(master, quest).is_some_and(|family| {
        matches!(family["tier"].as_str(), Some("T3" | "T4"))
            && list(family, "quests")
                .any(|r| r["id"] == quest && list(r, "combat").any(|p| *p == phase))
    })
}
fn history_guest(master: &Value, quest: i64, phase: i64) -> bool {
    retired_combat(master, quest, phase)
        && !list(master, "npcFollower").any(|r| r["questId"] == quest && r["questPhase"] == phase)
}

#[cfg(test)]
mod history_guest_tests {
    use super::*;

    #[test]
    fn guest_requires_empty_projected_combat_phase() {
        let mut master = json!({"_history":[{"tier":"T3","quests":[{"id":17,"combat":[2]}]}],
            "npcFollower":[{"questId":17,"questPhase":1}]});
        assert!(history_guest(&master, 17, 2));
        assert!(!history_guest(&master, 17, 3));
        assert!(!history_guest(&master, 18, 2));
        master["npcFollower"][0]["questPhase"] = json!(2);
        assert!(!history_guest(&master, 17, 2));
        master["npcFollower"] = json!([]);
        master["_history"][0]["tier"] = json!("T1");
        assert!(!history_guest(&master, 17, 2));
    }
}
