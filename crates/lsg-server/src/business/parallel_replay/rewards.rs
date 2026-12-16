use super::*;
pub(in crate::business) fn drop_allowed(
    master: &Value,
    kind: &str,
    id: i64,
    tickets: bool,
) -> Result<bool> {
    if kind == "servant" {
        return Ok(rows(master, "mstSvt")?
            .iter()
            .any(|r| r["id"] == id && r["type"] == 3));
    }
    if kind != "item" {
        return Ok(false);
    }
    let Some(item) = rows(master, "mstItem")?.iter().find(|r| r["id"] == id) else {
        return Ok(false);
    };
    let ordinary = matches!(
        (id, item["type"].as_i64()),
        (1, Some(1)) | (2, Some(2)) | (7999, Some(12))
    ) || tickets && id == 4001 && item["type"] == 9
        || matches!(item["type"].as_i64(), Some(11 | 29));
    let script = &item["script"];
    let presentation = id == 7999 && *script == json!({"effectId":2})
        || item["type"] == 11
            && match id {
                51 | 53 | 6999 => *script == json!({"effectId":1}),
                1000 => *script == json!({"effectId":1,"itemGetEffectId":4}),
                _ => false,
            };
    let empty = |v: &Value| {
        v.is_null()
            || v == 0
            || v == false
            || v.as_object().is_some_and(Map::is_empty)
            || v.as_array().is_some_and(Vec::is_empty)
            || v.as_str() == Some("")
    };
    Ok(ordinary
        && empty(&item["eventId"])
        && empty(&item["eventGroupId"])
        && (empty(script) || presentation)
        && empty(&item["isPresent"])
        && !(item["type"] == 29 && item["value"] == 800100))
}
pub(in crate::business) fn gifts(
    master: &Value,
    gifts: &[Value],
    tickets: bool,
) -> Result<(Vec<Value>, Value)> {
    let mut allowed = Vec::new();
    let mut filtered = Vec::new();
    for gift in gifts {
        ensure!(
            pack::group(master, "mstGift", n(gift, "id")?)?.contains(gift) && n(gift, "num")? > 0,
            "positive preserved replay gift"
        );
        let plain = ["args", "isAdd", "eventGroupId", "fromType"]
            .iter()
            .all(|k| match &gift[*k] {
                Value::Null => true,
                Value::Bool(v) => !*v,
                Value::Number(v) => v.as_i64() == Some(0),
                Value::Array(v) => v.is_empty(),
                Value::String(v) => v.is_empty(),
                Value::Object(v) => v.is_empty(),
            });
        let ok = plain
            && match n(gift, "type")? {
                1 => drop_allowed(master, "servant", n(gift, "objectId")?, false)?,
                2 => drop_allowed(master, "item", n(gift, "objectId")?, tickets)?,
                _ => false,
            };
        if ok {
            allowed.push(gift.clone());
        } else {
            filtered.push(gift.clone());
        }
    }
    Ok((
        allowed.clone(),
        json!({"version":VERSION,"allowed":allowed,"filtered":filtered,"unique_servants_equipment_growth_and_unlocks_filtered":true}),
    ))
}
