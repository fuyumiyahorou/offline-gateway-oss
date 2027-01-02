//! Compact, pinned source rules and deterministic weekly no-replacement deck.
use super::*;
use economy_rules::{Economy, pickup_result};
pub const CATEGORIES: [&str; 6] = ["svt5", "svt4", "svt3", "ce5", "ce4", "ce3"];
#[derive(Clone, Deserialize, Serialize)]
pub struct Card {
    pub id: i64,
    pub category: String,
    pub weight: u64,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Pool {
    pub gacha_id: i64,
    pub variant_key: String,
    pub pickup_target_svt_id: i64,
    pub category_weights: BTreeMap<String, u64>,
    pub cards: Vec<Card>,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct DeckEntry {
    pub gacha_id: i64,
    pub target_id: i64,
    pub class_id: i64,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Catalog {
    #[serde(default)]
    pub friend_profiles: Vec<FriendProfile>,
    #[serde(default)]
    pub story_roster: Value,
    #[serde(default)]
    pub grand_branches: Vec<Value>,
    #[serde(default)]
    pub tutorial: Value,
    pub format: String,
    pub master_sha256: String,
    pub definition_sha256: String,
    pub chapter_policy_sha256: String,
    #[serde(default)]
    pub chapter_titles: BTreeMap<String, String>,
    #[serde(default)]
    pub pool_target_names: BTreeMap<String, String>,
    pub b_entries: Vec<DeckEntry>,
    pub chapter_pools: BTreeMap<String, Vec<i64>>,
    pub event_pools: BTreeMap<String, Vec<i64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expansion_pools: Vec<i64>,
    pub pools: Vec<Pool>,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct FriendEntry {
    pub gift_id: i64,
    pub category: String,
    pub object_id: i64,
    pub weight: u64,
}
#[derive(Clone, Deserialize, Serialize)]
pub struct FriendProfile {
    pub active_svt4_ids: Vec<i64>,
    pub entries: Vec<FriendEntry>,
}
// Legacy event lists were truncated after one or two pickups. These are
// reviewed target IDs, not banner IDs. Resolve against the current pack's
// own one-target deck, retaining authored variants, weights and pity keys.
fn history_targets(event: &str) -> &'static [i64] {
    match event {
        "80088" => &[700600, 602100, 702300],
        "80294" | "80326" => &[103300, 2300400, 2500700],
        "80363" => &[403800, 201100, 200200],
        "80381" => &[404800, 204600, 2500200],
        "80384" => &[2800300, 1001000, 704300, 901400],
        "80400" => &[604600, 2501000, 204000, 504200, 404300],
        "80422" => &[204700, 1100700, 305000, 201500],
        "80439" => &[205000, 404300, 400200, 501900],
        "80442" => &[704700, 2800100, 901700, 604700],
        "80460" => &[701400, 100100],
        "80480" => &[1001700, 501900, 204000],
        "80558" => &[604700, 2301100, 205400, 106300],
        "80559" => &[405700, 103700, 705000],
        "80599" => &[505900, 303200, 2500200, 1001800, 703200],
        "80604" => &[
            106600, 2501000, 203100, 305400, 702000, 201100, 603600, 404300, 403700, 401200,
            300400, 204600, 201500, 402900, 700700, 300800, 703200, 104200,
        ],
        "80606" => &[105300, 704000, 900600, 601800],
        "80611" => &[103700, 500300, 2500400, 302400, 203200, 402700, 703600],
        "80612" => &[
            1002200, 306400, 104900, 403200, 302000, 400300, 102900, 701400, 2300600, 205300,
            2500500, 2500600, 1001800,
        ],
        "80614" => &[
            705300, 2301200, 2801000, 1102300, 405900, 1000900, 603100, 405500,
        ],
        "80627" => &[
            705400, 205300, 600500, 2501100, 401800, 704000, 604900, 2500700, 306200, 600800,
            604600, 1000800, 2501000,
        ],
        _ => &[],
    }
}

impl Catalog {
    pub fn story_pool(&self, tables: &Value) -> Result<(Pool, Vec<i64>)> {
        use super::training::{list, n};
        let mut members = self.story_roster["base_members"]
            .as_array()
            .cloned()
            .context("story base roster")?;
        let mut adjusts = Vec::new();
        for group in self.story_roster["unlocks"]
            .as_array()
            .context("story unlocks")?
        {
            if list(tables, "userQuest").any(|r| {
                r["questId"] == group["quest_id"]
                    && r["clearNum"].as_i64().is_some_and(|v| v > 0)
                    && r["status"].as_i64().is_some_and(|v| v & 2 == 0)
                    && r["expireAt"] == 0
            }) {
                members.extend(
                    group["members"]
                        .as_array()
                        .cloned()
                        .context("story unlock members")?,
                );
                adjusts.push(n(group, "adjust_id")?);
            }
        }
        members.sort_by_key(|r| r["id"].as_i64().unwrap_or(0));
        let category_weights = BTreeMap::from([
            ("svt5".into(), 1000),
            ("svt4".into(), 3000),
            ("svt3".into(), 40000),
            ("ce5".into(), 4000),
            ("ce4".into(), 12000),
            ("ce3".into(), 40000),
        ]);
        let mut sizes: BTreeMap<String, u64> = BTreeMap::new();
        for row in &members {
            *sizes
                .entry(row["category"].as_str().context("story category")?.into())
                .or_default() += 1;
        }
        let gcd = |mut a: u64, mut b: u64| {
            while b != 0 {
                let r = a % b;
                a = b;
                b = r;
            }
            a
        };
        let scale = sizes.values().try_fold(1_u64, |total, count| {
            total
                .checked_mul(*count / gcd(total, *count))
                .context("story weight scale overflow")
        })?;
        let mut cards = Vec::new();
        for row in members {
            let category = row["category"]
                .as_str()
                .context("story card category")?
                .to_owned();
            let weight = category_weights[&category] * scale / sizes[&category];
            cards.push(Card {
                id: n(&row, "id")?,
                category,
                weight,
            });
        }
        adjusts.sort();
        Ok((
            Pool {
                gacha_id: 21001,
                variant_key: self.story_roster["variant_key"]
                    .as_str()
                    .context("story variant")?
                    .into(),
                pickup_target_svt_id: 0,
                category_weights,
                cards,
            },
            adjusts,
        ))
    }
    pub fn project_master(
        &self,
        master: &Value,
        active: &[i64],
        weekly: &[i64],
        at: i64,
        mode: Economy,
    ) -> Result<Value> {
        let mut view = master.clone();
        let mut wanted: BTreeSet<_> = active.iter().copied().collect();
        wanted.extend([1, 21001]);
        let mut middle: Vec<_> = active
            .iter()
            .copied()
            .filter(|id| !weekly.contains(id))
            .collect();
        middle.dedup();
        let dependencies: BTreeSet<_> = master["mstGacha"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["id"].as_i64().is_some_and(|id| wanted.contains(&id)))
            .filter_map(|r| r["beforeGachaId"].as_i64())
            .filter(|id| *id > 0 && !wanted.contains(id))
            .collect();
        ensure!(
            dependencies.iter().all(|id| *id == 101),
            "unsupported gacha prerequisite"
        );
        wanted.extend(dependencies.iter().copied());
        let mut projected = Vec::new();
        let week = ((at + 5 * 3600).div_euclid(86400) + 3).div_euclid(7);
        let start = (week * 7 - 3) * 86400 - 5 * 3600;
        for source in master["mstGacha"].as_array().context("gacha master")? {
            let id = source["id"].as_i64().context("gacha id")?;
            if !wanted.contains(&id) {
                continue;
            }
            let mut row = source.clone();
            if dependencies.contains(&id) {
                row["openedAt"] = json!(1);
                row["closedAt"] = json!(2);
                projected.push(row);
                continue;
            }
            if row["type"] == 1 && id != 101 {
                row["flag"] = json!(row["flag"].as_i64().context("gacha flag")? & !32);
                row["gachaListGroupId"] = json!(0);
                row["featurePickupRarityGroupId"] = json!(0);
            }
            row["priority"] = json!(
                if let Some(position) = weekly.iter().position(|gid| *gid == id) {
                    4000000 - position as i64
                } else if id == 21001 {
                    1001
                } else if id == 1 {
                    1
                } else {
                    3000000 - middle.iter().position(|gid| *gid == id).unwrap_or(0) as i64
                }
            );
            if weekly.contains(&id) {
                row["openedAt"] = json!(start);
                row["closedAt"] = json!(start + 7 * 86400);
            } else {
                row["openedAt"] = json!(1);
                row["closedAt"] = json!(i32::MAX);
            }
            projected.push(row);
        }
        view["mstGacha"] = json!(projected);
        for (name, rows) in view.as_object_mut().context("master object")? {
            if name.starts_with("mstGacha")
                && name != "mstGacha"
                && let Some(rows) = rows.as_array_mut()
            {
                rows.retain(|r| {
                    r.get("gachaId").is_none()
                        || r["gachaId"].as_i64().is_some_and(|id| wanted.contains(&id))
                });
                if name == "mstGachaAppend" {
                    rows.retain(|r| r["idx"] != 3 || r["gachaId"] == 1);
                }
            }
        }
        if mode != Economy::Canonical {
            let groups: BTreeSet<_> = master["mstGachaPickupCollateralGroup"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| {
                    r["gachaId"]
                        .as_i64()
                        .is_some_and(|id| active.contains(&id) && !matches!(id, 1 | 21001))
                })
                .filter_map(|r| r["id"].as_i64())
                .collect();
            for row in rows_mut(&mut view, "mstGachaPickupCollateral")? {
                if row["gachaPickupCollateralGroupId"]
                    .as_i64()
                    .is_some_and(|g| groups.contains(&g))
                    && row["type"] == 1
                    && row["rarity"] == 5
                {
                    row["triggerDrawNum"] = json!(110);
                    if row["maxGetNum"] == 1 {
                        row["maxGetNum"] = json!(0);
                    }
                }
            }
            for row in rows_mut(&mut view, "mstConstant")? {
                if row["value"] == 330
                    && row["name"].as_str().is_some_and(|name| {
                        name.contains("GACHA")
                            || name.contains("PICKUP")
                            || name.contains("COLLATERAL")
                    })
                {
                    row["value"] = json!(110);
                }
            }
        }
        Ok(view)
    }
    pub fn active(
        &self,
        master: &Value,
        tables: &Value,
        counters: &mut BTreeMap<String, i64>,
        at: i64,
    ) -> Result<Vec<i64>> {
        Ok(self.active_with_chapters(master, tables, counters, at)?.0)
    }
    pub fn active_with_chapters(
        &self,
        master: &Value,
        tables: &Value,
        counters: &mut BTreeMap<String, i64>,
        at: i64,
    ) -> Result<(Vec<i64>, Vec<String>)> {
        use super::training::{list, n};
        const MAIN: &[i64] = &[
            100, 101, 102, 103, 104, 105, 106, 107, 108, 300, 301, 302, 303, 304, 305, 306, 307,
            308, 309, 310, 311, 400, 401, 402, 403, 404, 405, 406, 407, 500, 501,
        ];
        let quests: BTreeMap<_, _> = list(master, "mstQuest")
            .filter_map(|r| Some((r["id"].as_i64()?, r)))
            .collect();
        let spots: BTreeMap<_, _> = list(master, "mstSpot")
            .filter_map(|r| Some((r["id"].as_i64()?, r["warId"].as_i64()?)))
            .collect();
        let mut active_wars = BTreeSet::new();
        for row in list(tables, "userQuest") {
            if !["questPhase", "clearNum", "challengeNum"]
                .into_iter()
                .any(|k| row[k].as_i64().is_some_and(|v| v > 0))
            {
                continue;
            }
            let Some(quest) = row["questId"]
                .as_i64()
                .and_then(|id| quests.get(&id))
                .filter(|q| q["type"] == 1)
            else {
                continue;
            };
            if let Some(war) = quest["spotId"].as_i64().and_then(|id| spots.get(&id)) {
                active_wars.insert(*war);
            }
        }
        let mut current = MAIN
            .iter()
            .copied()
            .rfind(|id| active_wars.contains(id))
            .unwrap_or(100);
        let clear = |quest: &Value| {
            if !matches!(quest["type"].as_i64(), Some(1 | 5))
                || quest["afterClear"] == 4
                || quest["intervalHours"] != 0
                || quest["displayHours"] != 0
                || list(master, "mstQuestScriptMaterialNext").any(|r| r["questId"] == quest["id"])
            {
                return false;
            }
            list(tables, "userQuest").any(|r| {
                r["questId"] == quest["id"]
                    && r["clearNum"].as_i64().is_some_and(|v| v > 0)
                    && r["status"].as_i64().is_some_and(|v| v & 2 == 0)
                    && r["expireAt"] == 0
            })
        };
        let war_clear = |wid: i64| {
            list(master, "mstWar")
                .find(|r| r["id"] == wid)
                .and_then(|war| {
                    list(master, "mstQuest").find(|r| {
                        r["id"] == war["lastQuestId"]
                            && r["type"] == 1
                            && r["afterClear"] != 4
                            && r["intervalHours"] == 0
                            && r["displayHours"] == 0
                    })
                })
                .is_some_and(clear)
        };
        if war_clear(current)
            && let Some(next) = MAIN
                .iter()
                .position(|id| *id == current)
                .and_then(|i| MAIN.get(i + 1))
        {
            current = *next;
        }
        let mut result = self.weekly(n(&tables["userGame"][0], "userId")?, at, counters)?;
        let mut keys = vec![format!("war:{current}")];
        for id in [201, 202, 203, 204] {
            if active_wars.contains(&id) && !war_clear(id) {
                keys.push(format!("war:{id}"));
            }
        }
        for branch in &self.grand_branches {
            let known_clear = |id: &Value| {
                id.as_i64()
                    .and_then(|id| quests.get(&id))
                    .is_some_and(|q| clear(q))
            };
            let certs = branch["certifications"]
                .as_array()
                .context("Grand catalogue certifications")?;
            if (known_clear(&branch["intro"]) || certs.iter().any(known_clear))
                && !certs.iter().all(known_clear)
            {
                keys.push(
                    branch["group_key"]
                        .as_str()
                        .context("Grand catalogue group")?
                        .to_owned(),
                );
            }
        }
        keys.sort_by_key(|key| {
            if let Some(number) = key.strip_prefix("war:").and_then(|n| n.parse::<i64>().ok()) {
                (0, number, String::new())
            } else {
                (1, 0, key.clone())
            }
        });
        for key in &keys {
            if let Some(ids) = self.chapter_pools.get(key) {
                for id in ids {
                    if !result.contains(id) {
                        result.push(*id);
                    }
                }
            }
        }
        self.mount_history(counters, &mut result)?;
        for &id in &self.expansion_pools {
            ensure!(
                !result.contains(&id),
                "expansion pool overlaps active catalog"
            );
            result.push(id);
        }
        keys.sort();
        Ok((result, keys))
    }

    /// Extend the ordinary catalogue before projection, detail and draw validation.
    pub fn mount_history(
        &self,
        counters: &BTreeMap<String, i64>,
        active: &mut Vec<i64>,
    ) -> Result<()> {
        for (key, value) in counters.range(lsg_store::history::PREFIX.to_owned()..) {
            let Some(event) = key.strip_prefix(lsg_store::history::PREFIX) else {
                break;
            };
            if *value == 1
                && let Some(ids) = self.event_pools.get(event)
            {
                let mut assigned = BTreeSet::new();
                for id in ids {
                    let pool = self
                        .pools
                        .iter()
                        .find(|p| p.gacha_id == *id && p.pickup_target_svt_id > 0)
                        .context("missing A2 pool")?;
                    assigned.insert(pool.pickup_target_svt_id);
                    if !active.contains(id) {
                        active.push(*id);
                    }
                }
                let expected = history_targets(event);
                // Only extend a matching legacy subset. Do not reinterpret
                // unrelated custom bindings or revive a disabled event.
                if assigned.is_empty() || !assigned.iter().all(|id| expected.contains(id)) {
                    continue;
                }
                for target in expected {
                    if !assigned.contains(target)
                        && let Some(deck) = self.b_entries.iter().find(|e| e.target_id == *target)
                        && !active.contains(&deck.gacha_id)
                        && self.pools.iter().any(|p| {
                            p.gacha_id == deck.gacha_id
                                && p.pickup_target_svt_id == *target
                                && p.cards.iter().any(|c| {
                                    c.id == *target && c.category == "svt5" && c.weight > 0
                                })
                        })
                    {
                        active.push(deck.gacha_id);
                    }
                }
            }
        }
        Ok(())
    }
    pub fn load(path: &std::path::Path, master_sha256: &str) -> Result<Self> {
        let catalog: Self =
            serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))?;
        ensure!(
            catalog.format == "a23p3-compact-summon-v1" && catalog.master_sha256 == master_sha256,
            "summon source identity differs"
        );
        catalog.validate_pools()?;
        Ok(catalog)
    }
    pub(super) fn validate_pools(&self) -> Result<()> {
        let catalog = self;
        let mut pool_ids = BTreeSet::new();
        for pool in &catalog.pools {
            ensure!(
                pool.gacha_id > 0 && pool_ids.insert(pool.gacha_id) && !pool.variant_key.is_empty(),
                "duplicate or invalid summon pool"
            );
            let mut card_ids = BTreeSet::new();
            for card in &pool.cards {
                ensure!(
                    card.id > 0
                        && card.weight > 0
                        && CATEGORIES.contains(&card.category.as_str())
                        && card_ids.insert(card.id),
                    "invalid summon card"
                );
            }
            ensure!(
                pool.cards
                    .iter()
                    .any(|c| c.id == pool.pickup_target_svt_id && c.category == "svt5"),
                "pickup target missing"
            );
            ensure!(
                CATEGORIES
                    .iter()
                    .all(|c| pool.category_weights.get(*c).is_some_and(|w| *w > 0)),
                "missing summon category weight"
            );
        }
        ensure!(
            catalog.b_entries.len() >= 4
                && catalog
                    .b_entries
                    .iter()
                    .map(|e| e.gacha_id)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == catalog.b_entries.len()
                && catalog
                    .b_entries
                    .iter()
                    .map(|e| e.target_id)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == catalog.b_entries.len(),
            "invalid weekly deck"
        );
        ensure!(
            catalog
                .b_entries
                .iter()
                .all(|e| pool_ids.contains(&e.gacha_id)),
            "weekly pool absent"
        );
        Ok(())
    }
    pub fn shuffle(&self, scope: i64, cycle: i64) -> Result<Vec<i64>> {
        ensure!(scope > 0 && cycle >= 0, "deck identity or cycle");
        let hash = |kind: &str, id: i64| -> Result<String> {
            Ok(digest(&serde_json::to_vec(&json!([
                scope, cycle, kind, id
            ]))?))
        };
        let mut classes: BTreeMap<i64, Vec<(String, i64)>> = BTreeMap::new();
        for entry in &self.b_entries {
            classes
                .entry(entry.class_id)
                .or_default()
                .push((hash("pool", entry.gacha_id)?, entry.gacha_id));
        }
        for values in classes.values_mut() {
            values.sort();
        }
        let mut order: Vec<_> = classes
            .keys()
            .map(|class| Ok((hash("class", *class)?, *class)))
            .collect::<Result<_>>()?;
        order.sort();
        let mut result = Vec::new();
        for index in 0..classes
            .values()
            .map(Vec::len)
            .max()
            .context("empty weekly deck")?
        {
            for (_, class) in &order {
                if let Some((_, id)) = classes[class].get(index) {
                    result.push(*id);
                }
            }
        }
        Ok(result)
    }
    /// State lives in the existing transactional integer counter table. Zero
    /// means dealt; positive ranks encode the remaining deck without deletes.
    pub fn weekly(
        &self,
        scope: i64,
        at: i64,
        counters: &mut BTreeMap<String, i64>,
    ) -> Result<Vec<i64>> {
        let week = ((at + 5 * 3600).div_euclid(86400) + 3).div_euclid(7);
        let mut previous = counters.get("catalog:week").copied().unwrap_or(week - 1);
        ensure!(at > 0 && week >= previous, "weekly clock regressed");
        let mut cycle = counters.get("catalog:cycle").copied().unwrap_or(0);
        let mut remaining: Vec<_> = self
            .b_entries
            .iter()
            .filter_map(|e| {
                counters
                    .get(&format!("catalog:remaining:{}", e.gacha_id))
                    .filter(|v| **v > 0)
                    .map(|rank| (*rank, e.gacha_id))
            })
            .collect();
        remaining.sort();
        let mut remaining: Vec<_> = remaining.into_iter().map(|(_, id)| id).collect();
        if !counters.contains_key("catalog:week") {
            remaining = self.shuffle(scope, cycle)?;
        }
        let mut selected = (0..4)
            .filter_map(|i| counters.get(&format!("catalog:selected:{i}")).copied())
            .collect::<Vec<_>>();
        while previous < week {
            selected.clear();
            while selected.len() < 4 {
                if remaining.is_empty() {
                    cycle += 1;
                    remaining = self.shuffle(scope, cycle)?;
                }
                let index = remaining
                    .iter()
                    .position(|id| !selected.contains(id))
                    .context("weekly deck exhausted distinct IDs")?;
                selected.push(remaining.remove(index));
            }
            previous += 1;
        }
        ensure!(selected.len() == 4, "weekly selection corrupt");
        counters.insert("catalog:week".into(), week);
        counters.insert("catalog:cycle".into(), cycle);
        for entry in &self.b_entries {
            counters.insert(format!("catalog:remaining:{}", entry.gacha_id), 0);
        }
        for (index, id) in remaining.iter().enumerate() {
            counters.insert(format!("catalog:remaining:{id}"), index as i64 + 1);
        }
        for (index, id) in selected.iter().enumerate() {
            counters.insert(format!("catalog:selected:{index}"), *id);
        }
        Ok(selected)
    }
}
fn choose<T>(
    values: &[T],
    weight: impl Fn(&T) -> u64,
    rng: &mut impl FnMut(u64) -> Result<u64>,
) -> Result<usize> {
    let total = values.iter().try_fold(0_u64, |sum, v| {
        sum.checked_add(weight(v)).context("summon weight overflow")
    })?;
    ensure!(total > 0, "empty summon distribution");
    let mut roll = rng(total)?;
    ensure!(roll < total, "RNG ticket outside distribution");
    for (index, value) in values.iter().enumerate() {
        let weight = weight(value);
        if roll < weight {
            return Ok(index);
        }
        roll -= weight;
    }
    bail!("summon distribution exhausted")
}
impl Pool {
    // The second draw within a category uses the source card weights unchanged.
    pub(super) fn category_weight(&self, category: &str, mode: Economy) -> Option<u64> {
        let source = *self.category_weights.get(category)?;
        if mode != Economy::PrivateBoosted {
            return Some(source);
        }
        Some(match category {
            "svt5" => 10000,
            "svt4" => 30000,
            "svt3" => 20000,
            "ce5" => 12000,
            "ce4" => 24000,
            "ce3" => 4000,
            _ => return None,
        })
    }

