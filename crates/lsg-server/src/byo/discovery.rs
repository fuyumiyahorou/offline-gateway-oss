//! Read-only discovery. Only data from the selected profile is considered.
use super::{FIRST, REQUIRED};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

type Tags = BTreeMap<String, String>;

pub(super) const FORMATION: &str = "offline-intro-first-support-formation-v1";
const GROWTH: &str = "offline-pre-russia-starter-growth-v2";
const UNLOCK: &str = "offline-starter-first-native-np-unlock-v1";
const ACTOR: &str = "Temporary actor field";
const CAP: &str = "chapter_scaleCapability";
const VERSION: &str = "c-chapter_scale-user-confirmed-capability-v1";
const PREFIX: &str = "offline-main-chapter_scale-source-";
const DAILY: &str = "offline-catalog-daily-multiple-chests-v1";
const SHOP: &str = "offline-local-workshop-v1";
const ERROR: &str = "serviceError";
const EXPIRY: &str = "Expiry marker";

// Include the alternate lookup paths in diagnostics, without inserting them:
// a missing alternate must continue to inherit an explicit primary label.
const UI: &[&str] = &[
    "Login bonus",
    "Series reward",
    "Total reward",
    "Supplies",
    "Use one token per reset.",
    "Restock token",
    "New profile",
    "Story reward",
    "Resource run B",
    "Resource run A",
    "Duplicate reward",
    "Return to the title to refresh.",
    "Catalog changed",
    "No active battle",
    "No battle to resume.",
    "Unit 3",
    "Gear 3",
    "Unit 4",
    "Gear 4",
    "Unit 5",
    "Gear 5",
    "Local rules",
    "Local shop",
    "One use only",
    "Boss",
    "Challenge",
    "Boss alternate",
    "Boss localized",
    "Challenge alternate",
    "Login bonus alternate",
    "Series alternate",
    "Total alternate",
    "No active battle alternate",
    "No battle to resume. alternate",
    "Catalog changed alternate",
    "Return to the title to refresh. alternate",
    "Story reward alternate",
];

#[derive(serde::Deserialize)]
struct Battle {
    runtime: Runtime,
}

#[derive(serde::Deserialize)]
struct Runtime {
    teaching_battles: Option<Value>,
}

fn metadata<T: serde::de::DeserializeOwned>(
    db: &Connection,
    kind: &str,
    id: impl serde::Serialize,
) -> Result<Option<T>> {
    let bytes: Option<Vec<u8>> = db
        .query_row(
            "SELECT payload FROM records WHERE kind=? AND id=?",
            (kind, rmp_serde::to_vec(&id)?),
            |r| r.get(0),
        )
        .optional()?;
    Ok(match bytes {
        None => None,
        Some(raw) => {
            rmp_serde::from_slice(&raw).with_context(|| format!("invalid mapping source {kind}"))?
        }
    })
}

fn record(db: &Connection, kind: &str, id: impl serde::Serialize) -> Result<Value> {
    Ok(metadata(db, kind, id)?.unwrap_or(Value::Null))
}

fn rows(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn one<'a>(values: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut ids = values.collect::<BTreeSet<_>>();
    (ids.len() == 1).then(|| ids.pop_first()).flatten()
}

