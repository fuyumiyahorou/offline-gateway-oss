//! Optional history metadata is read only from the selected runtime pack.
use super::*;
use lsg_store::history::{Family, PREFIX, navigation};

pub(super) fn validate(data: &Value) -> Result<()> {
    let mut families = Vec::new();
    let mut seen = BTreeSet::new();
    for f in data.as_array().context("history families")? {
        let mut quests = BTreeSet::new();
        for q in rows(f, "quests")? {
            let id = q["id"].as_i64().context("quest")?;
            ensure!(
                (94000000..95000000).contains(&id) && seen.insert(id),
                "duplicate or non-event quest"
            );
            let phases: Vec<i64> = serde_json::from_value(q["phases"].clone())?;
            ensure!(
                phases.first().is_some_and(|v| *v > 0)
                    && phases.windows(2).all(|w| w[0].checked_add(1) == Some(w[1])),
                "invalid phase sequence"
            );
            quests.insert(id);
        }
        families.push(Family {
            id: f["id"].as_i64().context("family")?,
            year: serde_json::from_value(f["year"].clone())?,
            events: serde_json::from_value(f["events"].clone())?,
            quests,
        });
    }
    ensure!(!families.is_empty(), "empty history");
    navigation(&families)?;
    Ok(())
}

pub(super) fn family(master: &Value, q: i64) -> Option<&Value> {
    master.get("_history")?.as_array()?.iter().find(|f| {
        f["quests"]
            .as_array()
            .is_some_and(|list| list.iter().any(|row| row["id"] == q))
    })
}

// The archive's client projection clears NPC-only on retired decks and
// early events. Use the same rule for the menu and submitted player support.
pub(super) fn ordinary_support(master: &Value, q: i64, p: i64, npc_only: bool, flag: i64) -> bool {
    if !npc_only && flag & (1 << 58) == 0 {
        return true;
    }
    family(master, q).is_some_and(|f| {
        let retired = matches!(f["tier"].as_str(), Some("T3" | "T4"));
        (retired
            || (flag & (1 << 58) == 0
                && f["year"]
                    .as_i64()
                    .is_some_and(|y| (2015..=2018).contains(&y))))
            && f["quests"].as_array().is_some_and(|quests| {
                quests.iter().any(|r| {
                    r["id"] == q
                        && r["combat"]
                            .as_array()
                            .is_some_and(|a| a.contains(&json!(p)))
                })
            })
    })
}

pub(super) fn admit(master: &Value, tables: &Value, q: i64, p: i64) -> Result<()> {
    let f = family(master, q).context("unmounted history")?;
    let quest = rows(f, "quests")?
        .iter()
        .find(|r| r["id"] == q)
        .context("history quest")?;
    for required in quest["requires"].as_array().into_iter().flatten() {
        let cleared = rows(tables, "userQuest")?
            .iter()
            .any(|r| r["questId"] == *required && r["clearNum"].as_i64().is_some_and(|v| v > 0));
        ensure!(cleared, "history prerequisite incomplete");
    }
    let mut progress = rows(tables, "userQuest")?
        .iter()
        .filter(|r| r["questId"] == q);
    let valid = match progress.next() {
        None => rows(quest, "phases")?.first() == Some(&json!(p)),
        Some(r) => p > 0 && r["clearNum"] == 0 && r["questPhase"] == p - 1,
    };
    ensure!(
        valid && progress.next().is_none() && rows(quest, "phases")?.contains(&json!(p)),
        "next history phase required"
    );
    Ok(())
}

