//! Post-Russia source predicates. Observation is separate from entry/AP admission.
use super::*;
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
fn all3(values: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut unknown = false;
    for value in values {
        match value {
            Some(false) => return Some(false),
            None => unknown = true,
            _ => {}
        }
    }
    if unknown { None } else { Some(true) }
}
fn any3(values: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut unknown = false;
    for value in values {
        match value {
            Some(true) => return Some(true),
            None => unknown = true,
            _ => {}
        }
    }
    if unknown { None } else { Some(false) }
}
pub struct PostRussia<'a> {
    master: &'a Value,
    raid: &'a Value,
    quests: BTreeMap<i64, &'a Value>,
    phases: BTreeSet<i64>,
    releases: BTreeMap<i64, Vec<&'a Value>>,
    common: BTreeMap<i64, Vec<&'a Value>>,
    groups: BTreeMap<i64, BTreeSet<i64>>,
    excluded: BTreeSet<i64>,
    rules: workload::ReleaseRules,
}
impl<'a> PostRussia<'a> {
    /// The caller supplies the source-verified raid_personal_paths model from
    /// the pinned chapter pack, and a phase record from that same pack.
    pub fn new(master: &'a Value, raid: &'a Value) -> Result<Self> {
        let quests = list(master, "mstQuest").map(|r| (n(r, "id"), r)).collect();
        let phases = list(master, "mstQuestPhase")
            .map(|r| n(r, "questId"))
            .collect::<BTreeSet<_>>();
        let mut releases: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut common: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut groups: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for row in list(master, "mstQuestRelease") {
            releases.entry(n(row, "questId")).or_default().push(row);
        }
        for row in list(master, "mstCommonRelease") {
            common.entry(n(row, "id")).or_default().push(row);
        }
        for row in list(master, "mstQuestGroup").filter(|r| r["type"] == 2) {
            groups
                .entry(n(row, "groupId"))
                .or_default()
                .insert(n(row, "questId"));
        }
        let mut excluded: BTreeSet<_> = rows(raid, "excluded_shared_repeat_quests")?
            .iter()
            .map(|r| {
                if r.is_object() {
                    n(r, "questId")
                } else {
                    r.as_i64().unwrap_or(0)
                }
            })
            .collect();
        excluded.extend(
            list(master, "mstQuestRelease")
                .filter(|r| r["type"] == 27)
                .map(|r| n(r, "questId")),
        );
        for row in list(master, "mstQuest")
            .filter(|r| [94071191, 94071192, 94071194].contains(&n(r, "id")))
        {
            ensure!(
                row["type"] == 5
                    && row["afterClear"] == 3
                    && row["name"] == ""
                    && !phases.contains(&n(row, "id")),
                "Tunguska shared placeholder source changed"
            );
            excluded.insert(n(row, "id"));
        }
        ensure!(
            excluded.iter().all(|q| *q > 0),
            "positive shared raid exclusions required"
        );
        rows(raid, "personal_gate_overrides")?;
        rows(raid, "nested_personal_gate_overrides")?;
        Ok(Self {
            master,
            raid,
            quests,
            phases,
            releases,
            common,
            groups,
            excluded,
            rules: workload::ReleaseRules::default(),
        })
    }
    pub(super) fn with_rules(mut self, rules: workload::ReleaseRules) -> Self {
        self.rules = rules;
        self
    }
    pub fn observe(
        &self,
        scope: i64,
        key: (i64, i64),
        source_phase: &Value,
        tables: &Value,
        at: i64,
        probe: Option<i64>,
    ) -> Result<Value> {
        for name in ["userGame", "tblUserGame"] {
            let game = rows(tables, name)?;
            ensure!(
                scope > 0 && game.len() == 1 && game[0]["userId"] == scope,
                "account scope mismatch"
            );
        }
        ensure!(
            at >= 0 && source_phase["questId"] == key.0 && source_phase["phase"] == key.1,
            "explicit C3 release phase and clock required"
        );
        let mut indexed = BTreeMap::new();
        for row in rows(tables, "userQuest")? {
            ensure!(
                row["userId"] == scope
                    && ["questPhase", "clearNum", "status", "expireAt"]
                        .iter()
                        .all(|k| row[*k].as_i64().is_some_and(|i| i >= 0))
                    && indexed.insert(n(row, "questId"), row).is_none(),
                "invalid or duplicate owned C3 progress"
            );
        }
        let mut state = Observation {
            source: self,
            tables,
            indexed,
            at,
            window: workload::window(self.rules.historical, key).map(|t| (key.0, t)),
            fresh: tables["userGame"][0]["syntheticTestAccount"] == true,
            offline: Vec::new(),
            dates: Vec::new(),
        };
        if let Some((q, t)) = state.window {
            state.offline.push(json!({"offline_rule":"historical-window-v1","quest":q,"date_at":t,"account_at":at}));
        }
        let release = self.releases.get(&key.0).cloned().unwrap_or_default();
        ensure!(
            json!(release) == source_phase["release_conditions"],
            "C3 release/master source changed"
        );
        let stack = [("quest", key.0)];
        let mut observations = Vec::new();
        for row in release {
            let value = state.release(row, key.0, &stack)?;
            observations.push(json!({"source_row":row,"predicate_value":value}));
        }
        let value = if self.excluded.contains(&key.0) {
            Some(false)
        } else {
            all3(observations.iter().map(|r| r["predicate_value"].as_bool()))
        };
        let overwrites: Vec<_> = list(self.master, "mstQuestReleaseOverwrite")
            .filter(|r| r["questId"] == key.0)
            .collect();
        let mut body = json!({"offline_rule":"offline-post-russia-release-v1","quest_id":key.0,"phase":key.1,"predicate_value":value,"conditions":observations,
            "scoped_offline_rules":state.offline,"account_written":false,"quest_available_is_not_uncleared":true,"common_OR_alternatives_preserved":true,"release_overwrite_candidates":overwrites});
        if let Some(probe) = probe {
            ensure!(
                self.common.contains_key(&probe),
                "known canonical common-release probe required"
            );
            body["common_probe_id"] = json!(probe);
            body["predicate_value"] = json!(state.native(113, probe, 0, key.0, &stack)?);
        }
        if !overwrites.is_empty() {
            body["predicate_value"] = Value::Null;
        }
        if !state.dates.is_empty() {
            body["quest_add_date_selections"] = json!(state.dates);
        }
        // A common probe can append scoped offline observations.
        body["scoped_offline_rules"] = json!(state.offline);
        body["observation_sha256"] = json!(digest(&lsg_crypto_codec::json_encode(&body)?));
        Ok(body)
    }
}
struct Observation<'a, 'b> {
    source: &'b PostRussia<'a>,
    tables: &'b Value,
    indexed: BTreeMap<i64, &'b Value>,
    at: i64,
    window: Option<(i64, i64)>,
    fresh: bool,
    offline: Vec<Value>,
    dates: Vec<Value>,
}
fn local_raid(q: i64) -> Option<(i64, i64)> {
    match q {
        94065001 => Some((94064905, 1)),
        94065002 => Some((94064908, 2)),
        94065003 => Some((94064910, 3)),
        94065004 => Some((94064912, 4)),
        _ => None,
    }
}
#[test]
fn personal_raid_scope() {
    for (i, prior) in [94064905, 94064908, 94064910, 94064912]
        .into_iter()
        .enumerate()
    {
        assert_eq!(local_raid(94065001 + i as i64), Some((prior, i as i64 + 1)));
    }
    assert!(local_raid(94065000).is_none() && local_raid(94065005).is_none());
}
impl Observation<'_, '_> {
    fn local_raid_release(&self, current: i64) -> Option<(i64, i64)> {
        let (prior, index) = local_raid(current)?;
        let conditions = self.source.releases.get(&current)?;
        if self.source.excluded.contains(&current)
            || !conditions
                .iter()
                .any(|r| r["type"] == 1 && r["targetId"] == prior && r["value"] == 0)
            || !conditions
                .iter()
                .any(|r| r["type"] == 71 && r["targetId"] == 80349 && r["value"] == index)
        {
            return None;
        }
        Some((prior, index))
    }

