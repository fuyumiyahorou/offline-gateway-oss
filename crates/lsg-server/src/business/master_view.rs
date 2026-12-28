//! Sparse presentation projections over one canonical decoded master.
use super::*;

/// Temporarily swap a few table versions into the sole master tree. Restoration
/// also runs on oracle rejection or an early error, so cases remain independent.
pub struct SwappedMaster<'a> {
    master: &'a mut Value,
    overlay: &'a mut Value,
    keys: Vec<String>,
}
impl<'a> SwappedMaster<'a> {
    pub fn new(master: &'a mut Value, overlay: &'a mut Value, active: bool) -> Result<Self> {
        let keys: Vec<_> = if active {
            overlay
                .as_object()
                .context("table overlay")?
                .keys()
                .cloned()
                .collect()
        } else {
            vec![]
        };
        ensure!(
            keys.iter().all(|key| master.get(key).is_some()),
            "swap requires source tables"
        );
        for key in &keys {
            std::mem::swap(&mut master[key], &mut overlay[key]);
        }
        Ok(Self {
            master,
            overlay,
            keys,
        })
    }
}
impl std::ops::Deref for SwappedMaster<'_> {
    type Target = Value;
    fn deref(&self) -> &Value {
        self.master
    }
}
impl Drop for SwappedMaster<'_> {
    fn drop(&mut self) {
        for key in &self.keys {
            std::mem::swap(&mut self.master[key], &mut self.overlay[key]);
        }
    }
}

pub fn workshop_input(master: &Value) -> Value {
    let names = [
        "mstShop",
        "mstShopRelease",
        "mstShopGroup",
        "mstShopReset",
        "mstItem",
        "mstSvt",
        "mstConstant",
        "mstConstantLong",
        "mstCommonRelease",
        "mstSetItem",
        "mstEquip",
        "mstSvtCoin",
    ];
    Value::Object(
        names
            .into_iter()
            .filter_map(|n| master.get(n).map(|v| (n.into(), v.clone())))
            .collect(),
    )
}

pub fn compile(
    master: &Value,
    projection: &lsg_assets_master::Projection,
    missions: &mission::Policy,
    boosted: bool,
    at: i64,
    catalog: Option<(&summon_rules::Catalog, &[i64], &[i64])>,
    quests: Option<&quest_view::Plan>,
) -> Result<Value> {
    let frozen = freeze(master, projection, missions, boosted, at, quests)?;
    finish(&frozen, boosted, at, catalog)
}

