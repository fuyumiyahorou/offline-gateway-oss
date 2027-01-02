//! Native battle proposals. The gateway publishes tables, counters and seals in
//! one WAL commit; this module never writes a database or invokes Python.
use super::*;
mod branch;
mod extension;
pub use extension::verify as verify_extension;
mod features_http;
mod notice_http;
pub use notice_http::verify as verify_notice_http;
mod ort;
mod parallel;
mod parallel_http;
mod teaching;
mod teaching_http;
pub use features_http::verify as verify_http_features;
pub use features_http::verify_chapters as verify_http_chapters;
pub use parallel::verify as verify_parallel;
pub use parallel_http::verify as verify_http_parallel;
pub use parallel_http::verify_scenarios as verify_http_replay_scenarios;
pub use teaching::verify as verify_teaching;
pub use teaching_http::{prepare_first_deck, verify as verify_http_teaching, verify_with_panel};

pub const ROUTES: &[&str] = &["/battle/setup", "/battle/result"];

fn mystic(q: i64) -> bool {
    (94001301..=94001303).contains(&q)
}

fn admit_mystic(master: &Value, tables: &Value, q: i64, p: i64, at: i64) -> Result<()> {
    let quest = rows(master, "mstQuest")?
        .iter()
        .find(|r| r["id"] == q)
        .context("equipment quest")?;
    ensure!(
        mystic(q)
            && (1..=3).contains(&p)
            && quest["type"] == 5
            && quest["openedAt"].as_i64().is_some_and(|t| t <= at)
            && quest["closedAt"].as_i64().is_some_and(|t| t > at)
            && rows(master, "mstQuestPhase")?
                .iter()
                .any(|r| r["questId"] == q && r["phase"] == p),
        "closed or unknown equipment phase"
    );
    let old = rows(tables, "userQuest")?
        .iter()
        .find(|r| r["questId"] == q);
    ensure!(
        old.map_or(p == 1, |r| r["clearNum"] == 0 && r["questPhase"] == p - 1),
        "equipment phases must be cleared in order"
    );
    Ok(())
}

#[test]
fn equipment_phases_in_order_and_reward_once() -> Result<()> {
    for q in 94001301..=94001303 {
        let master = json!({"mstQuest":[{"id":q,"type":5,"openedAt":1,"closedAt":10}],
            "mstQuestPhase":[{"questId":q,"phase":1},{"questId":q,"phase":3}],
            "mstGift":[{"id":700020,"type":5,"objectId":20}]});
        let entry = json!({"quest":{"giftId":700020},"phase":{"giftId":0}});
        let mut t = json!({"userQuest":[]});
        admit_mystic(&master, &t, q, 1, 5)?;
        assert!(admit_mystic(&master, &t, q, 3, 5).is_err());
        assert!(admit_mystic(&master, &t, q, 1, 10).is_err());
        t["userQuest"] = json!([{"questId":q,"questPhase":2,"clearNum":0}]);
        admit_mystic(&master, &t, q, 3, 5)?;
        assert_eq!(
            clear_gifts(&master, &entry, &t["userQuest"][0], 3, 3)?.len(),
            1
        );
        t["userQuest"][0]["clearNum"] = json!(1);
        assert!(admit_mystic(&master, &t, q, 3, 5).is_err());
        assert!(clear_gifts(&master, &entry, &t["userQuest"][0], 3, 3)?.is_empty());
    }
    Ok(())
}
#[test]
fn tower_finale_and_grail_survive_reset_without_duplicate_grants() -> Result<()> {
    let master = json!({"_history":[{"quests":[{"id":94057400,"finale":[
        {"type":1,"objectId":9405100,"num":4}]}]}],
        "mstGift":[{"id":42,"type":2,"objectId":7999,"num":1}]});
    let entry = json!({"quest":{"id":94057400,"giftId":42},"phase":{"giftId":0}});
    let mut counts = BTreeMap::new();
    assert!(clear_gifts(&master, &entry, &Value::Null, 1, 2)?.is_empty());
    for expected in [2, 0] {
        let mut gifts = clear_gifts(&master, &entry, &Value::Null, 2, 2)?;
        assert_eq!(gifts[1]["num"], 4);
        historical::guard_clear(&json!({}), &mut counts, &mut gifts, (94057400, 2))?;
        assert_eq!(gifts.len(), expected);
    }
    Ok(())
}

fn clear_gifts(
    master: &Value,
    entry: &Value,
    old: &Value,
    p: i64,
    last: i64,
) -> Result<Vec<Value>> {
    let mut gifts = Vec::new();
    if old.is_null()
        || old["questPhase"].as_i64().context("previous clear phase")? < p && old["clearNum"] == 0
    {
        for gid in [
            if p == last {
                entry["quest"]["giftId"].as_i64().unwrap_or(0)
            } else {
                0
            },
            entry["phase"]["giftId"].as_i64().unwrap_or(0),
        ] {
            if gid == 0 {
                continue;
            }
            let group = pack::group(master, "mstGift", gid)?;
            ensure!(!group.is_empty(), "first-clear gift group absent");
            gifts.extend(group);
        }
        if p == last
            && let Some(q) = entry["quest"]["id"].as_i64()
            && let Some(f) = historical::family(master, q)
            && let Some(node) = rows(f, "quests")?.iter().find(|r| r["id"] == q)
            && let Some(extra) = node["finale"].as_array()
        {
            gifts.extend(extra.iter().cloned());
        }
    }
    Ok(gifts)
}
// Trial setup may already have advanced questPhase to 1 while clearNum remains 0.
// Preserve its first-clear ticket through the final battle result.
fn trial_first_clear_gifts(master: &Value, old: &Value, gifts: &mut Vec<Value>) -> Result<()> {
    if old["clearNum"] == 0 && gifts.is_empty() {
        let source = pack::group(master, "mstGift", 15000)?;
        ensure!(source.len() == 1, "unique New Year trial source gift");
        gifts.extend(source);
    }
    Ok(())
}
#[test]
fn trial_ticket_survives_setup_without_duplicate_rewards() -> Result<()> {
    let gift = json!({"id":15000,"type":1,"num":1});
    let master = json!({"mstGift":[gift]});
    let pending = json!({"questPhase":1,"clearNum":0});
    let mut gifts = Vec::new();
    trial_first_clear_gifts(&master, &pending, &mut gifts)?;
    trial_first_clear_gifts(&master, &pending, &mut gifts)?;
    assert_eq!(gifts, vec![gift]);
    gifts.clear();
    trial_first_clear_gifts(&master, &json!({"questPhase":1,"clearNum":1}), &mut gifts)?;
    assert!(gifts.is_empty());
    assert!(trial_first_clear_gifts(&json!({"mstGift":[]}), &pending, &mut gifts).is_err());
    Ok(())
}

// A mixed history clear can award recruitment and points together. Route
// only master-bound points belonging to this family through the same
// inventory path used for item-only history clears.
fn history_point(master: &Value, quest: i64, gift: &Value) -> Result<bool> {
    let Some(family) = historical::family(master, quest) else {
        return Ok(false);
    };
    if gift["type"] != 2 {
        return Ok(false);
    }
    let Some(item) = rows(master, "mstItem")?
        .iter()
        .find(|i| i["id"] == gift["objectId"] && i["type"] == 14)
    else {
        return Ok(false);
    };
    ensure!(
        item["eventId"].as_i64().is_some_and(|id| id > 0)
            && rows(family, "events")?.contains(&item["eventId"])
            && item["isPresent"] == false
            && item["eventGroupId"] == 0
            && item["script"]["eventId"] == item["eventId"]
            && pack::group(
                master,
                "mstGift",
                gift["id"].as_i64().context("history gift ID")?
            )?
            .contains(gift),
        "history points outside reward family"
    );
    Ok(true)
}

#[test]
fn unrelated_event_points_are_rejected() {
    let master = json!({"_history":[{"events":[9],"quests":[{"id":17}]}],
        "mstItem":[{"id":21,"type":14,"eventId":10,"eventGroupId":0,"isPresent":false,"script":{"eventId":10}}]});
    let gift = json!({"id":40,"type":2,"objectId":21});
    assert!(history_point(&master, 17, &gift).is_err());
    assert!(!history_point(&master, 18, &gift).unwrap());
}

#[test]
fn history_points_require_the_exact_family_gift() -> Result<()> {
    let gift = json!({"id":40,"type":2,"objectId":21,"num":20});
    let master = json!({"_history":[{"events":[9],"quests":[{"id":17}]}],
        "mstGift":[gift],"mstItem":[{"id":21,"type":14,"eventId":9,"eventGroupId":0,"isPresent":false,"script":{"eventId":9}}]});
    assert!(history_point(&master, 17, &gift)?);
    assert!(historical::can_display("history", &gift));
    let mut altered = gift;
    altered["num"] = json!(30);
    assert!(history_point(&master, 17, &altered).is_err());
    Ok(())
}

