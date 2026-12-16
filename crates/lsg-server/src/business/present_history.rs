//! Claimed-present history reconstructed from committed, authenticated receipts.
//! Imported counters are never expanded into fabricated historical presents.
use super::*;
fn exists(db: &Connection, table: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [table],
        |r| r.get(0),
    )?)
}
pub(super) fn append(
    rows: &mut Vec<Value>,
    scope: i64,
    revision: i64,
    at: i64,
    claims: &[Value],
) -> Result<()> {
    ensure!(
        revision > 0 && at > 0 && claims.len() < 100000,
        "committed present history coordinates"
    );
    let mut seen = BTreeSet::new();
    for (index, row) in claims.iter().enumerate() {
        let id = row["presentId"]
            .as_i64()
            .filter(|v| *v > 0)
            .context("present history source id")?;
        let kind = row["giftType"]
            .as_i64()
            .context("present history gift kind")?;
        ensure!(
            row["receiveUserId"] == scope
                && seen.insert(id)
                && [1, 2, 3, 4, 5, 6, 9, 11].contains(&kind)
                && row["num"].as_i64().is_some_and(|v| v > 0),
            "unique actually claimed owned present required"
        );
        let id = 920_000_000_000_000_i64
            .checked_add(
                revision
                    .checked_mul(100000)
                    .context("present history revision overflow")?,
            )
            .and_then(|v| v.checked_add(index as i64))
            .context("present history id overflow")?;
        rows.push(json!({"id":id,"userId":scope,"giftType":kind,"objectId":row["objectId"],"num":row["num"],"createdAt":at}));
    }
    Ok(())
}
fn selected(receipt: &Value, fields: &Value, scope: i64) -> Result<Vec<Value>> {
    let claims = receipt["claims"]
        .as_array()
        .context("present history claims")?;
    let mut result = Vec::new();
    let boxes = receipt
        .get("boxes_before")
        .or_else(|| receipt.get("before").and_then(|v| v.get("userPresentBox")));
    for claim in claims {
        let id = &claim["present_id"];
        let row = if let Some(boxes) = boxes {
            ensure!(
                fields["presentIds"]
                    .as_array()
                    .is_some_and(|v| v.contains(id)),
                "claimed present was not requested"
            );
            boxes
                .as_array()
                .context("history present source boxes")?
                .iter()
                .find(|r| r["presentId"] == *id)
                .context("history claimed box missing")?
        } else {
            let source = claim["source_index"]
                .as_u64()
                .context("present history source index")? as usize;
            let grant = claim["grant_index"]
                .as_u64()
                .context("present history grant index")? as usize;
            let wrapped = &receipt["sources"][source];
            let deliveries = [
                &wrapped["delivery"],
                &wrapped["source"]["record"]["detail"]["delivery"],
                &wrapped["source"]["record"]["detail"]["story_delivery"],
            ];
            let rows: Vec<_> = deliveries
                .iter()
                .filter_map(|d| d["grants"].get(grant).and_then(|g| g.get("row")))
                .collect();
            ensure!(
                rows.len() == 1,
                "present history native origin delivery missing or ambiguous"
            );
            rows[0]
        };
        ensure!(
            row["presentId"] == *id && row["receiveUserId"] == scope,
            "present receipt claim/source binding differs"
        );
        result.push(row.clone());
    }
    Ok(result)
}
/// Native events persist only successfully removed requested source rows.
pub fn event(before: &Value, after: &Value, fields: &Fields) -> Result<Value> {
    let requested = array_field(fields, "presentIds")?;
    let remaining: BTreeSet<_> = rows(after, "userPresentBox")?
        .iter()
        .filter_map(|r| r["presentId"].as_i64())
        .collect();
    let mut claims = Vec::new();
    for id in requested {
        let id = id
            .as_i64()
            .filter(|v| *v > 0)
            .context("history requested positive present")?;
        if !remaining.contains(&id) {
            let found: Vec<_> = rows(before, "userPresentBox")?
                .iter()
                .filter(|r| r["presentId"] == id)
                .collect();
            ensure!(
                found.len() == 1,
                "history claimed source missing or ambiguous"
            );
            // History needs only receipt coordinates. A 100-present request
            // with localized messages must fit the store's 16 KiB audit limit.
            let row = found[0];
            claims.push(json!({"presentId":id,"receiveUserId":row["receiveUserId"],
                "giftType":row["giftType"],"objectId":row["objectId"],"num":row["num"]}));
        }
    }
    Ok(json!({"claims":claims}))
}
pub fn read(db: &Connection, scope: i64) -> Result<Value> {
    let mut result = Vec::new();
    let mut revisions = BTreeSet::new();
    if exists(db, "ab_receipt")? {
        let mut query = db.prepare("SELECT k,request,revision,history,result,wire,seal FROM ab_receipt WHERE json_extract(history,'$.transaction.family')='present.receive.v1' ORDER BY revision")?;
        let mut cursor = query.query([])?;
        while let Some(row) = cursor.next()? {
            let key: String = row.get(0)?;
            let request: String = row.get(1)?;
            let revision: i64 = row.get(2)?;
            let h: String = row.get(3)?;
            let r: String = row.get(4)?;
            let wire: Vec<u8> = row.get(5)?;
            let seal: String = row.get(6)?;
            ensure!(
                digest(&serde_json::to_vec(&json!([
                    key,
                    request,
                    revision,
                    h,
                    r,
                    digest(&wire)
                ]))?)
                    == seal
                    && revisions.insert(revision),
                "imported present receipt seal/revision differs"
            );
            let history: Value = serde_json::from_str(&h)?;
            let result_value: Value = serde_json::from_str(&r)?;
            let receipt = &result_value["present_receive"];
            append(
                &mut result,
                scope,
                revision,
                receipt["operation_at"]
                    .as_i64()
                    .context("present receipt operation time")?,
                &selected(receipt, &history["request_fields"], scope)?,
            )?;
        }
    }
    if exists(db, "new_tutorial_ops")? {
        let mut query = db.prepare("SELECT revision,payload FROM new_tutorial_ops WHERE json_extract(payload,'$.path')='/present/receive' ORDER BY revision")?;
        let mut cursor = query.query([])?;
        while let Some(row) = cursor.next()? {
            let revision: i64 = row.get(0)?;
            ensure!(
                revisions.insert(revision),
                "overlapping present ledger revision"
            );
            let record: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
            append(
                &mut result,
                scope,
                revision,
                record["at"]
                    .as_i64()
                    .context("numbered present operation time")?,
                &selected(&record["detail"], &record["business"], scope)?,
            )?;
        }
    }
    if exists(db, "a23_audit_events")? {
        let mut query = db.prepare("SELECT revision,payload FROM a23_audit_events WHERE json_extract(payload,'$.path')='/present/receive' AND json_type(payload,'$.native_present.claims')='array' ORDER BY revision")?;
        let mut cursor = query.query([])?;
        while let Some(row) = cursor.next()? {
            let revision: i64 = row.get(0)?;
            ensure!(
                revisions.insert(revision),
                "overlapping native present revision"
            );
            let record: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
            append(
                &mut result,
                scope,
                revision,
                record["at"]
                    .as_i64()
                    .context("native present operation time")?,
                record["native_present"]["claims"]
                    .as_array()
                    .context("native present claims")?,
            )?;
        }
    }
    Ok(json!(result))
}

