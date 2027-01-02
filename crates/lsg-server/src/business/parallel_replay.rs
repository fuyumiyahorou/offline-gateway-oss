//! Parallel rounds preserve canonical quest history and permanent unlocks.
use super::*;
pub(super) mod ledger;
pub(super) mod rewards;
pub(super) mod transaction;
mod view;
const VERSION: &str = "offline-main-story-parallel-replay-v1";
const KEY: &str = "parallel_story_replay";
const PROGRESSION: &str = "offline-parallel-replay-progression-v1";
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64().with_context(|| format!("replay integer {k}"))
}
fn hash(v: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(v)?))
}
fn owner(t: &Value, scope: i64) -> Result<()> {
    ensure!(scope > 0, "positive replay account");
    for name in ["userGame", "tblUserGame"] {
        ensure!(
            rows(t, name)?.len() == 1 && t[name][0]["userId"] == scope,
            "owned replay account"
        );
    }
    Ok(())
}
#[derive(Serialize, Deserialize)]
pub(super) struct Chapter {
    pub rule: Value,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Catalog {
    chapters: BTreeMap<i64, Chapter>,
    quests: BTreeMap<i64, i64>,
    types: Value,
    order: Vec<i64>,
}
impl Catalog {
    pub(super) fn load(bytes: &[u8], pin: &str) -> Result<Self> {
        let manifest: Value = serde_json::from_slice(bytes)?;
        ensure!(
            manifest["format"] == "a23p4a-parallel-replay-runtime-v1"
                && manifest["source_master_sha256"] == pin,
            "parallel runtime source"
        );
        let mut chapters = BTreeMap::new();
        let mut quests = BTreeMap::new();
        let mut order = Vec::new();
        for rule in rows(&manifest, "rules")? {
            let model = Chapter { rule: rule.clone() };
            let war = model.war()?;
            order.push(war);
            ensure!(
                chapters.insert(war, model).is_none(),
                "duplicate replay war"
            );
            for q in rows(rule, "quest_ids")? {
                ensure!(
                    quests
                        .insert(q.as_i64().context("replay quest")?, war)
                        .is_none(),
                    "overlapping replay quests"
                );
            }
        }
        ensure!(
            chapters.len() == 41 && manifest["source_types"].is_object(),
            "all41 replay chapters and servant types"
        );
        Ok(Self {
            chapters,
            quests,
            types: manifest["source_types"].clone(),
            order,
        })
    }
    pub(super) fn quest(&self, alias: i64) -> Result<Option<(&Chapter, i64)>> {
        if !(1_500_000_000..1_800_000_000).contains(&alias) {
            return Ok(None);
        }
        let q = alias - 1_600_000_000;
        let war = self.quests.get(&q).context("unknown replay quest alias")?;
        Ok(Some((self.chapters.get(war).context("replay chapter")?, q)))
    }
    pub(super) fn chapter_ids(&self) -> impl Iterator<Item = i64> + '_ {
        self.chapters.keys().copied()
    }
    pub(super) fn reset_node(&self, alias: i64) -> Option<&Chapter> {
        self.chapters.get(&(alias - 1_700_000_000))
    }
    pub(super) fn active(&self, stage: &Value) -> Result<&Chapter> {
        self.chapters
            .get(&n(&stage["active_parallel_replay"], "war_id")?)
            .context("active replay chapter")
    }
    pub(super) fn types(&self) -> &Value {
        &self.types
    }
    // The client hides the map and the first quest until the round marker
    // exists. Only allocate missing first rounds, never replay a reset.
    pub(super) fn start_missing(
        &self,
        tables: &Value,
        stage: &mut Value,
        scope: i64,
        at: i64,
    ) -> Result<bool> {
        if !rows(tables, "battle")?.is_empty()
            || stage
                .get("active_parallel_replay")
                .is_some_and(|v| !v.is_null() && !v.as_object().is_some_and(Map::is_empty))
        {
            return Ok(false);
        }
        let mut changed = false;
        for war in &self.order {
            let model = &self.chapters[war];
            if model.eligible(tables, scope)? && model.current(stage, scope)?.is_none() {
                *stage = model.reset(tables, stage, scope, 0, at)?.0;
                changed = true;
            }
        }
        Ok(changed)
    }
    pub(super) fn project_quests(
        &self,
        tables: &Value,
        stage: &Value,
        scope: i64,
        at: i64,
        visible: &Value,
    ) -> Result<Value> {
        owner(tables, scope)?;
        ensure!(at > 0, "positive replay projection time");
        let mut result = visible.as_array().context("visible quests")?.clone();
        let mut used = result
            .iter()
            .map(|r| n(r, "questId"))
            .collect::<Result<BTreeSet<_>>>()?;
        ensure!(used.len() == result.len(), "unique visible quests");
        let created = tables["userGame"][0]
            .get("createdAt")
            .and_then(Value::as_i64)
            .unwrap_or(at);
        let mut push = |id: i64, phase: i64, clear: i64, fresh: bool, stamp: i64| -> Result<()> {
            ensure!(used.insert(id), "synthetic replay quest collision");
            result.push(json!({"userId":scope,"questId":id,"questPhase":phase,"clearNum":clear,"challengeNum":phase,"status":0,"isNew":fresh,"isEternalOpen":false,"expireAt":0,"createdAt":created,"updatedAt":stamp,"lastStartedAt":stamp}));
            Ok(())
        };
        for war in &self.order {
            let model = &self.chapters[war];
            let eligible = model.eligible(tables, scope)?;
            let current = model.current(stage, scope)?;
            let anchor = rows(tables, "userQuest")?
                .iter()
                .find(|r| r["questId"] == model.rule["terminal"][0])
                .and_then(|r| r["updatedAt"].as_i64())
                .unwrap_or(created);
            let round = current
                .as_ref()
                .map(|c| &c["rounds"][c["round"].to_string()]);
            let started = round
                .and_then(|r| r["started_at"].as_i64())
                .unwrap_or(created);
            push(
                1_500_000_000 + war,
                i64::from(eligible),
                i64::from(eligible),
                false,
                anchor,
            )?;
            push(
                1_700_000_000 + war,
                i64::from(current.is_some()),
                i64::from(current.is_some()),
                false,
                started,
            )?;
            for (q, last) in model.phases()? {
                let id = q.parse::<i64>()?;
                let boundary = model.rule["phase_sequences"][q][0]
                    .as_i64()
                    .context("replay boundary")?
                    - 1;
                let saved = round.and_then(|r| r["phases"].get(q));
                let cursor = saved.and_then(Value::as_i64).unwrap_or(boundary);
                ensure!(
                    cursor == boundary
                        || rows(&model.rule["phase_sequences"], q)?.contains(&json!(cursor)),
                    "replay projection cursor"
                );
                let completed = round
                    .and_then(|r| r["rewards"].get(format!("{id}/{cursor}")))
                    .and_then(|r| r["at"].as_i64())
                    .unwrap_or(started);
                push(
                    1_600_000_000 + id,
                    cursor,
                    i64::from(saved.is_some() && *last == cursor),
                    saved.is_none(),
                    completed,
                )?;
            }
        }
        Ok(json!(result))
    }
    pub(super) fn project(
        &self,
        payload: &mut Value,
        tables: &Value,
        stage: &Value,
        scope: i64,
        at: i64,
    ) -> Result<()> {
        self.project_auxiliary(payload, tables, stage, scope)?;
        // Canonical SQL quest rows do not change during a parallel victory.
        // Materialize the virtual cursor before A19 computes its row delta.
        if !["replaced", "updated"]
            .iter()
            .any(|z| payload["cache"][*z].get("userQuest").is_some())
        {
            if !payload["cache"]["updated"].is_object() {
                payload["cache"]["updated"] = json!({});
            }
            payload["cache"]["updated"]["userQuest"] = tables["userQuest"].clone();
        }
        for zone in ["replaced", "updated"] {
            let target = &mut payload["cache"][zone];
            if target.get("userQuest").is_some() {
                target["userQuest"] =
                    self.project_quests(tables, stage, scope, at, &target["userQuest"])?;
                // Partial replies can reintroduce legacy SQL rows after native packet construction.
                for row in rows_mut(target, "userQuest")? {
                    if row["isEternalOpen"].is_null() {
                        row["isEternalOpen"] = json!(false);
                    }
                }
            }
            if let Some(ticket) = stage.get("active_parallel_replay").filter(|v| !v.is_null()) {
                for battle in target
                    .get_mut("battle")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    ensure!(
                        battle["questId"] == ticket["quest_id"]
                            && battle["questPhase"] == ticket["phase"],
                        "replay delivery source coordinates"
                    );
                    battle["questId"] = json!(n(ticket, "quest_id")? + 1_600_000_000);
                    if battle["battleInfo"].get("questId").is_some() {
                        battle["battleInfo"]["questId"] = battle["questId"].clone();
                    }
                }
            }
        }
        Ok(())
    }
}
impl Chapter {
    fn isolated_ids(&self, name: &str, rule: &Value) -> Result<Vec<Value>> {
        let mut ids = rows(rule, "ids")?.to_vec();
        // Story formations use eventId zero even in chapters that also have
        // numbered events. Save, project and restore that namespace per round.
        if name == "userEventDeck" && rule["field"] == "eventId" && !ids.contains(&json!(0)) {
            ids.push(json!(0));
        }
        Ok(ids)
    }
    fn war(&self) -> Result<i64> {
        n(&self.rule, "war_id")
    }
    fn pin(&self) -> Result<&str> {
        self.rule["chapter_pin"]
            .as_str()
            .context("replay source pin")
    }
    fn phases(&self) -> Result<&Map<String, Value>> {
        self.rule["phase_counts"]
            .as_object()
            .context("replay phase counts")
    }
    fn journal(&self, stage: &Value, scope: i64) -> Result<Value> {
        let journal = stage
            .get(KEY)
            .cloned()
            .unwrap_or_else(|| json!({"version":VERSION,"account":scope,"chapters":{}}));
        ensure!(
            journal["version"] == VERSION
                && journal["account"].as_i64() == Some(scope)
                && journal["chapters"].is_object(),
            "replay journal owner/version"
        );
        Ok(journal)
    }
    pub(super) fn eligible(&self, t: &Value, scope: i64) -> Result<bool> {
        owner(t, scope)?;
        let found: Vec<_> = rows(t, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == self.rule["terminal"][0])
            .collect();
        Ok(found.len() == 1
            && found[0]["userId"] == scope
            && found[0]["questPhase"] == self.rule["terminal"][1]
            && found[0]["clearNum"].as_i64().is_some_and(|n| n > 0)
            && found[0]["status"] == 0
            && found[0]["expireAt"] == 0)
    }
    pub(super) fn current(&self, stage: &Value, scope: i64) -> Result<Option<Value>> {
        let journal = self.journal(stage, scope)?;
        let Some(chapter) = journal["chapters"].get(self.war()?.to_string()) else {
            return Ok(None);
        };
        let round = n(chapter, "round")?;
        let rounds = chapter["rounds"].as_object().context("replay rounds")?;
        ensure!(
            chapter["source"] == self.pin()?
                && (1..=i32::MAX as i64).contains(&round)
                && rounds.len() as i64 == round,
            "replay source and retained rounds"
        );
        let mut keys = rounds
            .keys()
            .map(|k| k.parse::<i64>().context("integer round key"))
            .collect::<Result<Vec<_>>>()?;
        keys.sort();
        ensure!(
            keys.iter().enumerate().all(|(i, key)| *key == i as i64 + 1),
            "contiguous replay history"
        );
        Ok(Some(chapter.clone()))
    }
    pub(super) fn reset(
        &self,
        t: &Value,
        stage: &Value,
        scope: i64,
        expected: i64,
        at: i64,
    ) -> Result<(Value, Value)> {
        ensure!(
            at > 0
                && expected >= 0
                && self.eligible(t, scope)?
                && rows(t, "battle")?.is_empty()
                && stage
                    .get("active_parallel_replay")
                    .is_none_or(|v| v.is_null() || v.as_object().is_some_and(Map::is_empty)),
            "eligible idle replay reset"
        );
        let previous = self.current(stage, scope)?;
        let current = previous.as_ref().map_or(Ok(0), |p| n(p, "round"))?;
        ensure!(
            current == expected && current < i32::MAX as i64,
            "stale replay round"
        );
        let mut chapter = previous.unwrap_or_else(
            || json!({"source":self.pin().unwrap_or_default(),"round":0,"rounds":{}}),
        );
        chapter["round"] = json!(current + 1);
        chapter["rounds"][(current + 1).to_string()] =
            json!({"started_at":at,"phases":{},"rewards":{}});
        let mut journal = self.journal(stage, scope)?;
        journal["chapters"][self.war()?.to_string()] = chapter;
        let mut after = stage.clone();
        after[KEY] = journal;
        Ok((
            after,
            json!({"version":VERSION,"account":scope,"war_id":self.war()?,"previous_round":current,"replay_round":current+1,"source":self.pin()?}),
        ))
    }
    pub(super) fn admit(
        &self,
        t: &Value,
        stage: &Value,
        scope: i64,
        key: (i64, i64),
        expected: i64,
    ) -> Result<Value> {
        ensure!(
            self.eligible(t, scope)?
                && rows(t, "battle")?.is_empty()
                && stage
                    .get("active_parallel_replay")
                    .is_none_or(|v| v.is_null() || v.as_object().is_some_and(Map::is_empty)),
            "eligible idle replay admission"
        );
        let q = key.0.to_string();
        let sequence = self.rule["phase_sequences"][&q]
            .as_array()
            .context("declared replay phase sequence")?;
        ensure!(
            self.phases()?.contains_key(&q) && sequence.contains(&json!(key.1)),
            "replay phase outside chapter"
        );
        let chapter = self
            .current(stage, scope)?
            .context("start an explicit replay round")?;
        ensure!(
            n(&chapter, "round")? == expected,
            "stale current replay round"
        );
        let current = &chapter["rounds"][expected.to_string()];
        let previous = current["phases"].get(&q);
        let cursor = if let Some(previous) = previous {
            sequence
                .iter()
                .position(|p| p == previous)
                .context("replay cursor outside sequence")?
                + 1
        } else {
            0
        };
        ensure!(
            sequence.get(cursor) == Some(&json!(key.1))
                && current["rewards"]
                    .get(format!("{}/{}", key.0, key.1))
                    .is_none(),
            "replay phase rewarded or out of sequence"
        );
        Ok(
            json!({"version":VERSION,"account":scope,"war_id":self.war()?,"replay_round":expected,"quest_id":key.0,"phase":key.1,"source":self.pin()?,"canonical_quests_sha256":hash(&t["userQuest"])?}),
        )
    }
    pub(super) fn complete(
        &self,
        t: &Value,
        stage: &Value,
        ticket: &Value,
        rewards: &Value,
        at: i64,
    ) -> Result<Value> {
        ensure!(
            ticket["version"] == VERSION
                && ticket["source"] == self.pin()?
                && ticket["war_id"] == self.war()?
                && at > 0
                && rows(t, "battle")?.is_empty()
                && ticket["canonical_quests_sha256"] == hash(&t["userQuest"])?,
            "replay completion source and canonical history"
        );
        let scope = n(ticket, "account")?;
        let mut idle = stage.clone();
        let active = idle
            .as_object_mut()
            .context("replay stage")?
            .remove("active_parallel_replay");
        ensure!(
            active.is_none() || active.as_ref() == Some(ticket),
            "active replay ticket changed"
        );
        let key = (n(ticket, "quest_id")?, n(ticket, "phase")?);
        let round = n(ticket, "replay_round")?;
        ensure!(
            self.admit(t, &idle, scope, key, round)? == *ticket,
            "stale replay completion ticket"
        );
        let mut journal = self.journal(&idle, scope)?;
        let target = &mut journal["chapters"][self.war()?.to_string()]["rounds"][round.to_string()];
        target["phases"][key.0.to_string()] = json!(key.1);
        target["rewards"][format!("{}/{}", key.0, key.1)] =
            json!({"at":at,"rewards_sha256":hash(rewards)?,"ticket_sha256":hash(ticket)?});
        idle[KEY] = journal;
        Ok(idle)
    }
    pub(super) fn source_view(
        &self,
        t: &Value,
        stage: &Value,
        scope: i64,
        at: i64,
    ) -> Result<Value> {
        self.project_round(t, stage, scope, at, true)
    }