fn progress_clear(
    private: bool,
    master: &Value,
    tables: Value,
    counters: &BTreeMap<String, i64>,
    request: story_delivery::Request<'_>,
) -> Result<(Value, BTreeMap<String, i64>, Vec<Value>)> {
    let mut gifts = request.gifts.to_vec();
    let at = request.at;
    let boosted = request.boosted;
    let free = rows(master, "mstQuest")?
        .iter()
        .any(|r| r["id"] == request.key.0 && r["type"] == 2);
    let rule = story_item_rewards::ClearRule::for_quest(
        master,
        request.key.0,
        private && boosted && request.domain == "main",
        boosted && free,
    )?;
    if boosted {
        for gift in &mut gifts {
            rule.scale(gift)?;
        }
    }
    // The post-teaching phases retain the source's direct EXP-card first-clear
    // gifts. General story delivery begins at the following quest node.
    if (1000001..=1000003).contains(&request.key.0) {
        let mut after = tables;
        let mut counts = counters.clone();
        let mut display = Vec::new();
        for gift in &gifts {
            if gift["type"] == 2 {
                let (_, infos) = story_item_rewards::apply_to(
                    master,
                    &mut after,
                    std::slice::from_ref(gift),
                    at,
                    boosted,
                    rule,
                )?;
                display.push(json!({"type":2,"objectId":gift["objectId"],"num":infos[0]["num"],"userSvtId":0,"isNew":false,"isGetEffect":false,"limitCount":gift["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
                continue;
            }
            ensure!(
                gift["type"] == 1
                    && gift["lv"] == 1
                    && gift["limitCount"] == 0
                    && rows(master, "mstSvt")?
                        .iter()
                        .any(|r| r["id"] == gift["objectId"] && r["type"] == 3),
                "post-teaching first-clear EXP card required"
            );
            let reserved: Vec<_> = after["battle"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|b| b["battleInfo"]["userSvt"].as_array().into_iter().flatten())
                .map(|r| r["id"].as_i64().context("reserved battle actor"))
                .collect::<Result<_>>()?;
            let had_allocator = counts.contains_key("alloc:card");
            let native = if had_allocator {
                present::grant_battle(
                    master,
                    &mut after,
                    &mut counts,
                    std::slice::from_ref(gift),
                    at,
                    &reserved,
                )?
            } else {
                let mut used: BTreeSet<_> = rows(&after, "userSvt")?
                    .iter()
                    .chain(rows(&after, "userSvtStorage")?)
                    .map(|r| r["id"].as_i64().context("owned card identity"))
                    .collect::<Result<_>>()?;
                let mut id = used
                    .iter()
                    .copied()
                    .chain(std::iter::once(
                        counts.get("tutorial:card_id").copied().unwrap_or(1),
                    ))
                    .max()
                    .context("tutorial card watermark")?
                    .checked_add(1)
                    .context("tutorial card identity exhausted")?;
                let quantity = gift["num"]
                    .as_i64()
                    .filter(|v| *v > 0 && *v <= i64::from(i32::MAX))
                    .context("first-clear card quantity")?;
                let mut granted = Vec::new();
                for _ in 0..quantity {
                    while used.contains(&id) || reserved.contains(&id) {
                        id = id
                            .checked_add(1)
                            .context("tutorial card identity exhausted")?;
                    }
                    let card = account::card(
                        master,
                        json!(request.scope),
                        gift["objectId"].as_i64().context("first-clear EXP card")?,
                        id,
                        at,
                    )?;
                    rows_mut(&mut after, "userSvt")?.push(card);
                    granted.push(json!({"userSvtId":id}));
                    used.insert(id);
                    id = id
                        .checked_add(1)
                        .context("tutorial card identity exhausted")?;
                }
                json!({"getSvts":granted})
            };
            for row in rows(&native, "getSvts")? {
                let id = row["userSvtId"].as_i64().context("first-clear card ID")?;
                counts.insert("tutorial:card_id".into(), id);
                display.push(json!({"type":1,"objectId":gift["objectId"],"num":1,"userSvtId":id,"isNew":false,"isGetEffect":false,"limitCount":0,"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
            }
        }
        return Ok((after, counts, display));
    }
    let (mut after, counts, direct, detail) = story_delivery::issue_staged(
        master,
        tables,
        counters,
        story_delivery::Request {
            gifts: &gifts,
            ..request
        },
    )?;
    let mut display = Vec::new();
    for gift in detail["extra_rewards"].as_array().into_iter().flatten() {
        display.push(json!({"type":gift["type"],"objectId":gift["objectId"],"num":gift["num"],"isNew":false,"isGetEffect":false,"userSvtId":0,"limitCount":gift["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
    }
    // Interlude rights are already credited by issue. Only project their native icons.
    for right in detail["main_interlude"]["rights"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if matches!(
            right["kind"].as_str(),
            Some("saved-event-item" | "saved-permanent-item")
        ) {
            let gift = &right["source"];
            display.push(json!({"type":2,"objectId":gift["objectId"],"num":gift["num"],"userSvtId":0,"isNew":false,"isGetEffect":false,"limitCount":0,"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
        }
    }
    for rights in [
        &detail["costume_rights"]["rights"],
        &detail["progress_gifts"]["mystic_equipment"],
    ] {
        for right in rights.as_array().into_iter().flatten() {
            let gift = &right["gift"];
            display.push(json!({"type":gift["type"],"objectId":gift["objectId"],"num":1,"isNew":right["granted"],"isGetEffect":false,"userSvtId":0,"limitCount":0,"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
        }
    }
    let mut ordinary = Vec::new();
    for gift in direct {
        if history_point(master, request.key.0, &gift)? {
            let item = gift["objectId"].as_i64().context("history point item")?;
            let amount = gift["num"].as_i64().context("history point amount")?;
            present::item_credit(master, &mut after, item, amount, at)?;
            display.push(json!({"type":2,"objectId":item,"num":amount,"isNew":false,"isGetEffect":false,"userSvtId":0,"limitCount":gift["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
        } else {
            ordinary.push(gift);
        }
    }
    let direct = ordinary;
    if !direct.is_empty() {
        let (_, infos) =
            story_item_rewards::apply_to(master, &mut after, &direct, at, boosted, rule)?;
        ensure!(
            infos.as_array().is_some_and(|v| v.len() == direct.len()),
            "clear item display coverage"
        );
        for (gift, info) in direct.iter().zip(infos.as_array().context("clear infos")?) {
            display.push(json!({"type":gift["type"],"objectId":gift["objectId"],"num":info["num"],"isNew":false,"isGetEffect":false,"userSvtId":0,"limitCount":gift["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
        }
    }
    Ok((after, counts, display))
}
pub(super) fn pre_free(master: &Value, q: i64) -> Result<bool> {
    Ok(rows(master, "mstQuest")?
        .iter()
        .any(|r| r["id"] == q && r["type"] == 2)
        && quest_war::war(master, q)?
            .is_some_and(|w| (100..=108).contains(&w) || (201..=204).contains(&w) || w == 300))
}
fn admit_free(master: &Value, tables: &Value, q: i64, p: i64, at: i64) -> Result<()> {
    let quest = rows(master, "mstQuest")?
        .iter()
        .find(|r| r["id"] == q)
        .context("Free declaration")?;
    ensure!(
        pre_free(master, q)? && !(850..=856).contains(&(q % 1000000)),
        "personal chapter Free required"
    );
    let phases: Vec<_> = rows(master, "mstQuestPhase")?
        .iter()
        .filter(|r| r["questId"] == q)
        .collect();
    ensure!(
        phases.iter().filter(|r| r["phase"] == p).count() == 1,
        "unique Free phase"
    );
    let details: Vec<_> = rows(master, "mstQuestPhaseDetail")?
        .iter()
        .filter(|r| r["questId"] == q && r["phase"] == p)
        .collect();
    ensure!(
        details.len() <= 1
            && details.first().copied().unwrap_or(quest)["flag"]
                .as_i64()
                .is_some_and(|v| v >= 0 && v & 16 == 0),
        "Free source continuation flags"
    );
    let previous: Vec<_> = rows(tables, "userQuest")?
        .iter()
        .filter(|r| r["questId"] == q)
        .collect();
    ensure!(previous.len() <= 1, "unique Free history");
    let before = previous
        .first()
        .and_then(|r| r["questPhase"].as_i64())
        .unwrap_or(0);
    let clears = previous
        .first()
        .and_then(|r| r["clearNum"].as_i64())
        .unwrap_or(0);
    let last = phases
        .iter()
        .filter_map(|r| r["phase"].as_i64())
        .max()
        .context("last Free phase")?;
    ensure!(
        if clears > 0 {
            quest["afterClear"] == 3 && p == last
        } else {
            before.checked_add(1) == Some(p)
        },
        "next unfinished or final repeatable Free phase required"
    );
    let scope = tables["userGame"][0]["userId"]
        .as_i64()
        .context("Free account scope")?;
    let proof = main_release::Gate::new(master)?.observe_free(tables, scope, q, p, at)?;
    ensure!(
        proof["predicate_value"] == true && proof["route"] == "battle",
        "Free source prerequisites absent or unknown"
    );
    Ok(())
}
pub(super) struct Setup<'a> {
    pub fields: &'a Fields,
    pub at: i64,
    pub seed: i64,
    pub selection: Option<&'a Value>,
}
pub(super) struct Settlement<'a> {
    pub report: &'a Value,
    pub receipt: &'a Value,
    pub at: i64,
}
pub(super) fn frozen_boosted(receipt: &Value) -> Result<bool> {
    let policy = &receipt["frozen"]["phase_qp"];
    ensure!(policy.is_object(), "frozen phase reward policy missing");
    if let Some(profile) = policy.get("economy_profile") {
        ensure!(
            profile == "offline_boosted"
                && policy["economy_policy"] == "offline-boosted-economy-v1",
            "unknown frozen battle economy"
        );
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Exercise the actual authenticated Axum routes on disposable account pairs.
/// No listener, source database write, or second complete master is involved.
pub async fn verify_http(source: &Config, loopback: bool) -> Result<Value> {
    verify_http_support(source, loopback, "none").await
}
pub async fn verify_http_free(source: &Config) -> Result<Value> {
    verify_http_quest_profiles(source, "free").await
}
pub async fn verify_http_main(source: &Config) -> Result<Value> {
    verify_http_quest_profiles(source, "main").await
}
pub async fn verify_http_chapter(source: &Config) -> Result<Value> {
    verify_http_quest_profiles(source, "chapter").await
}
pub async fn verify_http_main_ap(source: &Config) -> Result<Value> {
    let mut modes = Vec::new();
    for mode in ["main-ap-zero", "main-ap-discount"] {
        modes.push(json!({"mode":mode,"result":verify_http_quest_profiles(source,mode).await?}));
    }
    Ok(json!({"passed":true,"modes":modes,"serial_complete_server_shutdown":true}))
}
async fn verify_http_quest_profiles(source: &Config, mode: &str) -> Result<Value> {
    let mut profiles = Vec::new();
    for profile in ["canonical", "offline_boosted"] {
        let mut config = source.clone();
        config.business.economy = profile.into();
        profiles.push(
            json!({"profile":profile,"result":verify_http_support(&config,true,mode).await?}),
        );
    }
    Ok(json!({"passed":true,"profiles":profiles,"serial_complete_server_shutdown":true}))
}
pub async fn verify_http_support(
    source: &Config,
    loopback: bool,
    support_mode: &str,
) -> Result<Value> {
    ensure!(
        [
            "none",
            "friend",
            "npc",
            "free",
            "main",
            "chapter",
            "main-ap-zero",
            "main-ap-discount"
        ]
        .contains(&support_mode),
        "HTTP support mode"
    );
    use std::{io::BufRead, time::Instant};
    use tower::ServiceExt;
    let free = support_mode == "free";
    let chapter = support_mode == "chapter";
    let ap_zero = support_mode == "main-ap-zero";
    let ap_discount = support_mode == "main-ap-discount";
    let main = support_mode == "main" || chapter || ap_zero || ap_discount;
    let quest = free || main;
    let vectors = if chapter {
        "chapter-http-vectors.private.jsonl"
    } else if main {
        "main-http-vectors.private.jsonl"
    } else {
        "free-http-vectors.private.jsonl"
    };
    let uses_support = ["friend", "npc"].contains(&support_mode);
    let mut samples = BTreeMap::new();
    for line in std::io::BufReader::new(std::fs::File::open(source.validation.evidence.join(
        if quest {
            vectors
        } else {
            "battle-setup-vectors.private.jsonl"
        },
    ))?)
    .lines()
    {
        let case: Value = serde_json::from_str(&line?)?;
        if quest && case["kind"] != "setup" {
            continue;
        }
        if case["profile"]
            .as_str()
            .is_some_and(|p| p != source.business.economy)
        {
            continue;
        }
        samples
            .entry(case["slot"].as_i64().context("HTTP source slot")?)
            .or_insert(case);
    }
    ensure!(samples.len() == 4, "four source slots required");
    let mut results: Vec<Value> = std::io::BufReader::new(std::fs::File::open(
        source.validation.evidence.join(if quest {
            vectors
        } else {
            "battle-negative-result-vectors.private.jsonl"
        }),
    )?)
    .lines()
    .map(|line| -> Result<Value> { Ok(serde_json::from_str(&line?)?) })
    .collect::<Result<_>>()?;
    if quest {
        results.retain(|r| r["kind"] == "win");
        for row in &mut results {
            row["report"]["battleResult"] = json!(3);
            row["wire"] = row["retire_wire"].clone();
        }
    }
    let mut wins: Vec<Value> = std::io::BufReader::new(std::fs::File::open(
        source.validation.evidence.join(if quest {
            vectors
        } else {
            "battle-win-vectors.private.jsonl"
        }),
    )?)
    .lines()
    .map(|line| -> Result<Value> { Ok(serde_json::from_str(&line?)?) })
    .collect::<Result<_>>()?;
    if quest {
        wins.retain(|r| r["kind"] == "win");
    }
    for fixtures in [&mut results, &mut wins] {
        fixtures.retain(|r| {
            r["profile"]
                .as_str()
                .is_none_or(|p| p == source.business.economy)
        });
    }
    let mut config = source.clone();
    let root = source.validation.evidence.join(format!(
        "battle-http-derived-{}-{}",
        stamp()?,
        economy_rules::random_below(1_000_000)?
    ));
    config.runtime.root = root.clone();
    config.runtime.saves = root.join("saves");
    config.runtime.audit = root.join("audit");
    config.runtime.cache = root.join("cache");
    config.runtime.bookmarks = root.join("bookmarks");
    config.runtime.errors = root.join("errors");
    config.runtime.transfers = root.join("transfers");
    for dir in [
        &config.runtime.saves,
        &config.runtime.audit,
        &config.runtime.cache,
        &config.runtime.bookmarks,
        &config.runtime.errors,
        &config.runtime.transfers,
    ] {
        std::fs::create_dir_all(dir)?;
    }
    config.business.battle_runtime = Some(
        source
            .validation
            .evidence
            .join("battle-runtime.private.json"),
    );
    config.business.slots.clear();
    for (slot, case) in &samples {
        let entry = lsg_config::BusinessSlot {
            name: format!("http-{slot}"),
            hot: config.runtime.saves.join(format!("slot-{slot}.sqlite")),
            cold: config.runtime.audit.join(format!("slot-{slot}.sqlite")),
        };
        let mut tables = case["tables"].clone();
        if (ap_zero || ap_discount) && case["rejected"] != true {
            let amount = if ap_zero {
                0
            } else {
                let quote = &case["receipt"]["AP_quote"];
                let amount = quote["effective_cost"]
                    .as_i64()
                    .context("discount boundary AP")?;
                ensure!(
                    amount > 0 && quote["base_cost"].as_i64().is_some_and(|v| v > amount),
                    "source discounted AP boundary required"
                );
                amount
            };
            let game = &mut tables["userGame"][0];
            let maximum = game["actMax"].as_i64().context("AP maximum")?;
            game["actRecoverAt"] =
                json!(stamp()? + (maximum - amount) * 300 + if ap_zero { 3600 } else { 0 });
            game["carryOverActPoint"] = json!(0);
        }
        if chapter && case["chapter_party_save"]["attempted"] == true {
            ensure!(
                case["chapter_party_save"]["original_event_deck"].is_array(),
                "chapter pre-save original rows required"
            );
            tables["userEventDeck"] = case["chapter_party_save"]["original_event_deck"].clone();
        }
        if support_mode == "npc" {
            tables["userSvtLeader"] = json!([]);
            tables["userRecommendSupport"] = json!([]);
        }
        lsg_store::create_account(&entry.hot, &entry.cold, &tables)?;
        config.business.slots.push(entry);
    }
    let mut app = Some(battle_http::Harness::start(&config, loopback).await?);
    let mut evidence = Vec::new();
    for (slot, case) in &samples {
        let entry = &config.business.slots[usize::try_from(*slot)?];
        let db = lsg_store::readonly(&entry.hot)?;
        let identity: Identity =
            serde_json::from_str(&metadata(&db, "a23:identity")?.context("HTTP identity")?)?;
        let mut fields: BTreeMap<String, String> = case["fields"]
            .as_object()
            .context("HTTP setup fields")?
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    match v {
                        Value::String(s) => s.to_string(),
                        _ => v.to_string(),
                    },
                )
            })
            .collect();
        fields.insert("idempotencyKey".into(), "native-setup-1".into());
        let send = |path: &str,
                    mut fields: BTreeMap<String, String>,
                    bad: bool|
         -> Result<axum::http::Request<axum::body::Body>> {
            static SEND_TIME: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            fields.insert(
                "lastAccessTime".into(),
                SEND_TIME
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                    .to_string(),
            );
            fields.insert("userId".into(), identity.user_id.to_string());
            fields.insert("authKey".into(), identity.auth_key.clone());
            fields.insert(
                "authCode".into(),
                if bad {
                    "bad".into()
                } else {
                    auth::auth_code(&fields, &identity.secret_key)?
                },
            );
            Ok(axum::http::Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/x-www-form-urlencoded")
                .body(axum::body::Body::from(auth::encode_form(&fields)))?)
        };
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/login/top", BTreeMap::new(), false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "initial HTTP login failed"
        );
        axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        if chapter && case["chapter_party_save"]["attempted"] == true {
            let before_save = lsg_store::state(&db)?;
            let prior_revision = revision(&db)?;
            let mut save_fields: BTreeMap<String, String> = case["chapter_party_save"]["fields"]
                .as_object()
                .context("chapter save HTTP fields")?
                .iter()
                .map(|(key, value)| {
                    (
                        key.clone(),
                        value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string()),
                    )
                })
                .collect();
            save_fields.insert("idempotencyKey".into(), "chapter-party-save-1".into());
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send("/eventDeck/setup", save_fields.clone(), false)?)
                .await?;
            let status = response.status();
            let payload: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?,
            )?;
            ensure!(
                status == StatusCode::OK && payload["response"][0]["nid"] == "event_deck_setup",
                "chapter save HTTP failed: {payload}"
            );
            let saved = lsg_store::state(&db)?;
            let previous_decks = before_save["userEventDeck"].clone();
            let mut expected = before_save;
            expected["userEventDeck"] = case["tables"]["userEventDeck"].clone();
            ensure!(
                saved == expected && revision(&db)? == prior_revision + 1,
                "chapter HTTP save differs from golden state or changes unrelated tables"
            );
            let index = |values: &Value| -> Result<BTreeMap<(i64, i64, i64), Value>> {
                let mut indexed = BTreeMap::new();
                for row in values.as_array().context("chapter cache rows")? {
                    let integer = |row: &Value, key: &str| {
                        row[key].as_i64().context("chapter cache integer key")
                    };
                    let key = (
                        integer(row, "userId")?,
                        integer(row, "eventId")?,
                        integer(row, "deckNo")?,
                    );
                    ensure!(
                        indexed.insert(key, row.clone()).is_none(),
                        "duplicate chapter cache identity"
                    );
                }
                Ok(indexed)
            };
            let mut client_decks = index(&previous_decks)?;
            if let Some(replaced) = payload["cache"]["replaced"].get("userEventDeck") {
                client_decks = index(replaced)?;
            }
            if let Some(deleted) = payload["cache"]["deleted"].get("userEventDeck") {
                for key in index(deleted)?.keys() {
                    client_decks.remove(key);
                }
            }
            if let Some(updated) = payload["cache"]["updated"].get("userEventDeck") {
                client_decks.extend(index(updated)?);
            }
            ensure!(
                client_decks == index(&saved["userEventDeck"])?,
                "chapter HTTP save cache lost"
            );
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send("/eventDeck/setup", save_fields, false)?)
                .await?;
            ensure!(
                response.status() == StatusCode::OK,
                "chapter save retry failed"
            );
            axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
            ensure!(
                lsg_store::state(&db)? == saved && revision(&db)? == prior_revision + 1,
                "chapter save retry duplicated commit"
            );
        }
        if free && source.business.economy == "offline_boosted" {
            // The third daily victory is also this Free quest's first clear.
            // Seed only disposable fixture progress after the warm login.
            let (mut hot, mut cold) = lsg_store::open_pair(&entry.hot, &entry.cold)?;
            let mut fixture_counts: BTreeMap<String, i64> = {
                let mut statement = hot.prepare("SELECT k,v FROM counters")?;
                statement
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            fixture_counts.insert(
                format!(
                    "master-mission:v1:{}:daily:{}:victories",
                    identity.user_id,
                    mission::day_start(stamp()?)
                ),
                2,
            );
            let rev = revision(&hot)?;
            lsg_store::commit_operation(
                &mut hot,
                rev,
                &Map::new(),
                &BTreeMap::new(),
                &fixture_counts,
                &json!({"fixture":"two-prior-daily-victories"}),
            )?;
            lsg_store::flush_audit(&mut hot, &mut cold)?;
        }
        if uses_support && case["rejected"] != true {
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send(
                    "/follower/list",
                    BTreeMap::from([
                        ("questId".into(), case["quest"].to_string()),
                        (
                            "questPhase".into(),
                            case["fields"]["questPhase"].to_string(),
                        ),
                    ]),
                    false,
                )?)
                .await?;
            ensure!(response.status() == StatusCode::OK, "HTTP support menu");
            let menu: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?,
            )?;
            let cache = &menu["cache"]["updated"];
            if support_mode == "friend" {
                let profile = rows(cache, "userFollower")?
                    .iter()
                    .flat_map(|r| r["followerInfo"].as_array().into_iter().flatten())
                    .find(|r| {
                        matches!(r["type"].as_i64(), Some(1 | 2))
                            && r["userSvtLeaderHash"].as_array().is_some_and(|leaders| {
                                leaders
                                    .iter()
                                    .any(|r| r["userSvtId"].as_i64().is_some_and(|v| v > 0))
                            })
                    })
                    .context("native local support menu empty")?;
                let leader = rows(profile, "userSvtLeaderHash")?
                    .iter()
                    .find(|r| r["userSvtId"].as_i64().is_some_and(|v| v > 0))
                    .context("native local leader")?;
                for (key, value) in [
                    ("followerType", profile["type"].clone()),
                    ("followerId", profile["userId"].clone()),
                    ("followerClassId", leader["classId"].clone()),
                    ("followerSupportDeckId", leader["supportDeckId"].clone()),
                ] {
                    fields.insert(key.into(), value.to_string());
                }
            } else {
                let wrapper = rows(cache, "npcFollower")?
                    .first()
                    .context("native NPC menu empty")?;
                let definition = rows(cache, "npcSvtFollower")?
                    .iter()
                    .find(|r| r["id"] == wrapper["leaderSvtId"])
                    .context("native NPC definition")?;
                fields.insert(
                    "followerType".into(),
                    if definition["flag"].as_i64().context("NPC flag")? & 4 != 0 {
                        "4"
                    } else {
                        "3"
                    }
                    .into(),
                );
                fields.insert("followerId".into(), wrapper["id"].to_string());
            }
        }
        let before = lsg_store::state(&db)?;
        let peer_states: Vec<_> = config
            .business
            .slots
            .iter()
            .filter(|s| s.hot != entry.hot)
            .map(|s| -> Result<_> {
                Ok((
                    s.hot.clone(),
                    lsg_store::state(&lsg_store::readonly(&s.hot)?)?,
                ))
            })
            .collect::<Result<_>>()?;
        let revision_before = revision(&db)?;
        let start = Instant::now();
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/setup", fields.clone(), false)?)
            .await?;
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        let payload: Value = if status == StatusCode::OK {
            serde_json::from_slice(&body)?
        } else {
            json!({"error":String::from_utf8_lossy(&body)})
        };
        let setup_seconds = start.elapsed().as_secs_f64();
        if case["rejected"] == true {
            ensure!(
                status == StatusCode::BAD_REQUEST
                    && lsg_store::state(&db)? == before
                    && revision(&db)? == revision_before,
                "rejected HTTP setup changed WAL"
            );
            evidence.push(json!({"slot":slot,"source_rejected":true,"setup_seconds":setup_seconds,"failure_zero_write":true}));
            continue;
        }
        ensure!(
            status == StatusCode::OK && payload["response"][0]["nid"] == "battle_setup",
            "HTTP native setup failed: {payload}"
        );
        let active = lsg_store::state(&db)?;
        let rev = revision(&db)?;
        ensure!(
            rev == revision_before + 1 && active["battle"].as_array().is_some_and(|v| v.len() == 1),
            "setup must commit one WAL revision"
        );
        let battle = &active["battle"][0];
        let id = battle["id"].as_i64().context("HTTP battle ID")?;
        if ap_zero {
            ensure!(
                ap::status(&active["userGame"][0], stamp()?, 300)?["total"] == 0
                    && active["userGame"] == before["userGame"],
                "zero-AP setup changed resources"
            );
            let wire = wins
                .iter()
                .find(|r| r["slot"] == *slot && r["quest"] == case["quest"])
                .and_then(|r| r["wire"].as_str())
                .context("source AP rejection victory wire")?;
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send(
                    "/battle/result",
                    BTreeMap::from([
                        ("result".into(), wire.to_owned()),
                        ("idempotencyKey".into(), "insufficient-ap-win".into()),
                    ]),
                    false,
                )?)
                .await?;
            ensure!(
                response.status() == StatusCode::BAD_REQUEST,
                "zero-AP victory accepted"
            );
            axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
            ensure!(
                lsg_store::state(&db)? == active && revision(&db)? == rev,
                "AP failure changed resources, progress, counters or pending battle"
            );
        }
        let (binding, pin) = command_spells::setup_binding(battle)?;
        ensure!(
            metadata(&db, &binding)?.as_deref() == Some(pin.as_str()),
            "HTTP setup seal not atomic"
        );
        let frozen_profile = if support_mode == "friend" {
            Some(payload["cache"]["replaced"]["otherUserGame"].clone())
        } else {
            None
        };
        if uses_support {
            ensure!(
                metadata(&db, &battle_support::key(id))?.is_some(),
                "support freeze not in setup transaction"
            );
            ensure!(
                battle["followerType"] != 0,
                "support selection not in battle"
            );
        }
        let reply = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/setup", fields.clone(), false)?)
            .await?;
        ensure!(reply.status() == StatusCode::OK, "HTTP setup replay failed");
        axum::body::to_bytes(reply.into_body(), 64 * 1024 * 1024).await?;
        ensure!(
            revision(&db)? == rev && lsg_store::state(&db)? == active,
            "HTTP replay charged AP or regenerated battle"
        );
        let mut wrong = fields.clone();
        wrong.insert("questId".into(), "94061640".into());
        for (request, bad) in [(wrong, false), (fields.clone(), true)] {
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send("/battle/setup", request, bad)?)
                .await?;
            ensure!(
                response.status() == StatusCode::BAD_REQUEST,
                "conflicting or unauthenticated setup accepted"
            );
            axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        }
        ensure!(
            revision(&db)? == rev && lsg_store::state(&db)? == active,
            "failed setup changed state"
        );
        let spell_fields = BTreeMap::from([
            ("battleId".into(), id.to_string()),
            ("commandSpellId".into(), "1".into()),
            ("usedTurnList".into(), "[1]".into()),
            ("continueNum".into(), "1".into()),
            ("idempotencyKey".into(), "native-hp-1".into()),
        ]);
        let start = Instant::now();
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/commandSpell", spell_fields.clone(), false)?)
            .await?;
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        let command_spell_seconds = start.elapsed().as_secs_f64();
        ensure!(
            status == StatusCode::OK,
            "HTTP command spell failed: {}",
            String::from_utf8_lossy(&body)
        );
        let controlled = lsg_store::state(&db)?;
        let controlled_rev = revision(&db)?;
        ensure!(
            controlled_rev == rev + 1
                && controlled["battle"] == active["battle"]
                && controlled["userGame"][0]["qp"] == active["userGame"][0]["qp"],
            "command spell changed battle/rewards or failed atomic debit"
        );
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/commandSpell", spell_fields, false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "command spell replay failed"
        );
        axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        ensure!(
            lsg_store::state(&db)? == controlled && revision(&db)? == controlled_rev,
            "command spell replay debited twice"
        );
        let mut continue_fields = BTreeMap::from([
            ("battleId".into(), id.to_string()),
            ("usedTurnList".into(), "[1]".into()),
            ("continueNum".into(), "2".into()),
            ("idempotencyKey".into(), "wrong-native-count".into()),
        ]);
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/useContinue", continue_fields.clone(), false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::BAD_REQUEST,
            "wrong revival count accepted"
        );
        axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        ensure!(
            lsg_store::state(&db)? == controlled && revision(&db)? == controlled_rev,
            "wrong continuation count changed WAL"
        );
        let mut free_stone_continue = false;
        if controlled["userGame"][0]["freeStone"]
            .as_i64()
            .is_some_and(|v| v >= 1)
        {
            continue_fields.insert("continueNum".into(), "1".into());
            continue_fields.insert("idempotencyKey".into(), "native-free-stone-1".into());
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send("/battle/useContinue", continue_fields.clone(), false)?)
                .await?;
            let status = response.status();
            let body = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
            ensure!(
                status == StatusCode::OK,
                "HTTP free stone continuation failed: {}",
                String::from_utf8_lossy(&body)
            );
            let continued = lsg_store::state(&db)?;
            ensure!(
                revision(&db)? == controlled_rev + 1
                    && continued["battle"] == controlled["battle"]
                    && continued["userGame"][0]["freeStone"].as_i64()
                        == controlled["userGame"][0]["freeStone"]
                            .as_i64()
                            .map(|v| v - 1)
                    && continued["userGame"][0]["chargeStone"]
                        == controlled["userGame"][0]["chargeStone"],
                "continuation must debit one free stone and preserve paid stones"
            );
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send("/battle/useContinue", continue_fields, false)?)
                .await?;
            ensure!(
                response.status() == StatusCode::OK,
                "continuation replay failed"
            );
            axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
            ensure!(
                lsg_store::state(&db)? == continued && revision(&db)? == controlled_rev + 1,
                "continuation replay debited twice"
            );
            free_stone_continue = true;
        }
        let active = lsg_store::state(&db)?;
        let rev = revision(&db)?;
        // Drop all gateway/master state before reloading it.
        if let Some(app) = app.take() {
            app.stop().await?;
        }
        app = Some(battle_http::Harness::start(&config, loopback).await?);
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/login/top", BTreeMap::new(), false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "restarted HTTP login failed"
        );
        axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        let resume = BTreeMap::from([
            ("battleId".into(), id.to_string()),
            ("questId".into(), case["quest"].to_string()),
            (
                "questPhase".into(),
                case["fields"]["questPhase"].to_string(),
            ),
            ("usedTurnList".into(), "[]".into()),
        ]);
        for _ in 0..2 {
            let response = app
                .as_ref()
                .context("HTTP app")?
                .clone()
                .oneshot(send("/battle/resume", resume.clone(), false)?)
                .await?;
            ensure!(
                response.status() == StatusCode::OK,
                "restarted battle resume failed"
            );
            let value: Value = serde_json::from_slice(
                &axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?,
            )?;
            // Initial delivery can be a cache delta. Resume must replace the
            // full localized battle, while WAL retains the unprojected source.
            let delivered = ["replaced", "updated"]
                .into_iter()
                .map(|zone| &payload["cache"][zone]["battle"])
                .find(|rows| rows[0]["id"] == id)
                .context("setup omitted localized battle")?;
            let resumed = &value["cache"]["replaced"]["battle"];
            ensure!(
                resumed == delivered,
                "resume differs from setup at {}",
                first_difference(resumed, delivered, "$").unwrap_or_default()
            );
            ensure!(
                lsg_store::state(&db)?["battle"] == active["battle"],
                "resume changed stored battle"
            );
            if let Some(expected) = frozen_profile.as_ref() {
                ensure!(
                    value["cache"]["replaced"]["otherUserGame"] == *expected,
                    "frozen profile lost after restart/warm resume"
                );
            }
        }
        ensure!(revision(&db)? == rev, "resume wrote WAL");
        let result = results
            .iter()
            .find(|r| {
                r["slot"] == *slot
                    && r["quest"] == case["quest"]
                    && r["report"]["battleResult"] == 3
            })
            .context("source retirement fixture")?;
        let result_fields = BTreeMap::from([
            (
                "result".into(),
                result["wire"].as_str().context("result wire")?.to_owned(),
            ),
            ("idempotencyKey".into(), "native-retire-1".into()),
        ]);
        let start = Instant::now();
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/result", result_fields.clone(), false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "native retirement HTTP failed"
        );
        let value: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?,
        )?;
        let result_seconds = start.elapsed().as_secs_f64();
        ensure!(
            value["response"][0]["success"]["oldUserGame"] == active["userGame"],
            "pre-settlement panel lost"
        );
        let mut idle = active.clone();
        idle["battle"] = json!([]);
        ensure!(
            lsg_store::state(&db)? == idle && revision(&db)? == rev + 1,
            "retirement changed rewards or failed atomic clear"
        );
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/result", result_fields, false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "retirement replay failed"
        );
        axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        ensure!(
            revision(&db)? == rev + 1 && lsg_store::state(&db)? == idle,
            "retirement replay wrote state"
        );
        if ap_zero {
            for (path, state) in peer_states {
                ensure!(
                    lsg_store::state(&lsg_store::readonly(&path)?)? == state,
                    "zero-AP flow mutated another account"
                );
            }
            ensure!(
                setup_seconds < 0.5 && command_spell_seconds < 0.3,
                "zero-AP setup/control latency gate"
            );
            evidence.push(json!({"slot":slot,"source_rejected":false,"setup_seconds":setup_seconds,"command_spell_seconds":command_spell_seconds,
                "zero_AP_entry_accepted":true,"insufficient_AP_victory_zero_write":true,"retirement_grants_no_victory_rewards":true,"warm_resume":true,"restart":true,"failure_zero_write":true}));
            continue;
        }
        fields.insert("idempotencyKey".into(), "native-setup-2".into());
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/setup", fields, false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "second sortie setup failed"
        );
        axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        let started = lsg_store::state(&db)?;
        ensure!(
            started["battle"][0]["id"] == id + 1 && revision(&db)? == rev + 2,
            "second sortie not independently committed"
        );
        let win = wins
            .iter()
            .find(|r| r["slot"] == *slot && r["quest"] == case["quest"])
            .context("source victory wire fixture")?;
        let make_result = |wire: &str, key: &str| {
            BTreeMap::from([
                ("result".into(), wire.to_owned()),
                ("idempotencyKey".into(), key.to_owned()),
            ])
        };
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send(
                "/battle/result",
                make_result(
                    win["next_incomplete_wire"]
                        .as_str()
                        .context("incomplete win fixture")?,
                    "incomplete-win",
                ),
                false,
            )?)
            .await?;
        ensure!(
            response.status() == StatusCode::BAD_REQUEST,
            "incomplete victory accepted"
        );
        axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
        ensure!(
            lsg_store::state(&db)? == started && revision(&db)? == rev + 2,
            "incomplete victory changed WAL"
        );
        let mission_before = mission_wal::checkpoint(&db, &started)?;
        let win_fields = make_result(
            win["next_wire"].as_str().context("victory fixture")?,
            "native-win-2",
        );
        let start = Instant::now();
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/result", win_fields.clone(), false)?)
            .await?;
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        ensure!(
            status == StatusCode::OK,
            "HTTP victory failed: {}",
            String::from_utf8_lossy(&body)
        );
        let value: Value = serde_json::from_slice(&body)?;
        let victory_seconds = start.elapsed().as_secs_f64();
        let victory_payload_bytes = body.len();
        let native_daily_notice = if free && source.business.economy == "offline_boosted" {
            Some(native_packet::verify_daily_delivery(&value, 4)?)
        } else {
            None
        };
        let won = lsg_store::state(&db)?;
        let mission_receipt = mission_wal::committed(source, &db, &mission_before, &won)?;
        let mission_after = mission_wal::checkpoint(&db, &won)?;
        let main_rewards = if main {
            let actual = &value["response"][0]["success"];
            let expected = &win["success"];
            ensure!(
                actual["originalPhaseClearQp"]
                    .as_i64()
                    .is_some_and(|v| v > 0)
                    && actual["originalPhaseClearQp"] == expected["originalPhaseClearQp"],
                "post-teaching main phase QP differs from golden source: actual={} expected={}",
                actual["originalPhaseClearQp"],
                expected["originalPhaseClearQp"]
            );
            json!({"phase_qp":actual["originalPhaseClearQp"],"source_phase_qp_matched":true})
        } else {
            Value::Null
        };
        let free_rewards = if free {
            let amount: i64 = rows(&value["response"][0]["success"], "rewardInfos")?
                .iter()
                .filter(|r| r["type"] == 2 && r["objectId"] == 2)
                .map(|r| r["num"].as_i64().context("Free clear stone display"))
                .collect::<Result<Vec<_>>>()?
                .iter()
                .sum();
            let expected = if source.business.economy == "offline_boosted" {
                30
            } else {
                1
            };
            let gain = won["userGame"][0]["freeStone"]
                .as_i64()
                .context("Free stone after")?
                - started["userGame"][0]["freeStone"]
                    .as_i64()
                    .context("Free stone before")?;
            ensure!(
                amount == expected
                    && gain
                        == if source.business.economy == "offline_boosted" {
                            40
                        } else {
                            1
                        },
                "Free first-clear HTTP stone rule differs"
            );
            json!({"first_clear_stone":amount,"total_stone_gain":gain,"daily_same_transaction":true})
        } else {
            Value::Null
        };
        if uses_support {
            ensure!(
                won["tblUserGame"][0]["friendPoint"].as_i64()
                    > started["tblUserGame"][0]["friendPoint"].as_i64(),
                "support FP not atomically granted"
            );
            if let Some(expected) = frozen_profile.as_ref() {
                ensure!(
                    value["cache"]["replaced"]["otherUserGame"] == *expected,
                    "win friend popup lost"
                );
            }
        }
        ensure!(
            won["battle"] == json!([]) && revision(&db)? == rev + 3,
            "victory failed atomic clear"
        );
        ensure!(
            value["response"][0]["success"]["oldUserGame"] == started["userGame"]
                && value["cache"]["replaced"]
                    .get("userGame")
                    .or_else(|| value["cache"]["updated"].get("userGame"))
                    .context("victory game delta")?[0]["qp"]
                    == won["userGame"][0]["qp"],
            "victory QP panel delta lost"
        );
        let daily_key = format!(
            "master-mission:v1:{}:daily:{}:victories",
            identity.user_id,
            mission::day_start(
                won["userGame"][0]["updatedAt"]
                    .as_i64()
                    .context("victory time")?
            )
        );
        let victories: i64 =
            db.query_row("SELECT v FROM counters WHERE k=?", [daily_key], |r| {
                r.get(0)
            })?;
        ensure!(
            victories
                == if free && source.business.economy == "offline_boosted" {
                    3
                } else {
                    1
                },
            "victory did not record daily counter in transaction"
        );
        let response = app
            .as_ref()
            .context("HTTP app")?
            .clone()
            .oneshot(send("/battle/result", win_fields.clone(), false)?)
            .await?;
        ensure!(response.status() == StatusCode::OK, "victory replay failed");
        let retry: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?,
        )?;
        if let Some(expected) = frozen_profile.as_ref() {
            ensure!(
                retry["cache"]["replaced"]["otherUserGame"] == *expected,
                "result retry friend popup lost"
            );
        }
        ensure!(
            lsg_store::state(&db)? == won && revision(&db)? == rev + 3,
            "victory replay duplicated rewards"
        );
        mission_wal::unchanged(&db, &lsg_store::state(&db)?, &mission_after)?;
        if let Some(running) = app.take() {
            running.stop().await?;
        }
        app = Some(battle_http::Harness::start(&config, loopback).await?);
        let response = app
            .as_ref()
            .context("restarted mission HTTP app")?
            .clone()
            .oneshot(send("/battle/result", win_fields, false)?)
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "persisted mission victory replay after restart failed"
        );
        axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
        mission_wal::unchanged(&db, &lsg_store::state(&db)?, &mission_after)?;
        let bookmark = lsg_store::bookmark(
            &entry.hot,
            &config.runtime.bookmarks.join(format!("slot-{slot}.sqlite")),
        )?;
        for (path, state) in peer_states {
            ensure!(
                lsg_store::state(&lsg_store::readonly(&path)?)? == state,
                "battle mutated another account"
            );
        }
        if loopback {
            ensure!(
                setup_seconds < 0.5
                    && victory_seconds < 0.5
                    && command_spell_seconds < 0.3
                    && bookmark.seconds < 0.1,
                "scoped loopback latency gate failed setup={setup_seconds} result={victory_seconds} command={command_spell_seconds} bookmark={}",
                bookmark.seconds
            );
        }
        evidence.push(json!({"slot":slot,"source_rejected":false,"setup_seconds":setup_seconds,"retirement_seconds":result_seconds,"victory_seconds":victory_seconds,"victory_payload_bytes":victory_payload_bytes,"command_spell_seconds":command_spell_seconds,"bookmark_seconds":bookmark.seconds,"bookmark_sha256":bookmark.sha256,"free_stone_continue":free_stone_continue,"free_rewards":free_rewards,"main_rewards":main_rewards,"atomic_setup":true,"atomic_victory_and_daily":true,"mission_WAL":mission_receipt,"native_daily_notice":native_daily_notice,"mission_counters_idempotent_after_restart":true,"warm_resume":true,"restart":true,"idempotent_setup_and_result":true,"idempotent_controls":true,"failure_zero_write":true}));
    }
    if let Some(app) = app.take() {
        app.stop().await?;
    }
    Ok(
        json!({"passed":true,"support_mode":support_mode,"npc_fixture_clears_only_derived_support_leaders":support_mode=="npc","transport":if loopback{"loopback-http1-tcp"}else{"authenticated-axum-in-process"},"source_slots":4,"evidence":evidence,"derived_directory":root,"single_decoded_master":true,"scoped_latency_gates_enforced":loopback,"full_milestone_performance_gate":false,"duration_unit":"s"}),
    )
}
pub(super) const SCALARS: &[&str] = &[
    "activeDeckId",
    "boostId",
    "campaignItemId",
    "enemySelect",
    "followerClassId",
    "followerCommandCardLimitCount",
    "followerDispLimitCount",
    "followerGrandGraphId",
    "followerIconLimitCount",
    "followerId",
    "followerPortraitLimitCount",
    "followerRandomLimitCount",
    "followerSpoilerProtectionLimitCount",
    "followerSupportDeckId",
    "followerTransformCommandCardLimitCount",
    "followerTransformDispLimitCount",
    "followerTransformIconLimitCount",
    "followerTransformPortraitLimitCount",
    "followerTransformRandomLimitCount",
    "followerTransformSpoilerProtectionLimitCount",
    "followerType",
    "itemId",
    "questId",
    "questPhase",
    "questSelect",
    "recommendSupportIdx",
    "restartWave",
    "userEquipId",
];
pub(super) const LISTS: &[&str] = &["routeSelect", "useRewardAddItemIds"];
pub(super) const MAPS: &[&str] = &[
    "choiceRandomLimitCounts",
    "choiceTransformRandomLimitCounts",
];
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

fn choice(value: &Value, depth: usize) -> Result<()> {
    let map = value.as_object().context("native choice map required")?;
    ensure!(
        map.len() <= 64 && depth <= 2,
        "bounded native choice map required"
    );
    for (k, v) in map {
        ensure!(
            !k.is_empty() && k.len() <= 20 && k.bytes().all(|b| b.is_ascii_digit()),
            "numeric native choice key required"
        );
        if v.is_object() {
            choice(v, depth + 1)?;
        } else {
            ensure!(
                v.as_i64().is_some_and(|n| n >= -1),
                "native choice integer required"
            );
        }
    }
    Ok(())
}

pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let manifest = config
        .validation
        .evidence
        .join("battle-runtime.private.json");
    let mut engine = Engine::load(&manifest, &master, &pin, true)?;
    let mut cases = 0;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        engine.boosted = case["profile"] != "canonical";
        let mut tables = case["tables"].clone();
        let mut counters: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
        let result = engine.setup(
            &master,
            &mut tables,
            &mut counters,
            Setup {
                fields: case["fields"].as_object().context("setup fields")?,
                at: case["at"].as_i64().context("setup time")?,
                seed: case["seed"].as_i64().context("setup seed")?,
                selection: case.get("selection"),
            },
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "source-rejected setup accepted");
            cases += 1;
            continue;
        }
        let seals = result?;
        let frozen: Value = serde_json::from_str(
            seals
                .get(&format!("a23:battle:{}:rewards", tables["battle"][0]["id"]))
                .context("setup reward metadata")?,
        )?;
        ensure!(
            frozen["frozen"] == case["frozen_rewards"],
            "native frozen rewards differ slot {} quest {}: actual {} expected {}",
            case["slot"],
            case["quest"],
            frozen["frozen"],
            case["frozen_rewards"]
        );
        ensure!(
            frozen["gains"] == case["gains"],
            "native progression gains differ slot {} quest {}: actual {} expected {}",
            case["slot"],
            case["quest"],
            frozen["gains"],
            case["gains"]
        );
        if tables != case["expected"] {
            let names: Vec<_> = tables
                .as_object()
                .context("setup tables")?
                .keys()
                .filter(|name| tables[*name] != case["expected"][*name])
                .collect();
            let actual = config
                .validation
                .evidence
                .join("battle-setup-difference.private.json");
            std::fs::write(
                actual,
                serde_json::to_vec(
                    &json!({"slot":case["slot"],"quest":case["quest"],"tables":names,"actual":tables,"expected":case["expected"]}),
                )?,
            )?;
            bail!(
                "native setup differs slot {} quest {} tables {:?}",
                case["slot"],
                case["quest"],
                names
            );
        }
        ensure!(
            json!(counters) == case["expected_counters"],
            "native setup counters differ"
        );
        cases += 1;
    }
    ensure!(cases > 0, "setup vectors empty");
    let mut negative_results = 0;
    for line in std::io::BufReader::new(std::fs::File::open(
        config
            .validation
            .evidence
            .join("battle-negative-result-vectors.private.jsonl"),
    )?)
    .lines()
    {
        let case: Value = serde_json::from_str(&line?)?;
        let mut tables = case["tables"].clone();
        let report = lsg_crypto_codec::battle::decode_result(
            case["wire"].as_str().context("native result wire")?,
        )?;
        ensure!(report == case["report"], "native result decode differs");
        let success = engine.finish_without_rewards(&mut tables, &report)?;
        ensure!(
            tables == case["expected"] && success == case["success"],
            "native negative settlement differs slot {} quest {}",
            case["slot"],
            case["quest"]
        );
        negative_results += 1;
    }
    ensure!(negative_results > 0, "negative result vectors empty");
    let mut deliveries = 0;
    for line in std::io::BufReader::new(std::fs::File::open(
        config
            .validation
            .evidence
            .join("battle-delivery-vectors.private.jsonl"),
    )?)
    .lines()
    {
        let case: Value = serde_json::from_str(&line?)?;
        let mut tables = case["tables"].clone();
        let mut counters: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
        let battle = tables["battle"][0].clone();
        let result = battle_rewards::deliver(
            &master,
            &mut tables,
            &mut counters,
            &battle,
            &case["frozen"],
            &engine.drops,
            case["at"].as_i64().context("delivery time")?,
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "source-rejected reward accepted");
            deliveries += 1;
            continue;
        }
        let (drop_rows, detail) = result?;
        if tables != case["expected"]
            || json!(counters) != case["expected_counters"]
            || drop_rows != case["drop_rows"]
            || detail != case["detail"]
        {
            std::fs::write(
                config
                    .validation
                    .evidence
                    .join("battle-delivery-difference.private.json"),
                serde_json::to_vec(
                    &json!({"slot":case["slot"],"quest":case["quest"],"actual":{"tables":tables,"counters":counters,"drops":drop_rows,"detail":detail},"source":case}),
                )?,
            )?;
            bail!(
                "daily reward delivery differs slot {} quest {}",
                case["slot"],
                case["quest"]
            );
        }
        deliveries += 1;
    }
    ensure!(deliveries > 0, "delivery vectors empty");
    let mut progressions = 0;
    for line in std::io::BufReader::new(std::fs::File::open(
        config
            .validation
            .evidence
            .join("battle-progression-vectors.private.jsonl"),
    )?)
    .lines()
    {
        let case: Value = serde_json::from_str(&line?)?;
        let mut tables = case["tables"].clone();
        let awards = battle_progression::apply(
            &master,
            &mut tables,
            &case["battle"],
            &case["gains"],
            case["at"].as_i64().context("progression time")?,
        )?;
        if tables != case["expected"] || json!(awards) != case["awards"] {
            std::fs::write(
                config
                    .validation
                    .evidence
                    .join("battle-progression-difference.private.json"),
                serde_json::to_vec(
                    &json!({"actual_tables":tables,"actual_awards":awards,"source":case}),
                )?,
            )?;
            bail!(
                "native progression differs slot {} quest {}",
                case["slot"],
                case["quest"]
            );
        }
        progressions += 1;
    }
    ensure!(progressions > 0, "progression vectors empty");
    let mut wins = 0;
    for line in std::io::BufReader::new(std::fs::File::open(
        config
            .validation
            .evidence
            .join("battle-win-vectors.private.jsonl"),
    )?)
    .lines()
    {
        let case: Value = serde_json::from_str(&line?)?;
        let mut tables = case["tables"].clone();
        let mut counters: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
        let report = lsg_crypto_codec::battle::decode_result(
            case["wire"].as_str().context("winning report")?,
        )?;
        engine.boosted = !frozen_boosted(&case["receipt"])?;
        let success = engine.win(
            &master,
            &mut tables,
            &mut counters,
            Settlement {
                report: &report,
                receipt: &case["receipt"],
                at: case["at"].as_i64().context("winning time")?,
            },
        )?;
        if tables != case["expected"]
            || json!(counters) != case["expected_counters"]
            || success != case["success"]
        {
            std::fs::write(
                config
                    .validation
                    .evidence
                    .join("battle-win-difference.private.json"),
                serde_json::to_vec(
                    &json!({"actual":{"tables":tables,"counters":counters,"success":success},"source":case}),
                )?,
            )?;
            bail!(
                "native victory settlement differs slot {} quest {}",
                case["slot"],
                case["quest"]
            );
        }
        wins += 1;
    }
    ensure!(wins > 0, "victory vectors empty");
    Ok(
        json!({"passed":true,"cases":cases,"negative_results":negative_results,"deliveries":deliveries,"progressions":progressions,"wins":wins,"single_decoded_master":true,"source_master_sha256":pin}),
    )
}
pub fn verify_quest_lifecycle(config: &Config, path: &std::path::Path) -> Result<Value> {
    verify_quest_scope(config, path, false)
}
pub fn verify_party_saves(config: &Config, path: &std::path::Path) -> Result<Value> {
    verify_quest_scope(config, path, true)
}
fn verify_quest_scope(config: &Config, path: &std::path::Path, saves_only: bool) -> Result<Value> {
    let context = QuestContext::load(config)?;
    context.check(config, path, saves_only, None, workload::workers(16))
}

