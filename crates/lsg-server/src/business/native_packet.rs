//! Native response commands, daily notification shape and public cache boundary.
use super::*;
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_i64() != Some(0),
        Value::String(v) => !v.is_empty(),
        Value::Array(v) => !v.is_empty(),
        Value::Object(v) => !v.is_empty(),
    }
}
pub fn notice(rows: &Value) -> Result<Value> {
    let rows = rows.as_array().context("native daily notice array")?;
    ensure!(
        (1..=4).contains(&rows.len()),
        "bounded native daily notices"
    );
    const KEYS: &[&str] = &[
        "eventMissionId",
        "missionProgressType",
        "id",
        "message",
        "progressFrom",
        "progressTo",
        "condition",
        "dispNo",
        "banner_group",
    ];
    for row in rows {
        let object = row.as_object().context("native daily notice row")?;
        ensure!(
            object.len() == KEYS.len()
                && KEYS.iter().all(|k| object.contains_key(k))
                && row["message"].is_string(),
            "exact daily notice fields"
        );
        ensure!(
            object
                .iter()
                .filter(|(k, _)| k.as_str() != "message")
                .all(|(_, v)| v.as_i64().is_some_and(|v| (0..1_i64 << 31).contains(&v))),
            "native Int32 notice fields"
        );
        ensure!(
            row["missionProgressType"] == 4
                && row["progressFrom"].as_i64() <= row["progressTo"].as_i64()
                && row["progressTo"].as_i64() <= row["condition"].as_i64(),
            "native completed daily notice progress"
        );
    }
    Ok(
        json!({"nid":"event_mission_notify","resCode":"00","success":{"eventMissionAnnounce":rows},"fail":{}}),
    )
}
pub(super) fn validate_success(success: &Value) -> Result<()> {
    if let Some(rows) = success.get("eventMissionAnnounce").filter(|v| truthy(v)) {
        notice(rows)?;
    }
    Ok(())
}
pub fn packet(nid: Option<&str>, mut success: Value, mut tables: Value, at: i64) -> Result<Value> {
    let equip = tables["userDeck"][0]["deckInfo"]["userEquipId"]
        .as_i64()
        .unwrap_or(0);
    for (table, defaults) in [
        ("userGame", json!({"userEquipId":equip})),
        ("userQuest", json!({"isEternalOpen":false})),
        ("userFollow", json!({"createdAt":0})),
        ("userSvtGrand", json!({"equipTarget2":{},"equipTarget3":{}})),
        (
            "userSvtLeader",
            json!({"adjustAtk":0,"adjustHp":0,"appendPassiveSkill":[],"atk":0,
            "battleVoice":0,"classPassive":[],"commandCardLimitCount":0,"commandCardParam":[0,0,0,0,0],
            "commandCode":[],"dispLimitCount":0,"equipTarget1":{"addSkills":[],"userSvtId":0,"svtId":0},
            "eventSvtPoint":0,"exceedCount":0,"exp":0,"grandSvt":0,"hp":0,"iconLimitCount":0,
            "imageLimitCount":0,"imagePartsGroupInfo":[],"limitCount":0,"lv":0,"portraitLimitCount":0,
            "randomLimitCountTargets":[],"script":{},"skillId1":0,"skillId2":0,"skillId3":0,
            "skillLv1":0,"skillLv2":0,"skillLv3":0,"transformVal":0,"treasureDeviceId":0,"treasureDeviceLv":0}),
        ),
        (
            "userSvtCollection",
            json!({"maxLv":0,"maxHp":0,"maxAtk":0,"maxLimitCount":0,"createdAt":0,"updatedAt":0}),
        ),
    ] {
        if let Some(rows) = tables.get_mut(table) {
            for row in rows.as_array_mut().context("native table")? {
                let obj = row.as_object_mut().context("native row")?;
                for (k, v) in defaults.as_object().context("defaults")? {
                    if obj.get(k).is_none_or(Value::is_null) {
                        obj.insert(k.clone(), v.clone());
                    }
                }
            }
        }
    }
    for table in ["userSvt", "userSvtStorage"] {
        if let Some(cards) = tables.get_mut(table) {
            for row in cards.as_array_mut().context("card table")? {
                let starter = row["svtId"] == 800100;
                let obj = row.as_object_mut().context("card row")?;
                for key in "adjustAtk adjustHp battleVoice commandCardLimitCount commandCardLimitCount2 condVal createdAt dispLimitCount dispLimitCount2 equipTargetId1 exceedCount exp iconLimitCount iconLimitCount2 imageLimitCount imageLimitCount2 limitCount limitCountSupport limitCountSupport2 portraitLimitCount portraitLimitCount2 randomLimitCount randomLimitCount2 randomLimitCountSupport randomLimitCountSupport2 status status2 transformVal skillLv1 skillLv2 skillLv3 treasureDeviceLv1 treasureDeviceLv2 treasureDeviceLv3".split_whitespace() {
                    if obj.get(key).is_none_or(Value::is_null){
                        let level=key.starts_with("skillLv") || key.starts_with("treasureDeviceLv") && !(starter && key=="treasureDeviceLv1");
                        obj.insert(key.to_owned(),json!(i64::from(level)));
                    }
                }
            }
        }
    }
    // Legacy draws omitted empty arrays. CombineScene enumerates costumeIds
    // even on servants that have never unlocked a costume.
    for row in tables
        .get_mut("userSvtCollection")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        collection::project(row)?;
        for key in [
            "friendship",
            "friendshipRank",
            "friendshipExceedCount",
            "getNum",
            "totalGetNum",
            "maxAdjustHp",
            "maxAdjustAtk",
            "svtCommonFlag",
            "flag",
            "status",
            "voicePlayed",
            "voicePlayed2",
        ] {
            if row[key].is_null() {
                row[key] = json!(0);
            }
            ensure!(row[key].is_number(), "collection numeric {key}");
        }
        for key in ["skillLv1", "skillLv2", "skillLv3", "treasureDeviceLv1"] {
            if row[key].is_null() {
                row[key] = json!(if key == "treasureDeviceLv1" && row["svtId"] == 800100 {
                    0
                } else {
                    1
                });
            }
            ensure!(row[key].is_i64(), "collection level {key}");
        }
        for key in ["costumeIds", "tdPlayed", "releasedCostumeIds"] {
            if row[key].is_null() {
                row[key] = json!([]);
            }
            ensure!(row[key].is_array(), "collection list {key}");
        }
    }
    for table in ["userCommandCode", "userEquip"] {
        for row in tables
            .get_mut(table)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            ensure!(row.is_object(), "invalid {table} row");
            let created = row["createdAt"]
                .as_i64()
                .or_else(|| row["updatedAt"].as_i64())
                .unwrap_or(0);
            for key in ["createdAt", "updatedAt"] {
                if row[key].is_null() {
                    row[key] = json!(created);
                }
                ensure!(row[key].is_i64(), "timestamp {table}.{key}");
            }
            if table == "userCommandCode" {
                for key in ["status", "status2"] {
                    if row[key].is_null() {
                        row[key] = json!(0);
                    }
                    ensure!(row[key].is_i64(), "command code {key}");
                }
            }
        }
    }
    let announcements = success
        .as_object_mut()
        .and_then(|v| v.remove("eventMissionAnnounce"));
    let mut response = Vec::new();
    if let Some(nid) = nid {
        response.push(json!({"nid":nid,"resCode":"00","success":success,"fail":{}}));
    }
    if nid == Some("login") {
        response.push(json!({"nid":"userdata","resCode":"00","success":{},"fail":{}}));
    }
    if let Some(announcements) = announcements.filter(truthy) {
        response.push(notice(&announcements)?);
    }
    for row in tables
        .get_mut("userGame")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let object = row.as_object_mut().context("public native userGame")?;
        object.remove("syntheticTestAccount");
        object.remove("derivedTestAccount");
    }
    let mut packet =
        json!({"response":response,"cache":{"updated":{},"deleted":{},"serverTime":at}});
    packet["cache"]["replaced"] = tables;
    Ok(packet)
}

