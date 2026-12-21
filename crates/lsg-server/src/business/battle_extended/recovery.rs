//! Recover a missing compiled encounter only when both source views agree.
use super::*;
const MOMENTS: &str = "offline-c3-count-moment-estimate-v1";

fn observation(r: &Value) -> Result<Value> {
    let runs = n(r, "runs")?;
    let count = n(r, "dropCount")?;
    ensure!(
        (2..=1000000).contains(&runs) && (1..=64 * runs).contains(&count),
        "bounded item sample"
    );
    let variance = r["dropVariance"].as_f64().context("item sample variance")?;
    let mean = r["dropExpected"].as_f64().context("item sample mean")?;
    ensure!(
        variance >= 0.0 && (mean * runs as f64 - count as f64).abs() < 1e-6,
        "item sample mean differs"
    );
    // Sample variance uses n-1. Recover the integer sum of squared counts.
    let raw = variance * (runs - 1) as f64 + (count * count) as f64 / runs as f64;
    let squares = raw.round() as i64;
    ensure!(
        (raw - squares as f64).abs() < 1e-5
            && (count..=64 * count).contains(&squares)
            && (squares - count) % 2 == 0,
        "invalid item moments"
    );
    if variance == 0.0 {
        ensure!(count % runs == 0, "non-integral constant");
        return Ok(json!({"mode":"empirical-constant-count","copies":count/runs}));
    }
    // Match both observed moments with integer weights on 0, k and k+1.
    let k = squares / count;
    let total = runs * k * (k + 1);
    let low = ((k + 1) * count - squares) * (k + 1);
    let high = (squares - k * count) * k;
    ensure!(low + high <= total, "inconsistent sample weights");
    let mut support = vec![];
    let mut weights = vec![];
    for (copies, weight) in [(0, total - low - high), (k, low), (k + 1, high)] {
        if weight > 0 {
            support.push(copies);
            weights.push(weight);
        }
    }
    Ok(
        json!({"mode":"offline-moment-matched-count","offline_rule":MOMENTS,"support":support,"weights":weights,"denominator":total}),
    )
}

