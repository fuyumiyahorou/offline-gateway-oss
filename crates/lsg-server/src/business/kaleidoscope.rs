//! Display-only catalogue. No save model, battle engine or reward dispatcher.
use super::*;

#[derive(serde::Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum Section {
    Quest(i64, i64),
    Race {
        team: u8,
        variant: u8,
        script: i64,
        title: String,
    },
}
pub(crate) type Chapters = BTreeMap<i64, Vec<Section>>;
const ROOT: i64 = 17_500_000;
const REPLAY: i64 = 999900;
const HISTORY: i64 = 19000000;
const FIRST: i64 = 1_750_000_000;
const LIMIT: i64 = 1_751_000_000;

fn menu(rows: &mut Value, id: i64, parent: i64, title: &str, banner: i64, priority: i64) {
    rows["mstWar"].as_array_mut().unwrap().push(json!({
        "id":id,"parentWarId":parent,"bannerId":banner,"name":title,"longName":title,
        "priority":priority,"age":"-","assetId":0,"bgmId":0,"coordinates":[[],[]],
        "emptyMessage":"No stories","eventId":0,"flag":0,"headerImageId":0,"lastQuestId":0,
        "mapImageH":0,"mapImageId":0,"mapImageW":0,"materialParentWarId":0,
        "materialPriority":0,"parentBlankEarthSpotId":0,"scriptId":"NONE","startType":0,"targetId":0
    }));
    rows["mstMap"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":id,"warId":id,"bgmId":0,
        "headerImageId":0,"mapImageH":0,"mapImageW":0,"mapImageId":0,"script":{}}));
}

/// Only the two navigation tables change. Older atlases have a terminal
/// sprite for replay but no sprite for ROOT. Keep both child banners intact.
pub(super) fn mount_archive(out: &mut Value, wars: &Value, art: bool) -> Result<()> {
    let wars = wars.as_array().context("source wars")?;
    let child = |id: i64| {
        wars.iter()
            .find(|w| w["id"] == id && w["parentWarId"] == 9999)
    };
    let (Some(replay), Some(history)) = (child(REPLAY), child(HISTORY)) else {
        return Ok(());
    };
    if wars.iter().any(|w| w["id"] == ROOT) {
        return Ok(());
    }
    let banner = if art {
        ROOT
    } else {
        let valid = |w: &Value| w["bannerId"].as_i64().filter(|id| *id > 0);
        let (Some(id), Some(_)) = (valid(replay), valid(history)) else {
            return Ok(());
        };
        id
    };
    if out.is_null() {
        *out = json!({"mstWar":[],"mstMap":[]});
    }
    menu(out, ROOT, 0, "Kaleidoscope Gate", banner, 4999);
    Ok(())
}

