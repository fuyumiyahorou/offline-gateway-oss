use super::*;
fn n(r: &Value, key: &str) -> i64 {
    r[key].as_i64().unwrap_or(0)
}
fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}
pub fn game_day(at: i64) -> i64 {
    (at + 18000) / 86400
}
pub fn week_start(at: i64) -> i64 {
    let day = (at + 32400) / 86400;
    (day - (day - 4).rem_euclid(7)) * 86400 - 32400
}
pub fn login(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    at: i64,
) -> Result<Value> {
    login_language(master, tables, counters, at, false)
}
pub(super) fn login_language(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    at: i64,
    zh: bool,
) -> Result<Value> {
    let game = &tables["userGame"][0];
    let scope = game["userId"].clone();
    let mut login=list(tables,"userLogin").next().cloned().unwrap_or_else(||json!({"userId":scope,"seqLoginCount":0,"totalLoginCount":0,"lastLoginAt":0,"createdAt":game["createdAt"]}));
    ensure!(
        at >= n(&login, "lastLoginAt"),
        "login clock moved backwards"
    );
    let previous = if n(&login, "totalLoginCount") == 0 {
        None
    } else {
        Some(game_day(n(&login, "lastLoginAt")))
    };
    let mut success = json!({"seqLoginBonus":[],"totalLoginBonus":[]});
    if previous == Some(game_day(at)) {
        return Ok(success);
    }
    let sequence = if previous == Some(game_day(at) - 1) {
        n(&login, "seqLoginCount") % 7 + 1
    } else {
        1
    };
    let total = n(&login, "totalLoginCount") + 1;
    ensure!(total < i32::MAX as i64, "login counter exhausted");
    login["seqLoginCount"] = json!(sequence);
    login["totalLoginCount"] = json!(total);
    login["lastLoginAt"] = json!(at);
    const DAYS: &[&[(i64, i64, i64)]] = &[
        &[(2, 2, 50), (2, 4, 10000), (1, 9570300, 2)],
        &[(2, 2, 50), (1, 9770500, 5), (1, 9670300, 2)],
        &[(2, 2, 50), (2, 4001, 1), (1, 9570300, 2)],
        &[(2, 2, 50), (1, 9770500, 5), (1, 9670300, 2)],
        &[(2, 2, 50), (2, 4001, 1), (2, 2000, 1)],
        &[(2, 2, 100), (1, 9570400, 1)],
        &[(2, 2, 150), (2, 4001, 3), (2, 2000, 1), (1, 9670400, 1)],
    ];
    let mut cumulative = Vec::new();
    if [10, 20, 30, 40].contains(&total) {
        cumulative.push((2, 2, 200));
    } else if total == 50 {
        cumulative.extend([(2, 2, 600), (2, 6999, 1)]);
    } else if total == 75 || total >= 100 && total % 25 == 0 {
        cumulative.push((2, 2, 600));
        if total % 100 == 0 {
            cumulative.extend([(2, 1000, 5), (2, 6999, 5)]);
        }
    }
    let mut watermark = counters
        .get("alloc:present")
        .copied()
        .unwrap_or(801_000_001_000_000 - 1)
        .max(
            list(tables, "userPresentBox")
                .map(|r| n(r, "presentId"))
                .max()
                .unwrap_or(0),
        );
    for (kind, num, gifts, message) in [
        (
            "seqLoginBonus",
            sequence,
            DAYS[(sequence - 1) as usize],
            "Series",
        ),
        ("totalLoginBonus", total, cumulative.as_slice(), "Total"),
    ] {
        if gifts.is_empty() {
            continue;
        }
        let mut display = Vec::new();
        for (gift_type, id, amount) in gifts {
            let definition = list(master, if *gift_type == 1 { "mstSvt" } else { "mstItem" })
                .find(|r| r["id"] == *id)
                .context("login reward definition")?;
            let name = if zh {
                json!(reward_name(*id))
            } else {
                definition["name"].clone()
            };
            display.push(json!({"name":name,"num":amount}));
            let mut quantity = *amount;
            if *gift_type == 2 && *id == 4 {
                let wallet = &mut tables["tblUserGame"][0];
                let credited = quantity.min(999999999 - n(wallet, "friendPoint"));
                ensure!(credited >= 0, "friend point balance");
                if credited > 0 {
                    wallet["friendPoint"] = json!(n(wallet, "friendPoint") + credited);
                    wallet["updatedAt"] = json!(at);
                }
                quantity -= credited;
            }
            if quantity == 0 {
                continue;
            }
            watermark = watermark.checked_add(1).context("present id exhausted")?;
            let label = if zh {
                if kind == "seqLoginBonus" {
                    crate::byo::label("Series reward")
                } else {
                    crate::byo::label("Total reward")
                }
                .to_owned()
            } else {
                let key = if kind == "seqLoginBonus" {
                    "Series alternate"
                } else {
                    "Total alternate"
                };
                let text = crate::byo::display(key);
                if text == key {
                    format!("{message} login")
                } else {
                    text.to_owned()
                }
            };
            rows_mut(tables,"userPresentBox")?.push(json!({"presentId":watermark,"receiveUserId":scope,"objectId":id,"num":quantity,"giftType":gift_type,"lv":if *gift_type==1{1}else{0},"limitCount":0,"isAuto":false,"fromType":0,"fromId":0,"flag":0,"message":label,"messageId":0,"messageRefType":0,"createdAt":at,"updatedAt":at}));
            counters.insert("alloc:present".into(), watermark);
        }
        let label = if zh {
            crate::byo::label("Login bonus")
        } else {
            crate::byo::alternate("Login bonus")
        };
        success[kind]
            .as_array_mut()
            .context("login announcements")?
            .push(json!({"num":num,"items":display,"message":label,"script":{}}));
    }
    tables["userLogin"] = json!([login]);
    Ok(success)
}
#[test]
fn chinese_login_names_and_credit_once() -> Result<()> {
    let master = json!({"mstItem":[{"id":2},{"id":4}],"mstSvt":[{"id":9570300}]});
    let mut t = json!({"userGame":[{"userId":1}],"tblUserGame":[{"friendPoint":0}],"userPresentBox":[],"userLogin":[]});
    let mut counters = BTreeMap::new();
    let result = login_language(&master, &mut t, &mut counters, 86400, true)?;
    let first = &result["seqLoginBonus"][0];
    assert_eq!(first["items"][1]["name"], "Item 4");
    assert_eq!(first["items"][2]["name"], "Item 9570300");
    assert_eq!(first["message"], "Login bonus");
    let saved = t.clone();
    let repeat = login_language(&master, &mut t, &mut counters, 86401, true)?;
    assert_eq!(repeat["seqLoginBonus"], json!([]));
    assert_eq!(t, saved);
    Ok(())
}