    fn project_round(
        &self,
        t: &Value,
        stage: &Value,
        scope: i64,
        at: i64,
        full_view: bool,
    ) -> Result<Value> {
        owner(t, scope)?;
        let chapter = self
            .current(stage, scope)?
            .context("start replay before source admission")?;
        let current = &chapter["rounds"][n(&chapter, "round")?.to_string()];
        let routes = current.get("routes").cloned().unwrap_or_else(|| json!([]));
        let mut route_ids = BTreeSet::new();
        for r in routes.as_array().context("replay route rows")? {
            ensure!(
                r.as_object().is_some_and(|m| m.len() == 3)
                    && r["userId"] == scope
                    && self.phases()?.contains_key(&n(r, "questId")?.to_string())
                    && n(r, "routeId")? > 0
                    && route_ids.insert((n(r, "questId")?, n(r, "routeId")?)),
                "owned unique replay routes"
            );
        }
        let isolated = self.rule["isolated_tables"]
            .as_object()
            .context("replay isolated tables")?;
        // Route validation uses the same checks but never consumes the
        // inventory, support profiles or the active battle payload.
        let mut after = if full_view {
            t.clone()
        } else {
            let mut view = Map::new();
            for name in ["userQuest", "userQuestRoute"]
                .into_iter()
                .chain(isolated.keys().map(String::as_str))
            {
                if let Some(value) = t.get(name) {
                    view.insert(name.to_owned(), value.clone());
                }
            }
            Value::Object(view)
        };
        if after.get("userQuestRoute").is_some() {
            rows_mut(&mut after, "userQuestRoute")?.retain(|r| {
                !self.rule["phase_counts"].as_object().is_some_and(|m| {
                    r["questId"]
                        .as_i64()
                        .is_some_and(|q| m.contains_key(&q.to_string()))
                })
            });
            rows_mut(&mut after, "userQuestRoute")?
                .extend(routes.as_array().context("round routes")?.iter().cloned());
        }
        for (name, rule) in isolated {
            if after.get(name).is_none() {
                continue;
            }
            let field = rule["field"].as_str().context("isolation field")?;
            let ids = self.isolated_ids(name, rule)?;
            let saved = current["mechanism_tables"]
                .get(name)
                .cloned()
                .unwrap_or_else(|| json!([]));
            let saved = saved.as_array().context("isolated mechanism rows")?;
            ensure!(
                saved
                    .iter()
                    .all(|r| r["userId"] == scope && ids.contains(&r[field])),
                "owned isolated replay rows"
            );
            rows_mut(&mut after, name)?.retain(|r| !ids.contains(&r[field]));
            rows_mut(&mut after, name)?.extend(saved.iter().cloned());
        }
        let mut existing = BTreeMap::new();
        for row in rows(t, "userQuest")? {
            ensure!(
                existing.insert(n(row, "questId")?, row).is_none(),
                "unique canonical history"
            );
        }
        rows_mut(&mut after, "userQuest")?.retain(|r| {
            !self.rule["phase_counts"].as_object().is_some_and(|m| {
                r["questId"]
                    .as_i64()
                    .is_some_and(|q| m.contains_key(&q.to_string()))
            })
        });
        for (q, last) in self.phases()? {
            let id = q.parse::<i64>()?;
            let first = self.rule["phase_sequences"][q][0]
                .as_i64()
                .context("first source phase")?;
            let cursor = current["phases"]
                .get(q)
                .cloned()
                .unwrap_or_else(|| json!(first - 1));
            let mut row = existing
                .get(&id)
                .copied()
                .cloned()
                .unwrap_or_else(|| json!({"userId":scope,"questId":id,"createdAt":at}));
            row.as_object_mut().context("virtual quest row")?.extend(json!({"questPhase":cursor,"clearNum":i64::from(cursor==*last),"challengeNum":0,"status":0,"isNew":cursor.as_i64().is_some_and(|p|p<first),"expireAt":0,"updatedAt":at,"lastStartedAt":at}).as_object().context("virtual source fields")?.clone());
            rows_mut(&mut after, "userQuest")?.push(row);
        }
        Ok(after)
    }
}

pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut rules = BTreeMap::new();
    let mut cases = 0;
    let mut rejected = 0;
    let mut reward_master = Value::Null;
    let mut complete = false;
    let mut catalog = None;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let row: Value = serde_json::from_str(&line?)?;
        ensure!(!complete, "trailing replay vectors after footer");
        if row["kind"] == "footer" {
            ensure!(
                row["complete"] == true && row["cases"] == cases && row["rejected"] == rejected,
                "complete replay vector counts"
            );
            complete = true;
            continue;
        }
        if row["kind"] == "header" {
            ensure!(
                rules.is_empty()
                    && row["master_sha256"] == digest(&std::fs::read(&config.assets.master)?),
                "replay source header"
            );
            for rule in rows(&row, "rules")? {
                let war = n(rule, "war_id")?;
                ensure!(
                    rules.insert(war, Chapter { rule: rule.clone() }).is_none(),
                    "unique replay chapter"
                );
            }
            reward_master = row["reward_master"].clone();
            let types: Map<String, Value> = rows(&reward_master, "mstSvt")?
                .iter()
                .map(|r| Ok((n(r, "id")?.to_string(), r["type"].clone())))
                .collect::<Result<_>>()?;
            catalog = Some(Catalog::load(
                &serde_json::to_vec(
                    &json!({"format":"a23p4a-parallel-replay-runtime-v1","source_master_sha256":row["master_sha256"],"rules":row["rules"],"source_types":types}),
                )?,
                row["master_sha256"].as_str().context("source pin")?,
            )?);
            continue;
        }
        let model = rules.get(&n(&row, "war_id")?).context("replay chapter")?;
        let scope = n(&row, "scope")?;
        let result = match row["kind"].as_str().context("replay operation")? {
            "reset" => model
                .reset(
                    &row["tables"],
                    &row["stage"],
                    scope,
                    n(&row, "expected_round")?,
                    n(&row, "at")?,
                )
                .map(|(stage, proof)| json!({"stage":stage,"proof":proof})),
            "admit" => model.admit(
                &row["tables"],
                &row["stage"],
                scope,
                (
                    row["key"][0].as_i64().context("replay quest")?,
                    row["key"][1].as_i64().context("replay phase")?,
                ),
                n(&row, "expected_round")?,
            ),
            "complete" => model.complete(
                &row["tables"],
                &row["stage"],
                &row["ticket"],
                &row["rewards"],
                n(&row, "at")?,
            ),
            "view" => model.source_view(&row["tables"], &row["stage"], scope, n(&row, "at")?),
            "projection"=>catalog.as_ref().context("replay catalog")?.project_quests(&row["tables"],&row["stage"],scope,n(&row,"at")?,&row["tables"]["userQuest"]),
            "save_routes" => model.save_routes(&row["tables"], &row["stage"], scope),
            "restore" => ledger::restore(
                &row["source_types"],
                &row["before"],
                &row["tables"],
                scope,
                row["progression"].as_bool().unwrap_or(false),
            ),
            "gifts" => rewards::gifts(&reward_master, rows(&row, "gifts")?, row["tickets"] == true)
                .map(|(gifts, proof)| json!({"gifts":gifts,"proof":proof})),
            "drop" => rewards::drop_allowed(
                &reward_master,
                row["drop_kind"].as_str().context("replay drop kind")?,
                n(&row, "id")?,
                false,
            )
            .map(Value::Bool),
            "reward_policy" => battle_role_drops::Policy::read_frozen(
                row["policy"].as_str().context("source drop policy")?,
            )?
            .replay(&reward_master)
            .map(|p| json!(p.source())),
            "transaction" => model.run(transaction::Request{types:&row["source_types"],tables:&row["tables"],counters:&serde_json::from_value(row["counters"].clone())?,stage:&row["stage"],scope,key:(row["key"][0].as_i64().context("transaction quest")?,row["key"][1].as_i64().context("transaction phase")?),at:n(&row,"at")?,outcome:row["outcome"].as_str().context("replay outcome")?,progression:row["progression"]==true},|mut t,c,s|{
                for (key,value) in row["callback_changes"].as_object().context("source callback changes")?{t[key]=value.clone();}
                Ok((t,c,s,row["callback_success"].clone(),row["callback_detail"].clone()))
            }).map(|(tables,counters,stage,success,detail)|json!({"tables":tables,"counters":counters,"stage":stage,"success":success,"detail":detail})),
            _ => bail!("unknown replay vector operation"),
        };
        if row["rejected"] == true {
            ensure!(result.is_err(), "golden-rejected replay accepted");
            rejected += 1;
        } else {
            let actual = result?;
            ensure!(
                actual == row["expected"],
                "replay kernel differs: {}",
                first_difference(&actual, &row["expected"], "$").unwrap_or_default()
            );
        }
        cases += 1;
    }
    ensure!(
        complete && rules.len() == 41 && cases > 41 && rejected > 0,
        "all 41 replay chapters and negative boundaries required"
    );
    Ok(
        json!({"passed":true,"chapters":rules.len(),"cases":cases,"rejected":rejected,"HTTP_proven":false,"battle_lifecycle_proven":false,"progression_rule":PROGRESSION}),
    )
}

