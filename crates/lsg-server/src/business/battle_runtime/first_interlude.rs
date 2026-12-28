//! Two friendship battles on the starting map were excluded by the gate-only
//! compiler. Numeric wave rules use the local pack's NPCs, never foreign text.
use super::*;

const Q: i64 = 91100101;
pub(super) struct Phase {
    pub entry: Value,
    pub proof: Value,
    pub model: battle_extended::Model,
}
struct Spawn {
    npc: i64,
    svt: i64,
    level: i64,
    hp: i64,
    atk: i64,
    drops: &'static [(i64, i64, i64)],
}
fn waves(p: i64) -> Result<Vec<Vec<Spawn>>> {
    // Item ID, quantity, positive observations in 324 / 322 runs.
    Ok(match p {
        1 => vec![
            vec![
                Spawn {
                    npc: 20004,
                    svt: 9930100,
                    level: 10,
                    hp: 2607,
                    atk: 1393,
                    drops: &[
                        (9701200, 1, 19),
                        (1, 10000, 57),
                        (6001, 1, 21),
                        (6516, 1, 16),
                    ],
                },
                Spawn {
                    npc: 20004,
                    svt: 9930100,
                    level: 12,
                    hp: 3027,
                    atk: 1624,
                    drops: &[
                        (9701200, 1, 16),
                        (1, 10000, 65),
                        (6001, 1, 15),
                        (6516, 1, 10),
                    ],
                },
            ],
            vec![
                Spawn {
                    npc: 20004,
                    svt: 9930100,
                    level: 10,
                    hp: 2607,
                    atk: 1393,
                    drops: &[
                        (9701200, 1, 11),
                        (1, 10000, 68),
                        (6001, 1, 14),
                        (6516, 1, 12),
                    ],
                },
                Spawn {
                    npc: 20006,
                    svt: 9930300,
                    level: 12,
                    hp: 2937,
                    atk: 1576,
                    drops: &[
                        (9703200, 1, 15),
                        (1, 10000, 64),
                        (6002, 1, 16),
                        (6516, 1, 10),
                    ],
                },
                Spawn {
                    npc: 20006,
                    svt: 9930300,
                    level: 10,
                    hp: 2530,
                    atk: 1352,
                    drops: &[
                        (9703200, 1, 16),
                        (1, 10000, 69),
                        (6002, 1, 18),
                        (6516, 1, 14),
                    ],
                },
            ],
            vec![
                Spawn {
                    npc: 980078,
                    svt: 300100,
                    level: 32,
                    hp: 67030,
                    atk: 4250,
                    drops: &[(9702300, 1, 72), (6505, 1, 37), (7003, 1, 39)],
                },
                Spawn {
                    npc: 20005,
                    svt: 9930200,
                    level: 14,
                    hp: 3461,
                    atk: 1863,
                    drops: &[
                        (9702200, 1, 15),
                        (1, 10000, 69),
                        (6003, 1, 19),
                        (6516, 1, 7),
                    ],
                },
                Spawn {
                    npc: 20005,
                    svt: 9930200,
                    level: 14,
                    hp: 3461,
                    atk: 1863,
                    drops: &[
                        (9702200, 1, 11),
                        (1, 10000, 55),
                        (6003, 1, 18),
                        (6516, 1, 7),
                    ],
                },
            ],
        ],
        2 => vec![
            vec![
                Spawn {
                    npc: 20006,
                    svt: 9930300,
                    level: 12,
                    hp: 2937,
                    atk: 1576,
                    drops: &[
                        (9703200, 1, 17),
                        (1, 10000, 60),
                        (6002, 1, 11),
                        (6516, 1, 6),
                    ],
                },
                Spawn {
                    npc: 20006,
                    svt: 9930300,
                    level: 12,
                    hp: 2937,
                    atk: 1576,
                    drops: &[
                        (9703200, 1, 14),
                        (1, 10000, 65),
                        (6002, 1, 18),
                        (6516, 1, 10),
                    ],
                },
            ],
            vec![
                Spawn {
                    npc: 20005,
                    svt: 9930200,
                    level: 18,
                    hp: 4269,
                    atk: 2307,
                    drops: &[
                        (9702200, 1, 14),
                        (1, 10000, 57),
                        (6003, 1, 26),
                        (6516, 1, 17),
                    ],
                },
                Spawn {
                    npc: 20005,
                    svt: 9930200,
                    level: 18,
                    hp: 4269,
                    atk: 2307,
                    drops: &[
                        (9702200, 1, 9),
                        (1, 10000, 55),
                        (6003, 1, 21),
                        (6516, 1, 14),
                    ],
                },
                Spawn {
                    npc: 20005,
                    svt: 9930200,
                    level: 18,
                    hp: 4269,
                    atk: 2307,
                    drops: &[
                        (9702200, 1, 16),
                        (1, 10000, 57),
                        (6003, 1, 21),
                        (6516, 1, 15),
                    ],
                },
            ],
            vec![
                Spawn {
                    npc: 20004,
                    svt: 9930100,
                    level: 18,
                    hp: 4227,
                    atk: 2284,
                    drops: &[
                        (9701200, 1, 15),
                        (1, 10000, 59),
                        (6001, 1, 19),
                        (6516, 1, 8),
                    ],
                },
                Spawn {
                    npc: 20004,
                    svt: 9930100,
                    level: 18,
                    hp: 4227,
                    atk: 2284,
                    drops: &[
                        (9701200, 1, 10),
                        (1, 10000, 70),
                        (6001, 1, 21),
                        (6516, 1, 14),
                    ],
                },
                Spawn {
                    npc: 20090,
                    svt: 9933400,
                    level: 30,
                    hp: 109014,
                    atk: 5568,
                    drops: &[
                        (9707400, 1, 10),
                        (1, 30000, 59),
                        (6107, 1, 23),
                        (6507, 1, 16),
                    ],
                },
            ],
        ],
        _ => bail!("unknown friendship phase"),
    })
}

