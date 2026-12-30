//! Source role/moment draws. Large empirical denominators remain raw JSON
//! integers; ordinary account/master JSON and msgpack retain their codecs.
use super::*;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
pub(super) const VERSION: &str = "offline-pre-russia-main-rewards-v1";
const MOMENTS: &str = "offline-c3-count-moment-estimate-v1";
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct Count([u64; 5]);
impl Ord for Count {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.iter().rev().cmp(other.0.iter().rev())
    }
}
impl PartialOrd for Count {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Count {
    const RANGE: Self = Self([0, 0, 0, 0, 1]);
    fn parse(text: &str) -> Result<Self> {
        ensure!(
            !text.is_empty()
                && text.len() <= 78
                && text.bytes().all(|b| b.is_ascii_digit())
                && (text == "0" || !text.starts_with('0')),
            "exact nonnegative empirical integer required"
        );
        let mut result = Self::default();
        for digit in text.bytes() {
            let mut carry = (digit - b'0') as u128;
            for limb in &mut result.0 {
                let n = *limb as u128 * 10 + carry;
                *limb = n as u64;
                carry = n >> 64;
            }
            ensure!(
                carry == 0 && result <= Self::RANGE,
                "empirical count exceeds 2^256"
            );
        }
        Ok(result)
    }
    fn raw(value: &RawValue) -> Result<Self> {
        Self::parse(value.get())
    }
    fn sub(self, other: Self) -> Result<Self> {
        ensure!(self >= other, "empirical subtraction underflow");
        let mut result = Self::default();
        let mut borrow = false;
        for (index, limb) in result.0.iter_mut().enumerate() {
            let (a, b) = self.0[index].overflowing_sub(other.0[index]);
            let (a, c) = a.overflowing_sub(u64::from(borrow));
            *limb = a;
            borrow = b || c;
        }
        ensure!(!borrow, "empirical subtraction overflow");
        Ok(result)
    }
    fn add(self, other: Self) -> Result<Self> {
        let mut result = Self::default();
        let mut carry = false;
        for (index, limb) in result.0.iter_mut().enumerate() {
            let (a, b) = self.0[index].overflowing_add(other.0[index]);
            let (a, c) = a.overflowing_add(u64::from(carry));
            *limb = a;
            carry = b || c;
        }
        ensure!(
            !carry && result <= Self::RANGE,
            "empirical weights exceed 2^256"
        );
        Ok(result)
    }
    fn modulo(self, divisor: Self) -> Result<Self> {
        ensure!(
            divisor > Self::default(),
            "positive empirical denominator required"
        );
        let mut remainder = Self::default();
        for bit in (0..257).rev() {
            let mut carry = (self.0[bit / 64] >> (bit % 64)) & 1;
            for limb in &mut remainder.0 {
                let next = *limb >> 63;
                *limb = (*limb << 1) | carry;
                carry = next;
            }
            if remainder >= divisor {
                remainder = remainder.sub(divisor)?;
            }
        }
        Ok(remainder)
    }
    fn decimal(mut self) -> String {
        if self == Self::default() {
            return "0".into();
        }
        let mut result = Vec::new();
        while self != Self::default() {
            let mut rem = 0_u128;
            for limb in self.0.iter_mut().rev() {
                let n = (rem << 64) | *limb as u128;
                *limb = (n / 10) as u64;
                rem = n % 10;
            }
            result.push(b'0' + rem as u8);
        }
        result.reverse();
        String::from_utf8(result).expect("decimal digits")
    }
}
fn ticket(seed: &[u8], label: &[u8], denominator: Count) -> Result<Count> {
    let limit = Count::RANGE.sub(Count::RANGE.modulo(denominator)?)?;
    for counter in 0_u32..1000 {
        let mut sha = Sha256::new();
        sha.update(seed);
        sha.update(label);
        sha.update(counter.to_be_bytes());
        let bytes: [u8; 32] = sha.finalize().into();
        let mut value = Count::default();
        for (index, word) in bytes.as_chunks::<8>().0.iter().enumerate() {
            value.0[3 - index] = u64::from_be_bytes(*word);
        }
        if value < limit {
            return value.modulo(denominator);
        }
    }
    bail!("deterministic role drop rejection bound exceeded")
}
#[derive(Deserialize)]
struct Observation {
    mode: String,
    copies: Option<u64>,
    weight: Option<Box<RawValue>>,
    runs: Option<Box<RawValue>>,
    offline_rule: Option<String>,
    denominator: Option<Box<RawValue>>,
    support: Option<Vec<u64>>,
    weights: Option<Vec<Box<RawValue>>>,
}
fn choose(observation: &Observation, mut draw: Count) -> Result<u64> {
    ensure!(
        observation.mode == "offline-moment-matched-count"
            && observation.offline_rule.as_deref() == Some(MOMENTS),
        "known moment distribution required"
    );
    let denominator = Count::raw(
        observation
            .denominator
            .as_deref()
            .context("moment denominator")?,
    )?;
    let support = observation.support.as_ref().context("moment support")?;
    let weights = observation.weights.as_ref().context("moment weights")?;
    ensure!(
        denominator > Count::default()
            && draw < denominator
            && (1..=3).contains(&support.len())
            && support.len() == weights.len()
            && support.iter().all(|v| *v <= 64)
            && support.windows(2).all(|w| w[0] < w[1]),
        "bounded sorted moment support required"
    );
    let weights = weights
        .iter()
        .map(|v| Count::raw(v))
        .collect::<Result<Vec<_>>>()?;
    let total = weights.iter().try_fold(Count::default(), |sum, w| {
        ensure!(*w > Count::default(), "positive moment weight required");
        sum.add(*w)
    })?;
    ensure!(
        total == denominator,
        "moment weights differ from denominator"
    );
    for (copies, weight) in support.iter().zip(weights) {
        if draw < weight {
            return Ok(*copies);
        }
        draw = draw.sub(weight)?;
    }
    bail!("unreachable moment draw")
}
#[derive(Deserialize)]
struct Outcome {
    #[serde(rename = "type")]
    kind: String,
    object_id: i64,
    quantity: i64,
    observation: Observation,
}
#[derive(Deserialize)]
struct Pool {
    wave: i64,
    role: String,
    npc_id: i64,
    locator: Vec<Value>,
    native_unique_id: Option<i64>,
    native_actor_id: Option<i64>,
    outcomes: Vec<Outcome>,
}
type RawObject = BTreeMap<String, Box<RawValue>>;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    locator: (String, usize, usize),
    npc_id: i64,
    deck_id: i64,
}
pub struct Policy {
    source: String,
    pin: String,
    pools: Vec<Pool>,
    moments: bool,
    transient: bool,
    key: (i64, i64),
}
impl Policy {
    pub(super) fn read_frozen(source: &str) -> Result<Self> {
        let body: RawObject = serde_json::from_str(source)?;
        let master: String = serde_json::from_str(
            body.get("master_sha256")
                .context("frozen role master")?
                .get(),
        )?;
        Self::read(source, &master)
    }
    /// The offline compiler emits canonical JSON; its numeric text is retained.
    pub fn read(source: &str, master_pin: &str) -> Result<Self> {
        let mut body: RawObject = serde_json::from_str(source)?;
        ensure!(
            serde_json::to_string(&body)? == source,
            "canonical role policy JSON required"
        );
        let field = |key: &str| -> Result<String> {
            Ok(serde_json::from_str(
                body.get(key)
                    .with_context(|| format!("role policy {key}"))?
                    .get(),
            )?)
        };
        ensure!(
            field("version")? == VERSION && field("master_sha256")? == master_pin,
            "source role policy differs"
        );
        let pin = field("sha256")?;
        let key: (i64, i64) = (
            serde_json::from_str(body.get("quest_id").context("role quest")?.get())?,
            serde_json::from_str(body.get("phase").context("role phase")?.get())?,
        );
        ensure!(
            key.0 > 0 && key.1 > 0,
            "positive role policy coordinate required"
        );
        let pools = serde_json::from_str(body.get("pools").context("role pools")?.get())?;
        let moments = body
            .get("offline_count_moment_rule")
            .map(|v| serde_json::from_str::<String>(v.get()))
            .transpose()?
            .as_deref()
            == Some(MOMENTS);
        let transient = body
            .get("battle_items")
            .map(|v| serde_json::from_str::<Value>(v.get()))
            .transpose()?
            .is_some_and(|v| v["permanent_inventory_credit"] == false);
        body.remove("sha256");
        ensure!(
            digest(serde_json::to_string(&body)?.as_bytes()) == pin,
            "role policy seal differs"
        );
        Ok(Self {
            source: source.into(),
            pin,
            pools,
            moments,
            transient,
            key,
        })
    }
    pub fn source(&self) -> &str {
        &self.source
    }
    pub(super) fn mission_attempt(self, tables: &Value) -> Result<Self> {
        if !rows(tables, "userQuest")?
            .iter()
            .any(|r| r["questId"] == 91800101 && r["clearNum"].as_i64().is_some_and(|n| n > 0))
        {
            return Ok(self);
        }
        let mut body: RawObject = serde_json::from_str(&self.source)?;
        ensure!(body["quest_id"].get() == "91800101", "mission drop scope");
        let mut pools: Vec<RawObject> = serde_json::from_str(body["pools"].get())?;
        for pool in &mut pools {
            pool.insert(
                "outcomes".into(),
                serde_json::value::to_raw_value(&json!([]))?,
            );
        }
        body.insert("pools".into(), serde_json::value::to_raw_value(&pools)?);
        body.remove("sha256");
        let pin = digest(serde_json::to_string(&body)?.as_bytes());
        body.insert("sha256".into(), serde_json::value::to_raw_value(&pin)?);
        Self::read_frozen(&serde_json::to_string(&body)?)
    }
    pub(super) fn replay(&self, master: &Value) -> Result<Self> {
        let mut body: RawObject = serde_json::from_str(&self.source)?;
        let mut pools: Vec<RawObject> = serde_json::from_str(body["pools"].get())?;
        let mut filtered: Vec<RawObject> = Vec::new();
        for pool in &mut pools {
            let outcomes: Vec<RawObject> = serde_json::from_str(pool["outcomes"].get())?;
            let mut allowed = Vec::new();
            for outcome in outcomes {
                let kind: String = serde_json::from_str(outcome["type"].get())?;
                let id: i64 = serde_json::from_str(outcome["object_id"].get())?;
                if parallel_replay::rewards::drop_allowed(master, &kind, id, false)? {
                    allowed.push(outcome);
                } else {
                    let mut row = RawObject::new();
                    row.insert("locator".into(), pool["locator"].clone());
                    row.insert("outcome".into(), serde_json::value::to_raw_value(&outcome)?);
                    filtered.push(row);
                }
            }
            pool.insert(
                "outcomes".into(),
                serde_json::value::to_raw_value(&allowed)?,
            );
        }
        let mut filter = RawObject::new();
        filter.insert(
            "version".into(),
            serde_json::value::to_raw_value("offline-main-story-parallel-replay-v1")?,
        );
        filter.insert("source_policy_sha256".into(), body["sha256"].clone());
        filter.insert(
            "filtered".into(),
            serde_json::value::to_raw_value(&filtered)?,
        );
        body.insert(
            "parallel_replay_reward_filter".into(),
            serde_json::value::to_raw_value(&filter)?,
        );
        body.insert("pools".into(), serde_json::value::to_raw_value(&pools)?);
        body.remove("sha256");
        let pin = digest(serde_json::to_string(&body)?.as_bytes());
        body.insert("sha256".into(), serde_json::value::to_raw_value(&pin)?);
        let source = serde_json::to_string(&body)?;
        let master: String = serde_json::from_str(body["master_sha256"].get())?;
        Self::read(&source, &master)
    }
    /// Rebind only native actor/unique IDs after the source assembler has
    /// constructed the actual party. Original NPC positions remain exact.
    pub fn rebind(&self, battle: &Value, bindings: &[Binding]) -> Result<Self> {
        let mut body: RawObject = serde_json::from_str(&self.source)?;
        for (field, native) in [("quest_id", "questId"), ("phase", "questPhase")] {
            let expected: i64 =
                serde_json::from_str(body.get(field).context("role coordinate")?.get())?;
            ensure!(
                battle[native] == expected,
                "role prototype battle coordinate differs"
            );
        }
        ensure!(
            bindings.len() == self.pools.len(),
            "complete role slot binding required"
        );
        let mut pools: Vec<RawObject> = serde_json::from_str(body["pools"].get())?;
        let info = &battle["battleInfo"];
        let mut covered = BTreeSet::new();
        for ((binding, pool), raw) in bindings.iter().zip(&self.pools).zip(&mut pools) {
            let (name, group, index) = &binding.locator;
            ensure!(
                ["enemyDeck", "shiftDeck", "callDeck"].contains(&name.as_str())
                    && pool.locator == vec![json!(name), json!(group), json!(index)]
                    && pool.npc_id == binding.npc_id
                    && covered.insert(binding.locator.clone()),
                "duplicate or mismatched role locator"
            );
            let slot = rows(info, name)?.get(*group).context("role deck group")?;
            let slot = rows(slot, "svts")?.get(*index).context("role deck slot")?;
            ensure!(
                slot["npcId"] == binding.npc_id
                    && slot["id"] == binding.deck_id
                    && slot["userSvtId"].as_i64().is_some_and(|n| n > 0)
                    && slot["uniqueId"].as_i64().is_some_and(|n| n >= 0),
                "native role NPC or position changed"
            );
            raw.insert(
                "native_actor_id".into(),
                serde_json::value::to_raw_value(&slot["userSvtId"])?,
            );
            raw.insert(
                "native_unique_id".into(),
                serde_json::value::to_raw_value(&slot["uniqueId"])?,
            );
        }
        let mut actual = BTreeSet::new();
        for name in ["enemyDeck", "shiftDeck", "callDeck"] {
            if info.get(name).is_none() {
                continue;
            }
            for (group, deck) in rows(info, name)?.iter().enumerate() {
                for (index, _) in rows(deck, "svts")?.iter().enumerate() {
                    actual.insert((name.to_owned(), group, index));
                }
            }
        }
        ensure!(
            covered == actual,
            "native battle contains unbound role slots"
        );
        let master: String = serde_json::from_str(body["master_sha256"].get())?;
        body.insert("pools".into(), serde_json::value::to_raw_value(&pools)?);
        body.remove("sha256");
        let pin = digest(serde_json::to_string(&body)?.as_bytes());
        body.insert("sha256".into(), serde_json::value::to_raw_value(&pin)?);
        Self::read(&serde_json::to_string(&body)?, &master)
    }
    /// Prepare all native chest replacements before changing any deck slot.
    pub fn attach(
        &self,
        aliases: &battle_drops::Daily,
        chest: &Value,
        battle: &mut Value,
        draw: &Value,
    ) -> Result<()> {
        ensure!(
            battle["questId"] == self.key.0 && battle["questPhase"] == self.key.1,
            "role chest battle coordinate changed"
        );
        ensure!(
            draw == &self.roll(battle["seed"].as_i64().context("role battle seed")?)?,
            "role draw differs from frozen seed"
        );
        let locate = |value: &Value| -> Result<(String, usize, usize)> {
            Ok(serde_json::from_value(value.clone())?)
        };
        let mut plan: BTreeMap<(String, usize, usize), Vec<Value>> = BTreeMap::new();
        for pool in &self.pools {
            let key = locate(&json!(pool.locator))?;
            ensure!(
                ["enemyDeck", "shiftDeck", "callDeck"].contains(&key.0.as_str())
                    && !plan.contains_key(&key),
                "unique role chest locator required"
            );
            let deck = rows(&battle["battleInfo"], &key.0)?
                .get(key.1)
                .context("role chest deck")?;
            let slot = rows(deck, "svts")?.get(key.2).context("role chest slot")?;
            ensure!(
                slot["npcId"] == pool.npc_id
                    && pool.native_unique_id.is_some()
                    && pool.native_actor_id.is_some()
                    && slot["uniqueId"].as_i64() == pool.native_unique_id
                    && slot["userSvtId"].as_i64() == pool.native_actor_id,
                "role chest native identity changed"
            );
            plan.insert(key, Vec::new());
        }
        for drop in rows(draw, "drops")? {
            let gift = &drop["gift"];
            let alias = aliases.gift_id(gift)?;
            let mut row = chest.clone();
            row.as_object_mut().context("native role chest prototype")?.extend(json!({"mstGiftId":alias,"type":gift["type"],"objectId":gift["objectId"],"num":gift["num"],"originalNum":gift["num"],"limitCount":0,"lv":gift["lv"],"rarity":0,"isRateUp":false,"effectType":0,"isAdd":false}).as_object().context("native chest fields")?.clone());
            plan.get_mut(&locate(&drop["locator"])?)
                .context("unbound role drop")?
                .push(row);
        }
        for ((name, group, index), chests) in plan {
            rows_mut(
                &mut rows_mut(&mut battle["battleInfo"], &name)?[group],
                "svts",
            )?[index]["dropInfos"] = json!(chests);
        }
        Ok(())
    }
    pub fn roll(&self, seed: i64) -> Result<Value> {
        ensure!(
            (1..=i32::MAX as i64).contains(&seed),
            "bounded role drop seed required"
        );
        let entropy: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&json!([VERSION, self.pin, seed]))?).into();
        let mut drops = Vec::new();
        for pool in &self.pools {
            for outcome in &pool.outcomes {
                let observation = &outcome.observation;
                let copies = if observation.mode == "empirical-constant-count" {
                    observation.copies.context("constant copies")?
                } else {
                    let label = serde_json::to_vec(&json!([
                        pool.wave,
                        pool.role,
                        pool.npc_id,
                        pool.locator,
                        outcome.kind,
                        outcome.object_id,
                        outcome.quantity
                    ]))?;
                    if observation.mode == "offline-moment-matched-count" {
                        ensure!(self.moments, "explicit frozen moment policy required");
                        let total = Count::raw(
                            observation
                                .denominator
                                .as_deref()
                                .context("moment denominator")?,
                        )?;
                        choose(observation, ticket(&entropy, &label, total)?)?
                    } else {
                        ensure!(
                            observation.mode == "empirical-binary-count",
                            "known role count model required"
                        );
                        let total =
                            Count::raw(observation.runs.as_deref().context("binary runs")?)?;
                        let weight =
                            Count::raw(observation.weight.as_deref().context("binary weight")?)?;
                        ensure!(weight <= total, "binary weight exceeds runs");
                        u64::from(ticket(&entropy, &label, total)? < weight)
                    }
                };
                ensure!(copies <= 64, "bounded role chest multiplicity required");
                let kind = match outcome.kind.as_str() {
                    "servant" => 1,
                    "item" => 2,
                    "battleItem" if self.transient => 16,
                    _ => bail!("explicit native role gift required"),
                };
                ensure!(
                    outcome.object_id > 0 && (1..1_i64 << 31).contains(&outcome.quantity),
                    "role gift identity/quantity differs"
                );
                let gift = json!({"type":kind,"objectId":outcome.object_id,"num":outcome.quantity,"lv":if [1,16].contains(&kind){1}else{0},"limitCount":0});
                for occurrence in 0..copies {
                    drops.push(
                        json!({"locator":pool.locator,"occurrence":occurrence+1,"gift":gift}),
                    );
                }
            }
        }
        let mut body =
            json!({"version":VERSION,"policy_sha256":self.pin,"seed":seed,"drops":drops});
        body["sha256"] = json!(digest(&lsg_crypto_codec::json_encode(&body)?));
        Ok(body)
    }
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut count = 0;
    let mut rejected = 0;
    let mut aliases = None;
    let mut chest = Value::Null;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        if case["operation"] == "header" {
            aliases = Some(battle_drops::Daily::new(&case["master"])?);
            chest = case["chest"].clone();
            continue;
        }
        let result = (|| -> Result<Value> {
            match case["operation"].as_str().context("role operation")? {
                "ticket" => ticket(
                    case["seed"].as_str().context("seed")?.as_bytes(),
                    case["label"].as_str().context("label")?.as_bytes(),
                    Count::parse(case["denominator"].as_str().context("ticket denominator")?)?,
                )
                .map(|v| json!(v.decimal())),
                "choose" => {
                    let obs = serde_json::from_str(
                        case["observation_json"].as_str().context("observation")?,
                    )?;
                    choose(
                        &obs,
                        Count::parse(case["ticket"].as_str().context("moment ticket")?)?,
                    )
                    .map(|v| json!(v))
                }
                "roll" => Policy::read(
                    case["policy_json"].as_str().context("role JSON")?,
                    case["source_master_sha256"]
                        .as_str()
                        .context("role master")?,
                )
                .and_then(|policy| policy.roll(case["seed"].as_i64().context("seed")?)),
                "rebind" => {
                    let policy = Policy::read(
                        case["policy_json"].as_str().context("role JSON")?,
                        case["source_master_sha256"]
                            .as_str()
                            .context("role master")?,
                    )?;
                    let bindings =
                        serde_json::from_value::<Vec<Binding>>(case["bindings"].clone())?;
                    let policy = policy.rebind(&case["battle"], &bindings)?;
                    Ok(
                        json!({"policy_json":policy.source(),"draw":policy.roll(case["seed"].as_i64().context("role seed")?)?}),
                    )
                }
                "project" => {
                    let policy = Policy::read(
                        case["policy_json"].as_str().context("role JSON")?,
                        case["source_master_sha256"]
                            .as_str()
                            .context("role master")?,
                    )?;
                    let bindings =
                        serde_json::from_value::<Vec<Binding>>(case["bindings"].clone())?;
                    let mut battle = case["battle"].clone();
                    let policy = policy.rebind(&battle, &bindings)?;
                    let draw = policy.roll(battle["seed"].as_i64().context("role seed")?)?;
                    policy.attach(
                        aliases.as_ref().context("role gift registry")?,
                        &chest,
                        &mut battle,
                        &draw,
                    )?;
                    Ok(json!({"policy_json":policy.source(),"draw":draw,"battle":battle}))
                }
                _ => bail!("unknown role operation"),
            }
        })();
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected role rejection {}", case["label"]);
            rejected += 1;
        } else {
            let actual = result.with_context(|| format!("role vector {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "role vector mismatch {}: {}",
                case["label"],
                first_difference(&actual, &case["expected"], "$").unwrap_or_default()
            );
        }
        count += 1;
    }
    ensure!(count > 0, "role vectors required");
    Ok(
        json!({"passed":true,"cases":count,"rejected":rejected,"complete_master_decodes":0,"integer_sampler_bits":256}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_sha_range_and_decimal_roundtrip() -> Result<()> {
        let n = "115792089237316195423570985008687907853269984665640564039457584007913129639936";
        assert_eq!(Count::parse(n)?, Count::RANGE);
        assert_eq!(Count::RANGE.decimal(), n);
        assert_eq!(Count::RANGE.modulo(Count::parse("3")?)?, Count::parse("1")?);
        assert_eq!(Count::RANGE.modulo(Count::RANGE)?, Count::default());
        assert!(
            Count::parse(
                "115792089237316195423570985008687907853269984665640564039457584007913129639937"
            )
            .is_err()
        );
        assert!(Count::parse("1.0").is_err());
        assert!(Count::parse("01").is_err());
        Ok(())
    }
    #[test]
    fn native_rebinding_rejects_changed_npc_and_unbound_slots() -> Result<()> {
        let mut value = json!({"version":VERSION,"master_sha256":"pin","quest_id":1,"phase":1,
            "pools":[{"wave":1,"role":"enemy","npc_id":7,"locator":["enemyDeck",0,0],
                "native_actor_id":2,"native_unique_id":3,"outcomes":[]}]});
        value["sha256"] = json!(digest(&lsg_crypto_codec::json_encode(&value)?));
        let source = String::from_utf8(lsg_crypto_codec::json_encode(&value)?)?;
        let policy = Policy::read(&source, "pin")?;
        let bindings: Vec<Binding> =
            serde_json::from_value(json!([{"locator":["enemyDeck",0,0],"npc_id":7,"deck_id":1}]))?;
        let battle = json!({"questId":1,"questPhase":1,"battleInfo":{"enemyDeck":[{"svts":[{"id":1,"npcId":7,"userSvtId":8,"uniqueId":99}]}],"shiftDeck":[],"callDeck":[]}});
        let bound = policy.rebind(&battle, &bindings)?;
        assert_ne!(bound.source(), source);
        assert_eq!(bound.rebind(&battle, &bindings)?.source(), bound.source());
        let mut changed = battle.clone();
        changed["battleInfo"]["enemyDeck"][0]["svts"][0]["npcId"] = json!(9);
        assert!(policy.rebind(&changed, &bindings).is_err());
        let mut changed = battle.clone();
        changed["battleInfo"]["callDeck"] = battle["battleInfo"]["enemyDeck"].clone();
        assert!(policy.rebind(&changed, &bindings).is_err());
        assert_eq!(policy.source(), source);
        Ok(())
    }
    #[test]
    fn later_alias_failure_does_not_clear_earlier_native_chests() -> Result<()> {
        let pools:Vec<_>=(0..2).map(|i|json!({"wave":1,"role":"enemy","npc_id":7+i,"native_actor_id":10+i,"native_unique_id":1+i,
            "locator":["enemyDeck",0,i],"outcomes":[{"type":"item","object_id":1+i,"quantity":1,"observation":{"mode":"empirical-constant-count","copies":1}}]})).collect();
        let mut value =
            json!({"version":VERSION,"master_sha256":"pin","quest_id":1,"phase":1,"pools":pools});
        value["sha256"] = json!(digest(&lsg_crypto_codec::json_encode(&value)?));
        let policy = Policy::read(
            &String::from_utf8(lsg_crypto_codec::json_encode(&value)?)?,
            "pin",
        )?;
        let aliases = battle_drops::Daily::new(
            &json!({"mstItem":[{"id":1},{"id":2}],"mstSvt":[],"mstGift":[{"id":100,"type":2,"objectId":1,"num":1,"lv":0,"limitCount":0,"args":[],"eventGroupId":0,"fromType":0,"isAdd":false,"messageId":0,"originalNum":0}]}),
        )?;
        let mut battle = json!({"questId":1,"questPhase":1,"seed":17,"battleInfo":{"enemyDeck":[{"svts":[{"npcId":7,"userSvtId":10,"uniqueId":1,"dropInfos":[{"kept":1}]},{"npcId":8,"userSvtId":11,"uniqueId":2,"dropInfos":[{"kept":2}]}]}]}});
        let before = battle.clone();
        assert!(
            policy
                .attach(&aliases, &json!({}), &mut battle, &policy.roll(17)?)
                .is_err()
        );
        assert_eq!(battle, before);
        Ok(())
    }
}
