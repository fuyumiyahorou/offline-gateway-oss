//! Permanent command-spell clock and debit bound to a frozen active battle.
use super::*;
const DAY: i64 = 86400;
pub const ROUTES: &[&str] = &["/battle/commandSpell"];
pub fn setup_binding(battle: &Value) -> Result<(String, String)> {
    Ok((
        format!("a23:battle:{}:setup", int(battle, "id")?),
        digest(&lsg_crypto_codec::json_encode(battle)?),
    ))
}
pub fn revival_key(battle: i64) -> String {
    format!("a23:battle:{battle}:revivals")
}
pub fn permit_revival(master: &Value, battle: &Value) -> Result<()> {
    let mut quest = int(battle, "questId")?;
    let phase = int(battle, "questPhase")?;
    quest = match quest {
        quest_catalog::EMBER => 94061635,
        quest_catalog::QP => 94061640,
        q => q,
    };
    let definitions: Vec<_> = rows(master, "mstQuest")?
        .iter()
        .filter(|r| r["id"] == quest)
        .collect();
    ensure!(definitions.len() == 1, "unique revival quest required");
    ensure!(
        rows(master, "mstQuestPhase")?
            .iter()
            .filter(|r| r["questId"] == quest && r["phase"] == phase)
            .count()
            == 1,
        "unique revival quest phase required"
    );
    let details: Vec<_> = master["mstQuestPhaseDetail"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["questId"] == quest && r["phase"] == phase)
        .collect();
    ensure!(details.len() <= 1, "unique revival phase detail required");
    let flag = int(details.first().copied().unwrap_or(definitions[0]), "flag")?;
    ensure!(
        flag >= 0 && flag & 16 == 0,
        "NO_CONTINUE quest refuses revival"
    );
    Ok(())
}
fn int(row: &Value, key: &str) -> Result<i64> {
    row[key]
        .as_i64()
        .with_context(|| format!("integer command spell {key} required"))
}
#[derive(Serialize, Deserialize)]
pub struct Rules {
    definitions: BTreeMap<i64, Value>,
}
impl Rules {
    pub fn load(master: &Value) -> Result<Self> {
        let constants: BTreeMap<_, _> = rows(master, "mstConstant")?
            .iter()
            .filter_map(|r| Some((r["name"].as_str()?, r["value"].as_i64()?)))
            .collect();
        ensure!(
            constants.get("MAX_COMMAND_SPELL") == Some(&3)
                && constants.get("ONE_COMMAND_SPELL") == Some(&DAY)
                && constants.get("COMMAND_SPELL_RECOVER_AT") == Some(&0),
            "permanent command spell clock constants differ"
        );
        let mut definitions = BTreeMap::new();
        for (id, kind, cost, functions) in [
            (1, 1, 1, json!([452])),
            (9, 1, 1, json!([464])),
            (2, 2, 3, json!([1])),
        ] {
            let row = rows(master, "mstCommandSpell")?
                .iter()
                .rev()
                .find(|r| r["id"] == id)
                .context("command spell definition")?;
            ensure!(
                row["type"] == kind && row["consume"] == cost && row["funcId"] == functions,
                "permanent command spell definition differs"
            );
            definitions.insert(id, row.clone());
        }
        Ok(Self { definitions })
    }
    pub fn available(&self, game: &Value, at: i64) -> Result<i64> {
        let used = int(game, "commandSpellUseAt")?;
        let recovery = int(game, "commandSpellRecoverAt")?;
        ensure!(
            at > 0 && used >= 0 && used <= at && recovery >= 0,
            "command spell clock outside native range"
        );
        let today = at
            .checked_add(32400)
            .context("JST boundary overflow")?
            .div_euclid(DAY)
            * DAY
            - 32400;
        if used < today || recovery <= at {
            return Ok(3);
        }
        let debt = recovery - at;
        Ok((3 - debt
            .checked_add(DAY - 1)
            .context("command spell debt overflow")?
            / DAY)
            .max(0))
    }
    pub fn debit(&self, game: &Value, id: i64, at: i64) -> Result<(Value, Value)> {
        let definition = self
            .definitions
            .get(&id)
            .context("unsupported permanent command spell")?;
        let count = self.available(game, at)?;
        let cost = int(definition, "consume")?;
        ensure!(count >= cost, "insufficient command spells");
        let today = (at + 32400).div_euclid(DAY) * DAY - 32400;
        let debt = if int(game, "commandSpellUseAt")? < today {
            at
        } else {
            at.max(int(game, "commandSpellRecoverAt")?)
        };
        let mut after = game.clone();
        let recovery = debt
            .checked_add(cost * DAY)
            .context("command spell clock overflow")?;
        after["commandSpellUseAt"] = json!(at);
        after["commandSpellRecoverAt"] = json!(recovery);
        after["updatedAt"] = json!(at);
        ensure!(
            self.available(&after, at)? == count - cost,
            "native command spell debit conservation failed"
        );
        let transition = json!({"command_spell_id":id,"consumed":cost,"before_count":count,"after_count":count-cost,
            "before_use_at":game["commandSpellUseAt"],"before_recover_at":game["commandSpellRecoverAt"],
            "after_use_at":at,"after_recover_at":recovery,"effect":definition,"native_client_verified":false});
        Ok((after, transition))
    }
    /// `request.continueNum` is the normalized zero-based audited revival count.
    /// Transport subtracts one from the native one-based revival count.
    pub fn plan(&self, tables: &mut Value, request: &Value, at: i64, prior: i64) -> Result<Value> {
        ensure!(
            request.as_object().is_some_and(|r| r.len() == 4),
            "exact command spell request required"
        );
        let battle_id = int(request, "battleId")?;
        let spell = int(request, "commandSpellId")?;
        let reported = int(request, "continueNum")?;
        let turns = rows(request, "usedTurnList")?;
        ensure!(
            battle_id > 0
                && [1, 2, 9].contains(&spell)
                && (0..=i32::MAX as i64).contains(&reported)
                && (1..=64).contains(&turns.len())
                && turns.iter().all(|v| v
                    .as_i64()
                    .is_some_and(|t| (0..=i32::MAX as i64).contains(&t))),
            "bounded permanent command spell fields required"
        );
        ensure!(
            rows(tables, "userGame")?.len() == 1 && rows(tables, "battle")?.len() == 1,
            "one account and active battle required"
        );
        let battle = &tables["battle"][0];
        ensure!(
            battle["id"] == battle_id && battle["userId"] == tables["userGame"][0]["userId"],
            "command spell battle owner differs"
        );
        ensure!(
            turns.len() <= rows(&battle["battleInfo"], "enemyDeck")?.len(),
            "command spell wave count exceeds battle"
        );
        ensure!(
            prior >= 0 && prior == reported,
            "command spell continuation count differs"
        );
        let (game, mut transition) = self.debit(&tables["userGame"][0], spell, at)?;
        let extra = json!({"battle_id":battle_id,"setup_sha256":digest(&lsg_crypto_codec::json_encode(battle)?),
            "prior_continues":prior,"successful_continues":prior+ i64::from(spell==2),"reported_turns":turns});
        transition
            .as_object_mut()
            .context("command spell transition")?
            .extend(extra.as_object().context("transition fields")?.clone());
        tables["userGame"] = json!([game]);
        Ok(transition)
    }
}

