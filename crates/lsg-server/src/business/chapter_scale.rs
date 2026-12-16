//! Source-authorized battle-only ChapterScale growth correction.
use super::*;
fn n(v: &Value, k: &str) -> Result<i64> {
    v[k].as_i64()
        .with_context(|| format!("ChapterScale integer {k}"))
}
fn hash(v: &Value) -> Result<String> {
    Ok(digest(&lsg_crypto_codec::json_encode(v)?))
}
fn one<'a>(master: &'a Value, table: &str, filter: impl Fn(&Value) -> bool) -> Result<&'a Value> {
    let values: Vec<_> = rows(master, table)?.iter().filter(|r| filter(r)).collect();
    ensure!(values.len() == 1, "unique ChapterScale {table} source");
    Ok(values[0])
}
fn actor(master: &Value, original: &Value) -> Result<(Value, Value)> {
    let sid = n(original, "svtId")?;
    let level = n(original, "lv")?;
    let stage = n(original, "limitCount")?;
    ensure!(
        sid > 0 && level > 0 && stage >= 0,
        "ChapterScale growth coordinates"
    );
    let corrected = std::cmp::max(1, (level + 1) / 2);
    let svt = one(master, "mstSvt", |r| r["id"] == sid)?;
    ensure!(
        matches!(svt["type"].as_i64(), Some(1 | 2)),
        "ChapterScale servant basis"
    );
    let limit = one(master, "mstSvtLimit", |r| {
        r["svtId"] == sid && r["limitCount"] == stage
    })?;
    let forms: Vec<_> = rows(master, "mstSvtLimitAdd")?
        .iter()
        .filter(|r| r["svtId"] == sid && r["limitCount"] == original["dispLimitCount"])
        .collect();
    ensure!(forms.len() <= 1, "unique ChapterScale form");
    let form = forms
        .first()
        .map(|r| (*r).clone())
        .unwrap_or_else(|| json!({}));
    let mut basis = Map::new();
    for k in ["hpBase", "hpMax", "atkBase", "atkMax"] {
        basis.insert(k.into(), limit[k].clone());
    }
    let mut exp = svt["expType"].clone();
    let script = &form["script"];
    let overwrites = [
        "overwriteHpBase",
        "overwriteHpMax",
        "overwriteAtkBase",
        "overwriteAtkMax",
        "overwriteExpType",
    ];
    if overwrites.iter().any(|k| script.get(k).is_some()) {
        ensure!(
            overwrites.iter().all(|k| script.get(k).is_some()),
            "complete ChapterScale form growth overrides"
        );
        for (k, source) in ["hpBase", "hpMax", "atkBase", "atkMax"]
            .iter()
            .zip(overwrites)
        {
            basis.insert((*k).into(), script[source].clone());
        }
        exp = script["overwriteExpType"].clone();
    }
    let old = one(master, "mstSvtExp", |r| {
        r["type"] == exp && r["lv"] == level
    })?;
    let new = one(master, "mstSvtExp", |r| {
        r["type"] == exp && r["lv"] == corrected
    })?;
    let mut result = original.clone();
    let mut old_base = Map::new();
    let mut new_base = Map::new();
    let mut retained = Map::new();
    for stat in ["hp", "atk"] {
        let base = basis[&format!("{stat}Base")]
            .as_i64()
            .context("ChapterScale base")?;
        let max = basis[&format!("{stat}Max")]
            .as_i64()
            .context("ChapterScale maximum")?;
        ensure!(base >= 0 && max >= base, "ChapterScale growth bounds");
        let value = |curve: &Value| -> Result<i64> {
            let factor = n(curve, "curve")?;
            let scaled = (max - base)
                .checked_mul(factor)
                .context("ChapterScale growth overflow")?;
            ensure!(
                factor >= 0 && scaled <= i32::MAX as i64,
                "ChapterScale native intermediate"
            );
            Ok(base + scaled / 1000)
        };
        let before = value(old)?;
        let after = value(new)?;
        let flat = n(original, stat)? - before;
        let target = after + flat;
        ensure!(
            flat >= 0 && target >= i64::from(stat == "hp") && target <= i32::MAX as i64,
            "verified ChapterScale flat points"
        );
        result[stat] = json!(target);
        old_base.insert(stat.into(), json!(before));
        new_base.insert(stat.into(), json!(after));
        retained.insert(stat.into(), json!(flat));
    }
    result["lv"] = json!(corrected);
    let proof = json!({"actor_id":original["id"],"svt_id":sid,"original_level":level,"corrected_level":corrected,"original_actor":original,"original_actor_sha256":hash(original)?,"old_base":old_base,"new_base":new_base,"retained_flat_points":retained,"original_stats":{"hp":original["hp"],"atk":original["atk"]},"corrected_stats":{"hp":result["hp"],"atk":result["atk"]},"growth_source_sha256":hash(&json!({"svt":svt,"limit":limit,"form":form,"old_curve":old,"new_curve":new}))?});
    Ok((result, proof))
}
pub(super) fn prepare(master: &Value, battle: &mut Value) -> Result<()> {
    let key = (n(battle, "questId")?, n(battle, "questPhase")?);
    let selected = match key.0 {
        2000401 => key.1 == 1,
        2000402 => (5..=7).contains(&key.1),
        2000403 => (2..=4).contains(&key.1),
        2000404 => (5..=6).contains(&key.1),
        2000405 => (4..=6).contains(&key.1),
        2000407 => key.1 == 1,
        2000408 => (1..=3).contains(&key.1),
        _ => false,
    };
    if !selected {
        return Ok(());
    }
    ensure!(
        battle["battleInfo"]
            .get(crate::byo::label("chapter_scaleCapability"))
            .is_none(),
        "ChapterScale correction already applied"
    );
    let ids = rows(&battle["battleInfo"]["myDeck"], "svts")?
        .iter()
        .map(|s| n(s, "userSvtId"))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !ids.is_empty()
            && ids.iter().all(|id| *id > 0)
            && ids.iter().collect::<BTreeSet<_>>().len() == ids.len(),
        "unique active ChapterScale actors"
    );
    let mut proofs = Vec::new();
    for id in ids {
        let actors = rows_mut(&mut battle["battleInfo"], "userSvt")?;
        let matches: Vec<_> = actors
            .iter()
            .enumerate()
            .filter(|(_, a)| a["id"] == id)
            .map(|(i, _)| i)
            .collect();
        ensure!(matches.len() == 1, "ChapterScale actor identity");
        let (corrected, proof) = actor(master, &actors[matches[0]])?;
        actors[matches[0]] = corrected;
        proofs.push(proof);
    }
    let mut extra = BTreeMap::new();
    for a in rows(&battle["battleInfo"], "transformUserSvt")? {
        extra.insert(n(a, "id")?, actor(master, a)?.0);
    }
    for name in ["userSvt", "transformUserSvt"] {
        for a in rows_mut(&mut battle["battleInfo"], name)? {
            if let Some(corrected) = extra.get(&n(a, "id")?) {
                *a = corrected.clone();
            }
        }
    }
    battle["battleInfo"][crate::byo::label("chapter_scaleCapability")] = json!({"version":crate::byo::label("c-chapter_scale-user-confirmed-capability-v1"),"authorization_sha256":"eb3fcc15845c4cc95f460d530950e65848d1d37e675bc7b3ee58f56ab775f37e","module_sha256":"afef545628be55477e297922a31fd447762190f6e97b06f901f7a2e54bfe92f6","actors":proofs,"account_rows_modified":false,"applied_to_battle_actor_stats":true,"native_double_application_allowed":false});
    Ok(())
}
