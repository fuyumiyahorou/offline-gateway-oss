//! Map interludes absent from gate-only packs. Compile only on demand.
//! Numeric rules are keyed by the original quest, phase and map. The user
//! supplies the master, native slot/actor schema, localized names and assets.
//! Numeric observations: Atlas Academy public JP quest endpoint, grouped by
//! stage and NPC. The two 91201001/3 selections follow ascending deck IDs
//! (hashes 1_0826_153f00d and 1_0827_26fba8c). No runtime network lookup.
//! Other two-branch packs already bind selection 0. Preserve their existing
//! default and supply only the missing alternative.
//! Each profile is a numeric delta from local NPC 20004. Unit indices are
//! zero-based. For waves, the fields are BGM id, audio file number, entry
//! effect and units. Drop counts above runs must be whole multiples.
//! QP is the existing offline estimate, not an official reward table.
use super::*;
use first_interlude::Phase;
use std::sync::OnceLock;

const RULES: &str = include_str!("phases.rules");
const PROFILES: &str = include_str!("profiles.rules");
type Key = (i64, i64, i64);
type Prepared = OnceLock<Result<Phase, String>>;

#[derive(Default)]
pub(super) struct Maps {
    db: Option<pack::Shared>,
    pending: BTreeMap<Key, (&'static str, Prepared)>,
}

fn coordinate(line: &str) -> Result<Key> {
    let mut fields = line.trim_start_matches('[').split(',');
    Ok((
        fields.next().context("quest")?.parse()?,
        fields.next().context("phase")?.parse()?,
        fields.next().context("enemy selection")?.parse()?,
    ))
}
impl Maps {
    pub(super) fn register(
        &mut self,
        db: &pack::Shared,
        catalog: &battle_catalog::Catalog,
    ) -> Result<()> {
        self.db = Some(db.clone());
        for line in RULES.lines() {
            let (q, p, variant) = coordinate(line)?;
            if catalog.encounter("servant", q, p, variant).is_err() {
                ensure!(
                    self.pending
                        .insert((q, p, variant), (line, OnceLock::new()))
                        .is_none(),
                    "duplicate map phase"
                );
            }
        }
        Ok(())
    }
    pub(super) fn quests(&self) -> impl Iterator<Item = i64> + '_ {
        self.pending.keys().map(|k| k.0)
    }
    pub(super) fn evict(&mut self) {
        for (_, cell) in self.pending.values_mut() {
            cell.take();
        }
    }
    pub(super) fn get<'a>(&'a self, rt: &Runtime, key: Key) -> Option<&'a Phase> {
        let (line, cell) = self.pending.get(&key)?;
        let db = self.db.as_ref()?;
        cell.get_or_init(|| {
            build(rt, db, line).map_err(|err| {
                eprintln!("map phase {key:?}: {err:#}");
                err.to_string()
            })
        })
        .as_ref()
        .ok()
    }
}

// [deck, position, unique id, npc, role, profile, level, hp, atk, mechanics, observations]
// Observations are [gift type, item, quantity, runs, observed count].
#[derive(Deserialize)]
struct Unit(
    u8,
    i64,
    i64,
    i64,
    i64,
    usize,
    i64,
    i64,
    i64,
    Value,
    Vec<[i64; 5]>,
);
#[derive(Deserialize)]
struct Wave(i64, i64, i64, Vec<Unit>);
#[derive(Deserialize)]
// Quest, phase, enemy selection, war, spot, background, AP, level, NPC flag, waves.
struct Rule(i64, i64, i64, i64, i64, i64, i64, i64, i64, Vec<Wave>);

fn hash(v: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(v)?))
}
fn observation([kind, id, qty, runs, count]: [i64; 5]) -> Result<Value> {
    ensure!(
        matches!(kind, 1 | 2) && id > 0 && qty > 0 && runs > 0 && count >= 0,
        "invalid drop observation"
    );
    let model = if count > runs {
        ensure!(
            count % runs == 0 && count / runs <= 64,
            "non-integral multi-drop"
        );
        json!({"mode":"empirical-constant-count","copies":count/runs})
    } else {
        json!({"mode":"empirical-binary-count","runs":runs,"weight":count})
    };
    Ok(
        json!({"type":if kind==1{"servant"}else{"item"},"object_id":id,"quantity":qty,"observation":model}),
    )
}

