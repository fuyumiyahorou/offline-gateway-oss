//! Exact master-only tutorial Altria support. No permanent inventory servant.
use super::*;
pub(super) const QUEST: i64 = 1000003;
pub(super) const WRAPPER: i64 = 900000003;
const ACTOR: i64 = 899000000000004;

fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("teaching support integer {k}"))
}
fn deck(t: &Value) -> Result<&Value> {
    let found: Vec<_> = rows(t, "userDeck")?
        .iter()
        .filter(|r| r["id"] == t["userGame"][0]["activeDeckId"])
        .collect();
    ensure!(found.len() == 1, "unique teaching support deck");
    Ok(found[0])
}
pub(super) fn selected(f: &Fields, s: &Value) -> bool {
    f.get("questId") == Some(&json!(QUEST))
        && f.get("questPhase") == Some(&json!(1))
        && f.get("followerId") == Some(&json!(WRAPPER))
        && f.get("followerType") == Some(&json!(3))
        && s["completed"] == false
}
pub(super) fn needs_front(t: &Value, c: &BTreeMap<String, i64>, s: &Value) -> Result<bool> {
    Ok(s["completed"] == false && s["teaching_deck_saved"] == true && untouched(t, c, 2)?)
}
fn untouched(t: &Value, c: &BTreeMap<String, i64>, owned: usize) -> Result<bool> {
    if !rows(t, "battle")?.is_empty()
        || c.get(crate::byo::label(
            "offline-intro-first-support-formation-v1",
        ))
        .is_some_and(|v| *v != 0)
    {
        return Ok(false);
    }
    let mut slots: Vec<_> = rows(&deck(t)?["deckInfo"], "svts")?.iter().collect();
    slots.sort_by_key(|r| r["id"].as_i64());
    if slots.len() != 6
        || slots
            .iter()
            .enumerate()
            .any(|(i, r)| r["id"] != i + 1 || r["initPos"] != i + 1)
    {
        return Ok(false);
    }
    if !slots[..owned]
        .iter()
        .all(|r| r["userSvtId"].as_i64().is_some_and(|v| v > 0) && r["isFollowerSvt"] == false)
    {
        return Ok(false);
    }
    Ok(slots[owned..].iter().all(|r| {
        r["userSvtId"] == 0
            && r["svtId"] == 0
            && r["npcFollowerSvtId"] == 0
            && r["userSvtEquipIds"]
                .as_array()
                .is_some_and(|v| v.iter().all(|v| *v == 0))
            && r["svtEquipIds"]
                .as_array()
                .is_some_and(|v| v.iter().all(|v| *v == 0))
            && r["isFollowerSvt"] == json!(r["id"] == 4)
    }))
}
pub(super) fn place_front(
    t: &mut Value,
    c: &mut BTreeMap<String, i64>,
    s: &Value,
    f: &Fields,
) -> Result<()> {
    let transport = [
        "userId",
        "authKey",
        "authCode",
        "appVer",
        "dataVer",
        "dateVer",
        "lastAccessTime",
        "verCode",
        "idempotencyKey",
    ];
    ensure!(
        f.keys().all(
            |k| ["questId", "questPhase", "refresh"].contains(&k.as_str())
                || transport.contains(&k.as_str())
        ) && f.get("questId") == Some(&json!(QUEST))
            && f.get("questPhase") == Some(&json!(1))
            && f.get("refresh")
                .is_some_and(|v| v.is_boolean() || matches!(v.as_i64(), Some(0 | 1))),
        "exact first-support list request"
    );
    ensure!(
        pending_guest(t, c, s)?,
        "actual untouched two-owned teaching formation required"
    );
    let id = deck(t)?["id"].clone();
    show_front(t, &id)?;
    c.insert(
        crate::byo::label("offline-intro-first-support-formation-v1").into(),
        1,
    );
    Ok(())
}
fn pending_guest(t: &Value, c: &BTreeMap<String, i64>, s: &Value) -> Result<bool> {
    Ok(s["completed"] == false
        && s["signed_up"] == true
        && c.get("tutorial:gacha101:draws") == Some(&1)
        && n(&t["userGame"][0], "tutorial1")? & 2 != 0
        && needs_front(t, c, s)?)
}

