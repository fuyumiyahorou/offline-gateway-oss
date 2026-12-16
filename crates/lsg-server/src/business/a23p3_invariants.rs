//! End-to-end native settlement invariants for the A23-specific rule changes.
use super::training::{list, n};
use super::*;
use economy_rules::Economy;
fn fields(gid: i64, count: i64, ticket: bool) -> Fields {
    serde_json::from_value(json!({"gachaId":gid,"gachaSubId":0,"num":count,"ticketItemId":if ticket{4001}else{0},"shopIdIndex":if count==11{2}else{1},"storyAdjustIds":[],"selectBonusList":""})).expect("static fields")
}
fn draw(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    pool: &summon_rules::Pool,
    request: &Fields,
    at: i64,
    outcome: (&str, Option<i64>),
) -> Result<Value> {
    let (category, card_id) = outcome;
    let category_ticket = summon_rules::CATEGORIES
        .iter()
        .take_while(|name| **name != category)
        .map(|name| pool.category_weights[*name])
        .sum::<u64>();
    let card_ticket = if let Some(id) = card_id {
        let mut ticket = 0;
        let mut found = false;
        for c in pool.cards.iter().filter(|c| c.category == category) {
            if c.id == id {
                found = true;
                break;
            }
            ticket += c.weight;
        }
        ensure!(found, "test sampled card absent");
        ticket
    } else {
        0
    };
    let mut phase = 0;
    let mut rng = |bound: u64| -> Result<u64> {
        let value = if phase % 2 == 0 {
            category_ticket
        } else {
            card_ticket
        };
        phase += 1;
        ensure!(value < bound, "controlled test ticket outside distribution");
        Ok(value)
    };
    gacha::draw(
        master,
        tables,
        counters,
        pool,
        request,
        (Economy::OfflineBoosted, at),
        &mut rng,
    )
}
pub fn verify(config: &Config) -> Result<Value> {
    use std::io::BufRead;
    let bytes = std::fs::read(&config.assets.master)?;
    let master = lsg_crypto_codec::msgpack_decode(&bytes)?;
    let catalog = summon_rules::Catalog::load(
        config
            .business
            .summon_catalog
            .as_ref()
            .context("summon catalog")?,
        &digest(&bytes),
    )?;
    let input = std::fs::File::open(
        config
            .validation
            .evidence
            .join("gacha-vectors.private.jsonl"),
    )?;
    let first = std::io::BufReader::new(input)
        .lines()
        .next()
        .context("native vector fixture")??;
    let fixture: Value = serde_json::from_str(&first)?;
    let mut tables = fixture["before"].clone();
    let scope = n(&tables["userGame"][0], "userId")?;
    let at = fixture["at"].as_i64().context("fixture time")?;
    let retained = list(&tables, "userSvt")
        .find(|r| super::training::def(&master, &r["svtId"]).is_ok_and(|d| d["type"] == 1))
        .context("fixture servant")?
        .clone();
    tables["userSvt"] = json!([retained]);
    tables["userSvtStorage"] = json!([]);
    tables["userPresentBox"] = json!([]);
    tables["userGacha"] = json!([]);
    tables["userGachaExtraCount"] = json!([]);
    tables["userGachaPickupCollateral"] = json!([]);
    tables["userGame"][0]["svtKeep"] = json!(1100);
    tables["userGame"][0]["svtEquipKeep"] = json!(1100);
    let mut counters = BTreeMap::new();
    let first_week = catalog.weekly(scope, at, &mut counters)?;
    let next_week = catalog.weekly(scope, at + 7 * 86400, &mut counters)?;
    let a = catalog
        .pools
        .iter()
        .find(|p| p.gacha_id == first_week[0])
        .context("first weekly pool")?;
    let b = catalog
        .pools
        .iter()
        .find(|p| p.gacha_id == next_week[0])
        .context("second weekly pool")?;
    ensure!(
        a.gacha_id != b.gacha_id && a.pickup_target_svt_id != b.pickup_target_svt_id,
        "test requires different weekly pickup targets"
    );
    gacha::initialize(&master, &mut tables, &mut counters, a)?;
    gacha::initialize(&master, &mut tables, &mut counters, b)?;
    let mut sequence = Vec::new();
    for (pool, time) in [(a, at), (b, at + 7 * 86400)] {
        for _ in 0..4 {
            let result = draw(
                &master,
                &mut tables,
                &mut counters,
                pool,
                &fields(pool.gacha_id, 11, false),
                time,
                ("svt3", None),
            )?;
            sequence.extend(
                result["gachaInfos"]
                    .as_array()
                    .context("native awards")?
                    .iter()
                    .map(|r| r["objectId"].as_i64().unwrap_or(0)),
            );
        }
        for _ in 0..10 {
            let result = draw(
                &master,
                &mut tables,
                &mut counters,
                pool,
                &fields(pool.gacha_id, 1, false),
                time,
                ("svt3", None),
            )?;
            sequence.extend(
                result["gachaInfos"]
                    .as_array()
                    .context("native awards")?
                    .iter()
                    .map(|r| r["objectId"].as_i64().unwrap_or(0)),
            );
        }
    }
    ensure!(
        sequence.len() == 110
            && sequence[..109]
                .iter()
                .all(|id| *id != a.pickup_target_svt_id && *id != b.pickup_target_svt_id)
            && sequence[109] == b.pickup_target_svt_id
            && counters["global_pickup_pity"] == 0,
        "cross-pool/week 110 native guarantee differs"
    );
    let saved = counters["global_pickup_pity"];
    catalog.weekly(scope, at + 14 * 86400, &mut counters)?;
    ensure!(
        counters["global_pickup_pity"] == saved,
        "rotation reset global pity"
    );
    let mut second = Vec::new();
    for _ in 0..10 {
        let result = draw(
            &master,
            &mut tables,
            &mut counters,
            b,
            &fields(b.gacha_id, 11, false),
            at + 7 * 86400,
            ("svt3", None),
        )?;
        second.extend(
            result["gachaInfos"]
                .as_array()
                .context("native awards")?
                .iter()
                .map(|r| r["objectId"].as_i64().unwrap_or(0)),
        );
    }
    ensure!(
        second.len() == 110
            && second[109] == b.pickup_target_svt_id
            && counters["global_pickup_pity"] == 0,
        "second 110 native cycle differs"
    );
    counters.insert("global_pickup_pity".into(), 53);
    draw(
        &master,
        &mut tables,
        &mut counters,
        b,
        &fields(b.gacha_id, 1, false),
        at + 7 * 86400,
        ("svt5", Some(b.pickup_target_svt_id)),
    )?;
    ensure!(
        counters["global_pickup_pity"] == 0,
        "early native UP failed to reset"
    );
    let nonup = b
        .cards
        .iter()
        .find(|c| c.category == "svt5" && c.id != b.pickup_target_svt_id)
        .context("non-UP SSR")?
        .id;
    counters.insert("global_pickup_pity".into(), 36);
    draw(
        &master,
        &mut tables,
        &mut counters,
        b,
        &fields(b.gacha_id, 1, false),
        at + 7 * 86400,
        ("svt5", Some(nonup)),
    )?;
    ensure!(
        counters["global_pickup_pity"] == 37,
        "non-UP SSR reset pity"
    );
    let native = list(&master, "mstGacha")
        .find(|r| r["id"] == b.gacha_id)
        .context("test native pool")?;
    let group = n(native, "extraGroupId1")?;
    let bonus_key = if list(&master, "mstGacha")
        .filter(|r| r["extraGroupId1"] == group || r["extraGroupId2"] == group)
        .count()
        > 1
    {
        format!("single-bonus-group:[{scope},{group}]")
    } else {
        format!(
            "single-bonus:{}",
            serde_json::to_string(&json!([b.gacha_id, b.variant_key]))?
        )
    };
    counters.insert(bonus_key, 9);
    counters.insert("global_pickup_pity".into(), 108);
    let bonus = draw(
        &master,
        &mut tables,
        &mut counters,
        b,
        &fields(b.gacha_id, 1, true),
        at + 7 * 86400,
        ("svt3", None),
    )?;
    ensure!(
        bonus["gachaInfos"].as_array().is_some_and(|a| a.len() == 2)
            && bonus["gachaInfos"][1]["objectId"] == b.pickup_target_svt_id
            && counters["global_pickup_pity"] == 0,
        "ticket +1 failed to advance/trigger pity"
    );
    counters.insert("global_pickup_pity".into(), 109);
    let eleven = draw(
        &master,
        &mut tables,
        &mut counters,
        b,
        &fields(b.gacha_id, 11, false),
        at + 7 * 86400,
        ("svt3", None),
    )?;
    ensure!(
        eleven["gachaInfos"][0]["objectId"] == b.pickup_target_svt_id
            && counters["global_pickup_pity"] == 10,
        "11-draw per-result cyclic pity differs"
    );
    let samples = 100000_u64;
    let mut distribution = Vec::new();
    for mode in [Economy::Canonical, Economy::OfflineBoosted] {
        let mut counts = [0_u64; 3];
        for _ in 0..samples {
            let code =
                economy_rules::training_success(&master, mode, economy_rules::random_below(1000)?)?;
            counts[(code - 1) as usize] += 1;
        }
        let rates = if mode == Economy::Canonical {
            [0.88, 0.10, 0.02]
        } else {
            [0.40, 0.50, 0.10]
        };
        for (index, rate) in rates.iter().enumerate() {
            let deviation = (counts[index] as f64 - samples as f64 * rate).abs();
            ensure!(
                deviation < 7.0 * (samples as f64 * rate * (1.0 - rate)).sqrt(),
                "training empirical rate outside seven sigma"
            );
        }
        distribution.push(
            json!({"mode":format!("{mode:?}"),"samples":samples,"native_success_counts":counts}),
        );
    }
    Ok(
        json!({"passed":true,"cross_pool_cross_week_draws":110,"second_cycle_draws":110,"early_up_reset":true,"non_up_ssr_keeps_progress":true,"ticket_bonus_advances_every_result":true,"eleven_resets_inside_batch":true,"rotation_keeps_pity":true,"training_distributions":distribution}),
    )
}
