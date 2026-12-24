//! Selected combat uses the child phase. The parent owns progress and first gifts.
use super::*;
use std::borrow::Cow;

#[derive(Debug, Copy, Clone, PartialEq)]
pub(super) struct Branch {
    pub parent: i64,
    pub child: i64,
    pub index: i64,
}

pub(super) fn resolve(phase: &Value, index: i64) -> Result<Option<Branch>> {
    let choices = phase["script"]
        .get("questSelect")
        .filter(|v| !v.is_null())
        .unwrap_or(&phase["questSelect"]);
    if choices.is_null() {
        return Ok(None);
    }
    let ids = choices.as_array().context("quest selection list")?;
    if ids.is_empty() {
        return Ok(None);
    }
    let parent = phase["questId"].as_i64().context("selection parent")?;
    ensure!(
        i32::try_from(index).is_ok() && ids.iter().all(|v| v.as_i64().is_some_and(|id| id > 0)),
        "native quest selection coordinates"
    );
    let selected = usize::try_from(index).ok().and_then(|i| ids.get(i));
    if selected.is_none() {
        let route = &phase["script"]["phaseRouteSelect"];
        ensure!(
            route.is_null()
                || route == false
                || route == 0
                || route.as_array().is_some_and(Vec::is_empty),
            "phase route requires an explicit playable candidate"
        );
    }
    Ok(Some(Branch {
        parent,
        child: selected.and_then(Value::as_i64).unwrap_or(parent),
        index,
    }))
}

impl Engine {
    pub(super) fn branch(
        &self,
        master: &Value,
        parent: i64,
        p: i64,
        variant: i64,
        index: i64,
    ) -> Result<Option<Branch>> {
        let Some(model) = self.runtime.extended(parent, p, variant) else {
            // A history branch may share a deck number with its parent, but
            // only the chosen phase owns the support menu and the NPCs.
            let Some(family) = historical::family(master, parent) else {
                return Ok(None);
            };
            let Some(phase) = rows(master, "mstQuestPhase")?
                .iter()
                .find(|r| r["questId"] == parent && r["phase"] == p)
            else {
                return Ok(None);
            };
            let Some(branch) = resolve(phase, index)? else {
                return Ok(None);
            };
            if branch.child == parent
                || !event_party::mixed::applies(master, (branch.child, p))?
                || matches!(family["tier"].as_str(), Some("T3" | "T4"))
            {
                return Ok(None);
            }
            for id in [parent, branch.child] {
                ensure!(
                    rows(family, "quests")?.iter().any(|v| v["id"] == id
                        && v["combat"]
                            .as_array()
                            .is_some_and(|phases| phases.contains(&json!(p)))),
                    "history choice outside the current event"
                );
                self.runtime.encounter("history", id, p, variant)?;
            }
            return Ok(Some(branch));
        };
        let group = model.group()?;
        if !matches!(group, "post-russia" | "servant") {
            return Ok(None);
        }
        let phase = rows(master, "mstQuestPhase")?
            .iter()
            .find(|r| r["questId"] == parent && r["phase"] == p)
            .context("selection phase")?;
        let Some(branch) = resolve(phase, index)? else {
            return Ok(None);
        };
        let child = self
            .runtime
            .extended(branch.child, p, variant)
            .context("selected battle phase absent")?;
        ensure!(child.group()? == group, "cross-domain quest selection");
        let expected = if group == "servant" { 3 } else { 1 };
        for q in [parent, branch.child] {
            let entry = self.runtime.encounter(group, q, p, variant)?;
            ensure!(
                entry["quest"]["type"] == expected,
                "branch requires a personal battle"
            );
        }
        Ok(Some(branch))
    }
    pub(super) fn servant_event<'a>(
        &self,
        master: &Value,
        t: &'a Value,
        q: i64,
        p: i64,
        variant: i64,
    ) -> Result<Option<(&'a Value, Option<event_party::Submitted>)>> {
        let Some(m) = self.runtime.extended(q, p, variant) else {
            return Ok(None);
        };
        if m.group()? != "servant" {
            return Ok(None);
        }
        let phase = rows(master, "mstQuestPhase")?
            .iter()
            .find(|r| r["questId"] == q && r["phase"] == p)
            .context("servant phase")?;
        let script = &phase["script"];
        if !["useEventDeckNo", "initEventDeckNo"]
            .iter()
            .any(|k| script[*k].as_i64().is_some_and(|v| v > 0))
            && m.core.ap["effective_AP_flag"]
                .as_i64()
                .context("servant flags")?
                & ((1 << 20) | (1 << 24))
                == 0
        {
            return Ok(None);
        }
        let event = battle_extended::event(master, q)?;
        let mut candidates = rows(t, "userEventDeck")?.iter().filter(|d| {
            d["userId"] == t["userGame"][0]["userId"]
                && d["eventId"] == event
                && d["deckNo"] == m.core.binding()["requested_deck_no"]
        });
        let Some(saved) = candidates.next() else {
            return Ok(None);
        };
        ensure!(candidates.next().is_none(), "duplicate saved event deck");
        let deck = &saved["deckInfo"];
        Ok(Some((
            deck,
            event_party::submitted(master, (q, p), script, deck)?,
        )))
    }
    pub(in crate::business) fn selected_fields(
        &self,
        master: &Value,
        tables: &Value,
        fields: &Fields,
    ) -> Result<Fields> {
        let mut mapped = fields.clone();
        if let Some(branch) = self.branch(
            master,
            number(fields, "questId")?,
            number(fields, "questPhase")?,
            number(fields, "enemySelect")?,
            number(fields, "questSelect")?,
        )? {
            mapped.insert("questId".into(), json!(branch.child));
        }
        if let Some((_, Some(npc))) = self.servant_event(
            master,
            tables,
            number(&mapped, "questId")?,
            number(&mapped, "questPhase")?,
            number(&mapped, "enemySelect")?,
        )? && !npc.mixed
        {
            for key in [
                "followerId",
                "followerType",
                "followerClassId",
                "followerSupportDeckId",
                "recommendSupportIdx",
            ] {
                mapped.insert(key.into(), json!(0));
            }
        }
        Ok(mapped)
    }
}

