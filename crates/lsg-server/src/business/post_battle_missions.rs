//! Source-bound post-battle activity transitions. The caller owns the enclosing
//! WAL transaction and authenticated receipt; this module performs no I/O.
use super::*;

fn n(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("mission activity integer {key}"))
}
fn list<'a>(value: &'a Value, key: &str) -> Result<&'a [Value]> {
    value[key]
        .as_array()
        .map(Vec::as_slice)
        .with_context(|| format!("mission activity array {key}"))
}
fn ids(row: &Value, key: &str) -> Result<BTreeSet<i64>> {
    list(row, key)?
        .iter()
        .map(|v| v.as_i64().context("mission activity target identity"))
        .collect()
}
#[derive(Serialize, Deserialize, Clone)]
struct Detail {
    id: i64,
    kind: i64,
    targets: BTreeSet<i64>,
    party_minimum: i64,
}
/// A compact, immutable index compiled once from the existing decoded master.
/// It does not retain or decode another full master table.
#[derive(Serialize, Deserialize)]
pub struct Policy {
    details: Vec<Detail>,
    servants: BTreeMap<i64, (i64, i64)>,
    ember_cards: BTreeSet<i64>,
}
impl Policy {
    pub fn load(raw: &Value) -> Result<Self> {
        let missions = mission::Policy::load(raw)?;
        let extra: BTreeSet<_> = missions.extra_ids().into_iter().collect();
        let definitions: BTreeMap<_, _> = list(raw, "mstEventMissionConditionDetail")?
            .iter()
            .map(|r| Ok((n(r, "id")?, r)))
            .collect::<Result<_>>()?;
        let mut selected = BTreeSet::new();
        for condition in list(raw, "mstEventMissionCondition")? {
            if extra.contains(&n(condition, "missionId")?) && condition["condType"] == 22 {
                let targets = ids(condition, "targetIds")?;
                // Supported Extra branches are exactly those accepted by the
                // predicate policy, including its event/quest-trait exclusions.
                let supported = targets.iter().all(|id| {
                    definitions.get(id).is_some_and(|d| {
                        let targets = d["targetIds"].as_array();
                        let add = d["addTargetIds"].as_array();
                        d["targetEventIds"].as_array().is_some_and(Vec::is_empty)
                            && d["targetQuestIndividualities"]
                                .as_array()
                                .is_some_and(Vec::is_empty)
                            && match d["missionCondType"].as_i64() {
                                Some(24 | 31) => add.is_some_and(Vec::is_empty),
                                Some(2 | 15 | 19) => {
                                    targets.is_some_and(|t| !t.is_empty())
                                        && add.is_some_and(Vec::is_empty)
                                }
                                Some(18) => {
                                    targets.is_some_and(|t| t.len() == 1)
                                        && d["addTargetIds"] == json!([1])
                                }
                                // Summons are not battle activity. Their support is
                                // still accounted for by the general mission policy.
                                Some(21) => false,
                                _ => false,
                            }
                    })
                });
                if supported {
                    selected.extend(targets);
                }
            }
        }
        let mut details = Vec::new();
        for id in selected {
            let d = definitions[&id];
            let kind = n(d, "missionCondType")?;
            if [2, 15, 18, 19].contains(&kind) {
                details.push(Detail {
                    id,
                    kind,
                    targets: ids(d, "targetIds")?,
                    party_minimum: d["addTargetIds"][0].as_i64().unwrap_or(0),
                });
            }
        }
        let ember_cards = ids(
            definitions.get(&2002720).context("weekly ember detail")?,
            "targetIds",
        )?;
        ensure!(!ember_cards.is_empty(), "weekly ember targets required");
        let servants = list(raw, "mstSvt")?
            .iter()
            .map(|r| Ok((n(r, "id")?, (n(r, "type")?, n(r, "classId")?))))
            .collect::<Result<_>>()?;
        Ok(Self {
            details,
            servants,
            ember_cards,
        })
    }
    /// Expand the frozen initial enemy roster by uniqueId, never userSvtId.
    /// Reused actor/stat rows across waves are legitimate distinct enemies.
    pub fn enemy_ids(battle: &Value) -> Result<Vec<i64>> {
        let actors = actor_index(battle)?;
        Ok(enemy_index(battle, &actors)?.into_keys().collect())
    }
    /// Nonstandard wins carry no verified enemy-death list.
    pub fn victory_deaths(battle: &Value, report: &Value) -> Result<Vec<i64>> {
        match n(report, "winResult")? {
            1 => Self::enemy_ids(battle),
            2 | 3 => Ok(Vec::new()),
            _ => bail!("unsupported victory reason"),
        }
    }
    /// Plan weekly and Extra gains. No caller state changes on validation error.
    /// Exactly-once execution belongs to the parent battle receipt transaction.
    pub fn record(
        &self,
        tables: &Value,
        counters: &BTreeMap<String, i64>,
        battle: &Value,
        at: i64,
        defeated_unique_ids: &[i64],
        drops: &[Value],
    ) -> Result<BTreeMap<String, i64>> {
        let timer = super::performance::Trace::new("mission.record", true);
        let scope = n(&tables["userGame"][0], "userId")?;
        ensure!(
            scope > 0 && at > 0 && n(battle, "userId")? == scope,
            "battle mission owner/time"
        );
        let actors = actor_index(battle)?;
        let enemies = enemy_index(battle, &actors)?;
        let defeated: BTreeSet<_> = defeated_unique_ids.iter().copied().collect();
        ensure!(
            defeated.len() == defeated_unique_ids.len()
                && defeated.iter().all(|id| enemies.contains_key(id)),
            "unique frozen enemy deaths required"
        );
        for drop in drops {
            ensure!(
                [1, 2].contains(&n(drop, "type")?)
                    && n(drop, "objectId")? > 0
                    && (1..=i64::from(i32::MAX)).contains(&n(drop, "num")?),
                "delivered mission loot required"
            );
        }
        let mut classes = Vec::new();
        for slot in list(&battle["battleInfo"]["myDeck"], "svts")? {
            let id = n(slot, "userSvtId")?;
            if id != 0 {
                let actor = actors.get(&id).context("frozen mission party actor")?;
                classes.push(self.servants.get(&n(actor, "svtId")?).map_or(0, |s| s.1));
            }
        }
        let retained: BTreeMap<_, _> = list(tables, "userEventMissionConditionDetail")?
            .iter()
            .map(|r| Ok((n(r, "conditionDetailId")?, n(r, "progressNum")?)))
            .collect::<Result<_>>()?;
        let mut result = counters.clone();
        let week = periodic::week_start(at);
        let base = format!("weekly-master:v1:{scope}:");
        let head = format!("{base}head");
        validate_weekly(counters, &base, week)?;
        let stem = format!("{base}{week}:");
        let man = defeated
            .iter()
            .filter(|id| enemies[*id].1.contains(&202))
            .count() as i64;
        let humanoid = defeated
            .iter()
            .filter(|id| enemies[*id].1.contains(&2001))
            .count() as i64;
        let ember = loot(drops, &self.ember_cards)?;
        for (name, gain) in [
            ("quests", 1),
            ("man_enemies", man),
            ("humanoid_enemies", humanoid),
            ("ember_cards", ember),
        ] {
            let key = format!("{stem}metric:{name}");
            if counters.get(&head) == Some(&week) {
                ensure!(
                    counters.contains_key(&key),
                    "weekly period counters incomplete"
                );
            }
            let old = result.get(&key).copied().unwrap_or(0);
            result.insert(key, checked_gain(old, gain)?);
        }
        for id in 2003710..=2003716 {
            let key = format!("{stem}claim:{id}");
            if counters.get(&head) == Some(&week) {
                ensure!(
                    counters.contains_key(&key),
                    "weekly claim counters incomplete"
                );
            }
            ensure!(
                [0, 1].contains(result.entry(key).or_insert(0)),
                "weekly claim counter differs"
            );
        }
        result.insert(head, week);
        for detail in &self.details {
            let gain = match detail.kind {
                2 => defeated
                    .iter()
                    .filter(|id| !enemies[*id].1.is_disjoint(&detail.targets))
                    .count() as i64,
                15 => defeated
                    .iter()
                    .filter(|id| {
                        let actor = actors[&enemies[*id].0];
                        self.servants
                            .get(&actor["svtId"].as_i64().unwrap_or(0))
                            .is_some_and(|(kind, class)| {
                                [1, 2, 5, 9].contains(kind) && detail.targets.contains(class)
                            })
                    })
                    .count() as i64,
                18 => i64::from(
                    classes
                        .iter()
                        .filter(|class| detail.targets.contains(*class))
                        .count() as i64
                        >= detail.party_minimum,
                ),
                19 => loot(drops, &detail.targets)?,
                _ => unreachable!(),
            };
            let key = format!("master-mission:v2:detail:{}", detail.id);
            let old = retained
                .get(&detail.id)
                .copied()
                .unwrap_or(0)
                .max(result.get(&key).copied().unwrap_or(0));
            let value = checked_gain(old, gain)?;
            if gain != 0 {
                result.insert(key, value);
            }
        }
        timer.mark("complete");
        Ok(result)
    }
}
fn checked_gain(old: i64, gain: i64) -> Result<i64> {
    let value = old.checked_add(gain).context("mission activity overflow")?;
    ensure!(
        old >= 0 && gain >= 0 && value <= i64::from(i32::MAX),
        "mission activity counter overflow"
    );
    Ok(value)
}
fn loot(drops: &[Value], targets: &BTreeSet<i64>) -> Result<i64> {
    drops
        .iter()
        .filter(|r| {
            r["type"] == 1
                && r["objectId"]
                    .as_i64()
                    .is_some_and(|id| targets.contains(&id))
        })
        .try_fold(0_i64, |sum, r| {
            sum.checked_add(n(r, "num")?)
                .context("mission loot overflow")
        })
}
fn actor_index(battle: &Value) -> Result<BTreeMap<i64, &Value>> {
    let rows = list(&battle["battleInfo"], "userSvt")?;
    let actors: BTreeMap<_, _> = rows
        .iter()
        .map(|r| Ok((n(r, "id")?, r)))
        .collect::<Result<_>>()?;
    ensure!(
        actors.len() == rows.len(),
        "frozen battle actor identities differ"
    );
    Ok(actors)
}
type EnemyIndex = BTreeMap<i64, (i64, BTreeSet<i64>)>;
fn enemy_index(battle: &Value, actors: &BTreeMap<i64, &Value>) -> Result<EnemyIndex> {
    let mut enemies = BTreeMap::new();
    for deck in list(&battle["battleInfo"], "enemyDeck")? {
        for slot in list(deck, "svts")? {
            let id = n(slot, "uniqueId")?;
            let user_svt = n(slot, "userSvtId")?;
            let actor = actors
                .get(&user_svt)
                .context("frozen enemy actor reference")?;
            ensure!(
                id > 0
                    && enemies
                        .insert(id, (user_svt, ids(actor, "individuality")?))
                        .is_none(),
                "frozen enemy unique IDs differ"
            );
        }
    }
    Ok(enemies)
}