fn reward_name(id: i64) -> String {
    let key = format!("Item {id}");
    crate::byo::display(&key).to_owned()
}
fn weekly_stem(scope: i64, at: i64) -> String {
    format!("weekly-master:v1:{scope}:{}:", week_start(at))
}
fn metrics(counters: &BTreeMap<String, i64>, stem: &str) -> [i64; 4] {
    ["quests", "man_enemies", "humanoid_enemies", "ember_cards"].map(|m| {
        counters
            .get(&format!("{stem}metric:{m}"))
            .copied()
            .unwrap_or(0)
    })
}
fn weekly_values(metrics: [i64; 4]) -> [i64; 7] {
    let [q, man, human, ember] = metrics;
    let mut v = [
        0,
        man.min(15),
        human.min(15),
        ember.min(15),
        ember.min(30),
        q.min(5),
        q.min(10),
    ];
    v[0] = v
        .iter()
        .skip(1)
        .zip([15, 15, 15, 30, 5, 10])
        .filter(|(n, t)| **n >= *t)
        .count() as i64;
    v
}
pub fn weekly_project(tables: &mut Value, counters: &BTreeMap<String, i64>, at: i64) -> Result<()> {
    let scope = n(&tables["userGame"][0], "userId");
    let stem = weekly_stem(scope, at);
    let metrics = metrics(counters, &stem);
    let values = weekly_values(metrics);
    rows_mut(tables, "userEventMission")?
        .retain(|r| !(2003710..=2003716).contains(&n(r, "missionId")));
    for (i, (&value, target)) in values.iter().zip([6, 15, 15, 15, 30, 5, 10]).enumerate() {
        let id = 2003710 + i as i64;
        let claimed = counters
            .get(&format!("{stem}claim:{id}"))
            .copied()
            .unwrap_or(0)
            != 0;
        let blocked = (i == 4 && values[3] < 15) || (i == 6 && values[5] < 5);
        rows_mut(tables,"userEventMission")?.push(json!({"userId":scope,"missionId":id,"missionTargetId":100533,"missionProgressType":if claimed{5}else if value>=target{4}else if blocked{2}else{3},"createdAt":week_start(at),"updatedAt":at}));
    }
    rows_mut(tables, "userEventMissionConditionDetail")?.retain(|r| {
        r["missionTargetId"] != 100533 || !(2002718..=2002721).contains(&n(r, "conditionDetailId"))
    });
    for (id, value) in [
        (2002718, metrics[1]),
        (2002719, metrics[2]),
        (2002720, metrics[3]),
        (2002721, metrics[0]),
    ] {
        rows_mut(tables,"userEventMissionConditionDetail")?.push(json!({"userId":scope,"conditionDetailId":id,"missionTargetId":100533,"progressNum":value,"createdAt":week_start(at),"updatedAt":at}));
    }
    rows_mut(tables, "userEventMissionFix")?
        .retain(|r| !(2003710..=2003716).contains(&n(r, "missionId")));
    Ok(())
}
pub fn weekly_receive(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    at: i64,
    ids: &[i64],
    boosted: bool,
) -> Result<Value> {
    let scope = n(&tables["userGame"][0], "userId");
    let stem = weekly_stem(scope, at);
    let values = weekly_values(metrics(counters, &stem));
    ensure!(
        !ids.is_empty() && ids.len() <= 7 && ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
        "unique weekly ids required"
    );
    for id in ids {
        ensure!((2003710..=2003716).contains(id), "weekly id");
        let i = (*id - 2003710) as usize;
        ensure!(
            values[i] >= [6, 15, 15, 15, 30, 5, 10][i]
                && counters
                    .get(&format!("{stem}claim:{id}"))
                    .copied()
                    .unwrap_or(0)
                    == 0,
            "weekly incomplete or claimed"
        );
    }
    for id in ids {
        present::item_credit(master, tables, if boosted { 2 } else { 16 }, 3, at)?;
        counters.insert(format!("{stem}claim:{id}"), 1);
    }
    counters.insert(format!("weekly-master:v1:{scope}:head"), week_start(at));
    for name in ["quests", "man_enemies", "humanoid_enemies", "ember_cards"] {
        counters.entry(format!("{stem}metric:{name}")).or_insert(0);
    }
    for id in 2003710..=2003716 {
        counters.entry(format!("{stem}claim:{id}")).or_insert(0);
    }
    Ok(
        json!({"missionIds":ids,"isOverPresentBox":false,"overflowType":0,"getSvts":[],"getCommandCodes":[]}),
    )
}
