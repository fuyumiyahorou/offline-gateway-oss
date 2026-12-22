//! Owned battle actors from current WAL rows and one borrowed canonical master.
//! Native support display rows are not substituted for combat actor entities.
use super::*;
const SOURCE: &str = "b21bcca549ccfbdf4b7e751df2ebcd82d5ae533d5768979c0b0f6bad78fe77a2";
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn integer(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("integer actor {k} required"))
}
fn list<'a>(v: &'a Value, k: &str) -> impl DoubleEndedIterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !*b,
        Value::Number(i) => i.as_i64() == Some(0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}
fn one<'a>(iter: impl Iterator<Item = &'a Value>, optional: bool) -> Result<Option<&'a Value>> {
    let mut iter = iter;
    let first = iter.next();
    ensure!(
        iter.next().is_none() && (optional || first.is_some()),
        "missing or duplicate battle actor reference"
    );
    Ok(first)
}
pub struct Party<'a> {
    master: &'a Value,
    source_pinned: bool,
    npc_events: bool,
    svts: BTreeMap<i64, &'a Value>,
    ids: BTreeMap<&'static str, BTreeSet<i64>>,
    grouped: BTreeMap<&'static str, BTreeMap<i64, Vec<&'a Value>>>,
}
pub(super) fn empty_structure(value: &Value) -> Value {
    match value {
        Value::Array(_) => json!([]),
        Value::Object(_) => json!({}),
        Value::Bool(_) => json!(false),
        Value::Number(n) if n.is_i64() || n.is_u64() => json!(0),
        Value::String(_) => json!(""),
        _ => Value::Null,
    }
}
/// Preserve the native slot's field set, clearing each value independently.
pub(super) fn blank_slot(prototype: &Value) -> Result<Value> {
    Ok(Value::Object(
        prototype
            .as_object()
            .context("native slot object")?
            .iter()
            .map(|(key, value)| (key.clone(), empty_structure(value)))
            .collect(),
    ))
}
impl<'a> Party<'a> {
    pub fn new(master: &'a Value, source_sha256: &str) -> Self {
        let svts = list(master, "mstSvt").map(|r| (n(r, "id"), r)).collect();
        let ids = [
            "mstSkill",
            "mstTreasureDevice",
            "mstQuest",
            "mstClassBoardCommandSpell",
        ]
        .into_iter()
        .map(|table| {
            (
                table,
                if table == "mstSkill" && master.get("skillIds").is_some() {
                    list(master, "skillIds").filter_map(Value::as_i64).collect()
                } else {
                    list(master, table).map(|r| n(r, "id")).collect()
                },
            )
        })
        .collect();
        let mut grouped = BTreeMap::new();
        for table in [
            "mstSvtSkill",
            "mstSvtSkillRelease",
            "mstSvtSkillAdd",
            "mstSvtTreasureDevice",
            "mstSvtTreasureDeviceRelease",
            "mstSvtTreasureDeviceAdd",
            "mstSvtPassiveSkill",
            "mstSvtAppendPassiveSkill",
            "mstSvtIndividuality",
            "mstSvtLimitAdd",
        ] {
            let mut index: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
            for row in list(master, table) {
                index.entry(n(row, "svtId")).or_default().push(row);
            }
            grouped.insert(table, index);
        }
        Self {
            master,
            source_pinned: source_sha256 == SOURCE,
            npc_events: false,
            svts,
            ids,
            grouped,
        }
    }
    pub(super) fn npc(master: &'a Value, pin: &str) -> Self {
        let mut party = Self::new(master, pin);
        party.npc_events = true;
        party
    }
    /// NativeBattle's ordinary formation path, preserving saved source order.
    /// Fixed-NPC/multiple-party chapter policies run around this component.
    pub fn native(
        &self,
        template: &Value,
        t: &Value,
        at: i64,
        selection: Option<&Value>,
    ) -> Result<Value> {
        self.native_with_deck(template, t, at, selection, None)
    }
    pub(super) fn native_with_deck(
        &self,
        template: &Value,
        t: &Value,
        at: i64,
        selection: Option<&Value>,
        chapter_deck: Option<&Value>,
    ) -> Result<Value> {
        self.native_with_forms(template, t, at, selection, chapter_deck, false)
    }
    pub(super) fn native_with_forms(
        &self,
        template: &Value,
        t: &Value,
        at: i64,
        selection: Option<&Value>,
        chapter_deck: Option<&Value>,
        temporary_starter: bool,
    ) -> Result<Value> {
        let game = one(list(t, "userGame"), false)?.context("native player")?;
        let deck = one(
            list(t, "userDeck").filter(|r| r["id"] == game["activeDeckId"]),
            false,
        )?
        .context("native active deck")?;
        let saved = chapter_deck.unwrap_or(&deck["deckInfo"]);
        let formation = rows(saved, "svts")?;
        let prototype = rows(&template["battleInfo"]["myDeck"], "svts")?
            .first()
            .context("native slot prototype")?;
        let blank = || blank_slot(prototype);
        let mut actors = Vec::new();
        let mut slots = Vec::new();
        for source in formation {
            if source["isFollowerSvt"] == true || source["userSvtId"] == 0 {
                continue;
            }
            let owned = one(
                list(t, "userSvt").filter(|r| r["id"] == source["userSvtId"]),
                false,
            )?
            .context("owned native party actor")?;
            let equipment = rows(source, "userSvtEquipIds")?
                .iter()
                .map(|v| v.as_i64().context("native equipment reference"))
                .collect::<Result<Vec<_>>>()?;
            let mut compatible = owned.clone();
            if owned["svtId"] == 800100 && owned["treasureDeviceLv1"] == 0 {
                compatible["treasureDeviceLv1"] = json!(1);
            }
            let mut actor = self.actor(&compatible, t, at, &equipment, temporary_starter)?;
            actor["treasureDeviceLv"] = owned["treasureDeviceLv1"].clone();
            actors.push(actor);
            for id in &equipment {
                if *id != 0 && !actors.iter().any(|r| r["id"] == *id) {
                    let ce = one(list(t, "userSvt").filter(|r| r["id"] == *id), false)?
                        .context("owned native CE")?;
                    actors.push(self.actor(ce, t, at, &[], false)?);
                }
            }
            let mut slot = blank()?;
            let fields = json!({"id":source["id"],"initPos":source["initPos"],"uniqueId":slots.len()+1,"userSvtId":owned["id"],"userSvtEquipIds":source["userSvtEquipIds"],"isFollowerSvt":false,"npcSvtType":0,"npcSvtId":0,"npcSupportType":0,"followerType":0});
            slot.as_object_mut()
                .context("native slot")?
                .extend(fields.as_object().context("native fields")?.clone());
            slots.push(slot);
        }
        ensure!(
            !actors.is_empty(),
            "native owned formation cannot be empty without a fixed-NPC policy"
        );
        if let Some(selection) = selection {
            let reserved = list(t, "userSvt")
                .chain(list(t, "userSvtStorage"))
                .map(|r| integer(r, "id"))
                .collect::<Result<Vec<_>>>()?;
            let kind = integer(selection, "follower_type")?;
            let (borrowed, equips) = if [3, 4].contains(&kind) {
                super::battle_npc::Npcs::new(
                    self.master,
                    if self.source_pinned { SOURCE } else { "" },
                )
                .actors(selection, at, &reserved)?
            } else {
                self.borrowed(selection, at, &reserved)?
            };
            ensure!(
                !borrowed
                    .iter()
                    .any(|a| actors.iter().any(|r| r["id"] == a["id"])),
                "borrowed native actor collision"
            );
            let source = one(
                formation.iter().filter(|s| s["isFollowerSvt"] == true),
                false,
            )?
            .context("native support placeholder")?;
            let mut slot = blank()?;
            let fields = json!({"id":source["id"],"initPos":source["initPos"],"uniqueId":slots.len()+1,"userSvtId":borrowed[0]["id"],"userSvtEquipIds":equips,"isFollowerSvt":true,"svtId":0,"npcFollowerSvtId":0,"npcSvtType":0,"npcSvtId":0,"npcSupportType":0,"followerType":kind});
            slot.as_object_mut()
                .context("native support slot")?
                .extend(fields.as_object().context("native support fields")?.clone());
            if [3, 4].contains(&kind) {
                let definition = selection["wrapper"]["leaderSvtId"].clone();
                slot["npcFollowerSvtId"] = definition.clone();
                slot["npcSvtId"] = definition;
                slot["npcSvtType"] = json!(1);
                slot["npcSupportType"] = json!(kind);
                slot["enemyScript"] =
                    super::battle_npc::script(&selection["wrapper"]["npcScript"])?;
                if selection["name_policy"] == "native-menu-offline-form-name-v1" {
                    slot["name"] = json!(
                        super::battle_npc::Npcs::new(
                            self.master,
                            if self.source_pinned { SOURCE } else { "" }
                        )
                        .name(selection, at)?
                    );
                }
            }
            actors.extend(borrowed);
            slots.push(slot);
        }
        let equip = &saved["userEquipId"];
        Ok(
            json!({"userSvt":actors,"myDeck":{"svts":slots,"userEquipId":equip,"waveSvts":[]},"userEquipId":equip}),
        )
    }
    pub(super) fn group(&self, table: &str, sid: i64) -> Vec<&'a Value> {
        self.grouped
            .get(table)
            .and_then(|m| m.get(&sid))
            .cloned()
            .unwrap_or_default()
    }
    pub(super) fn condition(&self, kind: i64, target: i64, num: i64, t: &Value) -> Result<bool> {
        Ok(match kind {
            0 => true,
            1 => one(
                list(t, "userQuest").filter(|r| r["questId"] == target),
                true,
            )?
            .is_some_and(|r| n(r, "clearNum") > 0 && n(r, "questPhase") >= num),
            7 => {
                ensure!(
                    self.svts.contains_key(&target) && num >= 0,
                    "invalid ascension condition"
                );
                let collection = one(
                    list(t, "userSvtCollection").filter(|r| r["svtId"] == target),
                    true,
                )?;
                let actual = if let Some(row) = collection {
                    ensure!(
                        rows(t, "userGame")?.len() == 1
                            && row["userId"] == t["userGame"][0]["userId"],
                        "ascension condition owner differs"
                    );
                    integer(row, "maxLimitCount")?
                } else {
                    0
                };
                ensure!(actual >= 0, "invalid ascension progress");
                actual >= num
            }
            _ => bail!("unadapted party condition {kind}"),
        })
    }
    fn eligible(&self, row: &Value, owned: &Value, t: &Value, at: i64) -> Result<bool> {
        if n(row, "startedAt") > at
            || n(row, "endedAt") != 0 && at >= n(row, "endedAt")
            || n(row, "condLv") > n(owned, "lv")
            || n(row, "condLimitCount") > n(owned, "limitCount")
        {
            return Ok(false);
        }
        let collection = one(
            list(t, "userSvtCollection").filter(|r| r["svtId"] == owned["svtId"]),
            true,
        )?;
        if n(row, "condFriendshipRank") > collection.map_or(0, |r| n(r, "friendshipRank")) {
            return Ok(false);
        }
        Ok(n(row, "condQuestId") == 0
            || self.condition(1, n(row, "condQuestId"), n(row, "condQuestPhase"), t)?)
    }
    fn release(&self, mut rules: Vec<&Value>, owned: &Value, t: &Value) -> Result<bool> {
        if rules.is_empty() {
            return Ok(true);
        }
        rules.sort_by_key(|r| n(r, "idx"));
        let mut groups: BTreeMap<i64, Vec<bool>> = BTreeMap::new();
        let mut previous = 0;
        for (index, row) in rules.iter().enumerate() {
            let group = integer(row, "condGroup")?;
            let kind = integer(row, "condType")?;
            let target = integer(row, "condTargetId")?;
            let num = integer(row, "condNum")?;
            ensure!(
                integer(row, "idx")? == index as i64 + 1
                    && [0, 1].contains(&group)
                    && group >= previous
                    && group <= previous + 1
                    && (index != 0 || group == 0)
                    && num >= 0,
                "invalid party release groups or indexes"
            );
            previous = group;
            let value = match kind {
                1 => {
                    ensure!(
                        self.ids["mstQuest"].contains(&target),
                        "release quest missing"
                    );
                    self.condition(1, target, num, t)?
                }
                70 => {
                    ensure!(
                        owned["svtId"] == target,
                        "cross-servant costume release unsupported"
                    );
                    let selection = integer(owned, "dispLimitCount")?;
                    let count = integer(owned, "limitCount")?;
                    ensure!(
                        (0..=i32::MAX as i64).contains(&selection)
                            && (0..=i32::MAX as i64).contains(&count),
                        "invalid selection form"
                    );
                    let stage = if selection > 0 {
                        selection
                    } else {
                        match count {
                            0 => 1,
                            1 | 2 => 2,
                            3 | 4 => 3,
                            _ => count,
                        }
                    };
                    let form = if stage > 4 { stage } else { (stage - 1).max(0) };
                    (if form < 11 { form + 1 } else { form }) == num
                }
                _ => bail!("unadapted party release condition"),
            };
            groups.entry(group).or_default().push(value);
        }
        Ok(groups.values().any(|g| g.iter().all(|v| *v)))
    }
    pub(super) fn event(&self, id: i64, t: &Value, at: i64) -> Result<bool> {
        let event = one(
            list(self.master, "mstEvent").filter(|r| r["id"] == id),
            false,
        )?
        .context("skill event")?;
        if self.npc_events && !empty(&event["script"]) {
            for entry in rows(event, "script")? {
                ensure!(
                    entry.as_object().is_some_and(|r| r.keys().all(|k| [
                        "skillReleaseByWarId",
                        "tutorialReleaseByWarId"
                    ]
                    .contains(&k.as_str()))),
                    "unadapted NPC skill event script"
                );
                let war = entry
                    .get("skillReleaseByWarId")
                    .map_or(Some(0), Value::as_i64)
                    .context("NPC skill war release")?;
                ensure!(war >= 0, "invalid NPC skill war release");
                if war == 0 {
                    continue;
                }
                let release = one(
                    list(self.master, "mstWarRelease").filter(|r| r["warId"] == war),
                    true,
                )?;
                if let Some(row) = release
                    && super::battle_npc::condition(
                        self.master,
                        self,
                        t,
                        n(row, "condType"),
                        n(row, "condId"),
                        n(row, "condNum"),
                        at,
                    )?
                {
                    return Ok(true);
                }
            }
        }
        ensure!(
            (self.npc_events || empty(&event["script"]))
                && event["openType"] == 1
                && n(event, "openHours") == 0
                && n(event, "intervalHours") == 0,
            "complex skill event opening unsupported"
        );
        if let Some(saved) = one(list(t, "userEvent").filter(|r| r["eventId"] == id), true)? {
            let flag = integer(saved, "flag")?;
            ensure!(
                (-(1_i64 << 31)..(1_i64 << 32)).contains(&flag) && (flag >> 1) & 1 == 0,
                "invalid or purchased skill event opening"
            );
        }
        Ok(integer(event, "startedAt")? <= at && at < integer(event, "endedAt")?)
    }
    fn special(&self, owned: &Value, temporary: bool) -> Result<bool> {
        let special = owned["svtId"] == 800100
            && ([17, 20].contains(&n(owned, "dispLimitCount"))
                || temporary && [18, 19].contains(&n(owned, "dispLimitCount")));
        // These exact native alternatives and their complete skill/NP/effect
        // graphs are pinned by the canonical master digest, never guessed.
        ensure!(
            !special || self.source_pinned,
            "special Starter form requires pinned native source"
        );
        Ok(special)
    }
    pub(super) fn selected(
        &self,
        table: &str,
        owned: &Value,
        t: &Value,
        at: i64,
        num: i64,
        temporary: bool,
    ) -> Result<Option<&'a Value>> {
        let sid = integer(owned, "svtId")?;
        let mut candidates = Vec::new();
        for row in self.group(table, sid) {
            if row["num"] == num && self.eligible(row, owned, t, at)? {
                integer(row, "priority")?;
                candidates.push(row);
            }
        }
        let priorities: BTreeSet<_> = candidates.iter().map(|r| n(r, "priority")).collect();
        for priority in priorities.into_iter().rev() {
            let mut best = Vec::new();
            for row in candidates.iter().filter(|r| r["priority"] == priority) {
                if table == "mstSvtSkill" && n(row, "eventId") != 0 {
                    if !self.event(n(row, "eventId"), t, at)? {
                        continue;
                    }
                } else {
                    ensure!(n(row, "eventId") == 0, "NP event mapping unsupported");
                }
                let rules = self
                    .group(&format!("{table}Release"), sid)
                    .into_iter()
                    .filter(|r| r["num"] == num && r["priority"] == priority)
                    .collect();
                if !self.release(rules, owned, t)? {
                    continue;
                }
                let flag = row
                    .get("flag")
                    .map_or(Some(0), Value::as_i64)
                    .context("ability flag")?;
                let ordinary = if table == "mstSvtTreasureDevice" {
                    [0, 2, 4, 18, 20].contains(&flag)
                } else {
                    [0, 2, 16].contains(&flag)
                };
                let early = sid == 800100
                    && row["treasureDeviceId"] == 800101
                    && row["priority"] == 101
                    && row["condQuestId"] == 1000008
                    && row["condQuestPhase"] == 4;
                let special = table == "mstSvtTreasureDevice"
                    && flag == 32
                    && sid == 800100
                    && (early || self.special(owned, temporary)?);
                ensure!(
                    empty(&row["script"]) && (ordinary || special),
                    "unadapted ability script or flag"
                );
                best.push(*row);
            }
            ensure!(best.len() <= 1, "ambiguous ability priority");
            if let Some(row) = best.first() {
                return Ok(Some(*row));
            }
        }
        Ok(None)
    }
    fn additional(&self, owned: &Value, t: &Value, at: i64, temporary: bool) -> Result<()> {
        if self.special(owned, temporary)? {
            return Ok(());
        }
        let sid = n(owned, "svtId");
        for row in self.group("mstSvtSkillAdd", sid) {
            let choices = rows(row, "skillIds")?;
            ensure!(
                !choices.is_empty()
                    && choices
                        .iter()
                        .map(Value::to_string)
                        .collect::<BTreeSet<_>>()
                        .len()
                        == choices.len()
                    && choices.iter().all(|v| v
                        .as_i64()
                        .is_some_and(|id| self.ids["mstSkill"].contains(&id)))
                    && [1, 2, 3].contains(&integer(row, "num")?),
                "invalid additional skill candidates"
            );
            let base = self.selected("mstSvtSkill", owned, t, at, n(row, "num"), temporary)?;
            ensure!(
                base.is_some_and(|r| !choices.contains(&r["skillId"])),
                "additional selectable skill requires native mapping"
            );
        }
        for row in self.group("mstSvtTreasureDeviceAdd", sid) {
            let choices = rows(row, "treasureDeviceIds")?;
            ensure!(
                !choices.is_empty()
                    && choices
                        .iter()
                        .map(Value::to_string)
                        .collect::<BTreeSet<_>>()
                        .len()
                        == choices.len()
                    && choices.iter().all(|v| v
                        .as_i64()
                        .is_some_and(|id| self.ids["mstTreasureDevice"].contains(&id))),
                "invalid additional NP candidates"
            );
            let base = self.selected("mstSvtTreasureDevice", owned, t, at, 1, temporary)?;
            if base.is_some_and(|r| !choices.contains(&r["treasureDeviceId"])) {
                continue;
            }
            ensure!(
                empty(&row["script"])
                    && n(row, "commonReleaseId") == 0
                    && row["num"] == 1
                    && integer(row, "condLimitCount")? >= 0,
                "unadapted additional NP gate"
            );
            integer(row, "priority")?;
            for field in ["hideCardChara", "titles", "closedMessages"] {
                ensure!(
                    rows(row, field)?.len() == choices.len(),
                    "additional NP presentation arrays differ"
                );
            }
            ensure!(
                list(row, "hideCardChara").all(|v| v.as_i64().is_some_and(|v| [0, 1].contains(&v))),
                "invalid additional NP hidden-card rule"
            );
        }
        Ok(())
    }
    fn form_status(&self, owned: &Value, actor: &mut Value) -> Result<()> {
        let form = one(
            self.group("mstSvtLimitAdd", n(owned, "svtId"))
                .into_iter()
                .filter(|r| r["limitCount"] == owned["dispLimitCount"]),
            false,
        )?
        .context("native form")?;
        let script = &form["script"];
        integer(script, "overwriteCost")?;
        let curve = one(
            list(self.master, "mstSvtExp")
                .filter(|r| r["type"] == script["overwriteExpType"] && r["lv"] == owned["lv"]),
            false,
        )?
        .context("form curve")?;
        for (field, label, adjust) in [("hp", "Hp", "adjustHp"), ("atk", "Atk", "adjustAtk")] {
            let base = integer(script, &format!("overwrite{label}Base"))?;
            let max = integer(script, &format!("overwrite{label}Max"))?;
            let curve = integer(curve, "curve")?;
            let adjust = integer(owned, adjust)?;
            let name = format!("STATUS_UP_ADJUST_{}", field.to_uppercase());
            let constant = one(
                list(self.master, "mstConstant").filter(|r| r["name"] == name),
                false,
            )?
            .context("stat adjustment constant")?;
            let multiplier = integer(constant, "value")?;
            ensure!(
                base >= 0 && max >= base && curve >= 0 && adjust >= 0 && multiplier >= 0,
                "invalid native stat operands"
            );
            let product = (max - base)
                .checked_mul(curve)
                .context("native stat overflow")?;
            ensure!(
                product <= i32::MAX as i64,
                "native stat intermediate overflow"
            );
            let value = base
                .checked_add(product / 1000)
                .and_then(|n| n.checked_add(adjust.checked_mul(multiplier)?))
                .context("native stat overflow")?;
            ensure!((1..=i32::MAX as i64).contains(&value), "native stat range");
            actor[field] = json!(value);
        }
        Ok(())
    }
    pub(super) fn board(&self, class: i64, t: &Value) -> Result<(Value, Value)> {
        let mut passive: Vec<(i64, i64)> = Vec::new();
        let mut spells: Vec<(i64, i64)> = Vec::new();
        for binding in list(self.master, "mstClassBoardClass").filter(|r| r["classId"] == class) {
            let Some(board) = one(
                list(t, "userClassBoardSquare")
                    .filter(|r| r["classBoardBaseId"] == binding["classBoardBaseId"]),
                true,
            )?
            else {
                continue;
            };
            ensure!(binding["flag"] == 0, "unadapted class board flag");
            if !self.condition(
                n(binding, "condType"),
                n(binding, "condTargetId"),
                n(binding, "condNum"),
                t,
            )? {
                continue;
            }
            let squares = rows(board, "classBoardSquareIds")?;
            ensure!(
                squares
                    .iter()
                    .map(Value::to_string)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == squares.len(),
                "duplicate class board squares"
            );
            for id in squares {
                let square = list(self.master, "mstClassBoardSquare")
                    .rev()
                    .find(|r| {
                        r["classBoardBaseId"] == binding["classBoardBaseId"] && r["id"] == *id
                    })
                    .context("class board square missing")?;
                let kind = n(square, "skillType");
                ensure!([0, 1, 2].contains(&kind), "unknown class board effect");
                if kind == 0 {
                    continue;
                }
                let target = integer(square, "targetId")?;
                ensure!(
                    self.ids[if kind == 1 {
                        "mstSkill"
                    } else {
                        "mstClassBoardCommandSpell"
                    }]
                    .contains(&target),
                    "class board target missing"
                );
                let dest = if kind == 1 { &mut passive } else { &mut spells };
                if let Some((_, lv)) = dest.iter_mut().find(|(id, _)| *id == target) {
                    *lv += integer(square, "upSkillLv")?;
                } else {
                    dest.push((target, integer(square, "upSkillLv")?));
                }
            }
        }
        let rows = |v: Vec<(i64, i64)>| {
            json!(
                v.into_iter()
                    .map(|(id, lv)| json!({"id":id,"lv":lv}))
                    .collect::<Vec<_>>()
            )
        };
        Ok((rows(passive), rows(spells)))
    }
    pub fn actor(
        &self,
        owned: &Value,
        t: &Value,
        at: i64,
        equipment: &[i64],
        temporary: bool,
    ) -> Result<Value> {
        let sid = integer(owned, "svtId")?;
        let svt = self
            .svts
            .get(&sid)
            .context("owned servant master missing")?;
        let ce = svt["type"] == 6;
        ensure!(
            integer(owned, "id")? > 0 && (ce || svt["type"] == 1 || svt["type"] == 2),
            "invalid owned actor identity or type"
        );
        let status = integer(owned, "status")?;
        ensure!(
            [0, 1, 16, 17].contains(&status)
                || sid == 800100 && svt["type"] == 2 && [-128, -127, -112, -111].contains(&status),
            "withdrawn or unsupported owned status"
        );
        ensure!(
            empty(&owned["transformVal"]) && empty(&owned["randomLimitCount"]),
            "unadapted transform or random form"
        );
        self.additional(owned, t, at, temporary)?;
        let mut actor = json!({});
        for field in [
            "id",
            "svtId",
            "lv",
            "limitCount",
            "dispLimitCount",
            "commandCardLimitCount",
            "iconLimitCount",
            "portraitLimitCount",
            "battleVoice",
            "exceedCount",
            "exp",
            "hp",
            "atk",
        ] {
            actor[field] = owned
                .get(field)
                .context("owned actor field missing")?
                .clone();
        }
        let form = n(owned, "dispLimitCount");
        if !ce && sid == 800100 && ([17, 20].contains(&form) || temporary && form == 19) {
            self.form_status(owned, &mut actor)?;
        }
        for (field,value) in json!({"imageSvtId":0,"grandSvt":0,"addSkills":[],"individuality":if ce{json!([0])}else{svt["individuality"].clone()},"classPassive":if ce{json!([])}else{svt["classPassive"].clone()},"userCommandCodeIds":[-1,-1,-1,-1,-1],"commandCardParam":if ce{Value::Null}else{json!([0,0,0,0,0])},"appendPassiveSkillIds":[],"appendPassiveSkillLvs":[],"classBoardAddPassiveSkills":[],"classBoardAddCommandSpells":[],"classBoardSquareIds":[],"grandClassBoardSquareIds":[],"useGrandBoard":if ce{0}else{1},"adjustGrandHp":0,"adjustGrandAtk":0,"isTakeOverFromInterruption":false}).as_object().context("actor defaults")? {actor[field]=value.clone();}
        ensure!(
            integer(owned, "hp")? >= i64::from(!ce) && integer(owned, "atk")? >= 0,
            "invalid owned HP or ATK"
        );
        for num in 1..=3 {
            let row = self.selected("mstSvtSkill", owned, t, at, num, temporary)?;
            let id = row.map_or(0, |r| n(r, "skillId"));
            ensure!(
                id == 0 || self.ids["mstSkill"].contains(&id),
                "owned skill reference missing"
            );
            let lv = integer(owned, &format!("skillLv{num}"))?;
            ensure!((1..=10).contains(&lv), "invalid owned skill level");
            actor[format!("skillId{num}")] = json!(id);
            actor[format!("skillLv{num}")] = json!(lv);
        }
        if ce {
            return Ok(actor);
        }
        ensure!(
            equipment.len() <= 1,
            "one craft essence per ordinary servant"
        );
        let np = self
            .selected("mstSvtTreasureDevice", owned, t, at, 1, temporary)?
            .with_context(|| format!("owned NP missing for servant {sid}"))?;
        ensure!(
            self.ids["mstTreasureDevice"].contains(&n(np, "treasureDeviceId"))
                && (1..=5).contains(&integer(owned, "treasureDeviceLv1")?),
            "invalid owned NP reference or level"
        );
        for (field,value) in json!({"overwriteSvtId":0,"equipTargetId1":equipment.first().copied().unwrap_or(0),"equipTargetId2":0,"equipTargetId3":0,"deathRate":svt["deathRate"],"addPassive":[],"addPassiveLvs":[],"status":status,"treasureDeviceId":np["treasureDeviceId"],"treasureDeviceLv":owned["treasureDeviceLv1"]}).as_object().context("owned combat fields")? {actor[field]=value.clone();}
        if sid == 800100 && ([17, 20].contains(&form) || temporary && form == 19) {
            let form = one(
                self.group("mstSvtLimitAdd", sid)
                    .into_iter()
                    .filter(|r| r["limitCount"] == form),
                false,
            )?
            .context("Starter passive form")?;
            actor["classPassive"] = form["script"]["overwriteClassPassive"].clone();
        }
        let class = one(
            list(self.master, "mstClass").filter(|r| r["id"] == svt["classId"]),
            false,
        )?
        .context("owned class")?;
        let mut traits: Vec<_> = list(svt, "individuality")
            .filter(|v| **v != class["individuality"])
            .cloned()
            .collect();
        traits.push(class["individuality"].clone());
        for row in self.group("mstSvtIndividuality", sid) {
            if n(row, "eventId") != 0
                || !(n(row, "startedAt") <= at && at < n(row, "endedAt"))
                || ![-1, form].contains(&n(row, "limitCount"))
            {
                continue;
            }
            if self.condition(n(row, "condType"), n(row, "condId"), n(row, "condNum"), t)? {
                traits.extend(rows(row, "individuality")?.iter().cloned());
            }
        }
        for row in self
            .group("mstSvtLimitAdd", sid)
            .into_iter()
            .filter(|r| r["limitCount"] == form)
        {
            traits.extend(rows(row, "individuality")?.iter().cloned());
        }
        let mut passives: Vec<&Value> = Vec::new();
        for row in self.group("mstSvtPassiveSkill", sid) {
            if n(row, "eventId") != 0 || !self.eligible(row, owned, t, at)? {
                continue;
            }
            ensure!(
                n(row, "commonReleaseId") == 0
                    && empty(&row["condIndividuality"])
                    && empty(&row["script"])
                    && [0, 2].contains(&n(row, "flag")),
                "unadapted permanent passive"
            );
            if let Some(old) = passives.iter_mut().find(|r| r["num"] == row["num"]) {
                ensure!(
                    old["priority"] != row["priority"],
                    "duplicate passive priority"
                );
                if n(row, "priority") > n(old, "priority") {
                    *old = row;
                }
            } else {
                passives.push(row);
            }
        }
        rows_mut(&mut actor, "classPassive")?.extend(passives.iter().map(|r| r["skillId"].clone()));
        ensure!(
            list(&actor, "classPassive").all(|v| v
                .as_i64()
                .is_some_and(|id| self.ids["mstSkill"].contains(&id))),
            "owned passive reference missing"
        );
        let unlock = one(
            list(t, "userSvtAppendPassiveSkill").filter(|r| r["svtId"] == sid),
            true,
        )?;
        let levels = one(
            list(t, "userSvtAppendPassiveSkillLv").filter(|r| r["userSvtId"] == owned["id"]),
            true,
        )?;
        let mut mapping = BTreeMap::new();
        if let Some(levels) = levels {
            let nums = rows(levels, "appendPassiveSkillNums")?;
            let lvs = rows(levels, "appendPassiveSkillLvs")?;
            ensure!(nums.len() == lvs.len(), "invalid append level arrays");
            for (num, lv) in nums.iter().zip(lvs) {
                let num = num.as_i64().context("append number")?;
                ensure!(
                    mapping.insert(num, lv.clone()).is_none()
                        && unlock.is_some_and(|r| list(r, "unlockNums").any(|v| *v == num)),
                    "append level lacks unique unlock"
                );
            }
        }
        if let Some(unlock) = unlock {
            for num in list(unlock, "unlockNums") {
                let row = one(
                    self.group("mstSvtAppendPassiveSkill", sid)
                        .into_iter()
                        .filter(|r| r["num"] == *num),
                    false,
                )?
                .context("append definition")?;
                let id = integer(row, "skillId")?;
                ensure!(
                    self.ids["mstSkill"].contains(&id),
                    "append skill reference missing"
                );
                let lv = mapping
                    .get(&num.as_i64().context("append number")?)
                    .cloned()
                    .unwrap_or(json!(1));
                ensure!(
                    lv.as_i64().is_some_and(|v| (1..=10).contains(&v)),
                    "invalid append level"
                );
                rows_mut(&mut actor, "appendPassiveSkillIds")?.push(json!(id));
                rows_mut(&mut actor, "appendPassiveSkillLvs")?.push(lv);
            }
        }
        for (table, field, default) in [
            (
                "userSvtCommandCode",
                "userCommandCodeIds",
                json!([-1, -1, -1, -1, -1]),
            ),
            (
                "userSvtCommandCard",
                "commandCardParam",
                json!([0, 0, 0, 0, 0]),
            ),
        ] {
            let row = one(list(t, table).filter(|r| r["svtId"] == sid), true)?;
            let values = row.map_or(default, |r| r[field].clone());
            let values = values.as_array().context("command card values")?;
            ensure!(
                values.len() == 5 && values.iter().all(|v| v.as_i64().is_some()),
                "invalid command card array"
            );
            for value in values {
                let value = value.as_i64().context("command card value")?;
                if table == "userSvtCommandCode" {
                    if value <= 0 {
                        ensure!([-1, 0].contains(&value), "invalid command code marker");
                        continue;
                    }
                    let own = one(
                        list(t, "userCommandCode").filter(|r| r["id"] == value),
                        false,
                    )?
                    .context("owned command code")?;
                    ensure!(
                        list(self.master, "mstCommandCodeSkill")
                            .any(|r| r["commandCodeId"] == own["commandCodeId"]),
                        "command code skill missing"
                    );
                } else {
                    ensure!(
                        (0..=500).contains(&value),
                        "invalid command card enhancement"
                    );
                }
            }
            actor[field] = json!(values);
        }
        let (passive, spells) = self.board(n(svt, "classId"), t)?;
        actor["classBoardAddPassiveSkills"] = passive;
        actor["classBoardAddCommandSpells"] = spells;
        if let Some(grand) = one(
            list(t, "userSvtGrand").filter(|r| r["userSvtId"] == owned["id"]),
            true,
        )? {
            let detail = one(
                list(self.master, "mstGrandGraphDetail").filter(|r| {
                    r["grandGraphId"] == grand["grandGraphId"] && r["baseClassId"] == svt["classId"]
                }),
                false,
            )?
            .context("Grand detail")?;
            ensure!(grand["grandSvt"] == 1, "unsupported Grand state");
            actor["grandSvt"] = grand["grandSvt"].clone();
            actor["adjustGrandHp"] = detail["adjustHp"].clone();
            actor["adjustGrandAtk"] = detail["adjustAtk"].clone();
            for (field, adjust) in [("hp", "adjustHp"), ("atk", "adjustAtk")] {
                actor[field] = json!(
                    integer(&actor, field)?
                        .checked_add(integer(detail, adjust)?)
                        .context("Grand stat overflow")?
                );
            }
            traits.extend(rows(detail, "adjustIndividuality")?.iter().cloned());
        }
        actor["individuality"] = json!(traits);
        Ok(actor)
    }

    /// Frozen local friend/nonfriend support. Reassign only colliding actor
    /// identities and retain the donor's current NP level, including zero.
    pub fn borrowed(
        &self,
        selection: &Value,
        at: i64,
        reserved: &[i64],
    ) -> Result<(Vec<Value>, Vec<i64>)> {
        ensure!(
            selection["sha256"]
                == digest(&lsg_crypto_codec::json_encode_without(selection, "sha256")?),
            "frozen support snapshot changed"
        );
        ensure!(
            [1, 2].contains(&integer(selection, "follower_type")?),
            "ordinary local support required"
        );
        let tables = &selection["tables"];
        let leader = &selection["leader"];
        ensure!(
            tables["userGame"][0]["userId"] == selection["scope"]
                && leader["userId"] == selection["scope"],
            "support snapshot owner differs"
        );
        let mut source = one(
            list(tables, "userSvt").filter(|r| r["id"] == leader["userSvtId"]),
            false,
        )?
        .context("support servant missing")?
        .clone();
        let level = source["treasureDeviceLv1"].clone();
        if level == 0 {
            source["treasureDeviceLv1"] = json!(1);
        }
        let mut actor = self.actor(&source, tables, at, &[], false)?;
        let mut used: BTreeSet<_> = reserved.iter().copied().collect();
        let mut allocate = |id: i64| -> Result<i64> {
            let mut id = id;
            if used.contains(&id) {
                id = 898000000000001;
                while used.contains(&id) {
                    id = id
                        .checked_add(1)
                        .context("support actor namespace exhausted")?;
                }
            }
            used.insert(id);
            Ok(id)
        };
        actor["id"] = json!(allocate(integer(&source, "id")?)?);
        actor["treasureDeviceLv"] = level;
        let mut result = vec![actor];
        let mut equips = Vec::new();
        let equip = n(&leader["equipTarget1"], "userSvtId");
        if equip != 0 {
            let owned = one(list(tables, "userSvt").filter(|r| r["id"] == equip), false)?
                .context("support equipment missing")?;
            let mut actor = self.actor(owned, tables, at, &[], false)?;
            let id = allocate(equip)?;
            actor["id"] = json!(id);
            equips.push(id);
            result.push(actor);
        }
        result[0]["equipTargetId1"] = json!(equips.first().copied().unwrap_or(0));
        result[0]["equipTargetId2"] = json!(0);
        result[0]["equipTargetId3"] = json!(0);
        Ok((result, equips))
    }

    fn model(&self, sid: i64, form: i64) -> Result<String> {
        ensure!(sid > 0 && form >= 0, "invalid battle model identity");
        let mapping = one(
            self.group("mstSvtLimitAdd", sid)
                .into_iter()
                .filter(|r| r["limitCount"] == form),
            true,
        )?;
        let id = mapping.map_or(sid, |r| n(r, "battleCharaId"));
        ensure!(id > 0, "invalid mapped battle model");
        Ok(format!("Servants/{id}"))
    }
    pub fn resources(&self, actors: &[Value]) -> Result<BTreeSet<String>> {
        let mut names = BTreeSet::new();
        for actor in actors.iter().filter(|r| r.get("equipTargetId1").is_some()) {
            let sid = if n(actor, "imageSvtId") != 0 {
                n(actor, "imageSvtId")
            } else {
                integer(actor, "svtId")?
            };
            names.insert(self.model(sid, integer(actor, "dispLimitCount")?)?);
            if actor["svtId"] == 800100 {
                let form = integer(actor, "dispLimitCount")?;
                let sequences: Vec<i64> = match form {
                    17 => vec![800190, 800191],
                    20 => vec![800210, 800211],
                    18 | 19 if [800196, 800197].contains(&n(actor, "treasureDeviceId")) => {
                        let np = one(
                            list(self.master, "mstTreasureDevice")
                                .filter(|r| r["id"] == actor["treasureDeviceId"]),
                            false,
                        )?
                        .context("temporary Starter NP resource")?;
                        vec![integer(np, "seqId")?]
                    }
                    _ => vec![],
                };
                for sequence in sequences {
                    ensure!(
                        self.source_pinned && sequence > 0,
                        "Starter NP resource requires pinned native source"
                    );
                    names.insert(format!("NoblePhantasm/{sequence}"));
                    names.insert(format!("NoblePhantasm/Sequence/{sequence}"));
                }
            }
            if actor["svtId"] == 600700 && actor["treasureDeviceId"] == 600702 {
                ensure!(
                    self.source_pinned && (1..=5).contains(&integer(actor, "treasureDeviceLv")?),
                    "Hyde transformation requires pinned native effects"
                );
                names.insert(self.model(600710, integer(actor, "dispLimitCount")?)?);
            }
            if actor["svtId"] == 304800 && actor["skillId3"] == 888550 {
                ensure!(
                    self.source_pinned && (1..=10).contains(&integer(actor, "skillLv3")?),
                    "Melusine transformation requires pinned native effects"
                );
                names.insert(self.model(304800, 3)?);
            }
        }
        Ok(names)
    }
    fn cost(&self, owned: &Value) -> Result<i64> {
        let sid = integer(owned, "svtId")?;
        let svt = self.svts.get(&sid).context("party cost servant")?;
        let form = one(
            self.group("mstSvtLimitAdd", sid)
                .into_iter()
                .filter(|r| r["limitCount"] == owned["dispLimitCount"]),
            true,
        )?;
        let value = form
            .and_then(|r| r["script"].get("overwriteCost"))
            .unwrap_or(&svt["cost"]);
        let value = value.as_i64().context("native form cost")?;
        ensure!(
            (0..=i32::MAX as i64).contains(&value),
            "native form cost outside range"
        );
        Ok(value)
    }
    /// The caller supplies the immutable, verified asset registry for the
    /// enclosing setup transaction. A missing resource refuses the whole plan.
    pub fn build(
        &self,
        template: &Value,
        t: &Value,
        deck_id: i64,
        at: i64,
        mut check_resources: impl FnMut(&BTreeSet<String>) -> Result<()>,
    ) -> Result<Value> {
        let deck = one(list(t, "userDeck").filter(|r| r["id"] == deck_id), false)?
            .context("owned deck missing")?;
        let saved = &deck["deckInfo"];
        ensure!(
            rows(saved, "waveSvts")?.is_empty(),
            "wave-specific owned party requires a native restriction policy"
        );
        ensure!(
            list(t, "userEquip").any(|r| r["id"] == saved["userEquipId"]),
            "master equipment ownership missing"
        );
        let mut slots = rows(saved, "svts")?.iter().collect::<Vec<_>>();
        ensure!(slots.len() == 6, "six native formation slots required");
        for field in ["id", "initPos"] {
            let mut positions = slots
                .iter()
                .map(|r| integer(r, field))
                .collect::<Result<Vec<_>>>()?;
            positions.sort();
            ensure!(
                positions == [1, 2, 3, 4, 5, 6],
                "invalid native formation identities"
            );
        }
        slots.sort_by_key(|r| n(r, "id"));
        ensure!(
            slots.iter().all(|r| r["isFollowerSvt"].is_boolean()),
            "boolean follower flags required"
        );
        let support_count = slots.iter().filter(|r| r["isFollowerSvt"] == true).count();
        ensure!(support_count <= 1, "multiple support slots unsupported");
        let mut info = template["battleInfo"].clone();
        let prototypes = rows(&info["myDeck"], "svts")?;
        ensure!(!prototypes.is_empty(), "native slot prototype missing");
        let mut support = if support_count > 0 {
            Some(
                one(
                    prototypes.iter().filter(|r| r["isFollowerSvt"] == true),
                    false,
                )?
                .context("archived support slot missing")?
                .clone(),
            )
        } else {
            None
        };
        let prototype = support
            .as_ref()
            .or_else(|| prototypes.iter().find(|r| r["isFollowerSvt"] == false))
            .context("native owned slot prototype")?
            .clone();
        let mut used = BTreeSet::new();
        if let Some(support) = &support {
            let guest = integer(support, "userSvtId")?;
            ensure!(guest > 0, "missing guest actor");
            used.insert(guest);
            for id in rows(support, "userSvtEquipIds")? {
                let id = id.as_i64().context("support equipment reference")?;
                ensure!(
                    id == 0 || id > 0 && used.insert(id),
                    "invalid guest equipment"
                );
            }
        }
        let mut actors: Vec<_> = rows(&info, "userSvt")?
            .iter()
            .filter(|r| r["id"].as_i64().is_some_and(|id| used.contains(&id)))
            .cloned()
            .collect();
        ensure!(
            actors.len() == used.len(),
            "archived support actor references missing"
        );
        inventory::unique_inventory(t)?;
        let mut owned = BTreeMap::new();
        for row in list(t, "userSvt") {
            owned.insert(integer(row, "id")?, row);
        }
        if let Some(guest) = &mut support {
            separate_guest(guest, &mut actors, &owned.keys().copied().collect())?;
            used = actors
                .iter()
                .map(|a| integer(a, "id"))
                .collect::<Result<_>>()?;
        }
        let mut cost = 0_i64;
        let mut new_slots = Vec::new();
        for slot in slots {
            ensure!(
                n(slot, "svtId") == 0
                    && n(slot, "npcFollowerSvtId") == 0
                    && n(slot, "equipTarget2SkillChange") == 0,
                "NPC or secondary equipment needs dedicated formation policy"
            );
            if slot["isFollowerSvt"] == true {
                let mut next = support.as_ref().context("support binding")?.clone();
                next["id"] = slot["id"].clone();
                next["initPos"] = slot["initPos"].clone();
                new_slots.push(next);
                continue;
            }
            let id = integer(slot, "userSvtId")?;
            let equipment = rows(slot, "userSvtEquipIds")?
                .iter()
                .map(|v| v.as_i64().context("owned equipment ID"))
                .collect::<Result<Vec<_>>>()?;
            if id == 0 {
                ensure!(
                    equipment.iter().all(|v| *v == 0),
                    "equipment assigned to empty slot"
                );
                continue;
            }
            let refs: Vec<_> = std::iter::once(id)
                .chain(equipment.iter().copied().filter(|v| *v != 0))
                .collect();
            let unique: BTreeSet<_> = refs.iter().copied().collect();
            ensure!(
                unique.len() == refs.len() && unique.is_disjoint(&used),
                "duplicate party or equipment ID"
            );
            used.extend(unique);
            for id in &refs {
                ensure!(
                    owned
                        .get(id)
                        .is_some_and(|o| self.svts.contains_key(&n(o, "svtId"))),
                    "unowned or unknown party actor"
                );
            }
            ensure!(
                [1, 2].contains(&n(self.svts[&n(owned[&id], "svtId")], "type")),
                "owned party slot is not a servant"
            );
            ensure!(
                refs[1..]
                    .iter()
                    .all(|id| self.svts[&n(owned[id], "svtId")]["type"] == 6),
                "owned equipment is not a craft essence"
            );
            actors.push(self.actor(owned[&id], t, at, &refs[1..], false)?);
            for id in &refs[1..] {
                actors.push(self.actor(owned[id], t, at, &[], false)?);
            }
            for id in &refs {
                cost = cost
                    .checked_add(self.cost(owned[id])?)
                    .context("party cost overflow")?;
            }
            let mut next = prototype.clone();
            for (field,value) in json!({"id":slot["id"],"initPos":slot["initPos"],"userSvtId":id,"userSvtEquipIds":&refs[1..],"isFollowerSvt":false,"followerType":0}).as_object().context("native slot fields")? {next[field]=value.clone();}
            new_slots.push(next);
        }
        ensure!(
            new_slots.iter().any(|r| r["isFollowerSvt"] == false),
            "owned party member required"
        );
        ensure!(
            cost <= integer(&t["userGame"][0], "costMax")?,
            "party exceeds saved master cost limit"
        );
        check_resources(&self.resources(&actors)?)?;
        for (index, slot) in new_slots.iter_mut().enumerate() {
            slot["uniqueId"] = json!(index + 1);
        }
        info["userSvt"] = json!(actors);
        info["deckNo"] = deck["deckNo"].clone();
        info["userEquipId"] = saved["userEquipId"].clone();
        info["myDeck"] = json!({"svts":new_slots,"userEquipId":saved["userEquipId"],"waveSvts":[]});
        let mut battle = template.clone();
        battle["battleInfo"] = info;
        if support_count == 0 {
            for field in [
                "followerId",
                "followerType",
                "followerClassId",
                "followerSupportDeckId",
            ] {
                battle[field] = json!(0);
            }
        }
        Ok(battle)
    }
}

