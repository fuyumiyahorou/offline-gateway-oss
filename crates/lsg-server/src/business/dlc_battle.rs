//! Native combat runs on a disposable copy. Only the frozen encounter lives in the pack store.
use super::*;
pub(super) fn owns(id: i64) -> bool {
    (803_000_000_000_000..804_000_000_000_000).contains(&id)
}
impl Gateway {
    pub(super) fn dlc_setup(
        &mut self,
        lib: &story_dlc::Library,
        index: usize,
        q: u32,
        fields: &Fields,
        at: i64,
    ) -> Result<Value> {
        let slot = &self.slots[index];
        let user = slot.identity.user_id;
        let engine = self
            .battle_engine
            .as_ref()
            .context("missing battle engine")?;
        let key = text(fields, "idempotencyKey")?;
        ensure!(
            (1..=128).contains(&key.len()) && number(fields, "questPhase")? == 1,
            "invalid encounter"
        );
        let snapshot = lib.start_battle(user, q, key, || {
            let mut shadow = slot.tables.clone();
            let mut counters = slot.counters.clone();
            counters.insert(
                "tutorial:battle_id".into(),
                1_000_000_000_000 + economy_rules::random_below(999_999_999_999)? as i64,
            );
            let selection = battle_support::select(
                &self.master,
                &self.slots,
                index,
                fields,
                at,
                self.config.business.economy == "offline_boosted",
            )?;
            let seed = economy_rules::random_below(i32::MAX as u64)? as i64 + 1;
            engine.setup(
                &self.master,
                &mut shadow,
                &mut counters,
                battle_engine::Setup {
                    fields,
                    at,
                    seed,
                    selection: selection.as_ref(),
                },
            )?;
            let battle = &mut shadow["battle"][0];
            battle["questId"] = json!(q);
            let frozen = json!({"battle":battle,"selection":selection});
            Ok(rmp_serde::from_slice(&rmp_serde::to_vec_named(&frozen)?)?)
        })?;
        let frozen = serde_json::to_value(snapshot)?;
        let mut payload = packet(
            "battle_setup",
            json!({}),
            json!({"battle":[frozen["battle"]]}),
            at,
        );
        self.battle_names.project(
            &mut payload,
            &self.config,
            &self.master,
            &self.master_sha256,
        )?;
        if !frozen["selection"].is_null()
            && let Some((selected, code)) = battle_support::projection(&self.master, &frozen, at)?
        {
            battle_support::project(&mut payload, &selected, &code)?;
        }
        Ok(payload)
    }
    pub(super) fn dlc_result(
        &self,
        lib: &story_dlc::Library,
        index: usize,
        report: &Value,
        at: i64,
    ) -> Result<Value> {
        let slot = &self.slots[index];
        let user = slot.identity.user_id;
        let mut shadow = slot.tables.clone();
        shadow["userQuest"] = dlc_quests(lib, user, &slot.tables, at)?;
        let engine = self
            .battle_engine
            .as_ref()
            .context("missing battle engine")?;
        let mut success = Value::Null;
        lib.settle_battle(
            user,
            report["battleId"].as_i64().context("battle identity")?,
            report["battleResult"] == 1,
            |frozen| {
                let frozen = serde_json::to_value(frozen)?;
                let battle = &frozen["battle"];
                shadow["battle"] = json!([battle]);
                success = engine.snapshot(&shadow, report)?;
                shadow["battle"] = json!([]);
                battle_snapshot::project(&mut success, &shadow, battle)?;
                Ok(())
            },
        )?;
        let quests = dlc_quests(lib, user, &slot.tables, at)?;
        Ok(packet(
            "battle_result",
            success,
            json!({"battle":[],"userQuest":quests}),
            at,
        ))
    }
}
