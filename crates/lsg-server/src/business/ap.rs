//! Natural AP clock and apple/stone/bronze-fruit proposals from the A22 ledger.
use super::*;
pub const ROUTES: &[&str] = &["/item/recover", "/shop/purchaseByStone"];
fn n(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("integer AP {key} required"))
}
pub fn status(game: &Value, at: i64, interval: i64) -> Result<Value> {
    ensure!(interval > 0, "positive AP interval required");
    let maximum = n(game, "actMax")?;
    let full = n(game, "actRecoverAt")?;
    let carry = n(game, "carryOverActPoint")?;
    ensure!(maximum > 0 && full >= 0 && carry >= 0, "invalid AP state");
    let remaining = full.checked_sub(at).context("AP clock overflow")?.max(0);
    let missing = remaining
        .checked_add(interval - 1)
        .context("AP debt overflow")?
        / interval;
    let base = (maximum - missing).max(0);
    let carry = if base == maximum { carry } else { 0 };
    Ok(
        json!({"base":base,"carry":carry,"total":base.checked_add(carry).context("AP total overflow")?,
        "next_seconds":if remaining==0 {0} else {let v=remaining%interval;if v==0{interval}else{v}},"full_seconds":remaining}),
    )
}
pub fn spend(
    game: &mut Value,
    at: i64,
    cost: i64,
    interval: i64,
    allow_zero: bool,
) -> Result<Value> {
    ensure!(cost >= 0 && (cost > 0 || allow_zero), "invalid AP cost");
    let before = status(game, at, interval)?;
    if cost == 0 {
        return Ok(before);
    }
    ensure!(
        n(game, "carryOverActPoint")? == 0 || before["base"] == game["actMax"],
        "hidden carry-over AP is unverified"
    );
    ensure!(n(&before, "total")? >= cost, "insufficient AP");
    let carried = n(&before, "carry")?.min(cost);
    let regular = cost - carried;
    let mut proposed = game.clone();
    proposed["carryOverActPoint"] = json!(n(game, "carryOverActPoint")? - carried);
    if regular > 0 {
        proposed["actRecoverAt"] = json!(
            n(game, "actRecoverAt")?
                .max(at)
                .checked_add(regular.checked_mul(interval).context("AP cost overflow")?)
                .context("AP clock overflow")?
        );
    }
    let result = status(&proposed, at, interval)?;
    *game = proposed;
    Ok(result)
}
fn recover_game(game: &mut Value, amount: i64, at: i64, interval: i64) -> Result<()> {
    ensure!(amount > 0, "positive AP recovery required");
    let before = status(game, at, interval)?;
    ensure!(
        n(game, "carryOverActPoint")? == 0 || before["base"] == game["actMax"],
        "hidden carry-over AP recovery is unverified"
    );
    let maximum = n(game, "actMax")?;
    if n(&before, "base")?
        .checked_add(amount)
        .context("AP recovery overflow")?
        >= maximum
    {
        game["actRecoverAt"] = json!(at);
        game["carryOverActPoint"] = json!(
            n(&before, "total")?
                .checked_add(amount)
                .context("AP recovery overflow")?
                - maximum
        );
    } else {
        game["actRecoverAt"] = json!(
            n(game, "actRecoverAt")?
                .checked_sub(amount.checked_mul(interval).context("AP amount overflow")?)
                .context("AP clock overflow")?
        );
    }
    game["updatedAt"] = json!(at);
    ensure!(
        n(&status(game, at, interval)?, "total")? == n(&before, "total")? + amount,
        "AP conservation failed"
    );
    Ok(())
}
pub fn execute(
    tables: &mut Value,
    path: &str,
    fields: &Fields,
    at: i64,
    interval: i64,
) -> Result<Value> {
    ensure!(
        [60, 300].contains(&interval),
        "verified AP interval required"
    );
    let quantity = number(fields, "num")?;
    ensure!(
        (1..=99).contains(&quantity),
        "bounded AP recovery count required"
    );
    let mut game = rows(tables, "userGame")?
        .first()
        .context("AP owner")?
        .clone();
    let scope = n(&game, "userId")?;
    ensure!(
        scope > 0
            && rows(tables, "userGame")?.len() == 1
            && rows(tables, "tblUserGame")?.len() == 1
            && tables["tblUserGame"][0]["userId"] == scope,
        "AP account scope mismatch"
    );
    let mut items = rows(tables, "userItem")?.clone();
    let mut debit = |item: i64| -> Result<()> {
        let found: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(_, r)| r["itemId"] == item)
            .map(|(i, _)| i)
            .collect();
        ensure!(found.len() == 1, "unique AP inventory required");
        let row = &mut items[found[0]];
        ensure!(
            row["userId"] == scope && n(row, "num")? >= quantity,
            "insufficient owned AP item"
        );
        row["num"] = json!(n(row, "num")? - quantity);
        row["updatedAt"] = json!(at);
        Ok(())
    };
    let detail = if path == "/shop/purchase" {
        ensure!(
            number(fields, "id")? == 13000000,
            "saved bronze fruit shop required"
        );
        debit(103)?;
        spend(&mut game, at, 40 * quantity, interval, false)?;
        game["updatedAt"] = json!(at);
        let found: Vec<_> = items
            .iter()
            .enumerate()
            .filter(|(_, r)| r["itemId"] == 104)
            .map(|(i, _)| i)
            .collect();
        ensure!(found.len() <= 1, "duplicate bronze fruit inventory");
        if let Some(index) = found.first() {
            let row = &mut items[*index];
            ensure!(
                row["userId"] == scope && n(row, "num")? >= 0,
                "invalid bronze fruit inventory"
            );
            row["num"] = json!(
                n(row, "num")?
                    .checked_add(quantity)
                    .context("fruit overflow")?
            );
            row["updatedAt"] = json!(at);
        } else {
            items.push(
                json!({"userId":scope,"itemId":104,"num":quantity,"createdAt":at,"updatedAt":at}),
            );
        }
        json!({"offline_rule":crate::byo::label("offline-local-workshop-v1"),"shop_id":13000000,"num":quantity,"spent_ap":40*quantity,"spent_seedlings":quantity})
    } else {
        let recovery = if path == "/shop/purchaseByStone" {
            ensure!(number(fields, "id")? == 2, "saved AP stone shop required");
            1
        } else {
            ensure!(path == "/item/recover", "unknown AP recovery route");
            let r = number(fields, "recoverId")?;
            ensure!((2..=5).contains(&r), "saved fruit recovery required");
            r
        };
        let maximum = n(&game, "actMax")?;
        let amount = if recovery == 1 {
            let free = n(&game, "freeStone")?;
            let paid = n(&game, "chargeStone")?;
            let total = n(&game, "stone")?;
            ensure!(
                free >= quantity
                    && paid >= 0
                    && total == free.checked_add(paid).context("stone overflow")?,
                "insufficient free stones or invalid stone ledger"
            );
            game["freeStone"] = json!(free - quantity);
            game["stone"] = json!(total - quantity);
            maximum
                .checked_mul(quantity)
                .context("AP stone recovery overflow")?
        } else {
            let (item, value) = match recovery {
                2 => (100, 1000),
                3 => (101, 500),
                4 => (102, 10),
                5 => (104, 40),
                _ => unreachable!(),
            };
            debit(item)?;
            let each = if item == 100 || item == 101 {
                maximum
                    .checked_mul(value)
                    .and_then(|v| v.checked_add(999))
                    .context("fruit AP overflow")?
                    / 1000
            } else {
                value
            };
            each.checked_mul(quantity)
                .context("fruit recovery overflow")?
        };
        recover_game(&mut game, amount, at, interval)?;
        json!({"offline_rule":crate::byo::label("offline-local-workshop-v1"),"recover_id":recovery,"num":quantity,"recovered_ap":amount,"paid_stone_spent":0})
    };
    tables["userGame"] = json!([game]);
    tables["userItem"] = json!(items);
    Ok(detail)
}
pub fn interval(master: &Value) -> Result<i64> {
    let constants: Vec<_> = rows(master, "mstConstant")?
        .iter()
        .filter(|r| r["name"] == "ONE_ACT")
        .collect();
    ensure!(constants.len() == 1, "unique AP interval constant required");
    let value = n(constants[0], "value")?;
    ensure!([60, 300].contains(&value), "verified AP interval required");
    Ok(value)
}