pub(super) fn quote_view(tables: &Value, branch: Option<Branch>) -> Result<Cow<'_, Value>> {
    let Some(branch) = branch.filter(|b| b.child != b.parent) else {
        return Ok(Cow::Borrowed(tables));
    };
    let mut shadow = tables.clone();
    let quests = rows_mut(&mut shadow, "userQuest")?;
    let mut parents = quests.iter().filter(|r| r["questId"] == branch.parent);
    let mut row = parents
        .next()
        .context("parent progress for child AP quote")?
        .clone();
    ensure!(parents.next().is_none(), "ambiguous parent quest progress");
    row["questId"] = json!(branch.child);
    quests.retain(|r| r["questId"] != branch.child);
    quests.push(row);
    Ok(Cow::Owned(shadow))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parent_fallback_and_quote_isolation() -> Result<()> {
        let mut phase = json!({"questId":11,"script":{"questSelect":[11,12]}});
        let selected = resolve(&phase, 1)?;
        assert_eq!(selected.unwrap().child, 12);
        for i in [-1, 0, 2] {
            assert_eq!(resolve(&phase, i)?.unwrap().child, 11);
        }
        assert!(resolve(&phase, i64::MAX).is_err());
        phase["script"]["phaseRouteSelect"] = json!(1);
        assert!(resolve(&phase, 2).is_err());
        let tables =
            json!({"userQuest":[{"questId":11,"questPhase":2},{"questId":12,"questPhase":9}]});
        let shadow = quote_view(&tables, selected)?;
        assert_eq!(shadow["userQuest"][1]["questPhase"], 2);
        assert_eq!(tables["userQuest"][1]["questPhase"], 9);
        Ok(())
    }
}
