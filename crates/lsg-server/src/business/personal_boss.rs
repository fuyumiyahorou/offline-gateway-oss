//! Offline personal gauges. Only existing, owned rows can satisfy release
//! conditions. Victory advances one source group, never a client damage field.
use super::*;

fn owned<'a>(t: &'a Value, definition: &Value) -> Option<&'a Value> {
    let owner = t["userGame"][0]["userId"].as_i64()?;
    let mut matches = t["userEventSuperBoss"]
        .as_array()?
        .iter()
        .filter(|v| v["eventId"] == definition["eventId"] && v["superBossId"] == definition["id"]);
    let r = matches.next()?;
    let damage = r["damage"].as_i64()?;
    let choice = r["value"].as_i64()?;
    (owner > 0
        && r["userId"] == owner
        && matches.next().is_none()
        && (0..=definition["script"]["defeatTotalDamage"].as_i64()?).contains(&damage)
        && definition["script"]["chooseSuperBossValues"]
            .as_array()?
            .contains(&json!(choice)))
    .then_some(r)
}

pub(super) fn predicate(
    master: &Value,
    t: &Value,
    kind: i64,
    target: i64,
    value: i64,
) -> Option<bool> {
    let mut bosses = master["mstEventSuperBoss"].as_array()?.iter().filter(|r| {
        r["iconId"] == target && r["eventId"] == target / 100 && r["id"] == target % 100
    });
    let row = owned(t, bosses.next()?)?;
    if bosses.next().is_some() || target <= 0 || value < 0 {
        return None;
    }
    match kind {
        172 => Some(row["value"] == value),
        175 => Some(row["damage"].as_i64()? >= value),
        176 => Some(row["damage"].as_i64()? <= value),
        _ => None,
    }
}

pub(super) fn victory(
    master: &Value,
    t: &mut Value,
    phase: &Value,
    q: i64,
    p: i64,
    at: i64,
) -> Result<()> {
    let Some(id) = phase["script"]["chooseValueSuperBossId"]
        .as_i64()
        .filter(|x| *x > 0)
    else {
        return Ok(());
    };
    let mut sources = rows(master, "mstEventSuperBoss")?.iter().filter(|r| {
        let script = &r["script"];
        r["id"] == id
            && (script["ui_start_quest_id"] == q
                || script["splitGroupQuestIds"]
                    .as_array()
                    .is_some_and(|groups| {
                        groups
                            .iter()
                            .any(|g| g.as_array().is_some_and(|a| a.contains(&json!(q))))
                    }))
    });
    let def = sources.next().context("missing personal boss source")?;
    ensure!(
        sources.next().is_none() && p == 1 && phase["questId"] == q && phase["phase"] == p,
        "personal boss phase binding"
    );
    let script = &def["script"];
    let groups = rows(script, "splitGroupQuestIds")?;
    let hp = rows(def, "splitHp")?;
    let end = script["defeatTotalDamage"]
        .as_i64()
        .context("personal boss final gauge")?;
    ensure!(
        groups.len() == hp.len() + 1 && end > 0 && def["maxHp"].as_i64().is_some_and(|h| h >= end),
        "personal gauge source bounds"
    );
    let idx = groups
        .iter()
        .position(|g| g.as_array().is_some_and(|a| a.contains(&json!(q))));
    let intro = script["ui_start_quest_id"] == q && script["ui_start_quest_phase"] == p
        || idx == Some(0) && hp.first() == Some(&json!(0));
    if intro {
        if rows(t, "userEventSuperBoss")?
            .iter()
            .any(|r| r["eventId"] == def["eventId"] && r["superBossId"] == id)
        {
            ensure!(owned(t, def).is_some(), "invalid saved personal gauge");
            return Ok(());
        }
        let values = rows(script, "chooseSuperBossValues")?;
        let choice = match std::env::var("LSG_PERSONAL_CHOICE") {
            Ok(v) => v.parse::<i64>()?,
            Err(_) => values
                .first()
                .and_then(Value::as_i64)
                .context("missing personal choices")?,
        };
        ensure!(values.contains(&json!(choice)), "choice absent from master");
        let scope = t["userGame"][0]["userId"].as_i64().context("owner")?;
        rows_mut(t,"userEventSuperBoss")?.push(json!({"userId":scope,"eventId":def["eventId"],"superBossId":id,"damage":0,"value":choice,"createdAt":at,"updatedAt":at}));
        return Ok(());
    }
    let idx = idx.context("missing personal split")?;
    let lower = if idx == 0 {
        0
    } else {
        hp[idx - 1].as_i64().context("personal lower bound")?
    };
    let upper = if idx == hp.len() {
        end
    } else {
        hp[idx].as_i64().context("personal upper bound")?
    };
    let state = owned(t, def).context("missing owned gauge")?;
    let choices = rows(script, "chooseSuperBossValues")?;
    let position = choices
        .iter()
        .position(|v| v == &state["value"])
        .context("personal choice")?;
    ensure!(
        groups[idx][position] == q
            && upper <= end
            && state["damage"]
                .as_i64()
                .is_some_and(|d| (lower..upper).contains(&d)),
        "wrong personal branch or spent gauge"
    );
    let current = rows_mut(t, "userEventSuperBoss")?
        .iter_mut()
        .find(|r| r["eventId"] == def["eventId"] && r["superBossId"] == id)
        .context("personal state")?;
    current["damage"] = json!(upper);
    current["updatedAt"] = json!(at);
    Ok(())
}

#[test]
fn gauge_is_owned_bounded_and_single_use() -> Result<()> {
    let master = json!({"mstEventSuperBoss":[{"id":1,"eventId":9,"iconId":901,"maxHp":20,"splitHp":[10],"script":{"ui_start_quest_id":40,"ui_start_quest_phase":1,"chooseSuperBossValues":[1,2],"splitGroupQuestIds":[[41,42],[43,44]],"defeatTotalDamage":20}}]});
    let mut t = json!({"userGame":[{"userId":3}],"userEventSuperBoss":[]});
    assert_eq!(predicate(&master, &t, 175, 901, 0), None);
    t["userEventSuperBoss"] =
        json!([{"userId":3,"eventId":9,"superBossId":1,"value":2,"damage":0}]);
    let phase = |q: i64| json!({"questId":q,"phase":1,"script":{"chooseValueSuperBossId":1}});
    assert_eq!(predicate(&master, &t, 172, 901, 1), Some(false));
    assert_eq!(predicate(&master, &t, 172, 901, 2), Some(true));
    assert!(victory(&master, &mut t, &phase(41), 41, 1, 1).is_err());
    victory(&master, &mut t, &phase(42), 42, 1, 1)?;
    assert_eq!(predicate(&master, &t, 175, 901, 10), Some(true));
    assert_eq!(predicate(&master, &t, 176, 901, 9), Some(false));
    assert_eq!(predicate(&master, &t, 176, 901, 10), Some(true));
    assert!(victory(&master, &mut t, &phase(42), 42, 1, 2).is_err());
    victory(&master, &mut t, &phase(44), 44, 1, 2)?;
    assert_eq!(predicate(&master, &t, 175, 901, 20), Some(true));
    t["userEventSuperBoss"][0]["userId"] = json!(1);
    assert_eq!(predicate(&master, &t, 175, 901, 1), None);
    Ok(())
}
