//! Source-bound narrative definitions. Loading does not authorize entry or gifts.
use super::*;
#[derive(Serialize, Deserialize)]
pub struct Catalog {
    #[serde(skip)]
    rows: pack::Index<(String, i64, i64), Value>,
}
impl Catalog {
    pub(super) fn storage(&mut self, io: &pack::Storage<'_>) -> Result<()> {
        self.rows.storage(io, "story_scenarios_rows")?;
        Ok(())
    }

    pub fn load(path: &std::path::Path, pin: &str) -> Result<Self> {
        Self::from_reader(std::io::BufReader::new(std::fs::File::open(path)?), pin)
    }
    pub(super) fn from_reader(input: impl std::io::BufRead, pin: &str) -> Result<Self> {
        let mut result = BTreeMap::new();
        for line in input.lines() {
            let row: Value = serde_json::from_str(&line?)?;
            let domain = row["domain"].as_str().context("narrative domain")?;
            ensure!(
                ["pre-russia", "post-russia", "main-interlude", "servant"].contains(&domain),
                "unknown narrative domain"
            );
            let key = rows(&row, "key")?;
            ensure!(key.len() == 2, "narrative coordinate");
            let q = key[0]
                .as_i64()
                .filter(|v| *v > 0)
                .context("narrative quest")?;
            let p = key[1]
                .as_i64()
                .filter(|v| *v > 0)
                .context("narrative phase")?;
            let model = &row["model"];
            ensure!(
                row["source_master_sha256"] == pin && model["source_master_sha256"] == pin,
                "narrative master source differs"
            );
            ensure!(
                row["sha256"] == digest(&lsg_crypto_codec::json_encode_without(&row, "sha256")?)
                    && model["definition_sha256"]
                        == digest(&lsg_crypto_codec::json_encode_without(
                            model,
                            "definition_sha256"
                        )?),
                "narrative definition seal differs {domain}:{q}/{p}"
            );
            ensure!(
                model["quest_id"] == q
                    && model["phase"] == p
                    && model["quest"]["id"] == q
                    && model["phase_data"]["questId"] == q
                    && model["phase_data"]["phase"] == p
                    && model["phase_count"].as_i64().is_some_and(|v| v >= p),
                "narrative source coordinates differ"
            );
            ensure!(
                model["route_kind"] == "scenario" && model["endpoint"] == "/battle/setupScenario",
                "native narrative route differs"
            );
            let policy = &row["AP_policy"];
            if !policy.is_null() {
                ensure!(
                    policy["quest_id"] == q
                        && policy["phase"] == p
                        && policy["source_sha256"] == model["definition_sha256"],
                    "narrative AP source binding differs"
                );
                ensure!(
                    policy["policy_sha256"]
                        == digest(&lsg_crypto_codec::json_encode_without(
                            policy,
                            "policy_sha256"
                        )?),
                    "narrative AP policy seal differs"
                );
            }
            ensure!(
                result.insert((domain.to_owned(), q, p), row).is_none(),
                "duplicate narrative domain coordinate"
            );
        }
        ensure!(!result.is_empty(), "empty narrative catalog");
        Ok(Self {
            rows: result.into(),
        })
    }
    pub fn get(&self, domain: &str, q: i64, p: i64) -> Result<&Value> {
        self.rows
            .get(&(domain.to_owned(), q, p))
            .context("unknown narrative domain coordinate")
    }
    pub fn summary(&self) -> Value {
        let mut domains: BTreeMap<String, usize> = BTreeMap::new();
        let mut ap = 0;
        for ((domain, _, _), row) in self.rows.iter() {
            *domains.entry(domain.clone()).or_default() += 1;
            ap += usize::from(!row["AP_policy"].is_null());
        }
        json!({"passed":true,"definitions":self.rows.len(),"domains":domains,"AP_policies":ap,"runtime_entry_verified":false,"reward_settlement_verified":false})
    }
}