// Archived guests and player cards can have identical original numbers.
// Only the guest's combat copy moves, including its equipment references.
fn separate_guest(slot: &mut Value, actors: &mut [Value], reserved: &BTreeSet<i64>) -> Result<()> {
    let mut used = reserved.clone();
    let mut ids = BTreeSet::new();
    for actor in actors.iter() {
        let id = integer(actor, "id")?;
        ensure!(id > 0 && ids.insert(id), "ambiguous archived actor");
        used.insert(id);
    }
    let mut mapping = BTreeMap::new();
    let mut next = 898_000_000_000_001_i64;
    for id in ids.intersection(reserved) {
        while !used.insert(next) {
            next = next.checked_add(1).context("guest actor space exhausted")?;
        }
        mapping.insert(*id, next);
    }
    let remap = |v: &mut Value| {
        if let Some(id) = v.as_i64().and_then(|id| mapping.get(&id)) {
            *v = json!(id);
        }
    };
    remap(&mut slot["userSvtId"]);
    for gear in rows_mut(slot, "userSvtEquipIds")? {
        remap(gear);
    }
    for actor in actors {
        remap(&mut actor["id"]);
        for field in ["equipTargetId1", "equipTargetId2", "equipTargetId3"] {
            if let Some(v) = actor.get_mut(field) {
                remap(v);
            }
        }
    }
    Ok(())
}

