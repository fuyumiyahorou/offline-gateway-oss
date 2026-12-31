use super::*;

impl Library {
    pub fn native_media(&self) -> Result<Set<String>> {
        let mut paths = Set::new();
        for p in self.packs.values() {
            let names: Set<_> = p
                .story
                .scenes
                .iter()
                .flat_map(|s| &s.timeline)
                .filter_map(|e| {
                    e.action
                        .image()
                        .map(|(path, _)| path)
                        .or_else(|| e.action.audio())
                })
                .collect();
            for name in names {
                ensure!(paths.insert(name), "duplicate native media");
            }
        }
        Ok(paths)
    }
    pub fn native_packs(&self) -> Map<String, String> {
        self.packs
            .iter()
            .filter(|(_, p)| p.story.native.is_some())
            .map(|(id, p)| {
                (
                    id.clone(),
                    hash(&serde_json::to_vec(&p.manifest.sha256).expect("string map")),
                )
            })
            .collect()
    }
    pub fn pin(&self) -> Result<String> {
        Ok(hash(&serde_json::to_vec(&(
            "native-3",
            self.packs.values().map(|p| &p.manifest).collect::<Vec<_>>(),
        ))?))
    }
    pub fn overlay(&self) -> Result<Value> {
        let mut out = json!({"mstWar":[],"mstMap":[],"mstSpot":[],"mstQuest":[],"mstQuestPhase":[],"mstQuestRelease":[]});
        for pack in self.packs.values() {
            let story = &pack.story;
            let war = story.war_id;
            let title = &story.title;
            let mut add = |name: &str, row: Value| out[name].as_array_mut().unwrap().push(row);
            add(
                "mstWar",
                json!({"id":war,"parentWarId":9999,"bannerId":war,"name":title,"longName":title,"priority":1020,"age":"-","assetId":0,"bgmId":0,"coordinates":[[],[]],"emptyMessage":"-","eventId":0,"flag":0,"headerImageId":0,"lastQuestId":0,"mapImageH":0,"mapImageId":0,"mapImageW":0,"materialParentWarId":0,"materialPriority":0,"parentBlankEarthSpotId":0,"scriptId":"NONE","startType":0,"targetId":0}),
            );
            add(
                "mstMap",
                json!({"id":war,"warId":war,"bgmId":0,"headerImageId":0,"mapImageH":0,"mapImageW":0,"mapImageId":0,"script":{}}),
            );
            for (index, (s, q)) in story
                .scenes
                .iter()
                .map(|s| (s, s.quest_id))
                .chain(story.rewind_id.map(|id| (&story.scenes[0], id)))
                .enumerate()
            {
                let rewind = Some(q) == story.rewind_id;
                let battle = s.battle_encounter.as_ref().filter(|_| !rewind);
                let combat = battle.is_some();
                let locked = battle.is_some_and(Battle::locked);
                let classes: Set<_> = battle
                    .into_iter()
                    .flat_map(|b| b.waves.iter().flatten().map(|e| e.class_id))
                    .collect();
                if !rewind {
                    add(
                        "mstSpot",
                        json!({"id":s.spot_id,"warId":war,"mapId":war,"name":s.display_title.as_deref().unwrap_or(&s.id),"activeCondType":1,"activeTargetId":0,"activeTargetValue":0,"closedMessage":"","dispCondType1":1,"dispCondType2":1,"dispTargetId1":0,"dispTargetId2":0,"dispTargetValue1":0,"dispTargetValue2":0,"flag":0,"imageId":0,"imageOfsX":0,"imageOfsY":0,"joinSpotIds":[],"nameOfsX":0,"nameOfsY":0,"nextOfsX":0,"nextOfsY":0,"questOfsX":0,"questOfsY":0,"script":{},"x":0,"y":0}),
                    );
                }
                let script = story
                    .native
                    .as_ref()
                    .map_or(if rewind { q } else { s.script_id }, |native| {
                        native.script_base + index as u32
                    });
                let label = if rewind {
                    "Rewind checkpoint"
                } else {
                    s.display_title.as_deref().unwrap_or(&s.id)
                };
                add(
                    "mstQuest",
                    json!({"id":q,"spotId":s.spot_id,"name":label,"type":5,"flag":if combat {0}else{2},"priority":999999-index as i64,"actConsume":0,"afterActionVals":[],"afterClear":3,"bannerId":0,"bannerType":0,"beforeActionVals":[],"chaldeaGateCategory":1,"chapterId":0,"chapterSubId":0,"chapterSubStr":"","charaIconId":0,"closedAt":2147483647,"consumeType":1,"displayHours":0,"forceOperation":0,"giftIconId":0,"giftId":0,"hasStartAction":1,"iconId":0,"intervalHours":0,"nameRuby":"","noticeAt":1,"openedAt":1,"recommendLv":"1","scriptQuestId":script}),
                );
                add(
                    "mstQuestPhase",
                    json!({"questId":q,"phase":1,"battleBgId":20600,"battleBgType":0,"classIds":if !classes.is_empty(){classes.into_iter().collect()}else if combat {vec![5]}else{vec![]},"friendshipExp":0,"giftId":0,"individuality":[],"isNpcOnly":locked,"playerExp":0,"questSelect":null,"script":if locked {json!({"useEventDeckNo":q})}else{json!({})}}),
                );
                // Only unambiguous predecessors can be represented by a static clear gate.
                let mut parents = story.scenes.iter().filter(|x| {
                    x.goto_scene.as_ref() == Some(&s.id)
                        || x.choices.iter().any(|c| c.goto_scene == s.id)
                        || x.branches.iter().any(|b| b.goto_scene == s.id)
                });
                // Native clients evaluate clear gates locally. Project the current
                // scene as a virtual clear at its collision-checked script ID.
                if story.native.is_some() && !rewind {
                    add(
                        "mstQuestRelease",
                        json!({"questId":q,"type":1,"targetId":s.script_id,"value":0,"openLimit":0,"imagePriority":0,"closedMessageId":0}),
                    );
                } else if index > 0
                    && !rewind
                    && let Some(parent) = parents.next()
                    && parents.next().is_none()
                {
                    add(
                        "mstQuestRelease",
                        json!({"questId":q,"type":1,"targetId":parent.quest_id,"value":0,"openLimit":0,"imagePriority":0,"closedMessageId":0}),
                    );
                }
            }
        }
        let mut next_guest = 1_900_000_000;
        for pack in self.packs.values() {
            for scene in &pack.story.scenes {
                if let Some(battle) = &scene.battle_encounter {
                    battle.project(&mut out, scene.quest_id, scene.spot_id, &mut next_guest)?;
                }
            }
        }
        Ok(out)
    }
}

