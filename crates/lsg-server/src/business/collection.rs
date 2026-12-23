//! An inventory instance is delivered exactly once. Encounter, costume,
//! projection and growth paths may repair evidence, but never increment it.
use super::*;
use training::list;

fn number_or_zero(row: &Value, key: &str) -> i64 {
    row[key].as_i64().unwrap_or_default()
}

pub(super) fn acquired(row: &Value) -> bool {
    row["status"] == 2
        || number_or_zero(row, "getNum") > 0
        || number_or_zero(row, "totalGetNum") > 0
        || (number_or_zero(row, "status") == 0 && number_or_zero(row, "maxLv") > 0)
}

enum Change {
    Grant,
    Repair(i64),
}
#[derive(PartialEq, Eq, Copy, Clone)]
enum Kind {
    Card,
    Code,
}

fn record(row: &mut Value, change: Change, kind: Kind) -> Result<bool> {
    let (held, grant) = match change {
        Change::Grant => (0, true),
        Change::Repair(n) => (n, false),
    };
    let known = held > 0 || acquired(row);
    if !known && !grant {
        return Ok(false);
    }
    let floor = held.max(i64::from(known));
    let previous = number_or_zero(row, "getNum").max(floor);
    let count = previous
        .checked_add(i64::from(grant))
        .context("collection count exhausted")?;
    if kind == Kind::Card {
        let lifetime = number_or_zero(row, "totalGetNum")
            .max(previous)
            .checked_add(i64::from(grant))
            .context("lifetime collection count exhausted")?;
        row["totalGetNum"] = json!(lifetime);
    }
    row["status"] = json!(2);
    row["getNum"] = json!(count);
    Ok(!known)
}

// Call before inserting the instance. Existing ownership can outlive a sale.
pub(super) fn card(t: &mut Value, instance: &Value, at: i64) -> Result<bool> {
    let sid = &instance["svtId"];
    let scope = &instance["userId"];
    let entries = rows_mut(t, "userSvtCollection")?;
    let row = match entries.iter_mut().find(|r| r["svtId"] == *sid) {
        Some(r) => r,
        None => {
            entries.push(json!({"svtId":sid,"userId":scope,"createdAt":at}));
            entries.last_mut().unwrap()
        }
    };
    ensure!(row["userId"] == *scope, "collection owner");
    let first = record(row, Change::Grant, Kind::Card)?;
    account::complete_summon_collection(row)?;
    maxima(row, instance);
    row["updatedAt"] = json!(at);
    Ok(first)
}

fn maxima(row: &mut Value, instance: &Value) {
    for (dest, src) in [
        ("maxLv", "lv"),
        ("maxLimitCount", "limitCount"),
        ("maxHp", "hp"),
        ("maxAtk", "atk"),
    ] {
        let high = number_or_zero(row, dest).max(number_or_zero(instance, src));
        if row[dest] != high {
            row[dest] = json!(high);
        }
    }
}

pub(super) fn code(t: &mut Value, sid: i64, at: i64) -> Result<bool> {
    let scope = t["userGame"][0]["userId"].clone();
    let entries = rows_mut(t, "userCommandCodeCollection")?;
    let row = match entries.iter_mut().find(|r| r["commandCodeId"] == sid) {
        Some(r) => r,
        None => {
            entries.push(json!({"commandCodeId":sid,"userId":scope,"createdAt":at}));
            entries.last_mut().unwrap()
        }
    };
    ensure!(row["userId"] == scope, "command code collection owner");
    let first = record(row, Change::Grant, Kind::Code)?;
    row["updatedAt"] = json!(at);
    Ok(first)
}

