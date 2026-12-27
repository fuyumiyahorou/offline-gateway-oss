//! Saved historical formations are account-owned, but NPCs are resolved anew
//! for each phase. Two phases can share a deck number and use different actors.
use super::*;

use super::mixed::Formation;

fn number_for(master: &Value, (q, p): (i64, i64)) -> Result<Option<i64>> {
    let Some(family) = historical::family(master, q) else {
        return Ok(None);
    };
    if matches!(family["tier"].as_str(), Some("T3" | "T4"))
        || !rows(family, "quests")?.iter().any(|r| {
            r["id"] == q
                && r["combat"]
                    .as_array()
                    .is_some_and(|v| v.contains(&json!(p)))
        })
    {
        return Ok(None);
    }
    let phase = rows(master, "mstQuestPhase")?
        .iter()
        .find(|r| r["questId"] == q && r["phase"] == p)
        .context("history formation phase")?;
    let detail = rows(master, "mstQuestPhaseDetail")?
        .iter()
        .find(|r| r["questId"] == q && r["phase"] == p);
    let flag = detail
        .or_else(|| rows(master, "mstQuest").ok()?.iter().find(|r| r["id"] == q))
        .and_then(|r| r["flag"].as_i64())
        .unwrap_or(0);
    // The archived client removes event scripts on token-based stages.
    // A remaining event-deck flag still opens the editor.
    if flag & (1 << 24) == 0 && family.get("tokens").is_some() {
        return Ok(None);
    }
    // Token exchanges strip useEventDeckNo from the client phase. The
    // gateway isolates each saved row by quest instead of using the
    // original shared event deck. Keep the raw number for intact scripts.
    if family["tokens"].as_array().is_some_and(|v| !v.is_empty()) {
        return Ok(Some(q));
    }
    let number = phase["script"]["useEventDeckNo"].as_i64().unwrap_or(0);
    Ok(if number > 0 {
        Some(number)
    } else if flag & (1 << 24) != 0 {
        Some(q)
    } else {
        None
    })
}

// Some NPC-only stages skip the edit screen entirely. Keep all of the
// phase's fixed actors, including a lone NPC without an explicit slot.
fn automatic(master: &Value, t: &Value, (q, p): (i64, i64), at: i64) -> Result<Option<Formation>> {
    if historical::ordinary_support(master, q, p, true, 0)
        || !rows(master, "mstQuestPhase")?
            .iter()
            .any(|r| r["questId"] == q && r["phase"] == p && r["isNpcOnly"] == true)
    {
        return Ok(None);
    }
    let wrappers: Vec<_> = rows(master, "npcFollower")?
        .iter()
        .filter(|r| r["questId"] == q && r["questPhase"] == p)
        .collect();
    if wrappers.is_empty() || wrappers.iter().any(|r| r["flag"] != 4) {
        return Ok(None);
    }
    let mut fixed = Vec::new();
    let mut positions = BTreeSet::new();
    for w in &wrappers {
        let pos = battle_npc::script(&w["npcScript"])?["eventDeckIndex"]
            .as_i64()
            .unwrap_or(if wrappers.len() == 1 { 1 } else { 0 });
        ensure!(
            (1..=6).contains(&pos)
                && positions.insert(pos)
                && npc_release::evaluate(master, t, w, at)?,
            "invalid automatic history NPC"
        );
        fixed.push((pos, (*w).clone()));
    }
    let active = rows(t, "userDeck")?
        .iter()
        .find(|r| r["id"] == t["userGame"][0]["activeDeckId"])
        .context("history deck owner")?;
    let deck = json!({"svts":[],"waveSvts":[],"userEquipId":active["deckInfo"]["userEquipId"]});
    Ok(Some(Formation { deck, fixed }))
}
fn resolve(
    master: &Value,
    t: &Value,
    (q, p): (i64, i64),
    saved: &Value,
    at: i64,
) -> Result<Formation> {
    let phase = rows(master, "mstQuestPhase")?
        .iter()
        .find(|r| r["questId"] == q && r["phase"] == p)
        .context("history party phase")?;
    let infinite = phase["script"]["isInfinityCost"] == 1;
    let formation = mixed::resolve(master, t, (q, p), saved, at)?;
    let mut carrier = rows(t, "userDeck")?
        .iter()
        .find(|r| r["id"] == t["userGame"][0]["activeDeckId"])
        .context("history deck owner")?
        .clone();
    carrier["deckInfo"] = formation.deck.clone();
    account::validate_event_carrier(master, t, &carrier, formation.has_npcs(), infinite)?;
    Ok(formation)
}

