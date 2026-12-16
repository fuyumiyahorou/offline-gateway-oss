//! Batch verifier; owns one decoded master and never starts a server.
use super::*;
pub fn verify(config: &Config, path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let bytes = std::fs::read(&config.assets.master)?;
    let pin = digest(&bytes);
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    drop(bytes);
    let mut counts = BTreeMap::<String, usize>::new();
    let mut hot_names = None;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let kind = case["kind"].as_str().context("feature kind")?;
        match kind {
            "difficulty" => {
                let mut after = case["battle"].clone();
                let proof = battle_display::difficulty(
                    &mut after,
                    case["mode"].as_str().context("difficulty")?,
                )?;
                ensure!(
                    after == case["expected"] && json!(proof) == case["proof"],
                    "golden difficulty differs"
                );
            }
            "names" => {
                let mut cfg = config.clone();
                cfg.language.profile = case["profile"].as_str().context("name profile")?.into();
                if let Some(glossary) = case["glossary"].as_str() {
                    cfg.language.glossary = glossary.into();
                }
                if hot_names.is_none() {
                    hot_names = Some(battle_display::Names::load(&cfg, &master, &pin)?);
                }
                let names = hot_names.as_mut().context("battle name snapshot")?;
                let mut payload = case["payload"].clone();
                names.project(&mut payload, &cfg, &master, &pin)?;
                ensure!(
                    payload == case["expected"],
                    "golden battle names differ: {}",
                    first_difference(&payload, &case["expected"], "$").unwrap_or_default()
                );
            }
            "tea" => {
                let result = battle_tea::freeze(
                    &master,
                    &case["tables"],
                    &case["battle"],
                    rows(&case, "selected")?,
                    case["at"].as_i64().context("tea time")?,
                    case["profile"] == "offline_boosted",
                );
                if case.get("error").is_some() {
                    ensure!(result.is_err(), "golden tea refusal accepted");
                } else {
                    let policy = result?;
                    ensure!(
                        json!(policy) == case["policy"],
                        "golden tea policy differs scenario {} profile {}",
                        case["scenario"],
                        case["profile"]
                    );
                    if let Some(policy) = policy {
                        let mut gains = case["gains"].clone();
                        battle_tea::multiply(&mut gains, &policy)?;
                        ensure!(
                            gains == case["expected_gains"],
                            "golden integer tea bond differs"
                        );
                        let mut after = case["tables"].clone();
                        battle_tea::consume(
                            &master,
                            &mut after,
                            &case["battle"],
                            &policy,
                            case["at"].as_i64().context("consume clock")? + 10,
                        )?;
                        ensure!(after == case["expected"], "golden tea consumption differs");
                        let mut tampered = case["tables"].clone();
                        let row = rows_mut(&mut tampered, "userItem")?
                            .iter_mut()
                            .find(|r| r["itemId"] == policy["selected"][0])
                            .context("tea tamper row")?;
                        row["num"] = json!(999);
                        ensure!(
                            battle_tea::validate(&master, &tampered, &case["battle"], &policy)
                                .is_err(),
                            "changed tea ownership accepted"
                        );
                    }
                }
            }
            _ => bail!("unknown battle feature vector"),
        }
        *counts.entry(kind.into()).or_default() += 1;
    }
    ensure!(
        counts.get("tea") == Some(&18)
            && counts.get("difficulty") == Some(&4)
            && counts.get("names") == Some(&3),
        "complete battle feature batch required"
    );
    Ok(json!({"passed":true,"counts":counts,"master_decodes":1,"HTTP_proven":false}))
}
