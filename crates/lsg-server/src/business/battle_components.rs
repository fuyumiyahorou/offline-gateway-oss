//! Native actor and wave assembly; admission, drop assignment and settlement
//! are separate steps. Preserves script-bound enemy NPC and unique identities.
use super::*;
const DECKS: [&str; 3] = ["enemyDeck", "shiftDeck", "callDeck"];
fn int(row: &Value, name: &str) -> Result<i64> {
    row[name]
        .as_i64()
        .with_context(|| format!("integer battle {name} required"))
}
fn sealed(value: &Value, field: &str) -> Result<bool> {
    let mut body = value
        .as_object()
        .context("sealed component object")?
        .clone();
    body.remove(field);
    Ok(value[field].as_str()
        == Some(&digest(&lsg_crypto_codec::json_encode(&Value::Object(
            body,
        ))?)))
}
fn authored(enemies: &Value, policy: &Value, quest: i64, phase: i64) -> Result<()> {
    let pin = match (quest, phase) {
        (4000707, 2) => "d88fa070aaf76a51181ac0d1c51c1b97cee90168feb2f6d6f40270f3bcb566fb",
        (4000720, 2) => "dcdabac57387addd6db112dc5a1e63ad204dc3c157ad52b98e58e971ef5fb5d7",
        _ => bail!("unreviewed authored encounter"),
    };
    ensure!(
        policy == &enemies["authored_encounter_policy"]
            && sealed(policy, "sha256")?
            && policy["version"] == "offline-c3-authored-simplified-finale-v1"
            && policy["key"] == json!([quest, phase])
            && policy["source_battle_sha256"] == pin,
        "authored finale policy differs"
    );
    ensure!(
        enemies["original_scripts_preserved"] == false
            && rows(enemies, "shiftDeck")?.is_empty()
            && rows(enemies, "callDeck")?.is_empty()
            && rows(enemies, "enemyDeck")?.len() == 1
            && rows(&enemies["enemyDeck"][0], "svts")?.len() == 1
            && rows(enemies, "userSvt")?.len() == 1,
        "authored finale requires one present opponent"
    );
    let slot = &enemies["enemyDeck"][0]["svts"][0];
    let actor = &enemies["userSvt"][0];
    ensure!(
        slot["npcId"] == policy["synthetic_npc_id"]
            && slot["npcId"] == 1900000000 + quest % 10000
            && slot["userSvtId"] == actor["id"]
            && slot["enemyScript"] == json!({})
            && actor["enemyScript"] == json!({})
            && actor["hp"] == policy["hp"]
            && actor["hp"] == 2000000
            && actor["atk"] == policy["atk"]
            && actor["atk"] == 20000
            && actor["svtId"] == 9946950
            && actor["aiId"] == 105001
            && actor["treasureDeviceId"] == 0
            && actor["treasureDeviceLv"] == 0
            && (1..=3)
                .all(|i| actor[format!("skillId{i}")] == 0 && actor[format!("skillLv{i}")] == 0)
            && [
                "classPassive",
                "addPassive",
                "appendPassiveSkillIds",
                "appendPassiveSkillLvs"
            ]
            .iter()
            .all(|k| actor[*k] == json!([]))
            && slot["dropInfos"] == json!([]),
        "authored opponent differs from reviewed policy"
    );
    Ok(())
}
fn actor_mapping(actors: &[Value], own: &BTreeSet<i64>) -> Result<BTreeMap<i64, i64>> {
    let mut enemy = BTreeSet::new();
    for actor in actors {
        ensure!(
            enemy.insert(int(actor, "id")?),
            "duplicate enemy actor identity"
        );
    }
    let collisions: BTreeSet<_> = enemy.intersection(own).copied().collect();
    if !collisions.is_empty() {
        ensure!(
            actors
                .iter()
                .all(|a| a.get("equipTargetId1").is_none_or(|v| *v == 0)),
            "enemy equipment remapping unsupported"
        );
    }
    let mut allocated: BTreeSet<_> = enemy.union(own).copied().collect();
    let mut result = BTreeMap::new();
    let mut cursor = 1;
    for actor in actors {
        let id = int(actor, "id")?;
        if collisions.contains(&id) {
            while allocated.contains(&cursor) {
                cursor += 1;
            }
            ensure!(cursor <= i32::MAX as i64, "enemy actor space exhausted");
            result.insert(id, cursor);
            allocated.insert(cursor);
        }
    }
    Ok(result)
}

