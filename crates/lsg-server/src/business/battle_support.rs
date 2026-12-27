//! Request-time support freezing and native follower cache projection.
use super::*;
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("support integer {k}"))
}
fn hash(v: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(v)?))
}
fn seal(mut value: Value) -> Result<Value> {
    value["sha256"] = json!(hash(&value)?);
    Ok(value)
}
fn valid(value: &Value) -> Result<()> {
    ensure!(
        value["sha256"] == digest(&lsg_crypto_codec::json_encode_without(value, "sha256")?),
        "frozen support digest differs"
    );
    Ok(())
}
pub(super) fn key(id: i64) -> String {
    format!("a23:battle:{id}:support")
}
pub(super) fn validate_request(selection: &Value, fields: &Fields) -> Result<()> {
    valid(selection)?;
    let kind = n(selection, "follower_type")?;
    let matches = match kind {
        3 | 4 => {
            selection["wrapper"]["id"] == fields["followerId"] && fields["followerType"] == kind
        }
        1 | 2
            if selection
                .get("recommendation")
                .is_some_and(|v| !v.is_null()) =>
        {
            selection["scope"] == fields["followerId"]
                && fields["followerClassId"] == 0
                && fields["followerSupportDeckId"] == 0
                && fields["recommendSupportIdx"] == selection["recommendation"]["idx"]
                && fields["followerType"] == selection["request_follower_type"]
        }
        1 | 2 => {
            selection["scope"] == fields["followerId"]
                && fields["followerType"] == kind
                && fields["followerClassId"] == selection["leader"]["classId"]
                && fields["followerSupportDeckId"] == selection["leader"]["supportDeckId"]
        }
        _ => false,
    };
    ensure!(
        matches,
        "support selection does not match the submitted request"
    );
    Ok(())
}
pub(super) fn pack(selection: &Value, battle: &Value) -> Result<String> {
    valid(selection)?;
    let (_, binding) = command_spells::setup_binding(battle)?;
    // NPC combat actors and every binding are already in the sealed battle.
    // Their borrower inventory is used only at entry and has no public cache.
    // Retaining that complete inventory per completed sortie bloats hot state.
    let compact;
    let stored = if matches!(selection["follower_type"].as_i64(), Some(3 | 4)) {
        compact = seal(
            json!({"follower_type":selection["follower_type"],"source_selection_sha256":selection["sha256"],"projection_policy":"npc-no-public-follower-cache-v1"}),
        )?;
        &compact
    } else {
        selection
    };
    let body = json!({"selection":stored,"battle":{"id":battle["id"],"userId":battle["userId"],"battleInfo":{"myDeck":battle["battleInfo"]["myDeck"]}},"setup_sha256":binding});
    let bytes = lsg_crypto_codec::json_encode(&body)?;
    let compressed = lsg_crypto_codec::zlib(&bytes)?;
    let header = json!({"follower_type":selection["follower_type"],"battle_id":battle["id"],"user_id":battle["userId"],"setup_sha256":body["setup_sha256"],"body_sha256":digest(&bytes),"data_sha256":digest(&compressed)});
    Ok(serde_json::to_string(
        &json!({"codec":"zlib-json-v2","header_sha256":hash(&header)?,"header":header,"data":STANDARD.encode(compressed)}),
    )?)
}
fn decode_snapshot(
    encoded: &str,
    id: i64,
    scope: u64,
    binding: &str,
    public_only: bool,
) -> Result<Option<Value>> {
    let envelope: Value = serde_json::from_str(encoded)?;
    ensure!(
        envelope["codec"] == "zlib-json-v1" || envelope["codec"] == "zlib-json-v2",
        "support snapshot codec"
    );
    let compressed =
        STANDARD.decode(envelope["data"].as_str().context("support snapshot data")?)?;
    if envelope["codec"] == "zlib-json-v2" {
        let header = &envelope["header"];
        ensure!(
            envelope["header_sha256"] == hash(header)?
                && header["data_sha256"] == digest(&compressed)
                && header["battle_id"] == id
                && header["user_id"] == scope
                && header["setup_sha256"] == binding,
            "support snapshot header seal differs"
        );
        if public_only && matches!(header["follower_type"].as_i64(), Some(3 | 4)) {
            return Ok(None);
        }
    }
    let body: Value = serde_json::from_slice(&lsg_crypto_codec::unzlib(&compressed)?)?;
    let expected = if envelope["codec"] == "zlib-json-v2" {
        ensure!(
            body["selection"]["follower_type"] == envelope["header"]["follower_type"],
            "support header type differs"
        );
        &envelope["header"]["body_sha256"]
    } else {
        &envelope["sha256"]
    };
    ensure!(
        *expected == hash(&body)?
            && body["battle"]["id"] == id
            && body["battle"]["userId"] == scope
            && body["setup_sha256"] == binding,
        "support snapshot seal or owner differs"
    );
    valid(&body["selection"])?;
    Ok(Some(body))
}
pub(super) fn unpack(encoded: &str, id: i64, scope: u64, binding: &str) -> Result<Value> {
    decode_snapshot(encoded, id, scope, binding, false)?.context("support snapshot body")
}
pub(super) fn projection(
    master: &Value,
    frozen: &Value,
    at: i64,
) -> Result<Option<(Value, String)>> {
    let selection = &frozen["selection"];
    cache(master, selection, &frozen["battle"], at)?
        .map(|selected| {
            let code = selection["tables"]["userGame"][0]["friendCode"]
                .as_str()
                .context("frozen public friend code")?;
            Ok((selected, canonical_code(code)?))
        })
        .transpose()
}
pub(super) fn stored_projection(
    master: &Value,
    slot: &Slot,
    id: i64,
    at: i64,
) -> Result<Option<(Value, String)>> {
    let Some(encoded) = metadata(&slot.hot, &key(id))? else {
        return Ok(None);
    };
    let binding =
        metadata(&slot.hot, &format!("a23:battle:{id}:setup"))?.context("support setup binding")?;
    let Some(body) = decode_snapshot(&encoded, id, slot.identity.user_id, &binding, true)? else {
        return Ok(None);
    };
    projection(master, &body, at)
}
pub(super) fn allowed(master: &Value, q: i64, p: i64, boosted: bool) -> Result<bool> {
    ensure!(
        boosted || q == quest_catalog::source(q),
        "welfare support requires boosted economy"
    );
    let q = quest_catalog::source(q);
    let quests: Vec<_> = rows(master, "mstQuest")?
        .iter()
        .filter(|r| r["id"] == q)
        .collect();
    let phases: Vec<_> = rows(master, "mstQuestPhase")?
        .iter()
        .filter(|r| r["questId"] == q && r["phase"] == p)
        .collect();
    let details: Vec<_> = master["mstQuestPhaseDetail"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["questId"] == q && r["phase"] == p)
        .collect();
    ensure!(
        quests.len() == 1 && phases.len() == 1 && details.len() <= 1,
        "ambiguous support phase permission"
    );
    Ok(historical::ordinary_support(
        master,
        q,
        p,
        phases[0]["isNpcOnly"] != false,
        n(details.first().copied().unwrap_or(quests[0]), "flag")?,
    ))
}
pub(super) fn select(
    master: &Value,
    slots: &[Slot],
    index: usize,
    fields: &Fields,
    at: i64,
    boosted: bool,
) -> Result<Option<Value>> {
    let kind = number(fields, "followerType")?;
    let requested = number(fields, "followerId")?;
    let tables = &slots[index].tables;
    let scope = slots[index].identity.user_id;
    if [3, 4].contains(&kind) {
        ensure!(
            boosted
                || number(fields, "questId")? == quest_catalog::source(number(fields, "questId")?),
            "unknown welfare support quest"
        );
        // A master NPC ID can never be a generated guest (the menu checks
        // collisions). Its availability is independent of local player profiles.
        let (menu_slots, borrower) = if rows(master, "npcFollower")?
            .iter()
            .any(|row| row["id"] == requested)
        {
            (std::slice::from_ref(&slots[index]), 0)
        } else {
            (slots, index)
        };
        // This internal lookup uses the menu contract, not the full setup form.
        let menu = serde_json::from_value(json!({
            "questId":number(fields,"questId")?,
            "questPhase":number(fields,"questPhase")?,
            "refresh":false
        }))?;
        let packet = social::read(master, menu_slots, borrower, "/follower/list", &menu, at)?;
        let cache = &packet["cache"]["updated"];
        let wrappers: Vec<_> = rows(cache, "npcFollower")?
            .iter()
            .filter(|r| r["id"] == requested)
            .collect();
        ensure!(
            wrappers.len() == 1
                && number(fields, "followerClassId")? == 0
                && number(fields, "followerSupportDeckId")? == 0,
            "selected NPC unavailable for this quest"
        );
        let original = wrappers[0];
        let definitions = rows(cache, "npcSvtFollower")?;
        let definition = definitions
            .iter()
            .find(|r| r["id"] == original["leaderSvtId"])
            .context("selected NPC definition")?;
        ensure!(
            kind == if n(definition, "flag")? & 4 != 0 {
                4
            } else {
                3
            },
            "selected NPC treasure-device type differs"
        );
        let mut wrapper = original.clone();
        wrapper["questPhase"] = json!(number(fields, "questPhase")?);
        let fallback = !master["npcFollower"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["id"] == requested);
        return Ok(Some(seal(
            json!({"offline_rule":if fallback{"offline-fallback-guest-npc"}else{"offline-local-friends-support-v1"},"follower_type":kind,"wrapper":wrapper,"original_wrapper":original,"actor_policy":"native-npc-support-v2","name_policy":"native-menu-offline-form-name-v1","borrower_tables":tables,"definitions":definitions,"equipment":cache["npcSvtEquip"]}),
        )?));
    }
    let recommended =
        requested > 0 && number(fields, "followerSupportDeckId")? == 0 && [0, 1, 2].contains(&kind);
    if recommended
        && kind == 0
        && event_party::history::load(
            master,
            tables,
            (number(fields, "questId")?, number(fields, "questPhase")?),
            at,
        )?
        .is_some_and(|h| h.matches_guest_hint(fields))
    {
        return Ok(None);
    }
    if ![1, 2].contains(&kind) && !recommended {
        return Ok(None);
    }
    let q = number(fields, "questId")?;
    let p = number(fields, "questPhase")?;
    ensure!(
        allowed(master, q, p, boosted)?,
        "saved phase does not allow ordinary local support"
    );
    let others: Vec<_> = slots
        .iter()
        .filter(|s| s.identity.user_id != scope && s.identity.user_id == requested as u64)
        .collect();
    ensure!(others.len() == 1, "selected local support account missing");
    let other = others[0];
    let mut friends = BTreeSet::new();
    for row in tables["tblFriend"].as_array().into_iter().flatten() {
        ensure!(
            row["userId"] == scope || row["friendId"] == scope,
            "foreign friendship in local account"
        );
        if row["status"] == 3 {
            friends.insert(if row["userId"] == scope {
                n(row, "friendId")?
            } else {
                n(row, "userId")?
            });
        }
    }
    let actual = if friends.contains(&requested) { 1 } else { 2 };
    ensure!(
        kind == actual || recommended && kind == 0 && actual == 2,
        "selected friendship type changed"
    );
    let (leader, recommendation) = if recommended {
        let mappings: Vec<_> = rows(master, "mstRecommendSupportQuest")?
            .iter()
            .filter(|r| r["questId"] == q && r["questPhase"] == p)
            .collect();
        ensure!(mappings.len() <= 1, "duplicate recommendation mapping");
        let key = mappings
            .first()
            .filter(|r| r["baseQuestId"].as_i64().is_some_and(|v| v > 0))
            .map_or((q, p), |r| {
                (
                    r["baseQuestId"].as_i64().unwrap_or(0),
                    r["baseQuestPhase"].as_i64().unwrap_or(0),
                )
            });
        let records: Vec<_> = other.tables["userRecommendSupport"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["idx"].as_i64() == Some(number(fields, "recommendSupportIdx").unwrap_or(-1))
                    && r["questId"] == key.0
                    && r["questPhase"] == key.1
            })
            .collect();
        ensure!(
            records.len() == 1 && number(fields, "followerClassId")? == 0,
            "selected recommendation missing"
        );
        (
            records[0]["userSvtLeaderInfo"].clone(),
            Some(records[0].clone()),
        )
    } else {
        let leaders: Vec<_> = other.tables["userSvtLeader"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["classId"].as_i64() == Some(number(fields, "followerClassId").unwrap_or(-1))
                    && r["supportDeckId"].as_i64()
                        == Some(number(fields, "followerSupportDeckId").unwrap_or(-1))
                    && r["userSvtId"].as_i64().is_some_and(|v| v != 0)
            })
            .collect();
        ensure!(leaders.len() == 1, "selected local support slot missing");
        (leaders[0].clone(), None)
    };
    let mut value = json!({"offline_rule":"offline-local-friends-support-v1","scope":requested,"revision":revision(&other.hot)?,"profile_policy":"request-time-v1","follower_type":actual,"leader":leader,"tables":other.tables});
    if let Some(row) = recommendation {
        value["recommendation"] = row;
        value["request_follower_type"] = json!(kind);
    }
    Ok(Some(seal(value)?))
}
pub(super) fn cache(
    master: &Value,
    selection: &Value,
    battle: &Value,
    at: i64,
) -> Result<Option<Value>> {
    valid(selection)?;
    if !matches!(selection["follower_type"].as_i64(), Some(1 | 2)) {
        return Ok(None);
    }
    let mut profile = social::profile(master, &selection["tables"], at)?;
    profile
        .as_object_mut()
        .context("selected follower profile")?
        .remove("friendCode");
    if let Some(rec) = selection.get("recommendation") {
        let index = rec["idx"].clone();
        let row = rows(&profile, "userRecommendSupportHash")?
            .iter()
            .find(|r| r["idx"] == index)
            .context("selected public recommendation")?;
        let mut row = row.clone();
        if row.get("useStatus").is_none() {
            row["useStatus"] = json!(0);
        }
        profile["userSvtLeaderHash"] = json!([row["userSvtLeaderInfo"]]);
        profile["eventUserSvtLeaderHash"] = json!([row["userSvtLeaderInfo"]]);
        profile["userRecommendSupportHash"] = json!([row]);
    }
    for (key, value) in [
        ("type", selection["follower_type"].clone()),
        ("npcFollowerSvtId", json!(0)),
        ("npcInitIdx", json!(0)),
        ("isMySvtOrNpc", json!(false)),
        ("isFixedNpc", json!(false)),
        ("imageSvtId", json!(0)),
    ] {
        profile[key] = value;
    }
    let slot = rows(&battle["battleInfo"]["myDeck"], "svts")?
        .iter()
        .find(|s| s["isFollowerSvt"] == true && s["npcSvtId"].as_i64().unwrap_or(0) == 0)
        .context("frozen support slot missing")?;
    let chosen = &selection["leader"];
    let mut matched = false;
    for name in ["userSvtLeaderHash", "eventUserSvtLeaderHash"] {
        for leader in rows_mut(&mut profile, name)? {
            if leader["supportDeckId"] != chosen["supportDeckId"]
                || leader["classId"] != chosen["classId"]
            {
                continue;
            }
            leader["userSvtId"] = slot["userSvtId"].clone();
            matched = true;
            if leader["equipTarget1"]["userSvtId"]
                .as_i64()
                .is_some_and(|v| v != 0)
            {
                leader["equipTarget1"]["userSvtId"] = rows(slot, "userSvtEquipIds")?
                    .first()
                    .context("selected support equipment ID")?
                    .clone();
            }
        }
    }
    ensure!(matched, "selected support deck not publicly configured");
    Ok(Some(
        json!([{"userId":battle["userId"],"isDelete":false,"expireAt":at+300,"followerInfo":[profile]}]),
    ))
}
pub(super) fn project(payload: &mut Value, selected: &Value, code: &str) -> Result<()> {
    let mut profiles = Vec::new();
    for wrapper in selected.as_array().context("selected follower wrappers")? {
        for row in rows(wrapper, "followerInfo")? {
            let mut row = row.clone();
            let object = row.as_object_mut().context("other-user profile")?;
            for key in [
                "type",
                "npcFollowerSvtId",
                "npcInitIdx",
                "isMySvtOrNpc",
                "isFixedNpc",
                "imageSvtId",
            ] {
                object.remove(key);
            }
            row["friendCode"] = json!(code);
            for name in [
                "userSvtLeaderHash",
                "eventUserSvtLeaderHash",
                "userSvtGrandHash",
            ] {
                rows(&row, name)?;
            }
            profiles.push(row);
        }
    }
    payload["cache"]["updated"]["userFollower"] = selected.clone();
    payload["cache"]["replaced"]["otherUserGame"] = json!(profiles);
    if let Some(map) = payload["cache"]["updated"].as_object_mut() {
        map.remove("otherUserGame");
    }
    if let Some(map) = payload["cache"]["replaced"].as_object_mut() {
        map.remove("userFollower");
    }
    Ok(())
}