    pub fn batch(
        &self,
        count: usize,
        mode: Economy,
        progress: i64,
        rng: &mut impl FnMut(u64) -> Result<u64>,
    ) -> Result<(Vec<Card>, i64)> {
        ensure!(matches!(count, 1 | 11), "stone batch requires 1 or 11");
        let mut progress = progress;
        let mut results: Vec<Card> = Vec::new();
        for position in 0..count {
            let card = if self.pickup_target_svt_id > 0 && progress == mode.pity_limit() - 1 {
                self.cards
                    .iter()
                    .find(|c| c.id == self.pickup_target_svt_id)
                    .context("pickup target")?
                    .clone()
            } else {
                let gold = results
                    .iter()
                    .any(|c| matches!(c.category.as_str(), "svt5" | "svt4" | "ce5" | "ce4"));
                let servant = results.iter().any(|c| c.category.starts_with("svt"));
                let categories: Vec<_> = CATEGORIES
                    .iter()
                    .filter(|c| {
                        count == 1
                            || position < count - 1
                            || (gold || matches!(**c, "svt5" | "svt4" | "ce5" | "ce4"))
                                && (servant || c.starts_with("svt"))
                    })
                    .collect();
                let category = categories[choose(
                    &categories,
                    |c| self.category_weight(c, mode).unwrap_or(0),
                    rng,
                )?];
                let cards: Vec<_> = self
                    .cards
                    .iter()
                    .filter(|c| c.category == *category)
                    .collect();
                cards[choose(&cards, |c| c.weight, rng)?].clone()
            };
            if self.pickup_target_svt_id > 0 {
                progress =
                    pickup_result(mode, progress, self.pickup_target_svt_id, card.id)?.progress;
            }
            results.push(card);
        }
        Ok((results, progress))
    }
}

#[cfg(test)]
mod projection_tests {
    use super::*;