pub fn verify(path: &std::path::Path) -> Result<Value> {
    let file = std::fs::File::open(path)?;
    let mut cases =
        serde_json::Deserializer::from_reader(std::io::BufReader::new(file)).into_iter::<Value>();
    let header = cases.next().context("command spell source header")??;
    let rules = Rules::load(&header["master"])?;
    let mut count = 0;
    let mut rejected = 0;
    for case in cases {
        let case = case?;
        let mut actual = case["before"].clone();
        let result = match case["operation"]
            .as_str()
            .context("command spell vector operation")?
        {
            "available" => rules
                .available(&actual["userGame"][0], int(&case, "at")?)
                .map(|n| json!(n)),
            "debit" => rules
                .debit(
                    &actual["userGame"][0],
                    int(&case, "spell")?,
                    int(&case, "at")?,
                )
                .map(|(game, detail)| {
                    actual["userGame"] = json!([game]);
                    detail
                }),
            "plan" => rules.plan(
                &mut actual,
                &case["request"],
                int(&case, "at")?,
                int(&case, "prior")?,
            ),
            _ => bail!("unknown command spell vector operation"),
        };
        if case["rejected"] == true {
            ensure!(
                result.is_err() && actual == case["before"],
                "command spell rejection mutated account: {}",
                case["label"]
            );
            rejected += 1;
        } else {
            let detail = result.with_context(|| format!("command spell {}", case["label"]))?;
            ensure!(
                actual == case["expected"] && detail == case["success"],
                "command spell mismatch {}",
                case["label"]
            );
        }
        count += 1;
    }
    ensure!(count > 0, "empty command spell vectors");
    Ok(json!({"passed":true,"cases":count,"rejected":rejected,"master_decodes":0}))
}