fn build(rt: &Runtime, db: &pack::Shared, line: &str) -> Result<Phase> {
    let Rule(q, p, variant, war, spot, bg, cost, level, npc_only, waves) =
        serde_json::from_str(line)?;
    let mission = (q, p, variant) == (91800101, 1, 0);
    let alternate = matches!((q, p, variant), (91103301 | 91703201, 1, 1));
    let quests: Vec<Value> = pack::read(db, "mstQuest", &q)?;
    let phases: Vec<Value> = pack::read(db, "mstQuestPhase", &q)?;
    let spots: Vec<Value> = pack::read(db, "mstSpot", &spot)?;
    let quest = quests.first().context("map quest")?;
    let phase = phases
        .iter()
        .find(|r| r["phase"] == p)
        .context("map phase")?;
    ensure!(
        quest["id"] == q
            && quest["type"] == if mission { 5 } else { 3 }
            && quest["spotId"] == spot
            && spots.iter().any(|r| r["id"] == spot && r["warId"] == war)
            && quest["actConsume"] == cost
            && quest["consumeType"] == 1
            && quest["afterClear"] == if mission { 3 } else { 1 }
            && quest["flag"] == if mission { 274878038048_i64 } else { 0 }
            && quest["recommendLv"]
                .as_str()
                .and_then(|s| s.parse::<i64>().ok())
                == Some(level)
            && phase["questId"] == q
            && phase["battleBgId"] == bg
            && phase["isNpcOnly"] == (npc_only == 1)
            && (if mission {
                phase["script"]["overwriteLimitCountSvtIds"] == json!([800100])
                    && phase["script"]["overwriteLimitCounts"] == json!([17])
            } else if alternate && q == 91103301 {
                phase["script"] == json!({"useEventDeckNo":94073104})
            } else {
                phase["script"] == json!({})
            })
            && !waves.is_empty(),
        "map master mismatch"
    );
    // Reuse the native field defaults of the same template as the first interlude.
    let donor = rt.catalog.encounter("servant", 94003402, 2, 0)?;
    let pin = donor["source_master_sha256"]
        .as_str()
        .context("master pin")?;
    let c = &donor["definition"]["components"];
    let template = rows(c, "enemyDeck")?
        .iter()
        .flat_map(|d| d["svts"].as_array().into_iter().flatten())
        .find(|s| s["npcId"] == 20004)
        .context("local slot schema")?;
    let base = rows(c, "userSvt")?
        .iter()
        .find(|s| s["id"] == template["userSvtId"] && s["svtId"] == 9930100)
        .context("local actor schema")?;
    let mut names = BTreeSet::from([format!("Bg/{bg}")]);
    let (mut actors, mut decks, mut shifts, mut transforms) = (vec![], vec![], vec![], vec![]);
    let (mut stages, mut pools, mut bindings) = (vec![], vec![], vec![]);
    for (i, Wave(bgm, track, effect, units)) in waves.into_iter().enumerate() {
        names.insert(format!("Audio/Bgm/BGM_BATTLE_{track}.cpk.bytes"));
        stages.push(
            json!({"wave":i+1,"questId":q,"questPhase":p,"bgmId":bgm,"startEffectId":effect}),
        );
        let (mut front, mut reserve) = (vec![], vec![]);
        for Unit(deck, pos, uid, npc, role, profile, lv, hp, atk, script, drops) in units {
            let mut actor = base.clone();
            let patch: Map<String, Value> =
                serde_json::from_str(PROFILES.lines().nth(profile).context("actor profile")?)?;
            actor.as_object_mut().context("actor object")?.extend(patch);
            let svt = actor["svtId"].as_i64().context("map actor")?;
            let local: Vec<Value> = pack::read(db, "mstSvt", &svt)?;
            let label = local
                .iter()
                .find(|r| r["id"] == svt)
                .and_then(|r| r["name"].as_str())
                .context("local actor name")?;
            // Shared models follow the existing daily and event resource proofs.
            let asset = match svt {
                9933720 | 9933730 => 9933700,
                9932613 => 9932610,
                9100114 => 9940270,
                _ => svt,
            };
            names.insert(format!("Servants/{asset}"));
            let id = actors.len() + 1;
            actor["id"] = json!(id);
            actor["lv"] = json!(lv);
            actor["hp"] = json!(hp);
            actor["atk"] = json!(atk);
            actor["enemyScript"] = script.clone();
            actors.push(actor);
            let mut slot = template.clone();
            slot["name"] = json!(label);
            slot["npcId"] = json!(npc);
            slot["id"] = json!(pos);
            slot["roleType"] = json!(role);
            slot["uniqueId"] = json!(uid);
            slot["userSvtId"] = json!(id);
            slot["enemyScript"] = script;
            slot["infoScript"] = json!({});
            slot["dropInfos"] = json!([]);
            let (locator, kind) = match deck {
                0 => {
                    front.push(slot);
                    (json!(["enemyDeck", i, front.len() - 1]), "enemy")
                }
                1 => {
                    reserve.push(slot);
                    (
                        json!(["shiftDeck", shifts.len(), reserve.len() - 1]),
                        "shift",
                    )
                }
                2 => {
                    ensure!(npc == 0 && drops.is_empty(), "invalid transform");
                    slot["index"] = json!(0);
                    transforms.push(slot);
                    continue;
                }
                _ => bail!("map deck kind"),
            };
            let outcomes = drops
                .into_iter()
                .map(observation)
                .collect::<Result<Vec<_>>>()?;
            pools.push(
                json!({"wave":i+1,"role":kind,"npc_id":npc,"locator":locator,"outcomes":outcomes}),
            );
            bindings.push(json!({"locator":locator,"npc_id":npc,"deck_id":pos}));
        }
        ensure!(!front.is_empty(), "empty map wave");
        decks.push(json!({"svts":front,"userEquipId":0,"waveSvts":[]}));
        if !reserve.is_empty() {
            shifts.push(json!({"svts":reserve,"userEquipId":0,"waveSvts":[]}));
        }
    }
    let mut components = json!({"version":"native-enemy-shift-call-components-v1","quest_id":q,"phase":p,
       "userSvt":actors,"enemyDeck":decks,"shiftDeck":shifts,"callDeck":[],"transform_slots":transforms,
       "original_scripts_preserved":true,"drop_assignment_enabled":false,"quest_admission_enabled":false});
    components["policy_sha256"] = json!(hash(&components)?);
    let source = hash(&json!([quest, phase, components, stages, pools]))?;
    let definition = json!({"quest_id":q,"phase":p,"base_cost":cost,"background_id":bg,"stages":stages,
       "components":components,"source_sha":source,"enemy_hash":source});
    let proof = json!({"kind":"servant","key":[q,p],"enemy_select":variant,"source_master_sha256":pin,"definition_source_sha256":source,"checks":rt.resource_checks(&names)?});
    let mut entry = json!({"kind":"servant","key":[q,p],"enemy_select":variant,"source_master_sha256":pin,"definition":definition,
        "quest":quest,"phase":phase,"nice":{"id":q,"phase":p,"type":"friendship","bond":phase["friendshipExp"],
        "exp":phase["playerExp"],"warId":war,"flags":[],"enemyHash":source,"recommendLv":quest["recommendLv"],"consume":cost,"stages":stages}});
    let def = hash(&definition)?;
    let mut policy = json!({"version":battle_role_drops::VERSION,"master_sha256":pin,"definition_sha256":def,"enemy_hash":source,"quest_id":q,"phase":p,"pools":pools});
    policy["sha256"] = json!(hash(&policy)?);
    let mut ap = json!({"version":"quest-phase-AP-candidate-v2","quest_id":q,"phase":p,"source_sha256":source,"master_flag":quest["flag"],
       "base_cost":cost,"effective_AP_flag":quest["flag"],"consume_at":"setup","consumption":{"type":1,"base_cost":cost,"effective_cost":cost,"source":"mstQuest"}});
    if mission {
        let details: Vec<Value> = pack::read(db, "mstQuestPhaseDetail", &q)?;
        let release: Vec<Value> = pack::read(db, "mstQuestRelease", &q)?;
        ensure!(
            details.len() == 1
                && details[0]["phase"] == p
                && details[0]["actConsume"] == cost
                && details[0]["consumeType"] == 1
                && details[0]["flag"] == 274877906976_i64
                && release.len() == 1
                && release[0]["type"] == 1
                && release[0]["targetId"] == 4000529,
            "mission AP or prerequisite mismatch"
        );
        ap["effective_AP_flag"] = details[0]["flag"].clone();
        ap["consumption"]["source"] = json!("mstQuestPhaseDetail");
        entry["nice"]["type"] = json!("event");
        entry["nice"]["flags"] = json!(["dropFirstTimeOnly", "noDisplayRemain", "notRetrievable"]);
    }
    ap["policy_sha256"] = json!(hash(&ap)?);
    let mut compiled = json!({"group":"servant","key":[q,p],"enemy_select":variant,"source_master_sha256":pin,
        "source_definition_sha256":def,"mechanism":"offline-map-friendship-v1","policy_json":String::from_utf8(lsg_crypto_codec::json_encode(&policy)?)?,
        "bindings":bindings,"narrative_links":[],"AP_policy":ap,
        "QP_policy":{"original_qp":level*2000+8000,"estimated_not_server_exact":true,"category":"friendship","recommended_level":level,
           "offline_rule":"user-ordinary-level-formula","official_server_rule_claimed":false},
        "formation":{"mode":"owned","definitions":[],"source":{"isNpcOnly":npc_only==1,"event_deck_flag_0x1000000":false}},
        "native_binding":{"quest_id":q,"phase":p,"requested_deck_no":0,"initial_deck_no":0,"source_sha256":def}});
    if alternate {
        // Keep the default branch's pinned AP, lineup and event deck. Its
        // enemy definition and reward policy must never leak to this branch.
        let original = rt
            .extended_battles
            .as_ref()
            .and_then(|c| c.model(q, p, 0))
            .context("default choice")?;
        let existing = rt.catalog.encounter("servant", q, p, 0)?;
        ensure!(
            existing["source_master_sha256"] == pin
                && existing["phase"] == *phase
                && original.core.ap["base_cost"] == cost,
            "default choice master differs"
        );
        compiled["formation"] = original.source["formation"].clone();
        compiled["native_binding"] = original.source["native_binding"].clone();
        compiled["native_binding"]["source_sha256"] = json!(def);
        compiled["QP_policy"] = original.source["QP_policy"].clone();
        compiled["QP_policy"]["source_sha256"] = json!(source);
        compiled["AP_policy"] = original.core.ap.clone();
        compiled["AP_policy"]["source_sha256"] = json!(source);
        compiled["AP_policy"]
            .as_object_mut()
            .context("choice AP")?
            .remove("policy_sha256");
        compiled["AP_policy"]["policy_sha256"] = json!(hash(&compiled["AP_policy"])?);
    }
    if mission {
        // The two companion missions share their front-row and duplicate
        // restrictions. Use only the local definitions, never the other AI.
        let sibling = rt
            .extended_battles
            .as_ref()
            .and_then(|c| c.model(91800102, 1, 0))
            .context("paired mission source")?;
        let restrictions = rows(&sibling.source["formation"], "definitions")?;
        ensure!(
            restrictions.len() == 2
                && [(91000160, 8, 0), (91000161, 15, 1)]
                    .iter()
                    .all(
                        |&(id, kind, range)| restrictions.iter().any(|r| r["id"] == id
                            && r["type"] == kind
                            && r["rangeType"] == range
                            && r["targetVals"] == json!([800100]))
                    ),
            "mission restrictions differ"
        );
        compiled["formation"]["definitions"] = json!(restrictions);
        compiled["mechanism"] = json!("offline-map-mission-v1");
        compiled["QP_policy"]["category"] = json!("main");
        // The local stage references field 809410. Action 94093333 ends the
        // fight independently of survival. No defeat or turn-only shortcut.
        let mut result = json!({"version":"offline-c3-client-reported-scripted-result-v2","quest_id":q,"phase":p,"wave_count":1,"source_sha256":source,
            "defeat_clear":false,"turn_wins":[],"client_reported_scripted_ends":[{"wave":1,"aiId":809410,"aiActId":94093333,"type":92}]});
        result["sha256"] = json!(hash(&result)?);
        compiled["result_policy"] = result;
    }
    let core = battle_main::Model::extended(&compiled, &entry, pin)?;
    Ok(Phase {
        entry,
        proof,
        model: battle_extended::Model {
            core,
            source: compiled,
        },
    })
}

