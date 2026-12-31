//! Native combat runs on a disposable copy. Only the frozen encounter lives in the pack store.
use super::*;
pub(super) fn owns(id: i64) -> bool {
    (803_000_000_000_000..804_000_000_000_000).contains(&id)
}
pub(super) fn fixed(master: &Value, q: u32, b: &story_dlc::Battle) -> Result<Vec<(i64, Value)>> {
    let wrappers = rows(master, "npcFollower")?;
    b.npcs
        .iter()
        .map(|n| {
            let pos = i64::from(n.slot);
            let w = wrappers
                .iter()
                .find(|w| w["questId"] == q && w["questPhase"] == 1 && w["id"] == 999 + pos)
                .context("missing fixed guest")?;
            Ok((pos, w.clone()))
        })
        .collect()
}

pub(super) fn support_menu(
    payload: &mut Value,
    q: u32,
    battle: &story_dlc::Battle,
    overlay: &Value,
    user: u64,
    at: i64,
) -> Result<()> {
    let (_, mut wrapper) = fixed(overlay, q, battle)?
        .into_iter()
        .next()
        .context("locked encounter has no NPC support")?;
    let leader = wrapper["leaderSvtId"]
        .as_i64()
        .context("fixed NPC leader")?;
    let definition = rows(overlay, "npcSvtFollower")?
        .iter()
        .find(|r| r["id"] == leader)
        .context("fixed NPC support definition")?
        .clone();
    let equip_ids: BTreeSet<_> = rows(&wrapper, "svtEquipIds")?
        .iter()
        .filter_map(Value::as_i64)
        .collect();
    let equipment: Vec<_> = overlay
        .get("npcSvtEquip")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|r| r["id"].as_i64().is_some_and(|id| equip_ids.contains(&id)))
        .cloned()
        .collect();
    // Fixed event-deck NPCs use flag 4 in the master. The native support
    // selector only renders selectable wrappers, so expose this exact actor
    // as a quest-scoped menu choice without admitting any owned support.
    wrapper["flag"] = json!(0);
    let updated = &mut payload["cache"]["updated"];
    updated["userFollower"] = json!([{"userId":user,"isDelete":false,
                                      "expireAt":at+300,"followerInfo":[]}]);
    updated["npcFollower"] = json!([wrapper]);
    updated["npcSvtFollower"] = json!([definition]);
    updated["npcSvtEquip"] = json!(equipment);
    Ok(())
}

pub(super) fn locked_event(
    fields: &Fields,
    q: u32,
    b: &story_dlc::Battle,
    overlay: &Value,
) -> Result<Value> {
    let req = event_party::decode(fields)?;
    ensure!(
        req.key == (i64::from(q), 1) && req.event == 0,
        "wrong event deck"
    );
    let roster = fixed(overlay, q, b)?;
    let mut seen = BTreeSet::new();
    for slot in rows(&req.deck, "svts")? {
        let pos = slot["id"].as_i64().context("slot")?;
        ensure!(
            (1..=6).contains(&pos)
                && seen.insert(pos)
                && slot["initPos"] == pos
                && slot["userSvtId"] == 0
                && rows(slot, "userSvtEquipIds")?.iter().all(|i| *i == 0)
                && slot["equipTarget2SkillChange"] == 0,
            "owned or reordered card in locked party"
        );
        let guest = roster.iter().find(|(p, _)| *p == pos);
        let hint = &slot["npcFollowerSvtId"];
        ensure!(
            *hint == 0 || guest.is_some_and(|(_, w)| w["leaderSvtId"] == *hint),
            "foreign guest"
        );
        ensure!(
            slot["svtId"] == 0
                || b.npcs
                    .iter()
                    .any(|n| i64::from(n.slot) == pos && slot["svtId"] == n.svt_id),
            "foreign definition"
        );
        ensure!(
            rows(slot, "svtEquipIds")?.iter().all(|v| *v == 0)
                || guest.is_some_and(|(_, w)| w["svtEquipIds"] == slot["svtEquipIds"]),
            "foreign equipment"
        );
        ensure!(
            slot["isFollowerSvt"] == false || guest.is_some(),
            "free support"
        );
    }
    Ok(req.deck)
}

fn locked_setup(fields: &Fields, fixed_support_id: i64) -> Result<()> {
    battle_engine::validate(fields)?;
    let follower_id = number(fields, "followerId")?;
    let follower_type = number(fields, "followerType")?;
    ensure!(
        ((follower_id == 0 && matches!(follower_type, -1 | 0))
            || (follower_id == fixed_support_id && follower_type == 3))
            && number(fields, "followerSupportDeckId")? == 0
            && number(fields, "followerClassId")? == 0,
        "external follower in locked party"
    );
    Ok(())
}

