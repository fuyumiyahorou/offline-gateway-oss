//! Delivery-only text projection and frozen, source-bound enemy HP policy.
use super::*;

#[derive(Serialize, Deserialize, Default)]
pub(super) struct Names {
    inputs: String,
    identity: Value,
    names: BTreeMap<(i64, String), String>,
}
impl Names {
    pub(super) fn load(config: &Config, master: &Value, pin: &str) -> Result<Self> {
        let mut names = Self::default();
        names.refresh(config, master, pin)?;
        Ok(names)
    }
    fn refresh(&mut self, config: &Config, master: &Value, pin: &str) -> Result<()> {
        let inputs = if config.language.profile == "zh_CN" {
            digest(&lsg_crypto_codec::json_encode(&json!([
                pin,
                config.language.profile,
                digest(&std::fs::read(&config.language.patch)?),
                digest(&std::fs::read(&config.language.glossary)?)
            ]))?)
        } else {
            format!("{pin}:{}", config.language.profile)
        };
        if self.inputs == inputs {
            return Ok(());
        }
        let projection = lsg_assets_master::Projection::load(
            &config.language.profile,
            pin,
            &config.language.patch,
            &config.language.glossary,
        )?;
        if self.identity == projection.identity {
            return Ok(());
        }
        let mut candidates = BTreeMap::<(i64, String), BTreeSet<String>>::new();
        if config.language.profile == "zh_CN" {
            let view = json!({"mstSvt":master["mstSvt"],"mstSvtLimitAdd":master["mstSvtLimitAdd"]});
            let (translated, _) = projection.project(master, &view)?;
            for table in ["mstSvt", "mstSvtLimitAdd"] {
                for (old, new) in rows(&view, table)?.iter().zip(rows(&translated, table)?) {
                    let id = old[if table == "mstSvt" { "id" } else { "svtId" }]
                        .as_i64()
                        .context("battle name servant")?;
                    let pairs = if table == "mstSvt" {
                        ["name", "battleName", "shortName"]
                            .into_iter()
                            .filter_map(|field| Some((old[field].as_str()?, new[field].as_str()?)))
                            .collect::<Vec<_>>()
                    } else {
                        old["script"]
                            .as_object()
                            .into_iter()
                            .flat_map(|m| m.iter())
                            .filter(|(key, _)| key.contains("Name") && !key.contains("TD"))
                            .filter_map(|(key, value)| {
                                Some((value.as_str()?, new["script"][key].as_str()?))
                            })
                            .collect()
                    };
                    for (before, after) in pairs {
                        if before != after {
                            candidates
                                .entry((id, before.into()))
                                .or_default()
                                .insert(after.into());
                        }
                    }
                }
            }
        }
        self.names = candidates
            .into_iter()
            .filter_map(|(key, mut values)| {
                (values.len() == 1).then(|| (key, values.pop_first().expect("one translation")))
            })
            .collect();
        self.identity = projection.identity;
        self.inputs = inputs;
        Ok(())
    }
    pub(super) fn project(
        &mut self,
        payload: &mut Value,
        config: &Config,
        master: &Value,
        pin: &str,
    ) -> Result<()> {
        if !["replaced", "updated"].iter().any(|zone| {
            payload["cache"][*zone]["battle"]
                .as_array()
                .is_some_and(|r| !r.is_empty())
        }) {
            return Ok(());
        }
        self.refresh(config, master, pin)?;
        fn walk(value: &mut Value, names: &BTreeMap<(i64, String), String>) {
            match value {
                Value::Array(rows) => {
                    for row in rows {
                        walk(row, names);
                    }
                }
                Value::Object(fields) => {
                    let sid = fields.get("svtId").and_then(Value::as_i64);
                    for (key, value) in fields {
                        if ["name", "battleName", "displayName"].contains(&key.as_str())
                            && let (Some(id), Some(text)) = (sid, value.as_str())
                            && let Some(replacement) = names.get(&(id, text.into()))
                        {
                            *value = json!(replacement);
                            continue;
                        }
                        walk(value, names);
                    }
                }
                _ => {}
            }
        }
        for zone in ["replaced", "updated"] {
            if let Some(battle) = payload["cache"][zone].get_mut("battle") {
                walk(battle, &self.names);
                if let Some(battles) = battle.as_array_mut() {
                    for row in battles {
                        if let Some(info) = row.get_mut("battleInfo") {
                            project_locked_starter(info);
                            self.project_decks(info);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    // Native deck slots can carry the text but only a userSvtId. Resolve it
    // within this battle. Never infer an identity from the name alone.
    fn project_decks(&self, info: &mut Value) {
        let mut ids = BTreeMap::new();
        for actor in info["userSvt"].as_array().into_iter().flatten() {
            if let Some(id) = actor["id"].as_i64().filter(|id| *id > 0) {
                ids.entry(id)
                    .and_modify(|sid| *sid = None)
                    .or_insert(actor["svtId"].as_i64());
            }
        }
        for key in ["myDeck", "enemyDeck", "shiftDeck", "callDeck"] {
            let Some(decks) = info.get_mut(key) else {
                continue;
            };
            let decks = match decks {
                Value::Array(list) => list.as_mut_slice(),
                deck => std::slice::from_mut(deck),
            };
            for deck in decks {
                let Some(slots) = deck.get_mut("svts").and_then(Value::as_array_mut) else {
                    continue;
                };
                for slot in slots {
                    if !slot["svtId"].is_null() && slot["svtId"] != 0 {
                        continue;
                    }
                    let Some(Some(sid)) = slot["userSvtId"].as_i64().and_then(|id| ids.get(&id))
                    else {
                        continue;
                    };
                    for field in ["name", "battleName", "displayName"] {
                        if let Some(text) = slot[field].as_str()
                            && let Some(name) = self.names.get(&(*sid, text.into()))
                        {
                            slot[field] = json!(name);
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn difficulty(battle: &mut Value, mode: &str) -> Result<Option<Value>> {
    ensure!(
        ["normal", "hp1"].contains(&mode),
        "unknown difficulty policy"
    );
    if mode == "normal" {
        return Ok(None);
    }
    let info = &mut battle["battleInfo"];
    let mut enemy_ids = BTreeSet::new();
    for name in ["enemyDeck", "shiftDeck", "callDeck"] {
        if let Some(decks) = info.get(name) {
            for deck in decks.as_array().context("enemy decks")? {
                for slot in rows(deck, "svts")? {
                    enemy_ids.insert(slot["userSvtId"].as_i64().context("enemy identity")?);
                }
            }
        }
    }
    let own: BTreeSet<_> = rows(&info["myDeck"], "svts")?
        .iter()
        .map(|s| s["userSvtId"].as_i64().context("owned actor identity"))
        .collect::<Result<_>>()?;
    ensure!(
        !enemy_ids.is_empty() && enemy_ids.is_disjoint(&own),
        "positive source enemy HP policy"
    );
    let mut found = BTreeSet::new();
    for actor in rows_mut(info, "userSvt")? {
        if let Some(id) = actor["id"].as_i64()
            && enemy_ids.contains(&id)
        {
            ensure!(
                actor["hp"].as_i64().is_some_and(|hp| hp > 0) && found.insert(id),
                "positive unique enemy HP"
            );
            actor["hp"] = json!(1);
        }
    }
    ensure!(found == enemy_ids, "complete enemy HP policy");
    Ok(Some(
        json!({"version":"offline-dev-fast-battle-v2","enemy_hp":1,"enemy_count":found.len()}),
    ))
}

// A positive device ID forces Unity to read a level row even on cold
// recovery. A locked device has no playable level. Use the native absent
// representation only on the wire, preserving the placeholder in storage.
fn project_locked_starter(info: &mut Value) {
    for actor in info
        .get_mut("userSvt")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if actor["svtId"] == 800100
            && actor["treasureDeviceId"] == 800100
            && actor["treasureDeviceLv"] == 0
        {
            actor["treasureDeviceId"] = json!(0);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_locked_placeholder_is_absent_on_delivery() {
        let saved = serde_json::json!({"userSvt":[
            {"svtId":800100,"treasureDeviceId":800100,"treasureDeviceLv":0},
            {"svtId":800100,"treasureDeviceId":800101,"treasureDeviceLv":0},
            {"svtId":800100,"treasureDeviceId":800100,"treasureDeviceLv":3},
            {"svtId":9930100,"treasureDeviceId":0,"treasureDeviceLv":0}
        ]});
        let mut wire = saved.clone();
        super::project_locked_starter(&mut wire);
        super::project_locked_starter(&mut wire);
        assert_eq!(wire["userSvt"][0]["treasureDeviceId"], 0);
        wire["userSvt"][0]["treasureDeviceId"] = serde_json::json!(800100);
        assert_eq!(wire, saved);
    }

    use super::*;

    #[test]
    fn names_follow_unique_actor_references_only() {
        let mut names = Names::default();
        names.names.insert((101, "source".into()), "Label".into());
        let mut info = json!({
            "userSvt":[{"id":1,"svtId":101},{"id":2,"svtId":101},{"id":2,"svtId":102}],
            "myDeck":{"svts":[{"userSvtId":1,"svtId":0,"name":"source","displayName":"custom"}]},
            "enemyDeck":[{"svts":[{"userSvtId":1,"battleName":"source"}]}],
            "shiftDeck":[{"svts":[{"userSvtId":2,"name":"source"}]}],
            "callDeck":[{"svts":[{"userSvtId":1,"svtId":102,"name":"source"},{"userSvtId":9,"name":"source"}]}]
        });
        let mut expected = info.clone();
        expected["myDeck"]["svts"][0]["name"] = json!("Label");
        expected["enemyDeck"][0]["svts"][0]["battleName"] = json!("Label");
        names.project_decks(&mut info);
        assert_eq!(info, expected);
    }
}