pub(in crate::business) fn save(
    master: &Value,
    t: &mut Value,
    req: &Request,
    at: i64,
) -> Result<Value> {
    let no = number_for(master, req.key)?.context("no historical formation for this phase")?;
    ensure!(req.event == 0, "history gate event id");
    historical::admit(master, t, req.key.0, req.key.1)?;
    resolve(master, t, req.key, &req.deck, at)?;
    store_owned(t, req, no, integer(&t["userGame"][0], "userId")?)
}

pub(in crate::business) fn load(
    master: &Value,
    t: &Value,
    key: (i64, i64),
    at: i64,
) -> Result<Option<Formation>> {
    let Some(no) = number_for(master, key)? else {
        return automatic(master, t, key, at);
    };
    let mut entries = rows(t, "userEventDeck")?.iter().filter(|r| {
        r["eventId"] == 0 && r["deckNo"] == no && r["userId"] == t["userGame"][0]["userId"]
    });
    let Some(row) = entries.next() else {
        return automatic(master, t, key, at);
    };
    ensure!(entries.next().is_none(), "duplicate historical formation");
    resolve(master, t, key, &row["deckInfo"], at).map(Some)
}

impl Formation {
    // A saved event party can repeat its last guest wrapper in the
    // otherwise empty support selector. It is not an additional actor.
    pub(in crate::business) fn matches_guest_hint(&self, fields: &Fields) -> bool {
        ["followerType", "followerSupportDeckId", "followerClassId"]
            .iter()
            .all(|k| fields.get(k) == Some(&json!(0)))
            && fields
                .get("followerId")
                .and_then(Value::as_i64)
                .is_some_and(|id| {
                    id > 0
                        && self
                            .fixed
                            .iter()
                            .any(|(_, w)| w["id"] == id && w["flag"] == 2)
                })
    }

    pub(in crate::business) fn has_npcs(&self) -> bool {
        !self.fixed.is_empty()
    }