pub(super) fn waves(master: &Value, battle: &mut Value, b: &story_dlc::Battle) -> Result<()> {
    let info = &battle["battleInfo"];
    let prototype = &info["enemyDeck"][0];
    let slot = &prototype["svts"][0];
    let base = rows(info, "userSvt")?
        .iter()
        .find(|a| a["id"] == slot["userSvtId"])
        .context("missing enemy template")?;
    let mut actors = vec![];
    let mut decks = vec![];
    for wave in &b.waves {
        let mut deck = prototype.clone();
        deck["svts"] = json!([]);
        for (i, e) in wave.iter().enumerate() {
            let svt = rows(master, "mstSvt")?
                .iter()
                .find(|r| r["id"] == e.svt_id)
                .context("unknown enemy")?;
            ensure!(
                rows(master, "mstClass")?
                    .iter()
                    .any(|c| c["id"] == e.class_id),
                "enemy class"
            );
            for skill in e.skill_ids.into_iter().filter(|id| *id > 0) {
                ensure!(
                    rows(master, "mstSkill")?.iter().any(|r| r["id"] == skill),
                    "enemy skill"
                );
            }
            ensure!(
                e.np_id == 0
                    || rows(master, "mstTreasureDevice")?
                        .iter()
                        .any(|r| r["id"] == e.np_id),
                "enemy NP"
            );
            let id = actors.len() + 1;
            let mut actor = base.clone();
            let data = json!({"id":id,"svtId":e.svt_id,"hp":e.hp,"atk":e.atk,"lv":e.level,"npcSvtClassId":e.class_id,"aiId":e.ai_id,"treasureDeviceId":e.np_id,"treasureDeviceLv":e.np_level,"individuality":svt["individuality"],"classPassive":svt["classPassive"],"deathRate":svt["deathRate"],"enemyScript":{}});
            actor
                .as_object_mut()
                .context("enemy")?
                .extend(data.as_object().unwrap().clone());
            for j in 0..3 {
                actor[format!("skillId{}", j + 1)] = json!(e.skill_ids[j]);
                actor[format!("skillLv{}", j + 1)] = json!(e.skill_levels[j]);
            }
            actors.push(actor);
            let mut member = slot.clone();
            member["id"] = json!(i + 1);
            member["npcId"] = json!(id);
            member["userSvtId"] = json!(id);
            member["name"] = svt["battleName"].clone();
            member["dropInfos"] = json!([]);
            member["enemyScript"] = json!({});
            rows_mut(&mut deck, "svts")?.push(member);
        }
        decks.push(deck);
    }
    let definition = json!({"quest_id":battle["questId"],"phase":1,"enemies":actors,"decks":decks});
    *battle = battle_components::populate_ordinary(
        battle,
        &definition,
        &json!({"flag":battle["questFlag"]}),
    )?;
    Ok(())
}

