//! A19 whole-row delivery delta; commit returned state only after successful delivery.
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::collections::BTreeMap;
type Rows = IndexMap<String, Value>;
fn row_key(name: &str, row: &Value) -> Option<String> {
    let keys = &super::keys().ok()?.cache_keys;
    let values: Option<Vec<_>> = keys
        .get(name)?
        .iter()
        .map(|field| {
            row.get(field)
                .filter(|v| v.is_string() || v.is_i64() || v.is_u64())
        })
        .collect();
    serde_json::to_string(&values?).ok()
}
fn index(name: &str, rows: &Value) -> Option<Rows> {
    let mut out = Rows::new();
    for row in rows.as_array()? {
        if out.insert(row_key(name, row)?, row.clone()).is_some() {
            return None;
        }
    }
    Some(out)
}
#[derive(Default, Clone)]
struct Table {
    index: Option<std::sync::Arc<Rows>>,
    raw: Option<[u8; 32]>,
    complete: bool,
    last_update: Option<Value>,
}
#[derive(Default, Clone)]
pub struct DeliveredCache {
    tables: BTreeMap<String, Table>,
    logged_in: bool,
}
impl DeliveredCache {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn prepare(&self, path: &str, payload: &Value) -> (Value, Self) {
        self.prepare_owned(path, payload.clone())
    }
    pub fn prepare_owned(&self, path: &str, payload: Value) -> (Value, Self) {
        let Some(cache) = payload.get("cache").and_then(Value::as_object) else {
            return (payload, self.clone());
        };
        let full = path == "/login/top" || !self.logged_in;
        let mut next = if path == "/login/top" {
            Self::default()
        } else {
            self.clone()
        };
        let mut out = json!({});
        for zone in ["updated", "replaced", "deleted"] {
            out["cache"][zone] = json!({});
        }
        let replacements = cache.get("replaced").and_then(Value::as_object);
        if let Some(tables) = cache.get("deleted").and_then(Value::as_object) {
            for (name, rows) in tables {
                if replacements.is_some_and(|r| r.contains_key(name)) {
                    continue;
                }
                out["cache"]["deleted"][name] = rows.clone();
                if let (Some(prior), Some(removed)) = (next.tables.get(name), index(name, rows))
                    && let Some(mut values) = prior.index.as_deref().cloned()
                {
                    for key in removed.keys() {
                        values.shift_remove(key);
                    }
                    next.tables.insert(
                        name.clone(),
                        Table {
                            index: Some(values.into()),
                            complete: prior.complete,
                            ..Table::default()
                        },
                    );
                    continue;
                }
                next.tables.remove(name);
            }
        }
        if let Some(tables) = cache.get("updated").and_then(Value::as_object) {
            for (name, rows) in tables {
                if replacements.is_some_and(|r| r.contains_key(name)) {
                    continue;
                }
                // Support selection is a per-quest snapshot. The client can discard
                // these rows between battles even if their contents did not change.
                if path == "/follower/list"
                    && matches!(
                        name.as_str(),
                        "userFollower" | "npcFollower" | "npcSvtFollower" | "npcSvtEquip"
                    )
                {
                    next.tables.remove(name);
                    out["cache"]["updated"][name] = rows.clone();
                    continue;
                }
                let prior = next.tables.get(name);
                let Some(changes) = index(name, rows) else {
                    if full || prior.is_none_or(|p| p.last_update.as_ref() != Some(rows)) {
                        out["cache"]["updated"][name] = rows.clone();
                    }
                    next.tables.insert(
                        name.clone(),
                        Table {
                            last_update: Some(rows.clone()),
                            ..Table::default()
                        },
                    );
                    continue;
                };
                let mut values = prior
                    .and_then(|p| p.index.as_deref().cloned())
                    .unwrap_or_default();
                let mut changed = Vec::new();
                for (key, row) in changes {
                    if values.get(&key) != Some(&row) {
                        changed.push(row.clone());
                    }
                    values.insert(key, row);
                }
                if !changed.is_empty() {
                    out["cache"]["updated"][name] = Value::Array(changed.into());
                }
                next.tables.insert(
                    name.clone(),
                    Table {
                        index: Some(values.into()),
                        complete: prior.is_some_and(|p| p.complete),
                        ..Table::default()
                    },
                );
            }
        }
        if let Some(tables) = replacements {
            for (name, rows) in tables {
                // Offline payment reflection never changes account state.
                // Other informational snapshots can contain raw storage rows
                // without the replay quests and shared pity shown at login.
                if !full
                    && (path == "/externalPayment/reflect"
                        || (matches!(
                            path,
                            "/profile/top"
                                | "/friend/top"
                                | "/friend/reject"
                                | "/friend/cancel"
                                | "/accountLinkageAnx/info"
                                | "/follower/list"
                                | "/follower/recommendSupportList"
                                | "/present/list"
                        ) && matches!(
                            name.as_str(),
                            "userQuest"
                                | "userGacha"
                                | "userGachaExtraCount"
                                | "userGachaPickupCollateral"
                        )))
                {
                    continue;
                }
                use sha2::{Digest, Sha256};
                let prior = self.tables.get(name);
                let mut hash = Sha256::new();
                serde_json::to_writer(&mut hash, rows).expect("JSON value");
                let fingerprint: [u8; 32] = hash.finalize().into();
                if !full && prior.is_some_and(|p| p.raw == Some(fingerprint)) {
                    continue;
                }
                let values = index(name, rows);
                if let (false, Some(prior), Some(new)) = (
                    full,
                    prior.filter(|p| p.complete && p.index.is_some()),
                    values.as_ref(),
                ) {
                    let old = prior.index.as_ref().expect("filtered index");
                    let changed: Vec<_> = new
                        .iter()
                        .filter(|(k, v)| old.get(*k) != Some(*v))
                        .map(|(_, v)| v.clone())
                        .collect();
                    let removed: Vec<_> = old
                        .iter()
                        .filter(|(k, _)| !new.contains_key(*k))
                        .map(|(_, v)| v.clone())
                        .collect();
                    if !changed.is_empty() {
                        out["cache"]["updated"][name] = Value::Array(changed.into());
                    }
                    if !removed.is_empty() {
                        out["cache"]["deleted"][name] = Value::Array(removed.into());
                    }
                } else if !full {
                    out["cache"]["replaced"][name] = rows.clone();
                }
                next.tables.insert(
                    name.clone(),
                    Table {
                        index: values.map(Into::into),
                        raw: Some(fingerprint),
                        complete: true,
                        last_update: None,
                    },
                );
            }
        }
        next.logged_in = self.logged_in || path == "/login/top";
        let mut payload = payload;
        if !full {
            for zone in ["updated", "deleted", "replaced"] {
                payload["cache"][zone] = out["cache"][zone].take();
            }
        }
        (payload, next)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn support_snapshot_survives_fixed_guest_and_repeat_requests() {
        let (_, mut cache) = DeliveredCache::default().prepare("/login/top", &json!({"cache":{}}));
        let fixed = json!({"userFollower":[{"userId":2,"followerInfo":[]}],"npcFollower":[{"id":7}],"npcSvtFollower":[{"id":8}],"npcSvtEquip":[]});
        let regular = json!({"userFollower":[{"userId":2,"followerInfo":[{"userId":3}]}],"npcFollower":[],"npcSvtFollower":[],"npcSvtEquip":[]});
        for snapshot in [&regular, &fixed, &regular, &regular] {
            let (response, next) =
                cache.prepare("/follower/list", &json!({"cache":{"updated":snapshot}}));
            assert_eq!(&response["cache"]["updated"], snapshot);
            cache = next;
        }
    }
    #[test]
    fn informational_reads_preserve_login_projections() {
        let login = json!({"cache":{"replaced":{"userQuest":[{"userId":2,"questId":1500000100}],
            "userGacha":[{"userId":2,"gachaId":123,"num":11}]}}});
        let raw = json!({"cache":{"replaced":{"userQuest":[],"userGacha":[],"userItem":[{"userId":2,"itemId":3,"num":9}]}}});
        let (_, mut cache) = DeliveredCache::default().prepare("/login/top", &login);
        for path in [
            "/externalPayment/reflect",
            "/profile/top",
            "/follower/list",
            "/present/list",
        ] {
            let (packet, next) = cache.prepare(path, &raw);
            assert_eq!(packet["cache"]["deleted"], json!({}));
            assert!(packet["cache"]["replaced"].get("userGacha").is_none());
            if path == "/externalPayment/reflect" {
                assert_eq!(packet["cache"]["replaced"], json!({}));
            }
            cache = next;
        }
        let (packet, _) = cache.prepare("/home/top", &login);
        for zone in ["replaced", "updated", "deleted"] {
            assert_eq!(packet["cache"][zone], json!({}));
        }
    }
    #[test]
    fn incomplete_delta_keeps_replacement_baseline_incomplete() {
        let cache = DeliveredCache::default();
        let (_, cache) = cache.prepare("/login/top", &json!({"cache":{"replaced":{}}}));
        let (_, cache) = cache.prepare(
            "/home/top",
            &json!({"cache":{"updated":{"userItem":[{"userId":1,"itemId":1,"num":3}]}}}),
        );
        let (out, _) = cache.prepare(
            "/home/top",
            &json!({"cache":{"replaced":{"userItem":[{"userId":1,"itemId":1,"num":3}]}}}),
        );
        assert!(out["cache"]["replaced"].get("userItem").is_some());
    }
    #[test]
    fn deletion_preserves_rows_and_uncommitted_prepare_is_repeatable() {
        let cache = DeliveredCache::default();
        let (_, cache) = cache.prepare(
            "/login/top",
            &json!({"cache":{"replaced":{"userItem":[{"userId":1,"itemId":1,"num":3}]}}}),
        );
        let payload = json!({"cache":{"replaced":{"userItem":[]},"serverTime":12},"response":[]});
        let (first, _) = cache.prepare("/home/top", &payload);
        assert_eq!(first["cache"]["deleted"]["userItem"][0]["num"], 3);
        assert_eq!(first, cache.prepare("/home/top", &payload).0);
    }
}
