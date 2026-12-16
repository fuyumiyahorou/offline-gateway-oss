//! Native draw history from sealed cold receipts, without expanding imported counters.
use super::*;
fn exists(db: &Connection, name: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [name],
        |r| r.get(0),
    )?)
}
fn append(
    master: &Value,
    scope: i64,
    revision: i64,
    at: i64,
    gid: i64,
    success: &Value,
    result: &mut Vec<Value>,
) -> Result<()> {
    ensure!(revision > 0 && at > 0 && gid > 0, "history coordinates");
    for info in success["gachaInfos"]
        .as_array()
        .context("history native awards")?
    {
        result.push(json!({"userId":scope,"gachaId":gid,"idx":0,"userGachaHistoryId":910000000000000_i64+revision,"giftType":if info["type"]==11{11}else{1},"objectId":info["objectId"],"num":info["num"],"createdAt":at,"gachaExtraGiftBonusType":0,"gachaExtraGiftResultType":0}));
    }
    for extra in success["gachaExtraGifts"]
        .as_array()
        .context("history native extras")?
    {
        for gift in master["mstGift"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["id"] == extra["giftId"])
        {
            result.push(json!({"userId":scope,"gachaId":gid,"idx":0,"userGachaHistoryId":910000000000000_i64+revision,"giftType":gift["type"],"objectId":gift["objectId"],"num":gift["num"],"createdAt":at,"gachaExtraGiftBonusType":extra["gachaExtraGiftBonusType"],"gachaExtraGiftResultType":extra["gachaExtraGiftResultType"]}));
        }
    }
    Ok(())
}
pub fn draws(master: &Value, db: &Connection, scope: i64, gid: i64) -> Result<Value> {
    let mut output = Vec::new();
    if exists(db, "ab_receipt")? {
        let mut query=db.prepare("SELECT k,request,revision,history,result,wire,seal FROM ab_receipt WHERE json_type(result,'$.awards')='array' ORDER BY revision")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let request: String = row.get(1)?;
            let revision: i64 = row.get(2)?;
            let raw_history: String = row.get(3)?;
            let raw_result: String = row.get(4)?;
            let wire: Vec<u8> = row.get(5)?;
            let seal: String = row.get(6)?;
            ensure!(
                digest(&serde_json::to_vec(&json!([
                    key,
                    request,
                    revision,
                    raw_history,
                    raw_result,
                    digest(&wire)
                ]))?)
                    == seal,
                "imported draw receipt seal differs"
            );
            let result: Value = serde_json::from_str(&raw_result)?;
            if result["gacha_id"] != gid {
                continue;
            }
            let history: Value = serde_json::from_str(&raw_history)?;
            let display = &result["native_presentation"];
            let native = json!({"gachaInfos":display["rows"],"gachaExtraGifts":display.get("gacha_extra_gifts").cloned().unwrap_or(json!([]))});
            append(
                master,
                scope,
                revision,
                history["time_context"]["operation_at"]
                    .as_i64()
                    .context("imported draw time")?,
                gid,
                &native,
                &mut output,
            )?;
        }
    }
    if exists(db, "new_tutorial_ops")? {
        let mut query=db.prepare("SELECT revision,payload FROM new_tutorial_ops WHERE json_extract(payload,'$.path') IN ('/gacha/draw','/offline/summon/draw') ORDER BY revision")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let revision: i64 = row.get(0)?;
            let record: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
            let target = if record["path"] == "/gacha/draw" {
                101
            } else {
                record["business"]["gachaId"]
                    .as_i64()
                    .context("imported pool")?
            };
            if target == gid {
                append(
                    master,
                    scope,
                    revision,
                    record["at"].as_i64().context("numbered draw time")?,
                    gid,
                    &record["success"],
                    &mut output,
                )?;
            }
        }
    }
    if exists(db, "a23_audit_events")? {
        let mut query=db.prepare("SELECT revision,payload FROM a23_audit_events WHERE json_extract(payload,'$.path')='/gacha/draw' AND json_type(payload,'$.native_draw')='object' ORDER BY revision")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            let revision: i64 = row.get(0)?;
            let event: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
            if event["native_draw"]["gachaId"] == gid {
                append(
                    master,
                    scope,
                    revision,
                    event["at"].as_i64().context("draw event time")?,
                    gid,
                    &event["native_draw"]["success"],
                    &mut output,
                )?;
            }
        }
    }
    output.sort_by_key(|r| {
        (
            r["createdAt"].as_i64().unwrap_or(0),
            r["userGachaHistoryId"].as_i64().unwrap_or(0),
        )
    });
    for (index, row) in output.iter_mut().enumerate() {
        row["idx"] = json!(index + 1);
    }
    Ok(json!(output))
}
