//! Native collection-route saving. Completion and rewards are separate operations.
use super::*;
pub const ROUTES: &[&str] = &["/battle/routeSelect"];
pub(super) fn http(
    master: &Value,
    tables: &mut Value,
    fields: &Fields,
    stage: &Value,
) -> Result<()> {
    ensure!(
        ["questId", "questPhase", "routeSelect"]
            .iter()
            .all(|k| fields.contains_key(k))
            && fields.keys().all(|k| [
                "questId",
                "questPhase",
                "routeSelect",
                "userId",
                "authKey",
                "authCode",
                "appVer",
                "dateVer",
                "lastAccessTime",
                "verCode",
                "idempotencyKey",
                "dataVer"
            ]
            .contains(&k.as_str())),
        "exact native story route fields required"
    );
    let quest = number(fields, "questId")?;
    let phase = number(fields, "questPhase")?;
    ensure!(
        quest > 0 && phase > 0,
        "positive story coordinates required"
    );
    let war = quest_war::war(master, quest)?;
    let domain =
        if war.is_some_and(|w| [8348, 8354, 9088, 9098, 9135, 9136, 9145, 9189].contains(&w)) {
            "interlude"
        } else if war.is_some_and(|w| [1001, 1003, 1006].contains(&w)) {
            "servant"
        } else {
            "main"
        };
    let choices = json!(array_field(fields, "routeSelect")?);
    save(
        master,
        tables,
        Request {
            scope: number(fields, "userId")?,
            quest,
            phase,
            choices: &choices,
            tutorial_completed: stage["completed"] == true,
            domain,
        },
    )?;
    Ok(())
}
pub struct Request<'a> {
    pub scope: i64,
    pub quest: i64,
    pub phase: i64,
    pub choices: &'a Value,
    pub tutorial_completed: bool,
    pub domain: &'a str,
}
pub fn save(master: &Value, tables: &mut Value, request: Request<'_>) -> Result<Value> {
    let Request {
        scope,
        quest,
        phase,
        choices,
        tutorial_completed,
        domain,
    } = request;
    let war = quest_war::war(master, quest)?;
    let allowed = match domain {
        "main" => war.is_some_and(|w| {
            (100..=108).contains(&w)
                || (201..=204).contains(&w)
                || w == 300
                || (301..=311).contains(&w)
                || (400..=407).contains(&w)
                || [500, 501, 503, 9128, 9135].contains(&w)
        }),
        "interlude" => {
            war.is_some_and(|w| [8348, 8354, 9088, 9098, 9135, 9136, 9145, 9189].contains(&w))
        }
        "servant" => war.is_some_and(|w| [1001, 1003, 1006].contains(&w)),
        _ => false,
    };
    ensure!(
        tutorial_completed
            && rows(tables, "battle")?.is_empty()
            && (allowed || domain == "main" && historical::family(master, quest).is_some())
            && rows(master, "mstQuestPhase")?
                .iter()
                .any(|r| r["questId"] == quest && r["phase"] == phase),
        "known idle completed-tutorial story route phase required"
    );
    let previous = rows(tables, "userQuest")?
        .iter()
        .find(|r| r["questId"] == quest)
        .context("route save requires quest progress")?;
    ensure!(
        previous["clearNum"].as_i64().is_some_and(|v| v > 0)
            || previous["questPhase"].as_i64().is_some_and(|v| v >= phase),
        "route save cannot complete an unfinished phase"
    );
    let choices = choices.as_array().context("native route choices array")?;
    ensure!(
        choices.len() <= 64
            && choices.iter().all(|v| v
                .as_i64()
                .is_some_and(|n| (1..=i32::MAX as i64).contains(&n))),
        "bounded positive native route choices required"
    );
    let mut after = rows(tables, "userQuestRoute")?.clone();
    let mut keys = BTreeSet::new();
    for row in &after {
        ensure!(
            row["userId"] == scope
                && keys.insert((
                    row["questId"].as_i64().context("route quest")?,
                    row["routeId"].as_i64().context("route identity")?
                )),
            "owned unique story routes required"
        );
    }
    let mut added = Vec::new();
    for value in choices {
        let id = value.as_i64().context("route identity")?;
        if keys.insert((quest, id)) {
            after.push(json!({"userId":scope,"questId":quest,"routeId":id}));
            added.push(id);
        }
    }
    tables["userQuestRoute"] = json!(after);
    Ok(
        json!({"quest_id":quest,"added_route_ids":added,"source":"client-reported-script-route","progression_granted":false}),
    )
}
pub fn verify(path: &std::path::Path) -> Result<Value> {
    use std::io::BufRead;
    let mut count = 0;
    let mut rejected = 0;
    for line in std::io::BufReader::new(std::fs::File::open(path)?).lines() {
        let case: Value = serde_json::from_str(&line?)?;
        let before = case["tables"].clone();
        let mut actual = before.clone();
        let result = save(
            &case["master"],
            &mut actual,
            Request {
                scope: 1,
                quest: case["quest"].as_i64().context("quest")?,
                phase: case["phase"].as_i64().context("phase")?,
                choices: &case["choices"],
                tutorial_completed: case["completed"] == true,
                domain: case["domain"].as_str().context("domain")?,
            },
        );
        if case["rejected"] == true {
            ensure!(
                result.is_err() && actual == before,
                "route rejection must not write"
            );
            rejected += 1;
        } else {
            let detail = result?;
            ensure!(
                actual == case["expected"] && detail == case["detail"],
                "route mismatch case {count}"
            );
        }
        count += 1;
    }
    ensure!(
        count > 0 && rejected > 0,
        "positive and negative route vectors required"
    );
    Ok(
        json!({"passed":true,"cases":count,"rejected":rejected,"scope":"synthetic-source-kernel","http_admission_verified":false}),
    )
}
