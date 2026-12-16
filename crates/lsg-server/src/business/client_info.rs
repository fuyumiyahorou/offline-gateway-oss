//! Native offline informational reads from NewAccountNativeRuntime.handle.
//! Payments have no offline writer; these routes only publish the current view.
use super::*;

pub const ROUTES: &[&str] = &[
    "/accountLinkageAnx/info",
    "/externalPayment/reflect",
    "/friend/reject",
    "/friend/cancel",
];

pub(super) fn linkage_status(projection: Value, at: i64) -> Value {
    packet(
        "account_linkage_anx_info",
        json!({"notificationType":0,"serviceError":false}),
        projection,
        at,
    )
}

pub(super) fn reply(path: &str, fields: &Fields, tables: &Value, at: i64) -> Result<Value> {
    if matches!(path, "/friend/reject" | "/friend/cancel") {
        let target = fields
            .get("targetUserId")
            .and_then(Value::as_i64)
            .context("native integer targetUserId required")?;
        ensure!(
            target > 0
                && target != number(fields, "userId")?
                && fields.keys().all(|k| [
                    "userId",
                    "authKey",
                    "appVer",
                    "dateVer",
                    "lastAccessTime",
                    "verCode",
                    "idempotencyKey",
                    "dataVer",
                    "authCode",
                    "targetUserId"
                ]
                .contains(&k.as_str())),
            "invalid native friend compatibility target/fields"
        );
    }
    let mut projected = tables.clone();
    for game in rows_mut(&mut projected, "userGame")? {
        let game = game
            .as_object_mut()
            .context("public informational userGame")?;
        game.remove("syntheticTestAccount");
        game.remove("derivedTestAccount");
    }
    if path == "/accountLinkageAnx/info" {
        return Ok(linkage_status(projected, at));
    }
    let (nid, success) = match path {
        "/externalPayment/reflect" => (
            "external_payment_reflect",
            json!({"externalPaymentResults":[]}),
        ),
        // These acknowledgements are explicitly read-only in the pinned source.
        "/friend/reject" => ("friend_reject", json!({})),
        "/friend/cancel" => ("friend_cancel", json!({})),
        _ => bail!("unsupported client informational route"),
    };
    Ok(packet(nid, success, projected, at))
}
