//! Read-only client projections, retaining the source public account cache base.
use super::training::{list, n};
use super::*;
pub(super) fn profiles(
    master: &Value,
    slots: &[Slot],
    index: usize,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    ensure!(
        matches!(path, "/friend/top" | "/profile/top"),
        "native profile read path"
    );
    full_routes::exact(
        fields,
        &[],
        if path == "/profile/top" {
            &["friendCode", "targetUserIds"]
        } else {
            &[]
        },
    )?;
    let slot = &slots[index];
    let scope = slot.identity.user_id as i64;
    let mut friends = BTreeSet::new();
    for row in list(&slot.tables, "tblFriend") {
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
    let mut wanted = friends;
    if path == "/profile/top" {
        ensure!(
            fields.contains_key("friendCode") != fields.contains_key("targetUserIds"),
            "exactly one native profile query"
        );
        if fields.contains_key("friendCode") {
            let value = &fields["friendCode"];
            let code = value
                .as_str()
                .map(str::to_owned)
                .or_else(|| value.as_i64().map(|n| n.to_string()));
            if let Some(code) = code.filter(|c| {
                c.len() == 9
                    && c.bytes().all(|b| b.is_ascii_digit())
                    && c.bytes().any(|b| b != b'0')
            }) {
                for peer in slots.iter().filter(|s| {
                    s.identity.user_id != slot.identity.user_id
                        && s.tables["userGame"][0]["friendCode"] == code
                }) {
                    wanted.insert(peer.identity.user_id as i64);
                }
            }
        } else {
            let targets = array_field(fields, "targetUserIds")?;
            ensure!(targets.len() <= 100, "bounded native profile targets");
            for target in targets {
                wanted.insert(
                    target
                        .as_i64()
                        .filter(|v| *v > 0)
                        .context("native positive profile target")?,
                );
            }
        }
    }
    let mut profiles = Vec::new();
    for peer in slots.iter().filter(|s| {
        s.identity.user_id != slot.identity.user_id && wanted.contains(&(s.identity.user_id as i64))
    }) {
        profiles.push(social::profile(master, &peer.tables, at)?);
    }
    let mut tables = slot.tables.clone();
    tables["otherUserGame"] = json!(profiles);
    Ok(packet(
        if path == "/friend/top" {
            "friend_top"
        } else {
            "profile"
        },
        json!({}),
        tables,
        at,
    ))
}
pub(super) fn support_fields(fields: &Fields) -> Result<()> {
    full_routes::exact(fields, &["questId", "questPhase", "refresh"], &[])?;
    let refresh = &fields["refresh"];
    ensure!(
        refresh.is_boolean() || refresh.as_i64().is_some_and(|v| v == 0 || v == 1),
        "native Boolean support refresh"
    );
    Ok(())
}
pub(super) fn support_packet(
    tables: &Value,
    updates: Value,
    recommended: bool,
    at: i64,
) -> Result<Value> {
    let mut result = packet("userdata", json!({}), tables.clone(), at);
    let replaced = result["cache"]["replaced"]
        .as_object_mut()
        .context("native support public tables")?;
    replaced.remove("userFollower");
    if recommended {
        replaced.insert(
            "userRecommendFollower".into(),
            updates["userRecommendFollower"].clone(),
        );
    } else {
        result["cache"]["updated"] = updates;
    }
    Ok(result)
}

pub(super) fn rename_support(tables: &mut Value, fields: &Fields) -> Result<()> {
    full_routes::exact(fields, &["supportDeckId", "deckName"], &[])?;
    ensure!(
        rows(tables, "battle")?.is_empty(),
        "support rename requires idle account"
    );
    let id = number(fields, "supportDeckId")?;
    let name = text(fields, "deckName")?;
    ensure!(
        (1..=10).contains(&id)
            && name.chars().count() <= 24
            && name.chars().all(|c| u32::from(c) >= 32),
        "native support deck id/name"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    let mut decks = BTreeMap::new();
    for row in rows(tables, "userSupportDeck")? {
        decks.insert(n(row, "supportDeckId")?, row.clone());
    }
    decks.insert(id, json!({"userId":scope,"supportDeckId":id,"name":name}));
    tables["userSupportDeck"] = json!(decks.into_values().collect::<Vec<_>>());
    Ok(())
}