    fn progress(&self, q: i64, count: i64) -> Option<bool> {
        if !self.source.quests.contains_key(&q) || !self.source.phases.contains(&q) {
            return None;
        }
        let Some(row) = self.indexed.get(&q) else {
            return if self.fresh { Some(false) } else { None };
        };
        if n(row, "expireAt") != 0 {
            return None;
        }
        Some(if count > 0 {
            n(row, "clearNum") > 0 || n(row, "questPhase") >= count
        } else {
            n(row, "status") & 2 == 0 && n(row, "clearNum") > 0
        })
    }
    fn group_clear(&self, group: i64, count: i64, current: i64) -> Option<bool> {
        let Some(members) = self.source.groups.get(&group) else {
            return Some(false);
        };
        let values: Vec<_> = members
            .iter()
            .filter(|q| **q != current)
            .map(|q| self.progress(*q, 0))
            .collect();
        let yes = values.iter().filter(|v| **v == Some(true)).count() as i64;
        let unknown = values.iter().filter(|v| v.is_none()).count() as i64;
        let needed = count.max(1);
        if yes >= needed {
            Some(true)
        } else if yes + unknown >= needed {
            None
        } else {
            Some(false)
        }
    }
    fn common(
        &mut self,
        id: i64,
        current: i64,
        stack: &[(&'static str, i64)],
    ) -> Result<Option<bool>> {
        if stack.contains(&("common", id)) {
            return Ok(None);
        }
        let Some(rows) = self.source.common.get(&id).cloned() else {
            return Ok(Some(false));
        };
        let mut grouped: Vec<(i64, Vec<&Value>)> = Vec::new();
        for row in rows {
            let key = n(row, "condGroup");
            if let Some((_, group)) = grouped.iter_mut().find(|(id, _)| *id == key) {
                group.push(row);
            } else {
                grouped.push((key, vec![row]));
            }
        }
        let mut next = stack.to_vec();
        next.push(("common", id));
        let mut values = Vec::new();
        for (_, group) in grouped {
            let mut atoms = Vec::new();
            for row in group {
                atoms.push(self.native(
                    n(row, "condType"),
                    n(row, "condId"),
                    n(row, "condNum"),
                    current,
                    &next,
                )?);
            }
            values.push(all3(atoms));
        }
        Ok(any3(values))
    }
    fn available(&mut self, q: i64, stack: &[(&'static str, i64)]) -> Result<Option<bool>> {
        if stack.contains(&("quest", q)) {
            return Ok(None);
        }
        let Some(def) = self.source.quests.get(&q) else {
            return Ok(Some(false));
        };
        if !self.source.phases.contains(&q) || self.source.excluded.contains(&q) {
            return Ok(Some(false));
        }
        if self.indexed.get(&q).is_some_and(|r| n(r, "clearNum") > 0)
            && ![3, 4].contains(&n(def, "afterClear"))
        {
            return Ok(Some(false));
        }
        let mut next = stack.to_vec();
        next.push(("quest", q));
        let mut values = Vec::new();
        for row in self.source.releases.get(&q).cloned().unwrap_or_default() {
            values.push(self.release(row, q, &next)?);
        }
        Ok(all3(values))
    }
    fn personal(&mut self, row: &Value, current: i64) -> Option<bool> {
        self.offline.push(json!({"offline_rule":"c3-finite-personal-raid-entry-v1","source":row,"quest_id":current,"auto_clear":false}));
        Some(
            !self
                .indexed
                .get(&current)
                .is_some_and(|r| n(r, "clearNum") != 0),
        )
    }
    fn date(&self, current: i64) -> i64 {
        self.window
            .filter(|w| w.0 == current)
            .map_or(self.at, |w| w.1)
    }
    fn native(
        &mut self,
        kind: i64,
        target: i64,
        value: i64,
        current: i64,
        stack: &[(&'static str, i64)],
    ) -> Result<Option<bool>> {
        Ok(match kind {
            0 => Some(true),
            12 | 228 => {
                if target != 0 || value <= 0 {
                    None
                } else {
                    Some(if kind == 12 {
                        self.date(current) >= value
                    } else {
                        self.date(current) < value
                    })
                }
            }
            1 => self.progress(target, 0),
            36 => self.progress(target, 0).map(|v| !v),
            46 | 47 => self
                .progress(target, value.max(0))
                .map(|v| if kind == 47 { !v } else { v }),
            113 => self.common(target, current, stack)?,
            26 | 32 => self
                .group_clear(target, value, current)
                .map(|v| if kind == 26 { !v } else { v }),
            172 | 175 | 176 if self.source.rules.personal => {
                let outcome =
                    personal_boss::predicate(self.source.master, self.tables, kind, target, value);
                self.offline.push(json!({"offline_rule":"personal-boss-gauge-v1","type":kind,"target":target,"threshold":value,"matched":outcome}));
                outcome
            }
            217 | 218 => {
                let row = self.indexed.get(&target);
                if row.is_none() && !self.fresh {
                    None
                } else {
                    let matched = row.map_or(0, |r| n(r, "questPhase")) == value;
                    Some(if kind == 218 { !matched } else { matched })
                }
            }
            63 => {
                let events: Vec<_> = rows(self.tables, "userEvent")?
                    .iter()
                    .filter(|r| r["eventId"] == target)
                    .collect();
                ensure!(
                    events.len() <= 1 && (0..32).contains(&value),
                    "C3 event script flag binding differs"
                );
                if let Some(row) = events.first() {
                    Some((n(row, "scriptFlag") as u32) & (1_u32 << value) != 0)
                } else if self.fresh {
                    Some(false)
                } else {
                    None
                }
            }
            92 => Some(false),
            197 => {
                let found = list(self.source.raid, "nested_personal_gate_overrides").find(|r| {
                    r["questId"] == current
                        && n(&r["raw_common_guard"], "condType") == kind
                        && n(&r["raw_common_guard"], "condId") == target
                        && n(&r["raw_common_guard"], "condNum") == value
                });
                if let Some(row) = found {
                    self.personal(row, current)
                } else {
                    None
                }
            }
            _ => None,
        })
    }
    fn release(
        &mut self,
        row: &Value,
        current: i64,
        stack: &[(&'static str, i64)],
    ) -> Result<Option<bool>> {
        ensure!(
            row["questId"] == current && row["openLimit"] == 0,
            "unknown C3 release grouping"
        );
        let (kind, target, value) = (n(row, "type"), n(row, "targetId"), n(row, "value"));
        Ok(match kind {
            12 if target == 0 && value == 0 && self.local_raid_release(current).is_some() => {
                self.offline.push(
                    json!({"offline_rule":"offline-personal-raid-date-v1","quest_id":current}),
                );
                Some(true)
            }
            71 if target == 80349
                && self
                    .local_raid_release(current)
                    .is_some_and(|(_, idx)| idx == value) =>
            {
                let (prior, _) = local_raid(current).context("personal raid source")?;
                if self.progress(prior, 0) == Some(true) {
                    self.personal(row, current)
                } else {
                    Some(false)
                }
            }
            12 => {
                ensure!(target == 0 && value == 0, "unknown C3 quest date predicate");
                let mut quest = *self
                    .source
                    .quests
                    .get(&current)
                    .context("C3 date quest definition")?;
                let adds: Vec<_> = list(self.source.master, "mstQuestAdd")
                    .filter(|r| r["questId"] == current)
                    .collect();
                let selected = if adds.is_empty() {
                    None
                } else {
                    let now = self.date(current);
                    Some(super::quest_add::select(&adds, current, now, |id| {
                        self.common(id, current, stack)
                    })?)
                };
                let result = if let Some(selected) = &selected {
                    match selected["status"].as_str() {
                        Some("unknown") => None,
                        Some("override") => {
                            quest = &selected["selected_row"];
                            Some(
                                n(quest, "openedAt") <= self.date(current)
                                    && self.date(current) < n(quest, "closedAt"),
                            )
                        }
                        _ => Some(
                            n(quest, "openedAt") <= self.date(current)
                                && self.date(current) < n(quest, "closedAt"),
                        ),
                    }
                } else {
                    Some(
                        n(quest, "openedAt") <= self.date(current)
                            && self.date(current) < n(quest, "closedAt"),
                    )
                };
                if let Some(selected) = selected {
                    self.dates.push(selected);
                }
                result
            }
            101 | 102 => {
                let present = rows(self.tables, "userQuestRoute")?
                    .iter()
                    .any(|r| r["questId"] == target && r["routeId"] == value);
                Some(if kind == 102 { !present } else { present })
            }
            268 => self.available(target, stack)?.map(|v| !v),
            32 => self.group_clear(target, value, current),
            35 => {
                let shops: Vec<_> = list(self.tables, "userShop")
                    .filter(|r| r["shopId"] == target)
                    .collect();
                if shops.is_empty() && !self.fresh {
                    None
                } else {
                    Some(shops.iter().any(|r| n(r, "num") > 0))
                }
            }
            215 => {
                let clear = self.progress(target, 0);
                if clear != Some(true) {
                    clear
                } else {
                    self.indexed
                        .get(&target)
                        .map(|r| self.at as i128 - n(r, "updatedAt") as i128 >= value as i128)
                }
            }
            27 | 28 | 71 => {
                let found = list(self.source.raid, "personal_gate_overrides")
                    .find(|r| r["questId"] == current && r["raw_shared_guard"] == *row);
                if let Some(policy) = found {
                    self.personal(policy, current)
                } else if self.source.excluded.contains(&current) {
                    Some(false)
                } else {
                    None
                }
            }
            _ => self.native(kind, target, value, current, stack)?,
        })
    }
}

/// Streaming predicate parity. Each vector carries only the source tables used
/// by this component; no complete 441-table master is decoded by the verifier.
pub fn verify(path: &std::path::Path) -> Result<Value> {
    let input = std::fs::File::open(path)?;
    let mut cases =
        serde_json::Deserializer::from_reader(std::io::BufReader::new(input)).into_iter::<Value>();
    let first = cases.next().context("empty C3 predicate vectors")??;
    let (header, first_case) = if first["kind"] == "header" {
        (Some(first), None)
    } else {
        (None, Some(first))
    };
    if let Some(header) = &header {
        ensure!(
            header["source_master_sha256"]
                == "b21bcca549ccfbdf4b7e751df2ebcd82d5ae533d5768979c0b0f6bad78fe77a2",
            "C3 vector master binding differs"
        );
    }
    let fixed = header
        .as_ref()
        .map(|h| PostRussia::new(&h["master"], &h["raid"]))
        .transpose()?;
    let fresh = header.as_ref().map(|h| {
        let mut tables = h["tables"].clone();
        tables["userQuest"] = json!([]);
        tables["userGame"][0]["syntheticTestAccount"] = json!(true);
        tables
    });
    let mut count = 0;
    let mut rejected = 0;
    for case in first_case
        .into_iter()
        .map(Ok::<_, serde_json::Error>)
        .chain(cases)
    {
        let case = case?;
        let result = (|| {
            let local;
            let source = if let Some(source) = &fixed {
                source
            } else {
                local = PostRussia::new(&case["master"], &case["raid"])?;
                &local
            };
            let tables = if let Some(header) = &header {
                match case["mode"].as_str() {
                    Some("actual") => &header["tables"],
                    Some("fresh-missing") => fresh.as_ref().context("C3 fresh fixture")?,
                    _ => bail!("unknown C3 source fixture mode"),
                }
            } else {
                &case["tables"]
            };
            source.observe(
                case["scope"].as_i64().context("release scope")?,
                (
                    case["key"][0].as_i64().context("release quest")?,
                    case["key"][1].as_i64().context("release phase")?,
                ),
                &case["source_phase"],
                tables,
                case["at"].as_i64().context("release clock")?,
                case.get("probe").and_then(Value::as_i64),
            )
        })();
        if case["rejected"] == true {
            ensure!(
                result.is_err(),
                "expected C3 release rejection {}",
                case["label"]
            );
            rejected += 1;
        } else {
            let actual = result.with_context(|| format!("C3 release {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "C3 release mismatch {}: {}",
                case["label"],
                super::first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        count += 1;
    }
    ensure!(count > 0, "empty C3 predicate vectors");
    Ok(json!({"passed":true,"cases":count,"rejected":rejected,"complete_masters_decoded":0}))
}
