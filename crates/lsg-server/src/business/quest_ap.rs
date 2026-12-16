//! Execute frozen native AP policy proposals over the shared natural AP clock.
use super::*;
pub fn apply(
    game: &Value,
    at: i64,
    interval: i64,
    policy: &Value,
    action: &str,
) -> Result<(Value, Value)> {
    ensure!(
        [60, 300].contains(&interval) && ["setup", "victory", "retire"].contains(&action),
        "unsupported AP interval or action"
    );
    let phase = policy["version"] == "quest-phase-AP-candidate-v2";
    ensure!(
        (phase || policy["version"] == "quest-AP-candidate-v1")
            && matches!(policy["consume_at"].as_str(), Some("setup" | "victory")),
        "invalid frozen AP policy"
    );
    if phase {
        ensure!(
            policy["policy_sha256"]
                == digest(&lsg_crypto_codec::json_encode_without(
                    policy,
                    "policy_sha256"
                )?),
            "frozen phase AP seal differs"
        );
    }
    let cost = policy["base_cost"]
        .as_i64()
        .filter(|v| *v >= 0 && (phase || *v > 0))
        .context("invalid base AP cost")?;
    let before = ap::status(game, at, interval)?;
    if action == "setup" {
        ensure!(
            before["total"].as_i64().is_some_and(|v| v >= cost),
            "insufficient setup AP"
        );
        ensure!(
            cost == 0 || game["carryOverActPoint"] == 0 || before["base"] == game["actMax"],
            "hidden carry-over AP spending unverified"
        );
    }
    let mut proposed = game.clone();
    let mut charged = false;
    if policy["consume_at"] == action {
        ap::spend(&mut proposed, at, cost, interval, phase)?;
        charged = cost > 0;
    }
    let detail = json!({"action":action,"charged":charged,"cost":if charged{cost}else{0},"before":before,"after":ap::status(&proposed,at,interval)?,"server_timing_verified":false});
    Ok((proposed, detail))
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut policies = BTreeMap::new();
    let mut cases = 0;
    let mut rejected = 0;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let id = case["policy_id"].as_i64().context("AP policy identity")?;
        if case["kind"] == "policy" {
            ensure!(
                policies.insert(id, case["policy"].clone()).is_none(),
                "duplicate AP policy"
            );
            continue;
        }
        let policy = policies.get(&id).context("AP policy missing")?;
        let result = apply(
            &case["game"],
            case["at"].as_i64().context("AP clock")?,
            case["interval"].as_i64().context("AP interval")?,
            policy,
            case["action"].as_str().context("AP action")?,
        );
        if case["rejected"] == true {
            ensure!(result.is_err(), "expected AP policy rejection {cases}");
            rejected += 1;
        } else {
            let (game, detail) = result?;
            ensure!(
                game == case["expected"] && detail == case["detail"],
                "AP policy mismatch {cases}"
            );
        }
        cases += 1;
    }
    ensure!(
        cases > 0 && rejected > 0 && rejected < cases,
        "positive and negative AP execution vectors required"
    );
    Ok(
        json!({"passed":true,"policies":policies.len(),"cases":cases,"rejected":rejected,"http_lifecycle_verified":false}),
    )
}