// Flattened legacy decks omit the final break form on which the scripted
// retreats depend. Keep only the required opponent on that single wave.
// Move the already rolled chests, never reroll or fabricate a result.
pub(super) fn project_defeat_objective(entry: &Value, battle: &mut Value) -> Result<()> {
    let (npc, last, observer) = match (battle["questId"].as_i64(), battle["questPhase"].as_i64()) {
        (Some(94088023), Some(2)) => (94088037, 94088085, 94088223),
        (Some(94088809), Some(3)) => (94088888, 94088890, 94088895),
        _ => return Ok(()),
    };
    let info = &mut battle["battleInfo"];
    if training::list(info, "shiftDeck").next().is_some() {
        return Ok(());
    }
    let stage = &entry["nice"]["stages"][0];
    let Some(first) =
        training::list(stage, "enemies").find(|e| e["npcId"] == npc && e["deck"] == "enemy")
    else {
        return Ok(());
    };
    if first["enemyScript"]["shift"] != json!([last])
        || !training::list(stage, "enemies").any(|e| {
            e["npcId"] == last
                && e["deck"] == "shift"
                && e["svt"]["id"] == first["svt"]["id"]
                && training::list(e, "traits").any(|t| t["id"] == 6001)
        })
        || !training::list(info, "userSvt")
            .any(|a| a["aiId"] == observer && a["enemyScript"]["kill"] == 1)
    {
        return Ok(());
    }
    let deck = &info["enemyDeck"][0];
    let Some(id) = training::list(deck, "svts")
        .find(|s| s["npcId"] == npc && s["enemyScript"].get("shift").is_none())
        .and_then(|s| s["userSvtId"].as_i64())
    else {
        return Ok(());
    };
    if !training::list(info, "userSvt").any(|a| {
        a["id"] == id
            && a["svtId"] == first["svt"]["id"]
            && a["aiId"] == first["ai"]["aiId"]
            && a["enemyScript"].get("shift").is_none()
    }) {
        return Ok(());
    }
    let expected: &[i64] = if npc == 94088037 {
        &[94088036]
    } else {
        &[94088891, 94088893]
    };
    if rows(info, "enemyDeck")?.len() != 1 || !rows(info, "callDeck")?.is_empty() {
        return Ok(());
    }
    let slots = rows_mut(&mut info["enemyDeck"][0], "svts")?;
    if slots.len() != expected.len() + 1
        || slots[0]["userSvtId"] != id
        || !slots[1..]
            .iter()
            .zip(expected)
            .all(|(slot, n)| slot["npcId"] == *n && slot["enemyScript"]["kill"] == 1)
    {
        return Ok(());
    }
    let mut removed = BTreeSet::new();
    let mut drops = Vec::new();
    for slot in slots.drain(1..) {
        removed.insert(slot["userSvtId"].as_i64().context("retreat actor")?);
        drops.extend_from_slice(rows(&slot, "dropInfos")?);
    }
    rows_mut(&mut slots[0], "dropInfos")?.extend(drops);
    rows_mut(info, "userSvt")?.retain(|a| !a["id"].as_i64().is_some_and(|i| removed.contains(&i)));
    Ok(())
}

pub(super) fn token_amount(
    master: &Value,
    quest: i64,
    item: i64,
    amount: i64,
    boosted: bool,
) -> Result<i64> {
    if boosted
        && family(master, quest).is_some_and(|f| {
            f["tokens"]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!(item)))
        })
    {
        return amount
            .checked_mul(15)
            .filter(|v| (1..=i64::from(i32::MAX)).contains(v))
            .context("history token overflow");
    }
    Ok(amount)
}

pub(super) fn activate(f: &Value, counts: &mut BTreeMap<String, i64>) -> Result<()> {
    for event in rows(f, "events")? {
        counts.insert(format!("{PREFIX}{}", event.as_i64().context("event")?), 1);
    }
    Ok(())
}

// The pack enumerates the replay track, including narrative-only quests.
// "finale" on a node contains extra gifts, not a family completion flag.
fn complete(f: &Value, cleared: &BTreeSet<i64>) -> bool {
    f["quests"].as_array().is_some_and(|quests| {
        !quests.is_empty()
            && quests
                .iter()
                .all(|q| q["id"].as_i64().is_some_and(|id| cleared.contains(&id)))
    })
}

fn clears(tables: &Value) -> BTreeSet<i64> {
    tables["userQuest"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["clearNum"].as_i64().is_some_and(|n| n > 0))
        .filter_map(|r| r["questId"].as_i64())
        .collect()
}

