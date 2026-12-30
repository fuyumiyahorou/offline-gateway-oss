//! Source-row release predicates. Indexes borrow the one decoded master tree.
//! Entry/phase sequencing and reward settlement are separate transaction steps.
use super::*;

fn n(row: &Value, key: &str) -> i64 {
    row[key].as_i64().unwrap_or(0)
}
fn list<'a>(value: &'a Value, table: &str) -> impl Iterator<Item = &'a Value> {
    value[table].as_array().into_iter().flatten()
}

/// Permanent interlude, rank-up and advanced quests, matching ServantQuestRelease.
/// This owns references and small indexes, never another decoded master.
pub struct ServantRelease<'a> {
    master: &'a Value,
    quests: BTreeMap<i64, &'a Value>,
    phases: BTreeMap<i64, BTreeSet<i64>>,
    releases: BTreeMap<i64, Vec<&'a Value>>,
}

impl<'a> ServantRelease<'a> {
    pub fn new(master: &'a Value) -> Result<Self> {
        let spots: BTreeMap<_, _> = list(master, "mstSpot")
            .map(|r| (n(r, "id"), n(r, "warId")))
            .collect();
        let quests: BTreeMap<_, _> = list(master, "mstQuest")
            .filter(|r| {
                (r["type"] == 3 && spots.contains_key(&n(r, "spotId")))
                    || (r["id"] == 91800101 && r["type"] == 5 && r["spotId"] == 10619)
                    || spots
                        .get(&n(r, "spotId"))
                        .is_some_and(|w| [1001, 1003, 1006].contains(w))
            })
            .map(|r| (n(r, "id"), r))
            .collect();
        let mut phases: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
        for row in list(master, "mstQuestPhase") {
            if quests.contains_key(&n(row, "questId")) {
                phases
                    .entry(n(row, "questId"))
                    .or_default()
                    .insert(n(row, "phase"));
            }
        }
        let mut releases: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
        for row in list(master, "mstQuestRelease") {
            if quests.contains_key(&n(row, "questId")) {
                ensure!(
                    [1, 7, 8, 9, 12, 36, 46, 113].contains(&n(row, "type"))
                        && row["openLimit"] == 0,
                    "unreviewed servant quest release grouping"
                );
                releases.entry(n(row, "questId")).or_default().push(row);
            }
        }
        Ok(Self {
            master,
            quests,
            phases,
            releases,
        })
    }

