//! Opt-in extension of one slot's hot database. Never share a connection across slots.
use anyhow::{Result, ensure};
use rusqlite::{Transaction, params};
use std::collections::{BTreeMap, BTreeSet};

#[path = "history_menu.rs"]
mod menu;
pub use menu::{HistoryMenu, YearMenu, navigation};

#[derive(Debug, Clone)]
pub struct Family {
    pub id: i64,
    pub year: u16,
    pub events: BTreeSet<i64>,
    pub quests: BTreeSet<i64>,
}

pub fn gate(families: &[Family]) -> Result<BTreeMap<u16, Vec<i64>>> {
    let mut years = BTreeMap::<_, Vec<_>>::new();
    let mut ids = BTreeSet::new();
    let mut events = BTreeSet::new();
    for f in families {
        ensure!(
            f.id > 0
                && ids.insert(f.id)
                && f.year >= 2015
                && !f.quests.is_empty()
                && f.quests.iter().all(|q| *q > 0)
                && !f.events.is_empty()
                && f.events.iter().all(|e| *e > 0 && events.insert(e)),
            "invalid history configuration"
        );
        years.entry(f.year).or_default().push(f.id);
    }
    Ok(years)
}

pub fn install(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS history_family(
        family INTEGER PRIMARY KEY, cycle INTEGER NOT NULL CHECK(cycle>0), active INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS history_clear(
        family INTEGER, cycle INTEGER, quest INTEGER, PRIMARY KEY(family,cycle,quest)) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS history_unique(
        kind INTEGER, object INTEGER, PRIMARY KEY(kind,object)) WITHOUT ROWID;")?;
    Ok(())
}

pub const PREFIX: &str = "history:a2:";

impl Family {
    pub fn activate(&self, tx: &Transaction<'_>, enabled: bool) -> Result<i64> {
        gate(std::slice::from_ref(self))?;
        let cycle = tx.query_row(
            "INSERT INTO history_family VALUES(?,1,?)
            ON CONFLICT(family) DO UPDATE SET active=excluded.active RETURNING cycle",
            params![self.id, enabled],
            |r| r.get(0),
        )?;
        self.set_pools(tx, enabled)?;
        Ok(cycle)
    }

    fn set_pools(&self, tx: &Transaction<'_>, enabled: bool) -> Result<()> {
        for event in &self.events {
            tx.execute(
                "INSERT INTO counters(k,v) VALUES(?,?) ON CONFLICT(k) DO UPDATE SET v=excluded.v",
                params![format!("{PREFIX}{event}"), enabled],
            )?;
        }
        Ok(())
    }

    pub fn reset(&self, tx: &Transaction<'_>, cycle: i64) -> Result<i64> {
        let next = cycle
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("cycle overflow"))?;
        ensure!(
            tx.execute(
                "UPDATE history_family SET cycle=? WHERE family=? AND cycle=? AND active=1",
                params![next, self.id, cycle]
            )? == 1,
            "inactive or stale reset"
        );
        self.set_pools(tx, true)?;
        Ok(next)
    }

    pub fn progress(&self, tx: &Transaction<'_>) -> Result<Vec<i64>> {
        Ok(tx
            .prepare(
                "SELECT quest FROM history_clear JOIN history_family USING(family,cycle)
            WHERE family=? ORDER BY quest",
            )?
            .query_map([self.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// Use trusted pack grants and existing ownership from this same transaction.
    /// Apply the returned grants to inventory before committing. Roll back on any error.
    pub fn clear(
        &self,
        tx: &Transaction<'_>,
        cycle: i64,
        quest: i64,
        grants: &[Grant],
        owned: &BTreeSet<(i64, i64)>,
    ) -> Result<Vec<Grant>> {
        ensure!(
            self.quests.contains(&quest)
                && grants.iter().all(|g| g.kind > 0
                    && g.object > 0
                    && g.count > 0
                    && (g.unique || !matches!(g.kind, 9 | 11))
                    && (!g.unique || g.count == 1)),
            "invalid quest or grants"
        );
        ensure!(
            tx.execute(
                "INSERT OR IGNORE INTO history_clear SELECT family,cycle,?
            FROM history_family WHERE family=? AND active=1 AND cycle=?",
                params![quest, self.id, cycle]
            )? == 1,
            "inactive, stale or duplicate clear"
        );
        let mut awards = vec![];
        for g in grants {
            let key = (g.kind, g.object);
            if !g.unique {
                ensure!(
                    !tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM history_unique WHERE kind=? AND object=?)",
                        key,
                        |r| r.get::<_, bool>(0)
                    )?,
                    "cannot downgrade a unique grant"
                );
                awards.push(*g);
            } else if tx.execute(
                "INSERT OR IGNORE INTO history_unique VALUES(?,?)",
                params![g.kind, g.object],
            )? == 1
                && !owned.contains(&key)
            {
                awards.push(*g);
            }
        }
        // Keep the family active for reset. Only its summon switches expire.
        if self
            .quests
            .is_subset(&self.progress(tx)?.into_iter().collect())
        {
            self.set_pools(tx, false)?;
        }
        Ok(awards)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    pub kind: i64,
    pub object: i64,
    pub count: i64,
    pub unique: bool,
}
