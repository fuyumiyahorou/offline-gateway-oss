use super::*;
impl Catalog {
    pub(super) fn project_auxiliary(
        &self,
        payload: &mut Value,
        tables: &Value,
        stage: &Value,
        scope: i64,
    ) -> Result<()> {
        let marker = stage
            .get("active_parallel_replay")
            .filter(|v| !v.is_null())
            .or_else(|| stage.get("parallel_replay_party_view"));
        for name in ["userQuestRoute", "userEventDataLost", "userEventDeck"] {
            if name == "userEventDeck" && marker.is_none() {
                continue;
            }
            if tables.get(name).is_some()
                && !["replaced", "updated"]
                    .iter()
                    .any(|z| payload["cache"][*z].get(name).is_some())
            {
                if !payload["cache"]["updated"].is_object() {
                    payload["cache"]["updated"] = json!({});
                }
                payload["cache"]["updated"][name] = tables[name].clone();
            }
        }
        for zone in ["replaced", "updated"] {
            let target = &mut payload["cache"][zone];
            if target.get("userQuestRoute").is_some() {
                for war in &self.order {
                    let model = &self.chapters[war];
                    if let Some(current) = model.current(stage, scope)? {
                        let round = &current["rounds"][current["round"].to_string()];
                        for row in round
                            .get("routes")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                        {
                            let mut alias = row.clone();
                            alias["questId"] = json!(n(row, "questId")? + 1_600_000_000);
                            rows_mut(target, "userQuestRoute")?.push(alias);
                        }
                    }
                }
            }
            if let Some(marker) = marker
                && target.get("userEventDeck").is_some()
            {
                let model = self
                    .chapters
                    .get(&n(marker, "war_id")?)
                    .context("party view replay chapter")?;
                let current = model.current(stage, scope)?.context("party view round")?;
                ensure!(
                    current["round"] == marker["replay_round"] && model.eligible(tables, scope)?,
                    "party view current eligible replay round"
                );
                let ids = model.isolated_ids(
                    "userEventDeck",
                    &model.rule["isolated_tables"]["userEventDeck"],
                )?;
                let round = &current["rounds"][current["round"].to_string()];
                let saved = round["mechanism_tables"]
                    .get("userEventDeck")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                let saved = saved.as_array().context("replay party rows")?;
                ensure!(
                    saved
                        .iter()
                        .all(|r| r["userId"] == scope && ids.contains(&r["eventId"])),
                    "owned replay party view"
                );
                rows_mut(target, "userEventDeck")?.retain(|r| !ids.contains(&r["eventId"]));
                rows_mut(target, "userEventDeck")?.extend(saved.iter().cloned());
            }
            if target.get("userEventDataLost").is_some() {
                for war in &self.order {
                    let model = &self.chapters[war];
                    if let Some(current) = model.current(stage, scope)?
                        && model.eligible(tables, scope)?
                    {
                        let rule = &model.rule["isolated_tables"]["userEventDataLost"];
                        let ids = rows(rule, "ids")?;
                        let field = rule["field"].as_str().context("lost battle namespace")?;
                        let round = &current["rounds"][current["round"].to_string()];
                        let saved = round["mechanism_tables"]
                            .get("userEventDataLost")
                            .cloned()
                            .unwrap_or_else(|| json!([]));
                        let saved = saved.as_array().context("replay lost battle rows")?;
                        ensure!(
                            saved
                                .iter()
                                .all(|r| r["userId"] == scope && ids.contains(&r[field])),
                            "owned replay lost battle view"
                        );
                        rows_mut(target, "userEventDataLost")?.retain(|r| !ids.contains(&r[field]));
                        rows_mut(target, "userEventDataLost")?.extend(saved.iter().cloned());
                    }
                }
            }
        }
        Ok(())
    }
}
