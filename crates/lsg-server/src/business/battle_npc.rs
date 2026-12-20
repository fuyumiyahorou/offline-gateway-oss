//! Fixed support actors with borrower-dependent passives and native NPC traits.
use super::battle_party::Party;
use super::*;
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn int(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("integer NPC {k} required"))
}
fn list<'a>(v: &'a Value, k: &str) -> impl DoubleEndedIterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
fn unique<'a>(
    mut rows: impl Iterator<Item = &'a Value>,
    optional: bool,
) -> Result<Option<&'a Value>> {
    let row = rows.next();
    ensure!(
        rows.next().is_none() && (optional || row.is_some()),
        "missing or duplicate NPC reference"
    );
    Ok(row)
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
fn append_unique(values: &mut Vec<Value>, extra: impl Iterator<Item = Value>) {
    for value in extra {
        if !values.contains(&value) {
            values.push(value);
        }
    }
}
pub(super) fn condition(
    master: &Value,
    party: &Party<'_>,
    t: &Value,
    kind: i64,
    target: i64,
    num: i64,
    at: i64,
) -> Result<bool> {
    Ok(match kind {
        1 | 36 => {
            let clear = if num >= 1 && num == target {
                false
            } else {
                npc_release::quest(master, t, target, 0, at)?
            };
            if kind == 36 { !clear } else { clear }
        }
        46 | 47 => {
            ensure!(num > 0, "positive NPC phase threshold required");
            let value = npc_release::quest(master, t, target, num, at)?;
            if kind == 47 { !value } else { value }
        }
        113 => npc_release::common(master, t, target, at)?,
        _ => party.condition(kind, target, num, t)?,
    })
}
pub fn script(value: &Value) -> Result<Value> {
    if value.is_object() {
        return Ok(value.clone());
    }
    let source = value.as_str().context("saved NPC script")?;
    ensure!(source.len() <= 1_000_000, "NPC script too long");
    let chars: Vec<_> = source.chars().collect();
    let mut text = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in chars.iter().copied().enumerate() {
        if quoted {
            text.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
            }
        } else if ch == '"' {
            quoted = true;
            text.push(ch);
        } else if ch == ',' {
            let next = chars[index + 1..].iter().find(|c| !c.is_whitespace());
            if next.is_none_or(|c| !['}', ']'].contains(c)) {
                text.push(ch);
            }
        } else {
            text.push(ch);
        }
    }
    let parsed: Value = serde_json::from_str(&text)?;
    ensure!(parsed.is_object(), "NPC script object required");
    Ok(parsed)
}
pub struct Npcs<'a> {
    master: &'a Value,
    party: Party<'a>,
    svts: BTreeMap<i64, &'a Value>,
    skills: BTreeSet<i64>,
    nps: BTreeSet<i64>,
}
impl<'a> Npcs<'a> {
    pub fn new(master: &'a Value, pin: &str) -> Self {
        Self {
            master,
            party: Party::npc(master, pin),
            svts: list(master, "mstSvt").map(|r| (n(r, "id"), r)).collect(),
            skills: if master.get("skillIds").is_some() {
                list(master, "skillIds").filter_map(Value::as_i64).collect()
            } else {
                list(master, "mstSkill").map(|r| n(r, "id")).collect()
            },
            nps: list(master, "mstTreasureDevice")
                .map(|r| n(r, "id"))
                .collect(),
        }
    }
    fn cond(&self, t: &Value, kind: i64, target: i64, num: i64, at: i64) -> Result<bool> {
        condition(self.master, &self.party, t, kind, target, num, at)
    }
    fn changed(&self, sid: i64, t: &Value, at: i64) -> Result<Option<&'a Value>> {
        let mut rows: Vec<_> = list(self.master, "mstSvtChange")
            .filter(|r| r["svtId"] == sid)
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(n(r, "priority")));
        for row in rows {
            if self.cond(
                t,
                n(row, "condType"),
                n(row, "condTargetId"),
                n(row, "condValue"),
                at,
            )? {
                return Ok(Some(row));
            }
        }
        Ok(None)
    }
    fn combat(&self, original: &Value, slot_script: &Value, t: &Value, at: i64) -> Result<Value> {
        let mut source = original.clone();
        let flag = int(&source, "flag")?;
        if (flag & 16 != 0 || !empty(&slot_script["svt_change"]))
            && let Some(active) = self.changed(n(&source, "svtId"), t, at)?
        {
            if flag & 16 != 0 {
                let before = rows(active, "beforeTreasureDeviceIds")?;
                let after = rows(active, "afterTreasureDeviceIds")?;
                ensure!(
                    before.len() == after.len()
                        && before
                            .iter()
                            .map(Value::to_string)
                            .collect::<BTreeSet<_>>()
                            .len()
                            == before.len(),
                    "invalid NPC NP change mapping"
                );
                if let Some(index) = before.iter().position(|v| *v == source["treasureDeviceId"]) {
                    source["treasureDeviceId"] = after[index].clone();
                }
            }
            let mut replacement = json!(-1);
            for row in list(&slot_script["svt_change"], "td") {
                if row["priority"] == active["priority"] {
                    replacement = row["value"].clone();
                }
            }
            if replacement != -1 {
                ensure!(
                    replacement.as_i64().is_some_and(|v| v >= 0),
                    "invalid NPC script NP override"
                );
                source["treasureDeviceId"] = replacement;
            }
        }
        source["flag"] = json!(
            (flag & !16)
                | if source["treasureDeviceId"] == 0 {
                    4
                } else {
                    0
                }
        );
        source["individuality"] = json!("NONE");
        Ok(source)
    }
    pub fn name(&self, selection: &Value, at: i64) -> Result<String> {
        let source = unique(
            list(selection, "definitions")
                .filter(|r| r["id"] == selection["wrapper"]["leaderSvtId"]),
            false,
        )?
        .context("NPC name definition")?;
        if n(source, "flag") & 2 != 0 {
            return Ok("Unknown".into());
        }
        let script = script(&selection["wrapper"]["npcScript"])?;
        let support = script
            .get("supportName")
            .map_or(Some(""), Value::as_str)
            .context("NPC support name")?;
        if !support.is_empty() {
            return Ok(support.into());
        }
        let active = self.changed(n(source, "svtId"), &selection["borrower_tables"], at)?;
        if let Some(active) = active {
            let mut name = "";
            for row in list(&script["svt_change"], "name") {
                if row["priority"] == active["priority"] {
                    name = row["value"].as_str().context("NPC change name")?;
                }
            }
            if !name.is_empty() {
                return Ok(name.into());
            }
        }
        let name = source.get("name").and_then(Value::as_str).unwrap_or("");
        if !["", "NONE"].contains(&name) {
            return Ok(name.into());
        }
        if let Some(active) = active
            && let Some(name) = active["name"].as_str()
            && !name.is_empty()
        {
            return Ok(name.into());
        }
        let form = unique(
            self.party
                .group("mstSvtLimitAdd", n(source, "svtId"))
                .into_iter()
                .filter(|r| r["limitCount"] == source["limitCount"]),
            true,
        )?;
        let name = form
            .and_then(|r| r["script"].get("overWriteServantName"))
            .map_or(Some(""), Value::as_str)
            .context("NPC form name")?;
        if !name.is_empty() {
            return Ok(name.into());
        }
        Ok(self
            .svts
            .get(&n(source, "svtId"))
            .context("NPC servant name")?["name"]
            .as_str()
            .context("NPC name text")?
            .into())
    }
    fn traits(&self, source: &Value, t: &Value, at: i64, stage: i64) -> Result<Value> {
        let sid = int(source, "svtId")?;
        let svt = self.svts.get(&sid).context("NPC traits servant")?;
        let delta = unique(
            list(self.master, "npcSvtFollowerIndividuality")
                .filter(|r| r["npcSvtFollowerId"] == source["id"]),
            true,
        )?;
        if delta.is_none() && source["individuality"] != "NONE" {
            let text = source["individuality"]
                .as_str()
                .context("NPC trait override")?;
            let values: Vec<i64> = serde_json::from_str(text)?;
            ensure!(
                values.iter().all(|v| *v > 0),
                "positive NPC trait override IDs required"
            );
            return Ok(json!(values));
        }
        let mut values = rows(svt, "individuality")?.clone();
        let mut timed = Vec::new();
        for row in self.party.group("mstSvtIndividuality", sid) {
            if ![-1, n(source, "limitCount")].contains(&n(row, "limitCount"))
                || !(n(row, "startedAt") <= at && at < n(row, "endedAt"))
            {
                continue;
            }
            if let Some(event) = list(self.master, "mstEvent").find(|r| r["id"] == row["eventId"])
                && !(n(event, "startedAt") <= at && at < n(event, "endedAt"))
            {
                continue;
            }
            if self.cond(
                t,
                n(row, "condType"),
                n(row, "condId"),
                n(row, "condNum"),
                at,
            )? {
                timed.extend(rows(row, "individuality")?.iter().cloned());
            }
        }
        let limit = [0, 2, 4]
            .get((stage - 1) as usize)
            .context("NPC presentation stage")?
            .min(&n(source, "limitCount"))
            .to_owned();
        let form = unique(
            self.party
                .group("mstSvtLimitAdd", sid)
                .into_iter()
                .filter(|r| r["limitCount"] == limit),
            true,
        )?;
        let extra = form
            .map(|r| rows(r, "individuality"))
            .transpose()?
            .cloned()
            .unwrap_or_default();
        if delta.is_none() {
            values.extend(timed);
            values.extend(extra);
            if let Some(form) = form
                && form["attri"] != -1
            {
                let attributes: BTreeMap<_, _> = list(self.master, "mstAttri")
                    .map(|r| (n(r, "attriValue"), n(r, "individuality")))
                    .collect();
                let old = attributes
                    .get(&n(svt, "attri"))
                    .context("NPC old attribute")?;
                let new = attributes
                    .get(&n(form, "attri"))
                    .context("NPC new attribute")?;
                let found = values.contains(&json!(old));
                values = values
                    .into_iter()
                    .filter(|v| *v != *old || *new > 0)
                    .map(|v| if v == *old { json!(new) } else { v })
                    .collect();
                if *new > 0 && !found {
                    values.push(json!(new));
                }
            }
            return Ok(json!(values));
        }
        for addition in [extra, timed] {
            if !addition.is_empty() {
                let mut joined = Vec::new();
                append_unique(&mut joined, values.into_iter().chain(addition));
                values = joined;
            }
        }
        let delta = rows(delta.context("NPC trait delta")?, "individuality")?;
        let additions: Vec<_> = delta
            .iter()
            .filter(|v| v.as_i64().is_some_and(|n| n > 0))
            .cloned()
            .collect();
        if !additions.is_empty() {
            let mut joined = Vec::new();
            append_unique(&mut joined, values.into_iter().chain(additions));
            values = joined;
        }
        let removed: BTreeSet<_> = delta
            .iter()
            .filter_map(Value::as_i64)
            .filter(|v| *v < 0)
            .map(|v| -v)
            .collect();
        values.retain(|v| !v.as_i64().is_some_and(|n| removed.contains(&n)));
        Ok(json!(values))
    }
    fn quest_progress(&self, q: i64, t: &Value, at: i64) -> Result<Option<Value>> {
        ensure!(
            list(self.master, "mstQuest").any(|r| r["id"] == q),
            "NPC passive quest reference missing"
        );
        let Some(row) = unique(list(t, "userQuest").filter(|r| r["questId"] == q), true)? else {
            return Ok(None);
        };
        ensure!(
            rows(t, "userGame")?.len() == 1
                && row["userId"] == t["userGame"][0]["userId"]
                && int(row, "clearNum")? >= 0
                && int(row, "questPhase")? >= 0,
            "NPC passive quest progress owner or counters differ"
        );
        let mut result = row.clone();
        if !self.cond(t, 1, q, 0, at)? {
            result["clearNum"] = json!(0);
        }
        let phase = n(row, "questPhase");
        if phase == 0 || !self.cond(t, 46, q, phase, at)? {
            result["questPhase"] = json!(0);
        }
        Ok(Some(result))
    }
    fn complete(&self, q: i64, t: &Value, at: i64) -> Result<bool> {
        ensure!(
            !list(self.master, "mstQuestScriptMaterialNext").any(|r| r["questId"] == q),
            "NPC material group completion requires its native adapter"
        );
        Ok(self
            .quest_progress(q, t, at)?
            .is_some_and(|r| n(&r, "clearNum") > 0))
    }
    fn event(&self, id: i64, t: &Value, at: i64) -> Result<bool> {
        ensure!(id >= 0, "invalid NPC passive event ID");
        if id == 0 {
            return Ok(false);
        }
        if let Some(filter) = unique(
            list(self.master, "mstEventFilter").filter(|r| r["id"] == id && r["type"] == 0),
            true,
        )? {
            let open = int(filter, "openQuestId")?;
            let close = int(filter, "closeQuestId")?;
            ensure!(open >= 0 && close >= 0, "invalid NPC event filter");
            if open > 0 && !self.complete(open, t, at)?
                || close > 0 && self.complete(close, t, at)?
            {
                return Ok(false);
            }
        }
        self.party.event(id, t, at)
    }
    fn passives(&self, source: &Value, t: &Value, at: i64) -> Result<Value> {
        let sid = int(source, "svtId")?;
        let svt = self.svts.get(&sid).context("NPC passive servant")?;
        ensure!(
            rows(t, "userGame")?.len() == 1,
            "NPC passive account required"
        );
        let collection = unique(
            list(t, "userSvtCollection").filter(|r| r["svtId"] == sid),
            true,
        )?;
        ensure!(
            collection.is_none_or(|r| r["userId"] == t["userGame"][0]["userId"]),
            "NPC collection owner differs"
        );
        let level = collection
            .map(|r| int(r, "maxLv"))
            .transpose()?
            .unwrap_or(0);
        let limit = collection
            .map(|r| int(r, "maxLimitCount"))
            .transpose()?
            .unwrap_or(0);
        ensure!(
            (0..i32::MAX as i64 + 1).contains(&level) && (0..=4).contains(&limit),
            "invalid NPC collection maxima"
        );
        let additions = self.party.group("mstSvtLimitAdd", sid);
        let mut intrinsic = rows(svt, "classPassive")?.clone();
        if ![1, 2].contains(&n(svt, "type")) || svt["limitMax"] != 4 {
            ensure!(
                additions
                    .iter()
                    .all(|r| r["script"].get("overwriteClassPassive").is_none()),
                "unadapted special NPC passive form"
            );
        } else {
            let image = [0, 1, 1, 2, 2][limit as usize];
            let mut sealed = limit;
            if let Some(row) = unique(
                list(self.master, "mstSvtLimitImage")
                    .filter(|r| r["svtId"] == sid && r["limitCount"] == limit),
                true,
            )? && !self.cond(
                t,
                n(row, "condType"),
                n(row, "condTargetId"),
                n(row, "condNum"),
                at,
            )? {
                sealed = int(row, "defaultLimitCount")?;
            }
            ensure!((0..=4).contains(&sealed), "invalid NPC sealed class limit");
            let form = [0, 2, 4][image].min(sealed);
            if let Some(row) = unique(
                additions.into_iter().filter(|r| r["limitCount"] == form),
                true,
            )? && let Some(passive) = row["script"].get("overwriteClassPassive")
            {
                intrinsic = passive
                    .as_array()
                    .context("NPC intrinsic form passives")?
                    .clone();
            }
        }
        let explicit = if empty(&source["passiveSkill"]) {
            vec![]
        } else {
            rows(source, "passiveSkill")?.clone()
        };
        ensure!(
            intrinsic.iter().chain(&explicit).all(|v| v
                .as_i64()
                .is_some_and(|id| id > 0 && self.skills.contains(&id))),
            "NPC intrinsic or explicit passive reference missing"
        );
        ensure!(
            intrinsic.len() <= 20,
            "NPC intrinsic passive slots exceed twenty"
        );
        let mut slots: BTreeMap<i64, Value> = intrinsic
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i as i64 + 1, v))
            .collect();
        let mut groups: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for row in self.party.group("mstSvtPassiveSkill", sid) {
            let num = int(row, "num")?;
            let priority = int(row, "priority")?;
            ensure!(
                (1..=20).contains(&num) && seen.insert((num, priority)),
                "invalid NPC passive slot priority"
            );
            groups.entry(num).or_default().push(row);
        }
        for (num, mut group) in groups {
            group.sort_by_key(|r| std::cmp::Reverse(n(r, "priority")));
            for row in group {
                if self.passive_usable(row, level, limit, t, at)? {
                    slots.insert(num, row["skillId"].clone());
                    break;
                }
            }
        }
        Ok(json!(
            slots.into_values().chain(explicit).collect::<Vec<_>>()
        ))
    }
    fn passive_usable(
        &self,
        row: &Value,
        level: i64,
        limit: i64,
        t: &Value,
        at: i64,
    ) -> Result<bool> {
        let start = int(row, "startedAt")?;
        let end = int(row, "endedAt")?;
        let flag = int(row, "flag")?;
        if !(start <= at && at <= end) || flag & 64 != 0 {
            return Ok(false);
        }
        ensure!([0, 2].contains(&flag), "unadapted NPC passive flag");
        let script = row["script"]
            .as_object()
            .context("NPC passive script object")?;
        ensure!(
            script.keys().all(|k| k == "otherValidEventId"),
            "unadapted NPC passive script"
        );
        let other = script
            .get("otherValidEventId")
            .map_or(Some(0), Value::as_i64)
            .context("NPC alternate passive event")?;
        let event = int(row, "eventId")?;
        ensure!(other >= 0 && event >= 0, "invalid NPC passive event");
        if (other != 0 || event != 0) && !(self.event(event, t, at)? || self.event(other, t, at)?) {
            return Ok(false);
        }
        ensure!(
            empty(&row["condIndividuality"]),
            "NPC passive individuality condition requires another adapter"
        );
        for field in [
            "condLv",
            "condLimitCount",
            "condFriendshipRank",
            "condQuestId",
            "condQuestPhase",
            "commonReleaseId",
        ] {
            ensure!(int(row, field)? >= 0, "invalid NPC passive condition");
        }
        if n(row, "condLv") > level
            || n(row, "condLimitCount") > limit
            || n(row, "condFriendshipRank") > 0
        {
            return Ok(false);
        }
        let q = n(row, "condQuestId");
        let phase = n(row, "condQuestPhase");
        if q != 0 {
            if phase > 0 {
                if !self
                    .quest_progress(q, t, at)?
                    .is_some_and(|r| n(&r, "questPhase") >= phase)
                {
                    return Ok(false);
                }
            } else if !self.complete(q, t, at)? {
                return Ok(false);
            }
        } else {
            ensure!(phase == 0, "NPC passive phase without quest");
        }
        ensure!(
            n(row, "commonReleaseId") == 0 && self.skills.contains(&int(row, "skillId")?),
            "unadapted NPC passive common release or missing skill"
        );
        Ok(true)
    }

    fn equipment_actor(&self, source: &Value, id: i64, t: &Value, at: i64) -> Result<Value> {
        ensure!(
            id > 0 && !list(t, "userSvt").any(|r| r["id"] == id),
            "NPC equipment actor collides with owned entity"
        );
        let sid = int(source, "svtId")?;
        let svt = self.svts.get(&sid).context("NPC CE master")?;
        ensure!(
            svt["type"] == 6,
            "NPC equipment must reference craft essence"
        );
        let level = int(source, "lv")?;
        let limit = int(source, "limitCount")?;
        ensure!(level > 0 && limit >= 0, "invalid NPC CE level or form");
        // The compact master retains only limit zero. Resolve ascended NPC CEs on demand.
        let loaded;
        let forms = if limit > 0 && self.master.as_object().and_then(|o| o.source()).is_some() {
            loaded = pack::group(self.master, "mstSvtLimit", sid)?;
            loaded.as_slice()
        } else {
            rows(self.master, "mstSvtLimit")?
        };
        let form = unique(
            forms
                .iter()
                .filter(|r| r["svtId"] == sid && r["limitCount"] == limit),
            false,
        )
        .context("NPC CE limit lookup")?
        .context("NPC CE limit")?;
        int(form, "lvMax")?;
        for field in ["hpBase", "hpMax", "atkBase", "atkMax"] {
            ensure!(
                (0..1_i64 << 31).contains(&int(form, field)?),
                "NPC CE stat operands outside native range"
            );
        }
        ensure!(
            n(form, "hpBase") <= n(form, "hpMax") && n(form, "atkBase") <= n(form, "atkMax"),
            "invalid NPC CE stat range"
        );
        let curve = unique(
            list(self.master, "mstSvtExp")
                .filter(|r| r["type"] == svt["expType"] && r["lv"] == level),
            true,
        )?;
        let curve = if level == 1 {
            0
        } else {
            int(curve.context("NPC CE growth curve missing")?, "curve")?
        };
        ensure!((0..=1000).contains(&curve), "invalid NPC CE curve");
        let mut owned = json!({"id":id,"svtId":sid,"lv":level,"limitCount":limit,"dispLimitCount":0,"commandCardLimitCount":0,"iconLimitCount":0,"portraitLimitCount":0,"battleVoice":0,"exceedCount":0,"exp":0,"status":0,"skillLv1":1,"skillLv2":1,"skillLv3":1});
        for field in ["hp", "atk"] {
            let base = int(form, &format!("{field}Base"))?;
            let max = int(form, &format!("{field}Max"))?;
            let product = curve
                .checked_mul(max - base)
                .context("NPC CE interpolation overflow")?;
            ensure!(
                product < 1_i64 << 31,
                "NPC CE interpolation exceeds Int32 product"
            );
            owned[field] = json!(base + product / 1000);
        }
        let mut actor = self.party.actor(&owned, t, at, &[], false)?;
        let numbers: BTreeSet<_> = self
            .party
            .group("mstSvtSkill", sid)
            .into_iter()
            .map(|r| n(r, "num"))
            .collect();
        let mut selected = Vec::new();
        for num in numbers {
            if let Some(row) = self
                .party
                .selected("mstSvtSkill", &owned, t, at, num, false)?
            {
                selected.push(row);
            }
        }
        for i in 0..3 {
            actor[format!("skillId{}", i + 1)] =
                selected.get(i).map_or(json!(0), |r| r["skillId"].clone());
            actor[format!("skillLv{}", i + 1)] = json!(1);
        }
        actor["addSkills"] = json!(
            selected
                .into_iter()
                .skip(3)
                .map(|r| json!({"num":r["num"],"skillId":r["skillId"]}))
                .collect::<Vec<_>>()
        );
        Ok(actor)
    }
    /// Independent allies use raw NPC stats, without a selected support wrapper.
    fn combat_actor(
        &self,
        source: &Value,
        original: &Value,
        t: &Value,
        at: i64,
        actor_id: i64,
        equipment: Option<&[i64]>,
    ) -> Result<Value> {
        let independent = equipment.is_none();
        let eq_ids = equipment.unwrap_or_default();
        let sid = int(source, "svtId")?;
        let svt = self.svts.get(&sid).context("NPC master servant")?;
        ensure!(
            int(source, "lv")? > 0
                && int(source, "limitCount")? >= 0
                && int(source, "hp")? > 0
                && int(source, "atk")? >= 0,
            "invalid explicit NPC combat stats"
        );
        for i in 1..=3 {
            let skill = int(source, &format!("skillId{i}"))?;
            let level = int(source, &format!("skillLv{i}"))?;
            ensure!(
                (0..=10).contains(&level)
                    && (skill == 0 || self.skills.contains(&skill) && level > 0),
                "invalid explicit NPC skill ID or level"
            );
        }
        let np = int(source, "treasureDeviceId")?;
        let np_level = int(source, "treasureDeviceLv")?;
        ensure!(
            (0..=5).contains(&np_level) && (np == 0 || self.nps.contains(&np) && np_level > 0),
            "invalid explicit NPC NP ID or level"
        );
        let flag = int(source, "flag")?;
        ensure!(
            flag >= 0
                && flag & !(1 | 2 | 4 | 8 | 16 | 32 | 64 | 256 | 512 | 1024 | 2048) == 0
                && flag & 16 == 0
                && (independent || source["individuality"] == "NONE"),
            "unadapted NPC combat definition flags"
        );
        let append = rows(source, "appendPassiveSkillIds")?;
        let levels = rows(source, "appendPassiveSkillLvs")?;
        ensure!(
            append.len() == levels.len()
                && append
                    .iter()
                    .all(|v| v.as_i64().is_some_and(|i| self.skills.contains(&i)))
                && append
                    .iter()
                    .map(Value::to_string)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == append.len()
                && levels
                    .iter()
                    .all(|v| v.as_i64().is_some_and(|lv| (1..=10).contains(&lv))),
            "invalid NPC append passives"
        );
        let limit = int(source, "limitCount")?;
        ensure!(
            (0..=4).contains(&limit),
            "NPC special presentation requires separate mapping"
        );
        let stage = [1, 2, 2, 3, 3][limit as usize];
        let mut actor = json!({"id":actor_id,"svtId":sid});
        for field in [
            "lv",
            "limitCount",
            "hp",
            "atk",
            "treasureDeviceId",
            "treasureDeviceLv",
            "skillId1",
            "skillId2",
            "skillId3",
            "skillLv1",
            "skillLv2",
            "skillLv3",
        ] {
            actor[field] = source[field].clone();
        }
        let (board, spells) = if flag & 2048 != 0 {
            (json!([]), json!([]))
        } else {
            self.party.board(n(svt, "classId"), t)?
        };
        // This NPC's first ascension points at an unshipped model. Its
        // declared base form is available and still undergoes resource checks.
        let display = if sid == 9948160 && limit == 0 {
            0
        } else {
            stage
        };
        let fields = json!({"exp":0,"status":0,"npcSvtType":1,"dispLimitCount":display,"commandCardLimitCount":display,"iconLimitCount":display,"portraitLimitCount":display,"battleVoice":0,"exceedCount":0,"imageSvtId":0,"overwriteSvtId":0,"grandSvt":0,"addSkills":[],"equipTargetId1":eq_ids.first().copied().unwrap_or(0),"equipTargetId2":eq_ids.get(1).copied().unwrap_or(0),"equipTargetId3":eq_ids.get(2).copied().unwrap_or(0),"deathRate":svt["deathRate"],"individuality":self.traits(original,t,at,stage)?,"classPassive":self.passives(source,t,at)?,"addPassive":[],"addPassiveLvs":[],"appendPassiveSkillIds":append,"appendPassiveSkillLvs":levels,"userCommandCodeIds":[-1,-1,-1,-1,-1],"commandCardParam":[0,0,0,0,0],"classBoardAddPassiveSkills":board,"classBoardAddCommandSpells":spells,"classBoardSquareIds":[],"grandClassBoardSquareIds":[],"useGrandBoard":0,"adjustGrandHp":0,"adjustGrandAtk":0,"isTakeOverFromInterruption":false});
        actor
            .as_object_mut()
            .context("NPC actor")?
            .extend(fields.as_object().context("NPC combat fields")?.clone());
        ensure!(
            independent || np > 0 || flag & 4 != 0,
            "NPC usable NP definition absent"
        );
        Ok(actor)
    }
    pub(super) fn attach_allies(
        &self,
        script: &Value,
        components: &Value,
        prototype: &Value,
        tables: &Value,
        at: i64,
        info: &mut Value,
    ) -> Result<()> {
        let entries = match (script.get("aiNpc"), script.get("aiMultiNpc")) {
            (Some(entry), None) => std::slice::from_ref(entry),
            (None, Some(array)) => array.as_array().context("AI ally list")?.as_slice(),
            _ => bail!("ambiguous AI ally declaration"),
        };
        ensure!((1..=6).contains(&entries.len()), "bounded AI ally count");
        let mut reserved = list(tables, "userSvt")
            .chain(list(tables, "userSvtStorage"))
            .chain(rows(info, "userSvt")?)
            .map(|r| int(r, "id"))
            .collect::<Result<BTreeSet<_>>>()?;
        let mut highest = rows(&info["myDeck"], "svts")?
            .iter()
            .map(|s| n(s, "uniqueId"))
            .max()
            .unwrap_or(0)
            .max(0);
        for name in ["enemyDeck", "shiftDeck", "callDeck"] {
            for deck in rows(components, name)? {
                for slot in rows(deck, "svts")? {
                    highest = highest.max(int(slot, "uniqueId")?);
                }
            }
        }
        for slot in list(components, "transform_slots") {
            highest = highest.max(int(slot, "uniqueId")?);
        }
        let acts: BTreeSet<_> = list(self.master, "mstAiAct").map(|r| n(r, "id")).collect();
        let mut seen = BTreeSet::new();
        let mut slots = Vec::new();
        let mut actors = Vec::new();
        let mut ident = 898_100_000_000_001_i64;
        for (index, entry) in entries.iter().enumerate() {
            let npc = int(entry, "npcId")?;
            let ai = rows(entry, "aiIds")?;
            ensure!(
                seen.insert(npc)
                    && entry.as_object().is_some_and(|o| o.len() == 2)
                    && !ai.is_empty(),
                "independent NPC declaration"
            );
            for id in ai {
                let mut definitions = list(self.master, "mstAi")
                    .filter(|r| r["id"] == *id)
                    .peekable();
                ensure!(
                    id.as_i64().is_some_and(|v| v > 0)
                        && definitions.peek().is_some()
                        && definitions
                            .all(|r| r["aiActId"].as_i64().is_some_and(|v| acts.contains(&v))),
                    "independent NPC AI action references"
                );
            }
            let source = unique(
                list(self.master, "npcSvtFollower").filter(|r| r["id"] == npc),
                false,
            )?
            .context("AI ally NPC")?;
            while !reserved.insert(ident) {
                ident += 1;
            }
            highest = highest.checked_add(1).context("AI ally unique ID")?;
            ensure!(
                highest <= i32::MAX as i64,
                "AI ally ID exceeds native field"
            );
            let actor = self.combat_actor(source, source, tables, at, ident, None)?;
            let mut slot = Value::Object(
                prototype
                    .as_object()
                    .context("AI slot template")?
                    .iter()
                    .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
                    .collect(),
            );
            let name = &self.svts[&int(source, "svtId")?]["name"];
            slot.as_object_mut().context("AI slot")?.extend(json!({"id":index+1,"initPos":index+1,"uniqueId":highest,"userSvtId":ident,"userSvtEquipIds":[],"npcId":npc,"npcSvtId":npc,"npcSvtType":1,"isFollowerSvt":false,"name":name}).as_object().context("AI fields")?.clone());
            slots.push(slot);
            actors.push(actor);
        }
        rows_mut(info, "userSvt")?.extend(actors.iter().cloned());
        info["aiNpcDeck"] = json!({"svts":slots,"userEquipId":0,"waveSvts":[]});
        info["aiNpcUserSvt"] = Value::Array(actors.into());
        Ok(())
    }
    fn validate_phase(&self, wrapper: &Value) -> Result<()> {
        // Generated guests retain the menu ID, but phases belong to the source quest.
        let q = quest_catalog::source(int(wrapper, "questId")?);
        let phase = int(wrapper, "questPhase")?;
        ensure!(
            q > 0
                && phase > 0
                && list(self.master, "mstQuestPhase")
                    .filter(|r| r["questId"] == q && r["phase"] == phase)
                    .count()
                    == 1,
            "unique NPC candidate quest phase required"
        );
        Ok(())
    }
    pub fn actors(
        &self,
        selection: &Value,
        at: i64,
        reserved: &[i64],
    ) -> Result<(Vec<Value>, Vec<i64>)> {
        ensure!(
            selection["sha256"]
                == digest(&lsg_crypto_codec::json_encode_without(selection, "sha256")?),
            "NPC frozen snapshot digest differs"
        );
        ensure!(
            [3, 4].contains(&int(selection, "follower_type")?) && at >= 0,
            "selected NPC type or clock invalid"
        );
        let wrapper = &selection["wrapper"];
        let original_wrapper = &selection["original_wrapper"];
        let t = &selection["borrower_tables"];
        ensure!(
            npc_release::evaluate(self.master, t, original_wrapper, at)?,
            "frozen NPC release is no longer satisfied"
        );
        let script = script(&wrapper["npcScript"])?;
        self.validate_phase(wrapper)?;
        let opened = int(wrapper, "openedAt")?;
        let closed = int(wrapper, "closedAt")?;
        ensure!(
            opened >= 0 && closed >= 0 && opened <= at && (closed == 0 || at <= closed),
            "NPC outside saved inclusive time window"
        );
        ensure!(
            (0..=7).contains(&int(wrapper, "flag")?) && int(wrapper, "id")? > 0,
            "invalid native follower identity or flags"
        );
        let definitions = rows(selection, "definitions")?;
        let original = unique(
            definitions
                .iter()
                .filter(|r| r["id"] == wrapper["leaderSvtId"]),
            false,
        )?
        .context("selected NPC definition")?;
        let mut source = None;
        for definition in definitions {
            let converted = self.combat(definition, &script, t, at)?;
            if definition["id"] == original["id"] {
                source = Some(converted);
            }
        }
        let source = source.context("converted NPC definition")?;
        let sid = int(&source, "svtId")?;
        let mut used: BTreeSet<_> = reserved.iter().copied().collect();
        for table in ["userSvt", "userSvtStorage"] {
            for row in list(t, table) {
                used.insert(int(row, "id")?);
            }
        }
        let mut actor_id = 898000000000001_i64;
        while used.contains(&actor_id) {
            actor_id = actor_id
                .checked_add(1)
                .context("NPC actor namespace exhausted")?;
        }
        let owned = list(t, "userSvt")
            .map(|r| int(r, "id"))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            owned.iter().all(|id| *id > 0)
                && owned.iter().copied().collect::<BTreeSet<_>>().len() == owned.len()
                && used.iter().all(|id| *id > 0),
            "invalid or duplicate NPC reserved identity"
        );
        let equipment = rows(wrapper, "svtEquipIds")?;
        ensure!(
            equipment.len() <= 3
                && equipment.iter().all(|v| v.as_i64().is_some_and(|i| i > 0))
                && equipment
                    .iter()
                    .map(Value::to_string)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == equipment.len(),
            "invalid or duplicate NPC equipment references"
        );
        let mut sources = Vec::new();
        for id in equipment {
            let row = unique(
                list(selection, "equipment").filter(|r| r["id"] == *id),
                false,
            )?
            .context("NPC equipment source")?;
            ensure!(
                self.svts
                    .get(&n(row, "svtId"))
                    .is_some_and(|r| r["type"] == 6)
                    && int(row, "lv")? > 0
                    && int(row, "limitCount")? >= 0,
                "invalid explicit NPC CE"
            );
            sources.push(row);
        }
        used.insert(actor_id);
        used.insert(int(&source, "id")?);
        used.insert(sid);
        for eq in &sources {
            used.insert(int(eq, "id")?);
            used.insert(int(eq, "svtId")?);
        }
        let mut cursor = used.last().copied().unwrap_or(0);
        ensure!(
            cursor <= i64::MAX - sources.len() as i64,
            "NPC equipment ID space exhausted"
        );
        let mut eq_ids = Vec::new();
        let mut equipment_actors = Vec::new();
        for eq in sources {
            cursor += 1;
            eq_ids.push(cursor);
            equipment_actors.push(self.equipment_actor(eq, cursor, t, at)?);
        }
        let actor = self.combat_actor(&source, original, t, at, actor_id, Some(&eq_ids))?;
        Ok((
            std::iter::once(actor).chain(equipment_actors).collect(),
            eq_ids,
        ))
    }
}

pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let npcs = Npcs::new(&master, &pin);
    let file = std::fs::File::open(path)?;
    let mut cases =
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>();
    let header = cases.next().context("NPC source header")??;
    ensure!(
        header["source_master_sha256"] == pin,
        "NPC master binding differs"
    );
    let tables = &header["tables"];
    let mut count = 0;
    let mut rejected = 0;
    let started = std::time::Instant::now();
    for case in cases {
        let case = case?;
        let mut selection = case["selection"].clone();
        selection["borrower_tables"] = tables.clone();
        selection["sha256"] = case["selection_sha256"].clone();
        let reserved = rows(&case, "reserved")?
            .iter()
            .map(|v| v.as_i64().context("reserved NPC actor ID"))
            .collect::<Result<Vec<_>>>()?;
        let at = int(&case, "at")?;
        let result = npcs
            .actors(&selection, at, &reserved)
            .and_then(|(actors, equips)| {
                Ok(json!({"actors":actors,"equips":equips,"name":npcs.name(&selection,at)?}))
            });
        if case["rejected"] == true {
            ensure!(
                result.is_err(),
                "expected NPC refusal {} ({})",
                case["label"],
                case["reason"]
            );
            rejected += 1;
        } else {
            let actual = result.with_context(|| format!("NPC {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "NPC mismatch {}: {}",
                case["label"],
                super::first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        count += 1;
        if count % 500 == 0 {
            eprintln!(
                "{}",
                json!({"stage":"npc-parity","slot":header["slot"],"cases_checked":count,"rejected":rejected,"seconds":started.elapsed().as_secs_f64()})
            );
        }
    }
    ensure!(count > 0, "empty NPC vector shard");
    Ok(
        json!({"passed":true,"slot":header["slot"],"cases":count,"rejected":rejected,"single_decoded_master":true,"seconds":started.elapsed().as_secs_f64()}),
    )
}

pub fn verify_release_vectors(path: &std::path::Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let cases =
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>();
    let mut count = 0;
    let mut rejected = 0;
    for case in cases {
        let case = case?;
        let actual = npc_release::evaluate(
            &case["master"],
            &case["tables"],
            &case["wrapper"],
            int(&case, "at")?,
        );
        if case["rejected"] == true {
            ensure!(
                actual.is_err(),
                "NPC predicate expected refusal {}",
                case["label"]
            );
            rejected += 1;
        } else {
            ensure!(
                json!(actual.with_context(|| format!("NPC predicate {}", case["label"]))?)
                    == case["expected"],
                "NPC predicate mismatch {}",
                case["label"]
            );
        }
        count += 1;
    }
    ensure!(count > 0, "empty NPC predicate vectors");
    Ok(json!({"passed":true,"cases":count,"rejected":rejected,"complete_masters_decoded":0}))
}

#[cfg(test)]
mod phase_tests {
    use super::*;

    #[test]
    fn guest_phase_uses_source_without_changing_menu_identity() {
        for (menu, source) in [
            (quest_catalog::EMBER, 94061635),
            (quest_catalog::QP, 94061640),
            (94061639, 94061639),
        ] {
            let row = json!({"questId":source,"phase":1});
            let master = json!({"mstQuestPhase":[row]});
            let npc = Npcs::new(&master, "");
            let guest = super::super::social::guest_wrapper(&master, menu, 1).unwrap();
            npc.validate_phase(&guest).unwrap();
            assert_eq!(guest["questId"], menu);
            assert!(
                npc.validate_phase(&json!({"questId":menu,"questPhase":2}))
                    .is_err()
            );
            assert!(
                npc.validate_phase(&json!({"questId":920200003,"questPhase":1}))
                    .is_err()
            );
            let duplicate = json!({"mstQuestPhase":[row,row]});
            assert!(Npcs::new(&duplicate, "").validate_phase(&guest).is_err());
        }
    }
}