#[test]
fn collection_packet_does_not_promote_encounters_or_count_twice() -> Result<()> {
    let t = json!({"userSvtCollection":[{"svtId":11,"maxLv":5,"status":0},{"svtId":12,"maxLv":0,"status":1},{"svtId":13,"maxLv":0,"status":0,"costumeIds":[-1]}]});
    for nid in ["login", "gacha_draw"] {
        let p = packet(Some(nid), json!({}), t.clone(), 1)?;
        let c = &p["cache"]["replaced"]["userSvtCollection"];
        for (i, status, count) in [(0, 2, 1), (1, 1, 0), (2, 0, 0)] {
            assert_eq!(c[i]["status"], status);
            assert_eq!(c[i]["getNum"], count);
            assert_eq!(c[i]["totalGetNum"], count);
        }
    }
    assert_eq!(t["userSvtCollection"][0]["status"], 0);
    Ok(())
}

#[test]
fn legacy_collection_lists_are_safe_in_full_and_partial_packets() -> Result<()> {
    let tables = json!({"userSvtCollection":[{"svtId":501100},{"svtId":203400,"costumeIds":null},{"svtId":800100,"costumeIds":[-7,9],"tdPlayed":[1]}]});
    for nid in ["login", "gacha_draw"] {
        let data = packet(Some(nid), json!({}), tables.clone(), 0)?;
        let rows = &data["cache"]["replaced"]["userSvtCollection"];
        assert_eq!(rows[0]["costumeIds"], json!([]));
        assert_eq!(rows[1]["costumeIds"], json!([]));
        assert_eq!(rows[2]["costumeIds"], json!([-7, 9]));
        assert_eq!(rows[2]["tdPlayed"], json!([1]));
        assert_eq!(rows[0]["friendshipRank"], 0);
        assert_eq!(rows[2]["treasureDeviceLv1"], 0);
    }
    assert!(tables["userSvtCollection"][0].get("costumeIds").is_none());
    Ok(())
}
pub fn registration(scope: u64, native_key: &str, native_secret: &str, at: i64) -> Result<Value> {
    ensure!(
        scope > 0
            && at > 0
            && [native_key, native_secret]
                .iter()
                .all(|v| !v.is_empty() && v.chars().count() <= 4096),
        "source-bound registration identity/time"
    );
    packet(
        Some("regist_account"),
        json!({"userId":scope.to_string(),"authKey":native_key,"secretKey":native_secret}),
        json!({}),
        at,
    )
}
pub(super) fn verify_daily_delivery(payload: &Value, expected_count: usize) -> Result<Value> {
    let responses = payload["response"]
        .as_array()
        .context("native response list")?;
    let notifications: Vec<_> = responses
        .iter()
        .filter(|r| r["nid"] == "event_mission_notify")
        .collect();
    ensure!(
        notifications.len() == 1
            && responses
                .first()
                .is_some_and(|r| r["success"].get("eventMissionAnnounce").is_none()),
        "native daily notice is a separate response command"
    );
    let rows = &notifications[0]["success"]["eventMissionAnnounce"];
    ensure!(
        rows.as_array().is_some_and(|r| r.len() == expected_count)
            && *notifications[0] == notice(rows)?,
        "native daily source command shape differs"
    );
    Ok(
        json!({"separate_command":true,"announcements":expected_count,"primary_success_clean":true,"golden_command_schema":true}),
    )
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut cases = Vec::new();
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let row: Value = serde_json::from_str(&line?)?;
        let at = row["at"].as_i64().context("packet vector time")?;
        let result = if row["kind"] == "registration" {
            registration(
                row["scope"].as_u64().context("packet registration scope")?,
                row["key"].as_str().context("synthetic key")?,
                row["secret"].as_str().context("synthetic secret")?,
                at,
            )
        } else {
            packet(
                row["nid"].as_str(),
                row["success"].clone(),
                row["tables"].clone(),
                at,
            )
        };
        if row["rejected"] == true {
            ensure!(result.is_err(), "{} packet must reject", row["label"]);
        } else {
            let actual = result?;
            ensure!(
                actual == row["expected"],
                "{} native packet differs: {}",
                row["label"],
                first_difference(&actual, &row["expected"], "$").unwrap_or_default()
            );
        }
        cases.push(json!({"path":row["path"],"label":row["label"],"passed":true,"rejected":row["rejected"]==true}));
    }
    Ok(json!({"passed":true,"cases":cases}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;
    #[tokio::test]
    async fn native_present_list_delivers_no_command_and_full_public_cache() -> Result<()> {
        let root = tempfile::tempdir()?;
        let config = super::super::tests::fixture(root.path())?;
        let app = router(&config)?;
        let db = lsg_store::readonly(&config.business.slots[0].hot)?;
        let identity: Identity =
            serde_json::from_str(&metadata(&db, "a23:identity")?.context("packet identity")?)?;
        let before = lsg_store::state(&db)?;
        let revision_before = revision(&db)?;
        let mut fields = BTreeMap::from([
            ("userId".to_owned(), identity.user_id.to_string()),
            ("authKey".to_owned(), identity.auth_key.clone()),
        ]);
        fields.insert(
            "authCode".into(),
            auth::auth_code(&fields, &identity.secret_key)?,
        );
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/present/list")
                    .body(axum::body::Body::from(auth::encode_form(&fields)))?,
            )
            .await?;
        ensure!(
            response.status() == StatusCode::OK,
            "native present list response"
        );
        let payload: Value = serde_json::from_slice(
            &axum::body::to_bytes(response.into_body(), 16 * 1024 * 1024).await?,
        )?;
        ensure!(
            payload["response"] == json!([]),
            "native present list has no response command"
        );
        // A full cache must agree with /mission/list even if the stored rows
        // predate a claim. The read must still leave those stored rows intact.
        let at = payload["cache"]["serverTime"]
            .as_i64()
            .context("server time")?;
        let master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
        let counters = db
            .prepare("SELECT k,v FROM counters")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<BTreeMap<String, i64>>>()?;
        let mut expected = mission::Policy::load(&master)?.project(&before, &counters, at)?;
        periodic::weekly_project(&mut expected, &counters, at)?;
        let equip = expected["userDeck"][0]["deckInfo"]["userEquipId"]
            .as_i64()
            .unwrap_or(0);
        for row in rows_mut(&mut expected, "userGame")? {
            if row["userEquipId"].is_null() {
                row["userEquipId"] = json!(equip);
            }
            row.as_object_mut()
                .context("public game")?
                .remove("syntheticTestAccount");
            row.as_object_mut()
                .context("public game")?
                .remove("derivedTestAccount");
        }
        ensure!(
            payload["cache"]["replaced"] == expected,
            "native present list must deliver the complete public snapshot"
        );
        ensure!(
            lsg_store::state(&db)? == before && revision(&db)? == revision_before,
            "present list read must not write"
        );
        Ok(())
    }
}