pub(super) fn repair(t: &mut Value) -> Result<()> {
    let scope = t["userGame"][0]["userId"].clone();
    for (table, key, names) in [
        (
            "userSvtCollection",
            "svtId",
            &["userSvt", "userSvtStorage"][..],
        ),
        (
            "userCommandCodeCollection",
            "commandCodeId",
            &["userCommandCode"][..],
        ),
    ] {
        let kind = if key == "svtId" {
            Kind::Card
        } else {
            Kind::Code
        };
        if t.get(table).is_none() {
            continue;
        }
        let mut owned = BTreeMap::<i64, (i64, i64, i64)>::new();
        for r in names.iter().flat_map(|name| list(t, name)) {
            if r["userId"] != scope {
                continue;
            }
            if let Some(id) = r[key].as_i64().filter(|id| *id > 0) {
                let (count, lv, limit) = owned.entry(id).or_default();
                *count += 1;
                if kind == Kind::Card {
                    *lv = (*lv).max(number_or_zero(r, "lv"));
                    *limit = (*limit).max(number_or_zero(r, "limitCount"));
                }
            }
        }
        for row in rows_mut(t, table)? {
            if row["userId"] != scope {
                continue;
            }
            let (held, lv, limit) = row[key]
                .as_i64()
                .and_then(|id| owned.get(&id))
                .copied()
                .unwrap_or_default();
            record(row, Change::Repair(held), kind)?;
            if kind == Kind::Card && held > 0 {
                for (field, value) in [("maxLv", lv), ("maxLimitCount", limit)] {
                    if number_or_zero(row, field) < value {
                        row[field] = json!(value);
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn project(row: &mut Value) -> Result<()> {
    record(row, Change::Repair(0), Kind::Card)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collection_repair_uses_evidence_and_keeps_history() -> Result<()> {
        let mut t = json!({
          "userGame":[{"userId":1}],
          "userSvt":[{"id":1,"userId":1,"svtId":7,"lv":2,"limitCount":1},{"id":2,"userId":2,"svtId":9,"lv":4}],
          "userSvtStorage":[{"userId":1,"id":3,"svtId":7,"lv":6,"limitCount":2},{"userId":1,"id":4,"svtId":8,"lv":5}],
          "userSvtCollection":[
           {"userId":1,"svtId":7,"status":0,"maxLv":0,"getNum":0,"totalGetNum":0,"friendshipRank":4,"updatedAt":3},
           {"userId":1,"svtId":8,"status":0},
           {"userId":1,"svtId":9,"status":1,"maxLv":0},
           {"userId":1,"svtId":10,"maxLv":10,"getNum":0},
           {"userId":1,"svtId":11,"status":0,"maxLv":0,"costumeIds":[-1]},
           {"userId":1,"svtId":12,"status":2,"getNum":7,"totalGetNum":5},
           {"userId":1,"svtId":13,"status":2,"getNum":3,"totalGetNum":12}],
          "userCommandCode":[{"userId":1,"commandCodeId":7},{"userId":1,"commandCodeId":7}],
          "userCommandCodeCollection":[{"userId":1,"commandCodeId":7,"status":2,"getNum":0}]
        });
        let before = t.clone();
        repair(&mut t)?;
        let c = &t["userSvtCollection"];
        for (i, n, total) in [(0, 2, 2), (1, 1, 1), (3, 1, 1), (5, 7, 7), (6, 3, 12)] {
            assert_eq!(c[i]["status"], 2);
            assert_eq!(c[i]["getNum"], n);
            assert_eq!(c[i]["totalGetNum"], total);
        }
        for i in [2, 4] {
            assert_eq!(c[i], before["userSvtCollection"][i]);
        }
        assert_eq!(c[0]["maxLv"], 6);
        assert_eq!(c[0]["maxLimitCount"], 2);
        assert_eq!(c[0]["friendshipRank"], 4);
        assert_eq!(c[0]["updatedAt"], 3);
        assert_eq!(t["userCommandCodeCollection"][0]["getNum"], 2);
        let once = t.clone();
        repair(&mut t)?;
        assert_eq!(t, once);
        Ok(())
    }
    #[test]
    fn collection_first_after_encounter_and_costume() -> Result<()> {
        let mut t = json!({"userGame":[{"userId":1}],"userSvtCollection":[{"userId":1,"svtId":7,"status":1,"maxLv":0,"costumeIds":[-3]},{"userId":1,"svtId":8,"status":0,"maxLv":0,"getNum":0,"costumeIds":[-3]}]});
        // An encounter can carry display-level metadata without a grant.
        t["userSvtCollection"][0]["maxLv"] = json!(1);
        repair(&mut t)?;
        for sid in [7, 8] {
            assert!(!workshop::scalar(&json!({}), &t, 8, sid, 1, 0)?);
            let instance = json!({"userId":1,"svtId":sid,"lv":1,"hp":2,"atk":3,"limitCount":0});
            for n in 1..=2 {
                assert_eq!(card(&mut t, &instance, 20 + n)?, n == 1);
                let row = &t["userSvtCollection"][(sid - 7) as usize];
                assert_eq!(row["status"], 2);
                assert_eq!(row["getNum"], n);
                assert_eq!(row["totalGetNum"], n);
                assert_eq!(row["costumeIds"], json!([-3]));
                assert!(workshop::scalar(&json!({}), &t, 8, sid, 1, 0)?);
            }
        }
        Ok(())
    }
    #[test]
    fn collection_starter_signup_is_once_only() -> Result<()> {
        let m = crate::synthetic::master();
        let mut t = account::blank(&m, 1, "000000001", 1)?;
        for _ in 0..2 {
            account::signup(&m, &mut t, 2)?;
            let r = &t["userSvtCollection"][0];
            assert_eq!(r["status"], 2);
            assert_eq!(r["getNum"], 1);
            assert_eq!(r["totalGetNum"], 1);
            assert_eq!(r["treasureDeviceLv1"], 0);
        }
        Ok(())
    }
}
