//! Streaming aggregate comparison of native informational and title-route wires.
use super::*;
pub fn verify_vectors(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut cases = Vec::new();
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let row: Value = serde_json::from_str(&line?)?;
        let route = row["path"].as_str().context("client route path")?;
        let at = row["at"].as_i64().context("client route time")?;
        let fields = row["fields"].as_object().context("client route fields")?;
        let mut state = row["tables"].clone();
        let outcome = match route {
            "/friend/top"
            | "/profile/top"
            | "/follower/list"
            | "/follower/recommendSupportList" => {
                let slots =
                    synthetic_slots(row["slots"].as_array().context("social synthetic peers")?)?;
                social::read(&row["master"], &slots, 0, route, fields, at)
            }
            "/follower/editName" => {
                account::edit(&row["master"], &mut state, route, fields, at).map(|()| json!({}))
            }
            "/gacha/drawHistory" => {
                let db = Connection::open_in_memory()?;
                db.execute_batch("CREATE TABLE new_tutorial_ops(revision INTEGER PRIMARY KEY,payload TEXT NOT NULL)")?;
                db.execute(
                    "INSERT INTO new_tutorial_ops VALUES(?,?)",
                    rusqlite::params![
                        row["record"]["revision"]
                            .as_i64()
                            .context("synthetic draw revision")?,
                        serde_json::to_string(&row["record"])?
                    ],
                )?;
                history::draws(
                    &row["master"],
                    &db,
                    row["scope"].as_i64().context("history scope")?,
                    number(fields, "gachaId")?,
                )
                .map(|rows| {
                    packet(
                        "card_statussync",
                        json!({}),
                        json!({"userGachaDrawHistory":rows}),
                        at,
                    )
                })
            }
            "/accountLinkageAnx/info"
            | "/externalPayment/reflect"
            | "/friend/cancel"
            | "/friend/reject" => client_info::reply(route, fields, &row["tables"], at),
            "/continue/input" => transfer_contracts::preview(&row["game"], at),
            "/continue/prepare" => transfer_contracts::prepare_packet(
                row["scope"].as_u64().context("transfer scope")?,
                row["code"].as_str().context("transfer code")?,
                at,
            ),
            "/continue/decide" => transfer_contracts::decide(
                row["scope"].as_u64().context("transfer scope")?,
                "SYNTHETIC-NATIVE-KEY",
                "SYNTHETIC-NATIVE-SECRET",
                &row["game"],
                at,
            ),
            _ => bail!("unknown aggregate client route vector"),
        };
        if row["rejected"] == true {
            ensure!(outcome.is_err(), "{route} source rejection differs");
        } else {
            let actual = outcome.with_context(|| format!("{route} {}", row["label"]))?;
            if row["kind"] == "transition" {
                ensure!(
                    state == row["expected_tables"],
                    "{route} state differs: {}",
                    first_difference(&state, &row["expected_tables"], "$").unwrap_or_default()
                );
            }
            ensure!(
                actual == row["expected"],
                "{route} {} native packet differs: {}",
                row["label"],
                first_difference(&actual, &row["expected"], "$").unwrap_or_default()
            );
        }
        cases.push(json!({"path":route,"label":row["label"],"passed":true,"rejected":row["rejected"]==true}));
    }
    Ok(json!({"passed":true,"cases":cases}))
}

fn synthetic_slots(values: &[Value]) -> Result<Vec<Slot>> {
    values
        .iter()
        .enumerate()
        .map(|(index, tables)| {
            let user_id = tables["userGame"][0]["userId"]
                .as_u64()
                .context("synthetic peer scope")?;
            Ok(Slot {
                name: format!("synthetic-{index}"),
                hot: Connection::open_in_memory()?,
                cold: Connection::open_in_memory()?,
                tables: tables.clone(),
                identity: Identity {
                    user_id,
                    auth_key: "SYNTHETIC".into(),
                    secret_key: "SYNTHETIC".into(),
                    salt: "SYNTHETIC".into(),
                    password_hash: "SYNTHETIC".into(),
                },
                cache: DeliveredCache::default(),
                counters: BTreeMap::new(),
            })
        })
        .collect()
}
