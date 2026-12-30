//! Source-bound free-stone and spirit-stone revival proposals.
use super::*;
pub const ROUTES: &[&str] = &["/battle/useContinue", "/battle/useContinueItem"];
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut master = Value::Null;
    let mut spells = None;
    let mut cases = 0;
    let mut rejected = 0;
    let mut wars = 0;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        match case["kind"].as_str().context("continuation vector kind")? {
            "header" => {
                ensure!(master.is_null(), "duplicate continuation header");
                master = case["master"].clone();
                spells = master
                    .get("mstCommandSpell")
                    .map(|_| command_spells::Rules::load(&master))
                    .transpose()?;
            }
            "war" => {
                ensure!(
                    json!(quest_war::war(&master, n(&case, "quest")?)?) == case["expected"],
                    "source chapter association differs"
                );
                wars += 1;
            }
            "transition" => {
                let mut tables = case["tables"].clone();
                let prior = n(&case, "prior")?;
                let id = n(&case["tables"]["battle"][0], "id")?;
                let mut counters = BTreeMap::from([
                    (command_spells::revival_key(id), prior),
                    (operation_key(id), prior),
                ]);
                let result = plan(
                    &master,
                    &mut tables,
                    &mut counters,
                    Request {
                        path: case["path"].as_str().context("continuation path")?,
                        fields: case["fields"].as_object().context("continuation fields")?,
                        at: n(&case, "at")?,
                        boosted: case["profile"] == "offline_boosted",
                        spells: spells.as_ref(),
                    },
                );
                if case["rejected"] == true {
                    ensure!(
                        result.is_err(),
                        "source-rejected continuation accepted quest {} variant {}",
                        case["quest"],
                        case["variant"]
                    );
                    rejected += 1;
                } else {
                    let detail = result.with_context(|| {
                        format!(
                            "continuation {} {} {}",
                            case["quest"], case["profile"], case["variant"]
                        )
                    })?;
                    ensure!(
                        tables == case["expected"]
                            && detail == case["detail"]
                            && json!(counters[&command_spells::revival_key(id)])
                                == case["successful_count"]
                            && json!(counters[&operation_key(id)]) == case["operations"],
                        "continuation proposal differs quest {} profile {} variant {}: actual {} expected {}",
                        case["quest"],
                        case["profile"],
                        case["variant"],
                        detail,
                        case["detail"]
                    );
                }
                cases += 1;
            }
            _ => bail!("unknown continuation vector kind"),
        }
    }
    ensure!(wars > 0 && cases > 0, "continuation vectors empty");
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"chapter_associations":wars,"complete_masters_decoded":0}),
    )
}
const TRANSPORT: &[&str] = &[
    "userId",
    "authKey",
    "appVer",
    "dateVer",
    "lastAccessTime",
    "verCode",
    "idempotencyKey",
    "dataVer",
    "authCode",
];
pub(super) struct Request<'a> {
    pub path: &'a str,
    pub fields: &'a Fields,
    pub at: i64,
    pub boosted: bool,
    pub spells: Option<&'a command_spells::Rules>,
}
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("continuation integer {k}"))
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64() != Some(0.0),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
    }
}
fn hash(v: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(v)?))
}
pub(super) fn operation_key(id: i64) -> String {
    format!("a23:battle:{id}:control-operations")
}
pub(super) fn admit(
    master: &Value,
    tables: &Value,
    path: &str,
    fields: &Fields,
    prior: i64,
) -> Result<(i64, i64)> {
    let names: &[&str] = match path {
        "/battle/useContinue" => &["battleId", "usedTurnList", "continueNum"],
        "/battle/useContinueItem" => &["battleId", "continueNum", "useItemId", "useItemNum"],
        "/battle/commandSpell" => &["battleId", "commandSpellId", "usedTurnList", "continueNum"],
        _ => bail!("unknown continuation route"),
    };
    ensure!(
        names.iter().all(|k| fields.contains_key(k))
            && fields
                .keys()
                .all(|k| names.contains(&k.as_str()) || TRANSPORT.contains(&k.as_str())),
        "exact continuation fields required"
    );
    for name in names {
        ensure!(
            lsg_crypto_codec::json_encode(&fields[*name])?.len()
                <= if *name == "usedTurnList" { 1024 } else { 32 },
            "continuation field too large"
        );
        if *name == "usedTurnList" {
            let turns = array_field(fields, name)?;
            ensure!(
                !turns.is_empty()
                    && turns.len() <= 64
                    && turns.iter().all(|v| v
                        .as_i64()
                        .is_some_and(|n| (0..=i32::MAX as i64).contains(&n))),
                "bounded continuation wave turns required"
            );
        } else {
            let v = number(fields, name)?;
            ensure!(
                v > 0 && (*name == "battleId" || v <= i32::MAX as i64),
                "positive native continuation integer required"
            );
        }
    }
    if path == "/battle/commandSpell" {
        ensure!(
            [1, 2, 9].contains(&number(fields, "commandSpellId")?),
            "unknown permanent command spell"
        );
    }
    if path == "/battle/useContinueItem" {
        ensure!(
            number(fields, "useItemNum")? == 1,
            "one spirit stone per revival required"
        );
    }
    ensure!(
        rows(tables, "battle")?.len() == 1 && rows(tables, "userGame")?.len() == 1,
        "one active owned continuation battle required"
    );
    let battle = &tables["battle"][0];
    let id = n(battle, "id")?;
    ensure!(
        battle["userId"] == tables["userGame"][0]["userId"]
            && n(battle, "userId")? > 0
            && id == number(fields, "battleId")?,
        "continuation battle ownership differs"
    );
    ensure!(
        prior >= 0 && number(fields, "continueNum")?.checked_sub(1) == Some(prior),
        "one-based continuation count differs"
    );
    if fields.contains_key("usedTurnList") {
        ensure!(
            array_field(fields, "usedTurnList")?.len()
                <= rows(&battle["battleInfo"], "enemyDeck")?.len(),
            "continuation wave count exceeds battle"
        );
    }
    command_spells::permit_revival(master, battle)?;
    let q = match n(battle, "questId")? {
        quest_catalog::EMBER => 94061635,
        quest_catalog::QP => 94061640,
        q => q,
    };
    let quest = rows(master, "mstQuest")?
        .iter()
        .find(|r| r["id"] == q)
        .context("continuation quest")?;
    ensure!(
        master["mstSpot"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["id"] == quest["spotId"])
            .count()
            <= 1,
        "duplicate continuation quest spot"
    );
    let war = quest_war::war(master, q)?.context("continuation chapter source missing")?;
    Ok((id, war))
}
pub(super) fn plan(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    request: Request<'_>,
) -> Result<Value> {
    let Request {
        path,
        fields,
        at,
        boosted,
        spells,
    } = request;
    ensure!(at > 0, "positive continuation clock required");
    ensure!(
        boosted
            || !matches!(
                tables["battle"][0]["questId"].as_i64(),
                Some(quest_catalog::EMBER | quest_catalog::QP)
            ),
        "canonical continuation has no welfare quest source"
    );
    let id = number(fields, "battleId")?;
    let key = command_spells::revival_key(id);
    let prior = counters.get(&key).copied().unwrap_or(0);
    // Native command spells number each control operation, including NP
    // charges that do not revive the party. Stone revivals keep their own count.
    let operations = counters.get(&operation_key(id)).copied().unwrap_or(prior);
    ensure!(
        prior >= 0 && operations >= prior,
        "invalid battle control counters"
    );
    let ordinal = if path == "/battle/commandSpell" {
        operations
    } else {
        prior
    };
    let (_, war) = admit(master, tables, path, fields, ordinal)?;
    let next_operation = operations
        .checked_add(1)
        .context("continuation operation count exhausted")?;
    let revival = path != "/battle/commandSpell" || number(fields, "commandSpellId")? == 2;
    let debit = if path == "/battle/commandSpell" {
        let (game, debit) = spells
            .context("permanent command spell definitions missing")?
            .debit(
                &tables["userGame"][0],
                number(fields, "commandSpellId")?,
                at,
            )?;
        tables["userGame"] = json!([game]);
        debit
    } else if path == "/battle/useContinue" {
        let game = &mut tables["userGame"][0];
        let free = n(game, "freeStone")?;
        let paid = n(game, "chargeStone")?;
        let total = n(game, "stone")?;
        ensure!(
            free >= 1 && paid >= 0 && free.checked_add(paid) == Some(total),
            "one free stone and consistent wallet required"
        );
        game["freeStone"] = json!(free - 1);
        game["stone"] = json!(total - 1);
        game["updatedAt"] = json!(at);
        json!({"kind":"free-stone","free_spent":1,"paid_spent":0})
    } else {
        ensure!(
            path == "/battle/useContinueItem",
            "stone continuation proposal required"
        );
        let item_id = number(fields, "useItemId")?;
        let mut eligibility = spirit(master, &tables["battle"][0], item_id, war, at, boosted)?;
        if boosted {
            eligibility["period_override"] = json!(true);
            eligibility["economy_policy"] = json!("offline-boosted-economy-v1");
        }
        let scope = tables["userGame"][0]["userId"].clone();
        let owned = rows_mut(tables, "userItem")?;
        ensure!(
            owned.iter().filter(|r| r["itemId"] == item_id).count() == 1,
            "one owned spirit stone row required"
        );
        let row = owned
            .iter_mut()
            .find(|r| r["itemId"] == item_id)
            .context("owned spirit stone")?;
        let before = n(row, "num")?;
        ensure!(
            row["userId"] == scope && before >= 1,
            "owned spirit stone required"
        );
        row["num"] = json!(before - 1);
        row["updatedAt"] = json!(at);
        json!({"kind":"spirit-stone","item_id":item_id,"consumed":1,"before":before,"after":before-1,"item_sha256":eligibility["source"]["item_sha256"],"eligibility":eligibility})
    };
    counters.insert(key, prior + i64::from(revival));
    counters.insert(operation_key(id), next_operation);
    Ok(
        json!({"version":"offline-local-battle-continuation-v1","battle_id":id,"prior_successful_count":prior,"successful_count":prior+i64::from(revival),"reported_native_count":number(fields,"continueNum")?,"debit":debit,"battle_unchanged":true,"victory_granted":false,"resurrection_effects_client_side":true}),
    )
}
fn spirit(
    master: &Value,
    battle: &Value,
    item_id: i64,
    war: i64,
    at: i64,
    boosted: bool,
) -> Result<Value> {
    let q = n(battle, "questId")?;
    let p = n(battle, "questPhase")?;
    let quests: Vec<_> = rows(master, "mstQuest")?
        .iter()
        .filter(|r| r["id"] == q)
        .collect();
    ensure!(quests.len() == 1, "spirit stone main quest source required");
    let quest = quests[0];
    let main = (100..=108).contains(&war)
        || (201..=204).contains(&war)
        || war == 300
        || (301..=311).contains(&war)
        || (400..=407).contains(&war)
        || [500, 501, 503, 9128, 9135].contains(&war);
    ensure!(
        main && (quest["type"] == 1
            || war == 108 && quest["type"] == 5 && (1000830..=1000836).contains(&q))
            && !(850..=856).contains(&(q % 1000000)),
        "spirit stone requires scoped personal main story"
    );
    let items: Vec<_> = rows(master, "mstItem")?
        .iter()
        .filter(|r| r["id"] == item_id)
        .collect();
    ensure!(items.len() == 1, "spirit stone source missing");
    let mut item = items[0].clone();
    if boosted {
        if [94065901, 94163601].contains(&item_id) {
            item["startedAt"] = json!(1);
            item["endedAt"] = json!(i32::MAX);
            item["detail"] = json!(
                item["detail"]
                    .as_str()
                    .unwrap_or("")
                    .split(crate::byo::label("Expiry marker"))
                    .next()
                    .unwrap_or("")
                    .trim_end()
            );
        }
        if item["type"] != 29 {
            let value = item["maxNum"].as_i64().unwrap_or(0);
            item["maxNum"] = json!(if value == 0 {
                999999999
            } else {
                value.min(999999999)
            });
        }
    }
    ensure!(
        item["type"] == 27
            && item["imageId"] == 94054401
            && n(&item, "startedAt")? <= at
            && at <= n(&item, "endedAt")?,
        "spirit stone identity or period differs"
    );
    let overrides: BTreeSet<_> = rows(master, "mstEventCampaign")?
        .iter()
        .filter(|r| {
            r["target"] == 28 && r["value"] == 94163601
                || r["target"] == 30
                    && r["targetIds"]
                        .as_array()
                        .is_some_and(|v| v.contains(&json!(94065901)))
        })
        .filter_map(|r| r["eventId"].as_i64())
        .collect();
    let mut matches = Vec::new();
    for campaign in rows(master, "mstEventCampaign")?
        .iter()
        .filter(|r| r["target"] == 28 && r["value"] == item_id)
    {
        let events: Vec<_> = rows(master, "mstEvent")?
            .iter()
            .filter(|r| r["id"] == campaign["eventId"])
            .collect();
        ensure!(events.len() == 1, "spirit stone event source differs");
        let mut event = events[0].clone();
        if boosted
            && event["id"]
                .as_i64()
                .is_some_and(|id| overrides.contains(&id))
        {
            event["startedAt"] = json!(1);
            event["endedAt"] = json!(i32::MAX);
            event["finishedAt"] = json!(i32::MAX);
        }
        if at < n(&event, "startedAt")? || at > n(&event, "endedAt")? {
            continue;
        }
        ensure!(
            campaign["groupId"] == 0
                && campaign["priority"] == 0
                && campaign["calcType"] == 2
                && !truth(&campaign["script"])
                && !truth(&event["script"])
                && event["type"] == 7
                && event["openType"] == 1
                && !truth(&event["baseEventId"])
                && !truth(&event["openHours"])
                && !truth(&event["intervalHours"]),
            "complex spirit stone campaign unsupported"
        );
        ensure!(
            !rows(master, "mstEventFilter")?
                .iter()
                .any(|r| r["id"] == event["id"] && r["type"] == 0),
            "spirit stone event filters unsupported"
        );
        let groups: Vec<_> = rows(master, "mstWarGroup")?
            .iter()
            .filter(|r| {
                campaign["targetIds"]
                    .as_array()
                    .is_some_and(|ids| ids.contains(&r["id"]))
                    && r["warId"] == war
                    && r["questAfterClear"] == quest["afterClear"]
                    && r["questType"] == quest["type"]
            })
            .cloned()
            .collect();
        let listed: Vec<_> = rows(master, "mstEventQuest")?
            .iter()
            .filter(|r| {
                r["eventId"] == event["id"]
                    && r["questId"] == q
                    && (r["phase"] == 0 || r["phase"] == p)
            })
            .cloned()
            .collect();
        if groups.is_empty() && listed.is_empty() {
            continue;
        }
        ensure!(
            listed.iter().all(|r| r["isExcepted"] == 0),
            "exceptional spirit stone quest unsupported"
        );
        matches.push(json!({"campaign_sha256":hash(campaign)?,"event_sha256":hash(&event)?,"item_sha256":hash(&item)?,"group_rows":groups,"event_quest_rows":listed,"event_id":event["id"],"item_id":item_id}));
    }
    ensure!(
        matches.len() == 1,
        "one active source-bound spirit campaign required"
    );
    Ok(
        json!({"version":"offline-native-spirit-stone-eligibility-v1","quest_id":q,"phase":p,"war_id":war,"source":matches[0],"period_override":false}),
    )
}

