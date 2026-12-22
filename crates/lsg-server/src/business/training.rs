//! Native EXP/Fou settlement with ordered refunds and server-owned success RNG.
use super::*;
use economy_rules::Economy;
pub const ROUTES: &[&str] = &["/card/combine", "/svtEquip/combine"];
pub(super) fn n(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("training integer {key}"))
}
pub(super) fn list<'a>(value: &'a Value, table: &str) -> impl Iterator<Item = &'a Value> {
    value[table].as_array().into_iter().flatten()
}
fn constant(master: &Value, name: &str) -> Result<i64> {
    list(master, "mstConstant")
        .find(|r| r["name"] == name)
        .and_then(|r| r["value"].as_i64())
        .context("training constant")
}
pub(super) fn def<'a>(master: &'a Value, id: &Value) -> Result<&'a Value> {
    list(master, "mstSvt")
        .find(|r| r["id"] == *id)
        .context("training servant master")
}
pub(super) fn limit<'a>(master: &'a Value, target: &Value) -> Result<&'a Value> {
    list(master, "mstSvtLimit")
        .find(|r| r["svtId"] == target["svtId"] && r["limitCount"] == target["limitCount"])
        .context("training limit")
}
pub(super) fn exp_row(master: &Value, kind: i64, lv: i64) -> Result<&Value> {
    list(master, "mstSvtExp")
        .find(|r| r["type"] == kind && r["lv"] == lv)
        .context("training EXP curve")
}
pub(super) fn level(master: &Value, kind: i64, exp: i64, cap: i64) -> Result<i64> {
    ensure!(exp >= 0 && cap > 0, "invalid EXP or cap");
    let mut current = 1;
    while current < cap && exp >= n(exp_row(master, kind, current)?, "exp")? {
        current += 1;
    }
    Ok(current)
}
pub(super) fn stats(
    master: &Value,
    definition: &Value,
    base: &Value,
    target: &Value,
) -> Result<(i64, i64)> {
    let curve = n(
        exp_row(master, n(definition, "expType")?, n(target, "lv")?)?,
        "curve",
    )?;
    let compute = |stat: &str, adjust: &str, scale: &str| -> Result<i64> {
        let low = n(base, &format!("{stat}Base"))?;
        let high = n(base, &format!("{stat}Max"))?;
        ensure!(
            low >= 0
                && high >= low
                && curve >= 0
                && (high - low) * curve <= i32::MAX as i64
                && n(target, adjust)? >= 0,
            "native stat operands or intermediate overflow"
        );
        let value =
            low + (high - low) * curve / 1000 + n(target, adjust)? * constant(master, scale)?;
        ensure!(
            (0..=i32::MAX as i64).contains(&value),
            "native stat result overflow"
        );
        Ok(value)
    };
    Ok((
        compute("hp", "adjustHp", "STATUS_UP_ADJUST_HP")?,
        compute("atk", "adjustAtk", "STATUS_UP_ADJUST_ATK")?,
    ))
}
pub fn project_growth(tables: &mut Value, target: &Value, at: i64) -> Result<()> {
    const GROWTH: &[&str] = &[
        "lv",
        "exp",
        "hp",
        "atk",
        "adjustHp",
        "adjustAtk",
        "limitCount",
        "exceedCount",
        "skillLv1",
        "skillLv2",
        "skillLv3",
    ];
    for table in ["userSvtLeader", "userSvtGrand", "userRecommendSupport"] {
        for parent in rows_mut(tables, table)? {
            let row = if table == "userRecommendSupport" {
                &mut parent["userSvtLeaderInfo"]
            } else {
                parent
            };
            if row["userSvtId"] != target["id"] {
                continue;
            }
            ensure!(
                row["userId"] == target["userId"] && row["svtId"] == target["svtId"],
                "growth cache ownership"
            );
            let mut changed = false;
            for field in GROWTH {
                ensure!(target[*field].as_i64().is_some(), "growth target field");
                if row[*field] != target[*field] {
                    row[*field] = target[*field].clone();
                    changed = true;
                }
            }
            if changed {
                row["updatedAt"] = json!(at);
            }
        }
    }
    Ok(())
}
pub fn combine(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    mode: Economy,
    at: i64,
    roll: u64,
) -> Result<Value> {
    inventory::unique_inventory(tables)?;
    ensure!(!list(tables, "battle").any(|_| true), "active battle");
    let id = number(fields, "baseUserSvtId")?;
    let ids = array_field(fields, "materialUserSvtIds")?
        .iter()
        .map(|v| v.as_i64().filter(|v| *v > 0).context("material instance"))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !ids.is_empty()
            && ids.len() <= 20
            && ids.iter().copied().collect::<BTreeSet<_>>().len() == ids.len()
            && !ids.contains(&id),
        "unique training batch of 1 to 20 required"
    );
    let before = list(tables, "userSvt")
        .find(|r| r["id"] == id)
        .context("training target")?
        .clone();
    let definition = def(master, &before["svtId"])?;
    let heroine = before["svtId"] == 800100 && definition["type"] == 2;
    let retained_heroine = heroine && json!({"lv":120,"exp":426541500,"limitCount":4,"exceedCount":17,"dispLimitCount":17,"transformVal":0,"status":-127,"status2":768})
        .as_object().context("retained heroine contract")?.iter().all(|(k,v)| before[k] == *v);
    let numbered_heroine = heroine
        && before["transformVal"] == 0
        && before["status2"] == 0
        && before["exceedCount"] == 0
        && matches!(n(&before, "status")?, 0 | 1)
        && (0..=4).contains(&n(&before, "limitCount")?)
        && (0..=n(&before, "limitCount")?).contains(&n(&before, "dispLimitCount")?);
    ensure!(
        (definition["type"] == 1 || numbered_heroine || retained_heroine)
            && before["userId"] == tables["userGame"][0]["userId"]
            && (matches!(n(&before, "status")?, 0 | 1 | 16 | 17) || retained_heroine),
        "eligible owned training target"
    );
    let base = limit(master, &before)?;
    let mut cap = n(base, "lvMax")?;
    let exceeds = n(&before, "exceedCount")?;
    if exceeds > 0 {
        let grail = list(master, "mstSvtExceed")
            .find(|r| r["rarity"] == base["rarity"] && r["exceedCount"] == exceeds)
            .context("grail training cap")?;
        cap += n(grail, "addLvMax")?;
    }
    ensure!(
        cap <= 120
            && n(&before, "lv")?
                == level(master, n(definition, "expType")?, n(&before, "exp")?, cap)?,
        "training level/EXP mismatch"
    );
    let maximum = n(exp_row(master, n(definition, "expType")?, cap - 1)?, "exp")?;
    let cost = list(master, "mstCombineQp")
        .find(|r| r["rarity"] == base["rarity"] && r["lv"] == before["lv"])
        .context("training QP recipe")?;
    let unit = n(cost, "qp")?;
    ensure!(unit >= 0, "negative training QP");
    let target_class = list(master, "mstClass")
        .find(|r| r["id"] == definition["classId"])
        .context("target class")?;
    let mixed = ids.iter().any(|id| {
        list(tables, "userSvt")
            .find(|r| r["id"] == *id)
            .and_then(|r| def(master, &r["svtId"]).ok())
            .is_some_and(|r| r["type"] == 7)
    });
    ensure!(
        !retained_heroine || mixed,
        "retained heroine supports status training only"
    );
    ensure!(
        mixed || n(&before, "lv")? < cap,
        "training target already capped"
    );
    let mut target = before.clone();
    let mut materials = Vec::new();
    let mut total_exp = 0_i64;
    for material_id in &ids {
        let card = list(tables, "userSvt")
            .find(|r| r["id"] == *material_id)
            .context("training material missing")?;
        let source = def(master, &card["svtId"])?;
        let kind = n(source, "type")?;
        ensure!(
            matches!(kind, 1 | 3 | 7) && card["status"] == 0 && card["userId"] == before["userId"],
            "foreign, locked or unsupported material"
        );
        inventory::unassigned(tables, *material_id)?;
        // Engravings belong to the definition and survive consuming one copy.
        ensure!(
            card.get("status2").is_none_or(|v| *v == 0),
            "protected training material"
        );
        if kind == 1 {
            ensure!(
                card["status2"] == 0
                    && tables["userGame"][0]["favoriteUserSvtId"] != *material_id
                    && tables["userGame"][0]["pushUserSvtId"] != *material_id,
                "protected ordinary servant material"
            );
            ensure!(
                !list(master, "mstEventSvt")
                    .any(|r| r["svtId"] == card["svtId"]
                        && r["script"]["isProtectedDuringEvent"] == 1),
                "event protected material"
            );
        }
        let material = list(master, "mstCombineMaterial")
            .find(|r| r["id"] == source["combineMaterialId"] && r["lv"] == card["lv"])
            .context("material EXP recipe")?;
        let source_class = list(master, "mstClass")
            .find(|r| r["id"] == source["classId"])
            .context("material class")?;
        let bonus = source_class["groupType"] == 3
            || source_class["groupType"] == target_class["groupType"]
                && source["classId"] == definition["classId"];
        let rate = if bonus {
            constant(master, "SAME_CLASS_MULI_EXP")?
        } else {
            1000
        };
        let mut exp = (n(material, "value")?
            .checked_mul(rate)
            .context("material EXP overflow")?
            + 999)
            / 1000;
        if n(&before, "lv")? == cap {
            exp = 0;
        }
        if kind == 7 {
            ensure!(
                card["lv"] == 1
                    && card["limitCount"] == 0
                    && (source["classId"] == definition["classId"]
                        || source_class["groupType"] == 3),
                "Fou progression or class differs"
            );
            let material_limit = limit(master, card)?;
            let rarity = list(master, "mstSvtRarity")
                .find(|r| r["rarity"] == base["rarity"])
                .context("Fou rarity caps")?;
            let parameters: Value = serde_json::from_str(
                material_limit["strParam"]
                    .as_str()
                    .context("Fou parameters")?,
            )?;
            ensure!(
                parameters
                    .as_object()
                    .is_some_and(|o| o.keys().all(|k| matches!(
                        k.as_str(),
                        "combineLimitHpAdjust" | "combineLimitAtkAdjust"
                    ))),
                "unknown Fou parameters"
            );
            let mut useful = false;
            for (stat, title, adjust) in [("hp", "Hp", "adjustHp"), ("atk", "Atk", "adjustAtk")] {
                let gain = n(material_limit, &format!("{stat}Base"))?;
                let tiers = [
                    n(rarity, &format!("{stat}AdjustMax"))?,
                    n(rarity, &format!("{stat}AdjustSecondMax"))?,
                    n(rarity, &format!("{stat}AdjustThirdMax"))?,
                ];
                let rank = n(material_limit, "rarity")?;
                let explicit = parameters[format!("combineLimit{title}Adjust")]
                    .as_i64()
                    .unwrap_or(0);
                let cap = if explicit > 0 {
                    explicit
                } else {
                    tiers[usize::from(rank >= 4)]
                };
                if gain > 0 {
                    ensure!(
                        n(&before, adjust)? < cap && n(&target, adjust)? < cap,
                        "Fou cap reached"
                    );
                    if rank >= 4 {
                        ensure!(
                            n(&before, adjust)? >= if cap > tiers[1] { tiers[1] } else { tiers[0] },
                            "Fou prior tier not reached"
                        );
                    }
                    target[adjust] = json!((n(&target, adjust)? + gain).min(cap));
                    useful = true;
                }
            }
            ensure!(useful, "empty Fou gain");
        }
        total_exp = total_exp
            .checked_add(exp)
            .context("training EXP total overflow")?;
        materials.push((*material_id, exp, kind == 7));
    }
    let total_qp = unit
        .checked_mul(ids.len() as i64)
        .context("training QP overflow")?;
    ensure!(
        number(fields, "useQp")? == total_qp && number(fields, "getExp")? == total_exp,
        "client quote differs from server"
    );
    ensure!(
        n(&tables["userGame"][0], "qp")? >= total_qp,
        "training QP shortage"
    );
    let (old_hp, old_atk) = stats(master, definition, base, &before)?;
    ensure!(
        before["hp"] == old_hp && before["atk"] == old_atk,
        "special target stats require adapter"
    );
    let success = economy_rules::training_success(master, mode, roll)?;
    let mut remaining = maximum - n(&before, "exp")?;
    ensure!(remaining >= 0, "EXP exceeds cap");
    let mut consumed = BTreeSet::new();
    let mut returned = Vec::new();
    let mut gained = 0;
    for (id, exp, status) in materials {
        if !status && remaining == 0 {
            returned.push(id);
            continue;
        }
        let applied = remaining.min(exp.checked_mul(success).context("success EXP overflow")?);
        remaining -= applied;
        gained += applied;
        consumed.insert(id);
    }
    ensure!(!consumed.is_empty(), "training consumes no useful material");
    target["exp"] = json!(n(&before, "exp")? + gained);
    target["lv"] = json!(level(
        master,
        n(definition, "expType")?,
        n(&target, "exp")?,
        cap
    )?);
    let (hp, atk) = stats(master, definition, base, &target)?;
    target["hp"] = json!(hp);
    target["atk"] = json!(atk);
    let collection = rows_mut(tables, "userSvtCollection")?
        .iter_mut()
        .find(|r| r["svtId"] == target["svtId"])
        .context("training collection")?;
    ensure!(
        collection["userId"] == target["userId"],
        "foreign collection"
    );
    for (maximum, field) in [("maxLv", "lv"), ("maxHp", "hp"), ("maxAtk", "atk")] {
        collection[maximum] = json!(n(collection, maximum)?.max(n(&target, field)?));
    }
    collection["updatedAt"] = json!(at);
    let cards = rows_mut(tables, "userSvt")?;
    cards.retain(|r| !r["id"].as_i64().is_some_and(|id| consumed.contains(&id)));
    *cards
        .iter_mut()
        .find(|r| r["id"] == id)
        .context("training target disappeared")? = target.clone();
    tables["userGame"][0]["qp"] =
        json!(n(&tables["userGame"][0], "qp")? - unit * consumed.len() as i64);
    tables["userGame"][0]["updatedAt"] = json!(at);
    if let Some(levels) = tables
        .get_mut("userSvtAppendPassiveSkillLv")
        .and_then(Value::as_array_mut)
    {
        levels.retain(|r| {
            !r["userSvtId"]
                .as_i64()
                .is_some_and(|id| consumed.contains(&id))
        });
    }
    project_growth(tables, &target, at)?;
    Ok(
        json!({"successResult":success,"returnedQp":unit*returned.len() as i64,"returnedUserSvtIds":returned,"getJoinSvts":[]}),
    )
}
