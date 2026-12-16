//! Durable bilateral friendship coordination while every account remains in WAL.
//! The coordinator intent is the commit point. Pending delivery blocks the gateway;
//! startup recovers both idempotent account deliveries before exposing any snapshot.
use super::*;
const MARKER: &str = "a23:friend-delivery:";
pub const ROUTES: &[&str] = &["/friend/offer", "/friend/accept", "/friend/remove"];
fn log_path(config: &Config) -> std::path::PathBuf {
    config.runtime.root.join("friend-coordinator.sqlite")
}
fn open(config: &Config) -> Result<Connection> {
    let db = Connection::open(log_path(config))?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS friend_intents(k TEXT PRIMARY KEY,request TEXT NOT NULL,payload TEXT NOT NULL CHECK(json_valid(payload)),delivered INTEGER NOT NULL CHECK(delivered IN(0,1)))")?;
    Ok(db)
}
pub(super) fn ensure_ready(config: &Config) -> Result<()> {
    if !log_path(config).exists() {
        return Ok(());
    }
    let db =
        Connection::open_with_flags(log_path(config), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let pending: i64 = db.query_row(
        "SELECT count(*) FROM friend_intents WHERE delivered=0",
        [],
        |r| r.get(0),
    )?;
    ensure!(
        pending == 0,
        "bilateral friendship recovery required before serving requests"
    );
    Ok(())
}
pub(super) fn friendship(tables: &Value, target: i64, remove: bool, at: i64) -> Result<Value> {
    let scope = tables["userGame"][0]["userId"]
        .as_i64()
        .context("friend owner")?;
    ensure!(
        target > 0 && target != scope,
        "invalid local friendship target"
    );
    let source = rows(tables, "tblFriend")?;
    let mut contacts = BTreeSet::new();
    for row in source {
        ensure!(
            row["userId"] == scope || row["friendId"] == scope,
            "foreign local friendship row"
        );
        if row["status"] == 3 {
            let other = if row["userId"] == scope {
                &row["friendId"]
            } else {
                &row["userId"]
            };
            contacts.insert(other.as_i64().context("friend peer identity")?);
        }
    }
    ensure!(
        remove
            || contacts.contains(&target)
            || (contacts.len() as i64)
                < tables["userGame"][0]["friendKeep"]
                    .as_i64()
                    .context("native friend capacity")?,
        "local friend capacity full"
    );
    let mut result: Vec<_> = source
        .iter()
        .filter(|r| r["userId"] != target && r["friendId"] != target)
        .cloned()
        .collect();
    if !remove {
        let previous = source
            .iter()
            .find(|r| (r["userId"] == target || r["friendId"] == target) && r["status"] == 3);
        result.push(previous.cloned().unwrap_or_else(|| json!({"userId":scope,"friendId":target,"status":3,"flag":0,"createdAt":at,"updatedAt":at})));
    }
    Ok(json!(result))
}
fn deliver(slots: &mut [Slot], key: &str, request: &str, intent: &Value) -> Result<()> {
    ensure!(
        intent["format"] == "a23-wal-bilateral-friend-v1",
        "friend coordinator intent format"
    );
    let marker = format!("{MARKER}{key}");
    let sides = intent["sides"].as_array().context("friend intent sides")?;
    ensure!(
        sides.len() == 2 && sides[0]["scope"] != sides[1]["scope"],
        "exact bilateral friend delivery required"
    );
    // Admission is rechecked for both sides before any new delivery.
    for side in sides {
        let scope = side["scope"].as_u64().context("friend delivery scope")?;
        let slot = slots
            .iter()
            .find(|s| s.identity.user_id == scope)
            .context("friend recovery peer unavailable")?;
        if let Some(prior) = metadata(&slot.hot, &marker)? {
            ensure!(prior == request, "friend delivery receipt conflict");
        } else {
            ensure!(
                digest(&serde_json::to_vec(&slot.tables["tblFriend"])?)
                    == side["before_sha256"]
                        .as_str()
                        .context("friend prior digest")?,
                "friend recovery precondition differs"
            );
        }
    }
    for side in sides {
        let scope = side["scope"].as_u64().context("friend delivery scope")?;
        let slot = slots
            .iter_mut()
            .find(|s| s.identity.user_id == scope)
            .context("friend recovery peer unavailable")?;
        if metadata(&slot.hot, &marker)?.is_none() {
            let changed = Map::from_iter([("tblFriend".into(), side["after"].clone())]);
            let meta = BTreeMap::from([(marker.clone(), request.to_owned())]);
            let rev = revision(&slot.hot)?;
            lsg_store::commit_operation(
                &mut slot.hot,
                rev,
                &changed,
                &meta,
                &slot.counters,
                &json!({"kind":"friend.bilateral.delivery","coordinator_key":key,"path":intent["path"],"at":intent["at"],"peer":side["peer"]}),
            )?;
            slot.tables["tblFriend"] = side["after"].clone();
        }
        lsg_store::flush_audit(&mut slot.hot, &mut slot.cold)?;
    }
    Ok(())
}
pub(super) fn recover(config: &Config, slots: &mut [Slot]) -> Result<usize> {
    let mut db = open(config)?;
    let intents: Vec<(String, String, String)> = {
        let mut query = db.prepare(
            "SELECT k,request,payload FROM friend_intents WHERE delivered=0 ORDER BY rowid",
        )?;
        query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    for (key, request, raw) in &intents {
        let intent: Value = serde_json::from_str(raw)?;
        ensure!(
            digest(&serde_json::to_vec(&intent["business"])?) == *request,
            "friend intent request digest differs"
        );
        deliver(slots, key, request, &intent)?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure!(
            tx.execute(
                "UPDATE friend_intents SET delivered=1 WHERE k=? AND delivered=0",
                [key]
            )? == 1,
            "friend recovery intent state"
        );
        tx.commit()?;
    }
    Ok(intents.len())
}
pub(super) fn coordinate(
    config: &Config,
    slots: &mut [Slot],
    index: usize,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    full_routes::exact(fields, &["targetUserId"], &[])?;
    ensure!(
        ROUTES.contains(&path) && at > 0,
        "native coordinated friend route/time required"
    );
    let target = number(fields, "targetUserId")?;
    let scope = slots[index].identity.user_id;
    ensure!(
        target > 0 && target as u64 != scope,
        "invalid local friendship target"
    );
    let peer = slots
        .iter()
        .position(|s| s.identity.user_id == target as u64)
        .context("local friend target is not registered")?;
    let key = text(fields, "idempotencyKey")?;
    ensure!(
        !key.is_empty() && key.len() <= 128,
        "bounded native friendship operation key"
    );
    let identity = digest(&serde_json::to_vec(&json!([scope, path, key]))?);
    let business = json!({"path":path,"scope":scope,"target":target});
    let request = digest(&serde_json::to_vec(&business)?);
    let mut db = open(config)?;
    let prior: Option<(String, String, i64)> = db
        .query_row(
            "SELECT request,payload,delivered FROM friend_intents WHERE k=?",
            [&identity],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((pin, raw, done)) = prior {
        ensure!(pin == request, "friendship operation key payload conflict");
        if done == 0 {
            deliver(slots, &identity, &request, &serde_json::from_str(&raw)?)?;
            db.execute(
                "UPDATE friend_intents SET delivered=1 WHERE k=?",
                [&identity],
            )?;
        }
    } else {
        ensure_ready(config)?;
        let sides: Vec<_> = [(index, target), (peer, scope as i64)].into_iter().map(|(i,other)| -> Result<Value> {
            Ok(json!({"scope":slots[i].identity.user_id,"peer":other,"before_sha256":digest(&serde_json::to_vec(&slots[i].tables["tblFriend"])?),"after":friendship(&slots[i].tables,other,path=="/friend/remove",at)?}))
        }).collect::<Result<_>>()?;
        let intent = json!({"format":"a23-wal-bilateral-friend-v1","business":business,"path":path,"at":at,"sides":sides});
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO friend_intents VALUES(?,?,?,0)",
            rusqlite::params![identity, request, serde_json::to_string(&intent)?],
        )?;
        tx.commit()?;
        // From this point on the intent is committed. Any failure leaves it pending,
        // and ensure_ready fences every subsequent request until startup recovery.
        deliver(slots, &identity, &request, &intent)?;
        db.execute(
            "UPDATE friend_intents SET delivered=1 WHERE k=?",
            [&identity],
        )?;
    }
    let success = if path == "/friend/offer" {
        json!({"status":"0","title":"","message":""})
    } else {
        json!({})
    };
    Ok(packet(
        match path {
            "/friend/offer" => "friend_offer",
            "/friend/accept" => "friend_accept",
            _ => "friend_remove",
        },
        success,
        json!({"tblFriend":slots[index].tables["tblFriend"]}),
        at,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn friendship_preserves_existing_and_removes_both_orientations() {
        let tables = json!({"userGame":[{"userId":1,"friendKeep":1}],"tblFriend":[{"userId":2,"friendId":1,"status":3,"flag":9,"createdAt":10,"updatedAt":10}]});
        assert_eq!(
            friendship(&tables, 2, false, 20).unwrap(),
            tables["tblFriend"]
        );
        assert_eq!(friendship(&tables, 2, true, 20).unwrap(), json!([]));
        assert!(friendship(&tables, 3, false, 20).is_err());
    }
    fn test_config(root: &std::path::Path, capacities: &[i64]) -> Result<Config> {
        let mut config = Config::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .context("crates")?
                .parent()
                .context("workspace")?
                .join("config.example.toml"),
        )?;
        config.runtime.root = root.join("runtime");
        config.runtime.saves = config.runtime.root.join("saves");
        config.runtime.audit = config.runtime.root.join("audit");
        std::fs::create_dir_all(&config.runtime.root)?;
        config.business.slots.clear();
        for (index, capacity) in capacities.iter().enumerate() {
            let scope = index as u64 + 1;
            let name = format!("friend-test-{scope}");
            let slot = lsg_config::BusinessSlot {
                name: name.clone(),
                hot: config.runtime.saves.join(format!("{name}.sqlite")),
                cold: config.runtime.audit.join(format!("{name}.sqlite")),
            };
            lsg_store::create_account(
                &slot.hot,
                &slot.cold,
                &json!({"userGame":[{"userId":scope,"friendKeep":capacity}],"tblFriend":[],"retainedProof":[{"owner":scope,"value":"unchanged"}]}),
            )?;
            config.business.slots.push(slot);
        }
        Ok(config)
    }
    fn test_slots(config: &Config) -> Result<Vec<Slot>> {
        config
            .business
            .slots
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let (hot, cold) = lsg_store::open_pair(&entry.hot, &entry.cold)?;
                let tables = lsg_store::state(&hot)?;
                let counters = hot
                    .prepare("SELECT k,v FROM counters")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(Slot {
                    name: entry.name.clone(),
                    hot,
                    cold,
                    tables,
                    counters,
                    identity: Identity {
                        user_id: index as u64 + 1,
                        auth_key: "test".into(),
                        secret_key: "test".into(),
                        salt: "test".into(),
                        password_hash: "test".into(),
                    },
                    cache: DeliveredCache::default(),
                })
            })
            .collect()
    }
    fn friend_fields(target: i64, key: &str) -> Fields {
        serde_json::from_value(json!({"targetUserId":target,"idempotencyKey":key})).unwrap()
    }
    fn durable_snapshot(slots: &[Slot]) -> Result<Value> {
        let states=slots.iter().map(|slot| -> Result<Value> {
            Ok(json!({"tables":lsg_store::state(&slot.hot)?,"revision":revision(&slot.hot)?,
                "markers":slot.hot.query_row::<i64,_,_>("SELECT count(*) FROM metadata WHERE k LIKE 'a23:friend-delivery:%'",[],|r|r.get(0))?,
                "outbox":slot.hot.query_row::<i64,_,_>("SELECT count(*) FROM outbox",[],|r|r.get(0))?,
                "audit":slot.cold.query_row::<i64,_,_>("SELECT count(*) FROM a23_audit_events",[],|r|r.get(0))?}))
        }).collect::<Result<Vec<_>>>()?;
        Ok(json!(states))
    }
    fn assert_friend_pair(slots: &[Slot], expected_revision: i64, connected: bool) -> Result<()> {
        for (index, slot) in slots.iter().take(2).enumerate() {
            assert_eq!(revision(&slot.hot)?, expected_revision);
            let actual = lsg_store::state(&slot.hot)?;
            assert_eq!(actual, slot.tables);
            assert_eq!(
                actual["retainedProof"],
                json!([{"owner":index as u64+1,"value":"unchanged"}])
            );
            let rows = rows(&actual, "tblFriend")?;
            assert_eq!(rows.len(), usize::from(connected));
            if connected {
                assert_eq!(rows[0]["userId"], json!(index as u64 + 1));
                assert_eq!(rows[0]["friendId"], json!(2 - index as u64));
                assert_eq!(rows[0]["status"], 3);
            }
            assert_eq!(
                slot.hot
                    .query_row::<String, _, _>("PRAGMA journal_mode", [], |r| r.get(0))?,
                "wal"
            );
            assert_eq!(
                slot.cold.query_row::<i64, _, _>(
                    "SELECT count(*) FROM a23_audit_events",
                    [],
                    |r| r.get(0)
                )?,
                expected_revision
            );
        }
        Ok(())
    }
    #[test]
    fn bilateral_wal_offer_accept_remove_and_same_key_payload_conflict() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = test_config(dir.path(), &[2, 2, 2])?;
        let mut slots = test_slots(&config)?;
        let fields = friend_fields(2, "one-offer");
        coordinate(&config, &mut slots, 0, "/friend/offer", &fields, 100)?;
        assert_friend_pair(&slots, 1, true)?;
        let once = durable_snapshot(&slots)?;
        coordinate(&config, &mut slots, 0, "/friend/offer", &fields, 101)?;
        assert_eq!(durable_snapshot(&slots)?, once);
        assert!(
            coordinate(
                &config,
                &mut slots,
                0,
                "/friend/offer",
                &friend_fields(3, "one-offer"),
                102
            )
            .is_err()
        );
        assert_eq!(durable_snapshot(&slots)?, once);
        coordinate(
            &config,
            &mut slots,
            1,
            "/friend/accept",
            &friend_fields(1, "one-accept"),
            103,
        )?;
        assert_friend_pair(&slots, 2, true)?;
        coordinate(
            &config,
            &mut slots,
            0,
            "/friend/remove",
            &friend_fields(2, "one-remove"),
            104,
        )?;
        assert_friend_pair(&slots, 3, false)?;
        assert_eq!(revision(&slots[2].hot)?, 0);
        ensure_ready(&config)?;
        Ok(())
    }
    #[test]
    fn pending_intent_fences_requests_and_recovers_one_sided_commit_exactly_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = test_config(dir.path(), &[2, 2])?;
        let mut slots = test_slots(&config)?;
        slots[1].hot.execute_batch("CREATE TEMP TRIGGER reject_friend_delivery BEFORE INSERT ON account_tables WHEN NEW.name='tblFriend' BEGIN SELECT RAISE(ABORT,'injected second-side write failure'); END;")?;
        let fields = friend_fields(2, "crash-recovery");
        assert!(coordinate(&config, &mut slots, 0, "/friend/offer", &fields, 100).is_err());
        assert_eq!(revision(&slots[0].hot)?, 1);
        assert_eq!(revision(&slots[1].hot)?, 0);
        assert_eq!(
            slots[0].tables["tblFriend"]
                .as_array()
                .context("first friend rows")?
                .len(),
            1
        );
        assert_eq!(slots[1].tables["tblFriend"], json!([]));
        assert!(ensure_ready(&config).is_err());
        assert_eq!(
            open(&config)?.query_row::<i64, _, _>(
                "SELECT count(*) FROM friend_intents WHERE delivered=0",
                [],
                |r| r.get(0)
            )?,
            1
        );
        // Simulate process loss: the transient fault disappears, while the
        // durable intent and first side's delivery marker survive reopening.
        drop(slots);
        let mut reopened = test_slots(&config)?;
        assert!(ensure_ready(&config).is_err());
        assert_eq!(recover(&config, &mut reopened)?, 1);
        ensure_ready(&config)?;
        assert_friend_pair(&reopened, 1, true)?;
        let after = durable_snapshot(&reopened)?;
        assert_eq!(recover(&config, &mut reopened)?, 0);
        coordinate(&config, &mut reopened, 0, "/friend/offer", &fields, 200)?;
        assert_eq!(durable_snapshot(&reopened)?, after);
        Ok(())
    }
    #[test]
    fn peer_capacity_refusal_creates_no_intent_and_writes_neither_account() -> Result<()> {
        for capacities in [[0, 2], [2, 0]] {
            let dir = tempfile::tempdir()?;
            let config = test_config(dir.path(), &capacities)?;
            let mut slots = test_slots(&config)?;
            let before = durable_snapshot(&slots)?;
            assert!(
                coordinate(
                    &config,
                    &mut slots,
                    0,
                    "/friend/offer",
                    &friend_fields(2, "full-capacity"),
                    100
                )
                .is_err()
            );
            assert_eq!(durable_snapshot(&slots)?, before);
            assert_eq!(
                open(&config)?.query_row::<i64, _, _>(
                    "SELECT count(*) FROM friend_intents",
                    [],
                    |r| r.get(0)
                )?,
                0
            );
            ensure_ready(&config)?;
        }
        Ok(())
    }
}