pub(super) fn mount(
    out: &mut Value,
    chapters: &Chapters,
    wars: &Value,
    quests: &Value,
) -> Result<usize> {
    if out.is_null() {
        *out = json!({"mstWar":[],"mstMap":[],"mstSpot":[],"mstQuest":[],"mstQuestPhase":[]});
    }
    let packs = out["mstWar"].as_array_mut().context("DLC wars")?;
    let mut dlc = false;
    for pack in packs {
        if pack["id"] == story_dlc::WAR {
            pack["parentWarId"] = json!(ROOT);
        } else {
            pack["parentWarId"] = json!(ROOT + 5);
            dlc = true;
        }
    }
    if dlc {
        menu(out, ROOT + 5, ROOT, "Story DLC", ROOT + 5, 100);
    }
    menu(out, ROOT, 0, "Kaleidoscope Gate", ROOT, 4999);
    if chapters.is_empty() {
        return Ok(0);
    }
    fn index(v: &Value) -> Result<BTreeMap<i64, &Value>> {
        v.as_array()
            .context("source table")?
            .iter()
            .map(|r| Ok((r["id"].as_i64().context("id")?, r)))
            .collect()
    }
    let wars = index(wars)?;
    let quests = index(quests)?;
    menu(out, ROOT + 3, ROOT, "Main Story", ROOT + 3, 300);
    menu(out, ROOT + 4, ROOT, "Event Stories", ROOT + 4, 200);
    let mut categories = BTreeSet::new();
    // Append new projection IDs after all legacy rows, regardless of display order.
    let mut next_result = FIRST
        + chapters
            .values()
            .flatten()
            .filter(|row| matches!(row, Section::Quest(..)))
            .count() as i64;
    let mut results = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for (i, (&source, sections)) in chapters.iter().enumerate() {
        let w = wars.get(&source).context("unknown story chapter")?;
        let parent = w["parentWarId"].as_i64().context("missing parent")?;
        // Change only the display parent. Keep the chapter and section IDs stable.
        let display_parent = match parent {
            REPLAY => ROOT + 3,
            19002015..=19002026 => {
                let category = 12 + parent - 19002015;
                if categories.insert(category) {
                    menu(
                        out,
                        ROOT + category,
                        ROOT + 4,
                        &(parent - HISTORY).to_string(),
                        ROOT + category,
                        100 - category,
                    );
                }
                ROOT + category
            }
            _ => bail!("invalid story source"),
        };
        ensure!(i < 9900 && !sections.is_empty(), "invalid chapter count");
        let war = ROOT + 100 + i as i64;
        let original = wars
            .get(&(source - 1_000_000))
            .filter(|_| parent == REPLAY)
            .unwrap_or(w);
        let name = original["name"]
            .as_str()
            .context("chapter name")?
            .trim_start_matches("[Replay] ");
        menu(
            out,
            war,
            display_parent,
            name,
            w["bannerId"].as_i64().context("chapter banner")?,
            w["priority"].as_i64().unwrap_or(0),
        );
        let spot = 1_740_000_000 + war - ROOT;
        out["mstSpot"].as_array_mut().unwrap().push(json!({
            "id":spot,"warId":war,"mapId":war,"name":name,"activeCondType":1,"activeTargetId":0,
            "activeTargetValue":0,"closedMessage":"","dispCondType1":1,"dispCondType2":1,
            "dispTargetId1":0,"dispTargetId2":0,"dispTargetValue1":0,"dispTargetValue2":0,
            "flag":0,"imageId":0,"imageOfsX":0,"imageOfsY":0,"joinSpotIds":[],"nameOfsX":0,
            "nameOfsY":0,"nextOfsX":0,"nextOfsY":0,"questOfsX":0,"questOfsY":0,"script":{},"x":0,"y":0
        }));
        for (order, section) in sections.iter().enumerate() {
            let (q, script, label) = match section {
                Section::Quest(src, script) => {
                    let q = FIRST + seen.len() as i64;
                    ensure!(seen.insert(*src), "duplicate story quest");
                    let source_row = quests.get(src).context("missing story quest")?;
                    let label = quests
                        .get(&source_row["scriptQuestId"].as_i64().unwrap_or(0))
                        .filter(|_| parent == REPLAY)
                        .unwrap_or(source_row);
                    (q, *script, label["name"].clone())
                }
                Section::Race {
                    team,
                    variant,
                    script,
                    title,
                } => {
                    ensure!(
                        matches!(source, 19180064 | 19180065)
                            && parent == 19002017
                            && (1..=6).contains(team)
                            && *variant <= 3
                            && !title.trim().is_empty()
                            && title.chars().count() <= 64
                            && !title.contains(['<', '>', '\n', '\r'])
                            && results.insert((source, *team, *variant)),
                        "invalid race result"
                    );
                    let q = next_result;
                    next_result += 1;
                    (q, *script, json!(title))
                }
            };
            ensure!(
                q < LIMIT && (1800000..1900000).contains(&script),
                "invalid story section"
            );
            out["mstQuest"].as_array_mut().unwrap().push(json!({
                "id":q,"spotId":spot,"name":label,"type":5,"flag":2,"priority":999999-order as i64,
                "actConsume":0,"afterActionVals":[],"afterClear":3,"bannerId":0,"bannerType":0,
                "beforeActionVals":[],"chaldeaGateCategory":1,"chapterId":0,"chapterSubId":0,
                "chapterSubStr":"","charaIconId":0,"closedAt":2147483647,"consumeType":1,"displayHours":0,
                "forceOperation":0,"giftIconId":0,"giftId":0,"hasStartAction":1,"iconId":0,"intervalHours":0,
                "nameRuby":"","noticeAt":1,"openedAt":1,"recommendLv":"0","scriptQuestId":script
            }));
            out["mstQuestPhase"].as_array_mut().unwrap().push(json!({"questId":q,"phase":1,
                "battleBgId":20600,"battleBgType":0,"classIds":[],"friendshipExp":0,"giftId":0,
                "individuality":[],"isNpcOnly":false,"playerExp":0,"questSelect":null,"script":{}}));
        }
    }
    Ok(seen.len() + results.len())
}

