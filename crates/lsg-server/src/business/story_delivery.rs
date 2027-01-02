//! First-progress gift preparation and shared present-box delivery proposal.
use super::*;
// These first-clear rewards use the same wallet and item tables as battle drops.
// Limit the extra paths to unmodified source rows for the current phase.
fn extra_reward(master: &Value, q: i64, p: i64, gift: &Value) -> Result<bool> {
    let id = n(gift, "objectId")?;
    let source = n(gift, "id")?;
    let allowed = if q == 4000100 && p == 1 {
        gift["type"] == 2 && id == 49 && source == 461 && gift["num"] == 3
    } else if let Some(family) = historical::family(master, q) {
        match n(gift, "type")? {
            15 => family["id"] == 80432 && gift["num"] == 1 && id > 0,
            2 => {
                let item = rows(master, "mstItem")?
                    .iter()
                    .find(|r| r["id"] == id)
                    .context("history item")?;
                item["eventId"] == 0
                    && item["eventGroupId"] == 0
                    && item["isPresent"] == false
                    && match (id, n(item, "type")?) {
                        (3, 5)
                        | (4, 13)
                        | (18, 22)
                        | (48, 33)
                        | (100 | 101, 3)
                        | (102, 4)
                        | (2000, 25) => !truth(&item["script"]),
                        (200..=203, 15) => item["script"] == json!({"effectId":1}),
                        (1001, 11) => item["script"] == json!({"effectId":1,"itemGetEffectId":4}),
                        (94158004, 14) => family["id"] == 80612 && !truth(&item["script"]),
                        (94000000..=94999999, 30) => {
                            item["imageId"] == 94065901 && item["value"] == 0
                        }
                        (94000000..=94999999, 15 | 19 | 26 | 28 | 40) => true,
                        _ => false,
                    }
            }
            _ => false,
        }
    } else {
        false
    };
    if !allowed {
        return Ok(false);
    }
    let phases = rows(master, "mstQuestPhase")?
        .iter()
        .filter(|r| r["questId"] == q);
    let phase = phases
        .clone()
        .find(|r| r["phase"] == p)
        .context("reward phase")?;
    let last = phases.filter_map(|r| r["phase"].as_i64()).max();
    let finale = last == Some(p)
        && historical::family(master, q)
            .and_then(|f| f["quests"].as_array())
            .and_then(|nodes| nodes.iter().find(|node| node["id"] == q))
            .and_then(|node| node["finale"].as_array())
            .is_some_and(|v| v.contains(gift));
    ensure!(
        source > 0
            && (finale
                || phase["giftId"] == source
                || last == Some(p)
                    && rows(master, "mstQuest")?
                        .iter()
                        .any(|r| r["id"] == q && r["giftId"] == source))
            && n(gift, "num")? > 0
            && ["args", "isAdd", "eventGroupId", "fromType"]
                .iter()
                .all(|k| !truth(&gift[*k]))
            && pack::group(master, "mstGift", source)?.contains(gift),
        "unbound first-clear reward"
    );
    Ok(true)
}
pub struct Request<'a> {
    pub scope: i64,
    pub key: (i64, i64),
    pub at: i64,
    pub gifts: &'a [Value],
    pub chapter: bool,
    pub domain: &'a str,
    pub boosted: bool,
    pub chapter_policy: Option<&'a Value>,
}
type Proposal = (Value, BTreeMap<String, i64>, Vec<Value>, Value);
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("story delivery integer {k}"))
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
pub fn issue(
    master: &Value,
    tables: &Value,
    counters: &BTreeMap<String, i64>,
    request: Request<'_>,
) -> Result<Proposal> {
    issue_staged(master, tables.clone(), counters, request)
}