    /// Return every atom in original source order, retaining the full conjunction.
    pub fn observe(
        &self,
        tables: &Value,
        scope: i64,
        quest: i64,
        phase: i64,
        at: i64,
    ) -> Result<Value> {
        ensure!(
            scope > 0 && at > 0,
            "positive authenticated scope and clock required"
        );
        for name in ["userGame", "tblUserGame"] {
            let rows = rows(tables, name)?;
            ensure!(
                rows.len() == 1 && rows[0]["userId"] == scope,
                "account scope mismatch"
            );
        }
        let definition = self
            .quests
            .get(&quest)
            .context("unknown permanent servant quest")?;
        ensure!(
            self.phases.get(&quest).is_some_and(|p| p.contains(&phase)),
            "unknown servant quest phase"
        );
        let mut progress = BTreeMap::new();
        let mut collections = BTreeMap::new();
        for (name, key, index) in [
            ("userQuest", "questId", &mut progress),
            ("userSvtCollection", "svtId", &mut collections),
        ] {
            for row in rows(tables, name)? {
                ensure!(
                    row["userId"] == scope && index.insert(n(row, key), row).is_none(),
                    "unique owned servant quest facts required"
                );
            }
        }
        let clear = |target: i64| {
            progress.get(&target).is_some_and(|r| {
                n(r, "clearNum") > 0 && n(r, "status") & 2 == 0 && n(r, "expireAt") == 0
            })
        };
        let completed = clear(quest);
        let mut observations = Vec::new();
        for row in self.releases.get(&quest).into_iter().flatten() {
            let kind = n(row, "type");
            let target = n(row, "targetId");
            let value = n(row, "value");
            let collection = collections.get(&target);
            let satisfied = match kind {
                1 => clear(target),
                36 => !clear(target),
                7..=9 if completed => true,
                8 => collection.is_some_and(|r| r["status"] == 2),
                7 | 9 => {
                    let field = if kind == 7 {
                        "maxLimitCount"
                    } else {
                        "friendshipRank"
                    };
                    let actual = collection
                        .map_or(Some(0), |r| r.get(field).map_or(Some(0), Value::as_i64))
                        .context("integer collection threshold required")?;
                    ensure!(
                        actual >= 0 && value >= 0,
                        "valid collection threshold required"
                    );
                    actual >= value
                }
                12 => {
                    ensure!(
                        target == 0 && value == 0,
                        "exact source quest date predicate required"
                    );
                    n(definition, "openedAt") <= at && at < n(definition, "closedAt")
                }
                46 => progress
                    .get(&target)
                    .is_some_and(|r| n(r, "expireAt") == 0 && n(r, "questPhase") >= value),
                113 => {
                    ensure!(
                        target == 94098400 && value == 1,
                        "unreviewed servant common release"
                    );
                    let source: Vec<_> = list(self.master, "mstCommonRelease")
                        .filter(|r| r["id"] == target)
                        .collect();
                    let actual: BTreeSet<_> = source
                        .iter()
                        .map(|r| {
                            (
                                n(r, "condType"),
                                n(r, "condId"),
                                n(r, "condNum"),
                                n(r, "condGroup"),
                            )
                        })
                        .collect();
                    ensure!(
                        source.len() == 2
                            && actual
                                == BTreeSet::from([(47, 94082524, 2, 0), (47, 94097624, 2, 0)]),
                        "common release source predicates changed"
                    );
                    [94082524, 94097624].into_iter().all(|q| {
                        !progress
                            .get(&q)
                            .is_some_and(|r| n(r, "expireAt") == 0 && n(r, "questPhase") >= 2)
                    })
                }
                _ => bail!("unreviewed servant release kind"),
            };
            observations.push(json!({"source":row,"satisfied":satisfied}));
        }
        Ok(
            json!({"conditions":observations,"predicate_value":observations.iter().all(|r| r["satisfied"] == true)}),
        )
    }
}

/// Stream oracle vectors through a single borrowed-master evaluator.
pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    let master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    let release = ServantRelease::new(&master)?;
    let file = std::fs::File::open(path)?;
    let mut count = 0;
    let mut quests = BTreeSet::new();
    let mut outcomes = [0, 0];
    for case in
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>()
    {
        let case = case?;
        let scope = case["scope"].as_i64().context("oracle scope")?;
        let quest = case["key"][0].as_i64().context("oracle quest")?;
        let phase = case["key"][1].as_i64().context("oracle phase")?;
        let at = case["at"].as_i64().context("oracle clock")?;
        let actual = release.observe(&case["tables"], scope, quest, phase, at);
        if case["reject"] == true {
            ensure!(
                actual.is_err(),
                "expected oracle rejection: {}",
                case["label"]
            );
        } else {
            let actual = actual.with_context(|| format!("oracle case {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "oracle mismatch {}: actual {actual}, expected {}",
                case["label"],
                case["expected"]
            );
            outcomes[usize::from(actual["predicate_value"] == true)] += 1;
        }
        quests.insert(quest);
        count += 1;
    }
    ensure!(
        count > 0 && quests.len() == release.quests.len(),
        "incomplete servant release vector catalog"
    );
    Ok(
        json!({"passed":true,"cases":count,"quests":quests.len(),"allowed":outcomes[1],"closed":outcomes[0],"single_decoded_master":true}),
    )
}