impl Library {
    pub(super) fn owner(&self, q: u32) -> Option<&Pack> {
        self.packs.values().find(|pack| {
            pack.story.rewind_id == Some(q) || pack.story.scenes.iter().any(|s| s.quest_id == q)
        })
    }
    pub fn contains(&self, q: u32) -> bool {
        self.owner(q).is_some()
    }
    pub fn scenario(&self, user: u64, q: u32, key: &str, choices: Option<&[i64]>) -> Result<()> {
        let pack = self.owner(q).context("unknown native quest")?;
        let story = &pack.story;
        ensure!((1..=128).contains(&key.len()), "invalid operation key");
        if story.war_id == WAR {
            return self.action(
                user,
                story
                    .scenes
                    .iter()
                    .find(|s| s.quest_id == q)
                    .context("unknown page")?,
                key,
                choices,
            );
        }
        transact(self, &user.to_string(), pack, |p| {
            let fingerprint = hash(&serde_json::to_vec(&(q, choices))?);
            let key = hash(key.as_bytes());
            if choices.is_some()
                && let Some(old) = p.native_keys.get(&key)
            {
                ensure!(old == &fingerprint, "operation conflict");
                return Ok(());
            }
            let rewind = story.rewind_id == Some(q);
            let s = story.scene(&p.run.scene)?;
            ensure!(
                rewind || (s.quest_id == q && s.battle_encounter.is_none()),
                "inactive scene"
            );
            let Some(route) = choices else { return Ok(()) };
            // Native Skip completes the script without selecting its final
            // choice. Keep the scene open so the player can replay and choose;
            // advancing to any branch here would silently invent a decision.
            if !rewind && !s.choices.is_empty() && route.is_empty() {
                return Ok(());
            }
            let action = if rewind {
                ensure!(route.is_empty(), "unexpected route");
                Action::Load {
                    slot: format!(
                        "auto-{}",
                        p.run.first_branch.as_ref().unwrap_or(&story.scenes[0].id)
                    ),
                }
            } else if !s.choices.is_empty() {
                ensure!(route.len() == 1 && route[0] > 0, "one choice required");
                Action::Choose {
                    index: usize::try_from(route[0] - 1)?,
                }
            } else {
                ensure!(route.is_empty(), "unexpected route");
                if s.ending_id.is_some() {
                    return Ok(());
                }
                Action::Advance
            };
            p.apply(
                story,
                Request {
                    revision: Some(p.revision),
                    action,
                },
            )?;
            p.native_keys.insert(key, fingerprint);
            Ok(())
        })?;
        Ok(())
    }
    pub fn quest_rows(&self, user: u64, at: i64) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        for pack in self.packs.values() {
            if pack.story.war_id == WAR {
                let active = self.pages(user)?;
                for s in &pack.story.scenes {
                    let n = i32::from(active.contains(&s.id));
                    rows.push(json!({"userId":user,"questId":s.script_id,"questPhase":n,"clearNum":n,"challengeNum":n,"status":0,"isNew":false,"isEternalOpen":false,"expireAt":0,"createdAt":at,"updatedAt":at,"lastStartedAt":at}));
                }
                continue;
            }
            let state = transact(self, &user.to_string(), pack, |_| Ok(()))?;
            for s in &pack.story.scenes {
                let done = state["run"]["completed"]
                    .as_array()
                    .context("completion set")?
                    .contains(&json!(s.quest_id));
                if pack.story.native.is_some() {
                    let active = i32::from(state["run"]["scene"] == s.id);
                    rows.push(json!({"userId":user,"questId":s.script_id,"questPhase":active,"clearNum":active,"challengeNum":active,"status":0,"isNew":false,"isEternalOpen":false,"expireAt":0,"createdAt":at,"updatedAt":at,"lastStartedAt":at}));
                }
                let clear = i32::from(done);
                rows.push(json!({"userId":user,"questId":s.quest_id,"questPhase":clear,"clearNum":clear,"challengeNum":clear,"status":0,"isNew":!done,"isEternalOpen":false,"expireAt":0,"createdAt":at,"updatedAt":at,"lastStartedAt":at}));
            }
        }
        Ok(rows)
    }
}

