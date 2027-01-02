//! Read-only native summon-detail resource. Viewing never rotates or initializes pools.
use super::training::{list, n};
use super::*;
use axum::http::Method;
#[path = "summon_detail_template.rs"]
mod template;
pub const PATH: &str = "/webview/summonDetail";
fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}
fn percent(numerator: u128, denominator: u128) -> Result<String> {
    ensure!(denominator > 0, "positive detail probability denominator");
    let scaled = numerator
        .checked_mul(100_000_000)
        .context("detail probability overflow")?;
    let mut value = scaled / denominator;
    let remainder = scaled % denominator;
    if remainder > denominator - remainder || remainder == denominator - remainder && value % 2 == 1
    {
        value += 1;
    }
    Ok(format!("{}.{:06}%", value / 1_000_000, value % 1_000_000))
}
pub fn parse_query(query: &str) -> Result<(u64, i64)> {
    ensure!(query.len() <= 128, "bounded native detail query required");
    let values = auth::raw_form(query)?;
    ensure!(
        (2..=3).contains(&values.len())
            && values.contains_key("userId")
            && values.contains_key("gachaId")
            && values
                .keys()
                .all(|k| ["userId", "gachaId", "lastAccessTime", "v"].contains(&k.as_str())),
        "exact native detail/cache fields required"
    );
    let mut numbers = BTreeMap::new();
    for (key, value) in values {
        ensure!(
            !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()),
            "canonical detail integer required"
        );
        let number = value.parse::<i64>()?;
        ensure!(
            number >= 0 && number.to_string() == value,
            "canonical detail integer required"
        );
        numbers.insert(key, number);
    }
    ensure!(
        numbers["userId"] > 0 && numbers["gachaId"] > 0,
        "positive detail identity required"
    );
    Ok((numbers["userId"] as u64, numbers["gachaId"]))
}
fn boosted_guarantee(master: &Value, gid: i64, target: i64) -> Result<String> {
    if gid == 21001 {
        return Ok("<p>Excluded from featured counters.</p>".to_owned());
    }
    let name = list(master, "mstSvt")
        .find(|r| r["id"] == target)
        .context("detail pickup guarantee target")?["name"]
        .as_str()
        .context("detail pickup target name")?;
    Ok(format!(
        "<p>Featured target <strong>{}</strong>. After 109 misses, result 110 is guaranteed. Progress repeats across rotations.</p>",
        escape(name)
    ))
}
pub fn render(
    master: &Value,
    pool: &summon_rules::Pool,
    per_draw: i64,
    title: &str,
    a1: bool,
    mode: economy_rules::Economy,
) -> Result<String> {
    ensure!(
        matches!(per_draw, 5 | 10) && !title.trim().is_empty(),
        "source-bound detail Mana/title required"
    );
    let boosted = mode != economy_rules::Economy::Canonical;
    let category_total = pool.category_weights.keys().try_fold(0_u128, |v, key| {
        v.checked_add(pool.category_weight(key, mode).context("category")? as u128)
            .context("detail category weights overflow")
    })?;
    ensure!(
        category_total > 0,
        "positive source detail weights required"
    );
    let native = list(master, "mstGacha")
        .find(|r| r["id"] == pool.gacha_id)
        .context("detail native pool")?;
    let mut featured = BTreeSet::new();
    for pickup in list(master, "mstGachaPickup").filter(|r| r["id"] == native["pickupId"]) {
        let gifts: Vec<_> = list(master, "mstGift")
            .filter(|r| r["id"] == pickup["giftId"])
            .collect();
        ensure!(
            !gifts.is_empty() && gifts[0]["type"] == 1 && gifts.iter().all(|v| *v == gifts[0]),
            "detail pickup gift binding"
        );
        featured.insert(n(gifts[0], "objectId")?);
    }
    let mut sections = Vec::new();
    for (category, label) in [
        ("svt5", crate::byo::label("Unit 5")),
        ("svt4", crate::byo::label("Unit 4")),
        ("svt3", crate::byo::label("Unit 3")),
        ("ce5", crate::byo::label("Gear 5")),
        ("ce4", crate::byo::label("Gear 4")),
        ("ce3", crate::byo::label("Gear 3")),
    ] {
        let weight = pool
            .category_weight(category, mode)
            .context("detail category weight")? as u128;
        // Pool::batch draws a category first, then a ticket within it.
        // Different categories may use independent integer scales.
        let within: u128 = pool
            .cards
            .iter()
            .filter(|c| c.category == category)
            .map(|c| u128::from(c.weight))
            .sum();
        let category_weight = weight;
        let mut cards = Vec::new();
        for card in pool.cards.iter().filter(|c| c.category == category) {
            let definition = list(master, "mstSvt")
                .find(|r| r["id"] == card.id)
                .context("detail servant definition")?;
            cards.push((
                n(definition, "collectionNo")?,
                card.id,
                card.weight,
                definition["name"].as_str().context("detail servant name")?,
            ));
        }
        cards.sort_by_key(|(collection, id, _, _)| (*collection, *id));
        let mut rows = String::new();
        for (_, id, weight, name) in &cards {
            rows.push_str(&format!(
                "<tr><td>{}{}</td><td>{}</td></tr>",
                escape(name),
                if featured.contains(id) {
                    " <strong>Featured</strong>"
                } else {
                    ""
                },
                percent(
                    u128::from(*weight) * category_weight,
                    within
                        .checked_mul(category_total)
                        .context("detail probability denominator overflow")?
                )?
            ));
        }
        let label = escape(label);
        sections.push(format!("<section><h2>{label} · {} entries</h2><p>Weight {}</p><table><tr><th>Name</th><th>Probability</th></tr>{rows}</table></section>",cards.len(),percent(weight,category_total)?));
    }
    let fees = format!(
        "<tr><td>Single</td><td>3</td><td>1 + one every ten</td><td>{per_draw}</td></tr><tr><td>Batch</td><td>30</td><td>11</td><td>{}</td></tr><tr><td>Ticket</td><td>1</td><td>1</td><td>0</td></tr>",
        10 * per_draw
    );
    let guarantee = if boosted {
        boosted_guarantee(master, pool.gacha_id, pool.pickup_target_svt_id)?
    } else if pool.gacha_id == 21001 {
        "<p>Story pool. Availability depends on progress.</p>".to_owned()
    } else {
        let target = list(master, "mstSvt")
            .find(|r| r["id"] == pool.pickup_target_svt_id)
            .context("detail pickup guarantee target")?["name"]
            .as_str()
            .context("detail pickup target name")?;
        format!(
            "<p>Target <strong>{}</strong>. After 329 misses, result 330 is guaranteed for this rotation.</p>",
            escape(target)
        )
    };
    let body = template::body(title, &guarantee, per_draw, &fees, &sections);
    Ok(if a1 {
        body.replacen("<body>", "<body><p>Featured pool</p>", 1)
    } else {
        body
    })
}
fn bonus(master: &Value, gid: i64) -> Result<i64> {
    let mut gifts = BTreeMap::new();
    for row in list(master, "mstGachaExtraGift").filter(|r| r["gachaId"] == gid) {
        let idx = n(row, "idx")?;
        ensure!(
            (1..=3).contains(&idx) && row["bonusType"] == 1 && !gifts.contains_key(&idx),
            "reviewed detail bonus modes required"
        );
        let group: Vec<_> = list(master, "mstGift")
            .filter(|r| r["id"] == row["giftId"])
            .collect();
        ensure!(
            group.len() == 1 && group[0]["type"] == 2 && group[0]["objectId"] == 3,
            "detail ordinary Mana gift binding"
        );
        for key in ["args", "isAdd", "eventGroupId", "fromType"] {
            ensure!(
                group[0]
                    .get(key)
                    .is_none_or(|v| *v == 0 || *v == Value::Null || *v == false || *v == json!([])),
                "unreviewed detail Mana gift arguments"
            );
        }
        gifts.insert(idx, n(group[0], "num")?);
    }
    let single = *gifts.get(&1).context("detail single Mana mode missing")?;
    ensure!(
        matches!(single, 5 | 10)
            && gifts.get(&2) == Some(&(10 * single))
            && gifts.get(&3).is_none_or(|n| *n == single),
        "ordinary detail Mana amounts differ"
    );
    Ok(single)
}
fn reply(status: StatusCode, body: impl Into<String>, html: bool) -> Response {
    let mut response = (status, body.into()).into_response();
    let headers = response.headers_mut();
    headers.insert(
        "Content-Type",
        if html {
            "text/html; charset=utf-8"
        } else {
            "text/plain; charset=utf-8"
        }
        .parse()
        .expect("static content type"),
    );
    headers.insert(
        "Cache-Control",
        "no-store".parse().expect("static cache control"),
    );
    headers.insert(
        "X-Content-Type-Options",
        "nosniff".parse().expect("static nosniff"),
    );
    headers.insert(
        "Referrer-Policy",
        "no-referrer".parse().expect("static referrer"),
    );
    if html {
        headers.insert("Content-Security-Policy","default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'".parse().expect("static CSP"));
    }
    response
}
pub(super) async fn handle(
    State(gateway): State<Arc<Mutex<Gateway>>>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    body: Bytes,
) -> Response {
    if method != Method::GET || !body.is_empty() {
        return reply(
            StatusCode::METHOD_NOT_ALLOWED,
            "offline: catalogue summon detail method refused",
            false,
        );
    }
    let Ok((scope, gid)) = parse_query(uri.query().unwrap_or("")) else {
        return reply(
            StatusCode::BAD_REQUEST,
            "offline: catalogue summon detail query refused",
            false,
        );
    };
    let Ok(gateway) = gateway.lock() else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            "offline: catalogue summon detail session unavailable",
            false,
        );
    };
    if native_friends::ensure_ready(&gateway.config).is_err() {
        return reply(
            StatusCode::CONFLICT,
            "offline: catalogue summon detail session unavailable",
            false,
        );
    }
    let Some(index) = gateway
        .slots
        .iter()
        .position(|s| s.identity.user_id == scope)
    else {
        return reply(
            StatusCode::FORBIDDEN,
            "offline: catalogue summon detail scope refused",
            false,
        );
    };
    let slot = &gateway.slots[index];
    let Some(catalog) = &gateway.summon_catalog else {
        return reply(
            StatusCode::NOT_FOUND,
            "offline: catalogue summon detail unavailable",
            false,
        );
    };
    let Some(week) = slot.counters.get("catalog:week").copied() else {
        return reply(
            StatusCode::NOT_FOUND,
            "offline: catalogue summon detail unavailable",
            false,
        );
    };
    let outcome = (|| -> Result<String> {
        let mut subset;
        let master = if let Some(p) = &gateway.pack {
            let pickup = list(&gateway.master, "mstGacha")
                .find(|r| r["id"] == gid)
                .and_then(|r| r["pickupId"].as_i64())
                .unwrap_or(0);
            subset = p.draw(gid, pickup)?;
            for key in ["mstGacha", "mstSvt"] {
                subset[key] = gateway.master[key].clone();
            }
            &subset
        } else {
            &gateway.master
        };
        // Freeze to the already persisted week. The cloned counters are never published.
        let at = (week * 7 - 3) * 86400 - 5 * 3600 + 1;
        let mut counters = slot.counters.clone();
        let (active, chapter_keys) =
            catalog.active_with_chapters(&gateway.master, &slot.tables, &mut counters, at)?;
        ensure!(
            slot.counters
                .iter()
                .all(|(k, v)| counters.get(k) == Some(v))
                && counters.iter().all(|(k, v)| slot.counters.contains_key(k)
                    || (k.starts_with("catalog:remaining:") && *v == 0)),
            "detail cannot initialize or rotate catalogue counters"
        );
        ensure!(
            gid == 21001 || active.contains(&gid),
            "detail pool absent from saved catalogue"
        );
        let pool = if gid == 21001 {
            catalog.story_pool(&slot.tables)?.0
        } else {
            catalog
                .pools
                .iter()
                .find(|p| p.gacha_id == gid)
                .context("saved detail pool unavailable")?
                .clone()
        };
        let native = list(&gateway.master, "mstGacha")
            .find(|r| r["id"] == gid)
            .context("native detail title")?;
        let display_title = title(catalog, &chapter_keys, gid);
        render(
            master,
            &pool,
            bonus(master, gid)?,
            display_title
                .as_deref()
                .or_else(|| native["name"].as_str())
                .context("native detail name")?,
            display_title.is_some(),
            economy_rules::Economy::parse(&gateway.config.business.economy)?,
        )
    })();
    match outcome {
        Ok(body) => reply(StatusCode::OK, body, true),
        Err(_) => reply(
            StatusCode::NOT_FOUND,
            "offline: catalogue summon detail unavailable",
            false,
        ),
    }
}