fn validate_weekly(counters: &BTreeMap<String, i64>, base: &str, current: i64) -> Result<()> {
    let keys: Vec<_> = counters
        .keys()
        .filter(|key| key.starts_with(base))
        .collect();
    if keys.is_empty() {
        return Ok(());
    }
    let head = *counters
        .get(&format!("{base}head"))
        .context("weekly period head missing")?;
    ensure!(head <= current, "weekly clock moved backwards");
    let mut weeks = BTreeSet::new();
    for key in &keys {
        if key.as_str() == format!("{base}head") {
            continue;
        }
        let parts: Vec<_> = key[base.len()..].split(':').collect();
        ensure!(parts.len() == 3, "weekly counter identity differs");
        let week: i64 = parts[0].parse().context("weekly counter period")?;
        ensure!(
            week >= 0 && week.to_string() == parts[0] && week <= head,
            "weekly counter identity differs"
        );
        weeks.insert(week);
    }
    ensure!(weeks.contains(&head), "weekly head has no counter period");
    for week in weeks {
        ensure!(
            (week + 32400).rem_euclid(604800) == 345600,
            "weekly state identity differs"
        );
        let stem = format!("{base}{week}:");
        let mut expected: BTreeSet<_> =
            ["quests", "man_enemies", "humanoid_enemies", "ember_cards"]
                .into_iter()
                .map(|name| format!("{stem}metric:{name}"))
                .collect();
        expected.extend((2003710..=2003716).map(|id| format!("{stem}claim:{id}")));
        let actual: BTreeSet<_> = keys
            .iter()
            .filter(|key| key.starts_with(&stem))
            .map(|key| (*key).clone())
            .collect();
        ensure!(actual == expected, "weekly period counters incomplete");
        let metric = |name: &str| counters[&format!("{stem}metric:{name}")];
        for name in ["quests", "man_enemies", "humanoid_enemies", "ember_cards"] {
            checked_gain(metric(name), 0)?;
        }
        let values = [
            metric("man_enemies").min(15),
            metric("humanoid_enemies").min(15),
            metric("ember_cards").min(15),
            metric("ember_cards").min(30),
            metric("quests").min(5),
            metric("quests").min(10),
        ];
        let targets = [15, 15, 15, 30, 5, 10];
        let complete = values
            .iter()
            .zip(targets)
            .filter(|(v, t)| **v >= *t)
            .count() as i64;
        for id in 2003710..=2003716 {
            let claim = counters[&format!("{stem}claim:{id}")];
            ensure!([0, 1].contains(&claim), "weekly claim counter differs");
            let achieved = if id == 2003710 {
                complete >= 6
            } else {
                let i = (id - 2003711) as usize;
                values[i] >= targets[i]
            };
            ensure!(
                claim == 0 || achieved,
                "weekly claimed mission is incomplete"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn policy() -> Policy {
        Policy {
            details: vec![
                Detail {
                    id: 1,
                    kind: 2,
                    targets: BTreeSet::from([202]),
                    party_minimum: 0,
                },
                Detail {
                    id: 2,
                    kind: 15,
                    targets: BTreeSet::from([1]),
                    party_minimum: 0,
                },
                Detail {
                    id: 3,
                    kind: 18,
                    targets: BTreeSet::from([1]),
                    party_minimum: 1,
                },
                Detail {
                    id: 4,
                    kind: 19,
                    targets: BTreeSet::from([900]),
                    party_minimum: 0,
                },
            ],
            servants: BTreeMap::from([(100, (1, 1)), (101, (4, 1)), (102, (9, 1))]),
            ember_cards: BTreeSet::from([900]),
        }
    }
    fn tables() -> Value {
        json!({"userGame":[{"userId":7}],"userEventMissionConditionDetail":[{"conditionDetailId":1,"progressNum":15}]})
    }
    fn battle() -> Value {
        json!({"userId":7,"battleInfo":{
            "userSvt":[{"id":1,"svtId":100,"individuality":[]},{"id":2,"svtId":101,"individuality":[202,2001]},{"id":3,"svtId":102,"individuality":[202]}],
            "myDeck":{"svts":[{"userSvtId":1},{"userSvtId":0}]},
            "enemyDeck":[{"svts":[{"uniqueId":11,"userSvtId":2},{"uniqueId":12,"userSvtId":2}]},{"svts":[{"uniqueId":13,"userSvtId":3}]}]
        }})
    }
    #[test]
    fn scripted_clear_has_no_authenticated_kills() -> Result<()> {
        let at = 1796980000;
        let stem = format!("weekly-master:v1:7:{}:metric:", periodic::week_start(at));
        assert_eq!(
            Policy::victory_deaths(&battle(), &json!({"winResult":1}))?,
            [11, 12, 13]
        );
        for reason in [2, 3] {
            let defeated = Policy::victory_deaths(&battle(), &json!({"winResult":reason}))?;
            let counters = policy().record(
                &tables(),
                &BTreeMap::new(),
                &battle(),
                at,
                &defeated,
                &[json!({"type":1,"objectId":900,"num":3})],
            )?;
            assert_eq!(counters[&format!("{stem}quests")], 1);
            assert_eq!(counters[&format!("{stem}man_enemies")], 0);
            assert_eq!(counters[&format!("{stem}humanoid_enemies")], 0);
            assert_eq!(counters[&format!("{stem}ember_cards")], 3);
            assert!(!counters.contains_key("master-mission:v2:detail:1"));
            assert_eq!(counters["master-mission:v2:detail:3"], 1);
        }
        assert!(Policy::victory_deaths(&battle(), &json!({"winResult":0})).is_err());
        Ok(())
    }
    #[test]
    fn frozen_slots_retained_floor_party_and_actual_loot() -> Result<()> {
        let at = 1796980000;
        let result = policy().record(
            &tables(),
            &BTreeMap::new(),
            &battle(),
            at,
            &[11, 12, 13],
            &[
                json!({"type":1,"objectId":900,"num":3}),
                json!({"type":2,"objectId":900,"num":8}),
            ],
        )?;
        assert_eq!(result["master-mission:v2:detail:1"], 18);
        // Ordinary enemy type4 is excluded from IsServantCollection, even if
        // its class matches. Type9 is included by native mask0x226.
        assert_eq!(result["master-mission:v2:detail:2"], 1);
        assert_eq!(result["master-mission:v2:detail:3"], 1);
        assert_eq!(result["master-mission:v2:detail:4"], 3);
        let stem = format!("weekly-master:v1:7:{}:metric:", periodic::week_start(at));
        assert_eq!(result[&format!("{stem}quests")], 1);
        assert_eq!(result[&format!("{stem}man_enemies")], 3);
        assert_eq!(result[&format!("{stem}humanoid_enemies")], 2);
        assert_eq!(result[&format!("{stem}ember_cards")], 3);
        assert!(!result.keys().any(|k| k.contains(":daily:")));
        Ok(())
    }
    #[test]
    fn special_finish_counts_no_unverified_deaths() -> Result<()> {
        let counts =
            policy().record(&tables(), &BTreeMap::new(), &battle(), 1796980000, &[], &[])?;
        assert!(!counts.contains_key("master-mission:v2:detail:1"));
        assert!(!counts.contains_key("master-mission:v2:detail:2"));
        assert_eq!(counts["master-mission:v2:detail:3"], 1);
        Ok(())
    }
    #[test]
    fn malformed_or_overflow_activity_rejects_without_mutation() {
        let at = 1796980000;
        let counts = BTreeMap::from([(
            "master-mission:v2:detail:1".to_string(),
            i64::from(i32::MAX),
        )]);
        let before = counts.clone();
        assert!(
            policy()
                .record(&tables(), &counts, &battle(), at, &[11], &[])
                .is_err()
        );
        assert_eq!(counts, before);
        for deaths in [vec![11, 11], vec![999]] {
            assert!(
                policy()
                    .record(&tables(), &BTreeMap::new(), &battle(), at, &deaths, &[])
                    .is_err()
            );
        }
        let mut duplicate = battle();
        duplicate["battleInfo"]["enemyDeck"][0]["svts"][1]["uniqueId"] = json!(11);
        assert!(Policy::enemy_ids(&duplicate).is_err());
        assert!(
            policy()
                .record(
                    &tables(),
                    &BTreeMap::new(),
                    &battle(),
                    at,
                    &[],
                    &[json!({"type":1,"objectId":900,"num":0})]
                )
                .is_err()
        );
    }
    #[test]
    fn weekly_rollover_preserves_archive_and_refuses_time_reversal() -> Result<()> {
        let at = 1796980000;
        let first = policy().record(&tables(), &BTreeMap::new(), &battle(), at, &[11], &[])?;
        let second = policy().record(&tables(), &first, &battle(), at + 604800, &[], &[])?;
        for (key, value) in &first {
            if key.contains(":metric:") || key.contains(":claim:") {
                assert_eq!(second[key], *value);
            }
        }
        assert!(
            policy()
                .record(&tables(), &second, &battle(), at, &[], &[])
                .is_err()
        );
        let mut corrupt = first;
        corrupt.insert(
            format!(
                "weekly-master:v1:7:{}:claim:2003710",
                periodic::week_start(at)
            ),
            1,
        );
        assert!(
            policy()
                .record(&tables(), &corrupt, &battle(), at, &[], &[])
                .is_err()
        );
        Ok(())
    }
    #[test]
    fn wal_commits_battle_missions_counters_and_receipt_together_or_none() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let hot_path = directory.path().join("hot.sqlite");
        let cold_path = directory.path().join("cold.sqlite");
        let mut before = tables();
        before["userEventMissionConditionDetail"]
            .as_array_mut()
            .context("retained details")?
            .push(json!({"conditionDetailId":1,"progressNum":0,"missionTargetId":10001}));
        before["battle"] = json!([battle()]);
        before["userQuest"] =
            json!([{ "questId":10,"clearNum":0,"questPhase":1,"status":0,"expireAt":0 }]);
        before["userEventMission"] = json!([]);
        before["userEventMissionFix"] = json!([]);
        before["untouchedArchive"] = json!([{ "proof":"retained" }]);
        // A source-shaped permanent mission whose native trait detail is
        // completed by one authenticated death. No full master or private data.
        let raw = json!({
            "mstSvt":[],"mstQuest":[],"mstGacha":[],"mstSvtLimit":[],
            "mstItem":[{"id":16,"eventId":0}],
            "mstEventMission":[{"id":501,"type":4,"missionTargetId":10001,"giftId":7}],
            "mstGift":[{"id":7,"type":2,"objectId":16,"num":3,"args":[],"isAdd":false,"eventGroupId":0,"fromType":0}],
            "mstEventMissionCondition":[{"missionId":501,"missionProgressType":4,"condGroup":1,"condType":22,"targetIds":[1],"targetNum":1}],
            "mstEventMissionConditionDetail":[{"id":1,"missionCondType":2,"targetIds":[202],"addTargetIds":[],"targetEventIds":[],"targetQuestIndividualities":[]}]
        });
        let missions = mission::Policy::load(&raw)?;
        assert_eq!(missions.extra_ids(), vec![501]);
        lsg_store::create_account(&hot_path, &cold_path, &before)?;
        let (mut hot, cold) = lsg_store::open_pair(&hot_path, &cold_path)?;
        let mode: String = hot.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
        assert_eq!(mode, "wal");
        let observer = lsg_store::readonly(&hot_path)?;
        let at = 1796980000;
        let mut counts = policy().record(&before, &BTreeMap::new(), &battle(), at, &[11], &[])?;
        assert!(record_daily_victory(&mut counts, 7, at, "atomic-win-1")?);
        let mut after = before.clone();
        after["battle"] = json!([]);
        after["userQuest"][0]["clearNum"] = json!(1);
        missions.project_into(&mut after, &counts, at)?;
        periodic::weekly_project(&mut after, &counts, at)?;
        assert_eq!(
            after["userEventMissionConditionDetail"]
                .as_array()
                .context("projected details")?
                .iter()
                .find(|row| row["conditionDetailId"] == 1 && row["missionTargetId"] == 10001)
                .context("permanent detail")?["progressNum"],
            1
        );
        assert_eq!(
            after["userEventMission"]
                .as_array()
                .context("missions")?
                .iter()
                .find(|r| r["missionId"] == 501)
                .context("Extra mission")?["missionProgressType"],
            4
        );
        let receipt =
            BTreeMap::from([("operation:atomic-win-1".into(), "committed-result".into())]);
        let changes = after.as_object().context("atomic proposal")?;
        // Fail after account-table and operation-receipt writes, while inserting
        // mission counters. SQLite must roll back the entire WAL transaction.
        hot.execute_batch("CREATE TEMP TRIGGER reject_mission_counter BEFORE INSERT ON counters BEGIN SELECT RAISE(ABORT,'injected mission counter failure'); END;")?;
        assert!(
            lsg_store::commit_operation(
                &mut hot,
                0,
                changes,
                &receipt,
                &counts,
                &json!({"battle":"atomic-win-1"})
            )
            .is_err()
        );
        assert_eq!(lsg_store::state(&observer)?, before);
        assert_eq!(revision(&observer)?, 0);
        assert_eq!(
            observer.query_row::<i64, _, _>("SELECT count(*) FROM counters", [], |r| r.get(0))?,
            0
        );
        assert_eq!(
            observer.query_row::<i64, _, _>(
                "SELECT count(*) FROM metadata WHERE k='operation:atomic-win-1'",
                [],
                |r| r.get(0)
            )?,
            0
        );
        assert_eq!(
            observer.query_row::<i64, _, _>("SELECT count(*) FROM outbox", [], |r| r.get(0))?,
            0
        );
        hot.execute_batch("DROP TRIGGER reject_mission_counter")?;
        // A reader pinned before commit continues to observe the whole old
        // state. Releasing the snapshot exposes the whole new state at once.
        observer.execute_batch("BEGIN")?;
        assert_eq!(lsg_store::state(&observer)?, before);
        assert_eq!(
            lsg_store::commit_operation(
                &mut hot,
                0,
                changes,
                &receipt,
                &counts,
                &json!({"battle":"atomic-win-1"})
            )?,
            1
        );
        assert_eq!(lsg_store::state(&observer)?, before);
        assert_eq!(revision(&observer)?, 0);
        observer.execute_batch("COMMIT")?;
        assert_eq!(lsg_store::state(&observer)?, after);
        assert_eq!(revision(&observer)?, 1);
        let stored: BTreeMap<String, i64> = observer
            .prepare("SELECT k,v FROM counters")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(stored, counts);
        assert_eq!(
            metadata(&observer, "operation:atomic-win-1")?,
            Some("committed-result".into())
        );
        // A stale settlement loses CAS before any table/counter writes, and the
        // same authenticated daily receipt refuses to increment a second time.
        assert!(
            lsg_store::commit_operation(
                &mut hot,
                0,
                changes,
                &receipt,
                &counts,
                &json!({"battle":"atomic-win-1"})
            )
            .is_err()
        );
        let mut replay = stored.clone();
        assert!(!record_daily_victory(
            &mut replay,
            7,
            at + 60,
            "atomic-win-1"
        )?);
        assert_eq!(replay, stored);
        assert_eq!(revision(&observer)?, 1);
        assert_eq!(
            observer.query_row::<i64, _, _>("SELECT count(*) FROM outbox", [], |r| r.get(0))?,
            1
        );
        drop((hot, cold, observer));
        let (hot, _cold) = lsg_store::open_pair(&hot_path, &cold_path)?;
        assert_eq!(lsg_store::state(&hot)?, after);
        assert_eq!(revision(&hot)?, 1);
        let restarted: BTreeMap<String, i64> = hot
            .prepare("SELECT k,v FROM counters")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        assert_eq!(restarted, stored);
        Ok(())
    }
}