fn token(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && v.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

fn tutorial(tags: &mut Tags, models: &Value) -> Result<()> {
    let mut matches = rows(models).filter(|m| m["key"][0] == 1000003 && m["key"][1] == 1);
    let Some(m) = matches.next() else {
        return Ok(());
    };
    ensure!(matches.next().is_none(), "ambiguous tutorial support model");
    let policy = &m["npc_support"]["policy"];
    ensure!(
        policy["quest_id"] == 1000003 && policy["phase"] == 1,
        "tutorial support policy coordinate mismatch"
    );
    let rule = policy["offline_rule"]
        .as_str()
        .context("missing tutorial support policy")?;
    tags.insert(FIRST.into(), rule.into());
    if let Some(stem) = rule.strip_suffix("-first-support-v1")
        && !stem.is_empty()
    {
        tags.insert(
            FORMATION.into(),
            format!("{stem}-first-support-formation-v1"),
        );
    }
    Ok(())
}

fn chapter(tags: &mut Tags, mechanism: &str) {
    let Some((prefix, tail)) = mechanism.rsplit_once("-v") else {
        return;
    };
    let Some(id) = prefix
        .strip_prefix("offline-main-")
        .and_then(|s| s.strip_suffix("-source"))
    else {
        return;
    };
    if !token(id)
        || !tail
            .split('-')
            .next()
            .is_some_and(|v| v.parse::<u32>().is_ok())
    {
        return;
    }
    tags.insert(PREFIX.into(), format!("{prefix}-"));
    tags.insert(CAP.into(), format!("{id}Capability"));
    tags.insert(
        VERSION.into(),
        format!("c-{id}-user-confirmed-capability-v1"),
    );
}

// The three related numeric constants share a stem. Only accept a unique
// matching short form witnessed independently in the named effects index.
fn starter(tags: &mut Tags, constants: &Value, effects: &[String]) {
    let names: Option<Vec<_>> = (1..=3)
        .map(|i| {
            let suffix = format!("_SVT_ID{i}");
            one(rows(constants)
                .filter(|r| r["value"] == 800099 + i)
                .filter_map(|r| r["name"].as_str()?.strip_suffix(&suffix)))
        })
        .collect();
    let Some(names) = names else { return };
    if !names.iter().all(|n| n == &names[0]) {
        return;
    }
    let long = names[0].to_ascii_lowercase();
    let Some(short) = one(effects.iter().filter_map(|s| {
        let id = s
            .strip_prefix("Effect/Talk/bit_talk_")?
            .rsplit('_')
            .next()?;
        (token(id) && id.len() >= 3 && long.starts_with(id) && long.len() - id.len() <= 1)
            .then_some(id)
    })) else {
        return;
    };
    tags.insert(
        GROWTH.into(),
        format!("offline-pre-russia-{short}-growth-v2"),
    );
    tags.insert(
        UNLOCK.into(),
        format!("offline-{short}-first-native-np-unlock-v1"),
    );
    tags.insert(ACTOR.into(), format!("temporary_{short}"));
}

fn marker(line: &str) -> Option<&str> {
    let (label, date) = line.trim().split_once(char::is_whitespace)?;
    let date = date.trim_start().as_bytes();
    (label.chars().next().is_some_and(|c| !c.is_alphanumeric())
        && (2..=32).contains(&label.chars().count())
        && date.len() > 6
        && date[..4].iter().all(u8::is_ascii_digit)
        && matches!(date[4], b'/' | b'-')
        && date[5].is_ascii_digit()
        && date.contains(&b':'))
    .then_some(label)
}

fn items(tags: &mut Tags, data: &Value) -> Result<()> {
    let mut marks = BTreeMap::<&str, BTreeSet<i64>>::new();
    for item in rows(data) {
        let Some(id) = item["id"].as_i64().filter(|n| *n > 0) else {
            continue;
        };
        if let Some(name) = item["name"].as_str().filter(|s| !s.trim().is_empty()) {
            ensure!(
                tags.insert(format!("Item {id}"), name.into()).is_none(),
                "duplicate item id {id}"
            );
        }
        if matches!(item["type"].as_i64(), Some(27 | 30))
            && let Some(detail) = item["detail"].as_str()
        {
            for m in detail.lines().filter_map(marker) {
                marks.entry(m).or_default().insert(id);
            }
        }
    }
    if let Some(label) = one(marks
        .iter()
        .filter(|(_, ids)| ids.len() >= 2)
        .map(|(k, _)| *k))
    {
        tags.insert(EXPIRY.into(), label.into());
    }
    Ok(())
}

fn catalog(tags: &mut Tags, patches: &Value, origin: Option<&str>) {
    let Some(host) = origin
        .and_then(|v| v.split_once("://"))
        .and_then(|(_, v)| v.split('/').next())
    else {
        return;
    };
    let mut sources = BTreeMap::<&str, BTreeSet<i64>>::new();
    for patch in rows(patches) {
        if let Some(id) = patch["key"]["id"].as_i64()
            && let Some((source, _)) = patch["sources"]["detail"]
                .as_str()
                .and_then(|s| s.split_once('-'))
            && token(source)
            && source.len() >= 3
            && host.split('.').any(|label| label.starts_with(source))
        {
            sources.entry(source).or_default().insert(id);
        }
    }
    if let Some(source) = one(sources
        .iter()
        .filter(|(_, ids)| ids.len() >= 2)
        .map(|(k, _)| *k))
    {
        tags.insert(
            DAILY.into(),
            format!("offline-{source}-daily-multiple-chests-v1"),
        );
    }
}

fn template(tags: &mut Tags, boot: &Value) {
    let linkage = rows(&boot["response"])
        .filter(|row| row["nid"] == "account_linkage_anx_info")
        .map(|row| &row["success"])
        .filter(|v| v["notificationType"].is_number());
    if let Some(field) = one(linkage
        .filter_map(Value::as_object)
        .flat_map(|obj| obj.iter())
        .filter(|(k, v)| {
            k.ends_with("ServerError")
                && v.is_boolean()
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .map(|(k, _)| k.as_str()))
    {
        tags.insert(ERROR.into(), field.into());
    }
    if let Some(rule) = one(rows(&boot["response"])
        .map(|row| &row["success"])
        .filter(|v| v["shop_id"] == 13000000 && v["spent_ap"].is_number())
        .filter_map(|v| v["offline_rule"].as_str())
        .filter(|s| s.starts_with("offline-") && s.ends_with("-workshop-v1")))
    {
        tags.insert(SHOP.into(), rule.into());
    }
}

fn canonical(db: &Connection, name: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut stmt = db.prepare("SELECT part,data FROM canonical WHERE name=? ORDER BY part")?;
    let mut data = stmt.query([name])?;
    let mut part = 0;
    while let Some(row) = data.next()? {
        ensure!(row.get::<_, i64>(0)? == part, "non-contiguous item data");
        bytes.extend_from_slice(row.get_ref(1)?.as_blob()?);
        part += 1;
    }
    Ok(bytes)
}

#[derive(serde::Deserialize)]
struct RewardCard {
    id: i64,
    #[serde(rename = "type")]
    kind: i64,
    name: String,
}

fn discover(db: &Connection, boot: &Value, origin: Option<&str>) -> Result<Tags> {
    let mut tags = Tags::new();
    let bytes = canonical(db, "mstItem")?;
    let items_view: Value = if bytes.is_empty() {
        record(db, "table", "mstItem")?
    } else {
        rmp_serde::from_slice(&bytes)?
    };
    items(&mut tags, &items_view)?;
    // Some login rewards reference material cards instead of items.
    let cards = canonical(db, "mstSvt")?;
    if !cards.is_empty() {
        for row in rmp_serde::from_slice::<Vec<RewardCard>>(&cards)? {
            if matches!(row.kind, 3 | 7) && row.id > 0 && !row.name.trim().is_empty() {
                tags.entry(format!("Item {}", row.id)).or_insert(row.name);
            }
        }
    }
    if let Some(battle) = metadata::<Battle>(db, "meta", "battle")?
        && let Some(teaching) = battle.runtime.teaching_battles
    {
        tutorial(&mut tags, &teaching["models"])?;
    }
    let model = record(db, "battle_extended_models", ("pre-russia", 2000411, 1, 0))?;
    if let Some(rule) = model["source"]["mechanism"].as_str() {
        chapter(&mut tags, rule);
    }
    let mut stmt=db.prepare("SELECT id FROM records WHERE kind='battle_runtime_named' AND instr(id, CAST('Effect/Talk/bit_talk_' AS BLOB))>0")?;
    let mut effects = Vec::new();
    let mut result = stmt.query([])?;
    while let Some(row) = result.next()? {
        effects.push(rmp_serde::from_slice::<String>(row.get_ref(0)?.as_blob()?)?);
    }
    starter(&mut tags, &record(db, "table", "mstConstant")?, &effects);
    catalog(&mut tags, &record(db, "patch", "mstItem")?, origin);
    template(&mut tags, boot);
    Ok(tags)
}

fn merge(mut user: Tags, auto: Tags, report: bool) -> Result<Tags> {
    let explicit = user.len();
    let mut derived = Vec::new();
    for (key, val) in &auto {
        if !user.contains_key(key) {
            user.insert(key.clone(), val.clone());
            derived.push(key.as_str());
        }
    }
    let mut missing = Vec::new();
    for k in REQUIRED.iter().copied().chain([ACTOR]) {
        if let Some(v) = user.get(k)
            && (v.trim().is_empty() || v.trim() != v)
        {
            missing.push(k);
        }
    }
    for key in [FIRST, PREFIX] {
        if auto.contains_key(key) && user.get(key) != auto.get(key) {
            missing.push(key)
        }
    }
    if auto.get(FIRST).is_some_and(|v| v != FIRST) && !user.contains_key(FORMATION) {
        missing.push(FORMATION);
    }
    let fallback = REQUIRED
        .iter()
        .copied()
        .chain([ACTOR])
        .chain(UI.iter().copied())
        .filter(|k| !user.contains_key(*k) && !missing.contains(k))
        .collect::<Vec<_>>();
    missing.sort_unstable();
    missing.dedup();
    if report {
        println!(
            "BYO labels: user={explicit} inferred={} default={} missing={}",
            derived.len(),
            fallback.len(),
            missing.len()
        );
        println!(
            "Inferred item names: {}",
            derived.iter().filter(|k| k.starts_with("Item ")).count()
        );
        println!(
            "Inferred fields: {}",
            derived
                .into_iter()
                .filter(|k| !k.starts_with("Item "))
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!("Default or inherited: {}", fallback.join(", "));
        if !missing.is_empty() {
            println!("Missing or conflicting: {}", missing.join(", "));
        }
        for key in [
            ERROR, SHOP, EXPIRY, DAILY, ACTOR, GROWTH, UNLOCK, CAP, VERSION,
        ] {
            if fallback.contains(&key) {
                println!(
                    "Note: no unique source for {key}. Using the neutral default. Set byo.labels[{key}] if your client or data requires a specific alias."
                );
            }
        }
    }
    ensure!(
        missing.is_empty(),
        "BYO labels missing or conflicting with runtime metadata: {}",
        missing.join(", ")
    );
    Ok(user)
}

pub(super) fn resolve(config: &lsg_config::Config, user: Tags, report: bool) -> Result<Tags> {
    let Some(dir) = config.business.runtime_pack.as_ref() else {
        return Ok(user);
    };
    let file = dir.join("runtime_master.sqlite");
    if !file.try_exists()? {
        return Ok(user);
    }
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let boot = match config.business.bootstrap.as_ref() {
        Some(path) if path.try_exists()? => {
            serde_json::from_slice(&std::fs::read(path)?).context("invalid bootstrap JSON")?
        }
        _ => Value::Null,
    };
    let auto = discover(&db, &boot, config.byo.script_origin.as_deref())?;
    merge(user, auto, report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn explicit_text_wins_and_missing_text_stays_optional() -> Result<()> {
        let mut tags = Tags::new();
        items(
            &mut tags,
            &json!([
                {"id":2,"name":"Second","type":27,"detail":"[until] 2031/01/01 12:00"},
                {"id":4,"name":"Fourth","type":30,"detail":"[until] 2031/01/02 12:00"}
            ]),
        )?;
        let custom = Tags::from([("Item 2".into(), "Custom".into())]);
        let merged = merge(custom, tags, false)?;
        assert_eq!(merged["Item 2"], "Custom");
        assert_eq!(merged["Item 4"], "Fourth");
        assert_eq!(merged[EXPIRY], "[until]");
        assert!(!merged.contains_key("Login bonus"));
        Ok(())
    }

    #[test]
    fn tutorial_validates_coordinates_and_explicit_policy() -> Result<()> {
        let model = json!({"key":[1000003,1],"npc_support":{"policy":{
            "quest_id":1000003,"phase":1,"offline_rule":"fixture-first-support-v1"
        }}});
        let mut tags = Tags::new();
        tutorial(&mut tags, &json!([model]))?;
        assert_eq!(tags[FORMATION], "fixture-first-support-formation-v1");
        assert!(
            merge(
                Tags::from([(FIRST.into(), "other".into())]),
                tags.clone(),
                false
            )
            .is_err()
        );
        assert!(tutorial(&mut tags, &json!([model, model])).is_err());
        tags.remove(FORMATION);
        assert!(merge(Tags::new(), tags, false).is_err());
        Ok(())
    }

    #[test]
    fn bind_only_unambiguous_template_fields() {
        let mut tags = Tags::new();
        let mut boot = json!({"response":[
            {"nid":"account_linkage_anx_info","success":{"notificationType":1,"sampleServerError":false}},
            {"success":{"shop_id":13000000,"spent_ap":1,"offline_rule":"offline-demo-workshop-v1"}}
        ]});
        template(&mut tags, &boot);
        assert_eq!(tags[ERROR], "sampleServerError");
        assert_eq!(tags[SHOP], "offline-demo-workshop-v1");
        boot["response"][0]["success"]["otherServerError"] = json!(false);
        tags.clear();
        template(&mut tags, &boot);
        assert!(!tags.contains_key(ERROR));
    }

    #[test]
    fn require_consistent_identifier_sources() {
        let mut tags = Tags::new();
        chapter(&mut tags, "offline-main-bad.path-source-v1");
        assert!(tags.is_empty());
        chapter(&mut tags, "offline-main-demo-source-v1-regular");
        assert_eq!(tags[CAP], "demoCapability");
        let constants = json!([
            {"name":"DEMO_SVT_ID1","value":800100},
            {"name":"DEMO_SVT_ID2","value":800101},
            {"name":"DEMO_SVT_ID3","value":800102}
        ]);
        starter(&mut tags, &constants, &[]);
        assert!(!tags.contains_key(ACTOR));
        starter(
            &mut tags,
            &constants,
            &["Effect/Talk/bit_talk_1_demo".into()],
        );
        assert_eq!(tags[ACTOR], "temporary_demo");
        let patches = json!([
            {"key":{"id":1},"sources":{"detail":"demo-a"}},
            {"key":{"id":2},"sources":{"detail":"demo-b"}}
        ]);
        catalog(&mut tags, &patches, None);
        assert!(!tags.contains_key(DAILY));
        catalog(&mut tags, &patches, Some("https://demo.invalid"));
        assert_eq!(tags[DAILY], "offline-demo-daily-multiple-chests-v1");
    }
}