/// Use the caller's unpublished account proposal through every gift transform.
pub(super) fn issue_staged(
    master: &Value,
    mut after: Value,
    counters: &BTreeMap<String, i64>,
    request: Request<'_>,
) -> Result<Proposal> {
    let Request {
        scope,
        key: (q, p),
        at,
        gifts,
        chapter,
        domain,
        boosted,
        chapter_policy,
    } = request;
    let welfare = domain == "welfare";
    let trial = domain == "trial";
    let interlude = domain == "interlude";
    let servant = domain == "servant";
    ensure!(
        ["main", "interlude", "servant", "grand", "welfare", "trial"].contains(&domain),
        "known story delivery domain"
    );
    let war = quest_war::war(master, q)?;
    if trial {
        let source = pack::group(master, "mstGift", 15000)?;
        let mut expected = source
            .first()
            .cloned()
            .context("New Year trial source gift")?;
        ensure!(source.len() == 1, "unique New Year trial source gift");
        if boosted {
            story_item_rewards::ClearRule::from(false).scale(&mut expected)?;
        }
        ensure!(
            q == quest_catalog::NEW_YEAR_TRIAL
                && p == 1
                && war == Some(9999)
                && gifts.len() == 1
                && expected["id"] == 15000
                && expected["type"] == 2
                && expected["objectId"] == 4001
                && expected["num"] == if boosted { 5 } else { 1 }
                && gifts[0] == expected,
            "exact New Year trial ticket required"
        );
    }
    if welfare {
        ensure!(
            q == quest_catalog::EMBER
                && p == 1
                && !chapter
                && gifts.len() == 1
                && [
                    ("type", 1),
                    ("objectId", 9770500),
                    ("num", 27),
                    ("lv", 1),
                    ("limitCount", 0)
                ]
                .iter()
                .all(|(k, v)| gifts[0][*k] == *v),
            "exact welfare overflow batch required"
        );
    }
    let ordinary = war.is_some_and(|w| {
        (100..=108).contains(&w)
            || (201..=204).contains(&w)
            || w == 300
            || (301..=311).contains(&w)
            || (400..=407).contains(&w)
            || [500, 501, 503, 9128, 9135].contains(&w)
    });
    let permanent = interlude
        && war.is_some_and(|w| [8348, 8354, 9088, 9098, 9135, 9136, 9145, 9189].contains(&w));
    let servant_scope = servant && war.is_some_and(|w| [1001, 1003, 1006].contains(&w));
    let grand = domain == "grand"
        && war.is_some_and(|w| {
            master["mstWar"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| r["id"] == w && r["parentWarId"] == 8395)
                && master["mstBlankEarthSpot"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| r["warId"] == w)
        });
    ensure!(
        (ordinary
            || permanent
            || servant_scope
            || grand
            || welfare
            || trial
            || historical::family(master, q).is_some())
            && !(850..=856).contains(&(q % 1000000)),
        "outside versioned story delivery"
    );
    let mut counts = counters.clone();
    let mut gifts = gifts.to_vec();
    let mut servant_markers = None;
    if servant {
        let mut remaining = Vec::new();
        let mut markers = Vec::new();
        for gift in &gifts {
            if gift["type"] != 8 {
                remaining.push(gift.clone());
                continue;
            }
            ensure!(
                pack::group(master, "mstGift", gift["id"].as_i64().context("gift id")?)?
                    .contains(gift)
                    && matches!(gift["objectId"].as_i64(), Some(8 | 9))
                    && gift["num"] == 0
                    && gift["lv"] == 0
                    && gift["limitCount"] == 0
                    && ["args", "isAdd", "eventGroupId", "fromType"]
                        .iter()
                        .all(|k| !truth(&gift[*k])),
                "exact native strengthening icon required"
            );
            let last = rows(master, "mstQuestPhase")?
                .iter()
                .filter(|r| r["questId"] == q)
                .filter_map(|r| r["phase"].as_i64())
                .max()
                .context("servant final phase")?;
            ensure!(p == last, "native strengthening icon requires final phase");
            let table = if gift["objectId"] == 8 {
                "mstSvtTreasureDevice"
            } else {
                "mstSvtSkill"
            };
            let bindings: Vec<_> = rows(master, table)?
                .iter()
                .filter(|r| {
                    r["condQuestId"] == q && r["condQuestPhase"].as_i64().is_some_and(|v| v <= p)
                })
                .collect();
            ensure!(
                !bindings.is_empty(),
                "native strengthening icon has no ability binding"
            );
            markers.push(
                json!({"source":gift,"table":table,"bindings":bindings,"inventory_granted":false}),
            );
        }
        gifts = remaining;
        servant_markers = Some(
            json!({"version":"offline-servant-quest-native-reward-icons-v1","markers":markers,"zero_quantity_inventory_created":false}),
        );
    }
    let mut interlude_detail = None;
    if interlude {
        let (a, c, g, d) =
            interlude_gifts::prepare(master, &after, &counts, &gifts, at, boosted, q)?;
        after = a;
        counts = c;
        gifts = g;
        interlude_detail = Some(d);
    }
    let (a, c, g, special) = story_special_gifts::apply(master, after, counts, (q, p), &gifts, at)?;
    after = a;
    counts = c;
    gifts = g;
    let mut direct = Vec::new();
    let mut boxed = Vec::new();
    let mut extra = Vec::new();
    for gift in gifts {
        if extra_reward(master, q, p, &gift)? {
            let id = n(&gift, "objectId")?;
            if gift["type"] == 15 {
                // Photo collection markers do not recruit servants.
                counts.insert(format!("history:photo:80432:{id}"), 1);
            } else {
                let mut amount = n(&gift, "num")?;
                if id == 49 {
                    let owned = rows(&after, "userItem")?
                        .iter()
                        .find(|r| r["itemId"] == id)
                        .map(|r| n(r, "num"))
                        .transpose()?
                        .unwrap_or(0);
                    ensure!((0..=9).contains(&owned), "pod balance");
                    let overflow = (owned + amount - 9).max(0);
                    if overflow > 0 {
                        let mut remainder = gift.clone();
                        remainder["num"] = json!(overflow);
                        boxed.push(remainder);
                        amount -= overflow;
                    }
                }
                if amount > 0 {
                    present::item_credit(master, &mut after, id, amount, at)?;
                }
                if id == 3 {
                    account::wallet_projection(&mut after)?;
                }
            }
            extra.push(gift);
        } else if gift["type"] == 1
            || (interlude || historical::family(master, q).is_some()) && gift["type"] == 11
            || gift["type"] == 2 && gift["objectId"] == 7999
        {
            boxed.push(gift);
        } else {
            direct.push(gift);
        }
    }
    let mut policy = None;
    if !welfare {
        let war = war.context("story delivery war")?;
        let source = rows(master, "mstWar")?
            .iter()
            .find(|r| r["id"] == war)
            .context("story delivery chapter source")?;
        let last = rows(master, "mstQuestPhase")?
            .iter()
            .filter(|r| r["questId"] == q)
            .filter_map(|r| r["phase"].as_i64())
            .max()
            .context("story delivery final phase")?;
        if chapter && source["lastQuestId"] == q && p == last && (100..=106).contains(&war) {
            let declared =
                chapter_policy.context("source-pinned chapter servant policy required")?;
            ensure!(
                declared["war_id"] == war && declared["quest_id"] == q && declared["phase"] == p,
                "chapter reward policy coordinates differ"
            );
            let sid = n(declared, "servant_id")?;
            boxed.push(json!({"type":1,"objectId":sid,"num":1,"lv":1,"limitCount":0}));
            policy = Some(declared);
        }
    }
    let constants: BTreeMap<_, _> = rows(master, "mstConstant")?
        .iter()
        .filter_map(|r| Some((r["name"].as_str()?, r["value"].as_i64()?)))
        .collect();
    let capacity = *constants
        .get("MAX_PRESENT_BOX_NUM")
        .context("story present capacity")?;
    let validity = *constants
        .get("PRESENT_VALID_TIME")
        .context("story present validity")?;
    let used: BTreeSet<_> = rows(&after, "userPresentBox")?
        .iter()
        .map(|r| n(r, "presentId"))
        .collect::<Result<_>>()?;
    ensure!(
        (used.len() + boxed.len()) as i64 <= capacity,
        "story present box full"
    );
    if !boxed.is_empty() {
        let mark = counts
            .get("alloc:present")
            .copied()
            .unwrap_or(801000000999999);
        ensure!(
            (801000000999999..801000002000000).contains(&mark) && used.iter().all(|id| *id > 0),
            "invalid present allocator watermark or reserved identity"
        );
    }
    let last_box = boxed.len().checked_sub(1);
    let mut grants = Vec::new();
    for (index, gift) in boxed.into_iter().enumerate() {
        let id = gacha::allocate(&after, &mut counts, true)?;
        let row = json!({"presentId":id,"receiveUserId":scope,"objectId":gift["objectId"],"num":gift["num"],"giftType":gift["type"],"lv":gift["lv"],"limitCount":gift["limitCount"],"isAuto":false,"fromType":0,"fromId":0,"flag":0,"message":crate::byo::label("Story reward"),"messageId":0,"messageRefType":0,"createdAt":at,"updatedAt":at});
        rows_mut(&mut after, "userPresentBox")?.push(row.clone());
        grants.push(json!({"gift":gift,"row":row,"usable_until":at.checked_add(validity).context("story present expiry overflow")?,"chapter_policy":if Some(index)==last_box{policy}else{None}}));
    }
    let mut detail = json!({"version":"offline-pre-russia-story-delivery-v1","quest_id":q,"phase":p,"grants":grants});
    if welfare {
        detail["welfare_quest"] = json!(true);
    }
    if !extra.is_empty() {
        detail["extra_rewards"] = json!(extra);
    }
    if let Some(markers) = servant_markers {
        detail["servant_quest_markers"] = markers;
    }
    if !special["costume_rights"].is_null() {
        detail["costume_rights"] = special["costume_rights"].clone();
    }
    if !special["progress_gifts"].is_null() {
        detail["progress_gifts"] = special["progress_gifts"].clone();
    }
    if let Some(interlude) = interlude_detail {
        detail["main_interlude"] = interlude;
    }
    Ok((after, counts, direct, detail))
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("story delivery header")??)?;
    let mut cases = 0;
    let mut rejected = 0;
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        let slot = n(&case, "slot")? as usize;
        let mut tables = header["slots"][slot].clone();
        for (k, v) in case["overrides"]
            .as_object()
            .context("story delivery fixture overrides")?
        {
            tables[k] = v.clone();
        }
        let counters = serde_json::from_value(case["counters"].clone())?;
        let policy = case.get("chapter_policy").filter(|v| !v.is_null());
        let result = issue(
            &header["master"],
            &tables,
            &counters,
            Request {
                scope: n(&tables["userGame"][0], "userId")?,
                key: (n(&case, "quest")?, n(&case, "phase")?),
                at: n(&case, "at")?,
                gifts: rows(&case, "gifts")?,
                chapter: case["chapter"] == true,
                domain: case["domain"].as_str().context("story delivery domain")?,
                boosted: case["boosted"] == true,
                chapter_policy: policy,
            },
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected story delivery rejection {cases}");
            rejected += 1;
        } else {
            let (after, counts, direct, detail) = result?;
            let changed: Map<_, _> = after
                .as_object()
                .context("story delivery proposal")?
                .iter()
                .filter(|(k, v)| tables.get(*k) != Some(*v))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let actual =
                json!({"changed":changed,"counters":counts,"direct":direct,"detail":detail});
            ensure!(
                actual == case["expected"],
                "story delivery mismatch case {cases}: {}",
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        cases += 1;
    }
    ensure!(
        cases > 0 && rejected > 0,
        "story delivery positive and negative vectors required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"rejected":rejected,"direct_inventory_credit_verified":false,"quest_lifecycle_verified":false}),
    )
}

