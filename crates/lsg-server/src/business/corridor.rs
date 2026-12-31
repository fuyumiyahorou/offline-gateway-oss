//! Projection only. The ordinary account never receives the temporary roster.
use super::*;

// The first Break sends native tutorial acknowledgements even inside
// a locked party. Echo the validated event on a disposable cache only.
pub(super) fn tutorial(
    master: &Value,
    tables: &Value,
    path: &str,
    fields: &Fields,
    at: i64,
) -> Result<Value> {
    let mut view = tables.clone();
    account::edit(master, &mut view, path, fields, at)?;
    Ok(packet(
        account::nid(path)?,
        json!({}),
        json!({"userEvent":view["userEvent"]}),
        at,
    ))
}

pub(super) fn shadow(user: u64) -> Value {
    json!({"userGame":[{"userId":user,"activeDeckId":1,"lv":1}],
        "userDeck":[{"id":1,"deckInfo":{"userEquipId":0}}],
        "userEquip":[],"userQuest":[],"userSvtCollection":[],"userEvent":[],
        "userSvt":[],"userClassBoard":[],"userClassBoardSquare":[],"userGrandClassBoard":[],
        "userGrandClassBoardSquare":[],"userSvtGrand":[],"userCommandCode":[],"battle":[]})
}

pub(super) fn configure(battle: &mut Value, plan: &story_dlc::Encounter) -> Result<()> {
    let info = &mut battle["battleInfo"];
    ensure!(info["userEquipId"] == 0, "unexpected master equipment");
    let party = rows(&info["myDeck"], "svts")?.clone();
    ensure!((3..=6).contains(&party.len()), "invalid roster");
    for (index, slot) in party.iter().enumerate() {
        let actor = rows_mut(info, "userSvt")?
            .iter_mut()
            .find(|a| a["id"] == slot["userSvtId"])
            .context("party actor")?;
        ensure!(
            actor["useGrandBoard"] == 0
                && rows(actor, "classBoardAddPassiveSkills")?.is_empty()
                && rows(actor, "userCommandCodeIds")?.iter().all(|v| *v == -1),
            "external upgrade"
        );
        let passives = rows_mut(actor, "classPassive")?;
        for id in &plan.relics {
            // Party-wide start effects, if admitted, have exactly one carrier.
            if index > 0
                && matches!(
                    id,
                    990411 | 990414 | 991284 | 992808 | 990367 | 992381 | 994401 | 5135001
                )
            {
                continue;
            }
            let v = json!(id);
            if !passives.contains(&v) {
                passives.push(v)
            }
        }
    }
    let f = u32::from(plan.floor);
    let boss = matches!(f, 6 | 12);
    let count = if boss || f == 1 {
        1
    } else if matches!(f, 4 | 9) {
        3
    } else {
        1 + (plan.roll % 2) as u32
    };
    let mut deck = info["enemyDeck"][0].clone();
    let slot = deck["svts"][0].clone();
    let actors = rows_mut(info, "userSvt")?;
    let index = actors
        .iter()
        .position(|a| a["id"] == slot["userSvtId"])
        .context("enemy actor")?;
    let base = actors.remove(index);
    let hp = match f {
        6 => 18000,
        12 => 30000,
        _ => (5200 + 1700 * f) / count + ((plan.roll % 4) as u32) * 200,
    };
    deck["svts"] = json!([]);
    let mut shifts = vec![];
    for i in 0..count + u32::from(boss) {
        let shift = boss && i == 1;
        let mut enemy = base.clone();
        let mut member = slot.clone();
        let id = 1 + i;
        ensure!(!actors.iter().any(|a| a["id"] == id), "enemy ID collision");
        enemy["id"] = json!(id);
        enemy["lv"] = json!(8 + f * 4);
        enemy["hp"] = json!(if shift {
            if f == 6 { 22000 } else { 38000 }
        } else {
            hp * plan.hp / 100
        });
        enemy["atk"] = json!((1200 + f * 200) * plan.atk / 100);
        if !boss {
            enemy["npcSvtClassId"] = json!(1 + ((plan.roll >> (i * 5)) % 3));
        }
        member["userSvtId"] = json!(id);
        member["npcId"] = json!(id);
        member["uniqueId"] = json!(if shift { 0 } else { 7 + i });
        member["id"] = json!(if shift { 1 } else { id });
        let script = if shift {
            json!({"NoSkipDead":1,"shiftClear":[0]})
        } else if boss {
            json!({"appear":1,"shift":[2]})
        } else {
            json!({})
        };
        member["enemyScript"] = script.clone();
        enemy["enemyScript"] = script;
        actors.push(enemy);
        if shift {
            shifts.push(json!({"svts":[member],"userEquipId":0,"waveSvts":[]}));
        } else {
            rows_mut(&mut deck, "svts")?.push(member)
        }
    }
    info["enemyDeck"] = json!([deck]);
    info["shiftDeck"] = json!(shifts);
    Ok(())
}

