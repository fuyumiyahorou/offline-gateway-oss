//! Finite source-compiled client edits over sparse tables, before localization.
use super::*;
use sha2::{Digest, Sha256};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    start: usize,
    delete: usize,
    before_sha256: String,
    rows: Vec<Value>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    source_rows: usize,
    edits: Vec<Edit>,
    projected_sha256: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    format: String,
    source_master_sha256: String,
    source_canonical_sha256: String,
    projected_canonical_sha256: String,
    projected_bytes: usize,
    tables: BTreeMap<String, Table>,
    source_proofs: Value,
}
struct Hash {
    sha: Sha256,
    bytes: usize,
}
impl std::io::Write for Hash {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.sha.update(bytes);
        self.bytes += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn hash(value: &Value) -> Result<String> {
    let mut output = Hash {
        sha: Sha256::new(),
        bytes: 0,
    };
    lsg_crypto_codec::master_stream::write_canonical(&mut output, value)?;
    Ok(format!("{:x}", output.sha.finalize()))
}
impl Plan {
    pub fn from_bytes(bytes: &[u8], pin: &str) -> Result<Self> {
        let plan: Self = serde_json::from_slice(bytes)?;
        ensure!(
            plan.format == "a23p4-source-quest-view-plan-v1"
                && plan.source_master_sha256 == pin
                && !plan.tables.is_empty()
                && plan.tables.len() < 441
                && plan.source_proofs.is_object(),
            "quest view plan source/scope differs"
        );
        for table in plan.tables.values() {
            let mut upper = table.source_rows;
            for edit in &table.edits {
                ensure!(
                    edit.start <= upper && edit.delete <= upper - edit.start,
                    "overlapping or out-of-range quest view edit"
                );
                upper = edit.start;
            }
        }
        Ok(plan)
    }
    pub fn tables(&self) -> impl Iterator<Item = &String> {
        self.tables.keys()
    }
    pub fn identity(&self) -> &str {
        &self.projected_canonical_sha256
    }
    pub fn apply(&self, view: &mut Value) -> Result<()> {
        // Preflight every table before publishing any proposal to the caller.
        for (name, table) in &self.tables {
            let source = rows(view, name)?;
            ensure!(
                source.len() == table.source_rows,
                "quest view source row count differs: {name}"
            );
            for edit in &table.edits {
                ensure!(
                    hash(&json!(&source[edit.start..edit.start + edit.delete]))?
                        == edit.before_sha256,
                    "quest view source range differs: {name}/{}",
                    edit.start
                );
            }
        }
        for (name, table) in &self.tables {
            let target = rows_mut(view, name)?;
            for edit in &table.edits {
                target.splice(
                    edit.start..edit.start + edit.delete,
                    edit.rows.iter().cloned(),
                );
            }
        }
        Ok(())
    }
}
pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let plan = Plan::from_bytes(&std::fs::read(path)?, &pin)?;
    let before = lsg_crypto_codec::master_stream::digest_overlay(&master, &json!({}))?;
    ensure!(
        before.0 == plan.source_canonical_sha256,
        "canonical source digest differs"
    );
    let mut overlay = Value::Object(
        plan.tables()
            .map(|name| {
                Ok((
                    name.clone(),
                    master
                        .get(name)
                        .context("quest view table missing")?
                        .clone(),
                ))
            })
            .collect::<Result<_>>()?,
    );
    plan.apply(&mut overlay)?;
    for (name, table) in &plan.tables {
        ensure!(
            hash(&overlay[name])? == table.projected_sha256,
            "projected table digest differs: {name}"
        );
    }
    let projected = lsg_crypto_codec::master_stream::digest_overlay(&master, &overlay)?;
    ensure!(
        projected
            == (
                plan.projected_canonical_sha256.clone(),
                plan.projected_bytes
            ),
        "full projected master stream differs"
    );
    ensure!(
        lsg_crypto_codec::master_stream::digest_overlay(&master, &json!({}))? == before,
        "canonical master changed"
    );
    Ok(
        json!({"passed":true,"source_tables":master.as_object().context("source master")?.len(),"affected_tables":plan.tables.len(),"edits":plan.tables.values().map(|t|t.edits.len()).sum::<usize>(),"projected_bytes":projected.1,"projected_canonical_sha256":projected.0,"single_decoded_master":true,"canonical_source_unchanged":true,"normalization":"sorted-map-msgpack-table-stream"}),
    )
}