#[cfg(test)]
mod first_round_tests {
    use super::*;

    #[test]
    fn story_decks_are_round_local_with_or_without_numbered_events() -> Result<()> {
        let chapter = Chapter { rule: json!({}) };
        for ids in [json!([]), json!([7]), json!([7, 0])] {
            let rule = json!({"field":"eventId","ids":ids});
            let isolated = chapter.isolated_ids("userEventDeck", &rule)?;
            assert_eq!(isolated.iter().filter(|v| **v == 0).count(), 1);
            assert_eq!(isolated.contains(&json!(7)), ids != json!([]));
            assert_eq!(json!(chapter.isolated_ids("userEvent", &rule)?), ids);
        }
        Ok(())
    }

    #[test]
    fn first_round_is_owned_idle_and_non_destructive() -> Result<()> {
        let rule = json!({"war_id":7,"terminal":[42,2],"chapter_pin":"test",
            "phase_counts":{"42":2},"phase_sequences":{"42":[1,2]}});
        let catalog = Catalog {
            chapters: BTreeMap::from([(7, Chapter { rule })]),
            quests: BTreeMap::from([(42, 7)]),
            types: json!({}),
            order: vec![7],
        };
        let mut tables = json!({"userGame":[{"userId":9}],"tblUserGame":[{"userId":9}],
            "battle":[], "userQuest":[{"userId":9,"questId":42,"questPhase":2,"clearNum":0,"status":0,"expireAt":0}]});
        let mut stage = json!({"completed":true});
        assert!(!catalog.start_missing(&tables, &mut stage, 9, 1)?);
        tables["userQuest"][0]["clearNum"] = json!(1);
        tables["battle"] = json!([{}]);
        assert!(!catalog.start_missing(&tables, &mut stage, 9, 1)?);
        tables["battle"] = json!([]);
        assert!(catalog.start_missing(&tables, &mut stage, 8, 1).is_err());
        assert!(stage.get(KEY).is_none());
        assert!(catalog.start_missing(&tables, &mut stage, 9, 2)?);
        let view = catalog.project_quests(&tables, &stage, 9, 2, &tables["userQuest"])?;
        assert_eq!(view[2]["questId"], 1_700_000_007);
        assert_eq!(view[2]["clearNum"], 1);
        assert_eq!(view[3]["clearNum"], 0);
        let chapter = &catalog.chapters[&7];
        chapter.admit(&tables, &stage, 9, (42, 1), 1)?;
        stage[KEY]["chapters"]["7"]["rounds"]["1"]["phases"]["42"] = json!(1);
        let saved = stage.clone();
        assert!(!catalog.start_missing(&tables, &mut stage, 9, 3)?);
        assert_eq!(stage, saved);
        let reset = chapter.reset(&tables, &stage, 9, 1, 4)?.0;
        assert_eq!(reset[KEY]["chapters"]["7"]["round"], 2);
        assert_eq!(
            reset[KEY]["chapters"]["7"]["rounds"]["1"]["phases"]["42"],
            1
        );
        Ok(())
    }
}
