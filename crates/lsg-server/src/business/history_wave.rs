//! Opt-in offline compiler. Never infer upstream absence from a cache miss.
use super::*;

#[derive(Deserialize)]
pub struct Opponent {
    pub actor: Value,
    pub slot: Value,
}

#[derive(Deserialize)]
pub struct WaveInput {
    pub status: String,
    pub quest: Value,
    pub phase: Value,
    pub scripts: Vec<String>,
}

/// Assemble only the definition reproduced from trusted metadata and roster.
/// Keep the audit digest outside of the native battle payload.
pub fn assemble(
    input: &WaveInput,
    roster: &BTreeMap<i64, Opponent>,
    definition: &Value,
    party: &Value,
) -> Result<Value> {
    ensure!(
        synthesize(input, roster)? == *definition,
        "fallback definition differs from the approved inputs"
    );
    battle_components::populate_ordinary(party, definition, &input.quest)
}

/// Templates must come from an audited local class -> ordinary opponent index.
/// Unknown/masked class hints are retained for review, never silently substituted.
pub fn synthesize(input: &WaveInput, roster: &BTreeMap<i64, Opponent>) -> Result<Value> {
    ensure!(input.status == "missing_upstream", "unconfirmed wave gap");
    let q = &input.quest;
    let p = &input.phase;
    let id = q["id"].as_i64().context("quest id")?;
    let phase = p["phase"].as_i64().context("phase")?;
    ensure!(
        id > 0 && phase > 0 && p["questId"] == id,
        "invalid phase binding"
    );
    let kind = q["type"].as_i64().context("quest type")?;
    ensure!(matches!(kind, 1 | 2 | 5), "unsupported quest type");
    let name = q["name"].as_str().context("title")?;
    let level = q["recommendLv"].as_str().context("level")?;
    let lv = match level {
        "EX" => 100,
        _ => level.trim_end_matches(['+', '★']).parse::<i64>()?,
    };
    ensure!((1..=120).contains(&lv), "invalid level");
    let classes: Vec<i64> = serde_json::from_value(p["classIds"].clone())?;
    ensure!(
        !classes.is_empty() && classes.len() <= 9,
        "invalid class list"
    );
    let boss = [
        "Boss",
        "Challenge",
        "Boss alternate",
        "Boss localized",
        "Challenge alternate",
    ]
    .iter()
    .any(|key| {
        let text = crate::byo::display(key);
        !text.is_empty()
            && (matches!(*key, "Boss" | "Challenge") || text != *key)
            && name.contains(text)
    });
    let desired = if boss {
        1
    } else if kind == 5 && input.scripts.is_empty() {
        3
    } else {
        2
    };
    let waves = desired.max(classes.len().div_ceil(3));
    let count = classes.len().max(waves);
    let mut actors = Vec::new();
    let mut decks = Vec::new();
    let mut stages = Vec::new();
    for wave in 1..=waves {
        let mut slots = Vec::new();
        for index in (wave - 1) * count / waves..wave * count / waves {
            let class = classes[index % classes.len()];
            ensure!(class > 0, "invalid class");
            let template = roster.get(&class).context("no approved class template")?;
            let mut actor = template.actor.clone();
            let mut slot = template.slot.clone();
            ensure!(
                actor["svtId"].as_i64().is_some_and(|v| v > 0)
                    && actor["aiId"].as_i64().is_some_and(|v| v > 0)
                    && actor["enemyScript"] == json!({})
                    && slot["enemyScript"] == json!({})
                    && actor["equipTargetId1"] == 0
                    && slot["userSvtEquipIds"] == json!([])
                    && slot["userSvtId"] == actor["id"]
                    && slot["userSvtId"].is_i64()
                    && slot["infoScript"] == json!({}),
                "unsafe opponent template"
            );
            let uid = index + 1;
            actor["id"] = json!(uid);
            actor["lv"] = json!(lv);
            actor["hp"] = json!(
                lv * if boss {
                    1500
                } else if wave == waves {
                    600
                } else {
                    300
                }
            );
            actor["atk"] = json!(100 + lv * 80);
            slot["id"] = json!(slots.len() + 1);
            slot["uniqueId"] = json!(uid);
            slot["userSvtId"] = json!(uid);
            slot["npcId"] = json!(1_900_000_000 + uid);
            slot["dropInfos"] = json!([]);
            actors.push(actor);
            slots.push(slot);
        }
        stages.push(json!({"questId":id,"questPhase":phase,"wave":wave,
            "npcDeckIds":[1_900_010_000+wave,1000],"script":{},"stageCutinGroupIds":[],
            "enemyInfo":1,"bgmId":1,"startEffectId":1}));
        decks.push(json!({"svts":slots,"userEquipId":0,"waveSvts":[]}));
    }
    let cost = q["actConsume"].as_u64().context("AP cost")?;
    let bg = p["battleBgId"].as_u64().context("background")?;
    let mut result = json!({"quest_id":id,"phase":phase,"base_cost":cost,"background_id":bg,
        "synthetic_fallback":true,"source":"missing_upstream","name":name,
        "audit":{"version":1,"classes":classes,"type":kind,"level":level,"boss":boss,"scripts":input.scripts},
        "stages":stages,"enemies":actors,"decks":decks});
    result["source_sha"] = json!(digest(&lsg_crypto_codec::json_encode(&result)?));
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_history_wave() -> Result<()> {
        let mut input: WaveInput = serde_json::from_value(json!({
            "status":"missing_upstream","scripts":[],
            "quest":{"id":7,"name":"Training","type":5,"recommendLv":"90+","actConsume":5},
            "phase":{"questId":7,"phase":1,"battleBgId":10,"classIds":[1,2]}
        }))?;
        let roster = [1,2].into_iter().map(|i| (i,Opponent{
            actor:json!({"id":1,"svtId":100+i,"aiId":1,"enemyScript":{},"equipTargetId1":0}),
            slot:json!({"userSvtId":1,"enemyScript":{},"infoScript":{},"userSvtEquipIds":[]})
        })).collect();
        let model = synthesize(&input, &roster)?;
        assert_eq!(model, synthesize(&input, &roster)?);
        assert_eq!(model["synthetic_fallback"], true);
        assert_eq!(model["enemies"][1]["svtId"], 102);
        assert_eq!(model["decks"].as_array().unwrap().len(), 3);
        let party = json!({"battleInfo":{"myDeck":{"svts":[{"userSvtId":1,"uniqueId":5,"userSvtEquipIds":[]}]},
            "userSvt":[{"id":1}],"raidInfo":null,"startRaidInfo":null,"superBossInfo":null}});
        let battle = assemble(&input, &roster, &model, &party)?;
        let info = &battle["battleInfo"];
        assert_eq!(info["enemyDeck"][0]["svts"][0]["uniqueId"], 6);
        assert_eq!(
            info["enemyDeck"][0]["svts"][0]["userSvtId"],
            info["userSvt"][1]["id"]
        );
        assert_ne!(info["userSvt"][1]["id"], 1);
        let mut changed = model.clone();
        changed["decks"][0]["svts"][0]["dropInfos"] = json!([{"id":1}]);
        assert!(assemble(&input, &roster, &changed, &party).is_err());
        input.scripts.push("story".into());
        assert_eq!(
            synthesize(&input, &roster)?["decks"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        input.quest["name"] = json!("Boss");
        assert_eq!(
            synthesize(&input, &roster)?["decks"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        input.status = "catalog_exact".into();
        assert!(synthesize(&input, &roster).is_err());
        input.status = "unverified".into();
        assert!(synthesize(&input, &roster).is_err());
        input.status = "missing_upstream".into();
        input.phase["classIds"] = json!([97]);
        assert!(synthesize(&input, &roster).is_err());
        Ok(())
    }

    #[test]
    fn synthetic_history_clear_once() -> Result<()> {
        use lsg_store::history::{Family, Grant, install};
        let input: WaveInput = serde_json::from_value(json!({
            "status":"missing_upstream","scripts":["story"],
            "quest":{"id":47,"name":"Boss","type":1,"recommendLv":"EX","actConsume":5,"flag":0},
            "phase":{"questId":47,"phase":2,"battleBgId":10,"classIds":[2]}
        }))?;
        let roster = BTreeMap::from([(
            2,
            Opponent {
                actor: json!({"id":7,"svtId":12,"aiId":1,"enemyScript":{},"equipTargetId1":0}),
                slot: json!({"userSvtId":7,"enemyScript":{},"infoScript":{},"userSvtEquipIds":[],"dropInfos":[{"id":1}]}),
            },
        )]);
        let party = json!({"battleInfo":{"myDeck":{"svts":[{"userSvtId":3,"uniqueId":1,"userSvtEquipIds":[]}]},
            "userSvt":[{"id":3}],"raidInfo":null,"startRaidInfo":null,"superBossInfo":null}});
        let definition = synthesize(&input, &roster)?;
        let battle = assemble(&input, &roster, &definition, &party)?;
        assert_eq!(battle["questPhase"], 2);
        assert_eq!(
            battle["battleInfo"]["enemyDeck"][0]["svts"][0]["dropInfos"],
            json!([])
        );
        let quest = battle["questId"].as_i64().context("missing battle quest")?;
        let family = Family {
            id: 1,
            year: 2015,
            events: [1].into(),
            quests: [47].into(),
        };
        let mut db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE counters(k TEXT PRIMARY KEY,v INTEGER NOT NULL)")?;
        let tx = db.transaction()?;
        install(&tx)?;
        let cycle = family.activate(&tx, true)?;
        let grants = [Grant {
            kind: 11,
            object: 2,
            count: 1,
            unique: true,
        }];
        let owned = BTreeSet::new();
        assert_eq!(family.clear(&tx, cycle, quest, &grants, &owned)?, grants);
        assert!(family.clear(&tx, cycle, quest, &grants, &owned).is_err());
        let next = family.reset(&tx, cycle)?;
        assert!(family.clear(&tx, cycle, quest, &grants, &owned).is_err());
        assert!(family.clear(&tx, next, quest, &grants, &owned)?.is_empty());
        tx.commit()?;
        let tx = db.transaction()?;
        assert_eq!(family.progress(&tx)?, [quest]);
        Ok(())
    }
}