    #[test]
    fn archived_pickups_follow_targets_without_overwriting_a_pack() -> Result<()> {
        let targets = history_targets("80442");
        assert_eq!(targets, &[704700, 2800100, 901700, 604700]);
        let mut catalog: Catalog = serde_json::from_value(json!({
            "format":"","master_sha256":"","definition_sha256":"","chapter_policy_sha256":"",
            "b_entries":targets.iter().enumerate().map(|(i,t)|json!({"gacha_id":i+10,"target_id":t,"class_id":1})).collect::<Vec<_>>(),
            "chapter_pools":{},"event_pools":{"80442":[10,11],"9":[12]},
            "pools":targets.iter().enumerate().map(|(i,t)|json!({"gacha_id":i+10,"variant_key":"test",
                "pickup_target_svt_id":t,"category_weights":{},"cards":[{"id":t,"category":"svt5","weight":1}]})).collect::<Vec<_>>()
        }))?;
        let mounted = |c: &Catalog, a, b| -> Result<Vec<i64>> {
            let mut ids = vec![];
            c.mount_history(
                &BTreeMap::from([("history:a2:80442".into(), a), ("history:a2:9".into(), b)]),
                &mut ids,
            )?;
            Ok(ids)
        };
        assert_eq!(mounted(&catalog, 1, 1)?, [10, 11, 12, 13]);
        assert_eq!(mounted(&catalog, 0, 1)?, [12]);
        assert!(mounted(&catalog, 0, 0)?.is_empty());
        catalog
            .event_pools
            .insert("80442".into(), vec![10, 11, 13, 12]);
        assert_eq!(mounted(&catalog, 1, 0)?, [10, 11, 13, 12]);
        catalog.event_pools.insert("80442".into(), vec![10, 11]);
        catalog.pools[2].cards.clear();
        assert_eq!(mounted(&catalog, 1, 0)?, [10, 11, 13]);
        catalog.pools[0].pickup_target_svt_id = 99;
        assert_eq!(mounted(&catalog, 1, 0)?, [10, 11]);
        Ok(())
    }

