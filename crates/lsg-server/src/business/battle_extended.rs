//! Remaining permanent encounters: immutable compiled sources, dynamic account admission.
use super::*;
use std::io::BufRead;
mod grand;
mod recovery;
#[derive(Serialize, Deserialize)]
pub(super) struct Model {
    pub core: battle_main::Model,
    pub source: Value,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Catalog {
    #[serde(skip)]
    ordered_disabled: bool,
    #[serde(skip)]
    recovered: [std::sync::OnceLock<Model>; 8],
    #[serde(skip)]
    models: pack::Index<(String, i64, i64, i64), Model>,
}
fn n(v: &Value, key: &str) -> Result<i64> {
    v[key]
        .as_i64()
        .with_context(|| format!("extended integer {key}"))
}
fn hash(v: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(v)?))
}
pub(super) fn event(master: &Value, q: i64) -> Result<i64> {
    // The gate projection removes timed mstQuestGroup rows. The native
    // client therefore sends eventId 0 even with a numbered event deck.
    if historical::family(master, q).is_some() {
        return Ok(0);
    }
    let groups: Vec<_> = rows(master, "mstQuestGroup")?
        .iter()
        .filter(|r| r["questId"] == q && r["type"] == 1)
        .collect();
    ensure!(groups.len() <= 1, "unique source quest event");
    groups.first().map_or(Ok(0), |r| n(r, "groupId"))
}

// A support-only battle with exactly two declared positions and exactly
// two eligible guests has no remaining player choice after the lead.
fn paired_guest<'a>(
    master: &'a Value,
    key: (i64, i64),
    lead: &Value,
    formation: &Value,
    at: i64,
) -> Result<Option<&'a Value>> {
    if formation["mode"] != "selected-support-only"
        || formation["source"]["isNpcOnly"] != true
        || !formation["definitions"].as_array().is_some_and(|defs| {
            defs.iter()
                .any(|r| r["type"] == 10 && r["rangeType"] == 1 && r["targetVals"] == json!([2]))
        })
    {
        return Ok(None);
    }
    let eligible: Vec<_> = rows(master, "npcFollower")?
        .iter()
        .filter(|r| r["questId"] == key.0 && r["questPhase"] == key.1 && r["flag"] == 0)
        .collect();
    ensure!(
        eligible.len() == 2
            && eligible.contains(&lead)
            && eligible[0]["leaderSvtId"] != eligible[1]["leaderSvtId"],
        "ambiguous two-guest formation"
    );
    let other = if eligible[0] == lead {
        eligible[1]
    } else {
        eligible[0]
    };
    ensure!(
        n(other, "openedAt")? <= at
            && (n(other, "closedAt")? <= 0 || n(other, "closedAt")? >= at)
            && battle_npc::script(&other["npcScript"])?["eventDeckIndex"].is_null(),
        "second guest is unavailable or position-bound"
    );
    Ok(Some(other))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn attach_fixed(
    master: &Value,
    tables: &Value,
    template: &Value,
    fragment: &mut Value,
    at: i64,
    pin: &str,
    fixed: Vec<(i64, Value)>,
    mut reserved: Vec<i64>,
) -> Result<()> {
    if fixed.is_empty() {
        return Ok(());
    }
    let npcs = battle_npc::Npcs::new(master, pin);
    reserved.extend(
        rows(fragment, "userSvt")?
            .iter()
            .filter_map(|r| r["id"].as_i64()),
    );

    for (pos, wrapper) in fixed {
        let definition = rows(master, "npcSvtFollower")?
            .iter()
            .find(|r| r["id"] == wrapper["leaderSvtId"])
            .context("fixed NPC definition")?;
        let kind = if n(definition, "flag")? & 4 != 0 {
            4
        } else {
            3
        };
        let equipment: Vec<_> = rows(&wrapper, "svtEquipIds")?
            .iter()
            .map(|id| {
                rows(master, "npcSvtEquip")?
                    .iter()
                    .find(|r| r["id"] == *id)
                    .cloned()
                    .context("fixed NPC equipment")
            })
            .collect::<Result<_>>()?;
        let mut selection = json!({"offline_rule":"offline-c3-source-fixed-npc-party-v1","follower_type":kind,"wrapper":wrapper,"original_wrapper":wrapper,"borrower_tables":tables,"definitions":[definition],"equipment":equipment,"actor_policy":"native-npc-support-v2","name_policy":"native-menu-offline-form-name-v1"});
        selection["sha256"] = json!(hash(&selection)?);
        let (actors, equips) = npcs.actors(&selection, at, &reserved)?;
        reserved.extend(actors.iter().filter_map(|a| a["id"].as_i64()));
        let uid = rows(&fragment["myDeck"], "svts")?
            .iter()
            .filter_map(|s| s["uniqueId"].as_i64())
            .max()
            .unwrap_or(0)
            + 1;
        let prototype = rows(&template["battleInfo"]["myDeck"], "svts")?
            .first()
            .context("fixed NPC prototype")?;
        let mut slot = battle_party::blank_slot(prototype)?;
        slot.as_object_mut().context("fixed NPC slot")?.extend(json!({"id":pos,"initPos":pos,"uniqueId":uid,"userSvtId":actors[0]["id"],"userSvtEquipIds":equips,"isFollowerSvt":true,"svtId":0,"npcFollowerSvtId":wrapper["leaderSvtId"],"npcSvtType":1,"npcSvtId":wrapper["leaderSvtId"],"npcSupportType":kind,"followerType":kind,"enemyScript":battle_npc::script(&wrapper["npcScript"])?,"name":npcs.name(&selection,at)?}).as_object().context("fixed NPC fields")?.clone());
        rows_mut(fragment, "userSvt")?.extend(actors);
        rows_mut(&mut fragment["myDeck"], "svts")?.push(slot);
    }
    // The native builder appends a selected support after owned actors. Only
    // the fixed-NPC adapter reorders that list by the saved slot number.
    rows_mut(&mut fragment["myDeck"], "svts")?.sort_by_key(|s| s["id"].as_i64());
    Ok(())
}
impl Catalog {
    pub(super) fn storage(&mut self, io: &pack::Storage<'_>) -> Result<()> {
        self.models.storage(io, "battle_extended_models")?;
        Ok(())
    }

