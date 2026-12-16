//! Ordinary main adapters compiled by the golden repository. Release and
//! account progress are re-evaluated at entry; a prototype is never permission.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    path: std::path::PathBuf,
    sha256: String,
    records: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    source_master_sha256: String,
    models: Pin,
    chapter_policies: Value,
    solomon: Value,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    key: (i64, i64),
    enemy_select: i64,
    source_master_sha256: String,
    source_sha256: String,
    source_definition_sha256: String,
    policy_json: String,
    bindings: Vec<battle_role_drops::Binding>,
    narrative_links: Vec<Value>,
    #[serde(rename = "AP_policy")]
    pub(super) ap: Value,
    #[serde(rename = "QP_policy")]
    qp: Value,
    native_binding: Value,
    adapter: String,
}
#[derive(Serialize, Deserialize)]
pub struct Catalog {
    #[serde(skip)]
    models: pack::Index<(i64, i64, i64), Model>,
    chapters: Value,
    solomon: Value,
    pin: String,
}
impl Model {
    pub(super) fn extended(row: &Value, entry: &Value, pin: &str) -> Result<Self> {
        ensure!(
            row["source_master_sha256"] == pin
                && row["source_definition_sha256"]
                    == digest(&lsg_crypto_codec::json_encode(&entry["definition"])?),
            "extended source definition differs"
        );
        let model: Self = serde_json::from_value(
            json!({"key":row["key"],"enemy_select":row["enemy_select"],"source_master_sha256":row["source_master_sha256"],"source_sha256":entry["definition"]["source_sha"],
            "source_definition_sha256":row["source_definition_sha256"],"policy_json":row["policy_json"],"bindings":row["bindings"],"narrative_links":row["narrative_links"],"AP_policy":row["AP_policy"],"QP_policy":row["QP_policy"],"native_binding":row["native_binding"],"adapter":"extended-source-v1"}),
        )?;
        battle_role_drops::Policy::read(&model.policy_json, pin)?;
        Ok(model)
    }
    pub(super) fn is_extended(&self) -> bool {
        self.adapter == "extended-source-v1"
    }
    pub(super) fn binding(&self) -> &Value {
        &self.native_binding
    }
    pub(super) fn validate_narrative(&self, entry: &Value) -> Result<()> {
        if self.is_extended() {
            ensure!(
                self.source_definition_sha256
                    == digest(&lsg_crypto_codec::json_encode(&entry["definition"])?),
                "compiled extended phase changed"
            );
            return Ok(());
        }
        validate_narrative(self.key, &self.narrative_links, entry)
    }
    pub(super) fn quote(
        &self,
        master: &Value,
        tables: &Value,
        at: i64,
        scope: i64,
        source_pin: &str,
    ) -> Result<Option<Value>> {
        let quest = rows(master, "mstQuest")?
            .iter()
            .find(|r| r["id"] == self.key.0)
            .context("AP quest")?;
        if quest["afterClear"] != 1
            || quest["intervalHours"] != 0
            || self.ap["consume_at"] != "victory"
            || self.ap["consumption"]["source"] != "mstQuest"
        {
            return Ok(None);
        }
        source_quote(
            master,
            tables,
            quest,
            &self.ap,
            self.key,
            (at, scope),
            source_pin,
        )
        .map(Some)
    }
    pub(super) fn bind(&self, battle: &Value) -> Result<battle_role_drops::Policy> {
        battle_role_drops::Policy::read(&self.policy_json, &self.source_master_sha256)?
            .rebind(battle, &self.bindings)
    }
    pub(super) fn qp(&self, boosted: bool) -> Result<Value> {
        let mut qp = self.qp.clone();
        if boosted {
            let amount = qp["original_qp"]
                .as_i64()
                .filter(|v| *v >= 0)
                .context("source main QP")?;
            qp["original_qp"] = json!(amount.checked_mul(5).context("main QP overflow")?);
            qp["canonical_base_qp"] = json!(amount);
            qp["economy_profile"] = json!("offline_boosted");
            qp["economy_policy"] = json!("offline-boosted-economy-v1");
        }
        Ok(qp)
    }
}
// The oracle's validate_narrative_links validates frozen references only.
// These URLs are compared as data; no network fetch occurs.
pub(super) fn validate_narrative(key: (i64, i64), links: &[Value], entry: &Value) -> Result<()> {
    ensure!(
        entry["phase"]["script"] == json!({}),
        "main reward phase script needs an adapter"
    );
    let mut seen = BTreeSet::new();
    let mut expected = Vec::new();
    for row in links {
        let fields = row.as_object().context("narrative source row")?;
        let name = row["scriptFileName"]
            .as_str()
            .context("narrative script filename")?;
        ensure!(
            fields.len() == 4
                && ["scriptFileName", "questId", "phase", "sceneType"]
                    .iter()
                    .all(|k| fields.contains_key(k))
                && row["questId"] == key.0
                && row["phase"] == key.1
                && matches!(row["sceneType"].as_i64(), Some(0 | 1))
                && name.len() == 10
                && name.bytes().all(|b| b.is_ascii_digit())
                && seen.insert(name),
            "unknown or duplicate narrative script binding"
        );
        expected.push(json!({"scriptId":name,"script":format!("{}/JP/Script/{}/{}.txt",crate::byo::script_origin(), &name[..2], name)}));
    }
    let actual = entry["nice"]
        .get("scripts")
        .cloned()
        .unwrap_or_else(|| json!([]));
    ensure!(
        actual == json!(expected),
        "narrative links differ from frozen raw source"
    );
    Ok(())
}