#[test]
fn map_rule_coverage() -> Result<()> {
    let mut keys = BTreeSet::new();
    let profiles = PROFILES
        .lines()
        .map(serde_json::from_str::<Map<String, Value>>)
        .collect::<Result<Vec<_>, _>>()?;
    for line in RULES.lines() {
        let Rule(q, p, variant, _, _, _, cost, _, npc, waves) = serde_json::from_str(line)?;
        ensure!(
            keys.insert((q, p, variant))
                && coordinate(line)? == (q, p, variant)
                && cost > 0
                && matches!(npc, 0 | 1)
                && !waves.is_empty(),
            "invalid map key"
        );
        for Wave(_, _, _, units) in waves {
            ensure!(units.iter().any(|u| u.0 == 0), "missing enemy");
            for unit in units {
                ensure!(
                    unit.5 < profiles.len() && unit.7 > 0 && unit.9.is_object(),
                    "map actor"
                );
                for drop in unit.10 {
                    observation(drop)?;
                }
            }
        }
    }
    assert_eq!(keys.len(), 255);
    for q in [91103301, 91703201] {
        assert!(keys.contains(&(q, 1, 1)));
        assert!(!keys.contains(&(q, 1, 0)));
    }
    assert!(keys.contains(&(91201001, 3, 1)));
    assert!(!keys.contains(&(91201001, 3, 2)));
    for key in [
        (91700701, 1),
        (91700702, 1),
        (91700702, 2),
        (91700702, 3),
        (91300301, 1),
    ] {
        assert!(keys.contains(&(key.0, key.1, 0)));
    }
    assert!(!keys.contains(&(91102901, 3, 0)));
    Ok(())
}
