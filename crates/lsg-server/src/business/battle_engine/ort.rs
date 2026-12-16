//! Personal ORT depletion follows owned servant master IDs across copies.
use super::*;

fn n(row: &Value, k: &str) -> Result<i64> {
    row[k].as_i64().with_context(|| format!("ORT integer {k}"))
}
fn hash(row: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(row)?))
}
fn positive_id(v: &Value) -> bool {
    v.as_i64()
        .is_some_and(|id| (1..=i32::MAX as i64).contains(&id))
}
fn dictionary_key(key: &str) -> bool {
    key.parse::<u64>()
        .is_ok_and(|id| id > 0 && id.to_string() == key)
}
fn state<'a>(tables: &'a Value, definition: &Value) -> Result<&'a Value> {
    let mut matches = rows(tables, "userEventDataLost")?
        .iter()
        .filter(|row| row["dataLostBattleId"] == definition["id"]);
    let Some(row) = matches.next() else {
        return Ok(&Value::Null);
    };
    ensure!(
        matches.next().is_none()
            && row.as_object().is_some_and(|o| o.len() == 7)
            && row["userId"] == tables["userGame"][0]["userId"]
            && row["eventId"] == definition["eventId"]
            && n(row, "createdAt")? >= 0
            && n(row, "updatedAt")? >= 0,
        "ORT row ownership or schema"
    );
    for (key, values) in row["dataLostSvtInfo"].as_object().context("ORT losses")? {
        ensure!(
            dictionary_key(key)
                && values
                    .as_array()
                    .is_some_and(|ids| ids.iter().all(positive_id)),
            "ORT loss group"
        );
    }
    for (key, count) in row["restartSvtInfo"].as_object().context("ORT retries")? {
        ensure!(
            dictionary_key(key) && count.as_u64().is_some_and(|v| v <= i32::MAX as u64),
            "ORT remaining retries"
        );
    }
    Ok(row)
}
fn lost(row: &Value, sid: i64) -> bool {
    row["dataLostSvtInfo"].as_object().is_some_and(|groups| {
        groups
            .values()
            .any(|v| v.as_array().is_some_and(|ids| ids.contains(&json!(sid))))
    })
}
fn actor(t: &Value, id: i64) -> Result<&Value> {
    let mut found = rows(t, "userSvt")?.iter().filter(|r| r["id"] == id);
    let row = found.next().context("ORT actor missing")?;
    ensure!(found.next().is_none(), "duplicate ORT actor");
    Ok(row)
}