/// Ordinary/daily population preserves the native template and numbers enemy
/// slots after the selected party. Resource availability is checked at load.
pub fn populate_ordinary(template: &Value, definition: &Value, quest: &Value) -> Result<Value> {
    let mut battle = template.clone();
    let info = &mut battle["battleInfo"];
    let mut own_ids = BTreeSet::new();
    let mut party_unique = BTreeSet::new();
    for slot in rows(&info["myDeck"], "svts")? {
        own_ids.insert(int(slot, "userSvtId")?);
        party_unique.insert(int(slot, "uniqueId")?);
        for id in rows(slot, "userSvtEquipIds")? {
            own_ids.insert(id.as_i64().context("party equipment identity")?);
        }
    }
    let own: Vec<_> = rows(info, "userSvt")?
        .iter()
        .filter(|a| a["id"].as_i64().is_some_and(|id| own_ids.contains(&id)))
        .cloned()
        .collect();
    let mut enemies = rows(definition, "enemies")?.clone();
    let mapping = actor_mapping(&enemies, &own_ids)?;
    for actor in &mut enemies {
        if let Some(id) = mapping.get(&int(actor, "id")?) {
            actor["id"] = json!(id);
        }
    }
    info["userSvt"] = json!(own.into_iter().chain(enemies).collect::<Vec<_>>());
    info["enemyDeck"] = definition["decks"].clone();
    let mut next = party_unique
        .last()
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .context("enemy unique ID exhausted")?;
    for deck in rows_mut(info, "enemyDeck")? {
        for slot in rows_mut(deck, "svts")? {
            if let Some(id) = mapping.get(&int(slot, "userSvtId")?) {
                slot["userSvtId"] = json!(id);
            }
            slot["uniqueId"] = json!(next);
            next = next.checked_add(1).context("enemy unique ID exhausted")?;
        }
    }
    info["viewEnemyInfo"] = json!({});
    for field in ["raidInfo", "startRaidInfo", "superBossInfo"] {
        let value = info.get(field).context("native raid template field")?;
        ensure!(
            match value {
                Value::Null => true,
                Value::Array(a) => a.is_empty(),
                Value::Object(o) => o.is_empty(),
                _ => false,
            },
            "shared Raid template is not allowed"
        );
    }
    battle["questId"] = definition["quest_id"].clone();
    battle["questPhase"] = definition["phase"].clone();
    battle["eventId"] = json!(0);
    battle["friendshipEventId"] = json!(0);
    battle["campaignEventIds"] = json!([]);
    battle["questFlag"] = quest["flag"].clone();
    Ok(battle)
}

pub fn assemble_native(
    party: &Value,
    enemies: &Value,
    quest: i64,
    phase: i64,
    policy: Option<&Value>,
    ordered_calls: bool,
) -> Result<Value> {
    let mut view = party.clone();
    let mut zeros = BTreeMap::new();
    let mut positions = BTreeSet::new();
    for slot in rows_mut(&mut view["myDeck"], "svts")? {
        let id = int(slot, "id")?;
        ensure!(positions.insert(id), "duplicate native party slot ID");
        let refs = rows(slot, "userSvtEquipIds")?;
        ensure!(
            refs.iter().all(|v| v.as_i64().is_some_and(|n| n >= 0)),
            "nonnegative equipment IDs required"
        );
        if refs.contains(&json!(0)) {
            ensure!(
                refs == &[json!(0)],
                "only single empty-equipment sentinel supported"
            );
            zeros.insert(id, refs.clone());
            slot["userSvtEquipIds"] = json!([]);
        }
    }
    let mut result = assemble(&view, enemies, quest, phase, policy, ordered_calls)?;
    for slot in rows_mut(&mut result["myDeck"], "svts")? {
        if let Some(refs) = zeros.get(&int(slot, "id")?) {
            slot["userSvtEquipIds"] = json!(refs);
        }
    }
    Ok(result)
}