/// Chapter labels are source-normalized by the pinned compact-policy exporter.
/// Input key order matches the saved golden snapshot's sorted chapter keys.
pub fn title(catalog: &summon_rules::Catalog, chapter_keys: &[String], gid: i64) -> Option<String> {
    let mut labels = Vec::new();
    for key in chapter_keys {
        if catalog
            .chapter_pools
            .get(key)
            .is_some_and(|ids| ids.contains(&gid))
            && let Some(label) = catalog.chapter_titles.get(key)
            && !labels.contains(label)
        {
            labels.push(label.clone());
        }
    }
    if labels.is_empty() {
        return None;
    }
    let target = catalog.pool_target_names.get(&gid.to_string())?;
    Some(format!("{} Featured ({target})", labels.join(" / ")))
}

pub fn verify_titles(catalog_path: &std::path::Path, vectors: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let catalog: summon_rules::Catalog =
        serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(catalog_path)?))?;
    let mut cases = 0;
    for line in std::io::BufReader::new(std::fs::File::open(vectors)?).lines() {
        let row: Value = serde_json::from_str(&line?)?;
        let keys: Vec<String> = serde_json::from_value(row["chapter_keys"].clone())?;
        let gid = row["gid"].as_i64().context("title vector pool id")?;
        ensure!(
            json!(title(&catalog, &keys, gid)) == row["expected"],
            "{} title differs",
            row["label"]
        );
        cases += 1;
    }
    Ok(json!({"passed":true,"cases":cases}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boosted_detail_distinguishes_story_and_pickup() {
        let master = json!({"mstSvt":[{"id":7,"name":"<test>"}]});
        let html = boosted_guarantee(&master, 42, 7).unwrap();
        for term in ["109", "110", "repeats", "&lt;test&gt;"] {
            assert!(html.contains(term));
        }
        assert!(!html.contains("330"));
        assert!(
            boosted_guarantee(&master, 21001, 0)
                .unwrap()
                .contains("Excluded")
        );
    }
    #[test]
    fn query_is_canonical_bounded_and_unique() {
        assert_eq!(parse_query("userId=1&gachaId=2&v=0").unwrap(), (1, 2));
        for query in [
            "userId=01&gachaId=2",
            "userId=1&gachaId=2&v=0&lastAccessTime=0",
            "userId=1&userId=2&gachaId=2",
            "userId=1&gachaId=0",
            "userId=true&gachaId=2",
        ] {
            assert!(parse_query(query).is_err());
        }
    }
    #[test]
    fn probability_rounding_matches_decimal_half_even() {
        assert_eq!(percent(1, 3).unwrap(), "33.333333%");
        assert_eq!(percent(1, 512).unwrap(), "0.195312%");
        assert_eq!(percent(3, 512).unwrap(), "0.585938%");
        assert_eq!(escape("<&\"'>"), "&lt;&amp;&quot;&#x27;&gt;");
    }
}