/// Compare minimal actual source-wrapped receipts through the public history reader.
pub fn verify_vectors(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut count = 0;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let db = Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE new_tutorial_ops(revision INTEGER PRIMARY KEY,payload TEXT NOT NULL)",
        )?;
        db.execute(
            "INSERT INTO new_tutorial_ops VALUES(?,?)",
            rusqlite::params![
                case["revision"]
                    .as_i64()
                    .context("history vector revision")?,
                serde_json::to_string(&case["payload"])?
            ],
        )?;
        let actual = read(&db, case["scope"].as_i64().context("history vector scope")?)?;
        ensure!(
            actual == case["expected"],
            "{} actual source-wrapped history differs",
            case["revision"]
        );
        count += 1;
    }
    Ok(json!({"passed":true,"actual_receipts":count}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_claimed_removed_presents_become_history() {
        let before = json!({"userPresentBox":[{"presentId":10,"receiveUserId":1,"giftType":2,"objectId":2,"num":3},{"presentId":11,"receiveUserId":1,"giftType":1,"objectId":100,"num":1}]});
        let after = json!({"userPresentBox":[before["userPresentBox"][1].clone()]});
        let fields = json!({"presentIds":[11,10]}).as_object().unwrap().clone();
        let info = event(&before, &after, &fields).unwrap();
        assert_eq!(info["claims"], json!([before["userPresentBox"][0].clone()]));
        let mut result = vec![];
        append(&mut result, 1, 2, 30, info["claims"].as_array().unwrap()).unwrap();
        assert_eq!(
            json!(result),
            json!([{"id":920000000200000_i64,"userId":1,"giftType":2,"objectId":2,"num":3,"createdAt":30}])
        );
    }
    #[test]
    fn full_present_batch_fits_audit_without_messages() -> Result<()> {
        let ids: Vec<_> = (0..100).map(|i| 803_000_000_000_000_i64 + i).collect();
        let boxes:Vec<_>=ids.iter().map(|id|json!({"presentId":id,"receiveUserId":7,"giftType":2,"objectId":1,"num":3,"message":"gift".repeat(100)})).collect();
        let fields = serde_json::from_value(json!({"presentIds":ids}))?;
        let info = event(
            &json!({"userPresentBox":boxes}),
            &json!({"userPresentBox":[]}),
            &fields,
        )?;
        let mut history = Vec::new();
        append(&mut history, 7, 1, 123, info["claims"].as_array().unwrap())?;
        assert_eq!(history.len(), 100);
        assert!(serde_json::to_vec(&info)?.len() < 15000);
        assert!(info["claims"][0].get("message").is_none());
        Ok(())
    }
    #[test]
    fn foreign_or_duplicate_claims_are_refused() {
        let claims = json!([{"presentId":10,"receiveUserId":2,"giftType":2,"objectId":2,"num":3}]);
        assert!(append(&mut vec![], 1, 2, 30, claims.as_array().unwrap()).is_err());
    }
}