fn campaign(master: &Value, tables: &Value, svt: i64, at: i64, q: i64, p: i64) -> Result<Value> {
    let associations: Vec<_> = rows(master, "mstEventQuest")?
        .iter()
        .filter(|r| {
            (r["questId"] == 0 && r["phase"] == 0)
                || r["questId"] == q && (r["phase"] == 0 || r["phase"] == p)
        })
        .collect();
    let mut ordered = associations.clone();
    ordered.sort_by_key(|r| r["isExcepted"].as_bool().unwrap_or(false));
    let mut enabled = BTreeSet::new();
    for row in ordered {
        let id = n(row, "eventId")?;
        if row["isExcepted"] == true {
            enabled.remove(&id);
        } else {
            enabled.insert(id);
        }
    }
    let mut active = Vec::new();
    for row in rows(master, "mstEventCampaign")? {
        if row["target"] != 24 || !enabled.contains(&n(row, "eventId")?) {
            continue;
        }
        let event = rows(master, "mstEvent")?
            .iter()
            .rev()
            .find(|e| e["id"] == row["eventId"])
            .context("FP campaign event")?;
        if event["type"] != 7 {
            continue;
        }
        ensure!(
            event["openType"] == 1 && event["openHours"] == 0 && event["intervalHours"] == 0,
            "unsupported FP event schedule"
        );
        let personal = tables["userEvent"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|e| e["eventId"] == row["eventId"]);
        ensure!(
            personal.and_then(|e| e["flag"].as_i64()).unwrap_or(0) & 2 == 0,
            "purchased FP event requires opening proof"
        );
        if n(event, "startedAt")? <= at && at < n(event, "finishedAt")? {
            active.push(row);
        }
    }
    let mut selected = Vec::new();
    let mut grouped: Vec<(i64, &Value)> = Vec::new();
    for row in &active {
        let group = n(row, "groupId")?;
        if group == 0 {
            selected.push(*row);
            continue;
        }
        if let Some((_, old)) = grouped.iter_mut().find(|(id, _)| *id == group) {
            if n(row, "priority")? > n(old, "priority")? {
                *old = row;
            }
        } else {
            grouped.push((group, row));
        }
    }
    selected.extend(grouped.into_iter().map(|(_, row)| row));
    let specific: Vec<_> = selected
        .iter()
        .copied()
        .filter(|r| {
            r["targetIds"]
                .as_array()
                .is_some_and(|v| v.contains(&json!(svt)))
        })
        .collect();
    let candidates: Vec<_> = if specific.is_empty() {
        selected
            .into_iter()
            .filter(|r| r["targetIds"].as_array().is_some_and(Vec::is_empty))
            .collect()
    } else {
        specific
    };
    let mut winner: Option<&Value> = None;
    for row in candidates {
        if winner.is_none_or(|old| row["idx"].as_i64() > old["idx"].as_i64()) {
            winner = Some(row);
        }
    }
    if let Some(row) = winner {
        ensure!(
            row["calcType"] == 2 && row["script"].as_object().is_some_and(Map::is_empty),
            "unsupported FP campaign arithmetic"
        );
    }
    let multiplier = winner
        .and_then(|r| r["value"].as_i64())
        .filter(|v| *v > 0)
        .unwrap_or(1000);
    Ok(
        json!({"offline_rule":"offline-local-friends-support-v1","native_target":24,"svt_id":svt,"at":at,"multiplier":multiplier,"scale":1000,"winner":winner,"active_sources_sha256":hash(&json!(active))?,"quest_id":q,"phase":p,"associations_sha256":hash(&json!(associations))?,"selection":"highest-priority-per-nonzero-group; highest-idx-specific-before-global"}),
    )
}