#[test]
fn archived_support_collision_preserves_definitions_and_positions() -> Result<()> {
    let mut slot =
        json!({"id":1,"initPos":1,"userSvtId":1,"userSvtEquipIds":[2],"svtEquipIds":[2]});
    let mut actors = [
        json!({"id":1,"svtId":1,"equipTargetId1":2}),
        json!({"id":2,"svtId":2}),
    ];
    let own = BTreeSet::from([1, 2, 898_000_000_000_001]);
    separate_guest(&mut slot, &mut actors, &own)?;
    assert_eq!(slot["id"], 1);
    assert_eq!(slot["svtEquipIds"][0], 2);
    assert_eq!(actors[0]["svtId"], 1);
    assert_eq!(actors[0]["id"], slot["userSvtId"]);
    assert_eq!(actors[0]["equipTargetId1"], slot["userSvtEquipIds"][0]);
    assert_eq!(actors[1]["id"], slot["userSvtEquipIds"][0]);
    assert_ne!(actors[0]["id"], actors[1]["id"]);
    assert!(
        actors
            .iter()
            .all(|r| !own.contains(&r["id"].as_i64().unwrap()))
    );
    Ok(())
}

pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let party = Party::new(&master, &pin);
    let file = std::fs::File::open(path)?;
    let mut slots = BTreeMap::new();
    let mut count = 0;
    let mut rejected = 0;
    for case in
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>()
    {
        let case = case?;
        let slot = case["slot"].as_u64().context("party vector slot")?;
        if case["kind"] == "slot" {
            ensure!(
                case["source_master_sha256"] == pin
                    && slots.insert(slot, case["tables"].clone()).is_none(),
                "party source or slot binding differs"
            );
            continue;
        }
        let base = slots.get(&slot).context("party slot header")?;
        let tables = if let Some(overrides) = case["overrides"].as_object() {
            let mut tables = base.clone();
            tables
                .as_object_mut()
                .context("party tables")?
                .extend(overrides.clone());
            std::borrow::Cow::Owned(tables)
        } else {
            std::borrow::Cow::Borrowed(base)
        };
        let equipment = rows(&case, "equipment")?
            .iter()
            .map(|v| v.as_i64().context("vector equipment ID"))
            .collect::<Result<Vec<_>>>()?;
        let result = if case["kind"] == "native" {
            party.native(
                &case["template"],
                &tables,
                integer(&case, "at")?,
                case.get("selection").filter(|v| !v.is_null()),
            )
        } else if case["kind"] == "build" {
            party.build(
                &case["template"],
                &tables,
                integer(&case, "deck")?,
                integer(&case, "at")?,
                |names| {
                    if let Some(expected) = case["resource_names"].as_array() {
                        let expected = expected
                            .iter()
                            .map(|v| v.as_str().map(str::to_owned).context("resource name"))
                            .collect::<Result<BTreeSet<_>>>()?;
                        ensure!(
                            *names == expected,
                            "party model resource dependencies differ"
                        );
                    }
                    Ok(())
                },
            )
        } else if case["kind"] == "borrowed" {
            let reserved = rows(&case, "reserved")?
                .iter()
                .map(|v| v.as_i64().context("reserved actor identity"))
                .collect::<Result<Vec<_>>>()?;
            let selection = json!({"tables":*tables,"scope":case["scope"],"leader":case["leader"],"follower_type":case["follower_type"],"sha256":case["selection_sha256"]});
            party
                .borrowed(&selection, integer(&case, "at")?, &reserved)
                .map(|(actors, equips)| json!({"actors":actors,"equips":equips}))
        } else {
            party.actor(
                &case["owned"],
                &tables,
                integer(&case, "at")?,
                &equipment,
                case["temporary_starter"] == true
                    || case[crate::byo::label("Temporary actor field")] == true,
            )
        };
        if case["rejected"] == true {
            ensure!(
                result.is_err(),
                "expected party rejection {}",
                case["label"]
            );
            rejected += 1;
        } else {
            let actual = result.with_context(|| format!("party {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "party mismatch {}: {}",
                case["label"],
                super::first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        count += 1;
    }
    ensure!(
        count > 0 && slots.len() == 4,
        "four-slot party vectors required"
    );
    Ok(
        json!({"passed":true,"cases":count,"rejected":rejected,"slots":slots.len(),"single_decoded_master":true}),
    )
}
