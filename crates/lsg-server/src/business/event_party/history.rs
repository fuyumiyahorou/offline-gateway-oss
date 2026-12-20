//! Saved historical formations are account-owned, but NPCs are resolved anew
//! for each phase. Two phases can share a deck number and use different actors.
use super::*;

pub(in crate::business) struct Formation {
    pub deck: Value,
    fixed: Vec<(i64, Value)>,
}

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
    validate_slots(saved, false)?;
    let phase = rows(master, "mstQuestPhase")?
        .iter()
        .find(|r| r["questId"] == q && r["phase"] == p)
        .context("history party phase")?;
    let infinite = phase["script"]["isInfinityCost"] == 1;
    let mut deck = saved.clone();
    let mut fixed = Vec::new();
    let mut candidates = BTreeMap::new();
    let mut required = BTreeMap::new();
    for w in rows(master, "npcFollower")?
        .iter()
        .filter(|w| w["questId"] == q && w["questPhase"] == p)
    {
        if integer(w, "openedAt")? > at
            || (integer(w, "closedAt")? > 0 && integer(w, "closedAt")? < at)
            || !npc_release::evaluate(master, t, w, at)?
        {
            continue;
        }
        let id = integer(w, "leaderSvtId")?;
        ensure!(candidates.insert(id, w).is_none(), "ambiguous history NPC");
        if integer(w, "flag")? & 4 != 0 {
            let pos = integer(&battle_npc::script(&w["npcScript"])?, "eventDeckIndex")?;
            ensure!(
                (1..=6).contains(&pos) && required.insert(pos, id).is_none(),
                "conflicting fixed history positions"
            );
        }
    }
    let mut used = BTreeSet::new();
    for slot in rows_mut(&mut deck, "svts")? {
        let pos = integer(slot, "id")?;
        let hint = integer(slot, "npcFollowerSvtId")?;
        let id = required.get(&pos).copied().unwrap_or(hint);
        if id == 0 {
            continue;
        }
        let w = *candidates
            .get(&id)
            .context("NPC outside historical quest phase")?;
        let def = rows(master, "npcSvtFollower")?
            .iter()
            .find(|r| r["id"] == id)
            .context("history NPC definition")?;
        let kind = if integer(def, "flag")? & 4 != 0 { 4 } else { 3 };
        ensure!(
            used.insert(id)
                && (hint == 0 || hint == id)
                && (integer(w, "flag")? & 4 == 0 || required.get(&pos) == Some(&id))
                && slot["userSvtId"] == 0
                && slot["equipTarget2SkillChange"] == 0
                && (slot["svtId"] == 0 || slot["svtId"] == def["svtId"])
                && rows(slot, "userSvtEquipIds")?.iter().all(|i| *i == 0)
                && (rows(slot, "svtEquipIds")?.iter().all(|i| *i == 0)
                    || slot["svtEquipIds"] == w["svtEquipIds"])
                && slot
                    .get("followerType")
                    .is_none_or(|v| *v == -1 || *v == 0 || *v == kind),
            "history NPC conflicts with saved slot"
        );
        slot["isFollowerSvt"] = json!(false);
        slot["svtId"] = json!(0);
        slot["npcFollowerSvtId"] = json!(0);
        slot["svtEquipIds"] = json!([]);
        slot["userSvtEquipIds"] = json!([]);
        slot.as_object_mut()
            .context("history NPC slot")?
            .remove("followerType");
        fixed.push((pos, w.clone()));
    }
    let mut carrier = rows(t, "userDeck")?
        .iter()
        .find(|r| r["id"] == t["userGame"][0]["activeDeckId"])
        .context("history deck owner")?
        .clone();
    carrier["deckInfo"] = deck.clone();
    account::validate_event_carrier(master, t, &carrier, !fixed.is_empty(), infinite)?;
    Ok(Formation { deck, fixed })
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
        let mut selected = selection;
        if let Some(s) = selection
            && self
                .fixed
                .iter()
                .any(|(_, w)| w["leaderSvtId"] == s["wrapper"]["leaderSvtId"])
        {
            selected = None;
        }
        let mut fragment = if owned {
            battle_party::Party::new(master, pin).native_with_deck(
                template,
                t,
                at,
                selected,
                Some(&self.deck),
            )?
        } else {
            if let Some(s) = selected {
                let pos = rows(&self.deck, "svts")?
                    .iter()
                    .find(|r| r["isFollowerSvt"] == true)
                    .context("no support position")?;
                ensure!(
                    matches!(s["follower_type"].as_i64(), Some(3 | 4)),
                    "NPC-only historical formation"
                );
                self.fixed.push((integer(pos, "id")?, s["wrapper"].clone()));
            }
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
}