pub(super) fn migrate(table: &str, base: &mut [Value], added: &Value, art: bool) -> Result<()> {
    if !matches!(table, "mstWar" | "mstMap" | "mstQuest" | "mstSpot") {
        return Ok(());
    }
    let mut ids: BTreeSet<_> = base.iter().filter_map(|r| r["id"].as_i64()).collect();
    let additions = added.as_array().context("overlay rows")?;
    for r in additions {
        ensure!(
            ids.insert(r["id"].as_i64().context("overlay id")?),
            "duplicate {table} ID"
        );
    }
    if table == "mstWar" && additions.iter().any(|w| w["id"] == ROOT) {
        for row in base {
            // The remaining legacy shortcuts belong to dated events. Keep
            // their own war IDs, releases, maps and progress intact.
            if art && row["parentWarId"] == 9999 {
                let year = match row["id"].as_i64() {
                    Some(8348) => 2017,
                    Some(8349) => 2019,
                    Some(9098) => 2020,
                    Some(8363) => 2021,
                    Some(1006) => 2022,
                    _ => 0,
                };
                if year != 0 && ids.contains(&(HISTORY + year)) {
                    row["parentWarId"] = json!(HISTORY + year);
                    continue;
                }
            }
            let (offset, name, priority) = match row["id"].as_i64() {
                Some(REPLAY) => (1, "Main Replay", 500),
                Some(HISTORY) => (2, "Event Archive", 400),
                _ => continue,
            };
            row["parentWarId"] = json!(ROOT);
            row["priority"] = json!(priority);
            if art {
                row["name"] = json!(name);
                row["longName"] = json!(name);
                row["bannerId"] = json!(ROOT + offset);
            }
        }
    }
    Ok(())
}

pub(super) fn localize<'a>(wars: impl Iterator<Item = &'a mut Value>, labels: &[String]) {
    for w in wars {
        let Some(id) = w["bannerId"].as_i64() else {
            continue;
        };
        if let Some(title) = id
            .checked_sub(ROOT)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| labels.get(i))
        {
            w["name"] = json!(title);
            w["longName"] = json!(title);
        }
    }
}

pub(super) fn owns(q: i64, count: usize) -> bool {
    (FIRST..FIRST + count as i64).contains(&q)
}