fn wire_tables(bytes: &[u8]) -> Result<BTreeMap<String, Value>> {
    use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, Visitor};
    struct Tables;
    impl<'de> Visitor<'de> for Tables {
        type Value = BTreeMap<String, Value>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a master map")
        }
        fn visit_map<A: MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut result = BTreeMap::new();
            while let Some(name) = map.next_key::<String>()? {
                if [
                    "mstQuest",
                    "mstQuestPhase",
                    "mstQuestPhaseDetail",
                    "mstQuestRelease",
                    "mstQuestRestriction",
                    "mstQuestConsumeItem",
                    "mstWar",
                    "mstMap",
                    "mstSpot",
                    "mstEvent",
                    "mstShop",
                ]
                .contains(&name.as_str())
                {
                    result.insert(name, map.next_value::<Value>()?);
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(result)
        }
    }
    impl<'de> DeserializeSeed<'de> for Tables {
        type Value = BTreeMap<String, Value>;
        fn deserialize<D: serde::Deserializer<'de>>(
            self,
            d: D,
        ) -> std::result::Result<Self::Value, D::Error> {
            d.deserialize_map(self)
        }
    }
    Ok(Tables.deserialize(&mut rmp_serde::Deserializer::new(bytes))?)
}
fn replay_graph(tables: &BTreeMap<String, Value>, proof: &Value) -> Result<usize> {
    if proof.is_null() {
        return Ok(0);
    }
    let number = |row: &Value, field: &str| row[field].as_i64().context("replay graph integer");
    let mut generated = BTreeSet::new();
    let mut chapters = BTreeSet::new();
    for alias in rows(proof, "aliases")? {
        let war = number(alias, "war_id")?;
        chapters.insert(war);
        generated.insert(1_500_000_000 + war);
        generated.insert(1_700_000_000 + war);
        let id = number(alias, "alias")?;
        ensure!(
            id == 1_600_000_000 + number(alias, "source")? && generated.insert(id),
            "unique replay alias"
        );
    }
    ensure!(
        chapters.len() == 41 && proof["native_graph_checked_quests"] == generated.len(),
        "complete replay graph"
    );
    let index = |table: &str| -> Result<BTreeMap<i64, &Value>> {
        tables
            .get(table)
            .and_then(Value::as_array)
            .context("replay map table")?
            .iter()
            .map(|row| Ok((number(row, "id")?, row)))
            .collect()
    };
    let spots = index("mstSpot")?;
    let maps = index("mstMap")?;
    let wars = index("mstWar")?;
    let mut seen = BTreeSet::new();
    for (table, field) in [("mstQuest", "id"), ("mstQuestPhaseDetail", "questId")] {
        for row in tables[table].as_array().context("replay wire rows")? {
            let id = number(row, field)?;
            if !generated.contains(&id) {
                continue;
            }
            let spot_id = number(row, "spotId")?;
            let spot = spots.get(&spot_id).context("missing replay spot")?;
            let map = maps
                .get(&number(spot, "mapId")?)
                .context("missing replay map")?;
            let war = number(spot, "warId")?;
            ensure!(
                spot_id > 0 && map["warId"] == war && wars.contains_key(&war),
                "replay map/war mismatch"
            );
            if table == "mstQuest" {
                ensure!(seen.insert(id), "duplicate replay quest");
            }
        }
    }
    ensure!(seen == generated, "missing replay quests");
    Ok(seen.len())
}
impl Plan {
    fn check_wire(&self, tables: &BTreeMap<String, Value>) -> Result<Value> {
        let proof = &self.source_proofs;
        let mut excluded = BTreeSet::new();
        let mut interlude_excluded = BTreeSet::new();
        for (section, field) in [
            ("shared_raid", "excluded_quest_ids"),
            ("pre_scope", "excluded_quest_ids"),
            ("accepted_narrative", "excluded_optional_quest_ids"),
            ("main_interludes", "excluded_quests"),
        ] {
            for id in rows(&proof[section], field)? {
                let id = id.as_i64().context("excluded quest identity")?;
                // Golden main_interlude_master removes navigation declarations
                // from four tables, preserving orphan phase metadata verbatim.
                if section == "main_interludes" {
                    interlude_excluded.insert(id);
                } else {
                    excluded.insert(id);
                }
            }
        }
        for (name, table) in tables {
            for row in table.as_array().context("wire quest table")? {
                let id = if name == "mstQuest" {
                    &row["id"]
                } else {
                    &row["questId"]
                };
                ensure!(
                    !id.as_i64().is_some_and(|id| {
                        excluded.contains(&id)
                            || ([
                                "mstQuest",
                                "mstQuestPhaseDetail",
                                "mstQuestRelease",
                                "mstQuestConsumeItem",
                            ]
                            .contains(&name.as_str())
                                && interlude_excluded.contains(&id))
                    }),
                    "excluded quest leaked into client {name}"
                );
            }
        }
        let mut narrative = 0;
        let details = tables["mstQuestPhaseDetail"]
            .as_array()
            .context("client phase details")?;
        for section in ["accepted_narrative", "reviewed_empty_enemy"] {
            for change in rows(&proof[section], "changes")? {
                let row = details
                    .iter()
                    .find(|r| r["questId"] == change["key"][0] && r["phase"] == change["key"][1])
                    .context("projected narrative detail missing")?;
                ensure!(
                    row["flag"].as_i64().is_some_and(|n| n & 2 != 0)
                        && row["actConsume"] == change["AP_cost"],
                    "client narrative flag/AP differs"
                );
                narrative += 1;
            }
        }
        let ids: BTreeSet<_> = rows(&proof["main_interludes"], "quests")?
            .iter()
            .map(|r| r["quest_id"].as_i64().context("interlude quest"))
            .collect::<Result<_>>()?;
        let party_fields = [
            "useEventDeckNo",
            "eventDeckIndex",
            "aiNpc",
            "leave",
            "overwriteLimitCountSvtIds",
            "overwriteLimitCounts",
            "overwriteLimitCountIconIds",
            "overwritePlayerSequenceSelectTypeByGender",
            "overwriteEquipSkills",
            "masterImageId",
        ];
        for row in tables["mstQuest"]
            .as_array()
            .context("client quests")?
            .iter()
            .filter(|r| r["id"].as_i64().is_some_and(|n| ids.contains(&n)))
        {
            ensure!(
                row["closedAt"] == i32::MAX
                    && row["flag"].as_i64().is_some_and(|n| n & (1 << 24) == 0),
                "permanent client window or party flag differs"
            );
        }
        for row in tables["mstQuestPhase"]
            .as_array()
            .context("client phases")?
            .iter()
            .filter(|r| r["questId"].as_i64().is_some_and(|n| ids.contains(&n)))
        {
            ensure!(
                row["isNpcOnly"] == false
                    && party_fields.iter().all(|k| row["script"].get(*k).is_none()),
                "retired formation remained in permanent navigation"
            );
        }
        for row in tables["mstQuestRestriction"]
            .as_array()
            .context("client restrictions")?
        {
            ensure!(
                !row["questId"].as_i64().is_some_and(|n| ids.contains(&n)),
                "retired interlude restriction remained"
            );
        }
        for row in tables["mstQuestRelease"]
            .as_array()
            .context("client releases")?
            .iter()
            .filter(|r| r["questId"].as_i64().is_some_and(|n| ids.contains(&n)))
        {
            ensure!(
                !row["type"]
                    .as_i64()
                    .is_some_and(|n| [2, 12, 26, 32, 53, 71, 83, 85, 92, 113].contains(&n)),
                "waived interlude navigation remained"
            );
        }
        for change in rows(&proof["storm_pod"], "changed")? {
            let name = change["table"].as_str().context("pod table")?;
            let row = tables[name]
                .as_array()
                .context("pod view")?
                .iter()
                .find(|r| {
                    r[if name == "mstQuest" { "id" } else { "questId" }] == change["quest_id"]
                        && (change["phase"].is_null() || r["phase"] == change["phase"])
                })
                .context("pod view declaration missing")?;
            ensure!(
                row["consumeType"] == 1 && row["actConsume"] == change["AP_cost"],
                "pod exemption changed AP"
            );
        }
        Ok(
            json!({"replay_graph_quests":replay_graph(tables, &proof["parallel_replay"])?,"excluded_quests":excluded.union(&interlude_excluded).count(),"narrative_details":narrative,"permanent_quests":ids.len(),"decoded_wire_tables":tables.len()}),
        )
    }
}
pub async fn verify_delivery(source: &Config, path: &std::path::Path) -> Result<Value> {
    use tower::ServiceExt;
    let bytes = std::fs::read(path)?;
    let value: Value = serde_json::from_slice(&bytes)?;
    let plan = Plan::from_bytes(
        &bytes,
        value["source_master_sha256"]
            .as_str()
            .context("plan master")?,
    )?;
    drop(value);
    let mut config = source.clone();
    config.business.slots.clear();
    config.business.summon_catalog = None;
    config.business.battle_runtime = None;
    let root = source.validation.evidence.join(format!(
        "quest-view-http-{}",
        economy_rules::random_below(1_000_000_000)?
    ));
    config.runtime.root = root.clone();
    config.runtime.cache = root.join("cache");
    config.runtime.saves = root.join("saves");
    config.runtime.audit = root.join("audit");
    config.runtime.bookmarks = root.join("bookmarks");
    config.runtime.errors = root.join("errors");
    config.runtime.transfers = root.join("transfers");
    for dir in [
        &config.runtime.cache,
        &config.runtime.saves,
        &config.runtime.audit,
        &config.runtime.bookmarks,
        &config.runtime.errors,
        &config.runtime.transfers,
    ] {
        std::fs::create_dir_all(dir)?;
    }
    let runtime = config.business.story_runtime.clone();
    let mut versions = Vec::new();
    let mut hashes = Vec::new();
    let mut checks = Value::Null;
    for enabled in [false, true] {
        config.business.story_runtime = if enabled { runtime.clone() } else { None };
        let app = battle_http::Harness::start(&config, true).await?;
        let request = |data: &Value, date: &Value| -> Result<_> {
            Ok(axum::http::Request::builder()
                .method("POST")
                .uri("/gamedata/top")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(axum::body::Body::from(format!(
                    "dataVer={data}&dateVer={date}"
                )))?)
        };
        let response = app.clone().oneshot(request(&json!(0), &json!(0))?).await?;
        ensure!(
            response.status() == StatusCode::OK,
            "gamedata projection HTTP failed"
        );
        let packet: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 128 * 1024 * 1024).await?,
        )?;
        let success = &packet["response"][0]["success"];
        let plain = lsg_crypto_codec::decode_master(
            success["master"]
                .as_str()
                .context("client master wire")?
                .as_bytes(),
        )?;
        hashes.push(digest(&plain));
        if enabled {
            let tables = wire_tables(&plain)?;
            checks = plan.check_wire(&tables)?;
        }
        drop(plain);
        versions.push(success["dateVer"].clone());
        let response = app
            .clone()
            .oneshot(request(&success["dataVer"], &success["dateVer"])?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "cached gamedata HTTP failed"
        );
        let cached: Value =
            serde_json::from_slice(&axum::body::to_bytes(response.into_body(), 128 * 1024).await?)?;
        ensure!(
            cached["response"][0]["success"]["master"] == "",
            "negotiated master cache was not reused"
        );
        app.stop().await?;
    }
    ensure!(
        versions[0] != versions[1] && hashes[0] != hashes[1],
        "quest projection failed to invalidate master/date version"
    );
    Ok(
        json!({"passed":true,"loopback_only":true,"fully_stopped":true,"master_cache_invalidation":true,"complete_wire_masters_decoded":0,"checks":checks,"versions":versions,"wire_plain_sha256":hashes}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> Result<Value> {
        let edit = |value: Value| -> Result<Value> {
            Ok(
                json!({"start":0,"delete":1,"before_sha256":hash(&json!([value]))?,"rows":[{"changed":true}]}),
            )
        };
        Ok(
            json!({"format":"a23p4-source-quest-view-plan-v1","source_master_sha256":"pin","source_canonical_sha256":"before","projected_canonical_sha256":"after","projected_bytes":1,"source_proofs":{},"tables":{"a":{"source_rows":1,"projected_sha256":"after-a","edits":[edit(json!({"id":1}))?]},"b":{"source_rows":1,"projected_sha256":"after-b","edits":[edit(json!({"id":2}))?]}}}),
        )
    }
    #[test]
    fn source_range_failure_is_atomic_and_success_cannot_be_applied_twice() -> Result<()> {
        let plan = Plan::from_bytes(&serde_json::to_vec(&example()?)?, "pin")?;
        let mut wrong = json!({"a":[{"id":1}],"b":[{"id":99}]});
        let original = wrong.clone();
        assert!(plan.apply(&mut wrong).is_err());
        assert_eq!(wrong, original);
        let mut valid = json!({"a":[{"id":1}],"b":[{"id":2}]});
        plan.apply(&mut valid)?;
        let once = valid.clone();
        assert!(plan.apply(&mut valid).is_err());
        assert_eq!(once, valid);
        Ok(())
    }
    #[test]
    fn wrong_source_and_overlapping_or_outside_ranges_are_rejected() -> Result<()> {
        let value = example()?;
        assert!(Plan::from_bytes(&serde_json::to_vec(&value)?, "other").is_err());
        for edits in [
            json!([{"start":0,"delete":2,"before_sha256":"x","rows":[]}]),
            json!([{"start":1,"delete":0,"before_sha256":"x","rows":[]},{"start":0,"delete":2,"before_sha256":"x","rows":[]}]),
        ] {
            let mut invalid = value.clone();
            invalid["tables"]["a"]["edits"] = edits;
            assert!(Plan::from_bytes(&serde_json::to_vec(&invalid)?, "pin").is_err());
        }
        Ok(())
    }
}