impl Gateway {
    pub(super) fn corridor_pay(
        &mut self,
        lib: &story_dlc::Library,
        index: usize,
        at: i64,
    ) -> Result<()> {
        let slot = &mut self.slots[index];
        let user = slot.identity.user_id;
        let mut pending = Vec::new();
        for (week, target) in lib.corridor_awards(user)? {
            pending.push((format!("corridor:week:{week}"), target, Value::Null));
        }
        for (run, data) in lib.corridor_prizes(user)? {
            let prize: Value = serde_json::from_str(&data)?;
            pending.push((
                format!("corridor:prize:{run}"),
                if prize.is_null() { 10000 } else { 1 },
                prize,
            ));
        }
        for (key, target, prize) in pending {
            let paid = metadata(&slot.hot, &key)?
                .map(|v| v.parse::<i64>())
                .transpose()?
                .unwrap_or(0);
            ensure!(
                (0..=100000).contains(&paid) && (0..=100000).contains(&target),
                "invalid weekly quota"
            );
            if target <= paid {
                continue;
            }
            let mut gifts = rows(&slot.tables, "userPresentBox")?.clone();
            let id = slot
                .counters
                .get("alloc:present")
                .copied()
                .unwrap_or(801_000_000_999_999)
                .max(
                    gifts
                        .iter()
                        .filter_map(|v| v["presentId"].as_i64())
                        .max()
                        .unwrap_or(0),
                )
                .checked_add(1)
                .context("present id exhausted")?;
            let mut meta = BTreeMap::from([(key.clone(), target.to_string())]);
            let (kind, object, lv, form) = if prize.is_null() {
                (2, json!(1), json!(0), json!(0))
            } else {
                meta.insert(format!("corridor:gift:{id}"), prize.to_string());
                (
                    1,
                    prize["svtId"].clone(),
                    prize["lv"].clone(),
                    prize["limitCount"].clone(),
                )
            };
            gifts.push(json!({"presentId":id,"receiveUserId":user,"objectId":object,"num":target-paid,"giftType":kind,"lv":lv,"limitCount":form,"isAuto":false,"fromType":0,"fromId":0,"flag":0,"message":"Nameless Corridor","messageId":0,"messageRefType":0,"createdAt":at,"updatedAt":at}));
            let rev = revision(&slot.hot)?;
            let counters = BTreeMap::from([("alloc:present".into(), id)]);
            let mut changed = Map::new();
            changed.insert("userPresentBox".into(), Value::Array(gifts.into()));
            lsg_store::commit_operation(
                &mut slot.hot,
                rev,
                &changed,
                &meta,
                &counters,
                &json!({"kind":"corridor.reward","award":key,"amount":target-paid,"present":id,"at":at}),
            )?;
            slot.counters.extend(counters);
            slot.tables["userPresentBox"] = changed.remove("userPresentBox").unwrap();
            slot.cache.reset();
            lsg_store::flush_audit(&mut slot.hot, &mut slot.cold)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn break_tutorial_is_ephemeral() -> Result<()> {
        let master = json!({"mstEventTutorial":[{"eventId":-1,"flagType":2}]});
        let tables =
            json!({"userGame":[{"userId":9}],"userEvent":[{"userId":9,"eventId":-1,"tutorial":1}]});
        let fields = serde_json::from_value(json!({"eventId":-1,"flagId":2}))?;
        let out = tutorial(&master, &tables, "/tutorial/eventFlagSet", &fields, 123)?;
        assert_eq!(out["cache"]["replaced"]["userEvent"][0]["tutorial"], 5);
        assert_eq!(tables["userEvent"][0]["tutorial"], 1);
        Ok(())
    }
    #[test]
    fn no_owned_projection_and_boss_shift() -> Result<()> {
        let view = shadow(123);
        for name in [
            "userSvt",
            "userEquip",
            "userClassBoard",
            "userSvtGrand",
            "userCommandCode",
        ] {
            assert!(rows(&view, name)?.is_empty());
        }
        let actors:Vec<_>=(10..13).map(|id|json!({"id":id,"classPassive":[990417],"useGrandBoard":0,"classBoardAddPassiveSkills":[],"userCommandCodeIds":[-1,-1,-1,-1,-1]})).chain([json!({"id":1})]).collect();
        let mut b = json!({"battleInfo":{"userEquipId":0,"userSvt":actors,"myDeck":{"svts":[{"userSvtId":10},{"userSvtId":11},{"userSvtId":12}]},"enemyDeck":[{"svts":[{"userSvtId":1}]}]}});
        configure(
            &mut b,
            &story_dlc::Encounter {
                floor: 12,
                roll: 5,
                hp: 100,
                atk: 100,
                relics: vec![990417, 3034000, 990411, 990411],
            },
        )?;
        let info = &b["battleInfo"];
        assert_eq!(
            info["enemyDeck"][0]["svts"][0]["enemyScript"]["shift"][0],
            info["shiftDeck"][0]["svts"][0]["npcId"]
        );
        assert_eq!(info["userSvt"][4]["hp"], 38000);
        assert_eq!(
            info["userSvt"][0]["classPassive"],
            json!([990417, 3034000, 990411])
        );
        for actor in &rows(info, "userSvt")?[1..3] {
            assert_eq!(actor["classPassive"], json!([990417, 3034000]));
        }
        Ok(())
    }
}
