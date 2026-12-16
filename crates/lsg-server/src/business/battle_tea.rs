//! Whole-party tea: source validation, final integer bond multiplication and victory-only consumption.
use super::*;
const VERSION: &str = "offline-native-teapot-final-bond-integer-v1";
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64().with_context(|| format!("tea integer {k}"))
}
fn one<'a>(values: impl Iterator<Item = &'a Value>) -> Result<&'a Value> {
    let found: Vec<_> = values.collect();
    ensure!(found.len() == 1, "one exact tea source row");
    Ok(found[0])
}
fn pin(value: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(value)?))
}
pub(super) fn freeze(
    master: &Value,
    tables: &Value,
    battle: &Value,
    selected: &[Value],
    at: i64,
    boosted: bool,
) -> Result<Option<Value>> {
    ensure!(
        selected.len() <= 1
            && selected
                .iter()
                .all(|id| id.as_i64().is_some_and(|id| id > 0)),
        "one non-stacking reward item"
    );
    if selected.is_empty() {
        return Ok(None);
    }
    let mut item = one(rows(master, "mstItem")?
        .iter()
        .filter(|r| r["id"] == selected[0]))?
    .clone();
    if boosted {
        if item["id"] == 94065901 {
            item["startedAt"] = json!(1);
            item["endedAt"] = json!(2147483647);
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
            let cap = item["maxNum"]
                .as_i64()
                .filter(|v| *v != 0)
                .unwrap_or(999999999)
                .min(999999999);
            item["maxNum"] = json!(cap);
        }
    }
    ensure!(
        item["type"] == 30
            && item["imageId"] == 94065901
            && (item["script"] == json!({}) || item["script"] == json!({"questUseItemGroupId":1}))
            && item["eventId"] == 0
            && item["eventGroupId"] == 0
            && n(&item, "startedAt")? <= at
            && at <= n(&item, "endedAt")?,
        "valid original tea identity and period"
    );
    let group = if item["script"] == json!({}) {
        Value::Null
    } else {
        let group = one(rows(master, "mstQuestUseItemGroup")?
            .iter()
            .filter(|r| r["id"] == 1))?;
        ensure!(
            group["notDuplicationGroupId"] == 1,
            "tea non-stacking group"
        );
        group.clone()
    };
    let campaign = one(rows(master, "mstEventCampaign")?.iter().filter(|r| {
        r["target"] == 30
            && r["targetIds"]
                .as_array()
                .is_some_and(|ids| ids.contains(&selected[0]))
    }))?;
    ensure!(
        campaign["targetIds"] == json!(selected)
            && campaign["calcType"] == 2
            && campaign["value"] == 2000
            && ["warIds", "warGroupIds", "script", "groupId", "priority"]
                .iter()
                .all(|k| !truth(&campaign[*k])),
        "whole-party tea campaign"
    );
    let mut event = one(rows(master, "mstEvent")?
        .iter()
        .filter(|r| r["id"] == campaign["eventId"]))?
    .clone();
    if boosted {
        let permanent = rows(master, "mstEventCampaign")?.iter().any(|r| {
            r["eventId"] == event["id"]
                && (r["target"] == 30
                    && r["targetIds"]
                        .as_array()
                        .is_some_and(|ids| ids.contains(&json!(94065901)))
                    || r["target"] == 28 && r["value"] == 94163601)
        });
        if permanent {
            event["startedAt"] = json!(1);
            event["endedAt"] = json!(2147483647);
            event["finishedAt"] = json!(2147483647);
        }
    }
    ensure!(
        n(&event, "startedAt")? <= at
            && at <= n(&event, "endedAt")?
            && event["type"] == 7
            && event["openType"] == 1
            && ["script", "baseEventId", "openHours", "intervalHours"]
                .iter()
                .all(|k| !truth(&event[*k]))
            && !master["mstEventFilter"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|r| r["id"] == event["id"]),
        "unfiltered active tea event"
    );
    let owned = one(rows(tables, "userItem")?
        .iter()
        .filter(|r| r["itemId"] == item["id"]))?;
    ensure!(
        owned["userId"] == battle["userId"] && n(owned, "num")? >= 1,
        "actually owned tea required"
    );
    let q = quest_catalog::source(n(battle, "questId")?);
    let phase = one(rows(master, "mstQuestPhase")?
        .iter()
        .filter(|r| r["questId"] == q && r["phase"] == battle["questPhase"]))?;
    let bond = n(phase, "friendshipExp")?;
    ensure!(bond >= 0, "nonnegative tea bond base");
    let mut ids = Vec::new();
    let mut svts = Vec::new();
    for slot in rows(&battle["battleInfo"]["myDeck"], "svts")? {
        if slot["isFollowerSvt"] == true {
            continue;
        }
        let actor = one(rows(&battle["battleInfo"], "userSvt")?
            .iter()
            .filter(|r| r["id"] == slot["userSvtId"]))?;
        let svt = one(rows(master, "mstSvt")?
            .iter()
            .filter(|r| r["id"] == actor["svtId"]))?;
        if svt["type"] == 1 || svt["type"] == 2 && n(actor, "status")? & 128 != 0 {
            ids.push(actor["id"].clone());
            svts.push(actor["svtId"].clone());
        }
    }
    let mut body = json!({"version":VERSION,"battle_id":battle["id"],"key":[battle["questId"],battle["questPhase"]],"scope":battle["userId"],"entry_at":at,
        "selected":selected,"item_sha256":pin(&item)?,"owned_item_sha256":pin(owned)?,"campaign_sha256":pin(campaign)?,"event_sha256":pin(&event)?,
        "group_sha256":if group.is_null(){Value::Null}else{json!(pin(&group)?)},"source_group_id":if group.is_null(){0}else{1},"selection_limit":"offline-one-teapot-per-battle",
        "rate":2000,"denominator":1000,"base_bond":bond,"recipients":ids,"recipient_svt_ids":svts,"consume_on_victory":bond>0 && !ids.is_empty(),
        "consumption_timing":"offline-successful-victory-only","includes_backline":true,"multiplication_stage":"offline-after-existing-bond-integer-calculation",
        "original_server_rounding_order_recovered":false,"original_expiry_extended":boosted});
    if boosted {
        body["economy_profile"] = json!("offline_boosted");
        body["economy_policy"] = json!("offline-boosted-economy-v1");
    }
    body["sha256"] = json!(pin(&body)?);
    Ok(Some(body))
}
fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() != Some(0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
    }
}
pub(super) fn validate(
    master: &Value,
    tables: &Value,
    battle: &Value,
    policy: &Value,
) -> Result<()> {
    let boosted = policy["economy_profile"] == "offline_boosted";
    ensure!(
        freeze(
            master,
            tables,
            battle,
            rows(policy, "selected")?,
            n(policy, "entry_at")?,
            boosted
        )?
        .as_ref()
            == Some(policy),
        "frozen tea source, ownership or battle changed"
    );
    Ok(())
}
pub(super) fn multiply(gains: &mut Value, policy: &Value) -> Result<()> {
    let recipients = rows(policy, "recipient_svt_ids")?;
    for (sid, gain) in gains["bond_exp"]
        .as_object_mut()
        .context("tea integer bond gains")?
    {
        let value = gain.as_i64().context("integer tea gain")?;
        ensure!(
            value >= 0 && (value == 0 || recipients.contains(&json!(sid.parse::<i64>()?))),
            "bound owned tea recipients"
        );
        *gain = json!(
            value
                .checked_mul(n(policy, "rate")?)
                .context("tea bond overflow")?
                / n(policy, "denominator")?
        );
    }
    Ok(())
}
pub(super) fn consume(
    master: &Value,
    tables: &mut Value,
    battle: &Value,
    policy: &Value,
    at: i64,
) -> Result<()> {
    validate(master, tables, battle, policy)?;
    if policy["consume_on_victory"] == true {
        let row = rows_mut(tables, "userItem")?
            .iter_mut()
            .find(|r| r["itemId"] == policy["selected"][0])
            .context("tea wallet")?;
        row["num"] = json!(n(row, "num")? - 1);
        row["updatedAt"] = json!(at);
    }
    Ok(())
}