    pub(super) fn load(
        bytes: &[u8],
        master: &str,
        encounters: &battle_catalog::Catalog,
    ) -> Result<Self> {
        let manifest: Value = serde_json::from_slice(bytes)?;
        let path = std::path::Path::new(
            manifest["models"]["path"]
                .as_str()
                .context("extended model path")?,
        );
        ensure!(
            path.is_absolute()
                && !path.components().any(|c| matches!(
                    c,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )),
            "absolute extended model file"
        );
        let bytes = std::fs::read(path)?;
        ensure!(
            manifest["models"]["sha256"] == digest(&bytes),
            "extended model digest differs"
        );
        let mut models = BTreeMap::new();
        for line in std::io::Cursor::new(bytes).lines() {
            let source: Value = serde_json::from_str(&line?)?;
            let q = source["key"][0].as_i64().context("extended quest")?;
            let p = source["key"][1].as_i64().context("extended phase")?;
            let variant = n(&source, "enemy_select")?;
            let group = source["group"].as_str().context("extended group")?;
            ensure!(
                ["pre-russia", "post-russia", "main-interlude", "servant"].contains(&group),
                "explicit extended domain"
            );
            let entry = encounters.encounter(group, q, p, variant)?;
            let core = battle_main::Model::extended(&source, entry, master)?;
            ensure!(
                models
                    .insert((group.to_owned(), q, p, variant), Model { core, source })
                    .is_none(),
                "duplicate extended coordinate"
            );
        }
        ensure!(
            manifest["models"]["records"].as_u64() == Some(models.len() as u64)
                && !models.is_empty(),
            "complete extended model count"
        );
        Ok(Self {
            models: models.into(),
            ordered_disabled: false,
            recovered: Default::default(),
        })
    }
    pub(super) fn recover(
        &self,
        catalog: &battle_catalog::Catalog,
        q: i64,
        p: i64,
        variant: i64,
    ) -> Option<&Model> {
        if variant != 0 {
            return None;
        }
        let (index, group) = match (q, p) {
            (1000830..=1000836, 1) => ((q - 1000830) as usize, "pre-russia"),
            (4000420, 6) => (7, "post-russia"),
            _ => return None,
        };
        let cell = &self.recovered[index];
        if cell.get().is_none() {
            let entry = catalog.encounter(group, q, p, 0).ok()?;
            let model = recovery::compile(entry, q, p)
                .inspect_err(|err| eprintln!("encounter {q}/{p}: {err}"))
                .ok()?;
            let _ = cell.set(model);
        }
        cell.get()
    }
    pub(super) fn disable_ordered_calls(&mut self) {
        self.ordered_disabled = true;
    }
    pub(super) fn model(&self, q: i64, p: i64, variant: i64) -> Option<&Model> {
        // The golden dispatcher gives permanent interludes priority over C3
        // for overlapping retired-event coordinates when that feature is on.
        ["servant", "main-interlude", "post-russia", "pre-russia"]
            .into_iter()
            .find_map(|group| {
                self.models
                    .get(&(group.into(), q, p, variant))
                    .filter(|model| !self.ordered_disabled || model.source["ordered_calls"] != true)
            })
    }
}
impl Model {
    pub(super) fn result_policy(&self) -> Option<&Value> {
        self.source.get("result_policy")
    }
    pub(super) fn validate_result(
        &self,
        master: &Value,
        entry: &Value,
        battle: &Value,
        report: &Value,
    ) -> Result<()> {
        let waves = rows(&battle["battleInfo"], "enemyDeck")?.len() as i64;
        let reached = n(report, "reachedWave")?;
        let turns = n(report, "elapsedTurn")?;
        ensure!(
            report["battleResult"] == 1 && turns > 0 && (1..=waves).contains(&reached),
            "bounded source result turn/wave"
        );
        let reason = n(report, "winResult")?;
        if reason == 1 {
            ensure!(reached == waves, "ordinary victory reaches every wave");
            return Ok(());
        }
        let Some(policy) = self.result_policy() else {
            // Older main packs have no explicit result policy. Only accept a
            // client-reported scripted victory backed by this wave's AI graph.
            // Never reinterpret a defeat or override a supplied policy.
            ensure!(
                reason == 2
                    && self.group()? == "pre-russia"
                    && entry["kind"] == "pre-russia"
                    && self.key()? == (n(battle, "questId")?, n(battle, "questPhase")?)
                    && entry["key"] == self.source["key"]
                    && n(entry, "enemy_select")? == n(&self.source, "enemy_select")?
                    && self.core.is_extended()
                    && rows(&entry["definition"], "decks")?.len() as i64 == waves,
                "special result requires a matching main encounter"
            );
            self.core.validate_narrative(entry)?;
            return battle_engine::scripted_win(master, entry, report, reached as u64);
        };
        ensure!(
            policy["sha256"] == digest(&lsg_crypto_codec::json_encode_without(policy, "sha256")?)
                && policy["wave_count"] == waves,
            "bound result source policy"
        );
        let accepted = if policy["version"] == "offline-main-interlude-client-reported-result-v1" {
            reason == 2
                && reached == waves
                && rows(policy, "direct_scripted_win_candidates")?
                    .iter()
                    .any(|r| r["wave"] == waves)
        } else {
            ensure!(
                policy["version"] == "offline-c3-client-reported-scripted-result-v2",
                "exact C3 result version"
            );
            reason == 3 && policy["defeat_clear"] == true
                || reason == 2
                    && (rows(policy, "turn_wins")?.iter().any(|r| {
                        r["wave"] == reached && r["turn"].as_i64().is_some_and(|t| turns >= t)
                    }) || reached == waves
                        && !rows(policy, "client_reported_scripted_ends")?.is_empty())
        };
        ensure!(accepted, "source scripted victory condition not met");
        Ok(())
    }
    fn validate_formation(&self, master: &Value, fragment: &Value) -> Result<()> {
        let f = &self.source["formation"];
        let slots = rows(&fragment["myDeck"], "svts")?;
        let actors: BTreeMap<_, _> = rows(fragment, "userSvt")?
            .iter()
            .map(|a| Ok((n(a, "id")?, a)))
            .collect::<Result<_>>()?;
        let mut ids = BTreeSet::new();
        let mut positions = BTreeSet::new();
        let mut references = BTreeSet::new();
        ensure!(
            !slots.is_empty() && slots.len() <= 6,
            "one to six source formation slots"
        );
        for s in slots {
            let id = n(s, "id")?;
            let position = n(s, "initPos")?;
            let actor = n(s, "userSvtId")?;
            ensure!(
                (1..=6).contains(&id)
                    && (1..=6).contains(&position)
                    && ids.insert(id)
                    && positions.insert(position)
                    && references.insert(actor)
                    && actors.contains_key(&actor),
                "unique formation coordinates and actors"
            );
        }
        let front = slots
            .iter()
            .filter(|s| s["id"].as_i64().is_some_and(|id| id <= 3))
            .count();
        let owned = slots.iter().filter(|s| s["isFollowerSvt"] == false).count();
        ensure!(front > 0, "occupied starting row required");
        if f["source"]["isNpcOnly"] == true {
            ensure!(
                slots
                    .iter()
                    .filter(|s| s["isFollowerSvt"] == true)
                    .all(|s| s["npcSvtId"].as_i64().is_some_and(|n| n > 0)),
                "NPC-only source forbids ordinary support"
            );
        }
        let traits = |s: &Value| -> Result<BTreeSet<i64>> {
            rows(actors[&n(s, "userSvtId")?], "individuality")?
                .iter()
                .map(|v| {
                    v.as_i64()
                        .filter(|v| *v != 0)
                        .context("nonzero prepared actor trait")
                })
                .collect()
        };
        for d in f["definitions"].as_array().into_iter().flatten() {
            let kind = n(d, "type")?;
            let range = n(d, "rangeType")?;
            let values: Vec<i64> = rows(d, "targetVals")?
                .iter()
                .map(|v| v.as_i64().context("restriction target"))
                .collect::<Result<_>>()?;
            let secondary: Vec<i64> = rows(d, "targetVals2")?
                .iter()
                .map(|v| v.as_i64().context("secondary target"))
                .collect::<Result<_>>()?;
            let accepts = |s: &Value| -> Result<bool> {
                let present = traits(s)?;
                Ok(values.iter().any(|v| present.contains(v)) == (range == 1))
            };
            match kind {
                1 => {
                    for s in slots {
                        let role = if s["isFollowerSvt"] == false {
                            1
                        } else if s["npcSvtId"].as_i64().is_some_and(|n| n > 0) {
                            3
                        } else {
                            2
                        };
                        if secondary.is_empty() || secondary.contains(&role) {
                            ensure!(accepts(s)?, "source role-scoped trait restriction");
                        }
                    }
                }
                5 => ensure!(owned == 0, "support-only restriction"),
                6 | 17 => {
                    if kind == 17 {
                        let (q, p) = self.key()?;
                        let phase = rows(master, "mstQuestPhase")?
                            .iter()
                            .find(|r| r["questId"] == q && r["phase"] == p)
                            .context("ORT phase")?;
                        let id = n(&phase["script"], "dataLostBattleId")?;
                        ensure!(
                            self.group()? == "post-russia" && id >= 0 && values == [id],
                            "ORT restriction declaration"
                        );
                    }
                    let mut bases = BTreeSet::new();
                    for s in slots {
                        let actor = actors[&n(s, "userSvtId")?];
                        let base = rows(master, "mstSvt")?
                            .iter()
                            .find(|r| r["id"] == actor["svtId"])
                            .context("source base servant")?["baseSvtId"]
                            .as_i64()
                            .context("base servant")?;
                        ensure!(
                            base <= 0 || bases.insert(base),
                            "restricted repeated base servant"
                        );
                    }
                }
                8 | 14 => {
                    for sid in &values {
                        let found: Vec<_> = slots
                            .iter()
                            .filter(|s| {
                                actors[&s["userSvtId"].as_i64().unwrap_or(0)]["svtId"] == *sid
                                    && (kind == 14 || s["isFollowerSvt"] == false)
                            })
                            .collect();
                        ensure!(
                            !found.is_empty()
                                && found
                                    .iter()
                                    .all(|s| s["id"].as_i64().is_some_and(|id| id <= 3)),
                            "required starting-row servant"
                        );
                    }
                }
                12 | 16 => {
                    ensure!(secondary.len() == 1, "one alternative position");
                    let found: Vec<_> = slots
                        .iter()
                        .filter(|s| s["initPos"] == secondary[0])
                        .collect();
                    ensure!(
                        found.len() == 1
                            && (kind == 16
                                || found[0]["isFollowerSvt"] == false
                                || found[0]["npcSvtId"].as_i64().is_some_and(|id| id > 0))
                            && accepts(found[0])?,
                        "alternative position source trait"
                    );
                }
                15 => {
                    for trait_id in &values {
                        let mut count = 0;
                        for s in slots {
                            count += usize::from(traits(s)?.contains(trait_id));
                        }
                        ensure!(count <= 1, "restricted duplicate source individuality");
                    }
                }
                10 => {
                    let accepted = match (range, values.as_slice()) {
                        (1, [count]) => slots.len() as i64 == *count,
                        (4, [count]) => {
                            // A maximum is not a minimum. A mandatory guest
                            // can even be pinned to the back row. The checks
                            // above still require an occupied starting row.
                            slots.len() as i64 <= *count
                                && (front >= 3
                                    || f["mode"] == "fixed-npc"
                                        && event_party::mixed::applies(master, self.key()?)?)
                        }
                        (5, [min, max]) => {
                            !(slots.len() > front && front < 3)
                                && *min
                                    <= if *min > 3 {
                                        slots.len() as i64
                                    } else {
                                        front as i64
                                    }
                                && slots.len() as i64 <= *max
                        }
                        _ => false,
                    };
                    ensure!(accepted, "native total/front count restriction");
                }
                11 => {
                    let count = owned as i64;
                    let accepted = match range {
                        1 => values.contains(&count),
                        2 => !values.contains(&count),
                        3 => values.first().is_some_and(|n| count >= *n),
                        4 => values.first().is_some_and(|n| count <= *n),
                        _ => false,
                    };
                    ensure!(accepted, "native owned count restriction");
                }
                7 => {
                    let support: Vec<_> = slots
                        .iter()
                        .filter(|s| s["isFollowerSvt"] == true)
                        .collect();
                    ensure!(
                        range == 1
                            && support.len() == 1
                            && values.contains(&n(support[0], "initPos")?),
                        "support initial position restriction"
                    );
                }
                9 => ensure!(
                    values == vec![n(f, "single_servant_id")?],
                    "forced servant restriction binding"
                ),
                // prepare() verifies the source positions before projecting qualified actors.
                25 => ensure!(
                    matches!(self.group()?, "post-russia" | "servant"),
                    "unexpected Grand restriction"
                ),
                101 => {
                    let (q, p) = self.key()?;
                    let phase = rows(master, "mstQuestPhase")?
                        .iter()
                        .find(|r| r["questId"] == q && r["phase"] == p)
                        .context("fixed form phase")?;
                    let script = &phase["script"];
                    let ids = rows(script, "overwriteLimitCountSvtIds")?;
                    let forms = rows(script, "overwriteLimitCounts")?;
                    ensure!(ids.len() == forms.len(), "fixed costume source arrays");
                    for sid in values {
                        let allowed: BTreeSet<_> = ids
                            .iter()
                            .zip(forms)
                            .filter(|(id, _)| **id == sid)
                            .filter_map(|(_, form)| form.as_i64())
                            .collect();
                        ensure!(!allowed.is_empty(), "declared fixed costume");
                        for s in slots {
                            let actor = actors[&n(s, "userSvtId")?];
                            if actor["svtId"] == sid {
                                ensure!(
                                    allowed.contains(&n(actor, "dispLimitCount")?),
                                    "fixed costume actor"
                                );
                            }
                        }
                    }
                }
                _ => bail!("source restriction {kind} requires its dedicated adapter"),
            }
        }
        Ok(())
    }
    pub(super) fn party(
        &self,
        master: &Value,
        tables: &Value,
        template: &Value,
        selection: Option<&Value>,
        at: i64,
        definition: &Value,
    ) -> Result<Value> {
        let pin = self.source["source_master_sha256"]
            .as_str()
            .context("party source master")?;
        let (q, p) = self.key()?;
        let group = self.group()?;
        let phase = rows(master, "mstQuestPhase")?
            .iter()
            .find(|r| r["questId"] == q && r["phase"] == p)
            .context("extended party phase")?;
        let formation = &self.source["formation"];
        let prologue = self.source["mechanism"] == "offline-main-prologue-forced-support-v1";
        let shimousa_single =
            [(2000301, 1), (2000301, 2), (2000307, 1), (2000315, 4)].contains(&(q, p));
        let shimousa_front = [
            (2000303, 4),
            (2000306, 4),
            (2000309, 4),
            (2000312, 3),
            (2000314, 6),
            (2000315, 2),
        ]
        .contains(&(q, p));
        let mode = if prologue || shimousa_single {
            "selected-support-only"
        } else if shimousa_front {
            "selected-support-front"
        } else {
            formation["mode"].as_str().unwrap_or("owned")
        };
        let script = &phase["script"];
        let mut view = tables.clone();
        let game = &tables["userGame"][0];
        let scope = n(game, "userId")?;
        let carrier = rows(tables, "userDeck")?
            .iter()
            .find(|r| r["id"] == game["activeDeckId"])
            .context("extended active party")?;
        let mut deck = carrier["deckInfo"].clone();
        if group == "pre-russia"
            && let Some((saved, _)) =
                chapter_party::select(master, tables, (q, p), self.core.binding())?
        {
            deck = saved.clone();
            if selection.is_none() {
                chapter_party::require_owned_starting_row(&deck)?;
            }
        }
        let event_party = group != "main-interlude"
            && (formation["source"]["event_deck_flag_0x1000000"] == true
                || script["useEventDeckNo"].as_i64().is_some_and(|n| n > 0)
                || script["initEventDeckNo"].as_i64().is_some_and(|n| n > 0)
                || group == "servant" && n(&self.core.ap, "effective_AP_flag")? & (1 << 20) != 0);
        if event_party && mode != "single-owned" && mode != "selected-support-only" {
            let event = event(master, q)?;
            let requested = n(self.core.binding(), "requested_deck_no")?;
            let saved: Vec<_> = rows(tables, "userEventDeck")?
                .iter()
                .filter(|r| {
                    r["userId"] == scope && r["eventId"] == event && r["deckNo"] == requested
                })
                .collect();
            ensure!(
                saved.len() == 1,
                "one source-selected saved event formation required"
            );
            deck = saved[0]["deckInfo"].clone();
        }
        let waves = historical::family(master, q).is_some()
            && event_party::president(q)
            && script["waveSetup"] == 1;
        if waves {
            ensure!(
                selection.is_none() && rows(definition, "stages")?.len() == 10,
                "president wave source"
            );
            event_party::wave_layout(&deck, false)?;
            for slot in rows_mut(&mut deck, "svts")? {
                slot["svtId"] = json!(0);
                slot["svtEquipIds"] = json!([]);
                rows_mut(slot, "userSvtEquipIds")?.retain(|id| *id != 0);
            }
        } else {
            ensure!(
                rows(&deck, "waveSvts")?.is_empty(),
                "source wave-specific party requires its adapter"
            );
        }
        if mode == "single-owned" {
            let sid = n(formation, "single_servant_id")?;
            let ids: BTreeSet<_> = rows(tables, "userSvt")?
                .iter()
                .filter(|r| r["svtId"] == sid)
                .filter_map(|r| r["id"].as_i64())
                .collect();
            let found: Vec<_> = rows(&deck, "svts")?
                .iter()
                .filter(|s| {
                    s["isFollowerSvt"] == false
                        && s["userSvtId"].as_i64().is_some_and(|id| ids.contains(&id))
                })
                .cloned()
                .collect();
            ensure!(
                found.len() == 1,
                "forced owned servant must be uniquely selected"
            );
            deck["svts"] = json!(found);
            deck["svts"][0]["id"] = json!(1);
            deck["svts"][0]["initPos"] = json!(1);
        }
        let mixed =
            mode == "fixed-npc" && event_party && event_party::mixed::applies(master, (q, p))?;
        let (mut fixed, selection) = if mixed {
            let mut party = event_party::mixed::resolve(master, tables, (q, p), &deck, at)?;
            let remaining = party.bind(selection)?;
            deck = party.deck;
            (party.fixed, remaining)
        } else {
            let submitted = if group == "servant" && event_party {
                event_party::submitted(master, (q, p), script, &deck)?
            } else {
                None
            };
            if let Some(actor) = &submitted {
                if actor.mixed {
                    let extra =
                        selection.context("mixed servant formation requires explicit support")?;
                    ensure!(
                        extra["wrapper"]["leaderSvtId"] != actor.wrapper["leaderSvtId"],
                        "same NPC in two roles"
                    );
                } else {
                    ensure!(selection.is_none(), "saved NPC already selects support");
                }
            }
            let mut wrappers: Vec<_> = if let Some(actor) = &submitted {
                vec![actor.wrapper.clone()]
            } else if mode.starts_with("fixed-npc") {
                rows(master, "npcFollower")?
                    .iter()
                    .filter(|r| {
                        r["questId"] == q
                            && r["questPhase"] == p
                            && r["flag"].as_i64().is_some_and(|f| f & 4 != 0)
                    })
                    .cloned()
                    .collect()
            } else {
                vec![]
            };
            if matches!(group, "post-russia" | "servant") && event_party {
                for guest in event_party::indexed_guests(master, (q, p), &deck)? {
                    ensure!(
                        selection
                            .is_none_or(|s| s["wrapper"]["leaderSvtId"] != guest["leaderSvtId"])
                            && n(guest, "openedAt")? <= at
                            && (n(guest, "closedAt")? <= 0 || n(guest, "closedAt")? >= at),
                        "duplicate or unavailable indexed NPC"
                    );
                    wrappers.push(guest.clone());
                }
            }
            let mut fixed = Vec::new();
            let mut positions = BTreeSet::new();
            let automatic = wrappers.len() == 1 && event_party::single_npc(formation);
            for wrapper in wrappers {
                let pos = if let Some(actor) = &submitted {
                    actor.position
                } else {
                    event_party::fixed_position(&wrapper, &deck, automatic)?
                };
                ensure!(
                    (1..=6).contains(&pos) && positions.insert(pos),
                    "unique fixed NPC source positions"
                );
                let slot = rows_mut(&mut deck, "svts")?
                    .iter_mut()
                    .find(|s| s["initPos"] == pos)
                    .context("submitted fixed NPC position")?;
                ensure!(
                    slot["id"] == pos
                        && slot["userSvtId"] == 0
                        && rows(slot, "userSvtEquipIds")?.iter().all(|id| *id == 0)
                        && slot["svtId"] == 0
                        && slot["equipTarget2SkillChange"] == 0
                        && (slot["svtEquipIds"] == json!([])
                            || slot["svtEquipIds"] == wrapper["svtEquipIds"])
                        && (slot["npcFollowerSvtId"] == 0
                            || slot["npcFollowerSvtId"] == wrapper["leaderSvtId"]),
                    "fixed NPC cannot replace owned members"
                );
                slot["isFollowerSvt"] = json!(false);
                slot["userSvtEquipIds"] = json!([]);
                slot["npcFollowerSvtId"] = json!(0);
                slot["svtEquipIds"] = json!([]);
                fixed.push((pos, wrapper));
            }
            if event_party
                && matches!(group, "servant" | "post-russia")
                && !matches!(mode, "selected-support-only" | "single-owned")
            {
                ensure!(
                    rows(&deck, "svts")?
                        .iter()
                        .all(|s| s["npcFollowerSvtId"] == 0 && s["svtId"] == 0),
                    "undeclared event NPC"
                );
            }
            fixed.sort_by_key(|(pos, _)| *pos);
            (fixed, selection)
        };
        if mode == "fixed-npc-only" {
            ensure!(
                !rows(&deck, "svts")?
                    .iter()
                    .any(|s| s["userSvtId"].as_i64().is_some_and(|id| id > 0)),
                "fixed NPC-only excludes owned actors"
            );
        }
        let plan = if matches!(group, "post-russia" | "servant")
            && (script["isUseGrandBoard"].as_i64().is_some_and(|v| v != 0)
                || !rows(tables, "userSvtGrand")?.is_empty()
                || rows(formation, "definitions")?
                    .iter()
                    .any(|r| r["type"] == 25))
        {
            view["userSvtGrand"] = json!([]);
            Some(grand::prepare(
                master, tables, script, formation, &mut deck,
            )?)
        } else {
            None
        };
        let view_deck = rows_mut(&mut view, "userDeck")?
            .iter_mut()
            .find(|r| r["id"] == game["activeDeckId"])
            .context("party carrier")?;
        view_deck["deckInfo"] = deck.clone();
        let overrides = script["overwriteLimitCountSvtIds"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let forms = script["overwriteLimitCounts"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        ensure!(overrides.len() == forms.len(), "source form arrays");
        let selected: BTreeSet<_> = rows(&deck, "svts")?
            .iter()
            .filter(|s| s["isFollowerSvt"] == false)
            .filter_map(|s| s["userSvtId"].as_i64())
            .collect();
        for actor in rows_mut(&mut view, "userSvt")? {
            if selected.contains(&n(actor, "id")?) {
                let candidates: Vec<_> = overrides
                    .iter()
                    .zip(&forms)
                    .filter(|(id, _)| **id == actor["svtId"])
                    .map(|(_, form)| form.clone())
                    .collect();
                if let Some(form) = candidates.first()
                    && !candidates.contains(&actor["dispLimitCount"])
                {
                    actor["dispLimitCount"] = form.clone();
                }
            }
        }
        let party = battle_party::Party::new(master, pin);
        let empty = mode == "fixed-npc-only"
            || mode == "selected-support-only"
            || !fixed.is_empty()
                && selection.is_none()
                && rows(&deck, "svts")?.iter().all(|v| v["userSvtId"] == 0);
        let mut fragment = if empty {
            json!({"userSvt":[],"myDeck":{"svts":[],"userEquipId":deck["userEquipId"],"waveSvts":[]},"userEquipId":deck["userEquipId"]})
        } else {
            party.native_with_forms(
                template,
                &view,
                at,
                if shimousa_front { None } else { selection },
                Some(&deck),
                group == "post-russia"
                    && overrides.iter().zip(&forms).any(|(sid, form)| {
                        *sid == 800100 && matches!(form.as_i64(), Some(18 | 19))
                    }),
            )?
        };
        if let Some(plan) = plan {
            plan.complete(master, &view, &party, at, &mut fragment)?;
        }
        let npcs = battle_npc::Npcs::new(master, pin);
        let mut reserved: Vec<_> = rows(tables, "userSvt")?
            .iter()
            .chain(rows(tables, "userSvtStorage")?)
            .chain(rows(&fragment, "userSvt")?)
            .map(|a| n(a, "id"))
            .collect::<Result<_>>()?;
        reserved.extend(
            definition["enemies"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a["id"].as_i64()),
        );
        if mode == "selected-support-only" || mode == "selected-support-front" {
            let selection = selection.context("explicit canonical NPC selection required")?;
            ensure!(
                matches!(selection["follower_type"].as_i64(), Some(3 | 4)),
                "source-only selected NPC"
            );
            let (actors, equips) = npcs.actors(selection, at, &reserved)?;
            ensure!(!actors.is_empty(), "NPC actor");
            let wrapper = &selection["wrapper"];
            let original = &selection["original_wrapper"];
            ensure!(
                rows(master, "npcFollower")?.iter().any(|r| r == original
                    && r["questId"] == q
                    && (r["questPhase"] == p || group == "pre-russia" && r["questPhase"] == 0)),
                "canonical source NPC selection required"
            );
            ensure!(
                group != "pre-russia" || selection["follower_type"] == 3,
                "source selected NPC type"
            );
            if group == "servant"
                && let Some(other) = paired_guest(master, (q, p), original, formation, at)?
            {
                ensure!(
                    fixed.is_empty() && mode == "selected-support-only",
                    "two-guest formation conflict"
                );
                fixed.push((2, other.clone()));
            }
            let position = if shimousa_front {
                let candidates: Vec<_> = rows(&deck, "svts")?
                    .iter()
                    .filter(|s| {
                        s["id"].as_i64().is_some_and(|id| (1..=3).contains(&id))
                            && s["initPos"] == s["id"]
                            && s["userSvtId"] == 0
                            && s["isFollowerSvt"] == false
                            && s["svtId"] == 0
                            && s["npcFollowerSvtId"] == 0
                            && s["equipTarget2SkillChange"] == 0
                            && s["userSvtEquipIds"]
                                .as_array()
                                .is_some_and(|r| r.iter().all(|id| *id == 0))
                    })
                    .collect();
                ensure!(
                    candidates.len() == 1
                        && rows(&deck, "svts")?
                            .iter()
                            .all(|s| s["isFollowerSvt"] == false
                                && s["svtId"] == 0
                                && s["npcFollowerSvtId"] == 0),
                    "one preserved empty starting position and owned event participants required"
                );
                n(candidates[0], "id")?
            } else {
                1
            };
            let id = wrapper["leaderSvtId"].clone();
            let kind = selection["follower_type"].clone();
            let prototype = rows(&template["battleInfo"]["myDeck"], "svts")?
                .first()
                .context("NPC slot prototype")?;
            let mut slot = battle_party::blank_slot(prototype)?;
            slot.as_object_mut().context("NPC slot")?.extend(json!({"id":position,"initPos":position,"uniqueId":1,"userSvtId":actors[0]["id"],"userSvtEquipIds":equips,"isFollowerSvt":true,"svtId":0,"npcFollowerSvtId":id,"npcSvtType":1,"npcSvtId":id,"npcSupportType":kind,"followerType":kind,"enemyScript":battle_npc::script(&wrapper["npcScript"])?,"name":npcs.name(selection,at)?}).as_object().context("NPC fields")?.clone());
            rows_mut(&mut fragment, "userSvt")?.extend(actors);
            rows_mut(&mut fragment["myDeck"], "svts")?.push(slot);
            rows_mut(&mut fragment["myDeck"], "svts")?.sort_by_key(|s| s["id"].as_i64());
            for (index, slot) in rows_mut(&mut fragment["myDeck"], "svts")?
                .iter_mut()
                .enumerate()
            {
                slot["uniqueId"] = json!(index + 1);
            }
        }
        attach_fixed(
            master,
            tables,
            template,
            &mut fragment,
            at,
            pin,
            fixed,
            reserved,
        )?;
        if waves {
            fragment["myDeck"]["waveSvts"] = deck["waveSvts"].clone();
            event_party::wave_layout(&fragment["myDeck"], true)?;
            for trio in rows(&fragment["myDeck"], "svts")?.as_chunks::<3>().0 {
                let mut part = fragment.clone();
                let mut members = trio.to_vec();
                for m in &mut members {
                    m["id"] = m["initPos"].clone();
                }
                part["myDeck"]["svts"] = json!(members);
                self.validate_formation(master, &part)?;
            }
        } else {
            self.validate_formation(master, &fragment)?;
        }
        if group == "post-russia"
            && (script.get("aiNpc").is_some() || script.get("aiMultiNpc").is_some())
        {
            let components = definition
                .get("components")
                .or_else(|| definition.get("enemy_policy"))
                .context("AI ally encounter components")?;
            if components
                .get("authored_encounter_policy")
                .is_none_or(Value::is_null)
            {
                let prototype = rows(&template["battleInfo"]["myDeck"], "svts")?
                    .first()
                    .context("AI ally slot prototype")?;
                npcs.attach_allies(script, components, prototype, tables, at, &mut fragment)?;
            }
        }
        Ok(fragment)
    }
    pub(super) fn group(&self) -> Result<&str> {
        self.source["group"].as_str().context("extended group")
    }
    pub(super) fn key(&self) -> Result<(i64, i64)> {
        Ok((
            self.source["key"][0].as_i64().context("extended quest")?,
            self.source["key"][1].as_i64().context("extended phase")?,
        ))
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn admit(
        &self,
        master: &Value,
        tables: &Value,
        runtime: &battle_runtime::Runtime,
        at: i64,
        replay: Option<&parallel_replay::Chapter>,
        entering: bool,
        rules: workload::ReleaseRules,
    ) -> Result<()> {
        let (q, p) = self.key()?;
        let group = self.group()?;
        let quest = rows(master, "mstQuest")?
            .iter()
            .find(|r| r["id"] == q)
            .context("extended quest source")?;
        let scope = n(&tables["userGame"][0], "userId")?;
        if self.source["mechanism"] == "offline-source-role-recovery-v1" {
            let late = (q, p) == (4000420, 6);
            ensure!(
                quest_war::war(master, q)? == Some(if late { 404 } else { 108 }),
                "recovered encounter war mismatch"
            );
            let details: Vec<_> = rows(master, "mstQuestPhaseDetail")?
                .iter()
                .filter(|r| r["questId"] == q && r["phase"] == p)
                .collect();
            let cost_source = match (late, details.as_slice()) {
                (true, [detail]) => *detail,
                (false, []) => quest,
                _ => bail!("unexpected phase cost override"),
            };
            ensure!(
                cost_source["flag"] == self.core.ap["effective_AP_flag"]
                    && cost_source["consumeType"] == 1
                    && cost_source["actConsume"] == self.core.ap["base_cost"],
                "recovered AP source differs"
            );
        }
        let progress: Vec<_> = rows(tables, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == q)
            .collect();
        ensure!(progress.len() <= 1, "unique extended progress");
        let previous = progress.first().map_or(Ok(0), |r| n(r, "questPhase"))?;
        let cleared = progress.first().map_or(Ok(0), |r| n(r, "clearNum"))?;
        let last = rows(master, "mstQuestPhase")?
            .iter()
            .filter(|r| r["questId"] == q)
            .filter_map(|r| r["phase"].as_i64())
            .max()
            .context("last extended phase")?;
        ensure!(
            previous >= 0
                && cleared >= 0
                && if cleared > 0 {
                    quest["afterClear"] == 3
                        && p == last
                        && (quest["type"] == 2 || quest["type"] == 5)
                } else {
                    previous.checked_add(1) == Some(p)
                },
            "next unfinished or source-repeatable final phase required"
        );
        ensure!(
            !rows(master, "mstQuestPhase")?
                .iter()
                .any(|r| r["questId"] != q
                    && r["phase"] == p
                    && r["script"]
                        .get("questSelect")
                        .filter(|v| !v.is_null())
                        .unwrap_or(&r["questSelect"])
                        .as_array()
                        .is_some_and(|ids| ids.contains(&json!(q)))),
            "branch child needs its parent selection"
        );
        let proof = match group {
            "post-russia" | "servant" if historical::family(master, q).is_some() => {
                historical::admit(master, tables, q, p)?;
                json!({"predicate_value":true})
            }
            "servant" => {
                quest_release::ServantRelease::new(master)?.observe(tables, scope, q, p, at)?
            }
            "main-interlude" => {
                story_engine::interlude_release(master, tables, scope, (q, p), at, replay)?
            }
            "post-russia" => story_release::PostRussia::new(master, runtime.raid_policy())?
                .with_rules(rules)
                .observe(
                    scope,
                    (q, p),
                    runtime.release_phase(q, p)?,
                    tables,
                    at,
                    None,
                )?,
            "pre-russia" => {
                if quest["type"] == 2 {
                    main_release::Gate::new(master)?.observe_free(tables, scope, q, p, at)?
                } else if q == 2000411
                    && self.source["mechanism"].as_str().is_some_and(|s| {
                        s.starts_with(crate::byo::label("offline-main-chapter_scale-source-"))
                    })
                {
                    main_release::Gate::new(master)?.observe_chapter_scale(tables, scope, p, at)?
                } else {
                    runtime
                        .main_battles()?
                        .release(master, tables, (q, p), at)?
                }
            }
            _ => bail!("unknown extended group"),
        };
        ensure!(
            proof["predicate_value"] == true,
            "extended release absent or unknown"
        );
        if entering && group == "post-russia" {
            let policy = &self.core.ap;
            if policy["consumption"]["type"] == 4 || policy.get("storm_pod_exemption").is_some() {
                let exemption = &policy["storm_pod_exemption"];
                let costs: Vec<_> = rows(master, "mstQuestConsumeItem")?
                    .iter()
                    .filter(|row| row["questId"] == q)
                    .collect();
                ensure!(
                    quest["type"] == 2
                        && policy["consumption"]["type"] == 4
                        && costs.len() == 1
                        && costs[0]["itemIds"] == json!([49])
                        && costs[0]["nums"] == json!([1])
                        && exemption["offline_rule"] == "offline-storm-pod-entry-exemption-v1"
                        && exemption["quest_id"] == q
                        && exemption["phase"] == p
                        && exemption["item_id"] == 49
                        && exemption["declared_cost"] == 1
                        && exemption["charged"] == 0
                        && exemption["AP_preserved"] == true
                        && exemption["inventory_granted"] == false,
                    "unverified Storm Pod exemption"
                );
            }
            quest_ap::apply(&tables["userGame"][0], at, 300, &self.core.ap, "setup")?;
        }
        Ok(())
    }
    pub(super) fn populate(&self, master: &Value, entry: &Value, battle: &Value) -> Result<Value> {
        let definition = &entry["definition"];
        let components = definition
            .get("components")
            .or_else(|| definition.get("enemy_policy"));
        if components.is_none() {
            let mut after =
                battle_components::populate_ordinary(battle, definition, &entry["quest"])?;
            after["eventId"] = json!(event(
                master,
                self.source["key"][0].as_i64().context("extended quest")?
            )?);
            return Ok(after);
        }
        let (q, p) = self.key()?;
        let info = &battle["battleInfo"];
        let mut fragment = json!({"myDeck":info["myDeck"],"userEquipId":info["userEquipId"],"userSvt":info["userSvt"]});
        let allies = info["aiNpcUserSvt"].as_array().filter(|a| !a.is_empty());
        if let Some(actors) = allies {
            rows_mut(&mut fragment, "userSvt")?.retain(|r| !actors.contains(r));
        }
        let components = components.context("bound enemy components")?;
        let mut grand_refs = BTreeMap::new();
        if matches!(self.group()?, "post-russia" | "servant") {
            for slot in rows_mut(&mut fragment["myDeck"], "svts")? {
                if rows(slot, "userSvtEquipIds")?.len() == 3 && slot["isFollowerSvt"] == false {
                    grand_refs.insert(n(slot, "id")?, slot["userSvtEquipIds"].clone());
                    rows_mut(slot, "userSvtEquipIds")?.retain(|v| *v != 0);
                }
            }
        }
        let mut fragment = battle_components::assemble_native(
            &fragment,
            components,
            q,
            p,
            components.get("authored_encounter_policy"),
            self.source["ordered_calls"] == true,
        )?;
        for slot in rows_mut(&mut fragment["myDeck"], "svts")? {
            if let Some(ids) = grand_refs.remove(&n(slot, "id")?) {
                slot["userSvtEquipIds"] = ids;
            }
        }
        ensure!(grand_refs.is_empty(), "Grand slot lost in assembly");
        let mut after = battle.clone();
        after["battleInfo"]
            .as_object_mut()
            .context("extended info")?
            .extend(fragment.as_object().context("extended assembled")?.clone());
        after["battleInfo"]["viewEnemyInfo"] = json!({});
        if let Some(actors) = allies {
            // Native population rebuilds common actors from myDeck and enemies first.
            let common = rows_mut(&mut after["battleInfo"], "userSvt")?;
            for actor in actors {
                ensure!(
                    !common.iter().any(|r| r["id"] == actor["id"]),
                    "AI ally actor collision"
                );
                common.push(actor.clone());
            }
        }
        let own: BTreeSet<_> = rows(&after["battleInfo"]["myDeck"], "svts")?
            .iter()
            .flat_map(|s| {
                std::iter::once(&s["userSvtId"])
                    .chain(s["userSvtEquipIds"].as_array().into_iter().flatten())
            })
            .filter_map(Value::as_i64)
            .collect();
        if let Some(slots) = components["transform_slots"]
            .as_array()
            .filter(|r| !r.is_empty())
        {
            let mut allocated: BTreeSet<_> = rows(components, "userSvt")?
                .iter()
                .filter_map(|a| a["id"].as_i64())
                .chain(own.iter().copied())
                .collect();
            let mut replacements = BTreeMap::new();
            let mut cursor = 1;
            for actor in rows(components, "userSvt")? {
                let id = n(actor, "id")?;
                if own.contains(&id) {
                    while allocated.contains(&cursor) {
                        cursor += 1;
                    }
                    replacements.insert(id, cursor);
                    allocated.insert(cursor);
                }
            }
            let mut targets = Vec::new();
            let mut projected = Vec::new();
            let mut keys = BTreeSet::new();
            for source in slots {
                let mut slot = source.clone();
                let id = n(source, "userSvtId")?;
                let mapped = *replacements.get(&id).unwrap_or(&id);
                let uid = n(source, "uniqueId")?;
                ensure!(
                    keys.insert((uid, n(source, "index")?))
                        && source["npcId"] == 0
                        && rows(source, "dropInfos")?.is_empty(),
                    "bound transform lookup"
                );
                let target = rows(&after["battleInfo"], "userSvt")?
                    .iter()
                    .find(|a| a["id"] == mapped)
                    .context("common transform actor")?
                    .clone();
                slot["userSvtId"] = json!(mapped);
                projected.push(slot);
                if !targets.contains(&target) {
                    targets.push(target);
                }
            }
            after["battleInfo"]["transformDeck"] =
                json!({"svts":projected,"userEquipId":0,"waveSvts":[]});
            after["battleInfo"]["transformUserSvt"] = json!(targets);
        }
        after["questId"] = json!(q);
        after["questPhase"] = json!(p);
        after["eventId"] = json!(event(master, q)?);
        after["friendshipEventId"] = json!(0);
        after["campaignEventIds"] = json!([]);
        after["questFlag"] = if self.group()? == "main-interlude" {
            self.source["formation"]["effective_flag"].clone()
        } else {
            self.core.ap["effective_AP_flag"].clone()
        };
        Ok(after)
    }
    pub(super) fn formation_pin(&self, battle: &Value, tables: &Value) -> Result<Value> {
        let info = &battle["battleInfo"];
        let ids: BTreeSet<_> = rows(&info["myDeck"], "svts")?
            .iter()
            .flat_map(|s| {
                std::iter::once(&s["userSvtId"])
                    .chain(s["userSvtEquipIds"].as_array().into_iter().flatten())
            })
            .filter_map(Value::as_i64)
            .collect();
        let mut fragment = json!({"myDeck":info["myDeck"],"userEquipId":info["userEquipId"],"userSvt":rows(info,"userSvt")?.iter().filter(|a|a["id"].as_i64().is_some_and(|id|ids.contains(&id))).collect::<Vec<_>>()});
        if let Some(actors) = info["aiNpcUserSvt"].as_array().filter(|a| !a.is_empty()) {
            for actor in actors {
                let id = n(actor, "id")?;
                let mut common = rows(info, "userSvt")?.iter().filter(|a| a["id"] == id);
                ensure!(
                    !ids.contains(&id) && common.next() == Some(actor) && common.next().is_none(),
                    "AI ally common actor changed"
                );
            }
            fragment["aiNpcUserSvt"] = info["aiNpcUserSvt"].clone();
            fragment["aiNpcDeck"] = info["aiNpcDeck"].clone();
        }
        let mut pin = json!({"source_definition_sha256":self.source["source_definition_sha256"],"fragment_sha256":hash(&fragment)?});
        if matches!(self.group()?, "post-russia" | "servant")
            && !rows(tables, "userSvtGrand")?.is_empty()
        {
            let owned: Vec<_> = rows(tables, "userSvt")?
                .iter()
                .filter(|a| a["id"].as_i64().is_some_and(|id| ids.contains(&id)))
                .collect();
            pin["grand_sources_sha256"] = json!(hash(&json!([
                tables["userSvtGrand"],
                tables["userClassBoardSquare"],
                owned
            ]))?);
        }
        Ok(pin)
    }
}

#[cfg(test)]
mod paired_tests {
    use super::*;
    #[test]
    fn pair_is_exact_and_phase_local() -> Result<()> {
        let f = json!({"mode":"selected-support-only","source":{"isNpcOnly":true},"definitions":[{"type":10,"rangeType":1,"targetVals":[2]}]});
        let mut m = json!({"npcFollower":[
            {"questId":5,"questPhase":1,"flag":0,"leaderSvtId":10,"openedAt":1,"closedAt":9,"npcScript":"{}"},
            {"questId":5,"questPhase":1,"flag":0,"leaderSvtId":11,"openedAt":1,"closedAt":9,"npcScript":"{}"}
        ]});
        let lead = m["npcFollower"][0].clone();
        assert_eq!(
            paired_guest(&m, (5, 1), &lead, &f, 2)?.context("guest")?["leaderSvtId"],
            11
        );
        assert!(paired_guest(&m, (5, 1), &lead, &f, 10).is_err());
        m["npcFollower"][1]["questPhase"] = json!(2);
        assert!(paired_guest(&m, (5, 1), &lead, &f, 2).is_err());
        Ok(())
    }
}