impl Gateway {
    pub(super) fn dlc_setup(
        &mut self,
        lib: &story_dlc::Library,
        index: usize,
        q: u32,
        fields: &Fields,
        at: i64,
    ) -> Result<Value> {
        let slot = &self.slots[index];
        let user = slot.identity.user_id;
        let engine = self
            .battle_engine
            .as_ref()
            .context("missing battle engine")?;
        let key = text(fields, "idempotencyKey")?;
        ensure!(
            (1..=128).contains(&key.len()) && number(fields, "questPhase")? == 1,
            "invalid encounter"
        );
        let locked = lib
            .battle(q)
            .filter(|b| b.locked())
            .map(|b| -> Result<_> {
                Ok((b, lib.source(q).context("missing fixed encounter source")?))
            })
            .transpose()?;
        let mut normalized;
        let fields = if let Some((battle, _)) = locked {
            let fixed_support_id = fixed(
                &self
                    .pack
                    .as_ref()
                    .context("missing DLC support pack")?
                    .native_rows,
                q,
                battle,
            )?
            .first()
            .context("missing fixed support")?
            .1["id"]
                .as_i64()
                .context("fixed support id")?;
            locked_setup(fields, fixed_support_id)?;
            normalized = fields.clone();
            normalized.insert("followerType".into(), json!(0));
            normalized.insert("followerId".into(), json!(0));
            &normalized
        } else {
            fields
        };
        let build = |plan: Option<story_dlc::Encounter>| -> Result<_> {
            let mut shadow = slot.tables.clone();
            let mut counters = slot.counters.clone();
            counters.insert(
                "tutorial:battle_id".into(),
                1_000_000_000_000 + economy_rules::random_below(999_999_999_999)? as i64,
            );
            let selection = if locked.is_some() {
                None
            } else {
                battle_support::select(
                    &self.master,
                    &self.slots,
                    index,
                    fields,
                    at,
                    self.config.business.economy == "offline_boosted",
                )?
            };
            let seed = economy_rules::random_below(i32::MAX as u64)? as i64 + 1;
            let mut request = fields.clone();
            if plan.is_some() {
                shadow = corridor::shadow(user);
                request.insert("activeDeckId".into(), json!(1));
                counters.retain(|key, _| key == "tutorial:battle_id");
                request.insert("userEquipId".into(), json!(0));
            }
            engine.setup_source(
                &self.master,
                &mut shadow,
                &mut counters,
                battle_engine::Setup {
                    fields: &request,
                    at,
                    seed,
                    selection: selection.as_ref(),
                },
                None,
                locked.map(|(b, source)| (q, b, source)),
            )?;
            let battle = &mut shadow["battle"][0];
            battle["questId"] = json!(q);
            if let Some(plan) = plan {
                corridor::configure(battle, &plan)?;
            }
            let frozen = json!({"battle":battle,"selection":selection});
            Ok(rmp_serde::from_slice(&rmp_serde::to_vec_named(&frozen)?)?)
        };
        let snapshot = if lib.is_corridor(q) {
            lib.start_corridor(user, q, |plan| build(Some(plan)))?
        } else {
            lib.start_battle(user, q, key, || build(None))?
        };
        let frozen = serde_json::to_value(snapshot)?;
        let mut payload = packet(
            "battle_setup",
            json!({}),
            json!({"battle":[frozen["battle"]]}),
            at,
        );
        self.battle_names.project(
            &mut payload,
            &self.config,
            &self.master,
            &self.master_sha256,
        )?;
        if !frozen["selection"].is_null()
            && let Some((selected, code)) = battle_support::projection(&self.master, &frozen, at)?
        {
            battle_support::project(&mut payload, &selected, &code)?;
        }
        Ok(payload)
    }
    pub(super) fn dlc_result(
        &self,
        lib: &story_dlc::Library,
        index: usize,
        report: &Value,
        at: i64,
    ) -> Result<Value> {
        let slot = &self.slots[index];
        let user = slot.identity.user_id;
        let mut shadow = slot.tables.clone();
        shadow["userQuest"] = dlc_quests(lib, user, &slot.tables, at)?;
        let engine = self
            .battle_engine
            .as_ref()
            .context("missing battle engine")?;
        let mut success = Value::Null;
        lib.settle_battle(
            user,
            report["battleId"].as_i64().context("battle identity")?,
            report["battleResult"] == 1,
            |frozen| {
                let frozen = serde_json::to_value(frozen)?;
                let battle = &frozen["battle"];
                // A corridor release marker is not a played quest. Supply the
                // selected row only to the native result snapshot consumer.
                let corridor=battle["questId"].as_u64().and_then(|v|u32::try_from(v).ok()).is_some_and(|q|lib.is_corridor(q));
                if corridor {
                    rows_mut(&mut shadow,"userQuest")?.push(json!({"userId":user,"questId":battle["questId"],"questPhase":0,"clearNum":0,"challengeNum":0,"status":0,"isNew":false,"isEternalOpen":false,"expireAt":0,"createdAt":at,"updatedAt":at,"lastStartedAt":at}));
                }
                shadow["battle"] = json!([battle]);
                success = engine.snapshot(&shadow, report)?;
                shadow["battle"] = json!([]);
                battle_snapshot::project(&mut success, &shadow, battle)?;
                if corridor{
                    // There are no owned participants eligible for bond or EXP.
                    success["myDeck"]["svts"]=json!([]);
                    success["oldUserSvt"]=json!([]);
                    success["oldUserSvtCollection"]=json!([]);
                }
                Ok(())
            },
        )?;
        let quests = dlc_quests(lib, user, &slot.tables, at)?;
        Ok(packet(
            "battle_result",
            success,
            json!({"battle":[],"userQuest":quests}),
            at,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encounter() -> Result<story_dlc::Battle> {
        let enemy = json!({"svt_id":81,"level":10,"hp":200,"atk":25,"class_id":9,"skill_ids":[6,0,0],"skill_levels":[2,0,0],"np_id":0,"np_level":0,"ai_id":1});
        Ok(serde_json::from_str(&json!({"name":"Tower","hp":1,"source_quest":19,"party_mode":"locked_npc_only","npcs":[{"slot":1,"svt_id":71,"level":12,"hp":500,"atk":90,"ascension":1,"skill_ids":[7,0,0],"skill_levels":[1,0,0],"np_id":8,"np_level":2}],"waves":[[enemy],[enemy,enemy]]}).to_string())?)
    }
    #[test]
    fn both_setup_routes_reject_owned_cards_in_all_six_positions() -> Result<()> {
        let b = encounter()?;
        let overlay =
            json!({"npcFollower":[{"questId":77,"questPhase":1,"id":1000,"leaderSvtId":10}]});
        let slots:Vec<_>=(1..=6).map(|id|json!({"id":id,"initPos":id,"userSvtId":0,"svtId":0,"userSvtEquipIds":[],"svtEquipIds":[],"isFollowerSvt":id==1,"npcFollowerSvtId":if id==1{10}else{0},"equipTarget2SkillChange":0})).collect();
        let deck = json!({"svts":slots,"userEquipId":1,"waveSvts":[]});
        let encoded = |v: &Value| -> Result<Value> {
            Ok(json!(STANDARD.encode(lsg_crypto_codec::msgpack_encode(v)?)))
        };
        let mut event = json!({"questId":77,"phase":1,"eventId":0,"restartWave":0,"deckInfo":encoded(&deck)?,"grandSvtInfo":encoded(&json!([]))?});
        locked_event(event.as_object().unwrap(), 77, &b, &overlay)?;
        let mut setup = Fields::new();
        for k in battle_engine::SCALARS {
            setup.insert((*k).into(), json!(0));
        }
        for k in battle_engine::LISTS {
            setup.insert((*k).into(), json!([]));
        }
        for k in battle_engine::MAPS {
            setup.insert((*k).into(), json!({}));
        }
        setup.insert("questId".into(), json!(77));
        setup.insert("questPhase".into(), json!(1));
        locked_setup(&setup, 1000)?;
        setup.insert("followerId".into(), json!(1000));
        setup.insert("followerType".into(), json!(3));
        locked_setup(&setup, 1000)?;
        setup.insert("followerId".into(), json!(1001));
        assert!(locked_setup(&setup, 1000).is_err());
        setup.insert("followerId".into(), json!(1000));
        for i in 0..6 {
            let mut forged = deck.clone();
            forged["svts"][i]["userSvtId"] = json!(42);
            event["deckInfo"] = encoded(&forged)?;
            assert!(locked_event(event.as_object().unwrap(), 77, &b, &overlay).is_err());
            let mut request = setup.clone();
            request.insert("deckInfo".into(), event["deckInfo"].clone());
            assert!(locked_setup(&request, 1000).is_err());
        }
        setup.insert("userSvtId".into(), json!(42));
        assert!(locked_setup(&setup, 1000).is_err());
        Ok(())
    }
    #[test]
    fn multiple_waves_replace_source_and_preserve_guest() -> Result<()> {
        let mut battle = json!({"questId":77,"questFlag":0,"battleInfo":{"myDeck":{"svts":[{"userSvtId":1,"uniqueId":1,"userSvtEquipIds":[]}]},"userSvt":[{"id":1,"svtId":71},{"id":22,"svtId":91}],"enemyDeck":[{"svts":[{"userSvtId":22}]}],"raidInfo":null,"startRaidInfo":null,"superBossInfo":null}});
        let master = json!({"mstSvt":[{"id":81,"battleName":"Cloud","individuality":[],"classPassive":[],"deathRate":3}],"mstClass":[{"id":9}],"mstSkill":[{"id":6}]});
        waves(&master, &mut battle, &encounter()?)?;
        let info = &battle["battleInfo"];
        assert_eq!(info["userSvt"][0]["svtId"], 71);
        assert_eq!(rows(info, "userSvt")?.len(), 4);
        assert_eq!(info["enemyDeck"][1]["svts"][1]["uniqueId"], 4);
        for a in &rows(info, "userSvt")?[1..] {
            assert!(
                a["id"] != 1
                    && a["svtId"] == 81
                    && a["npcSvtClassId"] == 9
                    && a["skillId1"] == 6
                    && a["skillLv1"] == 2
                    && a["hp"] == 200
                    && a["atk"] == 25
            );
        }
        Ok(())
    }
}
