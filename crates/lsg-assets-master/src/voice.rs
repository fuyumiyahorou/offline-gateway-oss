//! Audio segments are identified by voice owner, costume, category and clip.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn translate(rows: &mut Value, subtitles: &BTreeMap<String, String>) -> Result<(usize, usize)> {
    let mut total = 0;
    let mut summons = 0;
    for row in rows.as_array_mut().context("voice table")? {
        let prefix = format!(
            "{}:{}:{}:",
            row["id"].as_i64().context("owner")?,
            row["voicePrefix"].as_i64().context("prefix")?,
            row["type"].as_i64().context("category")?
        );
        let summon = row["type"] == 3;
        for script in row["scriptJson"].as_array_mut().context("scripts")? {
            for clip in script["infos"].as_array_mut().context("clips")? {
                let key = format!("{prefix}{}", clip["id"].as_str().context("audio id")?);
                if let Some(text) = subtitles.get(&key) {
                    ensure!(!text.trim().is_empty(), "empty subtitle {key}");
                    let before = clip["text"].as_str().unwrap_or_default();
                    ensure!(
                        super::placeholders(before) == super::placeholders(text),
                        "subtitle placeholder {key}"
                    );
                    clip["text"] = json!(text);
                    total += 1;
                    summons += usize::from(summon);
                }
            }
        }
    }
    Ok((total, summons))
}

// The generic name glossary maps aliases to their real names. These conditional
// rows are the alias side only. Never change the unlock rule or voice owner.
pub fn aliases(rows: &mut Value, names: &Value) -> Result<()> {
    for row in rows.as_array_mut().context("name changes")? {
        let Some(name) = row["svtVoiceId"]
            .as_i64()
            .and_then(|id| names.get(id.to_string()))
            .and_then(Value::as_str)
        else {
            continue;
        };
        for field in ["name", "battleName", "ruby"] {
            row[field] = json!(name);
        }
    }
    Ok(())
}

#[test]
fn hidden_voice_and_unreleased_fallback_are_independent() -> Result<()> {
    let mut rows = json!([{"id":602710,"voicePrefix":0,"type":3,"scriptJson":[{"infos":[{"id":"0_S010","delay":0.25,"text":"Original"},{"id":"0_S011","text":"Next"}]}]}]);
    let mut expected = rows.clone();
    expected[0]["scriptJson"][0]["infos"][0]["text"] = json!("Alias");
    assert_eq!(
        translate(
            &mut rows,
            &BTreeMap::from([
                ("602710:0:3:0_S010".into(), "Alias".into()),
                ("602700:0:3:0_S011".into(), "Updated".into())
            ])
        )?,
        (1, 1)
    );
    assert_eq!(rows, expected);
    Ok(())
}

#[test]
fn aliases_are_opt_in_and_scoped() -> Result<()> {
    let mut rows = json!([{"svtVoiceId":7,"name":"A"},{"svtVoiceId":8,"name":"B"}]);
    let prior = rows.clone();
    aliases(&mut rows, &Value::Null)?;
    assert_eq!(rows, prior);
    aliases(&mut rows, &json!({"7":"Local"}))?;
    assert_eq!(rows[0]["battleName"], "Local");
    assert_eq!(rows[1], prior[1]);
    Ok(())
}