impl Library {
    pub fn battle(&self, q: u32) -> Option<&Battle> {
        self.owner(q)?
            .story
            .scenes
            .iter()
            .find(|s| s.quest_id == q)?
            .battle_encounter
            .as_ref()
    }
    pub fn source(&self, q: u32) -> Option<u32> {
        self.battle(q)?.source_quest
    }
    pub fn battle_sources(&self) -> Vec<(u32, u32)> {
        self.packs
            .values()
            .flat_map(|p| p.story.scenes.iter())
            .filter_map(|s| Some((s.quest_id, s.battle_encounter.as_ref()?.source_quest?)))
            .collect()
    }
    pub fn active_battle(&self, user: u64, q: u32) -> Result<bool> {
        let pack = self.owner(q).context("unknown encounter")?;
        if pack.story.war_id == WAR {
            let pages = self.pages(user)?;
            return Ok(pack.story.scenes.iter().any(|s| {
                s.quest_id == q && s.battle_encounter.is_some() && pages.contains(&s.id)
            }));
        }
        let state = transact(self, &user.to_string(), pack, |_| Ok(()))?;
        Ok(pack.story.scenes.iter().any(|s| {
            s.quest_id == q && s.battle_encounter.is_some() && state["run"]["scene"] == s.id
        }))
    }
    pub fn start_battle(
        &self,
        user: u64,
        q: u32,
        key: &str,
        build: impl FnOnce() -> Result<Value>,
    ) -> Result<Value> {
        let pack = self.owner(q).context("unknown quest")?;
        let mut snapshot = Value::Null;
        transact(self, &user.to_string(), pack, |p| {
            let scene = pack.story.scene(&p.run.scene)?;
            ensure!(
                q == scene.quest_id && p.run.hp > 0 && self.source(q).is_some(),
                "locked encounter"
            );
            if let Some(active) = &p.encounter {
                ensure!(active["key"] == key, "another battle active");
                snapshot = active.clone();
            } else {
                snapshot = build()?;
                ensure!(snapshot["battle"]["id"].is_i64(), "missing battle ID");
                snapshot["key"] = json!(key);
                p.encounter = Some(snapshot.clone());
                p.revision += 1;
            }
            Ok(())
        })?;
        Ok(snapshot)
    }
    pub fn settle_battle(
        &self,
        user: u64,
        id: i64,
        won: bool,
        validate: impl FnOnce(&Value) -> Result<()>,
    ) -> Result<u32> {
        if self
            .corridor_snapshot(user)?
            .is_some_and(|s| s["battle"]["id"] == id)
        {
            return self.settle_corridor(user, id, won, validate);
        }
        let mut validate = Some(validate);
        for pack in self.packs.values() {
            if pack.story.war_id == WAR {
                continue;
            }
            let mut found = None;
            transact(self, &user.to_string(), pack, |p| {
                let Some(snapshot) = &p.encounter else {
                    return Ok(());
                };
                if snapshot["battle"]["id"] != id {
                    return Ok(());
                }
                validate.take().context("duplicate battle")?(snapshot)?;
                let scene = pack.story.scene(&p.run.scene)?;
                found = Some(scene.quest_id);
                p.encounter = None;
                if won {
                    p.run.hp = 0;
                    p.apply(
                        &pack.story,
                        Request {
                            revision: Some(p.revision),
                            action: Action::Advance,
                        },
                    )?;
                } else {
                    p.revision += 1;
                }
                Ok(())
            })?;
            if let Some(q) = found {
                return Ok(q);
            }
        }
        anyhow::bail!("no active native encounter")
    }
}