type ActivityIndex = BTreeMap<String, BTreeMap<String, i64>>;
fn load_activity(
    path: &std::path::Path,
    oracle: Option<&std::path::Path>,
) -> Result<Option<ActivityIndex>> {
    oracle
        .map(|dir| -> Result<_> {
            let mut name = path.file_name().context("vector name")?.to_os_string();
            name.push(".json");
            Ok(serde_json::from_reader(std::io::BufReader::new(
                std::fs::File::open(dir.join(name))?,
            ))?)
        })
        .transpose()
}
fn check_activity(
    index: Option<&ActivityIndex>,
    line: &str,
    legacy: &Value,
    actual: &mut BTreeMap<String, i64>,
) -> Result<()> {
    if let Some(index) = index {
        let added = index
            .get(&digest(line.as_bytes()))
            .context("missing golden activity")?;
        ensure!(!added.is_empty(), "empty golden activity");
        for (key, value) in added {
            ensure!(
                (key.starts_with("weekly-master:v1:")
                    || key.starts_with("master-mission:v2:detail:"))
                    && legacy.get(key).is_none()
                    && actual.remove(key) == Some(*value),
                "golden activity mismatch"
            );
        }
    }
    Ok(())
}
// The decoded master and the two immutable economy engines are shared by all
// streams. Each stream retains its own header, proposals and comparison results.
struct QuestContext {
    master: Value,
    pin: String,
    engines: [Engine; 2],
}
impl QuestContext {
    fn load(config: &Config) -> Result<Self> {
        let bytes = std::fs::read(&config.assets.master)?;
        let pin = digest(&bytes);
        let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
        drop(bytes);
        let path = config
            .validation
            .evidence
            .join("battle-runtime.private.json");
        let engines = [
            Engine::load(&path, &master, &pin, false)?,
            Engine::load(&path, &master, &pin, true)?,
        ];
        Ok(Self {
            master,
            pin,
            engines,
        })
    }
    fn check(
        &self,
        config: &Config,
        path: &std::path::Path,
        saves_only: bool,
        oracle: Option<&std::path::Path>,
        lanes: usize,
    ) -> Result<Value> {
        use std::io::BufRead;
        let diagnostic = |file: &str| {
            let name = if oracle.is_some() {
                format!(
                    "{}-{file}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                )
            } else {
                file.to_owned()
            };
            config.validation.evidence.join(name)
        };
        let activity = load_activity(path, oracle)?;
        let master = &self.master;
        let pin = self.pin.as_str();
        let mut lines = std::io::BufReader::new(std::fs::File::open(path)?)
            .lines()
            .peekable();
        let header = match lines.peek() {
            Some(Ok(first)) => {
                let candidate: Value = serde_json::from_str(first)?;
                if candidate["kind"] == "header" {
                    ensure!(
                        candidate["source_master_sha256"] == pin
                            && candidate["slots"].as_array().is_some_and(|v| v.len() == 4),
                        "quest vector header source differs"
                    );
                    lines.next();
                    candidate
                } else {
                    Value::Null
                }
            }
            _ => Value::Null,
        };
        // Each source line includes a complete independent proposal.
        let check_chunk = |lane: usize, chunk: &[String]| -> Result<_> {
            let diagnostic = |file: &str| {
                if lanes == 1 {
                    diagnostic(file)
                } else {
                    diagnostic(&format!("{lane}-{file}"))
                }
            };
            let mut refusals = Vec::new();
            let mut setups = 0;
            let mut rejected = 0;
            let mut wins = 0;

            let mut rejected_wins = 0;
            let mut party_saves = 0;
            let mut rejected_party_saves = 0;
            let mut failures = Vec::new();
            for line in chunk {
                let case: Value = serde_json::from_str(line)?;
                ensure!(
                    (!header.is_null() || case["tables"].is_object() && !saves_only)
                        && case["slot"].as_u64().is_some_and(|v| v < 4)
                        && matches!(
                            case["profile"].as_str(),
                            Some("canonical" | "offline_boosted")
                        ),
                    "invalid quest vector identity"
                );
                let check = (|| -> Result<()> {
                    let engine = &self.engines[usize::from(case["profile"] == "offline_boosted")];
                    if let Some(save) = case
                        .get("chapter_party_save")
                        .filter(|s| s["attempted"] == true)
                    {
                        let mut tables = header["slots"]
                            [case["slot"].as_u64().context("party source slot")? as usize]
                            .clone();
                        for (k, v) in save["before_overrides"]
                            .as_object()
                            .context("party source overrides")?
                        {
                            tables[k] = v.clone();
                        }
                        let before = tables.clone();
                        let result = engine.save_chapter_party(
                            master,
                            &mut tables,
                            save["fields"].as_object().context("party source fields")?,
                            &save["stage"],
                            save["at"].as_i64().context("party source time")?,
                        );
                        party_saves += 1;
                        if save["rejected"] == true {
                            ensure!(
                                result.is_err() && tables == before,
                                "golden-rejected chapter save accepted or mutated proposal"
                            );
                            rejected_party_saves += 1;
                        } else {
                            let success = result.context("golden chapter save")?;
                            let mut expected = before;
                            for (k, v) in save["expected_changes"]
                                .as_object()
                                .context("party source changes")?
                            {
                                expected[k] = v.clone();
                            }
                            ensure!(
                                tables == expected && success == save["expected_success"],
                                "native chapter save proposal differs from golden source"
                            );
                        }
                    }
                    if saves_only {
                        return Ok(());
                    }
                    let mut tables = if case["tables"].is_object() {
                        case["tables"].clone()
                    } else {
                        header["slots"]
                            [case["slot"].as_u64().context("quest vector slot")? as usize]
                            .clone()
                    };
                    if let Some(overrides) = case["overrides"].as_object() {
                        for (k, v) in overrides {
                            tables[k] = v.clone();
                        }
                    }
                    let before = tables.clone();
                    let mut counters: BTreeMap<String, i64> =
                        serde_json::from_value(case["counters"].clone())?;
                    let at = case["at"].as_i64().context("Free vector time")?;
                    let actual = if case["kind"] == "setup" {
                        let prior_counts = counters.clone();
                        let result = engine.setup(
                            master,
                            &mut tables,
                            &mut counters,
                            Setup {
                                fields: case["fields"].as_object().context("Free fields")?,
                                at,
                                seed: case["seed"].as_i64().context("Free seed")?,
                                selection: case.get("selection"),
                            },
                        );
                        setups += 1;
                        if case["rejected"] == true {
                            ensure!(
                                result.is_err(),
                                "golden-rejected quest setup accepted {}/{} slot {} source reason {}",
                                case["quest"],
                                case["phase"],
                                case["slot"],
                                case["reason"]
                            );
                            let error = result.err().context("expected refusal")?;
                            refusals.push(json!({"quest":case["quest"],"phase":case["phase"],"slot":case["slot"],"profile":case["profile"],"kind":case["kind"],"golden":case["reason"],"rust":format!("{error:#}"),"unchanged":tables==before && counters==prior_counts}));
                            rejected += 1;
                            return Ok(());
                        }
                        let seals = result.with_context(|| {
                            format!(
                                "Free setup {}/{} slot {}",
                                case["quest"], case["phase"], case["slot"]
                            )
                        })?;
                        let receipt: Value = serde_json::from_str(
                            seals
                                .get(&format!("a23:battle:{}:rewards", tables["battle"][0]["id"]))
                                .context("Free receipt")?,
                        )?;
                        let expected =
                            json!({"frozen":case["frozen_rewards"],"gains":case["gains"]});
                        if let Some(expected) = case.get("receipt") {
                            if &receipt != expected && failures.is_empty() {
                                let mut source_tables = before.clone();
                                for (key, value) in case["expected_changes"]
                                    .as_object()
                                    .context("source setup changes")?
                                {
                                    source_tables[key] = value.clone();
                                }
                                std::fs::write(
                                    diagnostic("quest-receipt-difference.private.json"),
                                    serde_json::to_vec(
                                        &json!({"actual_receipt":receipt,"source_receipt":expected,"actual_battle":tables["battle"],"source_battle":source_tables["battle"],"quest":case["quest"],"phase":case["phase"],"slot":case["slot"]}),
                                    )?,
                                )?;
                            }
                            ensure!(
                                &receipt == expected,
                                "main frozen receipt differs: {} (battle: {})",
                                first_difference(&receipt, expected, "$").unwrap_or_default(),
                                first_difference(
                                    &tables["battle"],
                                    &case["expected_changes"]["battle"],
                                    "$"
                                )
                                .unwrap_or_default()
                            );
                        }
                        let actual = json!({"frozen":receipt["frozen"],"gains":receipt["gains"]});
                        if actual != expected {
                            std::fs::write(
                                diagnostic("free-battle-frozen-difference.private.json"),
                                serde_json::to_vec(
                                    &json!({"actual":actual,"expected":expected,"quest":case["quest"],"phase":case["phase"],"slot":case["slot"]}),
                                )?,
                            )?;
                            bail!(
                                "Free frozen reward/gain mismatch: {}",
                                first_difference(&actual, &expected, "$").unwrap_or_default()
                            );
                        }
                        json!({"tables":tables,"counters":counters})
                    } else {
                        ensure!(case["kind"] == "win", "unknown Free vector operation");
                        let prior_counts = counters.clone();
                        let result = engine.win(
                            master,
                            &mut tables,
                            &mut counters,
                            Settlement {
                                report: &case["report"],
                                receipt: &case["receipt"],
                                at,
                            },
                        );
                        if case["rejected"] == true {
                            ensure!(
                                result.is_err() && tables == before && counters == prior_counts,
                                "golden-rejected settlement accepted or changed proposal"
                            );
                            let error = result.err().context("expected refusal")?;
                            refusals.push(json!({"quest":case["quest"],"phase":case["phase"],"slot":case["slot"],"profile":case["profile"],"kind":case["kind"],"golden":case["reason"],"rust":format!("{error:#}"),"unchanged":tables==before && counters==prior_counts}));
                            rejected_wins += 1;
                            return Ok(());
                        }
                        let success = result?;
                        // Old vectors predate global activity. Compare every added key to
                        // a separate golden transition bound to the exact input line.
                        check_activity(
                            activity.as_ref(),
                            line,
                            &case["expected_counters"],
                            &mut counters,
                        )?;
                        wins += 1;
                        json!({"tables":tables,"counters":counters,"success":success})
                    };
                    let expected_tables = if case["expected"].is_object() {
                        case["expected"].clone()
                    } else {
                        let mut value = before;
                        for (k, v) in case["expected_changes"]
                            .as_object()
                            .context("quest expected changes")?
                        {
                            value[k] = v.clone();
                        }
                        value
                    };
                    let mut expected =
                        json!({"tables":expected_tables,"counters":case["expected_counters"]});
                    if case["kind"] == "win" {
                        expected["success"] = case["success"].clone();
                    }
                    if actual != expected {
                        if failures.is_empty() {
                            std::fs::write(
                                diagnostic("free-battle-difference.private.json"),
                                serde_json::to_vec(
                                    &json!({"actual":actual,"expected":expected,"case":case}),
                                )?,
                            )?;
                        }
                        bail!(
                            "Free {} differs slot {} quest {}/{}: {}",
                            case["kind"],
                            case["slot"],
                            case["quest"],
                            case["phase"],
                            first_difference(&actual, &expected, "$").unwrap_or_default()
                        );
                    }
                    Ok(())
                })();
                if let Err(error) = check {
                    failures.push(json!({"quest":case["quest"],"phase":case["phase"],"profile":case["profile"],
                "slot":case["slot"],"kind":case["kind"],"reason":format!("{error:#}").chars().take(400).collect::<String>()}));
                }
            }

            Ok((
                refusals,
                setups,
                rejected,
                wins,
                rejected_wins,
                party_saves,
                rejected_party_saves,
                failures,
            ))
        };
        let mut refusals = Vec::new();
        let mut setups = 0;
        let mut rejected = 0;
        let mut wins = 0;

        let mut rejected_wins = 0;
        let mut party_saves = 0;
        let mut rejected_party_saves = 0;
        let mut failures = Vec::new();

        let started = std::time::Instant::now();
        let mut last = started;
        let mut consumed = 0_u64;
        let mut checked = 0_usize;
        let size = path.metadata()?.len().max(1);
        loop {
            let lanes = workload::workers(lanes);
            let batch = lines
                .by_ref()
                .take(lanes * 4)
                .collect::<std::io::Result<Vec<_>>>()?;
            if batch.is_empty() {
                break;
            }
            let parts = if lanes == 1 {
                vec![check_chunk(0, &batch)?]
            } else {
                std::thread::scope(|scope| {
                    let jobs = batch
                        .chunks(4)
                        .enumerate()
                        .map(|(i, part)| {
                            let run = &check_chunk;
                            scope.spawn(move || run(i, part))
                        })
                        .collect::<Vec<_>>();
                    jobs.into_iter()
                        .map(|j| j.join().expect("quest chunk worker"))
                        .collect::<Result<Vec<_>>>()
                })?
            };
            checked += batch.len();
            consumed += batch.iter().map(|s| s.len() as u64 + 1).sum::<u64>();
            for (r, s, b, w, rw, p, rp, f) in parts {
                refusals.extend(r);
                setups += s;
                rejected += b;
                wins += w;

                rejected_wins += rw;
                party_saves += p;
                rejected_party_saves += rp;
                failures.extend(f);
            }
            if last.elapsed().as_secs() >= 30 {
                last = std::time::Instant::now();
                let elapsed = started.elapsed().as_secs_f64();
                let fraction = consumed as f64 / size as f64;
                eprintln!(
                    "{}",
                    json!({"stream":path.file_name().and_then(|s|s.to_str()),"checked":checked,
                    "differences":failures.len(),"lanes":lanes,"cases_s":checked as f64/elapsed,
                    "approx_body_percent":fraction*100.0,"eta_seconds":elapsed*(1.0/fraction-1.0).max(0.0)})
                );
            }
        }
        if let Some(first) = failures.first() {
            std::fs::write(
                diagnostic("quest-differences.private.json"),
                serde_json::to_vec(&failures)?,
            )?;
            bail!("{} quest differences, first {first}", failures.len());
        }
        if saves_only {
            ensure!(
                party_saves > rejected_party_saves,
                "positive golden chapter saves required"
            );
            return Ok(
                json!({"passed":true,"party_saves":party_saves,"rejected_party_saves":rejected_party_saves,"source_master_sha256":pin,"single_decoded_master":true,"battle_lifecycle_proven":false}),
            );
        }
        if !header.is_null() {
            let scenarios = header
                .get("scenario_count")
                .map_or(Some(1), Value::as_u64)
                .context("quest scenario count")?;
            ensure!(
                (1..=32).contains(&scenarios),
                "bounded quest scenario count"
            );
            if header.get("scenario_count").is_some() {
                ensure!(
                    header["scenarios"]
                        .as_array()
                        .is_some_and(|v| v.len() as u64 == scenarios),
                    "declared quest scenario coverage"
                );
            }
            ensure!(
                (1..=4).contains(
                    &header
                        .get("source_identities")
                        .map_or(Some(4), Value::as_u64)
                        .context("quest identities")?
                ) && (1..=2).contains(
                    &header
                        .get("economy_profiles")
                        .map_or(Some(2), Value::as_u64)
                        .context("economy profiles")?
                ),
                "quest coverage bounds"
            );
            let expected = header["models"]
                .as_u64()
                .filter(|v| *v > 0)
                .and_then(|v| {
                    v.checked_mul(
                        header
                            .get("source_identities")
                            .and_then(Value::as_u64)
                            .unwrap_or(4),
                    )
                })
                .and_then(|v| {
                    v.checked_mul(
                        header
                            .get("economy_profiles")
                            .and_then(Value::as_u64)
                            .unwrap_or(2),
                    )
                })
                .and_then(|v| v.checked_mul(scenarios))
                .context("quest model coverage count")?;
            ensure!(
                u64::try_from(setups)? == expected && setups == wins + rejected + rejected_wins,
                "quest lifecycle vectors are incomplete: setups={setups} wins={wins} rejected={rejected} rejected_wins={rejected_wins} expected_setups={expected}"
            );
        }
        ensure!(
            setups > rejected && wins > 0,
            "positive Free setup and victory coverage required"
        );
        Ok(
            json!({"passed":true,"refusals":refusals,"setups":setups,"rejected":rejected,"wins":wins,"rejected_wins":rejected_wins,"party_saves":party_saves,"rejected_party_saves":rejected_party_saves,"single_decoded_master":true,"source_master_sha256":pin,"scope_limited":header["scope_limited"],"models":header["models"],"available_models":header["available_models"]}),
        )
    }
}
pub fn verify_quest_batch(
    config: &Config,
    oracle: &std::path::Path,
    paths: Vec<std::path::PathBuf>,
) -> Result<Value> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    ensure!(!paths.is_empty(), "no quest streams");
    let mut names = BTreeSet::new();
    for path in &paths {
        ensure!(
            names.insert(
                path.file_name()
                    .context("missing stream name")?
                    .to_ascii_lowercase()
            ),
            "duplicate quest stream name"
        );
    }
    let ctx = QuestContext::load(config)?;
    let spots: BTreeMap<_, _> = rows(&ctx.master, "mstSpot")?
        .iter()
        .filter_map(|r| Some((r["id"].as_i64()?, r["warId"].as_i64()?)))
        .collect();
    let wars: BTreeMap<_, _> = rows(&ctx.master, "mstQuest")?
        .iter()
        .filter_map(|r| Some((r["id"].as_i64()?, spots.get(&r["spotId"].as_i64()?)?)))
        .collect();
    let budget = workload::workers_with_default(32, if paths.len() == 1 { 24 } else { 16 });
    let largest = paths
        .iter()
        .max_by_key(|p| p.metadata().map_or(0, |m| m.len()))
        .context("stream")?;
    // Keep the heavy stream busy even when a short list of files would
    // leave most of the hardware idle. Extra lanes share the same context.
    let reserve = budget
        .saturating_sub(paths.len())
        .max(if largest.metadata()?.len() > 1 << 30 {
            budget / 2
        } else {
            0
        });
    let workers = paths.len().min(budget - reserve);
    let next = AtomicUsize::new(0);
    let mut reports = std::thread::scope(|scope| {
        let mut jobs = Vec::new();
        for _ in 0..workers {
            jobs.push(scope.spawn(|| {
                let mut results = Vec::new();
                while let Some(path) = paths.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let result = ctx
                        .check(
                            config,
                            path,
                            false,
                            Some(oracle),
                            if path == largest { reserve + 1 } else { 1 },
                        )
                        .unwrap_or_else(|e| json!({"passed":false,"error":format!("{e:#}")}));
                    eprintln!("{} {}", path.display(), result["passed"]);
                    results.push(json!({"path":path,"result":result}));
                }
                results
            }));
        }
        jobs.into_iter()
            .flat_map(|job| job.join().expect("quest worker"))
            .collect::<Vec<_>>()
    });
    reports.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    Ok(
        json!({"passed":reports.iter().all(|r|r["result"]["passed"]==true),"workers":workers+reserve,"wars":wars,"reports":reports}),
    )
}
// Never log the original form, account identifiers, signatures, or client-supplied
// field names. Transport captures from a phone may contain reusable credentials.
pub(super) fn refusal_shape(raw: &str, error: &anyhow::Error, configured: bool) -> Value {
    let Ok(fields) = lsg_crypto_codec::parse_form(raw) else {
        return json!({"stage":"form"});
    };
    let missing: Vec<_> = SCALARS
        .iter()
        .chain(LISTS)
        .chain(MAPS)
        .filter(|k| !fields.contains_key(k))
        .collect();
    let extra = fields
        .keys()
        .filter(|k| {
            ![SCALARS, LISTS, MAPS, TRANSPORT]
                .iter()
                .any(|keys| keys.contains(&k.as_str()))
        })
        .count();
    let invalid: Vec<_> = SCALARS
        .iter()
        .filter(|k| fields.get(k).is_some_and(|v| v.as_i64().is_none()))
        .collect();
    let stage = match error.root_cause().to_string().as_str() {
        "authentication refused" => "authentication",
        "signature refused" => "signature",
        "missing authCode" | "missing authKey" => "missing-authentication",
        "configure battle runtime" => "runtime",
        "bounded operation key required" => "operation-key",
        "teaching variant not available"
        | "teaching deck/equipment selector"
        | "unsupported teaching selector/consumable"
        | "teaching branch/reward item" => "teaching-selectors",
        "teaching follower source required" | "temporary or dream support cannot be replaced" => {
            "teaching-support"
        }
        "previous actual teaching victory required"
        | "idle signed-up teaching stage required"
        | "teaching phase already completed" => "teaching-state",
        _ if !fields.contains_key("idempotencyKey") => "operation-key",
        _ if !missing.is_empty() || extra > 0 || !invalid.is_empty() => "business-fields",
        _ => "execution",
    };
    let mut selectors = Map::new();
    for k in [
        "questId",
        "questPhase",
        "enemySelect",
        "questSelect",
        "restartWave",
        "followerType",
        "activeDeckId",
        "userEquipId",
    ] {
        if let Some(v) = fields.get(k).and_then(Value::as_i64) {
            selectors.insert(
                k.to_owned(),
                if matches!(k, "activeDeckId" | "userEquipId") && v > 1 {
                    json!("other")
                } else {
                    json!(v)
                },
            );
        }
    }
    json!({"event":"battle_setup_refused","stage":stage,"battle_runtime":configured,"selectors":selectors,"missing":missing,"extra_count":extra,"non_integer":invalid})
}