#[test]
fn first_clear_source_is_phase_and_family_bound() -> Result<()> {
    let gift = json!({"id":99,"objectId":48,"type":2,"num":200});
    let mut master = json!({"_history":[{"id":80432,"quests":[{"id":5,"finale":[gift]}]}],
        "mstQuest":[{"id":5,"giftId":0}],
        "mstQuestPhase":[{"questId":5,"phase":1,"giftId":0},{"questId":5,"phase":2,"giftId":0}],
        "mstItem":[{"id":48,"type":33,"eventId":0,"eventGroupId":0,"isPresent":false,"script":{}}],
        "mstGift":[gift]});
    assert!(extra_reward(&master, 5, 2, &gift)?);
    assert!(extra_reward(&master, 5, 1, &gift).is_err());
    let mut forged = gift.clone();
    forged["num"] = json!(201);
    assert!(extra_reward(&master, 5, 2, &forged).is_err());
    master["mstGift"][0] = json!({"id":99,"type":15,"objectId":100,"num":1});
    master["mstQuestPhase"][0]["giftId"] = json!(99);
    assert!(extra_reward(&master, 5, 1, &master["mstGift"][0])?);
    master["_history"][0]["id"] = json!(11);
    assert!(!extra_reward(&master, 5, 1, &master["mstGift"][0])?);
    Ok(())
}