// Unity keeps the pre-edit support position for the first sortie even
// after rendering a different slot from the deck/setup response.
pub(super) fn preview_guest(
    view: &mut Value,
    t: &Value,
    c: &BTreeMap<String, i64>,
    s: &Value,
) -> Result<()> {
    let first_edit = s["completed"] == false
        && s["signed_up"] == true
        && s["teaching_deck_saved"] == false
        && c.get("tutorial:gacha101:draws") == Some(&1)
        && untouched(t, c, 1)?;
    if first_edit || pending_guest(t, c, s)? {
        view["userDeck"] = t["userDeck"].clone();
        show_front(view, &deck(t)?["id"])?;
    }
    Ok(())
}
fn show_front(t: &mut Value, id: &Value) -> Result<()> {
    let row = rows_mut(t, "userDeck")?
        .iter_mut()
        .find(|r| r["id"] == *id)
        .context("teaching support deck")?;
    for slot in rows_mut(&mut row["deckInfo"], "svts")? {
        if slot["id"] == 3 {
            slot["isFollowerSvt"] = json!(true);
        } else if slot["id"] == 4 {
            slot["isFollowerSvt"] = json!(false);
        }
    }
    Ok(())
}
fn definition(m: &Value) -> Result<&Value> {
    let found: Vec<_> = rows(m, "npcSvtFollower")?
        .iter()
        .filter(|r| r["id"] == 1)
        .collect();
    ensure!(found.len() == 1, "one preserved Altria tutorial source");
    let r = found[0];
    for (key, value) in [
        ("svtId", 100100),
        ("lv", 50),
        ("limitCount", 2),
        ("hp", 9332),
        ("atk", 6951),
        ("treasureDeviceId", 100101),
        ("treasureDeviceLv", 1),
        ("flag", 0),
    ] {
        ensure!(r[key] == value, "tutorial Altria source differs");
    }
    Ok(r)
}
fn wrapper(m: &Value) -> Result<Value> {
    ensure!(
        !rows(m, "npcFollower")?.iter().any(|r| r["id"] == WRAPPER
            || r["questId"] == QUEST && matches!(r["questPhase"].as_i64(), Some(0 | 1))),
        "tutorial fallback cannot replace original NPC mapping"
    );
    Ok(
        json!({"svtEquipIds":[],"id":WRAPPER,"questId":QUEST,"questPhase":1,"priority":0,"leaderSvtId":1,"flag":0,"npcScript":"{}","openedAt":0,"closedAt":0}),
    )
}
pub(super) fn append(
    m: &Value,
    model: &Value,
    template: &Value,
    t: &Value,
    fragment: &mut Value,
) -> Result<()> {
    let policy = &model["npc_support"]["policy"];
    let actor = &model["npc_support"]["actor"];
    ensure!(
        policy["offline_rule"] == crate::byo::label("offline-intro-first-support-v1")
            && policy["wrapper"] == wrapper(m)?
            && policy["definition_sha256"]
                == digest(&lsg_crypto_codec::json_encode(definition(m)?)?)
            && actor["id"] == ACTOR,
        "pinned tutorial NPC actor/policy"
    );
    ensure!(
        !rows(t, "userSvt")?
            .iter()
            .chain(rows(t, "userSvtStorage")?)
            .any(|r| r["id"] == ACTOR),
        "tutorial NPC identity collides with inventory"
    );
    let saved: Vec<_> = rows(&deck(t)?["deckInfo"], "svts")?
        .iter()
        .filter(|r| r["isFollowerSvt"] == true)
        .collect();
    ensure!(
        saved.len() == 1
            && saved[0]["userSvtId"] == 0
            && saved[0]["svtId"] == 0
            && saved[0]["npcFollowerSvtId"] == 0
            && rows(saved[0], "userSvtEquipIds")?.iter().all(|v| *v == 0),
        "actual empty tutorial NPC placeholder required"
    );
    let prototype = rows(&template["battleInfo"]["myDeck"], "svts")?
        .first()
        .context("tutorial NPC slot prototype")?;
    let mut slot = Value::Object(
        prototype
            .as_object()
            .context("NPC prototype")?
            .iter()
            .map(|(k, v)| (k.clone(), battle_party::empty_structure(v)))
            .collect(),
    );
    let unique = rows(&fragment["myDeck"], "svts")?.len() + 1;
    for (key,value) in json!({"id":saved[0]["id"],"initPos":saved[0]["initPos"],"uniqueId":unique,"userSvtId":ACTOR,"userSvtEquipIds":[],"isFollowerSvt":true,"svtId":0,"npcFollowerSvtId":1,"npcSvtType":1,"npcSvtId":1,"npcSupportType":3,"followerType":3}).as_object().context("teaching NPC slot")? {slot[key]=value.clone();}
    rows_mut(fragment, "userSvt")?.push(actor.clone());
    rows_mut(&mut fragment["myDeck"], "svts")?.push(slot);
    Ok(())
}
pub(super) fn award(m: &Value, t: &mut Value, b: &Value, at: i64) -> Result<()> {
    ensure!(
        b["questId"] == QUEST
            && b["questPhase"] == 1
            && b["followerId"] == WRAPPER
            && b["followerType"] == 3,
        "actual tutorial NPC selection required for FP"
    );
    let constant: Vec<_> = rows(m, "mstConstant")?
        .iter()
        .filter(|r| r["name"] == "NPC_FRIEND_POINT")
        .collect();
    ensure!(
        constant.len() == 1 && constant[0]["value"] == 200,
        "original tutorial FP source"
    );
    let created = t["userGame"][0]["createdAt"].clone();
    let wallets = rows_mut(t, "tblUserGame")?;
    ensure!(
        wallets.len() == 1
            && wallets[0]["userId"] == b["userId"]
            && n(&wallets[0], "friendPoint")? >= 0,
        "one owned tutorial FP wallet"
    );
    let row = &mut wallets[0];
    row["friendPoint"] = json!(
        n(row, "friendPoint")?
            .checked_add(200)
            .context("tutorial FP overflow")?
    );
    if row.get("createdAt").is_none() {
        row["createdAt"] = created;
    }
    row["updatedAt"] = json!(at);
    Ok(())
}
pub(super) fn project_active(payload: &mut Value, m: &Value) -> Result<()> {
    // A new process has never seen the follower list. Reconstruct only
    // the matching offline guest, without touching owned or real NPC rows.
    let Some(battle) = ["replaced", "updated"]
        .iter()
        .flat_map(|zone| {
            payload["cache"][*zone]["battle"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .find(|b| b["followerType"] == 3)
    else {
        return Ok(());
    };
    let (Some(q), Some(phase)) = (battle["questId"].as_i64(), battle["questPhase"].as_i64()) else {
        return Ok(());
    };
    let guest = if q == QUEST && phase == 1 && battle["followerId"] == WRAPPER {
        wrapper(m)?
    } else {
        if !battle["battleInfo"]["myDeck"]["svts"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|slot| {
                slot["isFollowerSvt"] == true
                    && slot["npcFollowerSvtId"] == 1
                    && slot["followerType"] == 3
            })
        {
            return Ok(());
        }
        if rows(m, "npcFollower")?
            .iter()
            .any(|r| r["id"] == battle["followerId"])
        {
            return Ok(());
        }
        let mut guest = social::guest_wrapper(m, quest_catalog::source(q), phase)?;
        if guest["id"] != battle["followerId"] {
            return Ok(());
        }
        guest["questId"] = json!(q);
        guest
    };
    payload["cache"]["updated"]["npcFollower"] = json!([guest]);
    payload["cache"]["updated"]["npcSvtFollower"] = json!([definition(m)?]);
    Ok(())
}
pub(super) fn project_menu(payload: &mut Value, m: &Value) -> Result<()> {
    payload["cache"]["updated"]["npcSvtFollower"] = json!([definition(m)?]);
    Ok(())
}

pub(super) fn menu(
    m: &Value,
    slot: &mut Slot,
    f: &Fields,
    at: i64,
    payload: &mut Value,
) -> Result<()> {
    let stage = tutorial_completion::stage(&slot.hot)?;
    if stage["completed"] == true {
        return Ok(());
    }
    project_menu(payload, m)?;
    if needs_front(&slot.tables, &slot.counters, &stage)? {
        let mut after = slot.tables.clone();
        let mut counts = slot.counters.clone();
        place_front(&mut after, &mut counts, &stage, f)?;
        let changed = Map::from_iter([("userDeck".into(), after["userDeck"].clone())]);
        let rev = revision(&slot.hot)?;
        lsg_store::commit_operation(
            &mut slot.hot,
            rev,
            &changed,
            &BTreeMap::new(),
            &counts,
            &json!({"kind":"business.operation","path":"/follower/list","offline_rule":crate::byo::label("offline-intro-first-support-formation-v1"),"at":at}),
        )?;
        slot.tables = after;
        slot.counters = counts;
        lsg_store::flush_audit(&mut slot.hot, &mut slot.cold)?;
        payload["cache"]["updated"]["userDeck"] = slot.tables["userDeck"].clone();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_preview_is_limited_to_the_untouched_teaching_deck() -> Result<()> {
        let slots: Vec<_> = (1..=6)
            .map(|i| {
                json!({
                    "id":i, "initPos":i, "isFollowerSvt":i==4,
                    "userSvtId":if i<=2 { i } else { 0 }, "svtId":0,
                    "npcFollowerSvtId":0, "userSvtEquipIds":[0], "svtEquipIds":[0]
                })
            })
            .collect();
        let saved = json!({
            "userGame":[{"activeDeckId":2,"tutorial1":2}],
            "userDeck":[{"id":1},{"id":2,"deckInfo":{"svts":slots}}],
            "battle":[]
        });
        let stage = json!({"completed":false,"signed_up":true,"teaching_deck_saved":true});
        let counts = BTreeMap::from([("tutorial:gacha101:draws".to_owned(), 1)]);
        let mut view = json!({});
        preview_guest(&mut view, &saved, &counts, &stage)?;
        assert_eq!(view["userDeck"][0], saved["userDeck"][0]);
        assert_eq!(
            view["userDeck"][1]["deckInfo"]["svts"][2]["isFollowerSvt"],
            true
        );
        assert_eq!(
            saved["userDeck"][1]["deckInfo"]["svts"][2]["isFollowerSvt"],
            false
        );
        let mut fresh = saved.clone();
        fresh["userDeck"][1]["deckInfo"]["svts"][1]["userSvtId"] = json!(0);
        let mut initial = stage.clone();
        initial["teaching_deck_saved"] = json!(false);
        let mut first = json!({});
        preview_guest(&mut first, &fresh, &counts, &initial)?;
        let front = &first["userDeck"][1]["deckInfo"]["svts"];
        assert_eq!(front[2]["isFollowerSvt"], true);
        assert_eq!(front[3]["isFollowerSvt"], false);
        assert!(!needs_front(&fresh, &counts, &initial)?);
        assert_eq!(
            fresh["userDeck"][1]["deckInfo"]["svts"][3]["isFollowerSvt"],
            true
        );
        for case in 0..8 {
            let (mut t, mut c, mut s) = (saved.clone(), counts.clone(), stage.clone());
            match case {
                0 => s["completed"] = json!(true),
                1 => s["teaching_deck_saved"] = json!(false),
                2 => t["battle"] = json!([{}]),
                3 => t["userGame"][0]["tutorial1"] = json!(0),
                4 => c.clear(),
                5 => t["userDeck"][1]["deckInfo"]["svts"][2]["userSvtId"] = json!(3),
                6 => t["userDeck"][1]["deckInfo"]["svts"][3]["initPos"] = json!(5),
                _ => {
                    c.insert(
                        crate::byo::label("offline-intro-first-support-formation-v1").into(),
                        1,
                    );
                }
            }
            let mut view = json!({});
            preview_guest(&mut view, &t, &c, &s)?;
            assert_eq!(view, json!({}), "case {case}");
        }
        Ok(())
    }
}

#[test]
fn cold_guest_resume_restores_only_matching_definition() -> Result<()> {
    let master = json!({"npcFollower":[],"npcSvtFollower":[{"id":1,"svtId":100100,"lv":50,"limitCount":2,"hp":9332,"atk":6951,"treasureDeviceId":100101,"treasureDeviceLv":1,"flag":0}]});
    let mut payload = json!({"cache":{"updated":{},"replaced":{"battle":[{"questId":1000003,"questPhase":2,"followerId":1654991239,"followerType":3,"battleInfo":{"myDeck":{"svts":[{"isFollowerSvt":true,"followerType":3,"npcFollowerSvtId":1}]}}}]}}});
    let saved = payload["cache"]["replaced"].clone();
    project_active(&mut payload, &master)?;
    assert_eq!(
        payload["cache"]["updated"]["npcFollower"][0]["id"],
        1654991239
    );
    assert_eq!(
        payload["cache"]["updated"]["npcSvtFollower"][0]["treasureDeviceLv"],
        1
    );
    assert_eq!(payload["cache"]["replaced"], saved);
    payload["cache"]["updated"] = json!({});
    payload["cache"]["replaced"]["battle"][0]["followerId"] = json!(999);
    project_active(&mut payload, &master)?;
    assert_eq!(payload["cache"]["updated"], json!({}));
    Ok(())
}