fn assemble(
    party: &Value,
    enemies: &Value,
    quest: i64,
    phase: i64,
    policy: Option<&Value>,
    ordered_calls: bool,
) -> Result<Value> {
    ensure!(
        quest > 0 && phase > 0 && sealed(enemies, "policy_sha256")?,
        "enemy component binding changed"
    );
    if let Some(policy) = policy {
        authored(enemies, policy, quest, phase)?;
    }
    ensure!(
        enemies["version"] == "native-enemy-shift-call-components-v1"
            && enemies["quest_id"] == quest
            && enemies["phase"] == phase
            && (enemies["original_scripts_preserved"] == true || policy.is_some())
            && enemies["drop_assignment_enabled"] == false
            && enemies["quest_admission_enabled"] == false,
        "bound enemy components required before admission or drops"
    );
    ensure!(
        party.is_object()
            && DECKS.iter().all(|k| party.get(*k).is_none())
            && party["myDeck"].is_object(),
        "party-only fragment required"
    );
    let mut fragment = party.clone();
    let mut own = BTreeSet::new();
    for actor in rows(party, "userSvt")? {
        let id = int(actor, "id")?;
        ensure!(id > 0 && own.insert(id), "invalid or duplicate party actor");
    }
    let slots = rows(party.get("myDeck").context("party deck")?, "svts")?;
    if event_party::president(quest) && rows(enemies, "enemyDeck")?.len() == 10 {
        event_party::wave_layout(&party["myDeck"], true)?;
    } else {
        ensure!(
            (1..=6).contains(&slots.len()),
            "one to six party slots required"
        );
    }
    let mut party_unique = BTreeSet::new();
    for slot in slots {
        let actor = int(slot, "userSvtId")?;
        ensure!(
            actor == 0 || own.contains(&actor),
            "party slot actor missing"
        );
        ensure!(
            rows(slot, "userSvtEquipIds")?
                .iter()
                .all(|v| v.as_i64().is_some_and(|id| own.contains(&id))),
            "party equipment actor missing"
        );
        let uid = int(slot, "uniqueId")?;
        ensure!(
            (0..=i32::MAX as i64).contains(&uid)
                && (uid > 0 || actor == 0)
                && (uid == 0 || party_unique.insert(uid)),
            "invalid or duplicate party deck identity"
        );
    }
    let mut actors = rows(enemies, "userSvt")?.clone();
    let mut enemy_ids = BTreeSet::new();
    for actor in &actors {
        let id = int(actor, "id")?;
        ensure!(
            (1..=i32::MAX as i64).contains(&id) && enemy_ids.insert(id),
            "invalid or duplicate generated enemy actor"
        );
    }
    let mut groups = Map::new();
    let mut targets: BTreeMap<&str, BTreeMap<i64, Value>> = BTreeMap::new();
    let mut used = BTreeSet::new();
    for kind in DECKS {
        let decks = rows(enemies, kind)?;
        ensure!(
            kind != "enemyDeck" || !decks.is_empty(),
            "enemy waves required"
        );
        let mut npc_targets = BTreeMap::new();
        for deck in decks {
            let mut positions = BTreeSet::new();
            let mut initial_unique = BTreeSet::new();
            for slot in rows(deck, "svts")? {
                ensure!(
                    enemy_ids.contains(&int(slot, "userSvtId")?),
                    "generated enemy actor missing"
                );
                let npc = int(slot, "npcId")?;
                let pos = int(slot, "id")?;
                let uid = int(slot, "uniqueId")?;
                ensure!(
                    npc > 0 && pos > 0 && positions.insert(pos),
                    "invalid enemy deck position"
                );
                ensure!(
                    (0..=i32::MAX as i64).contains(&uid)
                        && (kind != "enemyDeck" || uid > 0 && initial_unique.insert(uid)),
                    "invalid generated enemy identity"
                );
                if uid > 0 {
                    used.insert(uid);
                }
                ensure!(
                    slot["enemyScript"].is_object() && rows(slot, "dropInfos")?.is_empty(),
                    "raw enemy scripts and unassigned drops required"
                );
                if let Some(old) = npc_targets.insert(npc, slot.clone()) {
                    ensure!(
                        kind == "enemyDeck" || old == *slot,
                        "ambiguous auxiliary NPC target"
                    );
                }
            }
        }
        targets.insert(kind, npc_targets);
        groups.insert(kind.into(), json!(decks));
    }
    for decks in groups.values() {
        for deck in decks.as_array().context("enemy groups")? {
            for slot in rows(deck, "svts")? {
                for (script, target) in [("shift", "shiftDeck"), ("call", "callDeck")] {
                    if let Some(refs) = slot["enemyScript"].get(script) {
                        let refs = refs.as_array().context("enemy script targets")?;
                        let ids: Vec<_> = refs
                            .iter()
                            .map(|v| v.as_i64().context("integer NPC target"))
                            .collect::<Result<_>>()?;
                        ensure!(
                            !ids.is_empty()
                                && ids.iter().all(|id| targets[target].contains_key(id))
                                && (script == "shift"
                                    || ordered_calls
                                        && enemies["original_scripts_preserved"] == true
                                    || ids.iter().collect::<BTreeSet<_>>().len() == ids.len()),
                            "missing or duplicate generated NPC target"
                        );
                    }
                }
            }
        }
    }
    let mapping = actor_mapping(&actors, &own)?;
    for actor in &mut actors {
        if let Some(id) = mapping.get(&int(actor, "id")?) {
            actor["id"] = json!(id);
        }
    }
    let enemy_unique = used.clone();
    for decks in groups.values_mut() {
        for deck in decks.as_array_mut().context("enemy decks")? {
            for slot in rows_mut(deck, "svts")? {
                if let Some(id) = mapping.get(&int(slot, "userSvtId")?) {
                    slot["userSvtId"] = json!(id);
                }
            }
        }
    }
    used.extend(party_unique);
    let mut cursor = 1;
    for slot in rows_mut(&mut fragment["myDeck"], "svts")? {
        if enemy_unique.contains(&int(slot, "uniqueId")?) {
            while used.contains(&cursor) {
                cursor += 1;
            }
            ensure!(cursor <= i32::MAX as i64, "party deck ID space exhausted");
            slot["uniqueId"] = json!(cursor);
            used.insert(cursor);
        }
    }
    rows_mut(&mut fragment, "userSvt")?.extend(actors);
    fragment
        .as_object_mut()
        .context("party fragment")?
        .extend(groups);
    Ok(fragment)
}

pub fn verify(path: &std::path::Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let mut count = 0;
    let mut rejected = 0;
    let mut phases = BTreeSet::new();
    for case in
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>()
    {
        let case = case?;
        let quest = int(&case, "quest")?;
        let phase = int(&case, "phase")?;
        let result = if case["operation"] == "ordinary" {
            populate_ordinary(
                &case["template"],
                &case["definition"],
                &case["quest_definition"],
            )
        } else {
            assemble_native(
                &case["party"],
                &case["components"],
                quest,
                phase,
                case.get("authored_policy"),
                false,
            )
        };
        if case["rejected"] == true {
            ensure!(
                result.is_err(),
                "expected assembly rejection {}",
                case["label"]
            );
            rejected += 1;
        } else {
            let result = result.with_context(|| format!("assembly {}", case["label"]))?;
            ensure!(
                result == case["expected"],
                "assembly mismatch {}: {}",
                case["label"],
                super::first_difference(&result, &case["expected"], "$").unwrap_or_default()
            );
        }
        phases.insert((quest, phase));
        count += 1;
    }
    ensure!(count > 0, "empty component vectors");
    Ok(
        json!({"passed":true,"cases":count,"rejected":rejected,"phases":phases.len(),"master_decodes":0}),
    )
}
