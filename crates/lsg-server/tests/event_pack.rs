use anyhow::Result;
use lsg_server::business::{economy_rules::Economy, summon_rules::Catalog};
use lsg_store::history::{Family, Grant, gate, install};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn fixture() -> Value {
    let entry = json!({"id":10,"phases":[1],"links":{"1":["s"]},"scripts":{"s":{"native":["bundle","ja","zh"]}}});
    json!({"families":[{"id":1,"year":2015,"events":{"1":[90]},"entries":[entry]},
        {"id":2,"year":2016,"events":{"2":[90]},"entries":[entry]}],
        "pools":[{"gacha_id":90,"variant_key":"test","pickup_target_svt_id":42,"category_weights":{},
            "cards":[{"id":42,"weight":1,"category":"svt5"}]}]})
}

#[test]
fn history_protocol() -> Result<()> {
    let pack = fixture();
    let mut catalog: Catalog = serde_json::from_value(json!({
        "format":"","master_sha256":"","definition_sha256":"","chapter_policy_sha256":"",
        "b_entries":[],"chapter_pools":{},"event_pools":{},"pools":pack["pools"]
    }))?;
    let mut families = vec![];
    for row in pack["families"].as_array().unwrap() {
        let events: BTreeMap<String, Vec<i64>> = serde_json::from_value(row["events"].clone())?;
        families.push(Family {
            id: row["id"].as_i64().unwrap(),
            year: serde_json::from_value(row["year"].clone())?,
            events: events.keys().map(|e| e.parse().unwrap()).collect(),
            quests: row["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|q| q["id"].as_i64().unwrap())
                .collect(),
        });
        catalog.event_pools.extend(events);
    }
    let years = gate(&families)?;
    let menu = lsg_store::history::navigation(&families)?;
    for item in menu.years {
        let mut expected = years.get(&item.year).cloned().unwrap_or_default();
        expected.sort_unstable();
        assert_eq!(item.families, expected);
    }
    let mode = Economy::OfflineBoosted;
    let pity = mode.pity_key("previous-pool")?;
    for slot in 1..=5 {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("PRAGMA user_version=1; CREATE TABLE counters(k TEXT PRIMARY KEY,v INTEGER NOT NULL);
            INSERT INTO counters VALUES('global_pickup_pity',109),('catalog:week',0),
            ('catalog:selected:0',1),('catalog:selected:1',2),('catalog:selected:2',3),('catalog:selected:3',4);")?;
        let tx = db.transaction()?;
        install(&tx)?;
        install(&tx)?;
        let active = || -> Result<Vec<i64>> {
            let mut counters = tx
                .prepare("SELECT k,v FROM counters")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<BTreeMap<String, i64>>>()?;
            catalog.active(
                &json!({}),
                &json!({"userGame":[{"userId":slot}]}),
                &mut counters,
                1,
            )
        };
        assert_eq!(active()?, [1, 2, 3, 4]);
        let regular = Grant {
            kind: 2,
            object: 1,
            count: 3,
            unique: false,
        };
        let rare = Grant {
            kind: 11,
            object: 2,
            count: 1,
            unique: true,
        };
        let owned = Grant { object: 3, ..rare };
        let grants = [regular, rare, owned];
        for (idx, f) in families.iter().enumerate() {
            assert!(years[&f.year].contains(&f.id));
            let run = f.activate(&tx, true)?;
            let ids = active()?;
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
            let pool = catalog
                .pools
                .iter()
                .find(|p| {
                    f.events
                        .iter()
                        .any(|id| catalog.event_pools[&id.to_string()].contains(&p.gacha_id))
                })
                .unwrap();
            assert!(ids.contains(&pool.gacha_id));
            let progress = tx.query_row(
                "SELECT v FROM counters WHERE k=?",
                [mode.pity_key(&pool.variant_key)?],
                |r| r.get(0),
            )?;
            if idx == 0 {
                assert_eq!(progress, 109);
                let (cards, next) =
                    pool.batch(1, mode, progress, &mut |_| panic!("forced pickup"))?;
                assert_eq!((cards[0].id, next), (pool.pickup_target_svt_id, 0));
                tx.execute(
                    "UPDATE counters SET v=? WHERE k=?",
                    rusqlite::params![next, pity],
                )?;
            } else {
                assert_eq!(progress, 0);
            }
            let entry = pack["families"][idx]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|q| !q["scripts"].as_object().unwrap().is_empty())
                .unwrap();
            let q = entry["id"].as_i64().unwrap();
            let phase = entry["links"].as_object().unwrap().keys().next().unwrap();
            let sid = entry["links"][phase][0].as_str().unwrap();
            let response = json!({"questId":q,"phase":phase,"script":sid,"zh_CN":entry["scripts"][sid]["native"][2]});
            assert!(response["zh_CN"].is_string());
            let inventory = BTreeSet::from([(11, 3)]);
            tx.execute_batch("SAVEPOINT failed_inventory")?;
            let preview = f.clear(&tx, run, q, &grants, &inventory)?;
            tx.execute_batch("ROLLBACK TO failed_inventory; RELEASE failed_inventory")?;
            assert!(f.progress(&tx)?.is_empty());
            let first = f.clear(&tx, run, q, &grants, &inventory)?;
            assert!(!active()?.contains(&pool.gacha_id));
            assert_eq!(preview, first);
            assert_eq!(first, grants[..if idx == 0 { 2 } else { 1 }]);
            assert!(f.clear(&tx, run, q, &grants, &inventory).is_err());
            let round = f.reset(&tx, run)?;
            assert!(active()?.contains(&pool.gacha_id));
            assert!(f.reset(&tx, run).is_err());
            assert!(f.progress(&tx)?.is_empty());
            assert!(f.clear(&tx, run, q, &grants, &inventory).is_err());
            assert_eq!(f.clear(&tx, round, q, &grants, &inventory)?, [regular]);
            assert!(
                families[..idx]
                    .iter()
                    .all(|other| !other.progress(&tx).unwrap().is_empty())
            );
            if slot == 1 {
                println!(
                    "family={} entry={} pickup={} prior_pity={} reset={} unique_replay=0",
                    f.id, response, pool.gacha_id, progress, round
                );
            }
        }
        assert_eq!(active()?, [1, 2, 3, 4]);
        for f in &families {
            f.activate(&tx, true)?;
        }
        assert_eq!(active()?.iter().filter(|id| **id == 90).count(), 1);
        for (i, f) in families.iter().enumerate() {
            f.activate(&tx, false)?;
            let remaining = active()?;
            for other in &families[i + 1..] {
                for event in &other.events {
                    assert!(
                        catalog.event_pools[&event.to_string()]
                            .iter()
                            .all(|id| remaining.contains(id))
                    );
                }
            }
        }
        assert_eq!(active()?, [1, 2, 3, 4]);
        tx.commit()?;
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            1
        );
    }
    Ok(())
}
