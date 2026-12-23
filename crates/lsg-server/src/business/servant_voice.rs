//! Source-bound MyRoom playback rights and signed native heard flags.
use super::*;
fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64().unwrap_or(0)
}
fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
fn and(v: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut unknown = false;
    for x in v {
        match x {
            Some(false) => return Some(false),
            None => unknown = true,
            _ => {}
        }
    }
    if unknown { None } else { Some(true) }
}
fn or(v: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut unknown = false;
    for x in v {
        match x {
            Some(true) => return Some(true),
            None => unknown = true,
            _ => {}
        }
    }
    if unknown { None } else { Some(false) }
}
pub(super) fn obtained(tables: &Value, scope: i64, sid: i64) -> bool {
    list(tables, "userSvtCollection")
        .any(|r| n(r, "userId") == scope && n(r, "svtId") == sid && n(r, "status") == 2)
}
struct Rights<'a> {
    raw: &'a Value,
    tables: &'a Value,
    scope: i64,
}
impl Rights<'_> {
    fn scalar(&self, kind: i64, target: i64, value: i64, trail: &[i64]) -> Result<Option<bool>> {
        let collection = list(self.tables, "userSvtCollection").find(|r| n(r, "svtId") == target);
        Ok(match kind {
            0 => Some(true),
            92 => Some(false),
            1 | 36 | 46 | 47 => {
                if !list(self.raw, "mstQuest").any(|r| n(r, "id") == target) {
                    return Ok(None);
                }
                let row = list(self.tables, "userQuest").find(|r| n(r, "questId") == target);
                if let Some(r) = row {
                    ensure!(n(r, "userId") == self.scope, "voice quest owner");
                    if n(r, "expireAt") != 0 {
                        return Ok(None);
                    }
                }
                let passed = row.is_some_and(|r| {
                    if kind == 1 || kind == 36 {
                        n(r, "clearNum") > 0
                            && n(r, "status") & 2 == 0
                            && !(value >= 1 && value == target)
                    } else {
                        n(r, "questPhase") >= value
                    }
                });
                Some(if kind == 36 || kind == 47 {
                    !passed
                } else {
                    passed
                })
            }
            7 | 8 | 9 | 98 | 99 | 103 | 105 => {
                let Some(r) = collection else {
                    return Ok(Some(false));
                };
                ensure!(n(r, "userId") == self.scope, "voice collection owner");
                if kind == 8 {
                    Some(n(r, "status") == 2)
                } else {
                    r[if [9, 98, 99].contains(&kind) {
                        "friendshipRank"
                    } else {
                        "maxLimitCount"
                    }]
                    .as_i64()
                    .map(|actual| match kind {
                        103 => actual == value,
                        99 | 105 => actual <= value,
                        _ => actual >= value,
                    })
                }
            }
            10 => Some(
                list(self.raw, "mstSvtGroup")
                    .filter(|r| n(r, "id") == target)
                    .any(|g| {
                        g["svtId"]
                            .as_i64()
                            .is_some_and(|id| obtained(self.tables, self.scope, id))
                    }),
            ),
            40 | 41 => {
                if !list(self.raw, "mstSvt").any(|r| n(r, "id") == target) {
                    return Ok(None);
                }
                let held = ["userSvt", "userSvtStorage"].into_iter().any(|k| {
                    list(self.tables, k)
                        .filter(|r| n(r, "userId") == self.scope && n(r, "status") & 4 == 0)
                        .any(|r| {
                            list(self.raw, "mstSvt")
                                .any(|m| m["id"] == r["svtId"] && n(m, "baseSvtId") == target)
                        })
                });
                let boxed = list(self.tables, "userPresentBox").any(|r| {
                    n(r, "receiveUserId") == self.scope
                        && n(r, "giftType") == 1
                        && n(r, "objectId") == target
                });
                Some(if kind == 41 {
                    !(held || boxed)
                } else {
                    held || boxed
                })
            }
            54 => Some(
                collection
                    .is_some_and(|r| list(r, "costumeIds").any(|v| v.as_i64() == Some(value))),
            ),
            56 => {
                let Some(e) = list(self.raw, "mstEvent").find(|r| n(r, "id") == value) else {
                    return Ok(None);
                };
                Some(
                    collection.is_some_and(|r| {
                        n(r, "status") != 0 && n(r, "createdAt") < n(e, "endedAt")
                    }),
                )
            }
            113 => {
                if trail.contains(&target) || trail.len() >= 16 {
                    return Ok(None);
                }
                let rows: Vec<_> = list(self.raw, "mstCommonRelease")
                    .filter(|r| n(r, "id") == target)
                    .collect();
                if rows.is_empty() {
                    return Ok(None);
                }
                let mut next = trail.to_vec();
                next.push(target);
                let mut groups: BTreeMap<i64, Vec<Option<bool>>> = BTreeMap::new();
                for r in rows {
                    groups
                        .entry(n(r, "condGroup"))
                        .or_default()
                        .push(self.scalar(
                            n(r, "condType"),
                            n(r, "condId"),
                            n(r, "condNum"),
                            &next,
                        )?);
                }
                or(groups.into_values().map(and))
            }
            _ => None,
        })
    }
    fn play(&self, sid: i64, label: &str, prefix: i64) -> Result<bool> {
        let rows: Vec<_> = list(self.raw, "mstVoicePlayCond")
            .filter(|r| n(r, "svtId") == sid && r["voiceId"].as_str() == Some(label))
            .collect();
        let mut current = prefix;
        let mut selected = vec![];
        let mut ended = false;
        for index in 1..=256 {
            let at: Vec<_> = rows
                .iter()
                .filter(|r| n(r, "idx") == index)
                .copied()
                .collect();
            if at.is_empty() || n(at[0], "voicePrefix") == -1 {
                current = -1;
            }
            let matches: Vec<_> = at
                .into_iter()
                .filter(|r| n(r, "voicePrefix") == current)
                .collect();
            ensure!(matches.len() <= 1, "unique voice play key");
            if matches.is_empty() {
                ended = true;
                break;
            }
            selected.push(matches[0]);
        }
        ensure!(ended, "voice play condition bound");
        if selected.is_empty() {
            return Ok(true);
        }
        let mut segments = vec![];
        let mut segment = vec![];
        let mut last = None;
        for r in selected {
            let group = n(r, "condGroup");
            if !segment.is_empty() && last != Some(group) {
                segments.push(and(std::mem::take(&mut segment)));
            }
            last = Some(group);
            let values = r["condValues"]
                .as_array()
                .context("voice condition values")?;
            ensure!(
                values.iter().all(|v| v.as_i64().is_some()),
                "voice integer condition values"
            );
            segment.push(self.scalar(
                n(r, "condType"),
                n(r, "targetId"),
                values.first().and_then(Value::as_i64).unwrap_or(0),
                &[],
            )?);
        }
        if !segment.is_empty() {
            segments.push(and(segment));
        }
        Ok(or(segments) == Some(true))
    }
    fn script(
        &self,
        source: &Value,
        script: &Value,
        subject: Option<&Value>,
        extension: Option<Option<i64>>,
        at: i64,
    ) -> Result<bool> {
        let conditions = script["conds"]
            .as_array()
            .context("voice script conditions")?;
        if conditions.is_empty() {
            return Ok(true);
        }
        let sid = n(source, "id");
        let c = list(self.tables, "userSvtCollection")
            .find(|r| n(r, "svtId") == sid)
            .context("voice collection")?;
        let rank = c["friendshipRank"].as_i64();
        let normalized = list(source, "scriptJson")
            .flat_map(|s| list(s, "conds"))
            .filter(|c| n(c, "condType") == 3)
            .filter_map(|c| c["value"].as_i64())
            .filter(|v| rank.is_some_and(|r| *v <= r))
            .max()
            .unwrap_or(-1);
        for c in conditions {
            let (Some(kind), Some(value)) = (c["condType"].as_i64(), c["value"].as_i64()) else {
                return Ok(false);
            };
            if n(c, "eventId") != 0 {
                return Ok(false);
            }
            let yes = match kind {
                1 if extension.is_some() => birthday(&self.tables["userGame"][0], at),
                23 if extension.flatten().is_some() => {
                    let image = extension.flatten().unwrap();
                    value == 0 || value > 0 && value == if image < 11 { image + 1 } else { image }
                }
                4 => self.permanent().any(|r| n(r, "svtId") == value),
                5 => self.permanent().any(|r| {
                    n(r, "svtId") != sid
                        && list(self.raw, "mstSvtGroup")
                            .any(|g| n(g, "id") == value && g["svtId"] == r["svtId"])
                }),
                6 | 7 => {
                    let rows: Vec<_> = list(self.tables, "userQuest")
                        .filter(|r| n(r, "questId") == value)
                        .collect();
                    ensure!(
                        rows.len() <= 1 && rows.iter().all(|r| n(r, "userId") == self.scope),
                        "unique owned voice quest"
                    );
                    let cleared = rows.first().is_some_and(|r| {
                        n(r, "clearNum") > 0 && n(r, "status") & 2 == 0 && n(r, "expireAt") == 0
                    });
                    if kind == 6 { cleared } else { !cleared }
                }
                _ => {
                    let Some(s) = subject else { return Ok(false) };
                    match kind {
                        3 => rank.is_some() && value == normalized,
                        9 => value == n(s, "limitCount"),
                        17 => value <= n(s, "limitCount"),
                        20 => rank.is_some_and(|r| value <= r),
                        22 => rank.is_some_and(|r| value >= r),
                        42 => value <= n(s, "exceedCount"),
                        _ => false,
                    }
                }
            };
            if !yes {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn permanent(&self) -> impl Iterator<Item = &Value> {
        ["userSvt", "userSvtStorage"]
            .into_iter()
            .flat_map(|k| list(self.tables, k))
            .filter(|r| n(r, "userId") == self.scope && n(r, "status") & 6 == 0)
    }
    fn path(
        &self,
        identity: (i64, i64, i64),
        subject: Option<&Value>,
        extension: Option<Option<i64>>,
        birthday_only: bool,
        at: i64,
    ) -> Result<bool> {
        let (sid, value, prefix) = identity;
        for source in list(self.raw, "mstSvtVoice")
            .filter(|r| n(r, "id") == sid && n(r, "voicePrefix") == prefix && n(r, "type") == 1)
        {
            for script in list(source, "scriptJson") {
                if script.get("sync").is_some_and(truthy)
                    || script.get("condAddItem").is_some_and(truthy)
                {
                    continue;
                }
                if birthday_only && !list(script, "conds").any(|c| n(c, "condType") == 1) {
                    continue;
                }
                if !self.script(source, script, subject, extension, at)? {
                    continue;
                }
                for info in list(script, "infos") {
                    for voice in list(self.raw, "mstVoice").filter(|v| {
                        n(v, "voicePlayedValue") == value
                            && (n(v, "condType") == 17 || [1, 2].contains(&n(v, "svtVoiceType")))
                    }) {
                        let Some(label) = voice["id"].as_str() else {
                            continue;
                        };
                        if info["id"]
                            .as_str()
                            .is_some_and(|id| id.ends_with(&format!("_{label}")))
                            && self.play(sid, label, prefix)?
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        Ok(false)
    }
    fn playable(&self, sid: i64, value: i64, at: i64) -> Result<bool> {
        let subjects: Vec<_> = self.permanent().filter(|r| n(r, "svtId") == sid).collect();
        if subjects.is_empty() {
            if self.path((sid, value, 0), None, None, false, at)? {
                return Ok(true);
            }
        } else {
            for s in &subjects {
                if self.path((sid, value, 0), Some(s), None, false, at)? {
                    return Ok(true);
                }
            }
        }
        let base: Vec<_> = list(self.raw, "mstSvtLimitAdd")
            .filter(|r| n(r, "svtId") == sid && n(r, "limitCount") == 0)
            .collect();
        if base.len() <= 1
            && base
                .first()
                .is_none_or(|r| n(r, "svtVoiceId") == sid && n(r, "voicePrefix") == 0)
        {
            for s in &subjects {
                if self.path((sid, value, 0), Some(s), Some(None), true, at)? {
                    return Ok(true);
                }
            }
        }
        let definitions: Vec<_> = list(self.raw, "mstSvt")
            .filter(|r| n(r, "id") == sid)
            .collect();
        if definitions.len() != 1
            || sid == 800100
            || n(definitions[0], "type") != 1
            || list(self.raw, "mstSvtLimitImage").any(|r| n(r, "svtId") == sid)
        {
            return Ok(false);
        }
        let Some(max) = definitions[0]["limitMax"]
            .as_i64()
            .filter(|v| (0..=4).contains(v))
        else {
            return Ok(false);
        };
        for s in subjects {
            let Some(actual) = s["limitCount"].as_i64().filter(|v| (0..=max).contains(v)) else {
                continue;
            };
            if n(s, "transformVal") != 0 {
                continue;
            }
            let images: BTreeSet<_> = (0..=actual)
                .map(|k| [0, 1, 1, 2, 2][k.min(max) as usize])
                .collect();
            for image in images {
                let count = [0, 1, 3, 4][image as usize];
                let mapping: Vec<_> = list(self.raw, "mstSvtLimitAdd")
                    .filter(|r| n(r, "svtId") == sid && n(r, "limitCount") == count)
                    .collect();
                if mapping.len() != 1 || n(mapping[0], "svtVoiceId") != sid {
                    continue;
                }
                let Some(prefix) = mapping[0]["voicePrefix"].as_i64().filter(|v| *v >= 0) else {
                    continue;
                };
                if self.path((sid, value, prefix), Some(s), Some(Some(image)), false, at)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_i64() != Some(0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}
fn civil(timestamp: i64) -> Option<(i64, i64, i64)> {
    let z = timestamp
        .checked_add(9 * 3600)?
        .div_euclid(86400)
        .checked_add(719468)?;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    y += i64::from(m <= 2);
    (1..=9999).contains(&y).then_some((y, m, d))
}
fn birthday(game: &Value, at: i64) -> bool {
    let Some(b) = game["birthDay"].as_i64().filter(|v| *v > 0) else {
        return false;
    };
    let (Some((year, m, d)), Some((_, bm, bd))) = (civil(at), civil(b)) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let day = if bm == 2 && bd == 29 && !leap { 28 } else { bd };
    m == bm && d == day
}
/// Mutations are published only after every requested source and storage is validated.
pub fn apply(raw: &Value, tables: &mut Value, fields: &Fields, at: i64) -> Result<Value> {
    ensure!(
        at > 0 && rows(tables, "userGame")?.len() == 1 && rows(tables, "battle")?.is_empty(),
        "idle owned voice subject"
    );
    let values = array_field(fields, "voicePlayedList")?;
    ensure!(values.len() <= 256, "bounded voice flags");
    let scope = n(&tables["userGame"][0], "userId");
    for name in ["userSvtCollection", "userSvtVoicePlayed"] {
        let data = rows(tables, name)?;
        let ids: BTreeSet<_> = data.iter().map(|r| n(r, "svtId")).collect();
        ensure!(
            ids.len() == data.len() && data.iter().all(|r| n(r, "userId") == scope),
            "unique owned voice rows"
        );
    }
    let rights = Rights { raw, tables, scope };
    let mut pairs = BTreeSet::new();
    for pair in values {
        let p = pair.as_array().context("voice flag pair")?;
        ensure!(p.len() == 2, "voice flag pair length");
        let sid = p[0].as_i64().context("voice servant")?;
        let value = p[1].as_i64().context("voice flag")?;
        ensure!(
            sid > 0 && value > 0 && value < 1_i64 << 31,
            "positive voice flag"
        );
        ensure!(obtained(tables, scope, sid), "voice subject obtained");
        ensure!(
            rights.playable(sid, value, at)?,
            "no proven playable source"
        );
        pairs.insert((sid, value));
    }
    let mut collections = tables["userSvtCollection"].clone();
    let mut high = tables["userSvtVoicePlayed"].clone();
    for (sid, value) in pairs {
        if value < 128 {
            let row = collections
                .as_array_mut()
                .context("collections")?
                .iter_mut()
                .find(|r| n(r, "svtId") == sid)
                .context("voice collection")?;
            let key = if value < 64 {
                "voicePlayed"
            } else {
                "voicePlayed2"
            };
            let old = row[key].as_i64().context("signed voice bits")?;
            let new = ((old as u64) | (1_u64 << (value & 63))) as i64;
            if old != new {
                row[key] = json!(new);
                row["updatedAt"] = json!(at);
            }
        } else {
            let rows = high.as_array_mut().context("high voice flags")?;
            let pos = rows
                .iter()
                .position(|r| n(r, "svtId") == sid)
                .unwrap_or_else(|| {
                    rows.push(json!({"userId":scope,"svtId":sid,"voicePlayed":[]}));
                    rows.len() - 1
                });
            let played = rows[pos]["voicePlayed"]
                .as_array_mut()
                .context("voice array")?;
            let prior = played
                .iter()
                .map(|v| v.as_i64().context("positive heard flag"))
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                prior.iter().all(|v| *v > 0 && *v < 1_i64 << 31)
                    && prior.iter().collect::<BTreeSet<_>>().len() == prior.len(),
                "unique heard flags"
            );
            if !prior.contains(&value) {
                let mut next = prior;
                next.push(value);
                next.sort_unstable();
                *played = next.into_iter().map(|v| json!(v)).collect();
            }
        }
    }
    tables["userSvtCollection"] = collections;
    tables["userSvtVoicePlayed"] = high;
    Ok(json!({}))
}
/// Stream golden proposals without retaining a decoded full master.
pub fn verify(
    master_path: &std::path::Path,
    vectors: &std::path::Path,
    output: &std::path::Path,
) -> Result<Value> {
    use std::io::BufRead;
    let master: Value =
        serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(master_path)?))?;
    let mut baselines = BTreeMap::new();
    let mut count = 0;
    let mut positive = 0;
    for line in std::io::BufReader::new(std::fs::File::open(vectors)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let slot = case["slot"].as_i64().context("voice vector slot")?;
        if case["kind"] == "baseline" {
            baselines.insert(slot, case["tables"].clone());
            continue;
        }
        let before = baselines.get(&slot).context("voice baseline")?;
        let mut actual = before.clone();
        let result = apply(
            case.get("master").unwrap_or(&master),
            &mut actual,
            case["fields"].as_object().context("voice fields")?,
            case["at"].as_i64().context("voice clock")?,
        );
        ensure!(
            result.is_ok() == (case["ok"] == true),
            "voice acceptance differs slot={slot} index={} result={result:?}",
            case["index"]
        );
        for key in ["userSvtCollection", "userSvtVoicePlayed"] {
            ensure!(
                actual[key] == case["expected"][key],
                "voice table differs slot={slot} index={} table={key}",
                case["index"]
            );
        }
        if result.is_err() {
            ensure!(actual == *before, "voice rejection changed state");
        } else {
            positive += 1;
        }
        count += 1;
    }
    ensure!(count > 0 && positive > 0, "nonempty voice golden coverage");
    let result = json!({"passed":true,"cases":count,"accepted":positive,"rejected":count-positive});
    std::fs::write(output, serde_json::to_vec_pretty(&result)?)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn calendar_is_jst_and_clamps_leap_day() {
        assert_eq!(civil(0), Some((1970, 1, 1)));
        assert!(birthday(&json!({"birthDay":951782400}), 1709132400));
    }
    #[test]
    fn unknown_gate_cannot_be_negated() {
        assert_eq!(and([Some(true), None]), None);
        assert_eq!(or([Some(false), None]), None);
        assert_eq!(and([None, Some(false)]), Some(false));
    }
    #[test]
    fn collection_voice_ownership_requires_the_correct_account() -> Result<()> {
        let raw = json!({"mstSvtGroup":[{"id":8,"svtId":10}]});
        let mut tables = json!({"userGame":[{"userId":1}],"userSvtCollection":[{"userId":1,"svtId":10,"status":0,"maxLv":2,"maxLimitCount":1,"friendshipRank":3}]});
        for expected in [false, true] {
            if expected {
                collection::repair(&mut tables)?;
            }
            let rights = Rights {
                raw: &raw,
                tables: &tables,
                scope: 1,
            };
            assert_eq!(rights.scalar(8, 10, 1, &[])?, Some(expected));
            assert_eq!(rights.scalar(10, 8, 1, &[])?, Some(expected));
            assert_eq!(rights.scalar(7, 10, 2, &[])?, Some(false));
            assert_eq!(rights.scalar(9, 10, 3, &[])?, Some(true));
            assert!(!obtained(&tables, 2, 10));
        }
        Ok(())
    }
    #[test]
    fn invalid_batch_does_not_publish_partial_bits() {
        let raw = json!({});
        let mut tables = json!({"userGame":[{"userId":1}],"battle":[],"userSvtCollection":[{"userId":1,"svtId":10,"status":2,"voicePlayed":0,"voicePlayed2":0}],"userSvtVoicePlayed":[]});
        let before = tables.clone();
        let fields = json!({"voicePlayedList":[[10,1],[10,0]]});
        assert!(apply(&raw, &mut tables, fields.as_object().unwrap(), 1).is_err());
        assert_eq!(tables, before);
    }
}
