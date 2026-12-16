//! Focused legacy AP and native deck-route parity without decoding a master.
use super::*;
use std::io::{BufRead, BufReader};
use std::time::Instant;
pub fn verify(path: &std::path::Path, mode: &str) -> Result<Value> {
    ensure!(
        ["ap", "deck"].contains(&mode),
        "legacy battle route verification mode"
    );
    let started = Instant::now();
    let mut paths = BTreeMap::<String, (usize, usize)>::new();
    for line in BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let path = case["path"].as_str().context("legacy native route")?;
        if mode == "ap" && !["/item/recover", "/shop/purchaseByStone"].contains(&path) {
            continue;
        }
        let mut actual = case["before"].clone();
        let result = if mode == "ap" {
            ap::execute(
                &mut actual,
                path,
                case["fields"].as_object().context("AP request fields")?,
                case["at"].as_i64().context("AP request clock")?,
                case["interval"].as_i64().context("AP source interval")?,
            )
        } else {
            let decode = || -> Result<Fields> {
                let raw = case["native_raw"].as_str().context("native deck form")?;
                let mut fields = lsg_crypto_codec::parse_form(raw)?;
                let native = auth::raw_form(raw)?;
                if let Some(value) = native.get("deckName") {
                    fields.insert("deckName".into(), json!(value));
                }
                Ok(fields)
            };
            decode().and_then(|fields| {
                account::edit(
                    &json!({}),
                    &mut actual,
                    path,
                    &fields,
                    case["at"].as_i64().context("deck request time")?,
                )
                .map(|()| json!({}))
            })
        };
        let stats = paths.entry(path.to_owned()).or_default();
        if case["rejected"] == true {
            ensure!(
                result.is_err() && actual == case["before"],
                "legacy native refusal differs: {path} {}",
                case["label"]
            );
            stats.1 += 1;
        } else {
            let success = result
                .with_context(|| format!("legacy native transition {path} {}", case["label"]))?;
            ensure!(
                actual == case["expected"],
                "legacy native state differs: {path} {}",
                case["label"]
            );
            if mode == "ap" {
                ensure!(
                    success == case["success"],
                    "AP golden success contract differs"
                );
            } else {
                ensure!(
                    success == case["response"][0]["success"]
                        && account::nid(path)?
                            == case["response"][0]["nid"]
                                .as_str()
                                .context("golden deck nid")?,
                    "native deck success/nid differs"
                );
            }
            stats.0 += 1;
        }
    }
    ensure!(
        paths.len() == (if mode == "ap" { 2 } else { 1 })
            && paths
                .values()
                .all(|(accepted, rejected)| *accepted > 0 && *rejected > 0),
        "legacy routes require positive and negative source vectors"
    );
    let routes:Vec<_>=paths.into_iter().map(|(path,(accepted,rejected))|json!({"path":path,"accepted":accepted,"rejected":rejected,"actual_handler":if mode=="ap"{"ap::execute"}else{"Gateway native field decoding + account::edit"},"golden_success_and_full_state_equal":true,"native_http_exercised":false})).collect();
    Ok(
        json!({"passed":true,"routes":routes,"master_decodes":0,"seconds":started.elapsed().as_secs_f64(),"scope":"direct native handler and field-decoding parity; actual authenticated HTTP is a separate acceptance axis"}),
    )
}

/// Replay the exact native tutorial/set nodes from the independent continuous
/// teaching oracle. Other battle nodes are intentionally outside this focused
/// route check: A23.4b adds global mission activity to their settlement.
pub fn verify_teaching_controls(path: &std::path::Path) -> Result<Value> {
    let started = Instant::now();
    let mut cases = 0;
    let mut slots = BTreeSet::new();
    let mut profiles = BTreeSet::new();
    for line in BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        if case["kind"] != "flag" {
            continue;
        }
        let mut actual = case["before"].clone();
        let counters: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
        ensure!(
            counters.get("tutorial:gacha101:draws") == Some(&1),
            "actual source tutorial summon must precede flag101"
        );
        ensure!(
            case["stage"]["registered"] == true && case["stage"]["signed_up"] == true,
            "source tutorial flag requires registered signed-up account"
        );
        account::edit(
            &json!({}),
            &mut actual,
            "/tutorial/set",
            case["fields"]
                .as_object()
                .context("golden tutorial fields")?,
            case["at"].as_i64().context("golden tutorial clock")?,
        )?;
        ensure!(
            actual == case["expected"]
                && case["expected_counters"] == case["counters"]
                && case["expected_stage"] == case["stage"]
                && case["success"] == json!({}),
            "native tutorial/set source state or success differs"
        );
        slots.insert(case["slot"].as_u64().context("source teaching slot")?);
        profiles.insert(
            case["profile"]
                .as_str()
                .context("source teaching economy")?
                .to_owned(),
        );
        cases += 1;
    }
    ensure!(
        cases == 8 && slots.len() == 4 && profiles.len() == 2,
        "all four-slot dual-profile tutorial flag nodes required"
    );
    Ok(
        json!({"passed":true,"cases":cases,"route":"/tutorial/set","source_slots":slots.len(),"profiles":profiles,"actual_handler":"account::edit(/tutorial/set)","golden_full_state_and_success_equal":true,"master_decodes":0,"actual_http_exercised":false,"seconds":started.elapsed().as_secs_f64(),"scope":"exact flag101 nodes extracted without changing any old expected state; flag102/clear readiness covered by the separate 512-case completion oracle"}),
    )
}