pub(super) fn award(
    master: &Value,
    tables: &mut Value,
    battle: &Value,
    sources: &[Value],
    at: i64,
) -> Result<Value> {
    let kind = n(battle, "followerType")?;
    let base = match kind {
        1 => 25,
        2 => 10,
        3 | 4 => rows(master, "mstConstant")?
            .iter()
            .find(|r| r["name"] == "NPC_FRIEND_POINT")
            .and_then(|r| r["value"].as_i64())
            .context("NPC FP constant")?,
        _ => bail!("FP requires selected support"),
    };
    let mut maximum = 0_i64;
    let mut additive = 0_i64;
    for source in sources {
        let effect = &source["effect"];
        match effect["function_type"].as_i64() {
            Some(104) => maximum = maximum.max(n(effect, "fixed_FP_value")?),
            Some(123) => {
                additive = additive
                    .checked_add(n(effect, "fixed_FP_value")?)
                    .context("FP additive overflow")?
            }
            _ => {}
        }
    }
    let bonus = maximum.checked_add(additive).context("FP bonus overflow")?;
    let slots = rows(&battle["battleInfo"]["myDeck"], "svts")?;
    // Fixed story guests may precede the chosen support after sorting by slot.
    let selected = if matches!(kind, 3 | 4) {
        master["npcFollower"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|w| {
                w["questId"] == battle["questId"]
                    && w["questPhase"] == battle["questPhase"]
                    && w["id"] == battle["followerId"]
            })
            .and_then(|w| w["leaderSvtId"].as_i64())
    } else {
        None
    };
    let support = slots
        .iter()
        .filter(|s| s["isFollowerSvt"] == true)
        .min_by_key(|s| {
            if matches!(kind, 1 | 2) {
                s["npcSvtId"] != 0
            } else {
                selected.is_some_and(|id| s["npcFollowerSvtId"] != id)
            }
        })
        .context("FP frozen support")?;
    let actor = rows(&battle["battleInfo"], "userSvt")?
        .iter()
        .find(|a| a["id"] == support["userSvtId"])
        .context("FP frozen support actor")?;
    let quote = campaign(
        master,
        tables,
        n(actor, "svtId")?,
        n(battle, "createdAt")?,
        n(battle, "questId")?,
        n(battle, "questPhase")?,
    )?;
    let mut gaps = Vec::new();
    for slot in slots {
        for id in std::iter::once(&slot["userSvtId"])
            .chain(rows(slot, "userSvtEquipIds")?.iter().filter(|v| **v != 0))
        {
            let actor = rows(&battle["battleInfo"], "userSvt")?
                .iter()
                .find(|a| a["id"] == *id)
                .context("FP bound actor")?;
            if actor["grandSvt"].as_i64().is_some_and(|v| v != 0) {
                gaps.push(json!({"svt_id":actor["svtId"],"reason":"Grand saved equipment activation/binding unverified"}));
            }
        }
    }
    let wallet = rows_mut(tables, "tblUserGame")?
        .first_mut()
        .context("FP wallet")?;
    let before = n(wallet, "friendPoint")?;
    ensure!(
        wallet["userId"] == battle["userId"] && (0..=999999999).contains(&before),
        "FP wallet owner or balance"
    );
    let numerator = n(&quote, "multiplier")?
        .checked_mul(base.checked_add(bonus).context("FP base overflow")?)
        .context("FP multiplication overflow")?;
    let amount = numerator.div_euclid(1000).max(0);
    let after = before
        .checked_add(amount)
        .context("FP wallet overflow")?
        .min(999999999);
    wallet["friendPoint"] = json!(after);
    wallet["updatedAt"] = json!(at);
    Ok(
        json!({"offline_rule":"offline-local-friends-support-v1","base":base,"bonus":bonus,"amount":after-before,"before":before,"after":after,"other_accounts_written":false,"equipment_policy":"frozen-explicit-battle-slot-references","source_gaps":gaps,"grand_extra_equipment":"inactive-without-grand-restriction","campaign":quote}),
    )
}

