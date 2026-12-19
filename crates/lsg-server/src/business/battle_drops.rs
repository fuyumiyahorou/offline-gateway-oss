//! Source-bound categorical multi-chest sampler used by daily and ordinary Free.
use super::*;
use sha2::{Digest, Sha256};

fn u(row: &Value, key: &str) -> Result<u64> {
    row[key]
        .as_u64()
        .with_context(|| format!("nonnegative drop {key}"))
}
fn seal(value: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(value)?))
}
fn with_seal(mut value: Value) -> Result<Value> {
    value["sha256"] = json!(seal(&value)?);
    Ok(value)
}
#[derive(Serialize, Deserialize)]
pub struct Daily {
    items: BTreeSet<i64>,
    servants: BTreeSet<i64>,
    aliases: BTreeMap<(i64, i64, i64), (i64, Value, bool)>,
}
fn falsy(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(v) => !*v,
        Value::Number(v) => v.as_f64() == Some(0.0),
        Value::String(v) => v.is_empty(),
        Value::Array(v) => v.is_empty(),
        Value::Object(v) => v.is_empty(),
    }
}
// History packs flatten combat to the initial enemies but retain the full
// source drop pools. Keep the draw coordinates intact for settlement.
fn history_slot(stage: &Value, slots: &[Value], position: usize) -> Result<usize> {
    let enemies = rows(stage, "enemies")?;
    let source = enemies
        .get(position)
        .context("missing history drop source")?;
    let initial = |e: &Value| e.get("deck").is_none_or(|v| v == "enemy");
    let visible: Vec<_> = enemies.iter().filter(|e| initial(e)).collect();
    ensure!(
        !slots.is_empty()
            && visible.len() == slots.len()
            && visible
                .iter()
                .zip(slots)
                .all(|(e, s)| e["npcId"].is_number() && e["npcId"] == s["npcId"]),
        "history loot roster mismatch"
    );
    if initial(source) {
        return Ok(enemies[..position].iter().filter(|e| initial(e)).count());
    }
    let role = source["deck"].as_str().context("history enemy role")?;
    ensure!(
        matches!(
            role,
            "shift" | "call" | "change" | "skillShift" | "missionTargetSkillShift" | "transform"
        ),
        "unknown history enemy role"
    );
    // Prefer the actor that triggers the extra form. Scripted reinforcements
    // without a unique parent share the last chest display in this wave.
    let mut parents = visible.iter().enumerate().filter(|(_, e)| {
        e["enemyScript"][role]
            .as_array()
            .is_some_and(|ids| ids.contains(&source["npcId"]))
    });
    if let Some((index, _)) = parents.next()
        && parents.next().is_none()
    {
        return Ok(index);
    }
    Ok(slots.len() - 1)
}
impl Daily {
    pub(super) fn gift_id(&self, gift: &Value) -> Result<i64> {
        let value = |key: &str| {
            gift[key]
                .as_i64()
                .with_context(|| format!("native gift {key}"))
        };
        let alias = self
            .aliases
            .get(&(value("type")?, value("objectId")?, value("num")?))
            .context("native gift alias absent")?;
        ensure!(!alias.2, "ambiguous native gift alias");
        Ok(alias.0)
    }
    pub fn new(master: &Value) -> Result<Self> {
        Self::with_gifts(master, &[])
    }
    pub(super) fn with_gifts(master: &Value, extra: &[Value]) -> Result<Self> {
        let ids = |name: &str| -> Result<BTreeSet<i64>> {
            rows(master, name)?
                .iter()
                .map(|r| r["id"].as_i64().context("integer drop object reference"))
                .collect()
        };
        let mut aliases: BTreeMap<_, (i64, Value, bool)> = BTreeMap::new();
        for row in master["mstGift"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(extra)
        {
            if [
                "args",
                "eventGroupId",
                "fromType",
                "isAdd",
                "messageId",
                "originalNum",
            ]
            .iter()
            .any(|k| !falsy(&row[*k]))
            {
                continue;
            }
            let int = |k: &str| row[k].as_i64().with_context(|| format!("gift alias {k}"));
            let key = (int("type")?, int("objectId")?, int("num")?);
            let id = int("id")?;
            let signature = json!([
                row["type"],
                row["objectId"],
                row["num"],
                row["limitCount"],
                row["lv"],
                row["args"],
                row["eventGroupId"],
                row["fromType"],
                row["isAdd"]
            ]);
            if let Some(prior) = aliases.get_mut(&key) {
                prior.0 = prior.0.min(id);
                prior.2 |= prior.1 != signature;
            } else {
                aliases.insert(key, (id, signature, false));
            }
        }
        Ok(Self {
            items: ids("mstItem")?,
            servants: ids("mstSvt")?,
            aliases,
        })
    }
    pub fn attach(&self, chest: &Value, battle: &mut Value, draw: &Value) -> Result<()> {
        self.attach_inner(chest, battle, draw, None)
    }
    pub(super) fn attach_inner(
        &self,
        chest: &Value,
        battle: &mut Value,
        draw: &Value,
        history: Option<&Value>,
    ) -> Result<()> {
        ensure!(
            draw["seed"] == battle["seed"],
            "frozen drop seed differs from battle"
        );
        let mut body = draw.clone();
        body.as_object_mut()
            .context("frozen drop draw")?
            .remove("sha256");
        ensure!(
            draw["sha256"] == seal(&body)?,
            "frozen drop draw digest differs"
        );
        for drop in rows(draw, "drops")? {
            let gift = &drop["gift"];
            let value = |k: &str| gift[k].as_i64().with_context(|| format!("native gift {k}"));
            let alias = self
                .aliases
                .get(&(value("type")?, value("objectId")?, value("num")?))
                .context("missing preserved native drop display gift")?;
            ensure!(!alias.2, "ambiguous native display gift semantics");
            let mut row = chest.clone();
            let fields = json!({"mstGiftId":alias.0,"type":gift["type"],"objectId":gift["objectId"],"num":gift["num"],"originalNum":gift["num"],"limitCount":0,"lv":gift["lv"],"rarity":0,"isRateUp":false,"effectType":0,"isAdd":false});
            row.as_object_mut()
                .context("native chest prototype")?
                .extend(fields.as_object().context("native chest fields")?.clone());
            let wave = usize::try_from(u(drop, "wave")?)
                .context("drop wave")?
                .checked_sub(1)
                .context("positive drop wave")?;
            let position = usize::try_from(u(drop, "position")?)
                .context("drop position")?
                .checked_sub(1)
                .context("positive drop position")?;
            let decks = rows_mut(&mut battle["battleInfo"], "enemyDeck")?;
            let deck = decks.get_mut(wave).context("drop wave outside battle")?;
            let position = if let Some(nice) = history {
                let stage = rows(nice, "stages")?
                    .iter()
                    .find(|s| s["wave"] == drop["wave"])
                    .context("missing history drop wave")?;
                history_slot(stage, rows(deck, "svts")?, position)?
            } else {
                position
            };
            let slot = rows_mut(deck, "svts")?
                .get_mut(position)
                .context("drop position outside battle")?;
            rows_mut(slot, "dropInfos")?.push(row);
        }
        Ok(())
    }
    pub fn compile(&self, quest: i64, phase: i64, source_sha: &str, nice: &Value) -> Result<Value> {
        ensure!(
            nice["id"] == quest && nice["phase"] == phase,
            "drop source coordinates differ"
        );
        let enemy_hash = nice
            .get("enemyHash")
            .context("source drop enemy hash missing")?;
        let mut pools = Vec::new();
        for stage in rows(nice, "stages")? {
            for (position, enemy) in rows(stage, "enemies")?.iter().enumerate() {
                let mut outcomes = Vec::new();
                let mut seen = BTreeSet::new();
                let mut runs = None;
                for drop in rows(enemy, "drops")? {
                    let kind = drop["type"].as_str().context("drop kind")?;
                    let id = drop["objectId"]
                        .as_i64()
                        .filter(|i| *i > 0)
                        .context("positive drop object")?;
                    let quantity = u(drop, "num")?;
                    let count = u(drop, "dropCount")?;
                    let observations = u(drop, "runs")?;
                    ensure!(
                        ["servant", "item"].contains(&kind)
                            && (1..1_u64 << 31).contains(&quantity)
                            && observations > 0
                            && if kind == "servant" {
                                self.servants.contains(&id)
                            } else {
                                self.items.contains(&id)
                            },
                        "invalid observed drop identity/count"
                    );
                    // A deterministic historical chest has no statistical
                    // denominator in common with the original enemy pool.
                    if drop["historyGuaranteed"] == true {
                        ensure!(
                            kind == "item"
                                && observations == 1
                                && count == 1
                                && quantity == 10
                                && drop["dropExpected"].as_f64() == Some(1.0),
                            "invalid historical chest"
                        );
                        pools.push(json!({"wave":stage["wave"],"position":position+1,
                            "npc_id":enemy["npcId"],"original_unique_id":enemy["uniqueId"],
                            "rows":[{"type":2,"objectId":id,"num":quantity,"weight":1}],
                            "observed_runs":1,"slots":1,"denominator":1}));
                        continue;
                    }
                    ensure!(
                        runs.is_none_or(|n| n == observations) && seen.insert((kind, id, quantity)),
                        "different drop denominators or duplicate outcome"
                    );
                    runs = Some(observations);
                    let mean = drop["dropExpected"]
                        .as_f64()
                        .filter(|n| n.is_finite())
                        .context("finite drop mean")?;
                    ensure!(
                        (mean - count as f64 / observations as f64).abs() < 1e-9,
                        "drop mean differs from source counts"
                    );
                    outcomes.push(json!({"type":if kind=="servant" {1}else{2},"objectId":id,"num":quantity,"weight":count}));
                }
                let total = outcomes.iter().try_fold(0_u64, |n, r| {
                    n.checked_add(u(r, "weight")?)
                        .context("drop weight sum overflow")
                })?;
                let slots = if total == 0 {
                    0
                } else {
                    total.div_ceil(runs.context("observed drop denominator")?)
                };
                ensure!(slots <= 100, "drop chest count exceeds source bound");
                let denominator = runs
                    .map(|n| n.checked_mul(slots).context("drop denominator overflow"))
                    .transpose()?
                    .unwrap_or(0);
                pools.push(json!({"wave":stage.get("wave").context("source wave")?,"position":position+1,"npc_id":enemy.get("npcId").context("source NPC id")?,"original_unique_id":enemy.get("uniqueId").context("source unique id")?,"rows":outcomes,"observed_runs":runs,"slots":slots,"denominator":denominator}));
            }
        }
        with_seal(
            json!({"offline_rule":crate::byo::label("offline-catalog-daily-multiple-chests-v1"),"quest_id":quest,"phase":phase,"source_sha256":source_sha,"enemy_hash":enemy_hash,"statistics_include_all_hashes":nice.get("dropsFromAllHashes").cloned().unwrap_or(json!(false)),"pools":pools,"source_marginal_rates_preserved":true,"server_joint_distribution_recovered":false}),
        )
    }
}
/// Exact 256-bit SHA rejection sampling for the source model's u64 denominators.
pub fn stable_ticket(seed: &[u8], label: &[u8], denominator: u64) -> Result<u64> {
    ensure!(denominator > 0, "positive drop denominator required");
    let remainder = (0..32).fold(1_u128, |r, _| r * 256 % denominator as u128) as u64;
    let mut limit = [255_u8; 32];
    if remainder != 0 {
        limit[24..].copy_from_slice(&0_u64.wrapping_sub(remainder).to_be_bytes());
    }
    for counter in 0_u32..1000 {
        let mut hash = Sha256::new();
        hash.update(seed);
        hash.update(label);
        hash.update(counter.to_be_bytes());
        let value: [u8; 32] = hash.finalize().into();
        if remainder == 0 || value < limit {
            return Ok(value
                .iter()
                .fold(0_u128, |r, b| (r * 256 + *b as u128) % denominator as u128)
                as u64);
        }
    }
    bail!("deterministic drop rejection bound exceeded")
}
pub fn roll(policy: &Value, seed: i64) -> Result<Value> {
    ensure!(
        (1..=i32::MAX as i64).contains(&seed)
            && policy["offline_rule"]
                == crate::byo::label("offline-catalog-daily-multiple-chests-v1"),
        "native drop seed/policy differs"
    );
    let mut body = policy.clone();
    body.as_object_mut()
        .context("drop policy object")?
        .remove("sha256");
    let pin = seal(&body)?;
    ensure!(policy["sha256"] == pin, "drop policy digest differs");
    let mut drops = Vec::new();
    for pool in rows(policy, "pools")? {
        let slots = u(pool, "slots")?;
        ensure!(slots <= 100, "bounded drop chest count required");
        for chest in 0..slots {
            let denominator = u(pool, "denominator")?;
            let label = format!(
                "daily:{pin}:{}:{}:{chest}",
                u(pool, "wave")?,
                u(pool, "position")?
            );
            let ticket =
                stable_ticket(&(seed as u64).to_be_bytes(), label.as_bytes(), denominator)?;
            let outcomes = rows(pool, "rows")?;
            let mut total = 0_u64;
            for row in outcomes {
                let weight = u(row, "weight")?;
                ensure!(weight <= denominator, "drop weight exceeds denominator");
                total = total.checked_add(weight).context("drop weight overflow")?;
            }
            ensure!(
                total <= denominator,
                "categorical drop weights exceed denominator"
            );
            let mut cursor = 0_u64;
            for row in outcomes {
                cursor += u(row, "weight")?;
                if ticket < cursor {
                    drops.push(json!({"wave":pool["wave"],"position":pool["position"],"chest":chest+1,"gift":{"type":row["type"],"objectId":row["objectId"],"num":row["num"],"lv":if row["type"]==1 {1}else{0},"limitCount":0}}));
                    break;
                }
            }
        }
    }
    with_seal(
        json!({"offline_rule":crate::byo::label("offline-catalog-daily-multiple-chests-v1"),"policy_sha256":pin,"seed":seed,"drops":drops}),
    )
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let mut cases =
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>();
    let header = cases.next().context("drop fixture header")??;
    let model = Daily::new(&header["master"])?;
    let mut count = 0;
    let mut rejected = 0;
    for case in cases {
        let case = case?;
        let actual = match case["operation"].as_str().context("drop operation")? {
            "compile" => model.compile(
                case["quest"].as_i64().context("drop quest")?,
                case["phase"].as_i64().context("drop phase")?,
                case["source_sha"].as_str().context("drop source SHA")?,
                &case["nice"],
            ),
            "roll" => roll(&case["policy"], case["seed"].as_i64().context("drop seed")?),
            "attach" => {
                let mut battle = case["battle"].clone();
                model
                    .attach(&case["chest"], &mut battle, &case["draw"])
                    .map(|_| battle)
            }
            "ticket" => stable_ticket(
                case["seed"].as_str().context("ticket seed")?.as_bytes(),
                case["label_bytes"]
                    .as_str()
                    .context("ticket label")?
                    .as_bytes(),
                u(&case, "denominator")?,
            )
            .map(|n| json!(n)),
            _ => bail!("unknown drop fixture operation"),
        };
        if case["rejected"] == true {
            ensure!(actual.is_err(), "expected drop refusal {}", case["label"]);
            rejected += 1;
        } else {
            let actual = actual.with_context(|| format!("drop {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "drop mismatch {}: {}",
                case["label"],
                super::first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        count += 1;
    }
    ensure!(count > 0, "empty drop vectors");
    Ok(json!({"passed":true,"cases":count,"rejected":rejected,"complete_masters_decoded":0}))
}

#[cfg(test)]
mod history_tests {
    use super::*;

    #[test]
    fn history_chests_follow_their_visible_enemy() -> Result<()> {
        let stage = json!({"enemies":[
            {"npcId":11,"deck":"enemy","enemyScript":{"shift":[22]}},
            {"npcId":22,"deck":"shift"},
            {"npcId":33,"deck":"enemy"},
            {"npcId":44,"deck":"call"}
        ]});
        let slots = [json!({"npcId":11}), json!({"npcId":33})];
        assert_eq!(history_slot(&stage, &slots, 1)?, 0);
        assert_eq!(history_slot(&stage, &slots, 2)?, 1);
        assert_eq!(history_slot(&stage, &slots, 3)?, 1);
        assert!(history_slot(&stage, &slots, 4).is_err());
        assert!(history_slot(&stage, &slots[..1], 1).is_err());
        Ok(())
    }

    #[test]
    fn history_attachment_preserves_draw_and_ordinary_bounds() -> Result<()> {
        let model = Daily {
            items: BTreeSet::new(),
            servants: BTreeSet::new(),
            aliases: BTreeMap::from([((2, 9, 1), (7, Value::Null, false))]),
        };
        let draw = with_seal(json!({"seed":21,"drops":[{"wave":1,"position":2,
            "gift":{"type":2,"objectId":9,"num":1,"lv":0}}]}))?;
        let original = draw.clone();
        let nice = json!({"stages":[{"wave":1,"enemies":[{"npcId":1},{"deck":"call","npcId":2}]}]});
        let mut battle =
            json!({"seed":21,"battleInfo":{"enemyDeck":[{"svts":[{"npcId":1,"dropInfos":[]}]}]}});
        assert!(model.attach(&json!({}), &mut battle, &draw).is_err());
        model.attach_inner(&json!({}), &mut battle, &draw, Some(&nice))?;
        assert_eq!(
            battle["battleInfo"]["enemyDeck"][0]["svts"][0]["dropInfos"][0]["objectId"],
            9
        );
        assert_eq!(draw, original);
        Ok(())
    }
}