#[test]
fn successive_np_charges_advance_operation_not_revival() -> Result<()> {
    let master = json!({"mstQuest":[{"id":7,"spotId":8,"flag":0}],"mstSpot":[{"id":8,"warId":1}],
        "mstQuestPhase":[{"questId":7,"phase":1}],
        "mstConstant":[{"name":"MAX_COMMAND_SPELL","value":3},{"name":"ONE_COMMAND_SPELL","value":86400},{"name":"COMMAND_SPELL_RECOVER_AT","value":0}],
        "mstCommandSpell":[{"id":1,"type":1,"consume":1,"funcId":[452]},{"id":9,"type":1,"consume":1,"funcId":[464]},{"id":2,"type":2,"consume":3,"funcId":[1]}]});
    let spells = command_spells::Rules::load(&master)?;
    let mut tables = json!({"userGame":[{"userId":1,"commandSpellUseAt":0,"commandSpellRecoverAt":0}],
        "battle":[{"id":42,"userId":1,"questId":7,"questPhase":1,"battleInfo":{"enemyDeck":[{}]}}]});
    let mut counts = BTreeMap::new();
    let charge = |t: &mut Value, c: &mut BTreeMap<String, i64>, num: i64| {
        let fields =
            json!({"battleId":42,"commandSpellId":9,"continueNum":num,"usedTurnList":[num]});
        plan(
            &master,
            t,
            c,
            Request {
                path: "/battle/commandSpell",
                fields: fields.as_object().unwrap(),
                at: 100000,
                boosted: true,
                spells: Some(&spells),
            },
        )
    };
    for n in 1..=3 {
        charge(&mut tables, &mut counts, n)?;
        assert_eq!(counts[&operation_key(42)], n);
        assert_eq!(counts[&command_spells::revival_key(42)], 0);
        assert_eq!(spells.available(&tables["userGame"][0], 100000)?, 3 - n);
        let snapshot = (tables.clone(), counts.clone());
        for invalid in [n, n + 2] {
            assert!(charge(&mut tables, &mut counts, invalid).is_err());
        }
        assert_eq!((&tables, &counts), (&snapshot.0, &snapshot.1));
    }
    assert!(charge(&mut tables, &mut counts, 4).is_err());
    Ok(())
}