pub(super) fn applies(master: &Value, q: i64) -> Result<bool> {
    Ok(rows(master, "mstQuest")?
        .iter()
        .any(|r| r["id"] == q && r["type"] == 1)
        && quest_war::war(master, q)?
            .is_some_and(|w| (100..=108).contains(&w) || (201..=204).contains(&w) || w == 300))
}
impl Catalog {
    pub(super) fn storage(&mut self, io: &pack::Storage<'_>) -> Result<()> {
        self.models.storage(io, "battle_main_models")?;
        Ok(())
    }

    pub(super) fn release(
        &self,
        master: &Value,
        tables: &Value,
        key: (i64, i64),
        at: i64,
    ) -> Result<Value> {
        story_engine::Engine::main_release_with_solomon(
            &self.solomon,
            master,
            tables,
            tables["userGame"][0]["userId"]
                .as_i64()
                .context("main scope")?,
            key,
            at,
        )
    }
    pub fn load(bytes: &[u8], pin: &str, encounters: &battle_catalog::Catalog) -> Result<Self> {
        use std::io::BufRead;
        let manifest: Manifest = serde_json::from_slice(bytes)?;
        ensure!(
            manifest.format == "a23p4-main-battle-runtime-v1"
                && manifest.source_master_sha256 == pin
                && manifest.models.path.is_absolute()
                && manifest.models.records > 0
                && !manifest.models.path.components().any(|c| matches!(
                    c,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                ))
                && manifest.solomon["master_sha256"] == pin
                && manifest.chapter_policies.is_object(),
            "main runtime source binding differs"
        );
        let bytes = std::fs::read(&manifest.models.path)?;
        ensure!(
            digest(&bytes) == manifest.models.sha256,
            "main model artifact digest differs"
        );
        let mut models = BTreeMap::new();
        for line in std::io::Cursor::new(bytes).lines() {
            let row: Model = serde_json::from_str(&line?)?;
            let entry =
                encounters.encounter("pre-russia", row.key.0, row.key.1, row.enemy_select)?;
            row.validate_narrative(entry)?;
            ensure!(
                row.source_master_sha256 == pin
                    && row.adapter == "ordinary-main-source-v1"
                    && entry["quest"]["type"] == 1
                    && entry["definition"]["source_sha"] == row.source_sha256
                    && digest(&lsg_crypto_codec::json_encode(&entry["definition"])?)
                        == row.source_definition_sha256
                    && row.native_binding["requested_deck_no"] == 1
                    && row.native_binding["initial_deck_no"] == 0,
                "main model definition or formation binding differs"
            );
            battle_role_drops::Policy::read(&row.policy_json, pin)?;
            ensure!(
                models
                    .insert((row.key.0, row.key.1, row.enemy_select), row)
                    .is_none(),
                "duplicate main model"
            );
        }
        ensure!(
            models.len() == manifest.models.records,
            "main model count differs"
        );
        Ok(Self {
            models: models.into(),
            chapters: manifest.chapter_policies,
            solomon: manifest.solomon,
            pin: pin.into(),
        })
    }
    pub(super) fn model(&self, q: i64, p: i64, variant: i64) -> Result<&Model> {
        self.models
            .get(&(q, p, variant))
            .context("main phase requires its remaining chapter adapter")
    }
    pub(super) fn admit(
        &self,
        master: &Value,
        tables: &Value,
        key: (i64, i64),
        variant: i64,
        at: i64,
    ) -> Result<&Model> {
        let model = self.admit_party(master, tables, key, variant, at)?;
        let flag = model.ap["effective_AP_flag"]
            .as_i64()
            .context("main effective source flags")?;
        ensure!(
            flag & 16 == 0,
            "main continuation flags need their chapter adapter"
        );
        Ok(model)
    }
    pub(super) fn admit_party(
        &self,
        master: &Value,
        tables: &Value,
        key: (i64, i64),
        variant: i64,
        at: i64,
    ) -> Result<&Model> {
        let (q, p) = key;
        ensure!(
            applies(master, q)? && !(p == 1 && (1000000..=1000003).contains(&q)),
            "ordinary main scope required"
        );
        let model = self.model(q, p, variant)?;
        let previous: Vec<_> = rows(tables, "userQuest")?
            .iter()
            .filter(|r| r["questId"] == q)
            .collect();
        ensure!(previous.len() <= 1, "unique main progress required");
        let phase = previous
            .first()
            .map(|r| r["questPhase"].as_i64().context("main phase progress"))
            .transpose()?
            .unwrap_or(0);
        let clears = previous
            .first()
            .map(|r| r["clearNum"].as_i64().context("main clear count"))
            .transpose()?
            .unwrap_or(0);
        ensure!(
            clears == 0 && phase.checked_add(1) == Some(p),
            "next unfinished main phase required"
        );
        let scope = tables["userGame"][0]["userId"]
            .as_i64()
            .context("main owned account")?;
        let proof = story_engine::Engine::main_release_with_solomon(
            &self.solomon,
            master,
            tables,
            scope,
            key,
            at,
        )?;
        ensure!(
            proof["predicate_value"] == true && proof["route"] == "battle",
            "main source prerequisites absent or unknown"
        );
        Ok(model)
    }
    pub(super) fn chapter(&self, master: &Value, q: i64) -> Result<Option<&Value>> {
        let war = quest_war::war(master, q)?.context("main chapter")?;
        Ok(self.chapters.get(war.to_string()).filter(|v| !v.is_null()))
    }
    pub fn summary(&self) -> Value {
        json!({"source_master_sha256":self.pin,"ordinary_main_models":self.models.len(),"entry_admission_is_dynamic":true})
    }
}

