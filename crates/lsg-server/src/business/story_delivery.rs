//! First-progress gift preparation and shared present-box delivery proposal.
use super::*;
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
    let interlude = domain == "interlude";
    let servant = domain == "servant";
    ensure!(
        ["main", "interlude", "servant", "grand", "welfare"].contains(&domain),
        "known story delivery domain"
    );
    let war = quest_war::war(master, q)?;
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
        let (a, c, g, d) = interlude_gifts::prepare(master, &after, &counts, &gifts, at, boosted)?;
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
    for gift in gifts {
        if gift["type"] == 1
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