pub(super) fn read(path: &str, fields: &Fields, tables: &Value, at: i64) -> Result<Value> {
    let (_, phase, _) = story_engine::Engine::fields(path, fields)?;
    ensure!(phase == 1, "invalid reading phase");
    if path == "/battle/setupScenario" {
        return Ok(packet("battle_setup_scenario", json!({}), json!({}), at));
    }
    Ok(packet(
        "battle_scenario",
        json!({"battleId":0,"battleResult":1,"freeShopIds":[],
        "returnRarePriShopIds":[],"oldUserGame":tables["userGame"],"oldUserQuest":tables["userQuest"],
        "oldUserSvt":tables["userSvt"],"oldUserSvtCollection":tables["userSvtCollection"],
        "oldUserEquip":[],"phaseClearQp":0,"originalPhaseClearQp":0,"friendshipExpBase":0,
        "rewardInfos":[]}),
        json!({}),
        at,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn early_save_can_read_without_mutating_any_ledger() -> Result<()> {
        let mut menu = Value::Null;
        let wars = json!([{"id":1000301,"parentWarId":999900,"bannerId":301,"name":"Russia"},
 {"id":1008354,"parentWarId":999900,"bannerId":8354,"name":"Main Interlude"},
 {"id":19180001,"parentWarId":19002015,"bannerId":19180001,"name":"Moon"}]);
        let chapters = Chapters::from([
            (1000301, vec![Section::Quest(1603000102, 1800000)]),
            (1008354, vec![Section::Quest(1694046901, 1800001)]),
            (19180001, vec![Section::Quest(94009601, 1800002)]),
        ]);
        let quests = json!([{"id":1603000102,"name":"Russia"},{"id":1694046901,"name":"Snow"},{"id":94009601,"name":"Moon"}]);
        let count = mount(&mut menu, &chapters, &wars, &quests)?;
        assert_eq!(count, 3);
        let projected = rows(&menu, "mstWar")?;
        for (offset, banner, parent) in [(100, 301, 3), (101, 8354, 3), (102, 19180001, 12)] {
            assert!(projected.iter().any(|w| w["id"] == ROOT + offset
                && w["bannerId"] == banner
                && w["parentWarId"] == ROOT + parent));
        }
        assert!(!(6..12).any(|offset| projected.iter().any(|w| w["id"] == ROOT + offset)));
        assert!(
            projected
                .iter()
                .any(|w| w["id"] == ROOT + 12 && w["parentWarId"] == ROOT + 4)
        );
        assert!(!owns(FIRST - 1, count) && !owns(FIRST + 3, count));
        assert!(!rows(&menu, "mstWar")?.iter().any(|w| w["id"] == ROOT + 5));
        assert!(menu.get("mstQuestRelease").is_none() && menu.get("mstStage").is_none());
        let save = json!({"userQuest":[{"questId":1000101}],"userQuestRoute":[{"questId":1000101,"route":1}],
 "userGame":[{"stone":12,"act":45}],"userSvt":[],"userSvtCollection":[],"userEvent":[],
 "parallel_story_replay":{"round":3},"historical":{"spent":4}});
        let before = save.clone();
        for q in rows(&menu, "mstQuest")? {
            assert!(owns(q["id"].as_i64().unwrap(), count));
            assert!(q["giftId"] == 0 && q["flag"] == 2 && q["actConsume"] == 0);
            let mut f = Fields::new();
            f.insert("questId".into(), q["id"].clone());
            f.insert("questPhase".into(), json!(1));
            read("/battle/setupScenario", &f, &save, 1800000000)?;
            f.insert("routeSelect".into(), json!([1]));
            let result = read("/battle/scenario", &f, &save, 1800000000)?;
            assert_eq!(result["response"][0]["success"]["rewardInfos"], json!([]));
            assert_eq!(save, before);
            f.insert("questPhase".into(), json!(2));
            assert!(read("/battle/scenario", &f, &save, 1800000000).is_err());
        }
        assert!(
            migrate(
                "mstQuest",
                &mut [json!({"id":FIRST})],
                &menu["mstQuest"],
                true
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn archive_without_reader_keeps_native_children_and_has_no_read_routes() -> Result<()> {
        for art in [false, true] {
            let mut base = [
                json!({"id":REPLAY,"parentWarId":9999,"bannerId":42}),
                json!({"id":HISTORY,"parentWarId":9999,"bannerId":43}),
                json!({"id":1000301,"parentWarId":REPLAY}),
            ];
            let mut add = Value::Null;
            mount_archive(&mut add, &json!(&base[..1]), art)?;
            assert!(add.is_null());
            mount_archive(&mut add, &json!(base), art)?;
            assert_eq!(rows(&add, "mstWar")?.len(), 1);
            assert_eq!(add["mstWar"][0]["bannerId"], if art { ROOT } else { 42 });
            assert_eq!(add["mstMap"][0]["warId"], ROOT);
            assert!(add.get("mstQuest").is_none() && !owns(FIRST, 0));
            migrate("mstWar", &mut base, &add["mstWar"], art)?;
            assert!(base[..2].iter().all(|w| w["parentWarId"] == ROOT));
            assert_eq!(base[0]["bannerId"], if art { ROOT + 1 } else { 42 });
            assert_eq!(base[1]["bannerId"], if art { ROOT + 2 } else { 43 });
            assert_eq!(base[2]["parentWarId"], REPLAY);
        }
        Ok(())
    }

    #[test]
    fn moves_only_display_parents_and_groups_packs() -> Result<()> {
        let mut add = json!({"mstWar":[{"id":1810000000,"parentWarId":9999},{"id":1820000000,"parentWarId":9999}],"mstMap":[]});
        mount(&mut add, &Chapters::new(), &Value::Null, &Value::Null)?;
        let mut base = [
            json!({"id":999900,"parentWarId":9999}),
            json!({"id":19000000,"parentWarId":9999}),
            json!({"id":1001,"parentWarId":9999}),
        ];
        migrate("mstWar", &mut base, &add["mstWar"], true)?;
        assert_eq!(base[0]["id"], REPLAY);
        assert_eq!(base[1]["id"], HISTORY);
        assert_eq!(base[0]["bannerId"], ROOT + 1);
        assert_eq!(base[1]["bannerId"], ROOT + 2);
        assert!(base[..2].iter().all(|r| r["parentWarId"] == ROOT));
        assert_eq!(base[2]["parentWarId"], 9999);
        assert_eq!(
            rows(&add, "mstWar")?
                .iter()
                .filter(|w| w["parentWarId"] == ROOT + 5)
                .count(),
            2
        );
        Ok(())
    }
}
