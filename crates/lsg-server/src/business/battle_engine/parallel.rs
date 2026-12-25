use super::*;
use parallel_replay::transaction::Request;
pub fn verify(
    config: &Config,
    path: &std::path::Path,
    oracle: Option<&std::path::Path>,
) -> Result<Value> {
    use std::io::BufRead;
    let activity = load_activity(path, oracle)?;
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let mut engine = Engine::load(
        &config
            .validation
            .evidence
            .join("battle-runtime.private.json"),
        &master,
        &pin,
        false,
    )?;
    let mut cases = 0;
    let mut wins = 0;
    let mut rejected = 0;
    let mut complete = false;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let line = line?;
        let row: Value = serde_json::from_str(&line)?;
        ensure!(!complete, "trailing replay battle vectors");
        if row["kind"] == "header" {
            ensure!(row["master_sha256"] == pin, "replay battle source pin");
            continue;
        }
        if row["kind"] == "footer" {
            ensure!(
                row["complete"] == true
                    && row["cases"] == cases
                    && row["wins"] == wins
                    && row["rejected"] == rejected,
                "complete replay battle batch"
            );
            complete = true;
            continue;
        }
        engine.boosted = row["profile"] == "offline_boosted";
        let mut tables = row["before"].clone();
        let before = tables.clone();
        let mut counters = serde_json::from_value(row["counters"].clone())?;
        let mut stage = row["stage"].clone();
        let at = row["at"].as_i64().context("replay time")?;
        let seed = row["seed"].as_i64().context("replay seed")?;
        let request = Setup {
            fields: row["fields"].as_object().context("replay setup fields")?,
            at,
            seed,
            selection: None,
        };
        let result =
            engine.setup_parallel(&master, &mut tables, &mut counters, &mut stage, request);
        cases += 1;
        if row["rejected"] == true {
            ensure!(
                result.is_err() && tables == before,
                "golden-rejected replay setup accepted or changed canonical tables"
            );
            rejected += 1;
            continue;
        }
        let meta = result.context("golden replay setup")?;
        let compare = |actual: &Value, expected: &Value, label: &str| -> Result<()> {
            if actual != expected {
                std::fs::write(
                    config
                        .validation
                        .evidence
                        .join("parallel-battle-difference.private.json"),
                    serde_json::to_vec(
                        &json!({"label":label,"quest":row["quest"],"profile":row["profile"],"actual":actual,"expected":expected}),
                    )?,
                )?;
                bail!(
                    "parallel {label}: {}",
                    first_difference(actual, expected, "$").unwrap_or_default()
                );
            }
            Ok(())
        };
        compare(&tables, &row["expected_setup"], "setup tables")?;
        compare(
            &json!(counters),
            &row["expected_setup_counters"],
            "setup counters",
        )?;
        ensure!(
            tables["userQuest"] == before["userQuest"],
            "replay setup changed canonical history"
        );
        let id = tables["battle"][0]["id"]
            .as_i64()
            .context("replay battle ID")?;
        let receipt: Value = serde_json::from_str(
            meta.get(&format!("a23:battle:{id}:rewards"))
                .context("replay rewards receipt")?,
        )?;
        compare(
            &receipt["frozen"],
            &row["expected_frozen"],
            "frozen rewards",
        )?;
        let success = engine.finish_parallel(
            &master,
            &mut tables,
            &mut counters,
            &mut stage,
            Settlement {
                report: &row["report"],
                receipt: &receipt,
                at: at + 10,
            },
        )?;
        compare(&tables, &row["expected_win"], "winning tables")?;
        let mut legacy = counters.clone();
        check_activity(
            activity.as_ref(),
            &line,
            &row["expected_win_counters"],
            &mut legacy,
        )?;
        compare(
            &json!(legacy),
            &row["expected_win_counters"],
            "winning counters",
        )?;
        compare(&success, &row["expected_success"], "native success")?;
        ensure!(
            tables["userQuest"] == before["userQuest"]
                && stage.get("active_parallel_replay").is_none()
                && stage.get("active_parallel_progression_rule").is_none(),
            "replay completion canonical history/ticket"
        );
        let war = row["war_id"].to_string();
        let actual = &stage["parallel_story_replay"]["chapters"][&war]["rounds"]["1"];
        let expected = &row["expected_journal"]["chapters"][&war]["rounds"]["1"];
        compare(&actual["phases"], &expected["phases"], "round cursors")?;
        ensure!(
            actual["rewards"]
                .as_object()
                .context("replay receipts")?
                .keys()
                .collect::<BTreeSet<_>>()
                == expected["rewards"]
                    .as_object()
                    .context("source replay receipts")?
                    .keys()
                    .collect(),
            "replay reward receipt keys"
        );
        let finished = tables.clone();
        let finished_counts = counters.clone();
        let finished_stage = stage.clone();
        ensure!(
            engine
                .setup_parallel(
                    &master,
                    &mut tables,
                    &mut counters,
                    &mut stage,
                    Setup {
                        fields: row["fields"].as_object().context("replay fields")?,
                        at: at + 20,
                        seed,
                        selection: None
                    }
                )
                .is_err()
                && tables == finished
                && counters == finished_counts
                && stage == finished_stage,
            "replay duplicate reward admission must be atomic refusal"
        );
        wins += 1;
    }
    ensure!(
        complete && wins > 0,
        "complete positive replay battle chains required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"wins":wins,"rejected":rejected,"canonical_histories_preserved":true,"double_reward_rejected":true,"source_master_sha256":pin,"HTTP_proven":false,"scope_limited":true,"single_decoded_master":true}),
    )
}
impl Engine {
    pub(in crate::business) fn preflight_parallel(
        &self,
        story: &story_engine::Engine,
        master: &Value,
        tables: &Value,
        stage: &Value,
        key: (i64, i64),
        at: i64,
    ) -> Result<()> {
        let catalog = self.parallel().context("configure replay runtime")?;
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("replay scope")?;
        if let Some(model) = catalog.reset_node(key.0) {
            let current = model.current(stage, scope)?;
            model.reset(
                tables,
                stage,
                scope,
                current
                    .as_ref()
                    .and_then(|r| r["round"].as_i64())
                    .unwrap_or(0),
                at,
            )?;
            ensure!(key.1 == 1, "reset phase");
            return Ok(());
        }
        let (model, q) = catalog
            .quest(key.0)?
            .context("replay narrative coordinate")?;
        let current = model
            .current(stage, scope)?
            .context("initialized replay round")?;
        model.admit(
            tables,
            stage,
            scope,
            (q, key.1),
            current["round"].as_i64().context("round")?,
        )?;
        let view = model.source_view(tables, stage, scope, at)?;
        story.admit_source(master, &view, stage, (q, key.1), at, Some(model))?;
        Ok(())
    }
    pub(in crate::business) fn save_parallel_party(
        &self,
        master: &Value,
        tables: &Value,
        fields: &Fields,
        stage: &mut Value,
        at: i64,
    ) -> Result<Value> {
        let catalog = self.parallel().context("configure replay runtime")?;
        let (model, q) = catalog
            .quest(number(fields, "questId")?)?
            .context("replay party coordinate")?;
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("replay party scope")?;
        let current = model
            .current(stage, scope)?
            .context("initialized replay party round")?;
        let round = current["round"].as_i64().context("replay party round")?;
        model.admit(tables, stage, scope, (q, number(fields, "phase")?), round)?;
        let mut source = fields.clone();
        source.insert("questId".into(), json!(q));
        let mut view = model.source_view(tables, stage, scope, at)?;
        let success = self.save_chapter_party(master, &mut view, &source, stage, at)?;
        let restored =
            parallel_replay::ledger::restore(catalog.types(), tables, &view, scope, false)?;
        ensure!(
            &restored["tables"] == tables,
            "replay party altered canonical resources"
        );
        let mut saved = model.save_routes(&view, stage, scope)?;
        saved["parallel_replay_party_view"] =
            json!({"war_id":model.rule["war_id"],"replay_round":round});
        *stage = saved;
        Ok(success)
    }
    pub(in crate::business) fn route_parallel(
        &self,
        master: &Value,
        tables: &Value,
        fields: &Fields,
        stage: &mut Value,
        at: i64,
    ) -> Result<()> {
        let catalog = self.parallel().context("configure replay runtime")?;
        let (model, q) = catalog
            .quest(number(fields, "questId")?)?
            .context("replay route coordinate")?;
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("replay scope")?;
        ensure!(
            model.eligible(tables, scope)?
                && rows(tables, "battle")?.is_empty()
                && stage
                    .get("active_parallel_replay")
                    .is_none_or(Value::is_null),
            "eligible idle replay route save"
        );
        let mut view = model.source_view(tables, stage, scope, at)?;
        let mut source = fields.clone();
        source.insert("questId".into(), json!(q));
        story_routes::http(master, &mut view, &source, stage)?;
        parallel_replay::ledger::restore(catalog.types(), tables, &view, scope, false)?;
        *stage = model.save_routes(&view, stage, scope)?;
        Ok(())
    }
    pub(in crate::business) fn scenario_parallel(
        &self,
        story: &story_engine::Engine,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        stage: &mut Value,
        request: story_engine::Completion<'_>,
    ) -> Result<(Value, Value)> {
        let catalog = self.parallel().context("configure replay runtime")?;
        let (model, q) = catalog
            .quest(request.key.0)?
            .context("source replay scenario")?;
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("replay scope")?;
        let (after, counts, nxt, success, detail) = model.run(
            Request {
                types: catalog.types(),
                tables,
                counters,
                stage,
                scope,
                key: (q, request.key.1),
                at: request.at,
                outcome: "won",
                progression: true,
            },
            |t, c, s| {
                let (a, n, success, detail) = story.complete_source(
                    master,
                    &t,
                    &c,
                    &s,
                    story_engine::Completion {
                        key: (q, request.key.1),
                        ..request
                    },
                    Some(model),
                )?;
                Ok((a, n, s, success, detail))
            },
        )?;
        *tables = after;
        *counters = counts;
        *stage = nxt;
        Ok((success, detail))
    }
    pub(in crate::business) fn parallel(&self) -> Option<&parallel_replay::Catalog> {
        self.runtime.parallel()
    }
    pub(in crate::business) fn setup_parallel(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        stage: &mut Value,
        request: Setup<'_>,
    ) -> Result<BTreeMap<String, String>> {
        let catalog = self
            .parallel()
            .context("configure parallel replay runtime")?;
        let (model, q) = catalog
            .quest(number(request.fields, "questId")?)?
            .context("synthetic replay battle required")?;
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("replay scope")?;
        let mut fields = request.fields.clone();
        fields.insert("questId".into(), json!(q));
        let mut meta = None;
        let (after, counts, nxt, _, _) = model.run(
            Request {
                types: catalog.types(),
                tables,
                counters,
                stage,
                scope,
                key: (q, number(&fields, "questPhase")?),
                at: request.at,
                outcome: "active",
                progression: true,
            },
            |mut t, mut c, mut s| {
                let setup = Setup {
                    fields: &fields,
                    ..request
                };
                meta = Some(if Self::teaching_key(q, number(&fields, "questPhase")?) {
                    self.setup_teaching(master, &mut t, &mut c, &mut s, setup)?
                } else {
                    self.setup_source(master, &mut t, &mut c, setup, Some(model), None)?
                });
                Ok((t, c, s, json!({}), json!({"engine":"rust-source-battle"})))
            },
        )?;
        *tables = after;
        *counters = counts;
        *stage = nxt;
        meta.context("replay source setup metadata")
    }
    pub(in crate::business) fn finish_parallel(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        stage: &mut Value,
        request: Settlement<'_>,
    ) -> Result<Value> {
        let catalog = self.parallel().context("configure replay runtime")?;
        let model = catalog.active(stage)?;
        let ticket = &stage["active_parallel_replay"];
        let scope = ticket["account"].as_i64().context("replay scope")?;
        let key = (
            ticket["quest_id"].as_i64().context("replay quest")?,
            ticket["phase"].as_i64().context("replay phase")?,
        );
        let won = request.report["battleResult"] == 1;
        let battle = tables["battle"][0].clone();
        ensure!(
            !won || request.receipt["parallel_replay_rewards"] == true,
            "replay reward filter receipt required"
        );
        let (after, counts, nxt, mut success, _) = model.run(
            Request {
                types: catalog.types(),
                tables,
                counters,
                stage,
                scope,
                key,
                at: request.at,
                outcome: if won { "won" } else { "retired" },
                progression: true,
            },
            |mut t, mut c, mut s| {
                let success = if won && Self::teaching_key(key.0, key.1) {
                    self.win_teaching(master, &mut t, &mut c, &mut s, request)?
                } else if won {
                    self.win(master, &mut t, &mut c, request)?
                } else {
                    self.retire(master, &mut t, request)?
                };
                Ok((t, c, s, success, json!({"engine":"rust-source-battle"})))
            },
        )?;
        battle_snapshot::project(&mut success, &after, &battle)?;
        *tables = after;
        *counters = counts;
        *stage = nxt;
        Ok(success)
    }
    pub(in crate::business) fn reset_parallel(
        &self,
        tables: &Value,
        stage: &mut Value,
        q: i64,
        p: i64,
        choices: &Value,
        at: i64,
    ) -> Result<Value> {
        let model = self
            .parallel()
            .context("configure replay runtime")?
            .reset_node(q)
            .context("replay reset node")?;
        ensure!(
            p == 1 && choices.as_array().is_some_and(Vec::is_empty),
            "exact replay reset node required"
        );
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("replay scope")?;
        let current = model.current(stage, scope)?;
        let expected = current
            .as_ref()
            .and_then(|v| v["round"].as_i64())
            .unwrap_or(0);
        let (after, _) = model.reset(tables, stage, scope, expected, at)?;
        *stage = after;
        stage
            .as_object_mut()
            .context("replay stage")?
            .remove("parallel_replay_party_view");
        let mut success = Value::Object(
            self.runtime
                .result_success()
                .as_object()
                .context("result prototype")?
                .iter()
                .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
                .collect(),
        );
        success["battleId"] = json!(0);
        success["battleResult"] = json!(1);
        for (out, name) in [
            ("oldUserGame", "userGame"),
            ("oldUserQuest", "userQuest"),
            ("oldUserSvt", "userSvt"),
            ("oldUserSvtCollection", "userSvtCollection"),
        ] {
            success[out] = tables[name].clone();
        }
        success["rewardInfos"] = json!([]);
        Ok(success)
    }
}
