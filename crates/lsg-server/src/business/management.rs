use super::*;
pub(super) fn quest_index(master: &Value) -> BTreeMap<i64, (i64, i64)> {
    let spots: BTreeMap<_, _> = master["mstSpot"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r["id"].as_i64()?, r["warId"].as_i64()?)))
        .collect();
    master["mstQuest"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some((
                r["id"].as_i64()?,
                (*spots.get(&r["spotId"].as_i64()?)?, r["type"].as_i64()?),
            ))
        })
        .collect()
}
fn fighting(s: &Slot) -> bool {
    s.tables["battle"].as_array().is_some_and(|a| !a.is_empty())
}
impl Gateway {
    pub fn panel(&self, reveal: bool) -> Result<Value> {
        let boosted = self.config.business.economy == "offline_boosted";
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;
        let mut slots = vec![];
        let kinds = self
            .battle_engine
            .as_ref()
            .map(|e| e.panel_kinds())
            .unwrap_or_default();
        for (i, s) in self.slots.iter().enumerate() {
            let g = &s.tables["userGame"][0];
            let code = g["friendCode"].as_str().unwrap_or_default();
            let pity = s.counters.get("global_pickup_pity").copied().unwrap_or(0);
            let mut chapters = BTreeMap::<i64, usize>::new();
            let mut last = 0;
            let mut categories = [0usize; 4];
            let stage = tutorial_completion::stage(&s.hot)?;
            let parallel = stage["active_parallel_replay"]["war_id"].as_i64();
            for q in s.tables["userQuest"].as_array().into_iter().flatten() {
                last = last.max(q["updatedAt"].as_i64().unwrap_or(0));
                if q["clearNum"].as_i64().unwrap_or(0) > 0 {
                    let id = q["questId"].as_i64().unwrap_or(0);
                    let (war, ty) = self.panel_quests.get(&id).copied().unwrap_or_default();
                    *chapters.entry(war).or_default() += 1;
                    let class = match kinds.get(&id).copied() {
                        Some("main-interlude") => 0,
                        Some("servant") => 1,
                        _ if ty == 2 => 2,
                        _ => 3,
                    };
                    categories[class] += 1;
                }
            }
            let pools = self.summon_catalog.as_ref().and_then(|c| {
                let mut counts = s.counters.clone();
                let mut active = c.active(&self.master, &s.tables, &mut counts, now).ok()?;
                for id in c.weekly(s.identity.user_id as i64, now, &mut counts).ok()? {
                    if !active.contains(&id) {
                        active.push(id);
                    }
                }
                Some(active).map(|ids| {
                    ids.into_iter()
                        .map(|id| {
                            json!([
                                id,
                                c.pool_target_names
                                    .get(&id.to_string())
                                    .map(String::as_str)
                                    .or_else(|| {
                                        let target = c
                                            .pools
                                            .iter()
                                            .find(|p| p.gacha_id == id)?
                                            .pickup_target_svt_id;
                                        self.master["mstSvt"]
                                            .as_array()?
                                            .iter()
                                            .find(|s| s["id"].as_i64() == Some(target))?["name"]
                                            .as_str()
                                    }),
                                c.pools
                                    .iter()
                                    .find(|p| p.gacha_id == id)
                                    .map(|p| p.pickup_target_svt_id)
                            ])
                        })
                        .collect::<Vec<_>>()
                })
            });
            slots.push(json!({"categories":categories,"parallel":parallel,"ap_interval":ap::interval(&self.master).ok(),"revision": revision(&s.hot)?.to_string(),"battle_id":s.tables["battle"][0]["id"].as_i64().map(|n|n.to_string()),"quest":s.tables["battle"][0]["questId"],"phase":s.tables["battle"][0]["questPhase"],"prepared":s.tables["userContinue"].as_array().is_some_and(|a|!a.is_empty()),"id":i,"slot":s.name,"active":self.active_slot==Some(i),"name":g["name"],"level":g["lv"],"qp":g["qp"],"stone":g["stone"],"friend":if reveal{code.to_string()}else{format!("******{}",code.get(6..).unwrap_or(""))},"battle":fighting(s),"cleared":chapters.values().sum::<usize>(),"groups":chapters,"updated":last,"pity":boosted.then_some(pity),"week":periodic::week_start(now),"pools":pools}));
        }
        Ok(json!(slots))
    }
    pub fn panel_operation(&mut self, id: usize, action: &str, v: &Value) -> Result<()> {
        let slot = self.slots.get(id).context("slot")?;
        let rev = revision(&slot.hot)?;
        ensure!(
            v["revision"].as_str().and_then(|x| x.parse::<i64>().ok()) == Some(rev)
                && v["slot"] == slot.name,
            "slot changed, refresh"
        );
        if matches!(action, "history_activate" | "history_reset") {
            ensure!(!fighting(slot), "finish battle before changing history");
            let data = self
                .pack
                .as_ref()
                .and_then(|p| p.history.as_ref())
                .context("history disabled")?;
            let family = data
                .as_array()
                .context("history")?
                .iter()
                .find(|f| f["id"] == v["family"])
                .context("unknown family")?;
            return historical::manage(&mut self.slots[id], family, rev, action);
        }
        let mut form = BTreeMap::from([
            ("userId".into(), slot.identity.user_id.to_string()),
            ("authKey".into(), slot.identity.auth_key.clone()),
            ("idempotencyKey".into(), format!("panel-{action}-{rev}")),
        ]);
        let g = &slot.tables["userGame"][0];
        let mut retirement = None;
        let path = match action {
            "transfer" if !fighting(slot) => {
                let pass = v["value"].as_str().context("password")?;
                validate_password(pass)?;
                form.insert("continuePass".into(), pass.into());
                "/continue/prepare"
            }
            "rename" if !fighting(slot) => {
                form.insert("name".into(), v["value"].as_str().context("name")?.into());
                form.insert(
                    "genderType".into(),
                    g["genderType"].as_i64().context("gender")?.to_string(),
                );
                form.insert(
                    "message".into(),
                    g["message"].as_str().context("message")?.into(),
                );
                "/profile/editName"
            }
            "resume" | "retire" if fighting(slot) => {
                let b = &slot.tables["battle"][0];
                let bid = b["id"].as_i64().context("battle id")?;
                ensure!(
                    bid > 0
                        && v["battle_id"].as_str().and_then(|x| x.parse::<i64>().ok()) == Some(bid)
                        && b["userId"] == g["userId"],
                    "battle changed"
                );
                if action == "resume" {
                    form.insert("battleId".into(), bid.to_string());
                    for k in ["questId", "questPhase"] {
                        form.insert(k.into(), b[k].as_i64().context("coordinates")?.to_string());
                    }
                    "/battle/resume"
                } else {
                    retirement = Some(bid);
                    form.insert("result".into(), format!("retire-{bid}"));
                    "/battle/result"
                }
            }
            _ => bail!("incompatible slot state"),
        };
        form.insert(
            "authCode".into(),
            auth::auth_code(&form, &slot.identity.secret_key)?,
        );
        self.dispatch(path, &auth::encode_form(&form), retirement)?;
        self.pending_delivery = None;
        Ok(())
    }
    pub fn panel_change(&mut self, action: &str, id: usize) -> Result<()> {
        ensure!(!self.slots.iter().any(fighting), "unfinished battle");
        match action {
            "switch" => {
                ensure!(id < self.slots.len(), "unknown slot");
                self.active_slot = Some(id);
            }
            "create" => {
                self.create_slot(
                    SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64,
                    &random_key()?,
                )?;
            }
            _ => bail!("unsupported command"),
        }
        Ok(())
    }
    pub fn panel_bookmark(&self, id: usize) -> Result<Value> {
        let slot = self.slots.get(id).context("slot")?;
        let hot = std::path::Path::new(slot.hot.path().context("database")?);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let dest = self
            .config
            .runtime
            .bookmarks
            .join(format!("slot-{id}-{stamp}.sqlite"));
        let saved = lsg_store::bookmark(hot, &dest)?;
        Ok(json!({"seconds":saved.seconds,"bytes":saved.bytes,"sha256":saved.sha256}))
    }