pub(super) fn freeze(
    master: &Value,
    tables: &Value,
    battle: &Value,
    entry: &Value,
    model: &battle_extended::Model,
) -> Result<Option<Value>> {
    let Some(raw) = entry["phase"]["script"].get("dataLostBattleId") else {
        return Ok(None);
    };
    let ident = raw
        .as_i64()
        .and_then(|i| i32::try_from(i).ok())
        .context("ORT declaration")?;
    if ident < 0 {
        return Ok(None);
    }
    let (q, p) = model.key()?;
    let mut definitions = rows(master, "mstEventDataLostBattle")?
        .iter()
        .filter(|r| r["id"] == ident);
    let definition = definitions.next().context("ORT formal configuration")?;
    let scope = n(&tables["userGame"][0], "userId")?;
    ensure!(
        definitions.next().is_none()
            && quest_war::war(master, q)? == Some(n(definition, "warId")?)
            && battle["userId"] == scope
            && battle["questId"] == q
            && battle["questPhase"] == p,
        "ORT source or owner mismatch"
    );
    let row = state(tables, definition)?;
    let mut restricted = false;
    for d in rows(&model.source["formation"], "definitions")?
        .iter()
        .filter(|r| r["type"] == 17)
    {
        ensure!(
            d["targetVals"] == json!([ident]),
            "ORT restriction targets another battle"
        );
        restricted = true;
    }
    let info = &battle["battleInfo"];
    let mut ids = BTreeSet::new();
    let mut bindings = Vec::new();
    for slot in rows(&info["myDeck"], "svts")? {
        let uid = n(slot, "uniqueId")?;
        let aid = n(slot, "userSvtId")?;
        ensure!(
            positive_id(&slot["uniqueId"]) && ids.insert(uid) && aid > 0,
            "ORT player identities"
        );
        let sid = n(actor(info, aid)?, "svtId")?;
        let (domain, pin) = if slot["isFollowerSvt"].as_bool().context("ORT actor role")? {
            ("non-owned-support-or-npc", None)
        } else {
            let owned = actor(tables, aid)?;
            ensure!(
                owned["userId"] == scope && owned["svtId"] == sid,
                "ORT ownership changed"
            );
            ensure!(
                !restricted
                    || !lost(row, sid)
                    || row["restartSvtInfo"][sid.to_string()]
                        .as_i64()
                        .is_some_and(|v| v > 0),
                "ORT servant depleted"
            );
            ("owned", Some(hash(owned)?))
        };
        bindings.push(json!({"unique_id":uid,"actor_id":aid,"master_id":sid,"domain":domain,"owned_source_sha256":pin}));
    }
    let mut policy = json!({"version":"offline-c3-personal-ort-depletion-v1","key":[q,p],"battle_id":battle["id"],"scope":scope,"source_sha256":entry["definition"]["source_sha"],"definition":definition,"bindings":bindings,"before_row_sha256":hash(row)?,"retry_policy":"formal-allowance-on-first-loss; decrement-on-subsequent-distinct-battle-loss","non_owned_policy":"preserve-report-without-charging-current-account","private_server_transition_claimed":false});
    policy["sha256"] = json!(hash(&policy)?);
    Ok(Some(policy))
}

fn record(tables: &mut Value, policy: &Value, ids: &[Value], at: i64) -> Result<()> {
    ensure!(
        ids.len() <= 256 && ids.iter().all(positive_id),
        "invalid ORT loss report"
    );
    let definition = &policy["definition"];
    let retries = rows(definition, "restartCount")?;
    let masters = rows(definition, "restartSvtIds")?;
    ensure!(masters.len() == retries.len(), "ORT retry array lengths");
    let mut allowed = BTreeMap::new();
    for (sid, count) in masters.iter().zip(retries) {
        let value = count
            .as_i64()
            .filter(|v| *v >= 0)
            .context("ORT retry allowance")?;
        ensure!(
            allowed
                .insert(sid.as_i64().context("ORT retry master")?, value)
                .is_none(),
            "duplicate ORT allowance"
        );
    }
    let mut row = state(tables, definition)?.clone();
    let create = row.is_null();
    if create {
        row = json!({"userId":policy["scope"],"dataLostBattleId":definition["id"],"eventId":definition["eventId"],"dataLostSvtInfo":{},"restartSvtInfo":{},"createdAt":at,"updatedAt":at});
    }
    let bucket = policy["key"][0].to_string();
    let mut seen = BTreeSet::new();
    for uid in ids {
        let binding = rows(policy, "bindings")?
            .iter()
            .find(|b| b["unique_id"] == *uid)
            .context("unbound ORT player")?;
        if binding["domain"] != "owned" || !seen.insert(n(binding, "actor_id")?) {
            continue;
        }
        let sid = n(binding, "master_id")?;
        if let Some(first) = allowed.get(&sid) {
            let remaining = row["restartSvtInfo"][sid.to_string()].as_i64().unwrap_or(0);
            row["restartSvtInfo"][sid.to_string()] = json!(if lost(&row, sid) {
                (remaining - 1).max(0)
            } else {
                *first
            });
        }
        let group = &mut row["dataLostSvtInfo"][&bucket];
        if group.is_null() {
            *group = json!([]);
        }
        let values = group.as_array_mut().context("ORT loss bucket")?;
        if !values.contains(&json!(sid)) {
            values.push(json!(sid));
        }
    }
    if !seen.is_empty() {
        row["updatedAt"] = json!(at);
        let saved = rows_mut(tables, "userEventDataLost")?;
        if create {
            saved.push(row)
        } else {
            *saved
                .iter_mut()
                .find(|r| r["dataLostBattleId"] == definition["id"])
                .context("ORT state disappeared")? = row;
        }
    }
    Ok(())
}