pub(super) fn freeze(
    master: &Value,
    projection: &lsg_assets_master::Projection,
    missions: &mission::Policy,
    boosted: bool,
    at: i64,
    quests: Option<&quest_view::Plan>,
) -> Result<Value> {
    let mut names = projection.affected_tables();
    if let Some(plan) = quests {
        names.extend(plan.tables().cloned());
    }
    names.extend(quest_catalog::TABLES.iter().map(|s| (*s).to_owned()));
    names.extend(
        [
            "mstEventMission",
            "mstMasterMission",
            "mstMasterMissionDisplayInfo",
            "mstEventMissionAdd",
            "mstMissionItemDisplay",
            "mstGift",
            "mstItem",
            "mstEvent",
            "mstEventCampaign",
            "mstLoginQuest",
            "mstShop",
            "mstShopRelease",
            "mstShopReset",
            "mstSetItem",
            "mstSvt",
            "mstConstant",
            "mstConstantLong",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    names.extend(
        master
            .as_object()
            .context("master tables")?
            .keys()
            .filter(|n| n.starts_with("mstGacha"))
            .cloned(),
    );
    let mut subset = Value::Object(
        names
            .into_iter()
            .filter_map(|n| master.get(&n).map(|v| (n, v.clone())))
            .collect(),
    );
    if let Some(plan) = quests {
        plan.apply(&mut subset)?;
    }
    let (translated, _) = projection.project(master, &subset)?;
    drop(subset);
    let windowed = missions.master_windows(&translated, at)?;
    drop(translated);
    let economy = mission::project_economy(&windowed, boosted)?;
    drop(windowed);
    let workshop = if boosted {
        workshop::boosted_master(&economy)?
    } else {
        economy.clone()
    };
    drop(economy);
    let mut view = workshop;
    if let Some(events) = view.get_mut("mstEvent") {
        archive_terminal(events)?;
    }
    quest_catalog::project(&mut view, master, boosted)?;
    ensure!(
        master.as_object().context("master object")?.len() < 441
            || view.as_object().context("overlay object")?.len() < 441,
        "projection must not duplicate the full master"
    );
    Ok(view)
}
pub(super) fn finish(
    frozen: &Value,
    boosted: bool,
    at: i64,
    catalog: Option<(&summon_rules::Catalog, &[i64], &[i64])>,
) -> Result<Value> {
    let mut view = workshop::project_master(frozen, at)?;
    if let Some(notices) = view.get_mut("mstLoginQuest") {
        login_notices(notices, at)?;
    }
    if let Some((catalog, active, weekly)) = catalog {
        view = catalog.project_master(
            &view,
            active,
            weekly,
            at,
            if boosted {
                economy_rules::Economy::OfflineBoosted
            } else {
                economy_rules::Economy::Canonical
            },
        )?;
    }
    Ok(view)
}

// Limit the synthetic exchange deadline to the archive shop. Do not
// advertise expired, bannerless events in the client terminal.
pub(super) fn archive_terminal(events: &mut Value) -> Result<()> {
    for row in events.as_array_mut().context("terminal events")? {
        if row["finishedAt"] == 1_893_423_600
            && row["bannerId"] == 0
            && row["noticeBannerId"] == 0
            && matches!(row["type"].as_i64(), Some(12 | 22 | 23))
            && row["endedAt"]
                .as_i64()
                .is_some_and(|end| end > 0 && end < 1_893_423_600)
        {
            row["finishedAt"] = row["endedAt"].clone();
        }
    }
    Ok(())
}

#[test]
fn archived_blank_exchange_is_not_a_terminal_entry() -> Result<()> {
    let base = json!({"finishedAt":1893423600,"bannerId":0,"noticeBannerId":0,"type":12,"endedAt":946652401});
    let mut rows = json!([base]);
    for (key, value) in [
        ("bannerId", 9),
        ("noticeBannerId", 7),
        ("type", 1),
        ("finishedAt", 1800000000),
        ("endedAt", 1893423600),
    ] {
        let mut other = base.clone();
        other[key] = json!(value);
        rows.as_array_mut().unwrap().push(other);
    }
    let mut expected = rows.clone();
    expected[0]["finishedAt"] = base["endedAt"].clone();
    archive_terminal(&mut rows)?;
    archive_terminal(&mut rows)?;
    assert_eq!(rows, expected);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_swaps_restore_after_a_rejected_case() -> Result<()> {
        let mut master = json!({"mstItem":[1],"untouched":[2]});
        let original = master.clone();
        let mut overlay = json!({"mstItem":[3]});
        let reject = |master: &mut Value, overlay: &mut Value| -> Result<()> {
            let view = SwappedMaster::new(master, overlay, true)?;
            ensure!(view["mstItem"] == json!([3]), "overlay did not activate");
            ensure!(view["untouched"] == json!([2]), "source changed");
            bail!("simulated rejected transaction")
        };
        assert!(reject(&mut master, &mut overlay).is_err());
        assert_eq!(master, original);
        assert_eq!(overlay, json!({"mstItem":[3]}));
        {
            let view = SwappedMaster::new(&mut master, &mut overlay, false)?;
            assert_eq!(*view, original);
        }
        Ok(())
    }

    #[test]
    fn invalid_overlay_does_not_partially_swap_tables() {
        let mut master = json!({"a":[1]});
        let mut overlay = json!({"a":[2],"missing":[3]});
        assert!(SwappedMaster::new(&mut master, &mut overlay, true).is_err());
        assert_eq!(master, json!({"a":[1]}));
        assert_eq!(overlay, json!({"a":[2],"missing":[3]}));
    }
}

// A login notice may have no release predicates in an archived master.
// The native notice loop then skips its calendar check. Only project the
// active notice rows; never touch quest availability or account flags.
pub(super) fn login_notices(notices: &mut Value, at: i64) -> Result<()> {
    notices
        .as_array_mut()
        .context("login quest notices")?
        .retain(|r| {
            let start = r["startedAt"].as_i64().unwrap_or(0);
            let end = r["endedAt"].as_i64().unwrap_or(0);
            start <= at && (end == 0 || at <= end)
        });
    Ok(())
}
#[test]
fn login_notices_follow_inclusive_window() -> Result<()> {
    let mut table =
        json!([{"endedAt":9},{"startedAt":10,"endedAt":10},{"startedAt":11},{"endedAt":0}]);
    login_notices(&mut table, 10)?;
    assert_eq!(table, json!([{"startedAt":10,"endedAt":10},{"endedAt":0}]));
    Ok(())
}
