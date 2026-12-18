use super::*;

impl Chapter {
    pub(in crate::business) fn save_routes(
        &self,
        proposed: &Value,
        stage: &Value,
        scope: i64,
    ) -> Result<Value> {
        let mut after = stage.clone();
        let current = self.current(stage, scope)?.context("replay route round")?;
        let target = &mut after[KEY]["chapters"][self.war()?.to_string()]["rounds"]
            [n(&current, "round")?.to_string()];
        target["routes"] = json!(
            proposed
                .get("userQuestRoute")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|r| r["questId"]
                    .as_i64()
                    .is_some_and(|q| self.rule["phase_counts"].get(q.to_string()).is_some()))
                .cloned()
                .collect::<Vec<_>>()
        );
        let mut saved = Map::new();
        for (name, rule) in self.rule["isolated_tables"]
            .as_object()
            .context("replay isolation")?
        {
            if let Some(values) = proposed.get(name) {
                let field = rule["field"].as_str().context("isolation field")?;
                let ids = self.isolated_ids(name, rule)?;
                saved.insert(
                    name.clone(),
                    json!(
                        values
                            .as_array()
                            .context("mechanism rows")?
                            .iter()
                            .filter(|r| ids.contains(&r[field]))
                            .cloned()
                            .collect::<Vec<_>>()
                    ),
                );
            }
        }
        target["mechanism_tables"] = Value::Object(saved);
        self.project_round(proposed, &after, scope, 1, false)?;
        Ok(after)
    }
}

pub(in crate::business) fn restore(
    types: &Value,
    before: &Value,
    proposed: &Value,
    scope: i64,
    progression: bool,
) -> Result<Value> {
    restore_owned(types, before, proposed.clone(), scope, progression)
}

pub(super) fn restore_owned(
    types: &Value,
    before: &Value,
    proposed: Value,
    scope: i64,
    progression: bool,
) -> Result<Value> {
    owner(before, scope)?;
    owner(&proposed, scope)?;
    let previous = before.as_object().context("canonical tables")?;
    let submitted = proposed.as_object().context("proposed tables")?;
    ensure!(
        previous.keys().collect::<BTreeSet<_>>() == submitted.keys().collect(),
        "replay table schemas changed"
    );
    let resources = [
        "userGame",
        "userItem",
        "userSvtCoin",
        "userPresentBox",
        "userSvt",
        "userSvtStorage",
        "userSvtCollection",
        "userEquip",
        "battle",
    ];
    let game_resources = [
        "qp",
        "stone",
        "freeStone",
        "lv",
        "exp",
        "actMax",
        "costMax",
        "friendKeep",
        "actRecoverAt",
        "carryOverActPoint",
        "updatedAt",
    ];
    let mut after = proposed;
    let mut filtered = Vec::<String>::new();
    for (name, value) in previous {
        if !resources.contains(&name.as_str()) && after[name] != *value {
            filtered.push(name.clone());
            after[name] = value.clone();
        }
    }
    let old = before["userGame"][0].as_object().context("game fields")?;
    let new = after["userGame"][0]
        .as_object_mut()
        .context("proposed game fields")?;
    ensure!(
        old.keys().collect::<BTreeSet<_>>() == new.keys().collect(),
        "replay game schema changed"
    );
    for (key, value) in old {
        if !game_resources.contains(&key.as_str()) && new[key] != *value {
            filtered.push(format!("userGame.{key}"));
            new.insert(key.clone(), value.clone());
        }
    }
    if before.get("userEquip").is_some() {
        let ids = |t: &Value| -> Result<BTreeSet<i64>> {
            rows(t, "userEquip")?.iter().map(|r| n(r, "id")).collect()
        };
        ensure!(ids(before)? == ids(&after)?, "replay duplicate Mystic Code");
    }
    let svt_type = |id: &Value| -> Option<i64> { types.get(id.as_i64()?.to_string())?.as_i64() };
    for table in ["userSvt", "userSvtStorage", "userSvtCollection"] {
        if before.get(table).is_none() {
            continue;
        }
        let collection = table == "userSvtCollection";
        let identity = if collection { "svtId" } else { "id" };
        let mut originals = BTreeMap::new();
        for row in rows(before, table)? {
            originals.entry(n(row, identity)?).or_insert(row);
        }
        for row in rows_mut(&mut after, table)? {
            let Some(&previous) = originals.get(&n(row, identity)?) else {
                ensure!(
                    if collection {
                        matches!(svt_type(&row["svtId"]), Some(3 | 6))
                    } else {
                        svt_type(&row["svtId"]) == Some(3)
                    },
                    "replay cannot grant permanent servant body or collection"
                );
                continue;
            };
            ensure!(
                collection || row["svtId"] == previous["svtId"],
                "replay servant identity changed"
            );
            for (field, value) in previous.as_object().context("servant fields")? {
                let allowed = if collection {
                    field == "maxFriendshipRank"
                        || field == "updatedAt"
                        || progression && matches!(field.as_str(), "friendship" | "friendshipRank")
                } else {
                    matches!(
                        field.as_str(),
                        "friendship" | "friendshipRank" | "updatedAt"
                    )
                };
                if !allowed && row.get(field) != Some(value) {
                    filtered.push(format!("{table}.{}.{field}", n(previous, identity)?));
                    row[field] = value.clone();
                }
            }
        }
    }
    if before.get("userPresentBox").is_some() {
        let existing = rows(before, "userPresentBox")?
            .iter()
            .map(|r| n(r, "presentId"))
            .collect::<Result<BTreeSet<_>>>()?;
        for row in rows(&after, "userPresentBox")? {
            if row["giftType"] == 1 && !existing.contains(&n(row, "presentId")?) {
                ensure!(
                    matches!(svt_type(&row["objectId"]), Some(3 | 6)),
                    "replay cannot box permanent servant body"
                );
            }
        }
    }
    filtered.sort();
    let mut result = json!({"proof":{"canonical_quests_sha256":hash(&before["userQuest"])?,"permanent_fields_filtered":filtered,"resource_rewards_retained":true}});
    result["tables"] = after;
    Ok(result)
}