fn hash(value: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(value)?))
}
fn int(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("AP integer {key}"))
}
pub(super) fn source_quote(
    master: &Value,
    tables: &Value,
    quest: &Value,
    policy: &Value,
    key: (i64, i64),
    clock_owner: (i64, i64),
    source_pin: &str,
) -> Result<Value> {
    let (at, scope) = clock_owner;
    ensure!(
        at > 0 && tables["userGame"][0]["userId"] == scope && quest["consumeType"] == 1,
        "AP quote owner/clock/type differs"
    );
    let progress: Vec<_> = rows(tables, "userQuest")?
        .iter()
        .filter(|r| r["questId"] == key.0)
        .collect();
    ensure!(
        progress.len() == 1 && progress[0]["status"] == 0 && progress[0]["expireAt"] == 0,
        "AP quote requires actual quest progress"
    );
    let associations: Vec<_> = rows(master, "mstEventQuest")?
        .iter()
        .filter(|r| {
            (r["questId"] == 0 && r["phase"] == 0)
                || r["questId"] == key.0 && (r["phase"] == 0 || r["phase"] == key.1)
        })
        .collect();
    let mut ordered = associations.clone();
    ordered.sort_by_key(|r| r["isExcepted"].as_i64().unwrap_or(-1));
    let mut enabled = BTreeSet::new();
    for row in ordered {
        ensure!(
            matches!(row["isExcepted"].as_i64(), Some(0 | 1)),
            "unknown AP exception"
        );
        let id = int(row, "eventId")?;
        if row["isExcepted"] == 1 {
            enabled.remove(&id);
        } else {
            enabled.insert(id);
        }
    }
    let events: BTreeMap<_, _> = rows(master, "mstEvent")?
        .iter()
        .map(|r| Ok((int(r, "id")?, r)))
        .collect::<Result<_>>()?;
    let personal: BTreeMap<_, _> = rows(tables, "userEvent")?
        .iter()
        .map(|r| Ok((int(r, "eventId")?, r)))
        .collect::<Result<_>>()?;
    ensure!(
        events.len() == rows(master, "mstEvent")?.len()
            && personal.len() == rows(tables, "userEvent")?.len(),
        "duplicate AP event"
    );
    let mut candidates = Vec::new();
    let mut flags = Vec::new();
    for id in enabled {
        let event = events.get(&id).context("AP associated event")?;
        if event["type"] != 7 {
            continue;
        }
        let campaigns: Vec<_> = rows(master, "mstEventCampaign")?
            .iter()
            .filter(|r| r["eventId"] == id)
            .collect();
        if !campaigns
            .iter()
            .any(|r| matches!(r["target"].as_i64(), Some(12 | 25)))
        {
            continue;
        }
        let user = personal.get(&id);
        if let Some(user) = user {
            let flag = int(user, "flag")?;
            ensure!(
                user["userId"] == scope && flag >= 0 && flag & 2 == 0,
                "purchase-open AP event requires adapter"
            );
        }
        flags.push(json!({"event_id":id,"record_present":user.is_some(),"flag":user.map(|r|r["flag"].clone())}));
        if !(int(event, "startedAt")? <= at && at < int(event, "finishedAt")?) {
            continue;
        }
        ensure!(
            event["openType"] == 1 && campaigns.len() == 1,
            "unsupported active AP event schedule"
        );
        let c = campaigns[0];
        ensure!(
            matches!(c["target"].as_i64(), Some(12 | 25))
                && c["idx"] == 1
                && ["targetIds", "warIds", "warGroupIds"]
                    .iter()
                    .all(|k| c[*k].as_array().is_some_and(Vec::is_empty))
                && c["script"].as_object().is_some_and(Map::is_empty)
                && !rows(master, "mstEventCampaignRelease")?
                    .iter()
                    .any(|r| r["eventId"] == id && r["target"] == c["target"]),
            "unsupported AP targeting or release"
        );
        ensure!(
            c["calcType"] == 2
                && (1..=i64::from(i32::MAX)).contains(&int(c, "value")?)
                && int(c, "groupId")? >= 0
                && int(c, "priority")? >= 0,
            "unsupported AP arithmetic"
        );
        candidates.push(c);
    }
    let groups: BTreeSet<_> = candidates
        .iter()
        .map(|r| int(r, "groupId"))
        .collect::<Result<_>>()?;
    let mut winners = Vec::new();
    for group in groups {
        let members: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|r| r["groupId"] == group)
            .collect();
        if group == 0 {
            winners.extend(members);
            continue;
        }
        let priority = members
            .iter()
            .map(|r| int(r, "priority"))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .max()
            .context("AP priority")?;
        let best: Vec<_> = members
            .into_iter()
            .filter(|r| r["priority"] == priority)
            .collect();
        ensure!(best.len() == 1, "tied AP campaign priority");
        winners.extend(best);
    }
    ensure!(
        winners.len() <= 1,
        "multiple AP ratio groups need source evidence"
    );
    let multiplier = winners
        .first()
        .map(|r| int(r, "value"))
        .transpose()?
        .unwrap_or(0);
    let base = int(quest, "actConsume")?;
    ensure!(
        (0..=i64::from(i32::MAX)).contains(&base),
        "invalid AP base cost"
    );
    let scaled = multiplier >= 1 && base != 0;
    let cost = if scaled {
        let product = base
            .checked_mul(multiplier)
            .filter(|v| *v <= i64::from(i32::MAX))
            .context("native int32 AP multiplication overflow")?;
        (product / 1000).max(1)
    } else {
        base
    };
    Ok(
        json!({"version":"offline-local-support-source-AP-v1","master_sha256":"b21bcca549ccfbdf4b7e751df2ebcd82d5ae533d5768979c0b0f6bad78fe77a2",
        "source_sha256":source_pin,"native_cost_sha256":"1fc39ee674652af4ac78a482dd0a286730d7e8e0de936a23c2a1c5d93e4c86f9",
        "quest_id":key.0,"phase":key.1,"at":at,"base_policy_sha256":hash(policy)?,"base_cost":base,"effective_cost":cost,"cost_calc_val":multiplier,"fixed_cost":-1,
        "consume_at":policy["consume_at"],"arithmetic":if scaled {"QuestEntity.floor-per-thousand-minimum-one"} else {"QuestEntity.unscaled"},
        "winners":winners,"associations_sha256":hash(&json!(associations))?,"personal_event_flags":flags,"ordinary_time_open_without_personal_record":true,"official_server_capture":false}),
    )
}
pub(super) fn quote_source_pin(master: &Value) -> Result<String> {
    let source: Map<_, _> = [
        "mstEvent",
        "mstEventQuest",
        "mstEventCampaign",
        "mstEventCampaignRelease",
    ]
    .into_iter()
    .map(|k| (k.into(), master[k].clone()))
    .collect();
    hash(&Value::Object(source))
}
pub(super) fn payable(policy: &Value, quote: Option<&Value>) -> Result<Value> {
    let mut result = policy.clone();
    if let Some(quote) = quote {
        result["base_cost"] = quote["effective_cost"].clone();
        result["policy_sha256"] = json!(digest(&lsg_crypto_codec::json_encode_without(
            &result,
            "policy_sha256"
        )?));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn narrative_links_require_exact_raw_binding_and_order() {
        let row = json!({"scriptFileName":"0100000320","questId":1000003,"phase":2,"sceneType":0});
        let entry = json!({"phase":{"script":{}},"nice":{"scripts":[{"scriptId":"0100000320","script":"https://example.invalid/JP/Script/01/0100000320.txt"}]}});
        let key = (1000003, 2);
        assert!(validate_narrative(key, std::slice::from_ref(&row), &entry).is_ok());
        assert!(validate_narrative(key, &[], &entry).is_err());
        assert!(validate_narrative(key, &[row.clone(), row.clone()], &entry).is_err());
        let mut changed = row.clone();
        changed["sceneType"] = json!(2);
        assert!(validate_narrative(key, &[changed], &entry).is_err());
        let mut changed = entry.clone();
        changed["nice"]["scripts"][0]["script"] =
            json!("https://example.invalid/JP/Script/01/0100/0100000320.txt");
        assert!(validate_narrative(key, std::slice::from_ref(&row), &changed).is_err());
        changed = entry.clone();
        changed["phase"]["script"] = json!({"battleEffectId":1});
        assert!(validate_narrative(key, &[row], &changed).is_err());
    }
}