impl Engine {
    pub(in crate::business) fn retire(
        &self,
        master: &Value,
        tables: &mut Value,
        request: Settlement<'_>,
    ) -> Result<Value> {
        let mut battle = tables["battle"][0].clone();
        let q = n(&battle, "questId")?;
        let p = n(&battle, "questPhase")?;
        if let Some(binding) = self.branch(
            master,
            q,
            p,
            request.receipt["enemy_select"].as_i64().unwrap_or(0),
            battle["questSelect"].as_i64().unwrap_or(0),
        )? {
            battle["questId"] = json!(binding.child);
        }
        self.settle_ort(master, tables, &battle, &request)?;
        let mut success = self.finish_without_rewards(tables, request.report)?;
        if let Some(index) = request.receipt.get("recommendSupportIdx") {
            success["recommendSupportIdx"] = index.clone();
        }
        Ok(success)
    }
    pub(super) fn settle_ort(
        &self,
        master: &Value,
        tables: &mut Value,
        battle: &Value,
        request: &Settlement<'_>,
    ) -> Result<()> {
        let variant = request.receipt["enemy_select"].as_i64().unwrap_or(0);
        let (q, p) = (n(battle, "questId")?, n(battle, "questPhase")?);
        let Some(model) = self
            .runtime
            .extended(q, p, variant)
            .filter(|m| m.source["group"] == "post-russia")
        else {
            return Ok(());
        };
        let entry = self.runtime.encounter("post-russia", q, p, variant)?;
        let expected = freeze(master, tables, battle, entry, model)?;
        ensure!(
            expected.as_ref() == request.receipt.get("ort"),
            "ORT frozen identity or state changed"
        );
        if let Some(policy) = expected {
            record(
                tables,
                &policy,
                rows(request.report, "dataLostUniqueIds")?,
                request.at,
            )?;
        } else {
            ensure!(
                request
                    .report
                    .get("dataLostUniqueIds")
                    .is_none_or(|ids| ids == &json!([])),
                "ORT report outside declared battle"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn owned_losses_are_charged_once_per_battle() -> Result<()> {
        let mut tables = json!({"userGame":[{"userId":7}],"userEventDataLost":[],"userSvt":[{"id":33,"svtId":42}]});
        let policy = json!({"key":[88,1],"scope":7,"definition":{"eventId":9,"id":2,"restartSvtIds":[42],"restartCount":[2]},
            "bindings":[{"unique_id":1,"domain":"owned","actor_id":33,"master_id":42},{"unique_id":2,"domain":"non-owned-support-or-npc","actor_id":35,"master_id":42}]});
        let original = tables.clone();
        record(&mut tables, &policy, &[json!(2)], 1)?;
        assert_eq!(tables, original);
        assert!(record(&mut tables, &policy, &[json!(1), json!(9)], 2).is_err());
        assert_eq!(tables, original);
        for (at, remaining) in [(3, 2), (4, 1), (5, 0)] {
            record(&mut tables, &policy, &[json!(1), json!(2), json!(1)], at)?;
            let row = &tables["userEventDataLost"][0];
            assert_eq!(row["restartSvtInfo"]["42"], remaining);
            assert_eq!(row["dataLostSvtInfo"]["88"], json!([42]));
            assert_eq!(row["createdAt"], 3);
            assert_eq!(row["updatedAt"], at);
            assert_eq!(tables["userSvt"], original["userSvt"]);
        }
        Ok(())
    }
}
