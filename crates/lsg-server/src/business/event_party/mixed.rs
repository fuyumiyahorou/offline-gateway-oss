//! Resolve phase-bound NPCs separately from the player's inventory.
use super::*;

pub(in crate::business) struct Formation {
    pub deck: Value,
    pub fixed: Vec<(i64, Value)>,
}

pub(in crate::business) fn applies(master: &Value, (q, p): (i64, i64)) -> Result<bool> {
    let mut fixed = false;
    let mut optional = false;
    for w in rows(master, "npcFollower")?
        .iter()
        .filter(|w| w["questId"] == q && w["questPhase"] == p)
    {
        if integer(w, "flag")? & 4 != 0 {
            fixed = true;
        } else {
            optional = true;
        }
    }
    Ok(fixed && optional)
}

pub(in crate::business) fn resolve(
    master: &Value,
    t: &Value,
    (q, p): (i64, i64),
    saved: &Value,
    at: i64,
) -> Result<Formation> {
    validate_slots(saved, false)?;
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
        ensure!(candidates.insert(id, w).is_none(), "ambiguous event NPC");
        if integer(w, "flag")? & 4 != 0 {
            let pos = integer(&battle_npc::script(&w["npcScript"])?, "eventDeckIndex")?;
            ensure!(
                (1..=6).contains(&pos) && required.insert(pos, id).is_none(),
                "conflicting fixed event positions"
            );
        }
    }
    let mut used = BTreeSet::new();
    let mut hints = BTreeSet::new();
    for slot in rows(&deck, "svts")? {
        let hint = integer(slot, "npcFollowerSvtId")?;
        ensure!(
            hint == 0 || hints.insert(hint),
            "duplicate NPC in event formation"
        );
    }
    for slot in rows_mut(&mut deck, "svts")? {
        let pos = integer(slot, "id")?;
        let hint = integer(slot, "npcFollowerSvtId")?;
        let id = required.get(&pos).copied().unwrap_or(hint);
        if id == 0 {
            continue;
        }
        ensure!(
            slot["initPos"] == pos,
            "inconsistent NPC formation position"
        );
        let w = *candidates
            .get(&id)
            .context("NPC outside event quest phase")?;
        let def = rows(master, "npcSvtFollower")?
            .iter()
            .find(|r| r["id"] == id)
            .context("event NPC definition")?;
        let kind = if integer(def, "flag")? & 4 != 0 { 4 } else { 3 };
        ensure!(
            hint == 0 || hint == id,
            "NPC conflicts with required position"
        );
        ensure!(used.insert(id), "duplicate NPC in event formation");
        ensure!(
            (integer(w, "flag")? & 4 == 0 || required.get(&pos) == Some(&id))
                && slot["userSvtId"] == 0
                && slot["equipTarget2SkillChange"] == 0
                && (slot["svtId"] == 0 || slot["svtId"] == def["svtId"])
                && rows(slot, "userSvtEquipIds")?.iter().all(|i| *i == 0)
                && (rows(slot, "svtEquipIds")?.iter().all(|i| *i == 0)
                    || slot["svtEquipIds"] == w["svtEquipIds"])
                && slot
                    .get("followerType")
                    .is_none_or(|v| *v == -1 || *v == 0 || *v == kind),
            "event NPC conflicts with saved slot"
        );
        slot["isFollowerSvt"] = json!(false);
        slot["svtId"] = json!(0);
        slot["npcFollowerSvtId"] = json!(0);
        slot["svtEquipIds"] = json!([]);
        slot["userSvtEquipIds"] = json!([]);
        slot.as_object_mut()
            .context("event NPC slot")?
            .remove("followerType");
        fixed.push((pos, w.clone()));
    }

    Ok(Formation { deck, fixed })
}

impl Formation {
    // A menu choice can repeat the same optional hint. It must not add a
    // second actor or select a mandatory actor as a second support.
    pub(in crate::business) fn bind<'a>(
        &mut self,
        selection: Option<&'a Value>,
    ) -> Result<Option<&'a Value>> {
        let Some(s) = selection else { return Ok(None) };
        if !matches!(s["follower_type"].as_i64(), Some(3 | 4)) {
            return Ok(selection);
        }
        let w = &s["wrapper"];
        let id = integer(w, "leaderSvtId")?;
        ensure!(
            integer(w, "flag")? & 4 == 0,
            "fixed NPC cannot be selected twice"
        );
        let slots = rows(&self.deck, "svts")?;
        let mut open = slots.iter().filter(|v| v["isFollowerSvt"] == true);
        let marker = open.next();
        ensure!(open.next().is_none(), "multiple support positions");
        if self
            .fixed
            .iter()
            .any(|(_, actor)| actor["leaderSvtId"] == id)
        {
            ensure!(marker.is_none(), "duplicate selected NPC position");
            return Ok(None);
        }
        let available =
            |v: &&Value| v["userSvtId"] == 0 && !self.fixed.iter().any(|(pos, _)| v["id"] == *pos);
        let slot = if let Some(slot) = marker {
            ensure!(available(&slot), "occupied support position");
            slot
        } else {
            slots
                .iter()
                .filter(available)
                .min_by_key(|v| v["id"].as_i64())
                .context("no free position for selected NPC")?
        };
        self.fixed.push((integer(slot, "id")?, w.clone()));
        self.fixed.sort_by_key(|(pos, _)| *pos);
        Ok(None)
    }
}