type Counts = BTreeMap<(i64, i64, i64), i64>;
fn tally(counts: &mut Counts, r: &Value) -> Result<()> {
    let key = (n(r, "objectId")?, n(r, "num")?, n(r, "runs")?);
    ensure!(
        r["type"] == "item" && key.0 > 0 && key.1 > 0,
        "source item required"
    );
    let amount = counts.entry(key).or_default();
    *amount = amount
        .checked_add(n(r, "dropCount")?)
        .context("item count overflow")?;
    Ok(())
}
fn rewards(e: &Value, late: bool) -> Result<(Vec<Value>, Vec<Value>)> {
    let d = &e["definition"];
    let nice = &e["nice"];
    let mut total = Counts::new();
    for r in rows(nice, "drops")? {
        tally(&mut total, r)?;
    }
    ensure!(
        total.len() == rows(nice, "drops")?.len() && total.len() == if late { 2 } else { 9 },
        "incomplete source item list"
    );
    if !late {
        ensure!(
            rows(nice, "stages")?.len() == 1
                && rows(&nice["stages"][0], "enemies")?.len() == 1
                && nice["drops"] == nice["stages"][0]["enemies"][0]["drops"],
            "personal sample mismatch"
        );
    }
    let mut stages = rows(nice, "stages")?.iter();
    let enemies = rows(stages.next().context("missing stage")?, "enemies")?;
    ensure!(stages.next().is_none(), "expected one stage");
    let mut observed = Counts::new();
    let mut pools = vec![];
    let mut bindings = vec![];
    let mut consumed = BTreeSet::new();
    for (deck, role) in [
        ("enemyDeck", "enemy"),
        ("shiftDeck", "shift"),
        ("callDeck", "call"),
    ] {
        let groups = if late {
            rows(&d["components"], deck)?
        } else if deck == "enemyDeck" {
            rows(d, "decks")?
        } else {
            continue;
        };
        for (i, group) in groups.iter().enumerate() {
            for (j, slot) in rows(group, "svts")?.iter().enumerate() {
                let npc = n(slot, "npcId")?;
                let id = n(slot, "id")?;
                // A transformation can also have an empty change row for the same slot.
                // Its reward belongs exclusively to the matching native deck role.
                let mut source = enemies
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r["npcId"] == npc && r["deckId"] == id && r["deck"] == role);
                let selected = source
                    .next()
                    .or_else(|| {
                        enemies.iter().enumerate().find(|(_, r)| {
                            r["npcId"] == npc
                                && r["deckId"] == id
                                && r["deck"] == "change"
                                && role == "shift"
                                && r["drops"] == json!([])
                        })
                    })
                    .context("unbound source role")?;
                ensure!(
                    source.next().is_none() && consumed.insert(selected.0),
                    "ambiguous source role"
                );
                let mut outcomes = vec![];
                for r in rows(selected.1, "drops")? {
                    tally(&mut observed, r)?;
                    outcomes.push(json!({"type":"item","object_id":r["objectId"],"quantity":r["num"],"observation":observation(r)?}));
                }
                let loc = json!([deck, i, j]);
                pools.push(
                    json!({"wave":1,"role":role,"npc_id":npc,"locator":loc,"outcomes":outcomes}),
                );
                bindings.push(json!({"locator":loc,"npc_id":npc,"deck_id":id}));
            }
        }
    }
    ensure!(
        total == observed
            && enemies
                .iter()
                .enumerate()
                .all(|(i, r)| consumed.contains(&i) || r["drops"] == json!([])),
        "phase and role totals differ"
    );
    Ok((pools, bindings))
}
pub(super) fn compile(e: &Value, q: i64, p: i64) -> Result<Model> {
    let late = (q, p) == (4000420, 6);
    ensure!(
        late || ((1000830..=1000836).contains(&q) && p == 1),
        "unsupported local encounter"
    );
    let (group, war, kind, category, scale) = if late {
        ("post-russia", 404, 1, "main", 2000)
    } else {
        ("pre-russia", 108, 5, "event", 100)
    };
    let d = &e["definition"];
    let nice = &e["nice"];
    let quest = &e["quest"];
    let phase = &e["phase"];
    ensure!(
        e["kind"] == group
            && e["key"] == json!([q, p])
            && quest["id"] == q
            && quest["type"] == kind
            && quest["afterClear"] == 1
            && phase["questId"] == q
            && phase["phase"] == p
            && nice["id"] == q
            && nice["phase"] == p
            && nice["warId"] == war
            && nice["type"] == category
            && d["quest_id"] == q
            && d["phase"] == p
            && d["enemy_hash"] == nice["enemyHash"]
            && d["enemy_hash"].is_string(),
        "local encounter scope mismatch"
    );
    let pin = e["source_master_sha256"].as_str().context("source pin")?;
    let definition = hash(d)?;
    let level = nice["recommendLv"]
        .as_str()
        .context("source level")?
        .parse::<i64>()?;
    let cost = n(d, "base_cost")?;
    ensure!(
        (1..=999).contains(&level)
            && cost > 0
            && nice["consume"] == cost
            && quest["consumeType"] == 1
            && rows(nice, "flags")?.contains(&json!("actConsumeBattleWin")),
        "local cost or level"
    );
    let (pools, bindings) = rewards(e, late)?;
    let mut policy = json!({"version":battle_role_drops::VERSION,"master_sha256":pin,"definition_sha256":definition,"enemy_hash":d["enemy_hash"],"quest_id":q,"phase":p,"offline_count_moment_rule":MOMENTS,"pools":pools});
    policy["sha256"] = json!(hash(&policy)?);
    let mut defs = vec![];
    for row in rows(nice, "restrictions")? {
        let r = &row["restriction"];
        let t = match r["type"].as_str() {
            Some("mySvtOrNpc") => 12,
            Some("mySvtOrSupport") => 16,
            _ => bail!("unknown source restriction"),
        };
        ensure!(r["rangeType"] == "equal", "unknown source range");
        defs.push(json!({"id":r["id"],"type":t,"rangeType":1,"targetVals":r["targetVals"],"targetVals2":r["targetVals2"]}));
    }
    let deck = phase["script"]["useEventDeckNo"].as_i64().unwrap_or(0);
    ensure!(
        if late {
            deck > 0 && defs.len() == 2
        } else {
            deck == 0 && defs.is_empty()
        },
        "unexpected formation source"
    );
    // This pack stores phase-specific flags outside the encounter. Check the
    // phase detail and cost against the live master at each admission.
    let flag = if late {
        36_028_798_113_710_112
    } else {
        n(quest, "flag")?
    };
    let mut ap = json!({"version":"quest-phase-AP-candidate-v2","quest_id":q,"phase":p,"source_sha256":d["source_sha"],"master_flag":quest["flag"],"base_cost":cost,"effective_AP_flag":flag,"consume_at":"victory","consumption":{"type":1,"base_cost":cost,"effective_cost":cost,"source":if late{"mstQuestPhaseDetail"}else{"mstQuest"}}});
    ap["policy_sha256"] = json!(hash(&ap)?);
    let source = json!({"group":group,"key":[q,p],"enemy_select":0,"source_master_sha256":pin,"source_definition_sha256":definition,"mechanism":"offline-source-role-recovery-v1","policy_json":String::from_utf8(lsg_crypto_codec::json_encode(&policy)?)?,"bindings":bindings,"narrative_links":[],"AP_policy":ap,
 "QP_policy":{"original_qp":scale*(level+4),"estimated_not_server_exact":true,"category":category,"recommended_level":level,"offline_rule":"user-ordinary-level-formula","official_server_rule_claimed":false},
 "formation":{"definitions":defs,"source":{"isNpcOnly":phase["isNpcOnly"],"event_deck_flag_0x1000000":flag & (1<<24)!=0}},
 "native_binding":{"quest_id":q,"phase":p,"requested_deck_no":deck,"initial_deck_no":0,"source_sha256":definition}});
    let core = battle_main::Model::extended(&source, e, pin)?;
    Ok(Model { core, source })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reconstruct_counts() -> Result<()> {
        let r = json!({"runs":4,"dropCount":6,"dropExpected":1.5,"dropVariance":5.0/3.0});
        let o = observation(&r)?;
        let pairs = rows(&o, "support")?
            .iter()
            .zip(rows(&o, "weights")?)
            .map(|(x, w)| (x.as_i64().unwrap(), w.as_i64().unwrap()))
            .collect::<Vec<_>>();
        let denom = n(&o, "denominator")?;
        assert_eq!(pairs.iter().map(|(_, w)| w).sum::<i64>(), denom);
        assert_eq!(pairs.iter().map(|(x, w)| x * w).sum::<i64>() * 4, 6 * denom);
        assert_eq!(
            pairs.iter().map(|(x, w)| x * x * w).sum::<i64>() * 4,
            14 * denom
        );
        let mut invalid = r;
        invalid["dropVariance"] = json!(0);
        assert!(observation(&invalid).is_err());
        Ok(())
    }
    #[test]
    fn shift_and_change_share_one_locator() -> Result<()> {
        let item = json!({"type":"item","objectId":1,"num":1,"runs":5,"dropCount":10,"dropExpected":2,"dropVariance":0});
        let mut second = item.clone();
        second["objectId"] = json!(2);
        let mut e = json!({"nice":{"drops":[item,second],"stages":[{"enemies":[{"npcId":7,"deckId":3,"deck":"change","drops":[]},{"npcId":7,"deckId":3,"deck":"shift","drops":[item,second]}]}]},"definition":{"components":{"enemyDeck":[],"callDeck":[],"shiftDeck":[{"svts":[{"id":3,"npcId":7}]}]}}});
        let (pools, bindings) = rewards(&e, true)?;
        assert_eq!(bindings.len(), 1);
        assert_eq!(pools[0]["outcomes"][0]["observation"]["copies"], 2);
        e["nice"]["drops"][0]["dropCount"] = json!(9);
        assert!(rewards(&e, true).is_err());
        e["nice"]["drops"][0]["dropCount"] = json!(10);
        e["nice"]["stages"][0]["enemies"][0]["drops"] = json!([item]);
        assert!(rewards(&e, true).is_err());
        Ok(())
    }
}
