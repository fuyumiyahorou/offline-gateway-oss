//! Source-bound permanent mission predicates, independent of account origin.
use super::*;
fn n(row: &Value, key: &str) -> i64 {
    row[key].as_i64().unwrap_or(0)
}
fn ids(row: &Value) -> Vec<i64> {
    row["targetIds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect()
}
fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}
pub fn project_economy(master: &Value, boosted: bool) -> Result<Value> {
    if !boosted {
        return Ok(master.clone());
    }
    let mut result = master.clone();
    let gifts: BTreeMap<i64, Vec<Value>> = {
        let mut g: BTreeMap<i64, Vec<Value>> = BTreeMap::new();
        for row in list(master, "mstGift") {
            g.entry(n(row, "id")).or_default().push(row.clone());
        }
        g
    };
    let mut daily: Vec<_> = list(master, "mstEventMission")
        .filter(|r| r["type"] == 3)
        .collect();
    daily.sort_by_key(|r| n(r, "dispNo"));
    const DAILY: &[&[(i64, i64)]] = &[
        &[(2, 2), (3, 75), (46, 10), (100, 1), (94065901, 1)],
        &[(2, 2), (3, 75), (46, 10), (100, 1), (94065901, 1)],
        &[(2, 2), (3, 75), (46, 10), (100, 1), (94065901, 1)],
        &[(2, 4), (3, 75), (48, 100), (50, 50)],
    ];
    let indices: BTreeMap<_, _> = daily
        .iter()
        .enumerate()
        .map(|(i, r)| (n(r, "id"), i))
        .collect();
    let mut additions = BTreeMap::new();
    for row in rows_mut(&mut result, "mstEventMission")? {
        let id = n(row, "id");
        if !indices.contains_key(&id)
            && !(row["type"] == 2 && row["missionTargetId"] == 100533)
            && !(row["type"] == 4 && row["missionTargetId"] == 10001)
        {
            continue;
        }
        let gift_id = 1_000_000_000 + id;
        let source = gifts.get(&n(row, "giftId")).context("mission gifts")?;
        ensure!(!source.is_empty(), "mission gift list");
        let entries = if let Some(index) = indices.get(&id) {
            DAILY
                .get(*index)
                .context("four daily slots")?
                .iter()
                .map(|(item, num)| {
                    let mut g = source[0].clone();
                    g["id"] = json!(gift_id);
                    g["type"] = json!(2);
                    g["objectId"] = json!(item);
                    g["num"] = json!(num);
                    g
                })
                .collect()
        } else if row["type"] == 2 && row["missionTargetId"] == 100533 {
            let mut g = source[0].clone();
            g["id"] = json!(gift_id);
            g["objectId"] = json!(2);
            g["num"] = json!(3);
            vec![g]
        } else if row["type"] == 4 && row["missionTargetId"] == 10001 {
            source
                .iter()
                .map(|g| {
                    let mut g = g.clone();
                    let rate = if g["type"] == 2 {
                        match n(&g, "objectId") {
                            2 | 16 => 10,
                            4001 => 5,
                            _ => 1,
                        }
                    } else {
                        1
                    };
                    g["id"] = json!(gift_id);
                    g["num"] = json!(n(&g, "num") * rate);
                    g
                })
                .collect()
        } else {
            continue;
        };
        ensure!(
            !gifts.contains_key(&gift_id),
            "virtual mission gift collision"
        );
        row["giftId"] = json!(gift_id);
        additions.insert(gift_id, entries);
    }
    for entries in additions.values() {
        rows_mut(&mut result, "mstGift")?.extend(entries.iter().cloned());
    }
    if result.get("mstEventMissionAdd").is_some() {
        rows_mut(&mut result, "mstEventMissionAdd")?.retain(|r| {
            !(r["changeType"] == 3 && additions.contains_key(&(1_000_000_000 + n(r, "missionId"))))
        });
    }
    if result.get("mstMissionItemDisplay").is_some() {
        for row in rows_mut(&mut result, "mstMissionItemDisplay")? {
            let target = n(row, "targetId");
            let kind = n(row, "missionType");
            if kind == 3 && [3, 48, 10113].contains(&target) || kind == 2 && target == 16 {
                let target = if kind == 2 {
                    2
                } else {
                    match target {
                        48 => 46,
                        10113 => 2,
                        _ => 3,
                    }
                };
                row["targetId"] = json!(target);
                if kind == 3 {
                    row["priority"] = json!(match target {
                        2 => 3,
                        3 => 2,
                        _ => 1,
                    });
                }
                for (k, v) in [
                    ("imageScale", if target == 3 { 900 } else { 860 }),
                    ("imageOfsX", 0),
                    ("imageOfsY", 0),
                    ("openedAt", 1),
                    ("closedAt", 2147483647),
                ] {
                    row[k] = json!(v);
                }
            }
        }
    }
    for row in rows_mut(&mut result, "mstItem")? {
        if [94065901, 94163601].contains(&n(row, "id")) {
            row["startedAt"] = json!(1);
            row["endedAt"] = json!(2147483647);
            if let Some(detail) = row["detail"].as_str() {
                let detail = detail
                    .split(crate::byo::label("Expiry marker"))
                    .next()
                    .unwrap_or("")
                    .trim_end()
                    .to_owned();
                row["detail"] = json!(detail);
            }
        }
        if row["type"] != 29 {
            let cap = n(row, "maxNum");
            row["maxNum"] = json!(if cap == 0 {
                999999999
            } else {
                cap.min(999999999)
            });
        }
    }
    let events: BTreeSet<_> = list(master, "mstEventCampaign")
        .filter(|r| {
            r["target"] == 30 && ids(r).contains(&94065901)
                || r["target"] == 28 && r["value"] == 94163601
        })
        .map(|r| n(r, "eventId"))
        .collect();
    if result.get("mstEvent").is_some() {
        for row in rows_mut(&mut result, "mstEvent")? {
            if events.contains(&n(row, "id")) {
                for k in ["startedAt", "endedAt", "finishedAt"] {
                    row[k] = json!(if k == "startedAt" { 1 } else { 2147483647 });
                }
            }
        }
    }
    Ok(result)
}
#[derive(Serialize, Deserialize)]
pub struct Policy {
    missions: BTreeMap<i64, Value>,
    conditions: BTreeMap<i64, Vec<Value>>,
    details: BTreeMap<i64, Value>,
    svts: BTreeMap<i64, Value>,
    quests: BTreeSet<i64>,
    gachas: BTreeSet<i64>,
    rarity: BTreeMap<i64, i64>,
    gifts: BTreeMap<i64, Vec<Value>>,
    daily: BTreeSet<i64>,
    excluded: BTreeSet<i64>,
}
#[derive(Clone, Serialize)]
pub struct Progress {
    progress: i64,
    target: i64,
    state: i64,
    claimkey: String,
    claimed: bool,
    opened: bool,
    complete: bool,
}
pub fn day_start(at: i64) -> i64 {
    (at + 32400) / 86400 * 86400 - 32400
}
impl Policy {
    pub fn master_windows(&self, master: &Value, at: i64) -> Result<Value> {
        let mut result = master.clone();
        let start = day_start(at);
        let daily_target = self
            .daily
            .first()
            .map(|id| n(&self.missions[id], "missionTargetId"));
        rows_mut(&mut result, "mstEventMission")?.retain(|r| {
            (r["type"] != 3 || self.daily.contains(&n(r, "id")))
                && !self.excluded.contains(&n(r, "id"))
        });
        for row in rows_mut(&mut result, "mstEventMission")? {
            if self.daily.contains(&n(row, "id")) {
                for (field, value) in [
                    ("startedAt", start),
                    ("endedAt", start + 86400),
                    ("closedAt", start + 86400),
                ] {
                    row[field] = json!(value);
                }
            }
        }
        rows_mut(&mut result, "mstMasterMission")?.retain(|r| {
            !(300001..400000).contains(&n(r, "id")) || Some(n(r, "id")) == daily_target
        });
        for row in rows_mut(&mut result, "mstMasterMission")? {
            if Some(n(row, "id")) == daily_target {
                for (field, value) in [
                    ("startedAt", start),
                    ("endedAt", start + 86400),
                    ("closedAt", start + 86400),
                ] {
                    row[field] = json!(value);
                }
            }
        }
        let week = periodic::week_start(at);
        let end = week + 7 * 86400;
        let types: BTreeMap<_, _> = list(master, "mstEventMission")
            .map(|r| (n(r, "missionTargetId"), n(r, "type")))
            .collect();
        for table in ["mstMasterMission", "mstEventMission"] {
            for row in rows_mut(&mut result, table)? {
                let id = n(row, "id");
                if table == "mstMasterMission" && id == 100533
                    || table == "mstEventMission" && (2003710..=2003716).contains(&id)
                {
                    for (field, value) in [("startedAt", week), ("endedAt", end), ("closedAt", end)]
                    {
                        row[field] = json!(value);
                    }
                } else if table == "mstMasterMission"
                    && types.get(&id) != Some(&5)
                    && n(row, "startedAt") <= at
                    && n(row, "endedAt") <= at
                    && at < n(row, "closedAt")
                {
                    row["closedAt"] = row["endedAt"].clone();
                }
            }
        }
        let guide = list(master, "mstMasterMissionDisplayInfo")
            .max_by_key(|r| (n(r, "startedAt"), n(r, "id")))
            .map(|r| n(r, "id"));
        if result.get("mstMasterMissionDisplayInfo").is_some() {
            for row in rows_mut(&mut result, "mstMasterMissionDisplayInfo")? {
                if Some(n(row, "id")) == guide {
                    row["startedAt"] = json!(week);
                    row["endedAt"] = json!(end);
                }
            }
        }
        Ok(result)
    }
    pub fn load(raw: &Value) -> Result<Self> {
        let mut p = Self {
            missions: BTreeMap::new(),
            conditions: BTreeMap::new(),
            details: list(raw, "mstEventMissionConditionDetail")
                .map(|r| (n(r, "id"), r.clone()))
                .collect(),
            svts: list(raw, "mstSvt")
                .map(|r| (n(r, "id"), json!({"type":r["type"],"classId":r["classId"]})))
                .collect(),
            quests: list(raw, "mstQuest").map(|r| n(r, "id")).collect(),
            gachas: list(raw, "mstGacha")
                .filter(|r| n(r, "type") == 3)
                .map(|r| n(r, "id"))
                .collect(),
            rarity: list(raw, "mstSvtLimit")
                .filter(|r| n(r, "limitCount") == 0)
                .map(|r| (n(r, "svtId"), n(r, "rarity")))
                .collect(),
            gifts: BTreeMap::new(),
            daily: BTreeSet::new(),
            excluded: BTreeSet::new(),
        };
        for r in list(raw, "mstEventMissionCondition") {
            p.conditions
                .entry(n(r, "missionId"))
                .or_default()
                .push(r.clone());
        }
        for r in list(raw, "mstGift") {
            p.gifts.entry(n(r, "id")).or_default().push(r.clone());
        }
        let daily_target = list(raw, "mstEventMission")
            .filter(|r| n(r, "type") == 3)
            .max_by_key(|r| (n(r, "startedAt"), n(r, "id")))
            .map(|r| n(r, "missionTargetId"));
        for row in list(raw, "mstEventMission") {
            let id = n(row, "id");
            if n(row, "type") == 3 && Some(n(row, "missionTargetId")) == daily_target {
                p.daily.insert(id);
                p.missions.insert(id, row.clone());
            }
            if n(row, "type") != 4 || n(row, "missionTargetId") != 10001 {
                continue;
            }
            let cs = p.conditions.get(&id).cloned().unwrap_or_default();
            let stages: BTreeSet<_> = cs.iter().map(|c| n(c, "missionProgressType")).collect();
            let valid = stages.contains(&4)
                && cs.iter().all(|c| {
                    n(c, "condGroup") > 0 && (1..=4).contains(&n(c, "missionProgressType"))
                })
                && stages.iter().all(|stage| {
                    let mut branches: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
                    for c in cs.iter().filter(|c| n(c, "missionProgressType") == *stage) {
                        branches.entry(n(c, "condGroup")).or_default().push(c);
                    }
                    branches.values().any(|b| b.iter().all(|c| p.supported(c)))
                });
            let gifts = p.gifts.get(&n(row, "giftId"));
            let valid_gifts = gifts.is_some_and(|gs| {
                !gs.is_empty()
                    && gs.iter().all(|g| {
                        [1, 2, 11].contains(&n(g, "type"))
                            && g["args"].as_array().is_none_or(Vec::is_empty)
                            && !g["isAdd"].as_bool().unwrap_or(false)
                            && n(g, "eventGroupId") == 0
                            && n(g, "fromType") == 0
                            && (n(g, "type") != 2
                                || list(raw, "mstItem").any(|i| {
                                    n(i, "id") == n(g, "objectId") && n(i, "eventId") == 0
                                }))
                    })
            });
            if valid && valid_gifts {
                p.missions.insert(id, row.clone());
            } else {
                p.excluded.insert(id);
            }
        }
        loop {
            let removed: Vec<_> = p
                .missions
                .keys()
                .copied()
                .filter(|id| {
                    !p.daily.contains(id)
                        && p.conditions[id].iter().any(|c| {
                            n(c, "condType") == 23
                                && ids(c).iter().filter(|i| p.missions.contains_key(i)).count()
                                    < n(c, "targetNum") as usize
                        })
                })
                .collect();
            if removed.is_empty() {
                break;
            }
            for id in removed {
                p.missions.remove(&id);
                p.excluded.insert(id);
            }
        }
        // Retain dependencies of admitted missions after resolving prerequisites.
        p.conditions.retain(|id, _| p.missions.contains_key(id));
        let gifts: BTreeSet<_> = p.missions.values().map(|m| n(m, "giftId")).collect();
        p.gifts.retain(|id, _| gifts.contains(id));
        let details: BTreeSet<_> = p
            .conditions
            .values()
            .flatten()
            .filter(|c| n(c, "condType") == 22)
            .flat_map(ids)
            .collect();
        p.details.retain(|id, _| details.contains(id));
        Ok(p)
    }
    fn supported(&self, c: &Value) -> bool {
        let targets = ids(c);
        match n(c, "condType") {
            46 => targets.len() == 1 && self.quests.contains(&targets[0]) && n(c, "targetNum") > 0,
            22 => {
                !targets.is_empty()
                    && targets.iter().all(|id| {
                        self.details.get(id).is_some_and(|d| {
                            if list(d, "targetEventIds").next().is_some()
                                || list(d, "targetQuestIndividualities").next().is_some()
                            {
                                return false;
                            }
                            let ds = ids(d);
                            let add: Vec<_> =
                                list(d, "addTargetIds").filter_map(Value::as_i64).collect();
                            match n(d, "missionCondType") {
                                24 | 31 => add.is_empty(),
                                2 | 15 | 19 => !ds.is_empty() && add.is_empty(),
                                18 => ds.len() == 1 && add == [1],
                                21 => {
                                    !ds.is_empty()
                                        && add.is_empty()
                                        && ds.iter().all(|i| self.gachas.contains(i))
                                }
                                _ => false,
                            }
                        })
                    })
            }
            1 => targets.iter().all(|i| self.quests.contains(i)),
            23 | 136 | 141 | 148 | 174 | 178 | 181 | 182 | 183 | 184 | 187 | 258 | 289 | 290 => {
                true
            }
            _ => false,
        }
    }
    pub fn extra_ids(&self) -> Vec<i64> {
        self.missions
            .keys()
            .filter(|i| !self.daily.contains(i))
            .copied()
            .collect()
    }
    pub fn evaluate(
        &self,
        tables: &Value,
        counters: &BTreeMap<String, i64>,
        at: i64,
    ) -> Result<BTreeMap<i64, Progress>> {
        let mut collection: BTreeMap<i64, Value> = list(tables, "userSvtCollection")
            .filter(|r| n(r, "getNum") > 0)
            .map(|r| (n(r, "svtId"), r.clone()))
            .collect();
        for r in list(tables, "userSvt").chain(list(tables, "userSvtStorage")) {
            let row = collection
                .entry(n(r, "svtId"))
                .or_insert_with(|| json!({"svtId":r["svtId"]}));
            for (field, dest) in [
                ("lv", "maxLv"),
                ("limitCount", "maxLimitCount"),
                ("adjustHp", "maxAdjustHp"),
                ("adjustAtk", "maxAdjustAtk"),
                ("skillLv1", "skillLv1"),
                ("skillLv2", "skillLv2"),
                ("skillLv3", "skillLv3"),
            ] {
                row[dest] = json!(n(row, dest).max(n(r, field)));
            }
        }
        let own = collection
            .iter()
            .filter_map(|(id, row)| {
                self.svts
                    .get(id)
                    .filter(|definition| [1, 2].contains(&n(definition, "type")))
                    .map(|definition| (n(definition, "classId"), row.clone()))
            })
            .collect();
        let canonical: BTreeMap<_, _> = list(tables, "userEventMission")
            .map(|row| (n(row, "missionId"), n(row, "missionProgressType")))
            .collect();
        let f = Facts {
            own,
            claimed: canonical
                .into_iter()
                .filter_map(|(id, state)| (state == 5).then_some(id))
                .collect(),
            detail_progress: detail_progress(tables),
            collection,
            quests: list(tables, "userQuest")
                .map(|r| (n(r, "questId"), r))
                .collect(),
            tables,
        };
        let mut eval = Evaluation {
            policy: self,
            facts: f,
            counters,
            at,
            memo: BTreeMap::new(),
            visiting: BTreeSet::new(),
            predicate_values: BTreeMap::new(),
        };
        for id in self.missions.keys() {
            eval.completed(*id)?;
        }
        Ok(eval.memo)
    }
    // Informational endpoints also publish full account snapshots. The saved
    // mission rows may predate a claim recorded in the counter ledger.
    pub(super) fn refresh_snapshot(&self, cache: &mut Value, slot: &Slot, at: i64) -> Result<()> {
        if cache.get("userEventMission").is_none() {
            return Ok(());
        }
        let mut current = self.project_rows(&slot.tables, &slot.counters, at)?;
        current["userGame"] = slot.tables["userGame"].clone();
        periodic::weekly_project(&mut current, &slot.counters, at)?;
        for key in [
            "userEventMission",
            "userEventMissionConditionDetail",
            "userEventMissionFix",
        ] {
            cache[key] = current[key].take();
        }
        Ok(())
    }
    pub fn project(
        &self,
        tables: &Value,
        counters: &BTreeMap<String, i64>,
        at: i64,
    ) -> Result<Value> {
        let mut result = tables.clone();
        self.project_into(&mut result, counters, at)?;
        Ok(result)
    }
    /// Replace only mission cache rows; battle settlement must not clone every
    /// account table a second time merely to materialize mission progress.
    pub fn project_into(
        &self,
        tables: &mut Value,
        counters: &BTreeMap<String, i64>,
        at: i64,
    ) -> Result<()> {
        let Value::Object(result) = self.project_rows(tables, counters, at)? else {
            bail!("mission projection must be an object");
        };
        for (name, rows) in result {
            tables[&name] = rows;
        }
        Ok(())
    }
    fn project_rows(
        &self,
        tables: &Value,
        counters: &BTreeMap<String, i64>,
        at: i64,
    ) -> Result<Value> {
        let values = self.evaluate(tables, counters, at)?;

        let scope = tables["userGame"][0]["userId"].clone();
        let day = day_start(at);
        let selected: BTreeSet<_> = self
            .missions
            .keys()
            .chain(self.excluded.iter())
            .copied()
            .collect();
        let preserve = |name: &str| {
            list(tables, name)
                .filter(|r| !selected.contains(&n(r, "missionId")))
                .cloned()
                .collect::<Vec<_>>()
        };
        // Move preserved rows directly into the proposal. The two tables
        // already exclude all projected mission IDs.
        let mut result = Value::Object(Map::from_iter([
            (
                "userEventMission".to_owned(),
                Value::Array(preserve("userEventMission").into()),
            ),
            (
                "userEventMissionConditionDetail".to_owned(),
                tables["userEventMissionConditionDetail"].clone(),
            ),
            (
                "userEventMissionFix".to_owned(),
                Value::Array(preserve("userEventMissionFix").into()),
            ),
        ]));
        for (id, v) in &values {
            let stamp = if self.daily.contains(id) {
                day
            } else {
                1501491600
            };
            rows_mut(&mut result,"userEventMission")?.push(json!({"userId":scope,"missionId":id,"missionTargetId":self.missions[id]["missionTargetId"],"missionProgressType":v.state,"createdAt":stamp,"updatedAt":stamp}));
        }
        let mut details = BTreeMap::new();
        let retained_progress = detail_progress(tables);
        for id in values.keys() {
            let target = n(&self.missions[id], "missionTargetId");
            for c in &self.conditions[id] {
                if c["condType"] != 22 || !self.supported(c) {
                    continue;
                }
                for did in ids(c) {
                    if details.contains_key(&(target, did)) {
                        continue;
                    }
                    let d = &self.details[&did];
                    let value = if self.daily.contains(id) {
                        let scope = n(&tables["userGame"][0], "userId");
                        counters
                            .get(&format!("master-mission:v1:{scope}:daily:{day}:victories"))
                            .copied()
                            .unwrap_or(0)
                    } else {
                        match n(d, "missionCondType") {
                            31 => list(tables, "userQuest").map(|r| n(r, "clearNum")).sum(),
                            24 => list(tables, "userQuest")
                                .filter(|r| ids(d).contains(&n(r, "questId")))
                                .map(|r| n(r, "clearNum"))
                                .sum(),
                            21 => list(tables, "userGacha")
                                .filter(|r| ids(d).contains(&n(r, "gachaId")))
                                .map(|r| n(r, "num"))
                                .sum(),
                            _ => retained_progress.get(&did).copied().unwrap_or(0).max(
                                counters
                                    .get(&format!("master-mission:v2:detail:{did}"))
                                    .copied()
                                    .unwrap_or(0),
                            ),
                        }
                    };
                    details.insert((target, did), value);
                }
            }
        }
        rows_mut(&mut result, "userEventMissionConditionDetail")?.retain(|r| {
            !details.contains_key(&(n(r, "missionTargetId"), n(r, "conditionDetailId")))
        });
        for ((target, did), value) in details {
            rows_mut(&mut result,"userEventMissionConditionDetail")?.push(json!({"userId":scope,"missionTargetId":target,"conditionDetailId":did,"progressNum":value,"createdAt":day,"updatedAt":day}));
        }
        Ok(result)
    }
    pub fn receive(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        at: i64,
        requested: &[i64],
        boosted: bool,
    ) -> Result<Value> {
        ensure!(
            list(tables, "battle").next().is_none(),
            "mission claims require idle account"
        );
        ensure!(
            !requested.is_empty()
                && requested.len() <= 4096
                && requested.iter().collect::<BTreeSet<_>>().len() == requested.len(),
            "unique mission IDs required"
        );
        // Both policies operate on the gateway's pending snapshot. Commit once
        // only after all requested rewards have been granted successfully.
        let (weekly, regular): (Vec<_>, Vec<_>) = requested
            .iter()
            .copied()
            .partition(|id| (2003710..=2003716).contains(id));
        if regular.is_empty() {
            return periodic::weekly_receive(master, tables, counters, at, requested, boosted);
        }
        let values = self.evaluate(tables, counters, at)?;
        let mut response =
            self.receive_evaluated(master, tables, counters, (at, &regular, boosted), &values)?;
        if !weekly.is_empty() {
            // Weekly rewards only credit items. Keep the regular servant/code
            // payload and the original client order, including interleaved IDs.
            periodic::weekly_receive(master, tables, counters, at, &weekly, boosted)?;
            response["missionIds"] = json!(requested);
        }
        Ok(response)
    }
    fn receive_evaluated(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        request: (i64, &[i64], bool),
        values: &BTreeMap<i64, Progress>,
    ) -> Result<Value> {
        let (at, requested, boosted) = request;
        ensure!(
            list(tables, "battle").next().is_none(),
            "mission claims require idle account"
        );
        ensure!(
            !requested.is_empty()
                && requested.len() <= 4096
                && requested.iter().collect::<BTreeSet<_>>().len() == requested.len(),
            "unique mission IDs required"
        );
        ensure!(
            requested
                .iter()
                .all(|id| values.get(id).is_some_and(|v| v.state == 4)),
            "mission incomplete or already claimed"
        );
        let mut daily: Vec<_> = self.daily.iter().copied().collect();
        let mut svts = Vec::new();
        let mut codes = Vec::new();
        daily.sort_by_key(|i| n(&self.missions[i], "dispNo"));
        const DAILY: &[&[(i64, i64)]] = &[
            &[(2, 2), (3, 75), (46, 10), (100, 1), (94065901, 1)],
            &[(2, 2), (3, 75), (46, 10), (100, 1), (94065901, 1)],
            &[(2, 2), (3, 75), (46, 10), (100, 1), (94065901, 1)],
            &[(2, 4), (3, 75), (48, 100), (50, 50)],
        ];
        for id in requested {
            if boosted && self.daily.contains(id) {
                let index = daily.iter().position(|i| i == id).context("daily index")?;
                for (item, quantity) in DAILY.get(index).context("daily policy")?.iter() {
                    present::item_credit(master, tables, *item, *quantity, at)?;
                }
            } else {
                for gift in &self.gifts[&n(&self.missions[id], "giftId")] {
                    if n(gift, "type") != 2 {
                        let native = present::grant(
                            master,
                            tables,
                            counters,
                            std::slice::from_ref(gift),
                            at,
                        )?;
                        svts.extend(rows(&native, "getSvts")?.iter().cloned());
                        codes.extend(rows(&native, "getCommandCodes")?.iter().cloned());
                        continue;
                    }
                    let item = n(gift, "objectId");
                    let rate = if boosted {
                        match item {
                            2 | 16 => 10,
                            4001 => 5,
                            _ => 1,
                        }
                    } else {
                        1
                    };
                    present::item_credit(master, tables, item, n(gift, "num") * rate, at)?;
                }
            }
            counters.insert(values[id].claimkey.clone(), 1);
        }
        Ok(
            json!({"missionIds":requested,"isOverPresentBox":false,"overflowType":0,"getSvts":svts,"getCommandCodes":codes}),
        )
    }
    pub fn auto_daily(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        at: i64,
        boosted: bool,
    ) -> Result<Value> {
        if list(tables, "battle").next().is_some() || list(tables, "userSvt").next().is_none() {
            return Ok(json!([]));
        }
        let values = self.evaluate(tables, counters, at)?;
        let mut pending: Vec<_> = self
            .daily
            .iter()
            .filter(|id| values[id].state == 4)
            .copied()
            .collect();
        pending.sort_by_key(|id| n(&self.missions[id], "dispNo"));
        if pending.is_empty() {
            return Ok(json!([]));
        }
        let mana_before = list(tables, "userItem")
            .filter(|r| r["itemId"] == 3)
            .map(|r| n(r, "num"))
            .sum::<i64>();
        // No tables or counters changed since the complete evaluation above.
        // Reuse that exact result, including every Extra/dependency predicate.
        self.receive_evaluated(master, tables, counters, (at, &pending, boosted), &values)?;
        let mana_after = list(tables, "userItem")
            .filter(|r| r["itemId"] == 3)
            .map(|r| n(r, "num"))
            .sum::<i64>();
        if mana_after != mana_before {
            tables["userGame"][0]["mana"] = json!(mana_after);
            tables["userGame"][0]["updatedAt"] = json!(at);
        }
        let mut announcements = Vec::new();
        for id in pending {
            let row = &self.missions[&id];
            let condition = self.conditions[&id]
                .iter()
                .find(|c| c["missionProgressType"] == 4)
                .context("daily completion condition")?;
            let value = &values[&id];
            announcements.push(json!({"eventMissionId":id,"missionProgressType":4,"id":condition["id"],"message":condition["conditionMessage"],"progressFrom":value.progress,"progressTo":value.progress,"condition":condition["targetNum"],"dispNo":row["dispNo"],"banner_group":row["bannerGroup"]}));
        }
        Ok(json!(announcements))
    }
}
struct Facts<'a> {
    collection: BTreeMap<i64, Value>,
    own: Vec<(i64, Value)>,
    quests: BTreeMap<i64, &'a Value>,
    tables: &'a Value,
    claimed: BTreeSet<i64>,
    detail_progress: BTreeMap<i64, i64>,
}
fn detail_progress(tables: &Value) -> BTreeMap<i64, i64> {
    // Match the source dictionary: the last retained row wins when historical
    // caches contain duplicate detail IDs; the authoritative counter is the
    // separate maximum floor applied by the caller.
    list(tables, "userEventMissionConditionDetail")
        .map(|row| (n(row, "conditionDetailId"), n(row, "progressNum")))
        .collect()
}
struct Evaluation<'a> {
    policy: &'a Policy,
    facts: Facts<'a>,
    counters: &'a BTreeMap<String, i64>,
    at: i64,
    memo: BTreeMap<i64, Progress>,
    visiting: BTreeSet<i64>,
    predicate_values: BTreeMap<(i64, Vec<i64>, i64, bool), i64>,
}
impl Evaluation<'_> {
    fn completed(&mut self, id: i64) -> Result<bool> {
        if let Some(v) = self.memo.get(&id) {
            return Ok(v.complete);
        }
        let p = self.policy;
        ensure!(self.visiting.insert(id), "cyclic mission dependency");
        let cs = p.conditions.get(&id).context("mission conditions")?.clone();
        let is_daily = p.daily.contains(&id);
        let first = cs
            .iter()
            .find(|c| n(c, "missionProgressType") == 4 && p.supported(c))
            .context("supported completion condition")?;
        let value = self.value(first, is_daily)?;
        let mut stages = BTreeMap::new();
        for stage in 1..=4 {
            let mut groups: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
            for c in cs.iter().filter(|c| n(c, "missionProgressType") == stage) {
                groups.entry(n(c, "condGroup")).or_default().push(c);
            }
            let mut passed = groups.is_empty();
            for group in groups.values() {
                let mut branch = true;
                for c in group {
                    if !p.supported(c) || self.value(c, is_daily)? < n(c, "targetNum") {
                        branch = false;
                        break;
                    }
                }
                passed |= branch;
            }
            stages.insert(stage, passed);
        }
        let scope = n(&self.facts.tables["userGame"][0], "userId");
        let prefix = format!("master-mission:v1:{scope}:");
        let claimkey = if is_daily {
            format!("{prefix}daily:{}:claim:{id}", day_start(self.at))
        } else {
            format!("{prefix}extra:claim:{id}")
        };
        let claimed = self.counters.get(&claimkey).copied().unwrap_or(0) != 0
            || !is_daily && self.facts.claimed.contains(&id);
        let complete = stages[&4];
        let opened = (1..=3).all(|s| stages[&s]);
        self.memo.insert(
            id,
            Progress {
                progress: value.min(n(first, "targetNum")),
                target: n(first, "targetNum"),
                state: if claimed {
                    5
                } else if complete && opened {
                    4
                } else if opened {
                    3
                } else {
                    2
                },
                claimkey,
                claimed,
                opened,
                complete,
            },
        );
        self.visiting.remove(&id);
        Ok(complete)
    }
    fn value(&mut self, c: &Value, daily: bool) -> Result<i64> {
        let kind = n(c, "condType");
        // Only the native phase predicate depends on targetNum. Other targets
        // are thresholds applied to the same immutable aggregate, so reuse the
        // aggregate across its many Extra milestone thresholds.
        let parameter = if kind == 46 { n(c, "targetNum") } else { 0 };
        let key = (kind, ids(c), parameter, daily);
        if let Some(value) = self.predicate_values.get(&key) {
            return Ok(*value);
        }
        let value = self.value_uncached(c, daily)?;
        self.predicate_values.insert(key, value);
        Ok(value)
    }
    fn value_uncached(&mut self, c: &Value, daily: bool) -> Result<i64> {
        let targets = ids(c);
        let kind = n(c, "condType");
        let p = self.policy;
        if kind == 23 {
            let mut count = 0;
            for id in &targets {
                if p.missions.contains_key(id) && self.completed(*id)? {
                    count += 1;
                }
            }
            return Ok(count);
        }
        if daily && kind == 22 {
            let scope = n(&self.facts.tables["userGame"][0], "userId");
            return Ok(self
                .counters
                .get(&format!(
                    "master-mission:v1:{scope}:daily:{}:victories",
                    day_start(self.at)
                ))
                .copied()
                .unwrap_or(0));
        }
        let f = &self.facts;
        let own = &f.own;
        let live = |r: &&Value| n(r, "status") & 2 == 0 && n(r, "expireAt") == 0;
        Ok(match kind {
            1 => targets
                .iter()
                .filter(|i| {
                    f.quests
                        .get(i)
                        .is_some_and(|r| live(r) && n(r, "clearNum") > 0)
                })
                .count() as i64,
            46 => {
                if targets
                    .first()
                    .and_then(|i| f.quests.get(i))
                    .is_some_and(|r| {
                        live(r) && (n(r, "clearNum") > 0 || n(r, "questPhase") >= n(c, "targetNum"))
                    })
                {
                    n(c, "targetNum")
                } else {
                    0
                }
            }
            22 => targets
                .iter()
                .map(|id| {
                    let d = &p.details[id];
                    match n(d, "missionCondType") {
                        31 => f.quests.values().map(|r| n(r, "clearNum")).sum(),
                        24 => ids(d)
                            .iter()
                            .filter_map(|id| f.quests.get(id))
                            .map(|r| n(r, "clearNum"))
                            .sum(),
                        21 => list(f.tables, "userGacha")
                            .filter(|r| ids(d).contains(&n(r, "gachaId")))
                            .map(|r| n(r, "num"))
                            .sum(),
                        _ => f.detail_progress.get(id).copied().unwrap_or(0).max(
                            self.counters
                                .get(&format!("master-mission:v2:detail:{id}"))
                                .copied()
                                .unwrap_or(0),
                        ),
                    }
                })
                .min()
                .unwrap_or(0),
            136 | 178 => own
                .iter()
                .filter(|(m, r)| {
                    targets.iter().any(|i| {
                        *m == i / 100
                            && n(
                                r,
                                if kind == 136 {
                                    "maxLimitCount"
                                } else {
                                    "friendshipRank"
                                },
                            ) >= i % 100
                    })
                })
                .count() as i64,
            148 => own
                .iter()
                .filter(|(m, r)| {
                    targets
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .any(|v| *m == v[0] && n(r, "maxLv") >= v[1])
                })
                .count() as i64,
            141 => f
                .collection
                .iter()
                .filter(|(id, r)| {
                    p.svts.get(id).is_some_and(|s| n(s, "type") == 6)
                        && targets.iter().any(|v| {
                            p.rarity.get(id) == Some(&(v % 1000)) && n(r, "maxLv") >= v / 100
                        })
                })
                .count() as i64,
            174 => own
                .iter()
                .map(|(_, r)| {
                    (1..=3)
                        .filter(|i| n(r, &format!("skillLv{i}")) >= targets[0])
                        .count() as i64
                })
                .sum(),
            181..=184 => own
                .iter()
                .filter(|(m, _)| targets.contains(m))
                .map(|(_, r)| match kind {
                    181 => (n(r, "maxLv") - 1).max(0),
                    182 => (1..=3)
                        .map(|i| (n(r, &format!("skillLv{i}")) - 1).max(0))
                        .sum(),
                    183 => n(r, "maxLimitCount"),
                    _ => n(r, "friendshipRank"),
                })
                .sum(),
            187 => list(f.tables, "userClassBoardSquare")
                .filter(|r| targets.contains(&n(r, "classBoardBaseId")))
                .map(|r| {
                    list(r, "classBoardSquareIds")
                        .map(Value::to_string)
                        .collect::<BTreeSet<_>>()
                        .len() as i64
                })
                .sum(),
            258 => list(f.tables, "userSvtGrand")
                .filter(|r| targets.contains(&n(r, "grandGraphId")))
                .count() as i64,
            289 | 290 => own
                .iter()
                .filter(|(_, r)| {
                    n(
                        r,
                        if kind == 289 {
                            "maxAdjustHp"
                        } else {
                            "maxAdjustAtk"
                        },
                    ) >= targets[0]
                })
                .count() as i64,
            _ => bail!("unsupported predicate"),
        })
    }
}