/// Compare actual immutable-source snapshots without loading another master tree.
pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let blob = std::fs::read(&config.assets.master)?;
    let pin = digest(&blob);
    let master = lsg_crypto_codec::msgpack_decode(&blob)?;
    drop(blob);
    let runtime = battle_runtime::Runtime::load(
        &config
            .validation
            .evidence
            .join("battle-runtime.private.json"),
        &pin,
    )?;
    let mut lines = std::io::BufReader::new(std::fs::File::open(path)?).lines();
    let header: Value = serde_json::from_str(&lines.next().context("support header")??)?;
    ensure!(header["source_master_sha256"] == pin, "support source pin");
    let mut slots = Vec::new();
    for (index, tables) in rows(&header, "slots")?.iter().enumerate() {
        let hot = Connection::open_in_memory()?;
        hot.execute_batch("CREATE TABLE metadata(k TEXT PRIMARY KEY,v TEXT); INSERT INTO metadata VALUES('revision','1');")?;
        slots.push(Slot {
            name: index.to_string(),
            hot,
            cold: Connection::open_in_memory()?,
            tables: tables.clone(),
            identity: Identity {
                user_id: tables["userGame"][0]["userId"]
                    .as_u64()
                    .context("support scope")?,
                auth_key: String::new(),
                secret_key: String::new(),
                salt: String::new(),
                password_hash: String::new(),
            },
            cache: DeliveredCache::default(),
            counters: BTreeMap::new(),
        });
    }
    let mut count = 0;
    let mut rejected = 0;
    let mut parties = 0;
    let mut caches = 0;
    let mut awards = 0;
    for line in lines {
        let case: Value = serde_json::from_str(&line?)?;
        let at = n(&case, "at")?;
        if case["kind"] == "campaign" {
            let result = campaign(
                &master,
                &slots[0].tables,
                n(&case, "svt")?,
                at,
                n(&case, "quest")?,
                n(&case, "phase")?,
            );
            if case["rejected"] == true {
                ensure!(result.is_err(), "campaign rejection");
            } else {
                let actual = result?;
                ensure!(
                    actual == case["expected"],
                    "campaign mismatch {}",
                    first_difference(&actual, &case["expected"], "$").unwrap_or_default()
                );
            }
            count += 1;
            continue;
        }
        let index = usize::try_from(n(&case, "slot")?)?;
        let original = case
            .get("borrower_tables")
            .map(|tables| std::mem::replace(&mut slots[index].tables, tables.clone()));
        let result = if case["single"] == true {
            select(
                &master,
                std::slice::from_ref(&slots[index]),
                0,
                case["fields"].as_object().context("support fields")?,
                at,
                case["profile"] == "offline_boosted",
            )
        } else {
            select(
                &master,
                &slots,
                index,
                case["fields"].as_object().context("support fields")?,
                at,
                case["profile"] == "offline_boosted",
            )
        };
        if let Some(original) = original {
            slots[index].tables = original;
        }
        if case["rejected"] == true {
            ensure!(
                result.is_err(),
                "support expected rejection {}",
                case["label"]
            );
            rejected += 1;
        } else {
            let selection =
                result.with_context(|| format!("support {} slot {index}", case["label"]))?;
            ensure!(
                json!(selection) == case["expected"],
                "selection mismatch {} slot {index}: {}",
                case["label"],
                first_difference(&json!(selection), &case["expected"], "$").unwrap_or_default()
            );
            if let Some(selection) = selection {
                let party = battle_party::Party::new(&master, &pin).native(
                    runtime.setup_template(),
                    case.get("party_tables").unwrap_or(&slots[index].tables),
                    at,
                    Some(&selection),
                );
                if case.get("party_rejected").is_some() {
                    ensure!(party.is_err(), "party expected rejection");
                } else {
                    let party = party?;
                    ensure!(
                        party == case["party"],
                        "support party mismatch {}",
                        first_difference(&party, &case["party"], "$").unwrap_or_default()
                    );
                    parties += 1;
                    let encoded = pack(&selection, &case["battle"])?;
                    let (binding_key, binding) = command_spells::setup_binding(&case["battle"])?;
                    ensure!(!binding_key.is_empty(), "support binding key");
                    let id = n(&case["battle"], "id")?;
                    let scope = case["battle"]["userId"]
                        .as_u64()
                        .context("support packed owner")?;
                    let restored = unpack(&encoded, id, scope, &binding)?;
                    if matches!(selection["follower_type"].as_i64(), Some(3 | 4)) {
                        ensure!(
                            restored["selection"]["source_selection_sha256"] == selection["sha256"]
                                && restored["selection"]["follower_type"]
                                    == selection["follower_type"],
                            "NPC source snapshot proof changed"
                        );
                        ensure!(
                            decode_snapshot(&encoded, id, scope, &binding, true)?.is_none(),
                            "NPC emitted public follower cache"
                        );
                    } else {
                        ensure!(
                            restored["selection"] == selection,
                            "support persisted snapshot changed"
                        );
                    }
                    ensure!(
                        unpack(&encoded, id + 1, scope, &binding).is_err()
                            && unpack(&encoded, id, scope + 1, &binding).is_err()
                            && unpack(&encoded, id, scope, "changed").is_err(),
                        "support owner/battle/setup seal not enforced"
                    );
                    let selected = cache(&master, &selection, &case["battle"], at + 1);
                    if case.get("cache_rejected").is_some() {
                        ensure!(selected.is_err(), "cache expected rejection");
                        count += 1;
                        continue;
                    }
                    let selected = selected?;
                    ensure!(
                        json!(selected) == case["cache"],
                        "support cache mismatch {}",
                        first_difference(&json!(selected), &case["cache"], "$").unwrap_or_default()
                    );
                    let mut payload = json!({"cache":{"updated":{},"replaced":{}}});
                    if let Some(selected) = selected {
                        project(
                            &mut payload,
                            &selected,
                            selection["tables"]["userGame"][0]["friendCode"]
                                .as_str()
                                .context("support code")?,
                        )?;
                    }
                    ensure!(
                        payload == case["projection"],
                        "support projection mismatch {}",
                        first_difference(&payload, &case["projection"], "$").unwrap_or_default()
                    );
                    caches += 1;
                    let mut after = case["party_tables"].clone();
                    let source_q = quest_catalog::source(n(&case["battle"], "questId")?);
                    let phase = rows(&master, "mstQuestPhase")?
                        .iter()
                        .find(|r| {
                            r["questId"] == source_q && r["phase"] == case["battle"]["questPhase"]
                        })
                        .context("support reward phase")?;
                    let result =
                        battle_rewards::compiled(&master, &runtime, &case["battle"], phase, &pin)
                            .and_then(|(_, sources)| {
                                award(&master, &mut after, &case["battle"], &sources, at + 2)
                            });
                    if case.get("award_rejected").is_some() {
                        ensure!(result.is_err(), "award expected rejection");
                    } else {
                        let actual = result?;
                        ensure!(
                            actual == case["award"],
                            "support FP mismatch {}",
                            first_difference(&actual, &case["award"], "$").unwrap_or_default()
                        );
                        ensure!(
                            after["tblUserGame"] == case["award_wallet"],
                            "FP wallet mismatch"
                        );
                        awards += 1;
                    }
                }
            }
        }
        count += 1;
    }
    ensure!(
        count > 0 && parties > 0 && awards > 0,
        "positive support coverage required"
    );
    Ok(
        json!({"passed":true,"cases":count,"rejected":rejected,"parties":parties,"caches":caches,"awards":awards,"single_decoded_master":true}),
    )
}