#[test]
fn refusal_diagnostic_excludes_auth_and_unknown_fields() {
    let value = refusal_shape(
        "userId=456789&authCode=hidden&authKey=private&private_name=secret&questId=1000000&questSelect=-1&userEquipId=123456789",
        &anyhow::anyhow!("authorization secret"),
        true,
    );
    assert_eq!(value["selectors"]["questSelect"], -1);
    assert_eq!(value["extra_count"], 1);
    let log = value.to_string();
    for item in [
        "456789", "hidden", "private", "secret", "authCode", "authKey",
    ] {
        assert!(!log.contains(item));
    }
}

pub(super) fn validate(fields: &Fields) -> Result<()> {
    ensure!(
        fields.keys().all(|k| SCALARS.contains(&k.as_str())
            || LISTS.contains(&k.as_str())
            || MAPS.contains(&k.as_str())
            || TRANSPORT.contains(&k.as_str())),
        "unknown native setup field"
    );
    for name in SCALARS {
        let n = number(fields, name)?;
        ensure!(
            if *name == "questSelect" {
                i32::try_from(n).is_ok()
            } else {
                n >= -1
            },
            "native setup integer outside range"
        );
        if [
            "questId",
            "questPhase",
            "activeDeckId",
            "userEquipId",
            "followerId",
            "followerClassId",
            "followerSupportDeckId",
        ]
        .contains(name)
        {
            ensure!(n >= 0, "negative native setup identity");
        }
    }
    for name in LISTS {
        let values = array_field(fields, name)?;
        ensure!(
            values.len() <= 64 && values.iter().all(|v| v.as_i64().is_some_and(|n| n >= 0)),
            "bounded native setup list required"
        );
    }
    for name in MAPS {
        choice(
            &unpack(fields.get(name).context("native choice field required")?)?,
            0,
        )?;
    }
    for name in SCALARS.iter().chain(LISTS).chain(MAPS) {
        ensure!(
            lsg_crypto_codec::json_encode(&fields[*name])?.len() <= 32768,
            "native setup field too large"
        );
    }
    ensure!(
        number(fields, "questId")? > 0 && number(fields, "questPhase")? > 0,
        "positive quest phase required"
    );
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub(super) struct Engine {
    runtime: battle_runtime::Runtime,
    drops: battle_drops::Daily,
    chest: Value,
    pin: String,
    ap_quote_source_pin: String,
    post_missions: post_battle_missions::Policy,
    #[serde(skip)]
    pub(super) private_boosted: bool,
    boosted: bool,
    difficulty: String,
}
fn ordered_calls_enabled(boosted: bool, pin: &str) -> bool {
    boosted && pin == workload::MASTER && std::env::var("LSG_ORDERED_CALLS").as_deref() != Ok("0")
}
impl Engine {
    pub(super) fn storage(&mut self, io: &pack::Storage<'_>) -> Result<()> {
        self.check_byo()?;
        self.runtime.storage(io)
    }
    pub(super) fn check_byo(&self) -> Result<()> {
        self.runtime.check_byo()
    }
    pub(super) fn apply_admission(&mut self, boosted: bool) {
        if !ordered_calls_enabled(boosted, &self.pin) {
            self.runtime.disable_ordered_calls();
        }
    }
    pub(super) fn needs_release_tables(&self, quest: i64, phase: i64) -> Result<bool> {
        // Chapter passives and permanent story milestones depend on
        // off-team skills and non-base limit forms, including on victory.
        if (1000000..=1000011).contains(&quest) {
            // Preserve the compact tutorial support projection.
            return Ok(false);
        }
        if starter_story_growth::applies((quest, phase)) || (2000100..=2000499).contains(&quest) {
            return Ok(true);
        }
        let Some(model) = self.runtime.extended(quest, phase, 0) else {
            return Ok(false);
        };
        Ok(matches!(
            model.group()?,
            "pre-russia" | "post-russia" | "main-interlude"
        ))
    }
    pub(super) fn panel_kinds(&self) -> BTreeMap<i64, &str> {
        self.runtime.panel_kinds()
    }
    pub(super) fn with_difficulty(mut self, mode: &str) -> Self {
        self.difficulty = mode.into();
        self
    }
    pub(super) fn save_chapter_party(
        &self,
        master: &Value,
        tables: &mut Value,
        fields: &Fields,
        stage: &Value,
        at: i64,
    ) -> Result<Value> {
        let request = event_party::decode(fields)?;
        ensure!(
            stage["completed"] == true
                && stage["signed_up"] == true
                && rows(tables, "battle")?.is_empty(),
            "chapter formation requires idle completed teaching"
        );
        if self
            .runtime
            .extended(request.key.0, request.key.1, 0)
            .is_none()
            && historical::family(master, request.key.0).is_some()
        {
            return event_party::history::save(master, tables, &request, at);
        }
        let model = if let Some(extended) = self.runtime.extended(request.key.0, request.key.1, 0) {
            if matches!(extended.group()?, "post-russia" | "servant") {
                let (q, p) = request.key;
                let mut source = None;
                for phase in rows(master, "mstQuestPhase")?
                    .iter()
                    .filter(|r| r["phase"] == p && r["questId"] != q)
                {
                    let options = phase["script"]
                        .get("questSelect")
                        .filter(|v| !v.is_null())
                        .unwrap_or(&phase["questSelect"]);
                    if let Some(index) = options
                        .as_array()
                        .and_then(|a| a.iter().position(|v| *v == q))
                    {
                        let parent = phase["questId"]
                            .as_i64()
                            .context("event formation parent")?;
                        ensure!(
                            source.is_none()
                                && self
                                    .branch(master, parent, p, 0, index as i64)?
                                    .is_some_and(|b| b.child == q),
                            "ambiguous event formation branch"
                        );
                        source = Some(parent);
                    }
                }
                self.runtime
                    .extended(source.unwrap_or(q), p, 0)
                    .context("formation parent policy")?
                    .admit(
                        master,
                        tables,
                        &self.runtime,
                        at,
                        None,
                        false,
                        workload::rules(self.boosted, &self.pin),
                    )?;
                return event_party::save_post(master, tables, &request, extended, at);
            }
            ensure!(
                extended.group()? == "pre-russia",
                "event-deck adapter requires a pre-Russia chapter"
            );
            extended.admit(
                master,
                tables,
                &self.runtime,
                at,
                None,
                false,
                workload::rules(self.boosted, &self.pin),
            )?;
            &extended.core
        } else {
            self.runtime
                .main_battles()?
                .admit_party(master, tables, request.key, 0, at)?
        };
        event_party::save(master, tables, &request, model.binding(), stage)
    }
    pub fn finish_without_rewards(&self, tables: &mut Value, report: &Value) -> Result<Value> {
        ensure!(
            matches!(report["battleResult"].as_i64(), Some(2 | 3)),
            "negative result required"
        );
        let battle = tables["battle"]
            .as_array()
            .and_then(|rows| rows.first())
            .context("active negative result battle")?
            .clone();
        let mut success = self.snapshot(tables, report)?;
        tables["battle"] = json!([]);
        battle_snapshot::project(&mut success, tables, &battle)?;
        Ok(success)
    }
    pub(super) fn snapshot(&self, tables: &Value, report: &Value) -> Result<Value> {
        ensure!(
            rows(tables, "battle")?.len() == 1,
            "one active battle required"
        );
        let battle = &tables["battle"][0];
        ensure!(
            report["battleId"].as_i64().is_some() && report["battleId"] == battle["id"],
            "result battle identity differs"
        );
        ensure!(
            matches!(report["battleResult"].as_i64(), Some(1..=3)),
            "native result status differs"
        );
        action_evidence(report, battle)?;
        let mut success: Value = Value::Object(
            self.runtime
                .result_success()
                .as_object()
                .context("native result prototype")?
                .iter()
                .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
                .collect(),
        );
        success["battleId"] = battle["id"].clone();
        success["battleResult"] = report["battleResult"].clone();
        success["myDeck"] = battle["battleInfo"]["myDeck"].clone();
        for (out, name) in [
            ("oldUserGame", "userGame"),
            ("oldUserSvt", "userSvt"),
            ("oldUserEquip", "userEquip"),
            ("oldUserSvtCollection", "userSvtCollection"),
            ("oldUserQuest", "userQuest"),
        ] {
            success[out] = tables[name].clone();
        }
        for name in [
            "followerId",
            "followerType",
            "followerClassId",
            "followerSupportDeckId",
        ] {
            success[name] = battle[name].clone();
        }
        if battle["questId"] == 1000000 && battle["questPhase"] == 1 {
            success["oldUserEquip"] = json!([]);
            return Ok(success);
        }
        if fixed_npc_without_equip(&battle["battleInfo"]) {
            success["oldUserEquip"] = json!([]);
            return Ok(success);
        }
        let selected: Vec<_> = rows(tables, "userEquip")?
            .iter()
            .filter(|r| r["id"] == battle["battleInfo"]["userEquipId"])
            .cloned()
            .collect();
        ensure!(
            selected.len() == 1,
            "result needs its selected equipment snapshot"
        );
        let q = battle["questId"]
            .as_i64()
            .context("result quest identity")?;
        if mystic(q)
            || quest_catalog::daily(q)
            || quest_catalog::trial(q)
            || [quest_catalog::EMBER, quest_catalog::QP].contains(&q)
        {
            success["oldUserEquip"] = json!(selected);
        }
        Ok(success)
    }
    pub fn win(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        request: Settlement<'_>,
    ) -> Result<Value> {
        if request.receipt.get("extended_party").is_some() {
            let mut proposed = tables.clone();
            let mut counts = counters.clone();
            let success =
                self.win_inner(master, &mut proposed, &mut counts, request, Some(tables))?;
            *tables = proposed;
            *counters = counts;
            Ok(success)
        } else {
            self.win_inner(master, tables, counters, request, None)
        }
    }
    fn win_inner(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        request: Settlement<'_>,
        original: Option<&Value>,
    ) -> Result<Value> {
        let Settlement {
            report,
            receipt,
            at,
        } = request;
        let boosted = frozen_boosted(receipt)?;
        let trace = performance::Trace::new("battle-win", true);
        let mut success = self.snapshot(tables, report)?;
        if let Some(index) = receipt.get("recommendSupportIdx") {
            success["recommendSupportIdx"] = index.clone();
        }
        trace.mark("old-snapshot");
        let mut battle = tables["battle"][0].clone();
        let parent = battle["questId"].as_i64().context("winning quest")?;
        let p = battle["questPhase"].as_i64().context("winning phase")?;
        let variant = receipt["enemy_select"].as_i64().unwrap_or(0);
        let branch = self.branch(
            master,
            parent,
            p,
            variant,
            battle["questSelect"].as_i64().unwrap_or(0),
        )?;
        let q = branch.map_or(parent, |b| b.child);
        if q != parent {
            let wire = digest(&lsg_crypto_codec::json_encode(&battle)?);
            battle["questId"] = json!(q);
            ensure!(
                receipt["branch"]
                    == json!({"wire_sha256":wire,"combat_sha256":digest(&lsg_crypto_codec::json_encode(&battle)?)}),
                "selected combat or parent wire changed"
            );
        } else {
            ensure!(
                receipt.get("branch").is_none(),
                "unexpected child combat receipt"
            );
        }
        let domain = receipt["domain"].as_str().context("frozen reward domain")?;
        if domain == "servant"
            && let Some((_, Some(actor))) = self.servant_event(master, tables, q, p, variant)?
            && actor.mixed
        {
            let ordinary = rows(&battle["battleInfo"]["myDeck"], "svts")?
                .iter()
                .filter(|s| {
                    s["isFollowerSvt"] == true && s["npcFollowerSvtId"] == 0 && s["npcSvtId"] == 0
                })
                .count();
            ensure!(
                ordinary == 1
                    || (boosted
                        && std::env::var("LSG_MIXED_NPC").as_deref() == Ok("1")
                        && !battle_support::allowed(master, q, p, true)?
                        && event_party::phase_pair(master, (q, p), &actor, &battle)?),
                "mixed submitted NPC requires one ordinary support on settlement"
            );
        }
        let extended = self
            .runtime
            .extended(q, p, receipt["enemy_select"].as_i64().unwrap_or(0));
        let entry = self.runtime.encounter(domain, q, p, variant)?;
        if let Some(model) = extended {
            model.validate_result(master, entry, &battle, report)?;
        } else {
            validate_win(master, entry, &battle, report)?;
        }
        ensure!(
            domain != "servant" || original.is_some(),
            "servant settlement requires a staged transaction"
        );
        let main = if let Some(model) = extended {
            Some(&model.core)
        } else if domain == "pre-russia" && battle_main::applies(master, q)? {
            let model = self.runtime.main_battles()?.model(
                q,
                p,
                receipt
                    .get("enemy_select")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
            )?;
            let policy = model.bind(&battle)?;
            let policy = if receipt["parallel_replay_rewards"] == true {
                policy.replay(master)?
            } else {
                policy
            };
            ensure!(
                receipt["frozen"]["policy_json"] == policy.source()
                    && receipt["frozen"]["phase_qp"] == model.qp(boosted)?
                    && receipt["AP_policy"] == model.ap,
                "frozen main source policy changed"
            );
            Some(model)
        } else {
            None
        };
        if let Some(model) = extended {
            ensure!(
                receipt.get("extended_result") == model.result_policy(),
                "frozen extended result source changed"
            );
            ensure!(
                receipt["extended_party"] == model.formation_pin(&battle, tables)?
                    && receipt["frozen"]["policy_json"] == {
                        let policy = model.core.bind(&battle)?;
                        let policy = if q == 91800101 {
                            policy.mission_attempt(tables)?
                        } else {
                            policy
                        };
                        if receipt["parallel_replay_rewards"] == true {
                            policy.replay(master)?
                        } else {
                            policy
                        }
                    }
                    .source()
                    && receipt["AP_policy"] == model.core.ap,
                "frozen extended source/party changed"
            );
        }
        ensure!(
            ["daily", "welfare"].contains(&domain)
                || domain == "history" && historical::family(master, q).is_some()
                || domain == "mystic" && mystic(q)
                || domain == "trial" && quest_catalog::trial(q)
                || extended.is_some()
                || domain == "pre-russia" && (pre_free(master, q)? || main.is_some()),
            "victory lifecycle requires its domain adapter"
        );
        let (qp, sources) = battle_rewards::compiled_bound(
            master,
            &self.runtime,
            &battle,
            &entry["phase"],
            &self.pin,
            extended.is_some() && matches!(domain, "post-russia" | "servant"),
        )?;
        let chapter_policy =
            if let Some(model) = main.filter(|m| !m.is_extended() || domain == "pre-russia") {
                chapter_party::select(master, tables, (q, p), model.binding())?
                    .map(|(_, policy)| policy)
            } else {
                None
            };
        ensure!(
            chapter_policy.as_ref() == receipt.get("chapter_party"),
            "saved chapter formation changed during battle"
        );
        let mut gains =
            battle_progression::gains(master, &battle, entry, &sources, boosted, main, &self.pin)?;
        if let Some(tea) = receipt.get("tea") {
            battle_tea::validate(master, tables, &battle, tea)?;
            battle_tea::multiply(&mut gains, tea)?;
        }
        ensure!(
            qp == receipt["frozen"]["qp_bonus"] && gains == receipt["gains"],
            "frozen party reward policy changed"
        );
        if domain == "post-russia" {
            self.settle_ort(
                master,
                tables,
                &battle,
                &Settlement {
                    report,
                    receipt,
                    at,
                },
            )?;
        }
        if matches!(battle["followerType"].as_i64(), Some(1..=4))
            && !extended
                .is_some_and(|m| m.source["mechanism"] == "offline-main-prologue-forced-support-v1")
        {
            battle_support::award(master, tables, &battle, &sources, at)?;
        }
        let progress_entry = if parent == q {
            entry
        } else {
            self.runtime.encounter(domain, parent, p, variant)?
        };
        let q = parent;
        let old = tables["userQuest"]
            .as_array()
            .context("quest progress")?
            .iter()
            .find(|r| r["questId"] == q)
            .context("started quest progress")?
            .clone();
        let source_q = match q {
            quest_catalog::EMBER => 94061635,
            quest_catalog::QP => 94061640,
            _ => q,
        };
        let last = rows(master, "mstQuestPhase")?
            .iter()
            .filter(|r| r["questId"] == source_q)
            .filter_map(|r| r["phase"].as_i64())
            .max()
            .context("last quest phase")?;
        let mut clear_gifts = clear_gifts(master, progress_entry, &old, p, last)?;
        if domain == "trial" && q == quest_catalog::NEW_YEAR_TRIAL && p == 1 && p == last {
            trial_first_clear_gifts(master, &old, &mut clear_gifts)?;
        }
        if historical::family(master, q).is_some() {
            historical::guard_clear(tables, counters, &mut clear_gifts, (q, p))?;
        }
        let clear_gifts = if receipt["parallel_replay_rewards"] == true {
            parallel_replay::rewards::gifts(master, &clear_gifts, true)?.0
        } else {
            clear_gifts
        };
        if let Some(model) = main {
            let quote = model.quote(
                master,
                branch::quote_view(tables, branch)?.as_ref(),
                battle["createdAt"].as_i64().context("AP setup time")?,
                battle["userId"].as_i64().context("AP owner")?,
                &self.ap_quote_source_pin,
            )?;
            ensure!(
                quote.as_ref() == receipt.get("AP_quote"),
                "main AP quote differs from setup source/state"
            );
            let payable = battle_main::payable(&model.ap, quote.as_ref())?;
            tables["userGame"][0] =
                quest_ap::apply(&tables["userGame"][0], at, 300, &payable, "victory")?.0;
        } else if receipt["AP_on_victory"] == true {
            ap::spend(
                &mut tables["userGame"][0],
                at,
                receipt["AP_cost"].as_i64().context("frozen AP cost")?,
                300,
                true,
            )?;
        }
        let awards = battle_progression::apply(master, tables, &battle, &gains, at)?;
        if let Some(tea) = receipt.get("tea") {
            battle_tea::consume(master, tables, &battle, tea, at)?;
        }
        trace.mark("progression");
        let mut display = Vec::new();
        // The rank-ten card and coin bundle also belongs to standard accounts.
        {
            for award in awards.into_iter().filter(|r| boosted || r["rank"] == 10) {
                let mut gift = award["gift"].clone();
                let rank = award["rank"].as_i64().context("bond award rank")?;
                if gift["type"] == 2 && gift["objectId"] == 2 {
                    let rate = if (6..=9).contains(&rank) {
                        10
                    } else if (11..=15).contains(&rank) {
                        5
                    } else {
                        1
                    };
                    gift["num"] = json!(
                        gift["num"]
                            .as_i64()
                            .context("bond gift amount")?
                            .checked_mul(rate)
                            .context("bond gift overflow")?
                    );
                }
                let native =
                    present::grant(master, tables, counters, std::slice::from_ref(&gift), at)?;
                let ids: Vec<_> = rows(&native, "getSvts")?
                    .iter()
                    .map(|r| r["userSvtId"].clone())
                    .collect();
                let ids = if ids.is_empty() { vec![json!(0)] } else { ids };
                for id in ids {
                    display.push(json!({"type":gift["type"],"objectId":gift["objectId"],"num":if id==0{gift["num"].clone()}else{json!(1)},"userSvtId":id,"isNew":false,"isGetEffect":false,"limitCount":gift["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
                }
            }
        }
        tables["userGame"][0]["updatedAt"] = json!(at);
        let progress = rows_mut(tables, "userQuest")?
            .iter_mut()
            .find(|r| r["questId"] == q)
            .context("winning progress row")?;
        progress["questPhase"] = json!(
            progress["questPhase"]
                .as_i64()
                .context("quest phase")?
                .max(p)
        );
        progress["clearNum"] = json!(
            progress["clearNum"]
                .as_i64()
                .context("quest clear count")?
                .checked_add(i64::from(p == last))
                .context("quest clear count overflow")?
        );
        progress["isNew"] = json!(false);
        progress["status"] = json!(0);
        progress["updatedAt"] = json!(at);
        if domain == "servant" {
            servant_quest_growth::apply_staged(
                master,
                original.context("original servant tables")?,
                tables,
                (q, p),
                at,
                &self.pin,
            )?;
        }
        if main.is_some() && starter_story_growth::applies((q, p)) {
            *tables = starter_story_growth::apply(master, tables, (q, p), at)?.0;
        }
        // Solomon's return is a story-only transition in story_engine.
        if (q, p) == (1000819, 1)
            && domain == "pre-russia"
            && receipt["parallel_replay_rewards"] != true
        {
            let game = &mut tables["userGame"][0];
            let flag = game["tutorial1"].as_i64().context("Solomon heroine flag")?;
            let next = flag | (1_i64 << 26);
            if next != flag {
                game["tutorial1"] = json!(next);
                game["updatedAt"] = json!(at);
            }
        }
        // Replay suppresses permanent chapter awards. After filtering, an
        // empty batch has no delivery work, just like post-teaching phases.
        if (domain == "pre-russia"
            || extended.is_some()
            || domain == "history" && clear_gifts.iter().any(|g| g["type"] != 2)
            || domain == "trial")
            && !((q == 1000003 || receipt["parallel_replay_rewards"] == true)
                && clear_gifts.is_empty())
        {
            // win() retains the original account until the whole proposal succeeds.
            let staged = if original.is_some() {
                tables.take()
            } else {
                tables.clone()
            };
            let (after, next_counts, infos) = progress_clear(
                self.private_boosted
                    && receipt["parallel_replay_rewards"] != true
                    && domain != "history",
                master,
                staged,
                counters,
                story_delivery::Request {
                    scope: battle["userId"].as_i64().context("Free delivery owner")?,
                    key: (q, p),
                    at,
                    gifts: &clear_gifts,
                    chapter: old["clearNum"] == 0 && receipt["parallel_replay_rewards"] != true,
                    domain: if domain == "trial" {
                        "trial"
                    } else if domain == "servant" {
                        "servant"
                    } else if domain == "main-interlude" {
                        "interlude"
                    } else {
                        "main"
                    },
                    boosted,
                    chapter_policy: if main.is_some() {
                        self.runtime.main_battles()?.chapter(master, q)?
                    } else {
                        None
                    },
                },
            )?;
            *tables = after;
            *counters = next_counts;
            display.extend(infos);
        } else {
            for gift in clear_gifts {
                if domain == "mystic" && gift["type"] == 5 {
                    let target = gift["objectId"].as_i64().context("equipment gift")?;
                    ensure!(p == last && gift["num"] == 1, "equipment clear reward");
                    if !rows(tables, "userEquip")?
                        .iter()
                        .any(|e| e["equipId"] == target)
                    {
                        workshop::grant_master_equipment(
                            master,
                            tables,
                            counters,
                            battle["userId"].as_i64().context("equipment owner")?,
                            target,
                            at,
                        )?;
                        display.push(json!({"type":5,"objectId":target,"num":1,"isNew":true,"isGetEffect":false,"userSvtId":0,"limitCount":0,"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
                    }
                    continue;
                }
                ensure!(
                    gift["type"] == 2,
                    "first-clear card requires its chapter adapter"
                );
                let amount = gift["num"].as_i64().context("clear gift amount")?;
                present::item_credit(
                    master,
                    tables,
                    gift["objectId"].as_i64().context("clear gift object")?,
                    amount,
                    at,
                )?;
                display.push(json!({"type":gift["type"],"objectId":gift["objectId"],"num":amount,"isNew":false,"isGetEffect":false,"userSvtId":0,"limitCount":gift["limitCount"],"isSkipSvtDetail":false,"overwriteTitleSprite":null}));
            }
        }
        let (drops, delivery) = battle_rewards::deliver(
            master,
            tables,
            counters,
            &battle,
            &receipt["frozen"],
            &self.drops,
            at,
        )?;
        let delivered: Vec<_> = rows(&delivery, "delivered")?
            .iter()
            .filter(|row| row["num"].as_i64().is_some_and(|num| num > 0))
            .cloned()
            .collect();
        // A scripted victory proves completion but does not authenticate any
        // enemy deaths. Keep quest, party and delivered-loot activity intact.
        let defeated = post_battle_missions::Policy::victory_deaths(&battle, report)?;
        *counters = self
            .post_missions
            .record(tables, counters, &battle, at, &defeated, &delivered)?;
        success["resultDropInfos"] = drops;
        trace.mark("rewards");
        success["phaseClearQp"] = delivery["phase_qp_granted"].clone();
        success["originalPhaseClearQp"] = receipt["frozen"]["phase_qp"]["original_qp"].clone();
        success["friendshipExpBase"] = json!(
            entry["phase"]["friendshipExp"]
                .as_i64()
                .context("base bond")?
                .checked_mul(if boosted { 5 } else { 1 })
                .context("base bond overflow")?
        );
        if extended.is_some()
            && workload::rules(boosted, &self.pin).personal
            && report["winResult"] == 1
        {
            personal_boss::victory(master, tables, &entry["phase"], q, p, at)?;
        }
        let display: Vec<_> = display
            .into_iter()
            .filter(|gift| historical::can_display(domain, gift))
            .collect();
        success["rewardInfos"] = json!(display);
        tables["battle"] = json!([]);
        // The child supplies combat data only. The client snapshot tracks parent progress.
        battle["questId"] = json!(parent);
        battle_snapshot::project(&mut success, tables, &battle)?;
        trace.mark("compact-snapshot");
        Ok(success)
    }
    pub fn load(path: &std::path::Path, master: &Value, pin: &str, boosted: bool) -> Result<Self> {
        let mut runtime = battle_runtime::Runtime::load(path, pin)?;
        if !ordered_calls_enabled(boosted, pin) {
            runtime.disable_ordered_calls();
        }
        let chest = rows(&runtime.setup_template()["battleInfo"], "enemyDeck")?
            .iter()
            .flat_map(|d| d["svts"].as_array().into_iter().flatten())
            .flat_map(|s| s["dropInfos"].as_array().into_iter().flatten())
            .next()
            .context("native chest prototype missing")?
            .clone();
        let extra = vec![quest_catalog::welfare_gift(master)?];
        Ok(Self {
            runtime,
            drops: battle_drops::Daily::with_gifts(master, &extra)?,
            chest,
            pin: pin.into(),
            ap_quote_source_pin: battle_main::quote_source_pin(master)?,
            post_missions: post_battle_missions::Policy::load(master)?,
            private_boosted: false,
            boosted,
            difficulty: "normal".into(),
        })
    }
    pub fn setup(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        request: Setup<'_>,
    ) -> Result<BTreeMap<String, String>> {
        if self
            .runtime
            .extended(
                number(request.fields, "questId")?,
                number(request.fields, "questPhase")?,
                number(request.fields, "enemySelect")?,
            )
            .is_some()
        {
            let mut proposed = tables.clone();
            let mut counts = counters.clone();
            let meta = self.setup_inner(master, &mut proposed, &mut counts, request)?;
            *tables = proposed;
            *counters = counts;
            Ok(meta)
        } else {
            self.setup_inner(master, tables, counters, request)
        }
    }
    fn setup_inner(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        request: Setup<'_>,
    ) -> Result<BTreeMap<String, String>> {
        self.setup_source(master, tables, counters, request, None, None)
    }
    pub(super) fn setup_source(
        &self,
        master: &Value,
        tables: &mut Value,
        counters: &mut BTreeMap<String, i64>,
        request: Setup<'_>,
        chapter: Option<&parallel_replay::Chapter>,
        locked: Option<(u32, &story_dlc::Battle, u32)>,
    ) -> Result<BTreeMap<String, String>> {
        let replay = chapter.is_some();
        let Setup {
            fields,
            at,
            seed,
            selection,
        } = request;
        validate(fields)?;
        ensure!(
            rows(tables, "battle")?.is_empty(),
            "idle battle account required"
        );
        let parent = number(fields, "questId")?;
        let p = number(fields, "questPhase")?;
        let variant = number(fields, "enemySelect")?;
        let branch = self.branch(master, parent, p, variant, number(fields, "questSelect")?)?;
        let q = branch.map_or(parent, |b| b.child);
        let extended = self.runtime.extended(q, p, variant);
        let kind = if let Some((_, _, source)) = locked {
            ensure!(
                q == parent && p == 1 && variant == 0,
                "fixed encounter source coordinate"
            );
            self.runtime.encounter_kind(i64::from(source), p, variant)?
        } else if let Some(model) = extended {
            let admission = self
                .runtime
                .extended(parent, p, variant)
                .context("branch admission model")?;
            admission.admit(
                master,
                tables,
                &self.runtime,
                at,
                chapter,
                q == parent,
                workload::rules(self.boosted, &self.pin),
            )?;
            if q != parent && model.group()? == "post-russia" {
                quest_ap::apply(&tables["userGame"][0], at, 300, &model.core.ap, "setup")?;
            }
            model.group()?
        } else if historical::family(master, q).is_some() {
            historical::admit(master, tables, parent, p)?;
            if q != parent {
                historical::admit(master, tables, q, p)?;
            }
            if mystic(q) { "mystic" } else { "history" }
        } else if mystic(q) {
            admit_mystic(master, tables, q, p, at)?;
            "mystic"
        } else if quest_catalog::daily(q) {
            "daily"
        } else if quest_catalog::trial(q) {
            ensure!(p == 1 && variant == 0, "trial phase and enemy variant");
            ensure!(
                rows(tables, "userQuest")?.iter().any(|r| {
                    r["questId"] == 1000011 && r["clearNum"].as_i64().is_some_and(|n| n > 0)
                }),
                "trial requires intro clear"
            );
            ensure!(
                !rows(tables, "userQuest")?.iter().any(|r| {
                    r["questId"] == q && r["clearNum"].as_i64().is_some_and(|n| n > 0)
                }),
                "trial already cleared"
            );
            "trial"
        } else if [quest_catalog::EMBER, quest_catalog::QP].contains(&q) {
            "welfare"
        } else if pre_free(master, q)? {
            admit_free(master, tables, q, p, at)?;
            "pre-russia"
        } else if battle_main::applies(master, q)? {
            self.runtime.main_battles()?.admit(
                master,
                tables,
                (q, p),
                number(fields, "enemySelect")?,
                at,
            )?;
            "pre-russia"
        } else {
            bail!("battle admission policy not migrated for this quest")
        };
        ensure!(
            locked.is_some() || kind != "welfare" || self.boosted,
            "welfare quests require boosted economy"
        );
        // A mounted locked-NPC quest is not present in the immutable source
        // encounter catalog. Use its authored source as the ordinary template;
        // the projected quest and frozen party replace its identity below.
        let catalog_quest = locked.map_or(q, |(_, _, source)| i64::from(source));
        let entry =
            self.runtime
                .encounter(kind, catalog_quest, p, number(fields, "enemySelect")?)?;
        let main = if let Some(model) = extended {
            Some(&model.core)
        } else if kind == "pre-russia" && battle_main::applies(master, q)? {
            Some(
                self.runtime
                    .main_battles()?
                    .model(q, p, number(fields, "enemySelect")?)?,
            )
        } else {
            None
        };
        self.runtime.phase_resource_proof(
            kind,
            catalog_quest,
            p,
            number(fields, "enemySelect")?,
        )?;
        for name in ["itemId", "boostId", "restartWave"] {
            ensure!(
                number(fields, name)? == 0,
                "unsupported native consumable or restart"
            );
        }
        let history = if locked.is_none() && kind == "history" {
            event_party::history::load(master, tables, (q, p), at)?
        } else {
            None
        };
        let mut normalized;
        let fields = if selection.is_none()
            && history
                .as_ref()
                .is_some_and(|h| h.matches_guest_hint(fields))
        {
            normalized = fields.clone();
            normalized.insert("followerId".into(), json!(0));
            &normalized
        } else {
            fields
        };
        let event = self.servant_event(master, tables, q, p, variant)?;
        if let Some(selected) = selection {
            battle_support::validate_request(selected, fields)?;
        }
        let saved_npc = event
            .as_ref()
            .is_some_and(|(_, npc)| npc.as_ref().is_some_and(|v| !v.mixed));
        if saved_npc {
            ensure!(
                selection.is_none() && (-1..=4).contains(&number(fields, "followerType")?),
                "native saved NPC hints"
            );
        } else if selection.is_none() {
            for name in [
                "followerId",
                "followerType",
                "followerClassId",
                "followerSupportDeckId",
            ] {
                ensure!(
                    number(fields, name)? == 0
                        || (name == "followerType"
                            && number(fields, name)? == -1
                            && (history.as_ref().is_some_and(|h| h.has_npcs())
                                || extended
                                    .is_some_and(|m| m.source["formation"]["mode"] == "fixed-npc")
                                    && event_party::mixed::applies(master, (q, p))?)),
                    "frozen support selection required"
                );
            }
        }
        let game = &tables["userGame"][0];
        let scope = game["userId"]
            .as_i64()
            .filter(|v| *v > 0)
            .context("native account scope")?;
        let deck = rows(tables, "userDeck")?
            .iter()
            .find(|d| d["id"] == game["activeDeckId"])
            .context("active native deck")?;
        ensure!(
            [json!(0), game["activeDeckId"].clone()]
                .contains(&json!(number(fields, "activeDeckId")?))
                && ([json!(0), deck["deckInfo"]["userEquipId"].clone()]
                    .contains(&json!(number(fields, "userEquipId")?))
                    || history
                        .as_ref()
                        .is_some_and(|h| h.deck["userEquipId"] == fields["userEquipId"])
                    || event.as_ref().is_some_and(|(saved, _)| saved["userEquipId"]
                        == fields["userEquipId"]
                        && tables["userEquip"].as_array().is_some_and(|rs| rs
                            .iter()
                            .any(|v| v["userId"] == scope && v["id"] == fields["userEquipId"])))),
            "native deck/equipment selection differs"
        );
        let template = self.runtime.setup_template();
        let party = battle_party::Party::new(master, &self.pin);
        let (chapter_deck, chapter_policy) =
            if let Some(model) = main.filter(|m| !m.is_extended() || kind == "pre-russia") {
                match chapter_party::select(master, tables, (q, p), model.binding())? {
                    Some((deck, policy)) => (Some(deck), Some(policy)),
                    None => (None, None),
                }
            } else {
                (None, None)
            };
        if let Some(deck) = chapter_deck
            && selection.is_none()
        {
            chapter_party::require_owned_starting_row(deck)?;
        }
        let fragment = if let Some((id, encounter, _)) = locked {
            ensure!(
                extended.is_none()
                    && main.is_none()
                    && history.is_none()
                    && event.is_none()
                    && selection.is_none(),
                "locked party needs ordinary source"
            );
            let equip = &deck["deckInfo"]["userEquipId"];
            let mut fragment = json!({"userSvt":[],"myDeck":{"svts":[],"userEquipId":equip,"waveSvts":[]},"userEquipId":equip});
            let fixed = dlc_battle::fixed(master, id, encounter)?;
            battle_extended::attach_fixed(
                master,
                tables,
                template,
                &mut fragment,
                at,
                &self.pin,
                fixed,
                vec![],
            )?;
            fragment
        } else if let Some(model) = extended {
            model.party(
                master,
                tables,
                template,
                selection,
                at,
                &entry["definition"],
            )?
        } else if let Some(h) = history {
            h.build(master, tables, template, at, selection, &self.pin)?
        } else {
            party.native_with_deck(template, tables, at, selection, chapter_deck)?
        };
        self.runtime
            .check_resources(&party.resources(rows(&fragment, "userSvt")?)?)?;
        // Native empty_structure empties containers; battleInfo keeps its field schema.
        let mut battle = Value::Object(
            template
                .as_object()
                .context("native battle prototype")?
                .iter()
                .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
                .collect(),
        );
        let mut info: Map<String, Value> = template["battleInfo"]
            .as_object()
            .context("native battle info")?
            .iter()
            .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
            .collect();
        info.extend(
            fragment
                .as_object()
                .context("native party fragment")?
                .clone(),
        );
        info.insert(
            "dataVer".into(),
            fields.get("dataVer").cloned().context("dataVer required")?,
        );
        info.insert(
            "appVer".into(),
            fields.get("appVer").cloned().context("appVer required")?,
        );
        info.insert("deckNo".into(), json!(1));
        battle["battleInfo"] = Value::Object(info);
        battle = if let Some(model) = extended {
            model.populate(master, entry, &battle)?
        } else {
            battle_components::populate_ordinary(&battle, &entry["definition"], &entry["quest"])?
        };
        ensure!(
            (1..=i32::MAX as i64).contains(&seed),
            "bounded battle seed required"
        );
        let seed_key = format!("tutorial:seed:{seed}");
        ensure!(
            counters.get(&seed_key).copied().unwrap_or(0) == 0,
            "battle seed already used"
        );
        let sequence = counters
            .get("tutorial:battle_id")
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .context("battle sequence exhausted")?;
        let id = 802000000000000_i64
            .checked_add(sequence)
            .context("battle identity exhausted")?;
        for (k, v) in [
            ("id", id),
            ("userId", scope),
            ("createdAt", at),
            ("seed", seed),
        ] {
            battle[k] = json!(v);
        }
        for k in [
            "followerId",
            "followerType",
            "followerClassId",
            "followerSupportDeckId",
        ] {
            battle[k] = json!(number(fields, k)?);
        }
        if let Some(selection) = selection {
            battle["followerType"] = selection["follower_type"].clone();
        }
        if let Some(binding) = branch {
            battle["questSelect"] = json!(binding.index);
        }
        if extended.is_none() {
            battle["questFlag"] = entry["phase"]
                .get("flag")
                .unwrap_or(&entry["quest"]["flag"])
                .clone();
        }
        if let Some((_, encounter, _)) = locked {
            battle["questId"] = json!(q);
            battle["questFlag"] = json!(285212704);
            if !encounter.waves.is_empty() {
                dlc_battle::waves(master, &mut battle, encounter)?;
            }
            tables["battle"] = json!([battle]);
            return Ok(BTreeMap::new());
        }
        let (policy, draw, role_json) = if let Some(model) = main {
            let role = model.bind(&battle)?;
            let role = if q == 91800101 {
                role.mission_attempt(tables)?
            } else {
                role
            };
            let role = if replay { role.replay(master)? } else { role };
            let draw = role.roll(seed)?;
            role.attach(&self.drops, &self.chest, &mut battle, &draw)?;
            (Value::Null, draw, Some(role.source().to_owned()))
        } else {
            let policy = self.drops.compile(
                q,
                p,
                entry["definition"]["source_sha"]
                    .as_str()
                    .context("encounter source")?,
                &entry["nice"],
            )?;
            let draw = battle_drops::roll(&policy, seed)?;
            self.drops.attach_inner(
                &self.chest,
                &mut battle,
                &draw,
                (kind == "history").then_some(&entry["nice"]),
            )?;
            (policy, draw, None)
        };
        if variant != 0
            && kind == "servant"
            && extended.is_some_and(|m| m.source["mechanism"] == "offline-map-friendship-v1")
        {
            battle["enemySelect"] = json!(variant);
        }
        if let Some(model) = extended.filter(|_| kind == "pre-russia") {
            let mechanism = &model.source["mechanism"];
            if mechanism != "offline-main-prologue-forced-support-v1" {
                battle["questFlag"] = entry["phase"]
                    .get("flag")
                    .unwrap_or(&entry["quest"]["flag"])
                    .clone();
            }
            if mechanism == "offline-main-babylonia-deterministic-branches-v1" {
                battle["enemySelect"] = json!(variant);
            }
        }
        if main.is_some_and(|m| !m.is_extended() || kind == "pre-russia") {
            chapter_scale::prepare(master, &mut battle)?;
            chapter_passives::prepare(master, tables, &mut battle, at)?;
        }
        if kind == "history" {
            historical::project_defeat_objective(entry, &mut battle)?;
            history_calls::restore(entry, &mut battle)?;
        }
        let difficulty = battle_display::difficulty(&mut battle, &self.difficulty)?;
        let (qp_bonus, sources) = battle_rewards::compiled_bound(
            master,
            &self.runtime,
            &battle,
            &entry["phase"],
            &self.pin,
            extended.is_some() && matches!(kind, "post-russia" | "servant"),
        )?;
        let mut gains = battle_progression::gains(
            master,
            &battle,
            entry,
            &sources,
            self.boosted,
            main,
            &self.pin,
        )?;
        let tea = battle_tea::freeze(
            master,
            tables,
            &battle,
            &reward_items(
                number(fields, "campaignItemId")?,
                array_field(fields, "useRewardAddItemIds")?,
            )?,
            at,
            self.boosted,
        )?;
        if let Some(policy) = &tea {
            battle_tea::multiply(&mut gains, policy)?;
        }
        let phase_qp = if let Some(model) = main {
            model.qp(self.boosted)?
        } else {
            let captured = q == 94061616 && p == 1;
            let base_qp = if captured {
                self.runtime.result_success()["originalPhaseClearQp"]
                    .as_i64()
                    .context("captured phase QP")?
            } else {
                entry["quest"]["recommendLv"]
                    .as_i64()
                    .or_else(|| entry["quest"]["recommendLv"].as_str()?.parse().ok())
                    .filter(|v| *v >= 0)
                    .or_else(|| {
                        (matches!(
                            kind,
                            "history" | "post-russia" | "servant" | "main-interlude"
                        ))
                        .then(|| match entry["quest"]["recommendLv"].as_str()? {
                            "EX" => Some(100),
                            v => v
                                .trim_end_matches(['+', '★'])
                                .parse()
                                .ok()
                                .filter(|v: &i64| *v >= 0),
                        })
                        .flatten()
                    })
                    .context("phase QP recommended level")?
                    .checked_add(4)
                    .and_then(|v| v.checked_mul(if kind == "pre-russia" { 130 } else { 100 }))
                    .context("phase QP overflow")?
            };
            let mut phase_qp = json!({"original_qp":base_qp,"estimated_not_server_exact":!captured,"offline_rule":if captured{"captured-exact"}else{"user-ordinary-level-formula"}});
            if self.boosted {
                phase_qp["original_qp"] = json!(
                    base_qp
                        .checked_mul(5)
                        .context("boosted phase QP overflow")?
                );
                phase_qp["canonical_base_qp"] = json!(base_qp);
                phase_qp["economy_profile"] = json!("offline_boosted");
                phase_qp["economy_policy"] = json!("offline-boosted-economy-v1");
            }
            phase_qp
        };
        let mut frozen = json!({"offline_rule":if main.is_some() {battle_role_drops::VERSION} else if kind=="pre-russia" {"offline-story-free-battle-v1"} else {"offline-daily-battle-v1"},"policy":policy,"draw":draw,"qp_bonus":qp_bonus,"phase_qp":phase_qp,"reward_inventory_rule":"offline-nonfull-battle-reward-inventory-v1"});
        if let Some(json) = role_json {
            frozen
                .as_object_mut()
                .context("main frozen object")?
                .remove("policy");
            frozen["policy_json"] = json!(json);
        }
        let mut preview = tables.clone();
        let mut preview_counts = counters.clone();
        let progress_entry = if q == parent {
            entry
        } else {
            self.runtime.encounter(kind, parent, p, variant)?
        };
        let q = parent;
        if kind == "pre-russia" || extended.is_some() || kind == "history" || kind == "trial" {
            let old = rows(tables, "userQuest")?
                .iter()
                .find(|r| r["questId"] == q)
                .unwrap_or(&Value::Null);
            let last = rows(master, "mstQuestPhase")?
                .iter()
                .filter(|r| r["questId"] == q)
                .filter_map(|r| r["phase"].as_i64())
                .max()
                .context("Free last phase preflight")?;
            let mut gifts = clear_gifts(master, progress_entry, old, p, last)?;
            if kind == "trial" && q == quest_catalog::NEW_YEAR_TRIAL && p == 1 && p == last {
                trial_first_clear_gifts(master, old, &mut gifts)?;
            }
            if historical::family(master, q).is_some() {
                historical::guard_clear(tables, &mut preview_counts, &mut gifts, (q, p))?;
            }
            let gifts = if replay {
                parallel_replay::rewards::gifts(master, &gifts, true)?.0
            } else {
                gifts
            };
            if !gifts.is_empty() && (kind != "history" || gifts.iter().any(|g| g["type"] != 2)) {
                (preview, preview_counts, _) = progress_clear(
                    self.private_boosted && !replay && kind != "history",
                    master,
                    preview,
                    counters,
                    story_delivery::Request {
                        scope,
                        key: (q, p),
                        at,
                        gifts: &gifts,
                        chapter: !replay && (old.is_null() || old["clearNum"] == 0),
                        domain: if kind == "trial" {
                            "trial"
                        } else if kind == "servant" {
                            "servant"
                        } else if kind == "main-interlude" {
                            "interlude"
                        } else {
                            "main"
                        },
                        boosted: self.boosted,
                        chapter_policy: if main.is_some() {
                            self.runtime.main_battles()?.chapter(master, q)?
                        } else {
                            None
                        },
                    },
                )?;
            }
        }
        battle_rewards::deliver(
            master,
            &mut preview,
            &mut preview_counts,
            &battle,
            &frozen,
            &self.drops,
            at,
        )?;
        let flag = if let Some(model) = main {
            &model.ap["effective_AP_flag"]
        } else {
            &battle["questFlag"]
        }
        .as_i64()
        .context("native quest flag")?;
        let cost = if let Some(model) = main {
            &model.ap["base_cost"]
        } else {
            &entry["definition"]["base_cost"]
        }
        .as_i64()
        .context("native AP cost")?;
        if let Some(model) = main {
            // Native ordinary-main setup spends/checks AP only for setup-paid
            // policies. Deferred victory uses its frozen campaign quote later.
            if model.ap["consume_at"] == "setup" {
                tables["userGame"][0] =
                    quest_ap::apply(&tables["userGame"][0], at, 300, &model.ap, "setup")?.0;
            } else {
                ensure!(model.ap["consume_at"] == "victory", "main AP timing");
            }
        } else {
            ensure!(
                ap::status(&tables["userGame"][0], at, 300)?["total"]
                    .as_i64()
                    .context("AP total")?
                    >= cost,
                "insufficient AP"
            );
            if flag & (1 << 30) == 0 {
                ap::spend(&mut tables["userGame"][0], at, cost, 300, true)?;
            }
        }
        let quests = rows_mut(tables, "userQuest")?;
        ensure!(
            quests.iter().filter(|r| r["questId"] == q).count() <= 1,
            "duplicate quest progress"
        );
        if !quests.iter().any(|r| r["questId"] == q) {
            quests.push(json!({"userId":scope,"questId":q,"questPhase":0,"clearNum":0,"challengeNum":0,"status":0,"isNew":true,"isEternalOpen":false,"expireAt":0,"createdAt":at,"updatedAt":at,"lastStartedAt":at}));
        }
        let progress = quests
            .iter_mut()
            .find(|r| r["questId"] == q)
            .context("quest progress")?;
        progress["challengeNum"] = json!(
            progress["challengeNum"]
                .as_i64()
                .context("challenge count")?
                .checked_add(1)
                .context("challenge count exhausted")?
        );
        progress["lastStartedAt"] = json!(at);
        progress["updatedAt"] = json!(at);
        let mut receipt = json!({"domain":kind,"frozen":frozen,"gains":gains,"AP_cost":cost,"AP_on_victory":flag&(1<<30)!=0});
        if let Some(index) = selection.and_then(|s| s["recommendation"].get("idx")) {
            receipt["recommendSupportIdx"] = index.clone();
        }
        if let Some(model) = extended.filter(|_| kind == "post-russia")
            && let Some(policy) = ort::freeze(master, tables, &battle, entry, model)?
        {
            receipt["ort"] = policy;
        }
        if branch.is_some_and(|b| b.child != parent) {
            let combat = digest(&lsg_crypto_codec::json_encode(&battle)?);
            battle["questId"] = json!(parent);
            receipt["branch"] = json!({"combat_sha256":combat,"wire_sha256":digest(&lsg_crypto_codec::json_encode(&battle)?)});
        }
        let (binding, pin) = command_spells::setup_binding(&battle)?;
        if replay {
            receipt["parallel_replay_rewards"] = json!(true);
        }
        if let Some(model) = extended {
            receipt["extended_party"] = model.formation_pin(&battle, tables)?;
            if let Some(policy) = model.result_policy() {
                receipt["extended_result"] = policy.clone();
            }
        }
        if let Some(policy) = tea {
            receipt["tea"] = policy;
        }
        if let Some(policy) = difficulty {
            receipt["difficulty"] = policy;
        }
        if let Some(model) = main {
            receipt["AP_policy"] = model.ap.clone();
            receipt["enemy_select"] = json!(number(fields, "enemySelect")?);
            receipt["AP_on_victory"] = json!(model.ap["consume_at"] == "victory");
            if let Some(policy) = chapter_policy {
                receipt["chapter_party"] = policy;
            }
            if let Some(quote) = model.quote(
                master,
                branch::quote_view(tables, branch)?.as_ref(),
                at,
                scope,
                &self.ap_quote_source_pin,
            )? {
                receipt["AP_quote"] = quote;
            }
        }
        let meta = BTreeMap::from([
            (binding, pin),
            (
                battle_control::coordinate_key(id),
                serde_json::to_string(&json!([q, p]))?,
            ),
            (
                format!("a23:battle:{id}:rewards"),
                serde_json::to_string(&receipt)?,
            ),
        ]);
        tables["battle"] = json!([battle]);
        counters.insert(seed_key, 1);
        counters.insert("tutorial:battle_id".into(), sequence);
        Ok(meta)
    }
}

/// The native log records command IDs, which need not be actor unique IDs.
pub fn action_evidence(report: &Value, battle: &Value) -> Result<Value> {
    let action = report["action"]
        .as_str()
        .context("native action text required")?;
    ensure!(action.chars().count() <= 65536, "native action too large");
    let value: Value = if action.is_empty() {
        ensure!(
            report["battleResult"] == 3
                && report["battleId"].as_i64().is_some()
                && report["battleId"] == battle["id"],
            "empty action restricted to exact retirement"
        );
        json!({"logs":"","dt":"","hd":"","data":""})
    } else {
        serde_json::from_str(action)?
    };
    let object = value.as_object().context("native action object required")?;
    ensure!(
        object.len() == 4
            && ["logs", "dt", "hd", "data"]
                .iter()
                .all(|k| object.contains_key(k))
            && value["hd"] == ""
            && value["data"] == "",
        "native action schema differs"
    );
    let logs = value["logs"]
        .as_str()
        .context("native logs text required")?
        .as_bytes();
    let mut cursor = 0;
    let mut commands = Vec::new();
    let integer = |cursor: &mut usize| -> Result<i64> {
        let begin = *cursor;
        while *cursor < logs.len() && logs[*cursor].is_ascii_digit() {
            *cursor += 1;
        }
        ensure!(*cursor > begin, "native command integer missing");
        Ok(std::str::from_utf8(&logs[begin..*cursor])?.parse()?)
    };
    while cursor < logs.len() {
        let uid = integer(&mut cursor)?;
        let token = *logs.get(cursor).context("native command type missing")?;
        cursor += 1;
        let kind = if token.is_ascii_uppercase() {
            i64::from(token - b'A')
        } else {
            ensure!(token == b'(', "native command type invalid");
            let n = integer(&mut cursor)?;
            ensure!(
                logs.get(cursor) == Some(&b')'),
                "native command closing token missing"
            );
            cursor += 1;
            n
        };
        ensure!(kind <= i32::MAX as i64, "native command kind overflow");
        commands.push(json!({"uid":uid,"kind":kind}));
    }
    let mut known = BTreeSet::new();
    for s in rows(&battle["battleInfo"]["myDeck"], "svts")?.iter().chain(
        rows(&battle["battleInfo"], "enemyDeck")?
            .iter()
            .flat_map(|d| d["svts"].as_array().into_iter().flatten()),
    ) {
        known.insert(s["uniqueId"].as_i64().context("native actor unique ID")?);
    }
    Ok(
        json!({"version":"offline-native-teaching-action-v1","action":action,"commands":commands,"actor_namespace":"BattleCommandData.uniqueId","setup_unique_ids":known,"command_uid_is_not_assumed_to_be_actor_id":true,"command_log_may_be_truncated":true,"per_turn_hp_or_critical_rates_proven":false,"report_sha256":digest(&lsg_crypto_codec::json_encode(report)?)}),
    )
}

// Native clients can send a single bond item through the legacy selector.
// Keep the identity, stock and non-stacking checks in battle_tea::freeze.
fn reward_items(campaign: i64, mut items: Vec<Value>) -> Result<Vec<Value>> {
    if campaign != 0 {
        ensure!(campaign > 0, "invalid campaign item");
        if items.is_empty() {
            items.push(json!(campaign));
        } else {
            ensure!(
                items.len() == 1 && items[0] == campaign,
                "conflicting reward items"
            );
        }
    }
    Ok(items)
}

#[test]
fn campaign_item_alias_never_stacks() -> Result<()> {
    let one = vec![json!(7)];
    assert_eq!(reward_items(7, vec![])?, one);
    assert_eq!(reward_items(0, one.clone())?, one);
    assert_eq!(reward_items(7, one.clone())?, one);
    assert!(reward_items(8, one).is_err());
    assert!(reward_items(-1, vec![]).is_err());
    Ok(())
}

#[cfg(all(test, feature = "runtime-audit"))]
#[test]
fn archived_defeat_objective_and_scripted_result() -> Result<()> {
    let db = std::sync::Arc::new(std::sync::Mutex::new(
        rusqlite::Connection::open_with_flags(
            std::env::var("GATE_AUDIT_DB")?,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?,
    ));
    let mut master = json!({});
    for key in ["mstAi", "mstAiField", "mstAiAct"] {
        master[key] = pack::read(&db, "table", &key)?;
    }
    for (q, p) in [(94088023, 2), (94088809, 3)] {
        let entry: Value = pack::read(&db, "battle_catalog_entries", &("history", q, p, 0))?;
        let party = json!({"battleInfo":{"userSvt":[{"id":1,"individuality":[]}],
            "myDeck":{"svts":[{"userSvtId":1,"uniqueId":1,"userSvtEquipIds":[]}]},
            "shiftDeck":[],"callDeck":[],"raidInfo":null,"startRaidInfo":null,"superBossInfo":null}});
        let mut battle =
            battle_components::populate_ordinary(&party, &entry["definition"], &entry["quest"])?;
        battle["battleInfo"]["enemyDeck"][0]["svts"][1]["dropInfos"] = json!([{"num":3}]);
        let original = battle.clone();
        let mut missing = entry.clone();
        missing["nice"]["stages"][0]["enemies"]
            .as_array_mut()
            .unwrap()
            .pop();
        historical::project_defeat_objective(&missing, &mut battle)?;
        assert_eq!(battle, original);
        historical::project_defeat_objective(&entry, &mut battle)?;
        historical::project_defeat_objective(&entry, &mut battle)?;
        let info = &battle["battleInfo"];
        let boss = &info["enemyDeck"][0]["svts"][0]["userSvtId"];
        assert_ne!(*boss, 1);
        assert_eq!(
            info["enemyDeck"][0]["svts"][0]["dropInfos"],
            json!([{"num":3}])
        );
        assert_eq!(rows(&info["enemyDeck"][0], "svts")?.len(), 1);
        assert_eq!(info["myDeck"], original["battleInfo"]["myDeck"]);
        assert_eq!(rows(info, "userSvt")?.len(), 2);
        assert_eq!(
            boss,
            &original["battleInfo"]["enemyDeck"][0]["svts"][0]["userSvtId"]
        );
        let mut report = json!({"battleResult":1,"winResult":2,"elapsedTurn":1,"reachedWave":1});
        validate_win(&master, &entry, &battle, &report)?;
        report["reachedWave"] = json!(2);
        assert!(validate_win(&master, &entry, &battle, &report).is_err());
    }
    Ok(())
}

fn validate_win(master: &Value, entry: &Value, battle: &Value, report: &Value) -> Result<()> {
    ensure!(
        report["battleResult"] == 1 && report["elapsedTurn"].as_i64().is_some_and(|t| t > 0),
        "victory and positive turn required"
    );
    let wave = report["reachedWave"].as_u64().context("victory wave")?;
    let waves = rows(&battle["battleInfo"], "enemyDeck")?.len() as u64;
    ensure!((1..=waves).contains(&wave), "victory wave bounds");
    if report["winResult"] == 1 {
        ensure!(wave == waves, "native victory must reach complete battle");
        return Ok(());
    }
    ensure!(report["winResult"] == 2, "unsupported scripted result");
    scripted_win(master, entry, report, wave)
}

pub(super) fn scripted_win(master: &Value, entry: &Value, report: &Value, wave: u64) -> Result<()> {
    let stage = rows(&entry["nice"], "stages")?
        .iter()
        .find(|s| s["wave"] == wave)
        .context("missing scripted wave")?;
    let actions: BTreeSet<_> = rows(master, "mstAiAct")?
        .iter()
        .filter(|r| r["type"] == 90)
        .filter_map(|r| r["id"].as_i64())
        .collect();
    let enemies = rows(stage, "enemies")?;
    for table in ["mstAiField", "mstAi"] {
        let mut roots: BTreeSet<i64> = if table == "mstAiField" {
            training::list(stage, "fieldAis")
                .filter_map(|a| a["id"].as_i64())
                .collect()
        } else {
            enemies
                .iter()
                .filter_map(|e| e["ai"]["aiId"].as_i64())
                .collect()
        };
        if roots.is_empty() {
            continue;
        }
        let mut index = BTreeMap::<i64, Vec<&Value>>::new();
        for a in rows(master, table)? {
            if let Some(id) = a["id"].as_i64() {
                index.entry(id).or_default().push(a);
            }
        }
        let mut visited = BTreeSet::new();
        while let Some(id) = roots.pop_first() {
            if !visited.insert(id) {
                continue;
            }
            for ai in index.get(&id).into_iter().flatten() {
                // The client reports script completion, not a kill list.
                // Do not credit the remaining enemies as defeated.
                let valid = match ai["cond"].as_i64() {
                    Some(78) => ai["vals"][0].as_i64().is_some_and(|limit| {
                        limit > 0 && report["elapsedTurn"].as_i64().is_some_and(|n| n >= limit)
                    }),
                    // Target selectors are individualities. A named boss often
                    // also carries its own servant ID as a trait.
                    Some(-96) => training::list(ai, "vals").any(|v| {
                        v.as_i64().is_some_and(|id| id > 0)
                            && enemies.iter().any(|e| {
                                e["svt"]["id"] == *v
                                    || training::list(e, "traits").any(|t| t["id"] == *v)
                            })
                    }),
                    Some(_) => true,
                    None => false,
                };
                if !valid {
                    continue;
                }
                if ai["aiActId"].as_i64().is_some_and(|a| actions.contains(&a)) {
                    return Ok(());
                }
                // A successor cannot bypass its parent turn or target gate.
                if let Some(next) = ai["avals"][0].as_i64().filter(|v| *v > 0) {
                    roots.insert(next);
                }
            }
        }
    }
    bail!("no matching scripted victory in this wave")
}
#[test]
fn source_bound_scripted_victories() -> Result<()> {
    let master = json!({"mstAiAct":[{"id":5,"type":90}],"mstAiField":[{"id":7,"aiActId":5,"cond":-96,"vals":[8]}],"mstAi":[]});
    let entry =
        json!({"nice":{"stages":[{"wave":1,"fieldAis":[{"id":7}],"enemies":[{"svt":{"id":8}}]}]}});
    let battle = json!({"battleInfo":{"enemyDeck":[{}]}});
    let mut report = json!({"battleResult":1,"winResult":2,"elapsedTurn":2,"reachedWave":1});
    let check = |m: &Value, r: &Value| validate_win(m, &entry, &battle, r);
    assert!(check(&json!({}), &report).is_err());
    check(&master, &report)?;
    let mut tagged = entry.clone();
    tagged["nice"]["stages"][0]["enemies"][0] = json!({"svt":{"id":17},"traits":[{"id":8}]});
    validate_win(&master, &tagged, &battle, &report)?;
    tagged["nice"]["stages"][0]["enemies"][0]["traits"] = json!([{"id":9}]);
    assert!(validate_win(&master, &tagged, &battle, &report).is_err());
    let mut turns = master.clone();
    turns["mstAiField"][0]["cond"] = json!(78);
    turns["mstAiField"][0]["vals"] = json!([3]);
    assert!(check(&turns, &report).is_err());
    let mut chain = turns.clone();
    chain["mstAiField"][0]["aiActId"] = json!(4);
    chain["mstAiField"][0]["avals"] = json!([11]);
    chain["mstAiField"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":11,"cond":0,"aiActId":5}));
    assert!(check(&chain, &report).is_err());
    report["elapsedTurn"] = json!(3);
    check(&turns, &report)?;
    check(&chain, &report)?;
    for (k, v) in [
        ("battleResult", 2),
        ("reachedWave", 0),
        ("reachedWave", 2),
        ("winResult", 3),
    ] {
        let mut bad = report.clone();
        bad[k] = json!(v);
        assert!(check(&master, &bad).is_err());
    }
    Ok(())
}

// The database is supplied externally. Enumerate from the master, never from
// the rules under test. Stages, not class previews, distinguish combat.
#[cfg(all(test, feature = "runtime-audit"))]
#[test]
fn permanent_phase_audit() -> Result<()> {
    let db = std::sync::Arc::new(std::sync::Mutex::new(
        rusqlite::Connection::open_with_flags(
            std::env::var("GATE_AUDIT_DB")?,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?,
    ));
    let mut engine: Engine = pack::read(&db, "meta", &"battle")?;
    let rt = &mut engine.runtime;
    rt.storage(&pack::Storage::Read(&db))?;
    let mut master = json!({});
    for k in [
        "mstQuest",
        "mstQuestPhase",
        "mstSpot",
        "mstQuestGroup",
        "mstQuestRelease",
    ] {
        master[k] = pack::read(&db, "table", &k)?;
    }
    let stages: Vec<Value> = pack::read(&db, "table", &"mstStage")?;
    let mut counts = BTreeMap::new();
    let mut selections = BTreeSet::new();
    for s in stages {
        if s["script"]["enemySelect"] == 1 {
            selections.insert((
                s["questId"].as_i64().unwrap(),
                s["questPhase"].as_i64().unwrap(),
            ));
        }
        *counts
            .entry((
                s["questId"].as_i64().unwrap(),
                s["questPhase"].as_i64().unwrap(),
            ))
            .or_insert(0usize) += 1;
    }
    let spots: BTreeMap<_, _> = rows(&master, "mstSpot")?
        .iter()
        .map(|s| (s["id"].as_i64().unwrap(), s["warId"].as_i64().unwrap()))
        .collect();
    let quests: BTreeSet<_> = rows(&master, "mstQuest")?
        .iter()
        .filter(|q| {
            q["type"] == 3
                || matches!(q["id"].as_i64(), Some(91800101 | 91800102))
                || matches!(
                    spots.get(&q["spotId"].as_i64().unwrap()),
                    Some(1001 | 1003 | 1006)
                )
        })
        .map(|q| q["id"].as_i64().unwrap())
        .collect();
    let mut errors = vec![];
    let (mut checked, mut story) = (0, 0);
    for phase in rows(&master, "mstQuestPhase")? {
        let (q, p) = (
            phase["questId"].as_i64().unwrap(),
            phase["phase"].as_i64().unwrap(),
        );
        if !quests.contains(&q) {
            continue;
        }
        let Some(&waves) = counts.get(&(q, p)) else {
            story += 1;
            ensure!(rt.extended(q, p, 0).is_none(), "unexpected battle {q}/{p}");
            continue;
        };
        checked += 1;
        let check = |variant| -> Result<()> {
            let domain = if q == 91800102 {
                "post-russia"
            } else {
                "servant"
            };
            let entry = rt.encounter(domain, q, p, variant)?;
            ensure!(rt.encounter_kind(q, p, variant)? == domain, "domain");
            let model = rt.extended(q, p, variant).context("model")?;
            ensure!(
                model.group()? == domain && model.key()? == (q, p),
                "model binding"
            );
            rt.phase_resource_proof(domain, q, p, variant)?;
            let party = json!({"battleInfo":{"raidInfo":null,"startRaidInfo":null,"superBossInfo":null,"shiftDeck":[],"callDeck":[],"userEquipId":0,"myDeck":{"svts":[{"id":1,"uniqueId":1,"userSvtId":1,"userSvtEquipIds":[],"isFollowerSvt":false}]},"userSvt":[{"id":1}]}});
            let battle = model.populate(&master, entry, &party)?;
            ensure!(
                rows(&battle["battleInfo"], "enemyDeck")?.len() == waves,
                "wave count"
            );
            let drops = model.core.bind(&battle)?;
            drops.roll(17)?;
            if q == 91800101 {
                let again =
                    drops.mission_attempt(&json!({"userQuest":[{"questId":q,"clearNum":1}]}))?;
                ensure!(
                    rows(&again.roll(17)?, "drops")?.is_empty(),
                    "first-clear drops repeated"
                );
                let mut report =
                    json!({"battleResult":1,"winResult":2,"elapsedTurn":1,"reachedWave":1});
                model.validate_result(&master, entry, &battle, &report)?;
                report["winResult"] = json!(3);
                ensure!(
                    model
                        .validate_result(&master, entry, &battle, &report)
                        .is_err(),
                    "unexpected defeat clear"
                );
            }
            model.validate_result(
                &master,
                entry,
                &battle,
                &json!({"battleResult":1,"winResult":1,"elapsedTurn":waves,"reachedWave":waves}),
            )?;
            Ok(())
        };
        for variant in 0..=i64::from(selections.contains(&(q, p))) {
            if let Err(e) = check(variant) {
                errors.push(format!("{q}/{p}/{variant}: {e:#}"));
            }
        }
        if checked % 32 == 0 {
            rt.storage(&pack::Storage::Evict)?;
        }
    }
    eprintln!(
        "permanent audit quests={} battles={checked} story={story} errors={}",
        quests.len(),
        errors.len()
    );
    ensure!(checked > 0 && errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

fn fixed_npc_without_equip(info: &Value) -> bool {
    info["userEquipId"] == 0
        && info["myDeck"]["svts"].as_array().is_some_and(|slots| {
            !slots.is_empty() && slots.iter().all(|slot| slot["isFollowerSvt"] == true)
        })
}

#[test]
fn result_skips_equipment_only_for_unarmed_guest_parties() {
    let mut info = json!({"userEquipId":0,"myDeck":{"svts":[{"isFollowerSvt":true},{"isFollowerSvt":true},{"isFollowerSvt":true}]}});
    assert!(fixed_npc_without_equip(&info));
    info["userEquipId"] = json!(1);
    assert!(!fixed_npc_without_equip(&info));
    info["userEquipId"] = json!(0);
    info["myDeck"]["svts"][1]["isFollowerSvt"] = json!(false);
    assert!(!fixed_npc_without_equip(&info));
    info["myDeck"]["svts"] = json!([]);
    assert!(!fixed_npc_without_equip(&info));
}