pub(super) fn build(rt: &Runtime, db: &pack::Shared, p: i64) -> Result<Phase> {
    let quests: Value = pack::read(db, "mstQuest", &Q)?;
    let phases: Value = pack::read(db, "mstQuestPhase", &Q)?;
    let quest = &quests[0];
    let phase = phases
        .as_array()
        .context("phase list")?
        .iter()
        .find(|r| r["phase"] == p)
        .context("phase")?;
    ensure!(
        quest["id"] == Q
            && quest["type"] == 3
            && quest["spotId"] == 10001
            && quest["actConsume"] == 10
            && quest["afterClear"] == 1
            && quest["recommendLv"] == "45"
            && phase["questId"] == Q
            && phase["battleBgId"] == 10700
            && phase["isNpcOnly"] == false,
        "friendship source differs"
    );
    let mut names = BTreeSet::from([
        "Bg/10700".to_owned(),
        "Audio/Bgm/BGM_BATTLE_1.cpk.bytes".to_owned(),
        "Audio/Bgm/BGM_BATTLE_3.cpk.bytes".to_owned(),
    ]);
    let mut actors = vec![];
    let mut decks = vec![];
    let mut pools = vec![];
    let mut bindings = vec![];
    let mut stages = vec![];
    let mut pin = Value::Null;
    for (i, wave) in waves(p)?.into_iter().enumerate() {
        let mut slots = vec![];
        for (j, s) in wave.into_iter().enumerate() {
            let (q, step) = match s.npc {
                20004 => (94003402, 2),
                20005 | 20006 => (91100102, 1),
                20090 => (91101801, 2),
                980078 => (91500101, 3),
                _ => bail!("unknown NPC"),
            };
            let donor = rt.catalog.encounter("servant", q, step, 0)?;
            if pin.is_null() {
                pin = donor["source_master_sha256"].clone();
            }
            ensure!(pin == donor["source_master_sha256"], "mixed NPC sources");
            let c = &donor["definition"]["components"];
            let mut slot = rows(c, "enemyDeck")?
                .iter()
                .flat_map(|d| d["svts"].as_array().into_iter().flatten())
                .find(|r| r["npcId"] == s.npc)
                .context("missing local NPC")?
                .clone();
            let mut actor = rows(c, "userSvt")?
                .iter()
                .find(|r| r["id"] == slot["userSvtId"] && r["svtId"] == s.svt)
                .context("NPC actor mismatch")?
                .clone();
            names.insert(format!("Servants/{}", s.svt));
            let id = actors.len() + 1;
            let role = match s.npc {
                980078 => 3,
                20090 => 2,
                _ => 1,
            };
            let script = if role == 1 {
                json!({})
            } else {
                json!({"appear":1})
            };
            actor["id"] = json!(id);
            actor["lv"] = json!(s.level);
            actor["atk"] = json!(s.atk);
            actor["hp"] = json!(s.hp);
            actor["enemyScript"] = script.clone();
            actors.push(actor);
            slot["id"] = json!(j + 1);
            slot["roleType"] = json!(role);
            slot["uniqueId"] = json!(id);
            slot["userSvtId"] = json!(id);
            slot["enemyScript"] = script;
            slot["infoScript"] = json!({});
            slot["dropInfos"] = json!([]);
            slots.push(slot);
            let loc = json!(["enemyDeck", i, j]);
            let outcomes=s.drops.iter().map(|&(item,num,count)|json!({
                "type":if item>=9700000{"servant"}else{"item"},"object_id":item,"quantity":num,
                "observation":{"mode":"empirical-binary-count","runs":if p==1{324}else{322},"weight":count}
            })).collect::<Vec<_>>();
            pools.push(
                json!({"wave":i+1,"role":"enemy","npc_id":s.npc,"locator":loc,"outcomes":outcomes}),
            );
            bindings.push(json!({"locator":loc,"npc_id":s.npc,"deck_id":j+1}));
        }
        decks.push(json!({"svts":slots,"userEquipId":0,"waveSvts":[]}));
        stages.push(json!({"wave":i+1,"questId":Q,"questPhase":p,"bgmId":if i==2{3}else{1},"startEffectId":if i==2{2}else{1}}));
    }
    let hash = |v: &Value| -> Result<String> { Ok(digest(&lsg_crypto_codec::json_encode(v)?)) };
    let source = hash(&json!([quest, phase, actors, decks, pools]))?;
    let definition = json!({"quest_id":Q,"phase":p,"base_cost":10,"background_id":10700,"stages":stages,"enemies":actors,"decks":decks,"source_sha":source,"enemy_hash":source});
    let proof = json!({"kind":"servant","key":[Q,p],"source_master_sha256":pin,"definition_source_sha256":source,"checks":rt.resource_checks(&names)?});
    let entry = json!({"kind":"servant","key":[Q,p],"source_master_sha256":pin,"definition":definition,"quest":quest,"phase":phase,"nice":{"id":Q,"phase":p,"type":"friendship","bond":phase["friendshipExp"],"exp":phase["playerExp"],"warId":100,"flags":[],"enemyHash":source,"recommendLv":"45","consume":10,"stages":stages}});
    let def = hash(&definition)?;
    let mut policy = json!({"version":battle_role_drops::VERSION,"master_sha256":pin,"definition_sha256":def,"enemy_hash":source,"quest_id":Q,"phase":p,"pools":pools});
    policy["sha256"] = json!(hash(&policy)?);
    let mut ap = json!({"version":"quest-phase-AP-candidate-v2","quest_id":Q,"phase":p,"source_sha256":source,"master_flag":quest["flag"],"base_cost":10,"effective_AP_flag":quest["flag"],"consume_at":"setup","consumption":{"type":1,"base_cost":10,"effective_cost":10,"source":"mstQuest"}});
    ap["policy_sha256"] = json!(hash(&ap)?);
    let compiled = json!({"group":"servant","key":[Q,p],"enemy_select":0,"source_master_sha256":pin,"source_definition_sha256":def,"mechanism":"offline-map-friendship-v1","policy_json":String::from_utf8(lsg_crypto_codec::json_encode(&policy)?)?,"bindings":bindings,"narrative_links":[],"AP_policy":ap,
        "QP_policy":{"original_qp":9800,"estimated_not_server_exact":true,"category":"friendship","recommended_level":45,"offline_rule":"user-ordinary-level-formula","official_server_rule_claimed":false},
        "formation":{"definitions":[],"source":{"isNpcOnly":false,"event_deck_flag_0x1000000":false}},
        "native_binding":{"quest_id":Q,"phase":p,"requested_deck_no":0,"initial_deck_no":0,"source_sha256":def}});
    let core =
        battle_main::Model::extended(&compiled, &entry, pin.as_str().context("master pin")?)?;
    Ok(Phase {
        entry,
        proof,
        model: battle_extended::Model {
            core,
            source: compiled,
        },
    })
}