pub(super) fn exchange_open(counts: &BTreeMap<String, i64>, event: i64) -> bool {
    counts.get(&format!("{PREFIX}{event}")) == Some(&1)
        || counts.get(&format!("history:shop:{event}")) == Some(&1)
}

pub(super) fn reconcile(families: &Value, tables: &Value, counts: &mut BTreeMap<String, i64>) {
    if !counts
        .range(PREFIX.to_owned()..)
        .take_while(|(key, _)| key.starts_with(PREFIX))
        .any(|(_, v)| *v == 1)
    {
        return;
    }
    let cleared = clears(tables);
    for f in families.as_array().into_iter().flatten() {
        close_complete(f, &cleared, counts);
    }
}

pub(super) fn settle(
    master: &Value,
    quest: i64,
    tables: &Value,
    counts: &mut BTreeMap<String, i64>,
) {
    if let Some(f) = family(master, quest) {
        close_complete(f, &clears(tables), counts);
    }
}

fn close_complete(f: &Value, cleared: &BTreeSet<i64>, counts: &mut BTreeMap<String, i64>) {
    if !complete(f, cleared) || counts.get(&format!("history:reopened:{}", f["id"])) == Some(&1) {
        return;
    }
    for event in f["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
    {
        let key = format!("{PREFIX}{event}");
        if counts.get(&key) == Some(&1) {
            // Existing event exchanges used the same switch as the pickup.
            counts.insert(format!("history:shop:{event}"), 1);
            counts.insert(key, 0);
        }
    }
}

// Before removing legacy clears, preserve the four consumable elemental
// fragments from mstGift. A spent fragment no longer appears in inventory.
fn reset_progress(t: &Value, f: &Value, counts: &mut BTreeMap<String, i64>) -> Result<Value> {
    let quests = rows(f, "quests")?;
    let mut retained = Vec::new();
    for row in rows(t, "userQuest")? {
        if !quests.iter().any(|q| q["id"] == row["questId"]) {
            retained.push(row.clone());
        } else if row["clearNum"].as_i64().is_some_and(|n| n > 0) {
            let fragment = match row["questId"].as_i64() {
                Some(94086401) => 200,
                Some(94094401) => 201,
                Some(94141901) => 202,
                Some(94146201) => 203,
                _ => continue,
            };
            counts.insert(format!("history:unique:2:{fragment}"), 1);
        }
    }
    Ok(Value::Array(retained.into()))
}

pub(super) fn manage(slot: &mut Slot, f: &Value, rev: i64, action: &str) -> Result<()> {
    let mut counts = slot.counters.clone();
    activate(f, &mut counts)?;
    // An explicit reopen on an already cleared save is intentional. A reset
    // starts a new cycle and restores automatic closing for that cycle.
    let reopened = action == "history_activate" && complete(f, &clears(&slot.tables));
    counts.insert(format!("history:reopened:{}", f["id"]), i64::from(reopened));
    let mut changed = Map::new();
    if action == "history_reset" {
        if let Some(ids) = f["refresh"].as_array() {
            let mut stock = rows(&slot.tables, "userShop")?.clone();
            for row in &mut stock {
                if ids.contains(&row["shopId"]) {
                    row["num"] = json!(0);
                    row["resetNum"] = json!(
                        row["resetNum"]
                            .as_i64()
                            .context("shop reset")?
                            .checked_add(1)
                            .context("reset overflow")?
                    );
                }
            }
            changed.insert("userShop".into(), Value::Array(stock.into()));
        }
        changed.insert(
            "userQuest".into(),
            reset_progress(&slot.tables, f, &mut counts)?,
        );
    }
    let cycle = counts
        .entry(format!("history:cycle:{}", f["id"]))
        .or_insert(1);
    if action == "history_reset" {
        *cycle = cycle.checked_add(1).context("history cycle overflow")?;
    }
    let event = json!({"kind":action,"family":f["id"],"cycle":*cycle});
    lsg_store::commit_operation(
        &mut slot.hot,
        rev,
        &changed,
        &BTreeMap::new(),
        &counts,
        &event,
    )?;
    for (key, value) in changed {
        slot.tables[&key] = value;
    }
    slot.counters = counts;
    slot.cache.reset();
    lsg_store::flush_audit(&mut slot.hot, &mut slot.cold)?;
    Ok(())
}

// These quest grants are global to the account. The proposal counters are
// committed atomically with inventory and never cleared by a family reset.
pub(super) fn guard(
    t: &Value,
    counts: &mut BTreeMap<String, i64>,
    gifts: &mut Vec<Value>,
) -> Result<()> {
    let mut allowed = Vec::new();
    for gift in gifts.drain(..) {
        let kind = gift["type"].as_i64().context("history grant kind")?;
        let id = gift["objectId"].as_i64().context("history grant object")?;
        let owned = match (kind, id) {
            (2, 200..=203) => rows(t, "userItem")?
                .iter()
                .any(|r| r["itemId"] == id && r["num"].as_i64().is_some_and(|v| v > 0)),
            // NP copies can already be in inventory when the player
            // recruits the servant. Only a previous recruitment consumes it.
            (6 | 7, _) => false,
            (11, _) => rows(t, "userCommandCode")?
                .iter()
                .any(|r| r["commandCodeId"] == id),
            (9 | 10, _) => rows(t, "userSvtCollection")?.iter().any(|r| {
                r["svtId"] == id / 100
                    && r["costumeIds"].as_array().is_some_and(|ids| {
                        ids.contains(&json!(id % 100))
                            || kind == 9 && ids.contains(&json!(-(id % 100)))
                    })
            }),
            _ => {
                allowed.push(gift);
                continue;
            }
        };
        ensure!(id > 0 && gift["num"] == 1, "invalid unique gift");
        let kind = if kind == 6 { 7 } else { kind };
        let prior = counts.insert(format!("history:unique:{kind}:{id}"), 1);
        if !owned && prior.is_none() {
            let mut gift = gift;
            if kind == 7 {
                gift["type"] = json!(1);
            }
            allowed.push(gift);
        }
    }
    *gifts = allowed;
    Ok(())
}

#[test]
fn reset_spent_fragment_preserves_other_progress() -> Result<()> {
    let t = json!({"userQuest":[{"questId":94094401,"clearNum":1},{"questId":94086401,"clearNum":1}],"userItem":[{"itemId":201,"num":0}]});
    let mut counts = BTreeMap::new();
    let f = json!({"quests":[{"id":94094401}]});
    let left = reset_progress(&t, &f, &mut counts)?;
    assert_eq!(left, json!([t["userQuest"][1]]));
    let mut gifts = [53, 7999, 201]
        .map(|id| json!({"type":2,"objectId":id,"num":1}))
        .to_vec();
    guard(&t, &mut counts, &mut gifts)?;
    assert_eq!(
        gifts.iter().map(|g| &g["objectId"]).collect::<Vec<_>>(),
        [&json!(53), &json!(7999)]
    );
    Ok(())
}

#[test]
fn global_grants_survive_reset_and_other_families() -> Result<()> {
    let t = json!({"userItem":[{"itemId":201,"num":1}],"userCommandCode":[{"commandCodeId":8}],"userSvtCollection":[{"svtId":42,"costumeIds":[-1]}]});
    let mut counters = BTreeMap::from([("global_pickup_pity".to_owned(), 109)]);
    let grants = || {
        vec![
            json!({"type":2,"objectId":7004,"num":1}),
            json!({"type":2,"objectId":200,"num":1}),
            json!({"type":2,"objectId":201,"num":1}),
            json!({"type":9,"objectId":4201,"num":1}),
            json!({"type":11,"objectId":8,"num":1}),
        ]
    };
    for (event, n) in [(80436, 2), (80436, 1), (80468, 1)] {
        activate(&json!({"events":[event]}), &mut counters)?;
        let mut gifts = grants();
        guard(&t, &mut counters, &mut gifts)?;
        assert_eq!(gifts, grants()[..n]);
        assert_eq!(counters["global_pickup_pity"], 109);
    }
    Ok(())
}

#[test]
fn historical_currency_is_family_and_profile_scoped() -> Result<()> {
    let master = json!({"_history":[{"tokens":[10],"quests":[{"id":1,"phases":[1]},{"id":2,"phases":[1,2],"requires":[1]}]}]});
    assert_eq!(token_amount(&master, 1, 10, 10, true)?, 150);
    assert_eq!(token_amount(&master, 1, 10, 10, false)?, 10);
    assert_eq!(token_amount(&master, 1, 11, 10, true)?, 10);
    assert_eq!(token_amount(&master, 3, 10, 10, true)?, 10);
    assert!(token_amount(&master, 1, 10, i64::MAX, true).is_err());
    let mut t = json!({"userQuest":[]});
    admit(&master, &t, 1, 1)?;
    assert!(admit(&master, &t, 2, 1).is_err());
    t["userQuest"] = json!([{"questId":1,"clearNum":1}]);
    admit(&master, &t, 2, 1)?;
    assert!(admit(&master, &t, 2, 2).is_err());
    Ok(())
}

#[test]
fn historical_branch_keeps_its_original_start_phase() -> Result<()> {
    let master = json!({"_history":[{"quests":[{"id":4,"phases":[2,3]}]}]});
    let mut t = json!({"userQuest":[]});
    assert!(admit(&master, &t, 4, 1).is_err());
    admit(&master, &t, 4, 2)?;
    assert!(admit(&master, &t, 4, 3).is_err());
    t["userQuest"] = json!([{"questId":4,"questPhase":2,"clearNum":0}]);
    admit(&master, &t, 4, 3)
}

pub(super) fn guard_clear(
    t: &Value,
    counts: &mut BTreeMap<String, i64>,
    gifts: &mut Vec<Value>,
    (quest, phase): (i64, i64),
) -> Result<()> {
    // Separate authored copies remain available. Replaying the same stage
    // cannot mint more cards, event materials or crystallized lore.
    let mut index = 0;
    gifts.retain(|gift| {
        index += 1;
        let object = gift["objectId"].as_i64().unwrap_or_default();
        let limited = matches!(quest, 94020000..=94020301 | 94044900..=94045250 | 94057100..=94057800 | 94085000..=94085500) || gift["type"] == 1
            || gift["type"] == 2 && (matches!(object, 6999 | 7999) || object >= 94000000);
        !limited
            || counts
                .insert(
                    format!("history:unique:clear:{quest}:{phase}:{index}:{object}"),
                    1,
                )
                .is_none()
    });
    guard(t, counts, gifts)
}

#[test]
fn recruitment_and_authored_copies_are_independent() -> Result<()> {
    let t = json!({"userPresentBox":[{"giftType":1,"objectId":602300,"num":4}]});
    let mut counts = BTreeMap::new();
    let rewards = || {
        vec![
            json!({"type":6,"objectId":602300,"num":1}),
            json!({"type":2,"objectId":6999,"num":1}),
            json!({"type":1,"objectId":9401110,"num":1}),
        ]
    };
    for (phase, expected) in [(1, 3), (1, 0), (2, 2)] {
        let mut gifts = rewards();
        guard_clear(&t, &mut counts, &mut gifts, (94002001, phase))?;
        assert_eq!(gifts.len(), expected);
    }
    Ok(())
}

pub(super) fn can_display(domain: &str, gift: &Value) -> bool {
    domain != "history" || gift["type"] != 9
}

#[cfg(test)]
mod pool_tests {
    use super::*;

    fn families() -> Value {
        json!([{"id":1,"events":[10,11],"quests":[{"id":94000001},{"id":94000002}]},
               {"id":2,"events":[12],"quests":[{"id":94000003}]}])
    }

    fn pools(counts: &BTreeMap<String, i64>) -> Result<Vec<i64>> {
        let catalog: summon_rules::Catalog = serde_json::from_value(json!({
            "format":"","master_sha256":"","definition_sha256":"","chapter_policy_sha256":"",
            "b_entries":[],"chapter_pools":{},"event_pools":{"10":[1],"11":[2],"12":[3]},
            "pools": (1..4).map(|id|json!({"gacha_id":id,"variant_key":"","pickup_target_svt_id":id,"category_weights":{},"cards":[]})).collect::<Vec<_>>()
        }))?;
        let mut active = vec![];
        catalog.mount_history(counts, &mut active)?;
        Ok(active)
    }

    #[test]
    fn completion_closes_only_that_family_and_preserves_exchange() -> Result<()> {
        let fs = families();
        let mut c = BTreeMap::new();
        activate(&fs[0], &mut c)?;
        assert_eq!(pools(&c)?, [1, 2]);
        let mut t = json!({"userQuest":[{"questId":94000001,"clearNum":1},{"questId":94000002,"clearNum":0,"questPhase":1}]});
        reconcile(&fs, &t, &mut c);
        assert_eq!(pools(&c)?, [1, 2]);
        activate(&fs[1], &mut c)?;
        assert_eq!(pools(&c)?, [1, 2, 3]);
        t["userQuest"][1]["clearNum"] = json!(1);
        let master = json!({"_history":fs});
        let mut stale = t.clone();
        rows_mut(&mut stale, "userQuest")?.push(json!({"questId":94000003,"clearNum":1}));
        settle(&master, 94000002, &stale, &mut c);
        assert_eq!(pools(&c)?, [3]);
        assert!(exchange_open(&c, 10) && exchange_open(&c, 11));
        let snapshot = c.clone();
        reconcile(&fs, &t, &mut c);
        assert_eq!(snapshot, c);
        Ok(())
    }

    #[test]
    fn persisted_legacy_clear_reopens_and_resets_independently() -> Result<()> {
        let root = tempfile::tempdir()?;
        let config = super::super::tests::fixture(root.path())?;
        let fs = families();
        let f = &fs[0];
        let load =
            || -> Result<Slot> { Gateway::load_slots(&config)?.pop().context("fixture slot") };
        let mut slot = load()?;
        let changes = json!({"userQuest":[{"questId":94000001,"clearNum":1},{"questId":94000002,"clearNum":1},{"questId":94000003,"clearNum":0}]});
        let mut counts = slot.counters.clone();
        activate(f, &mut counts)?;
        let rev = revision(&slot.hot)?;
        lsg_store::commit_operation(
            &mut slot.hot,
            rev,
            changes.as_object().unwrap(),
            &BTreeMap::new(),
            &counts,
            &json!({"kind":"test"}),
        )?;
        drop(slot);
        let mut slot = load()?;
        assert_eq!(pools(&slot.counters)?, [1, 2]);
        reconcile(&fs, &slot.tables, &mut slot.counters);
        assert!(pools(&slot.counters)?.is_empty());
        let rev = revision(&slot.hot)?;
        lsg_store::commit_operation(
            &mut slot.hot,
            rev,
            &Map::new(),
            &BTreeMap::new(),
            &slot.counters,
            &json!({"kind":"login"}),
        )?;
        drop(slot);
        let mut slot = load()?;
        assert!(pools(&slot.counters)?.is_empty());
        let rev = revision(&slot.hot)?;
        manage(&mut slot, f, rev, "history_activate")?;
        reconcile(&fs, &slot.tables, &mut slot.counters);
        assert_eq!(pools(&slot.counters)?, [1, 2]);
        let rev = revision(&slot.hot)?;
        manage(&mut slot, f, rev, "history_reset")?;
        assert_eq!(slot.tables["userQuest"], json!([changes["userQuest"][2]]));
        assert_eq!(pools(&slot.counters)?, [1, 2]);
        reconcile(&fs, &changes, &mut slot.counters);
        assert!(pools(&slot.counters)?.is_empty());
        Ok(())
    }
}
