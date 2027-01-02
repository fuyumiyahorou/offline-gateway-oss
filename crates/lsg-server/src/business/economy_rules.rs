//! A23.3 economy rules. The gateway persists these counters with the inventory proposal.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Economy {
    Canonical,
    OfflineBoosted,
    PrivateBoosted,
}
impl Economy {
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "canonical" => Ok(Self::Canonical),
            "offline_boosted" => Ok(Self::OfflineBoosted),
            "private_boosted" => Ok(Self::PrivateBoosted),
            _ => bail!("unknown economy mode"),
        }
    }
    pub fn pity_limit(self) -> i64 {
        match self {
            Self::Canonical => 330,
            Self::OfflineBoosted | Self::PrivateBoosted => 110,
        }
    }
    pub fn pity_key(self, canonical_group: &str) -> Result<String> {
        ensure!(!canonical_group.is_empty(), "canonical pity group required");
        Ok(match self {
            Self::Canonical => format!("pickup_pity:{canonical_group}"),
            Self::OfflineBoosted | Self::PrivateBoosted => "global_pickup_pity".into(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PityResult {
    pub card_id: i64,
    pub progress: i64,
    pub forced: bool,
}

/// Every effective result (including a free bonus) calls this once. Story/FP
/// results never call it. An off-banner SSR advances the same as any other miss.
pub fn pickup_result(
    mode: Economy,
    progress: i64,
    pickup: i64,
    sampled: i64,
) -> Result<PityResult> {
    ensure!(
        (0..mode.pity_limit()).contains(&progress),
        "invalid persisted pity progress"
    );
    ensure!(pickup > 0 && sampled > 0, "positive summon card required");
    let forced = progress == mode.pity_limit() - 1;
    let card_id = if forced { pickup } else { sampled };
    Ok(PityResult {
        card_id,
        progress: if card_id == pickup { 0 } else { progress + 1 },
        forced,
    })
}

/// Original allocation order is large, super, normal over 1000 tickets.
/// Boosting changes probabilities only; native enums are also EXP multipliers.
pub fn training_success(master: &Value, mode: Economy, roll: u64) -> Result<i64> {
    ensure!(roll < 1000, "training roll outside distribution");
    let (large, super_rate) = if mode == Economy::PrivateBoosted {
        (500, 400)
    } else {
        let constant = |name| -> Result<i64> {
            rows(master, "mstConstant")?
                .iter()
                .find(|r| r["name"] == name)
                .and_then(|r| r["value"].as_i64())
                .context("training probability constant")
        };
        let multiplier = if mode == Economy::OfflineBoosted {
            5
        } else {
            1
        };
        let large = constant("LARGE_SUCCESS_RATE")?
            .checked_mul(multiplier)
            .context("probability overflow")?;
        let super_rate = constant("SUPER_SUCCESS_RATE")?
            .checked_mul(multiplier)
            .context("probability overflow")?;
        (large, super_rate)
    };
    let large = master["_mod_training"]["large_success_rate"]
        .as_i64()
        .unwrap_or(large);
    let super_rate = master["_mod_training"]["super_success_rate"]
        .as_i64()
        .unwrap_or(super_rate);
    ensure!(
        (0..=1000).contains(&large) && (0..=1000 - large).contains(&super_rate),
        "invalid training probabilities"
    );
    Ok(if roll < large as u64 {
        2
    } else if roll < (large + super_rate) as u64 {
        3
    } else {
        1
    })
}

/// Rejection sampling avoids modulo bias. Random choices enter the operation
/// receipt through the settled result; retries return that receipt unchanged.
pub fn random_below(bound: u64) -> Result<u64> {
    ensure!(bound > 0, "positive RNG bound required");
    let threshold = bound.wrapping_neg() % bound;
    loop {
        let mut bytes = [0; 8];
        getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("OS entropy: {e}"))?;
        let value = u64::from_le_bytes(bytes);
        if value >= threshold {
            return Ok(value % bound);
        }
    }
}

/// Share pickup pity across active pools, not their single-draw bonuses.
/// The original ledger is left intact; this is a response-only projection.
pub fn project_pickup_progress(
    master: &Value,
    tables: &mut Value,
    active_ids: &[i64],
    progress: i64,
) -> Result<()> {
    ensure!(
        (0..110).contains(&progress),
        "invalid global pickup progress"
    );
    let scope = tables["userGame"][0]["userId"].clone();
    ensure!(
        scope.as_u64().is_some_and(|v| v > 0),
        "pickup projection owner"
    );
    let mut extras = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for gid in active_ids {
        let native = rows(master, "mstGacha")?
            .iter()
            .find(|r| r["id"] == *gid)
            .context("active pickup master")?;
        let rows = rows_mut(tables, "userGacha")?;
        if !rows.iter().any(|r| r["gachaId"] == *gid) {
            rows.push(json!({"userId":scope,"gachaId":gid,"num":0,"freeDrawAt":0,"status":0}));
        }
        let row = rows
            .iter_mut()
            .find(|r| r["gachaId"] == *gid)
            .context("pickup progress row")?;
        ensure!(row["userId"] == scope, "foreign pickup progress");
        row["num"] = json!(progress);
        if let Some(extra) = native["extraGroupId1"].as_i64().filter(|v| *v > 0) {
            extras.insert(extra);
        }
        for group in master["mstGachaPickupCollateralGroup"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["gachaId"] == *gid)
        {
            groups.insert(group["id"].as_i64().context("pickup collateral group")?);
        }
    }
    for extra in extras {
        let rows = rows_mut(tables, "userGachaExtraCount")?;
        // Count 9 offers a free second card. Settlement already maintains
        // this ledger per extra group for both tickets and stones.
        if let Some(row) = rows.iter().find(|r| r["extraGroupId"] == extra) {
            ensure!(row["userId"] == scope, "foreign extra progress");
        } else {
            rows.push(json!({"userId":scope,"extraGroupId":extra,"count":0}));
        }
    }
    for group in groups {
        let rows = rows_mut(tables, "userGachaPickupCollateral")?;
        if !rows.iter().any(|r| {
            r["gachaPickupCollateralGroupId"] == group && r["type"] == 1 && r["rarity"] == 5
        }) {
            rows.push(json!({"userId":scope,"gachaPickupCollateralGroupId":group,"type":1,"rarity":5,"stackLoseNum":0,"getNum":0}));
        }
        for row in rows.iter_mut().filter(|r| {
            r["gachaPickupCollateralGroupId"] == group && r["type"] == 1 && r["rarity"] == 5
        }) {
            ensure!(row["userId"] == scope, "foreign collateral progress");
            row["stackLoseNum"] = json!(progress);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cross_pool_cross_week_and_repeat_pity() -> Result<()> {
        let mode = Economy::OfflineBoosted;
        let mut counters = BTreeMap::new();
        let key = mode.pity_key("pool-a-week-one")?;
        assert_eq!(key, mode.pity_key("pool-b-week-two")?);
        for round in 0..3 {
            for draw in 1..=110 {
                let pickup = if draw <= 55 { 101 } else { 202 };
                let progress = counters.get(&key).copied().unwrap_or(0);
                // A non-UP SSR in slot 55 must not reset progress.
                let outcome =
                    pickup_result(mode, progress, pickup, if draw == 55 { 303 } else { 404 })?;
                assert_eq!(outcome.forced, draw == 110, "round {round} draw {draw}");
                assert_eq!(outcome.progress, if draw == 110 { 0 } else { draw });
                if draw == 110 {
                    assert_eq!(outcome.card_id, 202);
                }
                counters.insert(key.clone(), outcome.progress);
            }
        }
        assert_eq!(pickup_result(mode, 53, 101, 101)?.progress, 0);
        assert_ne!(
            Economy::Canonical.pity_key("a")?,
            Economy::Canonical.pity_key("b")?
        );
        assert_eq!(
            pickup_result(Economy::Canonical, 329, 101, 404)?.card_id,
            101
        );
        Ok(())
    }
    #[test]
    fn exhaustive_success_distribution_and_native_enum() -> Result<()> {
        let master = json!({"mstConstant":[{"name":"LARGE_SUCCESS_RATE","value":100},{"name":"SUPER_SUCCESS_RATE","value":20}]});
        for (mode, expected) in [
            (Economy::Canonical, [880, 100, 20]),
            (Economy::OfflineBoosted, [400, 500, 100]),
            (Economy::PrivateBoosted, [100, 500, 400]),
        ] {
            let mut counts = [0; 3];
            for roll in 0..1000 {
                counts[(training_success(&master, mode, roll)? - 1) as usize] += 1;
            }
            assert_eq!(counts, expected);
        }
        assert!(training_success(&master, Economy::Canonical, 1000).is_err());
        Ok(())
    }
    #[test]
    fn active_pools_share_pity_but_keep_single_draw_progress() -> Result<()> {
        let master = json!({"mstGacha":[{"id":10,"extraGroupId1":50038271},{"id":20,"extraGroupId1":50038271}],"mstGachaPickupCollateralGroup":[{"id":1,"gachaId":10},{"id":2,"gachaId":20}]});
        let mut tables = json!({"userGame":[{"userId":42}],"userGacha":[{"userId":42,"gachaId":21001,"num":900}],"userGachaExtraCount":[]});
        project_pickup_progress(&master, &mut tables, &[10, 20], 109)?;
        assert_eq!(tables["userGacha"][0]["num"], 900);
        assert!(
            tables["userGacha"].as_array().unwrap()[1..]
                .iter()
                .all(|r| r["num"] == 109)
        );
        assert_eq!(tables["userGachaExtraCount"].as_array().unwrap().len(), 1);
        assert_eq!(tables["userGachaExtraCount"][0]["count"], 0);
        assert!(
            tables["userGachaPickupCollateral"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["stackLoseNum"] == 109)
        );
        Ok(())
    }

    #[test]
    fn only_the_group_due_a_free_draw_shows_a_double() -> Result<()> {
        let master = json!({"mstGacha":[
            {"id":10,"extraGroupId1":31},
            {"id":11,"extraGroupId1":31},
            {"id":12,"extraGroupId1":32},
            {"id":13,"extraGroupId1":33}
        ]});
        let mut tables = json!({
            "userGame":[{"userId":42}],
            "userGacha":[],
            "userGachaPickupCollateral":[],
            "userGachaExtraCount":[
                {"userId":42,"extraGroupId":31,"count":9},
                {"userId":42,"extraGroupId":32,"count":3}
            ]
        });
        for pity in [9, 109, 0] {
            project_pickup_progress(&master, &mut tables, &[10, 11, 12, 13], pity)?;
            let extras = &tables["userGachaExtraCount"];
            assert_eq!(extras.as_array().unwrap().len(), 3);
            assert_eq!(extras[0]["count"], 9);
            assert_eq!(extras[1]["count"], 3);
            assert_eq!(extras[2]["count"], 0);
        }
        tables["userGachaExtraCount"][0]["count"] = json!(0);
        project_pickup_progress(&master, &mut tables, &[10, 11], 9)?;
        assert_eq!(tables["userGachaExtraCount"][0]["count"], 0);
        Ok(())
    }
}