    pub fn panel_snapshot(&self, id: usize) -> Result<(String, [Connection; 2])> {
        let s = self.slots.get(id).context("slot")?;
        let open = |db: &Connection| -> Result<Connection> {
            let c = lsg_store::readonly(std::path::Path::new(db.path().context("database")?))?;
            c.execute_batch("BEGIN; SELECT count(*) FROM sqlite_schema;")?;
            Ok(c)
        };
        Ok((s.name.clone(), [open(&s.hot)?, open(&s.cold)?]))
    }
}

/// Build the candidate against the immutable master outside the shared gateway lock.
/// Keep the last known good projection until all field/placeholder checks succeed.
pub fn reload_projection(gateway: &Mutex<Gateway>, validate: bool) -> Result<Value> {
    let (source, pin, lang, pack, cache) = {
        let g = gateway.lock().map_err(|_| anyhow::anyhow!("gateway"))?;
        (
            g.master.clone(),
            g.master_sha256.clone(),
            g.config.language.clone(),
            g.pack.clone(),
            g.config.runtime.cache.clone(),
        )
    };
    if !validate
        && let Some(p) = &pack
        && (lang.profile != "zh_CN"
            || p.identity["overrides_sha256"] == digest(&std::fs::read(&lang.glossary)?))
    {
        return Ok(p.identity.clone());
    }
    if lang.profile == "zh_CN" {
        ensure!(lang.glossary.is_file(), "missing glossary");
    }
    let next = if let Some(p) = &pack {
        p.dictionary(&lang.glossary)?
    } else {
        lsg_assets_master::Projection::load(&lang.profile, &pin, &lang.patch, &lang.glossary)?
    };
    let mut status = next.identity.clone();
    if let Some(mut pack) = pack {
        let count = pack.reproject(&next, &cache)?;
        status["applied_fields"] = json!(count);
        let mut g = gateway.lock().map_err(|_| anyhow::anyhow!("gateway"))?;
        g.pack = Some(pack);
        g.managed_projection = Some(Arc::new(lsg_assets_master::Projection::identity_only(
            next.identity,
        )));
        g.master_wire = None;
        return Ok(status);
    }
    if validate && lang.profile == "zh_CN" {
        let subset = Value::Object(
            next.affected_tables()
                .into_iter()
                .filter_map(|k| source.get(&k).map(|v| (k, v.clone())))
                .collect(),
        );
        let (_, applied) = next.project(&source, &subset)?;
        status["applied_fields"] = json!(applied);
    }
    let mut g = gateway.lock().map_err(|_| anyhow::anyhow!("gateway"))?;
    g.managed_projection = Some(Arc::new(next));
    g.master_wire = None;
    Ok(status)
}
