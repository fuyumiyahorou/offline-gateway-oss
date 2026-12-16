//! Saved owned chapter formations from chapter_event_party.select/validate.
use super::*;
pub(super) const VERSION: &str = "offline-pre-russia-chapter-event-party-v1";
fn hash(value: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(value)?))
}
pub(super) fn event(master: &Value, q: i64) -> Result<Option<i64>> {
    if ["mstQuest", "mstQuestGroup", "mstEvent", "mstSpot"]
        .iter()
        .any(|key| !master[*key].as_array().is_some_and(|v| !v.is_empty()))
    {
        return Ok(None);
    }
    let quests: Vec<_> = rows(master, "mstQuest")?
        .iter()
        .filter(|r| r["id"] == q)
        .collect();
    if quests.len() != 1 || quests[0]["type"] != 1 {
        return Ok(None);
    }
    if !quest_war::war(master, q)?.is_some_and(|w| (201..=204).contains(&w)) {
        return Ok(None);
    }
    let groups: Vec<_> = rows(master, "mstQuestGroup")?
        .iter()
        .filter(|r| r["questId"] == q && r["type"] == 1)
        .collect();
    ensure!(groups.len() <= 1, "ambiguous chapter quest event group");
    let Some(group) = groups.first() else {
        return Ok(None);
    };
    let event = group["groupId"]
        .as_i64()
        .filter(|v| *v > 0)
        .context("positive chapter event group")?;
    let events: Vec<_> = rows(master, "mstEvent")?
        .iter()
        .filter(|r| r["id"] == event)
        .collect();
    ensure!(
        events.len() == 1,
        "missing or ambiguous chapter event source"
    );
    Ok(([80044, 80059, 80072, 80077].contains(&event) && events[0]["type"] == 12).then_some(event))
}
pub(super) fn select<'a>(
    master: &Value,
    tables: &'a Value,
    key: (i64, i64),
    binding: &Value,
) -> Result<Option<(&'a Value, Value)>> {
    let Some(event) = event(master, key.0)? else {
        return Ok(None);
    };
    let scope = rows(tables, "userGame")?
        .first()
        .and_then(|r| r["userId"].as_i64())
        .filter(|v| *v > 0)
        .context("chapter formation owner")?;
    ensure!(
        rows(tables, "userGame")?.len() == 1
            && binding["quest_id"] == key.0
            && binding["phase"] == key.1
            && binding["initial_deck_no"] == 0,
        "explicit non-template chapter binding required"
    );
    let deck_no = binding["requested_deck_no"]
        .as_i64()
        .filter(|v| *v > 0)
        .context("positive chapter deck number")?;
    let selected: Vec<_> = rows(tables, "userEventDeck")?
        .iter()
        .filter(|r| r["userId"] == scope && r["eventId"] == event && r["deckNo"] == deck_no)
        .collect();
    ensure!(selected.len() <= 1, "duplicate saved chapter formation");
    let row = selected
        .first()
        .context("native chapter formation must be saved before battle")?;
    let mut policy = json!({"version":VERSION,"key":[key.0,key.1],"event_id":event,"deck_no":deck_no,"binding_sha256":binding["source_sha256"],"saved_deck_sha256":hash(row)?,"ordinary_deck_modified":false});
    policy["sha256"] = json!(hash(&policy)?);
    Ok(Some((&row["deckInfo"], policy)))
}

pub(super) fn require_owned_starting_row(deck: &Value) -> Result<()> {
    let mut slots = rows(deck, "svts")?.iter().collect::<Vec<_>>();
    ensure!(
        slots.len() == 6 && slots.iter().all(|r| r.is_object()),
        "six native chapter formation slots required"
    );
    for field in ["id", "initPos"] {
        let mut values = slots
            .iter()
            .map(|r| {
                r[field]
                    .as_i64()
                    .context("integer chapter formation position")
            })
            .collect::<Result<Vec<_>>>()?;
        values.sort();
        ensure!(
            values == [1, 2, 3, 4, 5, 6],
            "duplicate or invalid chapter formation position"
        );
    }
    slots.sort_by_key(|r| r["id"].as_i64());
    ensure!(
        slots[..3].iter().all(
            |r| r["userSvtId"].as_i64().is_some_and(|id| id > 0) && r["isFollowerSvt"] == false
        ),
        "native ordinary starting row needs three owned servants (SHORTAGE_DECK_MEMBER)"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_starting_row_follows_slot_id_and_preserves_init_position() -> Result<()> {
        let mut deck = json!({"svts":[
            {"id":1,"initPos":4,"userSvtId":11,"isFollowerSvt":false},
            {"id":2,"initPos":5,"userSvtId":12,"isFollowerSvt":false},
            {"id":3,"initPos":6,"userSvtId":13,"isFollowerSvt":false},
            {"id":4,"initPos":1,"userSvtId":0,"isFollowerSvt":true},
            {"id":5,"initPos":2,"userSvtId":0,"isFollowerSvt":false},
            {"id":6,"initPos":3,"userSvtId":0,"isFollowerSvt":false}]});
        require_owned_starting_row(&deck)?;
        deck["svts"][2]["isFollowerSvt"] = json!(true);
        assert!(require_owned_starting_row(&deck).is_err());
        deck["svts"][2]["isFollowerSvt"] = json!(false);
        deck["svts"][5]["initPos"] = json!(4);
        assert!(require_owned_starting_row(&deck).is_err());
        Ok(())
    }
    #[test]
    fn chapter_selection_requires_owned_saved_row_and_refuses_duplicates() -> Result<()> {
        let master = json!({"mstQuest":[{"id":2000101,"type":1,"spotId":10}],"mstQuestGroup":[{"questId":2000101,"type":1,"groupId":80044}],"mstEvent":[{"id":80044,"type":12}],"mstSpot":[{"id":10,"warId":201}]});
        let binding = json!({"quest_id":2000101,"phase":1,"requested_deck_no":1,"initial_deck_no":0,"source_sha256":"synthetic-binding"});
        let mut tables = json!({"userGame":[{"userId":7}],"userEventDeck":[]});
        assert!(select(&master, &tables, (2000101, 1), &binding).is_err());
        let foreign = json!({"userId":8,"eventId":80044,"deckNo":1,"deckInfo":{"synthetic":true}});
        tables["userEventDeck"] = json!([foreign]);
        assert!(select(&master, &tables, (2000101, 1), &binding).is_err());
        let owned = json!({"userId":7,"eventId":80044,"deckNo":1,"deckInfo":{"synthetic":true}});
        tables["userEventDeck"] = json!([owned]);
        let before = tables.clone();
        let selected =
            select(&master, &tables, (2000101, 1), &binding)?.context("saved chapter row")?;
        assert_eq!(*selected.0, owned["deckInfo"]);
        assert_eq!(tables, before);
        tables["userEventDeck"] = json!([owned, owned]);
        assert!(select(&master, &tables, (2000101, 1), &binding).is_err());
        Ok(())
    }
}
