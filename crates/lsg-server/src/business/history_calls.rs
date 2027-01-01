//! Restore script-referenced reserves omitted by flattened history exports.
use super::*;
pub(super) fn missing(b: &Value) -> bool {
    b["questId"] == 94087920
        && b["questPhase"] == 5
        && b["battleInfo"]["callDeck"]
            .as_array()
            .is_some_and(Vec::is_empty)
}
pub(super) fn restore(entry: &Value, b: &mut Value) -> Result<()> {
    if !missing(b) {
        return Ok(());
    }
    let d = &entry["definition"];
    let Some(order) = d["stages"][0]["script"]["call"].as_array() else {
        return Ok(());
    };
    let info = &mut b["battleInfo"];
    let boss = &info["enemyDeck"][0]["svts"][0];
    ensure!(
        d["quest_id"] == 94087920
            && d["phase"] == 5
            && boss["npcId"] == 94088010
            && order.len() == 6,
        "unmatched summon wave"
    );
    let template = rows(info, "userSvt")?
        .iter()
        .find(|a| a["id"] == boss["userSvtId"] && a["svtId"] == 9944700)
        .context("summoning actor")?;
    let mut ids: BTreeSet<_> = rows(info, "userSvt")?
        .iter()
        .filter_map(|a| a["id"].as_i64())
        .collect();
    let mut actors = vec![];
    let mut slots = vec![];
    let mut seen = BTreeSet::new();
    for npc in order {
        let r = rows(&entry["nice"]["stages"][0], "enemies")?
            .iter()
            .find(|r| r["deck"] == "call" && r["npcId"] == *npc)
            .context("missing source summon")?;
        let uid = r["uniqueId"].as_i64().context("summon identity")?;
        ensure!(
            r["roleType"] == "normal" && r["svt"]["id"] == 9942900 && seen.insert(uid) && uid > 0,
            "unexpected summon profile"
        );
        let id = (1..=i32::MAX as i64)
            .find(|v| ids.insert(*v))
            .context("summon id")?;
        let mut a = template.clone();
        a["id"] = json!(id);
        a["svtId"] = r["svt"]["id"].clone();
        for k in [
            "lv",
            "hp",
            "atk",
            "exp",
            "deathRate",
            "criticalRate",
            "chargeTurn",
            "enemyScript",
        ] {
            a[k] = r[k].clone();
        }
        for section in ["skills", "ai", "serverMod", "limit", "misc"] {
            for (k, v) in r[section].as_object().context("summon metadata")? {
                if a.get(k).is_some() && v.is_number() {
                    a[k] = v.clone();
                }
            }
        }
        a["treasureDeviceId"] = r["noblePhantasm"]["noblePhantasmId"].clone();
        a["treasureDeviceLv"] = r["noblePhantasm"]["noblePhantasmLv"].clone();
        a["individuality"] = json!(
            rows(r, "traits")?
                .iter()
                .map(|t| &t["id"])
                .collect::<Vec<_>>()
        );
        for k in ["classPassive", "addPassive"] {
            a[k] = json!(
                rows(&r["classPassive"], k)?
                    .iter()
                    .map(|v| v.get("id").unwrap_or(v))
                    .collect::<Vec<_>>()
            );
        }
        for k in ["appendPassiveSkillIds", "appendPassiveSkillLvs"] {
            a[k] = r["classPassive"][k].clone();
        }
        let mut slot = boss.clone();
        for k in ["npcId", "name", "uniqueId", "enemyScript", "infoScript"] {
            slot[k] = r[k].clone();
        }
        slot["userSvtId"] = json!(id);
        slot["roleType"] = json!(1);
        slot["id"] = r["deckId"].clone();
        slot["dropInfos"] = json!([]);
        actors.push(a);
        slots.push(slot);
    }
    rows_mut(info, "userSvt")?.extend(actors);
    info["callDeck"] = json!([{"svts":slots,"userEquipId":0,"waveSvts":[]}]);
    Ok(())
}

#[cfg(all(test, feature = "runtime-audit"))]
#[test]
fn scripted_reserves_preserve_initial_deck() -> Result<()> {
    let db = Arc::new(Mutex::new(Connection::open_with_flags(
        std::env::var("GATE_AUDIT_DB")?,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?));
    let e: Value = pack::read(&db, "battle_catalog_entries", &("history", 94087920, 5, 0))?;
    let mut b = json!({"questId":94087920,"questPhase":5,"battleInfo":{"enemyDeck":e["definition"]["decks"],"callDeck":[],"userSvt":e["definition"]["enemies"]}});
    restore(&e, &mut b)?;
    assert_eq!(b["battleInfo"]["enemyDeck"], e["definition"]["decks"]);
    let slots = rows(&b["battleInfo"]["callDeck"][0], "svts")?;
    assert_eq!(slots.len(), 6);
    for (i, s) in slots.iter().enumerate() {
        assert_eq!(
            s["npcId"],
            e["definition"]["stages"][0]["script"]["call"][i]
        );
        assert!(
            rows(&b["battleInfo"], "userSvt")?
                .iter()
                .any(|a| a["id"] == s["userSvtId"] && a["svtId"] == 9942900)
        );
    }
    let copy = b.clone();
    restore(&e, &mut b)?;
    assert_eq!(copy, b);
    Ok(())
}