    pub(in crate::business) fn build(
        mut self,
        master: &Value,
        t: &Value,
        template: &Value,
        at: i64,
        selection: Option<&Value>,
        pin: &str,
    ) -> Result<Value> {
        let owned = rows(&self.deck, "svts")?
            .iter()
            .any(|r| r["userSvtId"] != 0);
        let selected = self.bind(selection)?;
        let mut fragment = if owned {
            battle_party::Party::new(master, pin).native_with_deck(
                template,
                t,
                at,
                selected,
                Some(&self.deck),
            )?
        } else {
            ensure!(selected.is_none(), "NPC-only historical formation");
            json!({"userSvt":[],"myDeck":{"svts":[],"userEquipId":self.deck["userEquipId"],"waveSvts":[]},"userEquipId":self.deck["userEquipId"]})
        };
        battle_extended::attach_fixed(
            master,
            t,
            template,
            &mut fragment,
            at,
            pin,
            self.fixed,
            vec![],
        )?;
        Ok(fragment)
    }
}
pub(in crate::business) fn editor_row(
    master: &Value,
    t: &Value,
    q: i64,
    phase: i64,
) -> Option<Value> {
    let family = historical::family(master, q)?;
    let explicit = training::list(master, "mstQuestPhase")
        .find(|r| r["questId"] == q && r["phase"] == phase)?["script"]["useEventDeckNo"]
        .as_i64()
        .is_some_and(|v| v > 0);
    if (explicit && family["tokens"].as_array().is_none_or(Vec::is_empty))
        || matches!(family["tier"].as_str(), Some("T3" | "T4"))
    {
        return None;
    }
    // The projected phase has no explicit deck number. Keep the persistent
    // rows quest-scoped, and mirror this edit to the native default slot.
    let mut row = training::list(t, "userEventDeck")
        .find(|r| {
            r["deckNo"] == q && r["eventId"] == 0 && r["userId"] == t["userGame"][0]["userId"]
        })?
        .clone();
    row["deckNo"] = json!(1);
    Some(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn master() -> Value {
        json!({"_history":[{"year":2025,"quests":[{"id":9,"combat":[1,2],"phases":[1,2],"requires":[]}]}],
            "mstQuestPhaseDetail":[{"questId":9,"phase":1,"flag":16777216}],
            "mstQuestPhase":[{"questId":9,"phase":1,"script":{"useEventDeckNo":55},"isNpcOnly":true},
                {"questId":9,"phase":2,"script":{},"isNpcOnly":true}],
            "npcFollower":[{"questId":9,"questPhase":1,"flag":4,"id":1000,"leaderSvtId":15,"openedAt":0,"closedAt":0,
                "npcScript":"{\"eventDeckIndex\":1}","svtEquipIds":[]},
                {"questId":9,"questPhase":1,"flag":2,"id":1001,"leaderSvtId":16,"openedAt":0,"closedAt":0,"npcScript":"{}","svtEquipIds":[]},
                {"questId":9,"questPhase":2,"flag":4,"id":1000,"leaderSvtId":17,"openedAt":0,"closedAt":0,"npcScript":"{}","svtEquipIds":[]}],
            "npcSvtFollower":[{"id":15,"flag":0,"svtId":10},{"id":16,"flag":0,"svtId":11}],
            "mstSvt":[]})
    }
    fn account() -> Value {
        json!({"userGame":[{"userId":7,"activeDeckId":1,"costMax":20}],"userQuest":[],
            "userDeck":[{"id":1,"userId":7,"deckNo":1,"name":"own","cost":0,"deckInfo":{"userEquipId":1}}],
            "userEquip":[{"id":1}],"userSvt":[],"userEventDeck":[]})
    }
    fn request() -> Request {
        let slots:Vec<_>=(1..=6).map(|i|json!({"id":i,"initPos":i,"userSvtId":0,"svtId":0,"userSvtEquipIds":[],"svtEquipIds":[],
            "isFollowerSvt":i<=2,"npcFollowerSvtId":if i<=2 {14+i}else{0},"equipTarget2SkillChange":0})).collect();
        Request {
            key: (9, 1),
            event: 0,
            deck: json!({"svts":slots,"userEquipId":1,"waveSvts":[]}),
        }
    }
    #[test]
    fn event_and_automatic_parties_stay_phase_scoped() -> Result<()> {
        let m = master();
        let mut t = account();
        save(&m, &mut t, &request(), 100)?;
        assert_eq!(t["userDeck"], account()["userDeck"]);
        assert_eq!(t["userEventDeck"][0]["deckNo"], 55);
        let first = load(&m, &t, (9, 1), 100)?.unwrap();
        assert_eq!(first.fixed.len(), 2);
        let next = load(&m, &t, (9, 2), 100)?.unwrap();
        assert_eq!(next.fixed.len(), 1);
        assert_eq!(next.fixed[0].1["leaderSvtId"], 17);
        Ok(())
    }

    #[test]
    fn invalid_npc_never_writes_the_event_deck() {
        let m = master();
        let mut t = account();
        for (pos, field, value) in [
            (1, "npcFollowerSvtId", 17),
            (1, "npcFollowerSvtId", 15),
            (0, "npcFollowerSvtId", 16),
            (0, "userSvtId", 12),
            (1, "svtId", 12),
        ] {
            let mut r = request();
            r.deck["svts"][pos][field] = json!(value);
            assert!(save(&m, &mut t, &r, 100).is_err());
            assert_eq!(t, account());
        }
        let mut closed = m;
        closed["npcFollower"][1]["closedAt"] = json!(50);
        assert!(save(&closed, &mut t, &request(), 100).is_err());
        assert_eq!(t, account());
    }

    #[test]
    fn mixed_menu_support_reserves_one_position_without_replacing_cards() -> Result<()> {
        let m = master();
        let selected = json!({"follower_type":3,"wrapper":m["npcFollower"][1]});
        let mandatory = json!({"follower_type":3,"wrapper":m["npcFollower"][0]});
        for flag in [0, 2] {
            let mut source = m.clone();
            source["npcFollower"][1]["flag"] = json!(flag);
            assert!(mixed::applies(&source, (9, 1))?);
            assert!(!mixed::applies(&source, (9, 2))?);
            let mut req = request();
            let mut direct = mixed::resolve(&source, &account(), req.key, &req.deck, 100)?;
            assert!(direct.bind(Some(&mandatory)).is_err());
            assert!(direct.bind(Some(&selected))?.is_none());
            assert_eq!(direct.fixed.len(), 2);
            req.deck["svts"][2]["isFollowerSvt"] = json!(true);
            let mut conflict = mixed::resolve(&source, &account(), req.key, &req.deck, 100)?;
            assert!(conflict.bind(Some(&selected)).is_err());
            req.deck["svts"][1]["npcFollowerSvtId"] = json!(0);
            req.deck["svts"][1]["isFollowerSvt"] = json!(false);
            req.deck["svts"][1]["userSvtId"] = json!(77);
            for marker in [true, false] {
                req.deck["svts"][2]["isFollowerSvt"] = json!(marker);
                let mut party = mixed::resolve(&source, &account(), req.key, &req.deck, 100)?;
                assert!(party.bind(Some(&selected))?.is_none());
                assert_eq!(party.fixed.len(), 2);
                assert_eq!(party.fixed[1].0, 3);
                assert_eq!(party.deck["svts"][1]["userSvtId"], 77);
            }
            for i in 2..6 {
                req.deck["svts"][i]["userSvtId"] = json!(77 + i);
            }
            let mut full = mixed::resolve(&source, &account(), req.key, &req.deck, 100)?;
            assert!(full.bind(Some(&selected)).is_err());
        }
        Ok(())
    }

    #[test]
    fn repeated_guest_rejected_before_persistence() {
        for id in [15, 16] {
            let mut req = request();
            req.deck["svts"][3]["npcFollowerSvtId"] = json!(id);
            let mut t = account();
            assert!(
                save(&master(), &mut t, &req, 100)
                    .unwrap_err()
                    .to_string()
                    .contains("duplicate NPC")
            );
            assert_eq!(t, account());
        }
    }

    #[test]
    fn retired_party_uses_the_projected_support_rules() -> Result<()> {
        let mut m = master();
        assert!(!historical::ordinary_support(&m, 9, 1, true, 0));
        m["_history"][0]["tier"] = json!("T3");
        assert!(historical::ordinary_support(&m, 9, 1, true, 0));
        assert!(!historical::ordinary_support(&m, 9, 3, true, 0));
        assert_eq!(number_for(&m, (9, 1))?, None);
        assert!(load(&m, &account(), (9, 2), 100)?.is_none());
        Ok(())
    }

    #[test]
    fn archived_editor_keeps_quest_number_after_script_projection() -> Result<()> {
        let mut m = master();
        m["_history"][0]["tokens"] = json!([42]);
        let mut t = account();
        save(&m, &mut t, &request(), 100)?;
        assert_eq!(t["userEventDeck"][0]["deckNo"], 9);
        assert_eq!(t["userEventDeck"][0]["deckInfo"], request().deck);
        assert_eq!(load(&m, &t, (9, 1), 100)?.unwrap().fixed.len(), 2);
        m["_history"][0]["tokens"] = json!([]);
        assert_eq!(number_for(&m, (9, 1))?, Some(55));
        Ok(())
    }

    #[test]
    fn saved_story_guest_is_not_a_local_account() -> Result<()> {
        let mut m = master();
        m["npcFollower"][1]["id"] = json!(1002);
        let mut t = account();
        let mut fields: Fields = serde_json::from_value(
            json!({"questId":9,"questPhase":1,"followerId":1002,"followerType":0,"followerClassId":0,"followerSupportDeckId":0}),
        )?;
        let check = |t: &Value, fields: &Fields| -> Result<bool> {
            Ok(load(&m, t, (9, 1), 100)?.is_some_and(|h| h.matches_guest_hint(fields)))
        };
        assert!(!check(&t, &fields)?);
        save(&m, &mut t, &request(), 100)?;
        assert!(check(&t, &fields)?);
        for (k, v) in [
            ("followerType", 1),
            ("followerId", 999),
            ("followerClassId", 1),
            ("followerSupportDeckId", 1),
        ] {
            let old = fields.insert(k.into(), json!(v)).unwrap();
            assert!(!check(&t, &fields)?);
            fields.insert(k.into(), old);
        }
        assert!(load(&m, &t, (9, 2), 100)?.is_none_or(|h| !h.matches_guest_hint(&fields)));
        Ok(())
    }

    #[test]
    fn default_editor_slot_is_local_to_the_response() -> Result<()> {
        let mut m = master();
        m["_history"][0]["tokens"] = json!([42]);
        let mut t = account();
        save(&m, &mut t, &request(), 100)?;
        let r = editor_row(&m, &t, 9, 1).unwrap();
        assert_eq!(r["deckNo"], 1);
        assert_eq!(r["deckInfo"], request().deck);
        assert_eq!(t["userEventDeck"][0]["deckNo"], 9);
        assert!(editor_row(&m, &t, 10, 1).is_none());
        m["_history"][0]["tokens"] = json!([]);
        assert!(editor_row(&m, &t, 9, 1).is_none());
        m["mstQuestPhase"][0]["script"] = json!({});
        assert_eq!(editor_row(&m, &t, 9, 1).unwrap()["deckNo"], 1);
        Ok(())
    }
}