    #[test]
    fn only_active_boosted_pickups_repeat() -> Result<()> {
        let catalog: Catalog = serde_json::from_value(json!({
            "format":"","master_sha256":"","definition_sha256":"","chapter_policy_sha256":"",
            "b_entries":[],"chapter_pools":{},"event_pools":{},"pools":[]
        }))?;
        let row = |group, rarity| {
            json!({
                "gachaPickupCollateralGroupId":group,"type":1,"rarity":rarity,
                "triggerDrawNum":330,"maxGetNum":1
            })
        };
        let master = json!({
            "mstGacha":[{"id":42}],"mstConstant":[],
            "mstGachaPickupCollateralGroup":[{"id":7,"gachaId":42},{"id":8,"gachaId":99}],
            "mstGachaPickupCollateral":[row(7,5),row(8,5),row(7,4)]
        });
        let name = "mstGachaPickupCollateral";
        let project = |mode| catalog.project_master(&master, &[42], &[42], 0, mode);
        assert_eq!(project(Economy::Canonical)?[name], master[name]);
        let view = project(Economy::OfflineBoosted)?;
        assert_eq!(view[name][0]["triggerDrawNum"], 110);
        assert_eq!(view[name][0]["maxGetNum"], 0);
        for i in [1, 2] {
            assert_eq!(view[name][i], master[name][i]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod unified_draw_tests {
    use super::*;
    #[test]
    fn category_boundaries_featured_rates_and_shared_pity() -> Result<()> {
        let mut cards = vec![];
        for (i, (category, percent)) in CATEGORIES.iter().zip([80, 70, 10, 50, 50, 50]).enumerate()
        {
            for (j, weight) in [percent, 100 - percent].into_iter().enumerate() {
                cards.push(Card {
                    id: (2 * i + j + 1) as i64,
                    weight,
                    category: category.to_string(),
                });
            }
        }
        let mut pool = Pool {
            gacha_id: 1,
            variant_key: "first".into(),
            pickup_target_svt_id: 1,
            category_weights: CATEGORIES.iter().map(|k| (k.to_string(), 1)).collect(),
            cards,
        };
        let mode = Economy::PrivateBoosted;
        let mut offset = 0;
        for (i, total) in [10000, 30000, 20000, 12000, 24000, 4000]
            .into_iter()
            .enumerate()
        {
            let mut featured = 0;
            for unit in 0..100 {
                let mut random =
                    [offset + if unit % 2 == 0 { 0 } else { total - 1 }, unit].into_iter();
                let (out, _) = pool.batch(1, mode, 0, &mut |_| Ok(random.next().unwrap()))?;
                assert_eq!(out[0].category, CATEGORIES[i]);
                if out[0].id % 2 == 1 {
                    featured += total / 100;
                }
            }
            if i < 3 {
                assert_eq!(featured, [8000, 21000, 2000][i]);
            }
            offset += total;
        }
        assert_eq!(offset, 100000);
        let (_, n) = pool.batch(1, mode, 108, &mut |limit| Ok(limit - 1))?;
        assert_eq!(n, 109);
        pool.gacha_id = 2;
        pool.pickup_target_svt_id = 2;
        let (out, n) = pool.batch(1, mode, n, &mut |_| panic!("pity cannot roll"))?;
        assert_eq!((out[0].id, n), (2, 0));
        Ok(())
    }
}
