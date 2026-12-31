use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Battle {
    name: String,
    pub(crate) hp: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source_quest: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    party_mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub npcs: Vec<Guest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waves: Vec<Vec<Enemy>>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    LockedNpcOnly,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Guest {
    pub slot: u8,
    pub svt_id: i32,
    pub(crate) level: u8,
    pub(crate) ascension: u8,
    hp: i32,
    atk: i32,
    skill_ids: [i32; 3],
    pub(crate) skill_levels: [u8; 3],
    np_id: i32,
    pub(crate) np_level: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    equip: Option<Equipment>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Equipment {
    svt_id: i32,
    level: u8,
    ascension: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enemy {
    pub svt_id: i32,
    pub level: u8,
    pub hp: i32,
    pub atk: i32,
    pub class_id: i32,
    pub skill_ids: [i32; 3],
    pub skill_levels: [u8; 3],
    pub np_id: i32,
    pub np_level: u8,
    pub ai_id: i32,
}
fn skills(ids: [i32; 3], levels: [u8; 3]) -> bool {
    ids.into_iter()
        .zip(levels)
        .all(|(id, lv)| (id == 0 && lv == 0) || (id > 0 && (1..=10).contains(&lv)))
}
impl Battle {
    pub fn locked(&self) -> bool {
        self.party_mode.is_some()
    }
    pub(super) fn validate(&self) -> Result<()> {
        ensure!(
            self.locked() != self.npcs.is_empty() && (self.locked() || self.waves.is_empty()),
            "custom roster requires locked_npc_only"
        );
        if !self.locked() {
            return Ok(());
        }
        ensure!(
            matches!(self.source_quest, Some(1..=1_799_999_999))
                && self.npcs.iter().any(|n| n.slot <= 3),
            "source and front row required"
        );
        let mut slots = Set::new();
        for n in &self.npcs {
            ensure!(
                (1..=6).contains(&n.slot)
                    && slots.insert(n.slot)
                    && n.svt_id > 0
                    && (1..=120).contains(&n.level)
                    && n.ascension <= 4
                    && n.hp > 0
                    && n.atk >= 0
                    && skills(n.skill_ids, n.skill_levels)
                    && n.np_id > 0
                    && (1..=5).contains(&n.np_level),
                "invalid fixed guest"
            );
            if let Some(e) = &n.equip {
                ensure!(
                    e.svt_id > 0 && (1..=100).contains(&e.level) && e.ascension <= 4,
                    "invalid guest equipment"
                );
            }
        }
        ensure!(self.waves.len() <= 10, "too many waves");
        for wave in &self.waves {
            ensure!((1..=3).contains(&wave.len()), "invalid wave size");
            for e in wave {
                ensure!(
                    e.svt_id > 0
                        && e.level > 0
                        && e.hp > 0
                        && e.atk >= 0
                        && e.class_id > 0
                        && skills(e.skill_ids, e.skill_levels)
                        && e.np_id >= 0
                        && e.np_level <= 5
                        && (e.np_id == 0) == (e.np_level == 0)
                        && e.ai_id > 0,
                    "invalid enemy"
                );
            }
        }
        Ok(())
    }
    pub(super) fn project(&self, out: &mut Value, q: u32, spot: u32, next: &mut i32) -> Result<()> {
        if !self.locked() {
            return Ok(());
        }
        let mut add = |table: &str, row: Value| -> Result<()> {
            if out[table].is_null() {
                out[table] = json!([])
            }
            out[table]
                .as_array_mut()
                .context("overlay array")?
                .push(row);
            Ok(())
        };
        add(
            "mstQuestPhaseDetail",
            json!({"questId":q,"phase":1,"flag":285212704,"spotId":spot,"actConsume":0,"afterActionVals":[],"beforeActionVals":[],"boardMessage":{},"consumeType":1,"recommendLv":""}),
        )?;
        add(
            "mstRestriction",
            json!({"id":q,"name":"No owned servants","priority":0,"rangeType":1,"targetVals":[0],"targetVals2":[],"type":11}),
        )?;
        add(
            "mstQuestRestriction",
            json!({"questId":q,"phase":1,"restrictionId":q,"dialogMessage":"","frequencyType":0,"noticeMessage":"","priority":0,"script":{},"title":""}),
        )?;
        let count_id = q.checked_add(1).context("restriction id overflow")?;
        add(
            "mstRestriction",
            json!({"id":count_id,"name":"Fixed party size","priority":1,"rangeType":1,"targetVals":[self.npcs.len()],"targetVals2":[],"type":10}),
        )?;
        add(
            "mstQuestRestriction",
            json!({"questId":q,"phase":1,"restrictionId":count_id,"dialogMessage":"","frequencyType":0,"noticeMessage":"","priority":1,"script":{},"title":""}),
        )?;
        for n in &self.npcs {
            let id = *next;
            *next = next.checked_add(1).context("guest id overflow")?;
            let mut equips = vec![];
            if let Some(e) = &n.equip {
                add(
                    "npcSvtEquip",
                    json!({"id":id,"svtId":e.svt_id,"lv":e.level,"limitCount":e.ascension}),
                )?;
                equips.push(id);
            }
            add(
                "npcFollower",
                json!({"questId":q,"questPhase":1,"id":999+u32::from(n.slot),"leaderSvtId":id,"flag":4,"npcScript":json!({"eventDeckIndex":n.slot}).to_string(),"svtEquipIds":equips,"openedAt":0,"closedAt":0,"priority":0}),
            )?;
            let mut d = json!({"id":id,"svtId":n.svt_id,"lv":n.level,"limitCount":n.ascension,"hp":n.hp,"atk":n.atk,"treasureDeviceId":n.np_id,"treasureDeviceLv":n.np_level,"flag":2048,"name":"NONE","individuality":"NONE","appendPassiveSkillIds":[],"appendPassiveSkillLvs":[],"createdAt":1,"updatedAt":1});
            for i in 0..3 {
                d[format!("skillId{}", i + 1)] = json!(n.skill_ids[i]);
                d[format!("skillLv{}", i + 1)] = json!(n.skill_levels[i]);
            }
            add("npcSvtFollower", d)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_roster_projects_limits_equipment_and_slots() -> Result<()> {
        let mut guest = json!({"slot":1,"svt_id":17,"level":50,"hp":100,"atk":10,"ascension":2,"skill_ids":[3,4,0],"skill_levels":[1,7,0],"np_id":8,"np_level":3,"equip":{"svt_id":22,"ascension":0,"level":1}});
        let mut v = json!({"name":"Tower","hp":1,"party_mode":"locked_npc_only","npcs":[guest],"source_quest":11});
        let parse = |v: &Value| -> Result<Battle> {
            let b: Battle = serde_json::from_value(v.clone())?;
            b.validate()?;
            Ok(b)
        };
        parse(&v)?;
        v["npcs"].as_array_mut().unwrap().push(guest.clone());
        assert!(parse(&v).is_err());
        guest["slot"] = json!(6);
        v["npcs"][1] = guest;
        let mut out = json!({});
        parse(&v)?.project(&mut out, 77, 78, &mut 100)?;
        assert_eq!(out["mstRestriction"][0]["targetVals"], json!([0]));
        assert_eq!(out["mstRestriction"][1]["targetVals"], json!([2]));
        assert_eq!(out["npcFollower"][1]["svtEquipIds"], json!([101]));
        assert_eq!(out["npcSvtFollower"][1]["skillLv2"], 7);
        assert_eq!(out["npcSvtFollower"][0]["treasureDeviceLv"], 3);
        v["npcs"][0]["slot"] = json!(5);
        assert!(parse(&v).is_err());
        v["npcs"] = json!([]);
        assert!(parse(&v).is_err());
        Ok(())
    }
}
