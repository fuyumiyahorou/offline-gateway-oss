use super::*;
pub(in crate::business) struct Request<'a> {
    pub types: &'a Value,
    pub tables: &'a Value,
    pub counters: &'a BTreeMap<String, i64>,
    pub stage: &'a Value,
    pub scope: i64,
    pub key: (i64, i64),
    pub at: i64,
    pub outcome: &'a str,
    pub progression: bool,
}
pub(in crate::business) type Proposal = (Value, BTreeMap<String, i64>, Value, Value, Value);
impl Chapter {
    pub(in crate::business) fn run(
        &self,
        request: Request<'_>,
        callback: impl FnOnce(Value, BTreeMap<String, i64>, Value) -> Result<Proposal>,
    ) -> Result<Proposal> {
        let Request {
            types,
            tables,
            counters,
            stage,
            scope,
            key,
            at,
            outcome,
            mut progression,
        } = request;
        ensure!(
            ["active", "won", "retired"].contains(&outcome),
            "trusted replay outcome"
        );
        let current = self
            .current(stage, scope)?
            .context("explicit replay round required")?;
        let ticket =
            if let Some(ticket) = stage.get("active_parallel_replay").filter(|v| !v.is_null()) {
                let frozen = stage.get("active_parallel_progression_rule");
                ensure!(
                    !progression || frozen == Some(&json!(PROGRESSION)),
                    "active replay progression cannot change"
                );
                progression = frozen == Some(&json!(PROGRESSION));
                ensure!(
                    outcome != "active"
                        && rows(tables, "battle")?.len() == 1
                        && ticket["source"] == self.pin()?
                        && ticket["account"] == scope
                        && ticket["war_id"] == self.war()?
                        && ticket["quest_id"] == key.0
                        && ticket["phase"] == key.1
                        && ticket["replay_round"] == current["round"]
                        && ticket["canonical_quests_sha256"] == hash(&tables["userQuest"])?,
                    "active replay source/coordinates/canonical history changed"
                );
                ticket.clone()
            } else {
                self.admit(tables, stage, scope, key, n(&current, "round")?)?
            };
        let virtual_tables = self.source_view(tables, stage, scope, at)?;
        let mut proposed_stage = stage.clone();
        proposed_stage["active_parallel_replay"] = ticket.clone();
        if progression {
            proposed_stage["active_parallel_progression_rule"] = json!(PROGRESSION);
        }
        let (proposed, counts, next, mut success, mut detail) =
            callback(virtual_tables, counters.clone(), proposed_stage)?;
        let mut next = self.save_routes(&proposed, &next, scope)?;
        let mut restored = ledger::restore_owned(types, tables, proposed, scope, progression)?;
        let after = restored["tables"].take();
        let mut proof = restored["proof"].take();
        if progression {
            proof["progression_rule"] = json!(PROGRESSION);
        }
        if outcome == "retired" {
            for key in [
                "qp",
                "stone",
                "freeStone",
                "lv",
                "exp",
                "costMax",
                "friendKeep",
            ] {
                if let Some(old) = tables["userGame"][0].get(key) {
                    ensure!(
                        after["userGame"][0][key]
                            .as_i64()
                            .context("retired game reward")?
                            <= old.as_i64().context("canonical game reward")?,
                        "retired replay cannot credit game rewards"
                    );
                }
            }
            for name in [
                "userItem",
                "userSvtCoin",
                "userPresentBox",
                "userSvt",
                "userSvtStorage",
                "userEquip",
                "userSvtCollection",
            ] {
                if tables.get(name).is_some() {
                    ensure!(
                        after[name] == tables[name],
                        "retired replay cannot credit inventory or bond"
                    );
                }
            }
        }
        if outcome == "active" {
            ensure!(
                rows(&after, "battle")?.len() == 1 && next["active_parallel_replay"] == ticket,
                "replay setup must retain battle and ticket"
            );
        } else {
            ensure!(
                rows(&after, "battle")?.is_empty(),
                "replay finish must retire battle"
            );
            if outcome == "won" {
                next = self.complete(
                    &after,
                    &next,
                    &ticket,
                    &json!({"success":success,"detail":detail}),
                    at,
                )?;
            } else {
                next.as_object_mut()
                    .context("replay stage")?
                    .remove("active_parallel_replay");
            }
            next.as_object_mut()
                .context("replay stage")?
                .remove("active_parallel_progression_rule");
        }
        if success.get("oldUserQuest").is_some() {
            // A transferred save can have the terminal clear but no original
            // row for an optional earlier quest. Keep its virtual snapshot
            // in the response only, never in canonical progress.
            let mut old = tables["userQuest"].clone();
            if outcome != "active"
                && !rows(tables, "userQuest")?
                    .iter()
                    .any(|r| r["questId"] == key.0)
                && let Some(row) = rows(&success, "oldUserQuest")?
                    .iter()
                    .find(|r| r["questId"] == key.0 && r["userId"] == scope)
            {
                old.as_array_mut()
                    .context("canonical quests")?
                    .push(row.clone());
            }
            success["oldUserQuest"] = old;
        }
        proof["ticket"] = ticket;
        proof["outcome"] = json!(outcome);
        detail["parallel_replay"] = proof;
        Ok((after, counts, next, success, detail))
    }
}
