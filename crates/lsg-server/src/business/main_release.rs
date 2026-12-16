//! Ordinary main-story release conjunction over one authenticated snapshot.
//! Unknown retained facts remain unknown; this is not an AP or entry authorizer.
use super::*;
fn n(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("main release integer {key}"))
}
fn list<'a>(master: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    master[key].as_array().into_iter().flatten()
}
fn conjunction(values: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut unknown = false;
    for value in values {
        if value == Some(false) {
            return Some(false);
        }
        unknown |= value.is_none();
    }
    if unknown { None } else { Some(true) }
}
pub struct Gate<'a> {
    master: &'a Value,
    quests: BTreeMap<i64, &'a Value>,
    materials: BTreeSet<i64>,
}
#[derive(Clone, Copy)]
enum ReleaseContext {
    ChapterScale,
    Main,
    Personal,
    ChapterFree,
}
fn chapter_free(master: &Value, q: i64) -> Result<bool> {
    Ok(quest_war::war(master, q)?.is_some_and(|war| {
        (100..=108).contains(&war)
            || (201..=204).contains(&war)
            || (300..=311).contains(&war)
            || (400..=407).contains(&war)
            || [500, 501, 503, 9128, 9135].contains(&war)
    }))
}
impl<'a> Gate<'a> {
    pub fn new(master: &'a Value) -> Result<Self> {
        let mut quests = BTreeMap::new();
        for row in rows(master, "mstQuest")? {
            ensure!(
                quests.insert(n(row, "id")?, row).is_none(),
                "duplicate native quest definition"
            );
        }
        let materials = list(master, "mstQuestScriptMaterialNext")
            .map(|r| n(r, "questId"))
            .collect::<Result<_>>()?;
        Ok(Self {
            master,
            quests,
            materials,
        })
    }
    pub(super) fn progress(
        &self,
        tables: &Value,
        scope: i64,
        q: i64,
        native: bool,
    ) -> Result<Option<bool>> {
        let Some(def) = self.quests.get(&q) else {
            return Ok(None);
        };
        if self.materials.contains(&q)
            || !(def["type"] == 1 || native && def["type"] == 5)
            || def["afterClear"] == 4
            || n(def, "intervalHours")? != 0
            || n(def, "displayHours")? != 0
        {
            return Ok(None);
        }
        let selected: Vec<_> = rows(tables, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == q)
            .collect();
        ensure!(selected.len() <= 1, "duplicate retained quest history");
        let Some(row) = selected.first() else {
            return Ok(None);
        };
        ensure!(
            row["userId"] == scope
                && ["questPhase", "clearNum", "status", "expireAt"]
                    .iter()
                    .all(|k| row[*k].as_i64().is_some_and(|v| v >= 0)),
            "invalid owned retained quest history"
        );
        if row["expireAt"] != 0 {
            return Ok(None);
        }
        Ok(Some(n(row, "status")? & 2 == 0 && n(row, "clearNum")? > 0))
    }
    pub(super) fn native_supported(&self, tables: &Value, q: i64) -> Result<bool> {
        let def = self.quests.get(&q).context("unknown native group member")?;
        if self.materials.contains(&q)
            || !(def["type"] == 1 || def["type"] == 5)
            || def["afterClear"] == 4
            || n(def, "intervalHours")? != 0
            || n(def, "displayHours")? != 0
        {
            return Ok(false);
        }
        let selected: Vec<_> = rows(tables, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == q)
            .collect();
        ensure!(selected.len() <= 1, "unique native group history");
        Ok(selected
            .first()
            .map(|r| n(r, "expireAt"))
            .transpose()?
            .unwrap_or(0)
            == 0)
    }
    fn common(&self, tables: &Value, scope: i64, id: i64) -> Result<Option<bool>> {
        let rows: Vec<_> = list(self.master, "mstCommonRelease")
            .filter(|r| r["id"] == id)
            .collect();
        if rows.is_empty() {
            return Ok(None);
        }
        let mut seen = BTreeSet::new();
        let mut groups: Vec<(i64, Vec<&Value>)> = Vec::new();
        for row in rows {
            let Some(object) = row.as_object() else {
                return Ok(None);
            };
            if object.len() != 6
                || [
                    "id",
                    "priority",
                    "condGroup",
                    "condType",
                    "condId",
                    "condNum",
                ]
                .iter()
                .any(|k| !object.contains_key(k) || row[*k].as_i64().is_none())
            {
                return Ok(None);
            }
            let kind = n(row, "condType")?;
            let target = n(row, "condId")?;
            let num = n(row, "condNum")?;
            let group = n(row, "condGroup")?;
            let priority = n(row, "priority")?;
            if id <= 0
                || target <= 0
                || group < 0
                || priority < 0
                || !(kind == 1 && num == 0 || kind == 63 && (0..32).contains(&num))
                || !seen.insert((group, priority))
            {
                return Ok(None);
            }
            if kind == 1 && !self.quests.contains_key(&target)
                || kind == 63 && !list(self.master, "mstEvent").any(|r| r["id"] == target)
            {
                return Ok(None);
            }
            if let Some((_, rows)) = groups.iter_mut().find(|(g, _)| *g == group) {
                rows.push(row)
            } else {
                groups.push((group, vec![row]));
            }
        }
        let mut unknown = false;
        for (_, group) in groups {
            let mut values = Vec::new();
            for row in group {
                let value = if row["condType"] == 1 {
                    self.progress(tables, scope, n(row, "condId")?, true)?
                } else {
                    let events: Vec<_> = tables["userEvent"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|r| r["eventId"] == row["condId"])
                        .collect();
                    ensure!(events.len() <= 1, "duplicate retained event history");
                    if let Some(event) = events.first() {
                        ensure!(event["userId"] == scope, "retained event owner");
                        if event.get("scriptFlag").is_none_or(Value::is_null) {
                            None
                        } else {
                            let flag = n(event, "scriptFlag")?;
                            ensure!(
                                (-(1_i64 << 31)..(1_i64 << 32)).contains(&flag),
                                "native event script word"
                            );
                            Some(((flag as u32) >> n(row, "condNum")?) & 1 != 0)
                        }
                    } else {
                        None
                    }
                };
                values.push(value);
                if value == Some(false) {
                    break;
                }
            }
            let value = conjunction(values);
            if value == Some(true) {
                return Ok(Some(true));
            }
            unknown |= value.is_none();
        }
        Ok(if unknown { None } else { Some(false) })
    }
    pub fn observe(&self, tables: &Value, scope: i64, q: i64, p: i64, at: i64) -> Result<Value> {
        self.observe_native(tables, scope, q, p, at, false)
    }
    /// Source pre_russia_free v2 also recognizes whole-clear Free prerequisites.
    /// This observation does not authorize a phase, party, AP charge or reward.
    pub fn observe_free(
        &self,
        tables: &Value,
        scope: i64,
        q: i64,
        p: i64,
        at: i64,
    ) -> Result<Value> {
        self.observe_context(tables, scope, q, p, at, ReleaseContext::ChapterFree)
    }
    pub(super) fn observe_native(
        &self,
        tables: &Value,
        scope: i64,
        q: i64,
        p: i64,
        at: i64,
        personal: bool,
    ) -> Result<Value> {
        self.observe_context(
            tables,
            scope,
            q,
            p,
            at,
            if personal {
                ReleaseContext::Personal
            } else {
                ReleaseContext::Main
            },
        )
    }
    pub(super) fn observe_chapter_scale(
        &self,
        tables: &Value,
        scope: i64,
        p: i64,
        at: i64,
    ) -> Result<Value> {
        let mut targets = rows(self.master, "mstQuestRelease")?
            .iter()
            .filter(|r| r["questId"] == 2000411 && r["type"] == 1 && r["targetId"] == 93020403);
        ensure!(
            targets
                .next()
                .is_some_and(|r| r["value"] == 0 && r["openLimit"] == 0)
                && targets.next().is_none(),
            "exact ChapterScale mandatory Free prerequisite"
        );
        self.observe_context(tables, scope, 2000411, p, at, ReleaseContext::ChapterScale)
    }
    fn free_progress(&self, tables: &Value, scope: i64, q: i64) -> Result<Option<bool>> {
        let Some(def) = self.quests.get(&q) else {
            return Ok(None);
        };
        if def["type"] != 2 || !chapter_free(self.master, q)? {
            return self.progress(tables, scope, q, false);
        }
        if ![json!(1), json!(3)].contains(&def["afterClear"])
            || n(def, "intervalHours")? != 0
            || n(def, "displayHours")? != 0
            || self.materials.contains(&q)
        {
            return Ok(None);
        }
        let selected: Vec<_> = rows(tables, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == q)
            .collect();
        ensure!(
            selected.len() <= 1,
            "duplicate chapter Free prerequisite history"
        );
        let Some(saved) = selected.first() else {
            return Ok(None);
        };
        ensure!(
            saved["userId"] == scope
                && ["questPhase", "clearNum", "status", "expireAt"]
                    .iter()
                    .all(|k| saved[*k]
                        .as_i64()
                        .is_some_and(|v| (0..=i32::MAX as i64).contains(&v))),
            "invalid owned chapter Free prerequisite history"
        );
        Ok(if saved["expireAt"] != 0 {
            None
        } else {
            Some(n(saved, "status")? & 2 == 0 && n(saved, "clearNum")? > 0)
        })
    }
    fn observe_context(
        &self,
        tables: &Value,
        scope: i64,
        q: i64,
        p: i64,
        at: i64,
        context: ReleaseContext,
    ) -> Result<Value> {
        ensure!(
            scope > 0 && q > 0 && p > 0 && at >= 0,
            "positive native release coordinates"
        );
        for key in ["userGame", "tblUserGame"] {
            let game = rows(tables, key)?;
            ensure!(
                game.len() == 1 && game[0]["userId"] == scope,
                "release snapshot owner differs"
            );
        }
        let quest = self.quests.get(&q).context("unknown main quest")?;
        ensure!(
            match context {
                ReleaseContext::ChapterScale => q == 2000411 && quest["type"] == 1,
                ReleaseContext::Main => quest["type"] == 1,
                ReleaseContext::Personal =>
                    quest["type"] == 1 || (1000830..1000837).contains(&q) && quest["type"] == 5,
                ReleaseContext::ChapterFree => quest["type"] == 2 && chapter_free(self.master, q)?,
            },
            "ordinary or personal Solomon quest required"
        );
        let phases: Vec<_> = list(self.master, "mstQuestPhase")
            .filter(|r| r["questId"] == q && r["phase"] == p)
            .collect();
        ensure!(phases.len() == 1, "unique native release phase required");
        let details: Vec<_> = list(self.master, "mstQuestPhaseDetail")
            .filter(|r| r["questId"] == q && r["phase"] == p)
            .collect();
        ensure!(details.len() <= 1, "duplicate phase detail");
        let overwritten = list(self.master, "mstQuestReleaseOverwrite").any(|r| r["questId"] == q);
        let mut atoms = Vec::new();
        for row in list(self.master, "mstQuestRelease").filter(|r| r["questId"] == q) {
            let kind = n(row, "type")?;
            let target = n(row, "targetId")?;
            let value = n(row, "value")?;
            let group = n(row, "openLimit")?;
            let observed = if kind == 1 && value == 0 && group == 0 {
                if matches!(context, ReleaseContext::ChapterFree)
                    || matches!(context, ReleaseContext::ChapterScale) && target == 93020403
                {
                    self.free_progress(tables, scope, target)?
                } else {
                    self.progress(tables, scope, target, false)?
                }
            } else if kind == 12 && target == 0 && value == 0 && group == 0 && !overwritten {
                let adds: Vec<_> = list(self.master, "mstQuestAdd")
                    .filter(|r| r["questId"] == q)
                    .collect();
                let selected =
                    quest_add::select(&adds, q, at, |id| self.common(tables, scope, id))?;
                if selected["status"] == "unknown" {
                    None
                } else {
                    let effective = if selected["status"] == "override" {
                        &selected["selected_row"]
                    } else {
                        quest
                    };
                    let start = effective["openedAt"].as_i64();
                    let end = effective["closedAt"].as_i64();
                    match (start, end) {
                        (Some(start), Some(end))
                            if i32::try_from(start).is_ok() && i32::try_from(end).is_ok() =>
                        {
                            Some(start <= at && at < end)
                        }
                        _ => None,
                    }
                }
            } else {
                None
            };
            atoms.push(observed);
        }
        let flag = n(details.first().copied().unwrap_or(quest), "flag")?;
        Ok(
            json!({"predicate_value":if overwritten{None}else{conjunction(atoms.iter().copied())},"route":if flag&2!=0{"scenario"}else{"battle"},"all_base_atoms_known":atoms.iter().all(Option::is_some),"atoms":atoms,"full_entry_verified":false}),
        )
    }
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    verify_context(path, false)
}
pub fn verify_free(path: &std::path::Path) -> Result<Value> {
    verify_context(path, true)
}
fn verify_context(path: &std::path::Path, free: bool) -> Result<Value> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("main release header")??)?;
    let gate = Gate::new(&header["master"])?;
    let mut cases = 0;
    let mut slots = BTreeSet::new();
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        let slot = n(&case, "slot")?;
        let tables = case
            .get("tables")
            .filter(|v| !v.is_null())
            .unwrap_or(&header["slots"][slot as usize]);
        let actual = gate.observe_context(
            tables,
            n(&case, "scope")?,
            n(&case, "quest")?,
            n(&case, "phase")?,
            n(&case, "at")?,
            if free {
                ReleaseContext::ChapterFree
            } else {
                ReleaseContext::Main
            },
        )?;
        ensure!(
            actual == case["expected"],
            "ordinary main release mismatch {}",
            first_difference(&actual, &case["expected"], "$").unwrap_or_default()
        );
        cases += 1;
        slots.insert(slot);
    }
    ensure!(
        cases > 0 && slots.len() == 4,
        "four-slot main release coverage required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"slots":slots.len(),"entry_authorization_verified":false}),
    )
}
