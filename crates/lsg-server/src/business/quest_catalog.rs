//! Exact permanent gate menu and two explicit offline welfare quest aliases.
use super::*;
pub const EMBER: i64 = 920200001;
pub const QP: i64 = 920200002;
pub const NEW_YEAR_TRIAL: i64 = 94167301;
pub fn trial(id: i64) -> bool {
    id == NEW_YEAR_TRIAL
}
pub(super) fn source(id: i64) -> i64 {
    match id {
        EMBER => 94061635,
        QP => 94061640,
        id => id,
    }
}
const DROP_GIFT: i64 = 920202002;
fn n(row: &Value, key: &str) -> i64 {
    row[key].as_i64().unwrap_or(0)
}
pub fn daily(id: i64) -> bool {
    (94006801..=94006828).contains(&id)
        || (94066101..=94066107).contains(&id)
        || (94061601..=94061640).contains(&id)
}
pub const TABLES: &[&str] = &[
    "mstQuest",
    "mstQuestRelease",
    "mstQuestPhase",
    "mstStage",
    "mstQuestPhaseDetail",
    "mstQuestPhaseIndividuality",
    "mstGift",
];

pub fn project(view: &mut Value, source: &Value, boosted: bool) -> Result<()> {
    let originals: BTreeMap<_, _> = source["mstQuest"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| (n(r, "id"), r))
        .collect();
    let selected: BTreeSet<_> = originals.keys().filter(|id| daily(**id)).copied().collect();
    ensure!(
        selected.is_empty() || selected.len() == 75,
        "incomplete standard daily master"
    );
    if !selected.is_empty() {
        let mut seen = BTreeSet::new();
        for row in rows_mut(view, "mstQuest")? {
            let id = n(row, "id");
            if !daily(id) {
                continue;
            }
            let original = originals.get(&id).context("daily source")?;
            ensure!(
                original["spotId"] == 99002
                    && original["consumeType"] == 1
                    && n(original, "actConsume") > 0
                    && original["afterClear"] == 3,
                "saved repeatable daily contract differs"
            );
            ensure!(seen.insert(id), "duplicate daily quest");
            for (key, value) in [
                ("openedAt", 1),
                ("noticeAt", 1),
                ("closedAt", i32::MAX as i64),
                ("displayHours", 0),
                ("intervalHours", 0),
            ] {
                row[key] = json!(value);
            }
        }
        ensure!(seen == selected, "projected daily identity missing");
        let releases = rows_mut(view, "mstQuestRelease")?;
        for row in releases.iter().filter(|r| daily(n(r, "questId"))) {
            ensure!(
                row["type"] == 166
                    || (94061636..=94061640).contains(&n(row, "questId"))
                        && row["type"] == 12
                        && row["targetId"] == 0
                        && row["value"] == 0,
                "unreviewed daily release condition"
            );
        }
        releases.retain(|r| !daily(n(r, "questId")) || r["type"] != 166);
    }
    if !boosted
        || ![94061635, 94061640]
            .iter()
            .all(|id| originals.contains_key(id))
    {
        return Ok(());
    }
    ensure!(
        !originals.contains_key(&EMBER) && !originals.contains_key(&QP),
        "welfare quest ID collision"
    );
    for (index, (target, base, name)) in [
        (EMBER, 94061635, crate::byo::label("Resource run A")),
        (QP, 94061640, crate::byo::label("Resource run B")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut quest = originals[&base].clone();
        for (key,value) in json!({"id":target,"name":name,"openedAt":1,"noticeAt":1,"closedAt":2147483647,"priority":999000+index,"displayHours":0,"intervalHours":0}).as_object().context("welfare quest")? {
            quest[key]=value.clone();
        }
        rows_mut(view, "mstQuest")?.push(quest);
        for table in [
            "mstQuestPhase",
            "mstStage",
            "mstQuestPhaseDetail",
            "mstQuestPhaseIndividuality",
        ] {
            for row in source[table]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["questId"] == base)
            {
                let mut row = row.clone();
                row["questId"] = json!(target);
                rows_mut(view, table)?.push(row);
            }
        }
    }
    rows_mut(view, "mstGift")?.push(welfare_gift(source)?);
    Ok(())
}

pub(super) fn welfare_gift(source: &Value) -> Result<Value> {
    let gifts = source["mstGift"].as_array().context("source gifts")?;
    ensure!(
        !gifts.iter().any(|r| r["id"] == DROP_GIFT),
        "welfare gift ID collision"
    );
    let mut gift = gifts
        .iter()
        .find(|r| {
            r["type"] == 2
                && r["objectId"] == 1
                && [
                    "args",
                    "eventGroupId",
                    "fromType",
                    "isAdd",
                    "messageId",
                    "originalNum",
                ]
                .iter()
                .all(|k| match r.get(*k) {
                    None | Some(Value::Null) => true,
                    Some(Value::Bool(v)) => !*v,
                    Some(Value::Number(v)) => v.as_i64() == Some(0),
                    Some(Value::Array(v)) => v.is_empty(),
                    Some(Value::Object(v)) => v.is_empty(),
                    Some(Value::String(v)) => v.is_empty(),
                })
        })
        .context("welfare QP gift template")?
        .clone();
    gift["id"] = json!(DROP_GIFT);
    gift["num"] = json!(40000000);
    Ok(gift)
}

pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    let master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    let cases: Vec<Value> = serde_json::from_slice(&std::fs::read(path)?)?;
    let mut reports = Vec::new();
    for case in cases {
        let mut view = Value::Object(
            TABLES
                .iter()
                .filter_map(|name| master.get(*name).map(|v| ((*name).into(), v.clone())))
                .collect(),
        );
        project(&mut view, &master, case["boosted"] == true)?;
        let (hash, bytes) = lsg_crypto_codec::master_stream::digest_overlay(&view, &json!({}))?;
        ensure!(
            case["sha256"] == hash && case["bytes"] == bytes,
            "quest menu golden digest differs"
        );
        reports.push(json!({"boosted":case["boosted"],"sha256":hash,"bytes":bytes}));
    }
    ensure!(reports.len() == 2, "both menu economies required");
    Ok(json!({"passed":true,"daily_quests":75,"welfare_quests":2,"cases":reports}))
}
