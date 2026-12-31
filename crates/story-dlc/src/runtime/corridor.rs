//! Native-only choice graph. No progression is stored in account quest rows.
use super::*;
pub const WAR: u32 = 1_855_000_000;
const ID: &str = "nameless-corridor";
const RELICS: [u32; 5] = [991376, 990417, 3034000, 990081, 960528];

#[derive(Serialize, Deserialize, Default)]
struct Run {
    seed: u64,
    week: i64,
    floor: u8,
    cleared: u8,
    retries: u8,
    team: u8,
    size: u8,
    swap: bool,
    rank: u8,
    ce: bool,
    boost: bool,
    mask: u8,
    reward: bool,
    route: u8,
    #[serde(default)]
    risk: bool,
    page: String,
    frozen: Option<Value>,
}
#[derive(Debug, PartialEq)]
pub struct Encounter {
    pub floor: u8,
    pub roll: u64,
    pub hp: u32,
    pub atk: u32,
    pub relics: Vec<u32>,
}
fn quota(n: u8) -> i64 {
    match n {
        0..=2 => 0,
        3..=5 => 10000,
        6..=8 => 30000,
        9..=11 => 60000,
        _ => 100000,
    }
}
impl Run {
    fn begin(seed: u64, at: i64) -> Self {
        Self {
            seed,
            week: (at + 259200).div_euclid(604800),
            team: (seed % 3) as u8,
            size: 3,
            floor: 1,
            retries: 2,
            ..Self::default()
        }
    }
    fn roll(&self) -> u64 {
        let data = Sha256::digest([self.seed.to_le_bytes().as_slice(), &[self.floor]].concat());
        u64::from_le_bytes(data[..8].try_into().unwrap())
    }
    fn encounter(&self) -> Encounter {
        Encounter {
            floor: self.floor,
            roll: self.roll(),
            hp: match self.route {
                1 | 5 => 90,
                3 => 115,
                _ => 100,
            },
            atk: if matches!(self.route, 2 | 5) { 90 } else { 100 },
            relics: RELICS
                .iter()
                .enumerate()
                .filter_map(|(i, v)| (self.mask & (1 << i) != 0).then_some(*v))
                .collect(),
        }
    }
    fn fight(&self) -> String {
        format!(
            "{}-{}-{}-{}-{}-{}-{}",
            if self.route == 4 { "aid" } else { "fight" },
            self.team,
            self.size,
            self.swap as u8,
            self.rank,
            self.ce as u8,
            self.boost as u8
        )
    }
    fn active(&self) -> Vec<String> {
        if !self.page.is_empty() {
            return vec![self.page.clone()];
        }
        let f = self.floor;
        if f == 0 {
            return vec!["start".into()];
        }
        let main = match f {
            3 | 8 => format!("event-{f}"),
            5 | 11 => format!("camp-{f}"),
            10 if self.reward && self.mask & 16 != 0 => "last".into(),
            4 | 9 if self.reward && self.risk => {
                format!("risk-{f}-{}-{}-{}", self.team, self.size, self.roll() % 2)
            }
            _ if self.reward => format!("pick-{f}-{}-{}-{}", self.team, self.size, self.roll() % 2),
            _ => self.fight(),
        };
        if self.frozen.is_some() {
            return vec![main, "leave".into()];
        }
        vec![main, format!("menu-{f}-{}", self.retries)]
    }
    fn train(&mut self) {
        if self.rank < 4 {
            self.rank += 1
        } else {
            self.route = 2
        }
    }
    fn equip(&mut self) {
        if self.ce {
            self.route = 2
        } else {
            self.ce = true
        }
    }
    fn next(&mut self) {
        self.cleared = self.floor;
        if matches!(self.floor, 2 | 4 | 6 | 8) {
            self.rank = (self.rank + 1).min(4)
        }
        self.floor += 1;
        self.reward = false;
    }
    fn finish(&mut self, won: bool) {
        self.frozen = None;
        if won {
            self.risk = self.route == 3;
            self.route = 0;
            self.cleared = self.floor;
            if self.floor == 12 {
                self.page = "end".into()
            } else {
                self.reward = true
            }
        } else if self.retries > 0 {
            self.retries -= 1
        } else {
            self.page = "loss".into()
        }
    }
    fn choose(&mut self, id: &str, i: u8, seed: u64, at: i64) -> Result<()> {
        ensure!(
            self.active().iter().any(|s| s == id) && i < 3,
            "stale corridor action"
        );
        self.page.clear();
        match id {
            "start" => match i {
                0 => *self = Self::begin(seed, at),
                1 => self.page = "rules".into(),
                _ => {}
            },
            "rules" => {}
            "leave" => {
                if i == 1 {
                    self.page = "exit".into()
                }
            }
            "end" => {
                self.page = match i {
                    0 => "report".into(),
                    1 => format!("bag-{}", self.mask),
                    _ => "exit".into(),
                }
            }
            "loss" => self.page = "exit".into(),
            "report" => self.page = "end".into(),
            _ if id.starts_with("menu-") => match i {
                0 => self.page = format!("bag-{}", self.mask),
                1 => self.swap = !self.swap,
                _ => self.page = "leave".into(),
            },
            _ if id.starts_with("bag-") => {
                self.page = format!("team-{}-{}-{}", self.team, self.size, self.swap as u8)
            }
            _ if id.starts_with("team-") => {
                if self.cleared == 12 {
                    self.page = "end".into()
                }
            }
            _ if id.starts_with("event-") => {
                self.route = [1, 4, 3][i as usize];
                self.next();
            }
            _ if id.starts_with("camp-") => {
                match i {
                    0 if self.retries < 2 => self.retries += 1,
                    0 => self.route = 2,
                    1 => self.train(),
                    _ => self.equip(),
                }
                self.next();
            }
            "last" => {
                match i {
                    0 => self.route = 1,
                    1 => self.train(),
                    _ => self.route = 2,
                }
                self.next();
            }
            _ if id.starts_with("pick-") || id.starts_with("risk-") => {
                let pick = (i + (self.roll() % 2) as u8) % 3;
                match (self.floor, pick) {
                    (4, 2) if self.risk => self.mask |= 16,
                    (9, 2) if self.risk => self.route = 5,
                    (2 | 4 | 7 | 9 | 10, 2) if self.roll() % 2 == 1 => self.route = 5,
                    (1, 2) => self.mask |= 1,
                    (4, 0) => self.mask |= 2,
                    (6, 0) => self.mask |= 4,
                    (9, 0) => self.mask |= 8,
                    (10, 0) => self.mask |= 16,
                    (6, 1) => self.boost = true,
                    (2 | 7, 1) => self.equip(),
                    (1 | 2 | 7, 0) | (4 | 9 | 10, 1) | (6, 2) => {
                        if self.size < 6 {
                            self.size += 1
                        } else {
                            self.route = 1
                        }
                    }
                    _ => self.train(),
                }
                self.next();
            }
            _ => anyhow::bail!("not a choice"),
        }
        Ok(())
    }
}

pub(super) fn schema(db: &Connection) -> Result<()> {
    db.execute_batch("BEGIN;
        CREATE TABLE IF NOT EXISTS corridor_run(user INTEGER PRIMARY KEY,identity TEXT NOT NULL,data BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS corridor_receipt(user INTEGER,token TEXT,digest TEXT NOT NULL,PRIMARY KEY(user,token));
        CREATE TABLE IF NOT EXISTS corridor_week(user INTEGER,week INTEGER,amount INTEGER CHECK(amount BETWEEN 0 AND 100000),PRIMARY KEY(user,week));
        COMMIT;")?;
    Ok(())
}
impl Library {
    pub fn is_corridor(&self, q: u32) -> bool {
        self.owner(q).is_some_and(|p| p.story.pack_id == ID)
    }
    fn corridor<T>(
        &self,
        user: u64,
        op: impl FnOnce(&mut Run, &Connection) -> Result<T>,
    ) -> Result<T> {
        let p = self.packs.get(ID).context("missing corridor")?;
        let identity = &p.manifest.sha256["story.json"];
        let mut db = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("store unavailable"))?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let row: Option<(String, Vec<u8>)> = tx
            .query_row(
                "SELECT identity,data FROM corridor_run WHERE user=?",
                [i64::try_from(user)?],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let mut run = Run::default();
        if let Some((pin, data)) = &row {
            ensure!(pin == identity, "corridor version mismatch");
            run = serde_json::from_slice(data)?;
        }
        let value = op(&mut run, &tx)?;
        if matches!(run.page.as_str(), "exit" | "loss" | "end") {
            tx.execute("INSERT INTO corridor_week VALUES(?,?,?) ON CONFLICT(user,week) DO UPDATE SET amount=max(amount,excluded.amount)",(i64::try_from(user)?,run.week,quota(run.cleared)))?;
            if run.page == "exit" {
                run = Run::default()
            }
        }
        for id in run.active() {
            p.story.scene(&id)?;
        }
        let data = serde_json::to_vec(&run)?;
        if row.is_none_or(|(_, old)| old != data) {
            tx.execute(
                "INSERT OR REPLACE INTO corridor_run VALUES(?,?,?)",
                (i64::try_from(user)?, identity, data),
            )?;
        }
        tx.commit()?;
        Ok(value)
    }
    pub fn corridor_awards(&self, user: u64) -> Result<Vec<(i64, i64)>> {
        if !self.packs.contains_key(ID) {
            return Ok(vec![]);
        }
        let db = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("store unavailable"))?;
        let mut stmt =
            db.prepare("SELECT week,amount FROM corridor_week WHERE user=? AND amount>0")?;
        Ok(stmt
            .query_map([i64::try_from(user)?], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn corridor_snapshot(&self, user: u64) -> Result<Option<Value>> {
        if !self.packs.contains_key(ID) {
            return Ok(None);
        }
        self.corridor(user, |r, _| Ok(r.frozen.clone()))
    }
    pub(super) fn pages(&self, user: u64) -> Result<Vec<String>> {
        self.corridor(user, |r, _| Ok(r.active()))
    }
    pub(super) fn action(
        &self,
        user: u64,
        s: &Scene,
        key: &str,
        choices: Option<&[i64]>,
    ) -> Result<()> {
        self.corridor(user, |r, tx| {
            let digest = hash(&serde_json::to_vec(&(s.quest_id, choices))?);
            let key = hash(key.as_bytes());
            if choices.is_some()
                && let Some(old) = tx
                    .query_row(
                        "SELECT digest FROM corridor_receipt WHERE user=? AND token=?",
                        (i64::try_from(user)?, &key),
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
            {
                ensure!(old == digest, "operation conflict");
                return Ok(());
            }
            ensure!(
                s.battle_encounter.is_none() && r.active().contains(&s.id),
                "inactive corridor choice"
            );
            let Some(route) = choices else { return Ok(()) };
            let i = match route {
                [] if !s.choices.is_empty() => return Ok(()),
                [] => 0,
                [n] if (1..=3).contains(n) && s.choices.len() == 3 => (*n - 1) as u8,
                _ => anyhow::bail!("invalid corridor choice"),
            };
            let (seed, at): (i64, i64) =
                tx.query_row("SELECT random(),unixepoch()", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
            r.choose(&s.id, i, seed as u64, at)?;
            tx.execute(
                "INSERT INTO corridor_receipt VALUES(?,?,?)",
                (i64::try_from(user)?, key, digest),
            )?;
            Ok(())
        })
    }
    pub fn start_corridor(
        &self,
        user: u64,
        q: u32,
        build: impl FnOnce(Encounter) -> Result<Value>,
    ) -> Result<Value> {
        self.corridor(user, |r, _| {
            ensure!(
                self.packs[ID].story.scene(&r.fight())?.quest_id == q
                    && r.active().contains(&r.fight()),
                "inactive party"
            );
            if let Some(v) = &r.frozen {
                return Ok(v.clone());
            }
            let v = build(r.encounter())?;
            ensure!(v["battle"]["id"].is_i64(), "missing battle");
            r.frozen = Some(v.clone());
            Ok(v)
        })
    }
    pub(super) fn settle_corridor(
        &self,
        user: u64,
        id: i64,
        won: bool,
        validate: impl FnOnce(&Value) -> Result<()>,
    ) -> Result<u32> {
        self.corridor(user, |r, _| {
            let v = r.frozen.as_ref().context("no active battle")?;
            ensure!(v["battle"]["id"] == id, "stale battle");
            validate(v)?;
            let q = serde_json::from_value(v["battle"]["questId"].clone())?;
            r.finish(won);
            Ok(q)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seeded_route_and_two_retries() -> Result<()> {
        let mut run = Run::begin(42, 0);
        let plan = run.encounter();
        assert_eq!(plan, Run::begin(42, 0).encounter());
        for left in [1, 0] {
            run.finish(false);
            assert_eq!(run.retries, left);
            assert_eq!(run.encounter(), plan);
        }
        run.finish(false);
        assert_eq!(run.active(), ["loss"]);
        run.choose("loss", 0, 0, 0)?;
        assert_eq!(run.page, "exit");
        assert_eq!(Run::begin(99, 0).retries, 2);
        Ok(())
    }
    #[test]
    fn all_routes_reach_the_terminal_and_obey_caps() -> Result<()> {
        for seed in 0..10000 {
            let mut r = Run::begin(seed, 0);
            let mut fights = 0;
            for f in 1..=12 {
                assert_eq!(r.floor, f);
                if !matches!(f, 3 | 5 | 8 | 11) {
                    fights += 1;
                    r.finish(true);
                }
                if f < 12 {
                    let page = r.active()[0].clone();
                    r.choose(&page, ((seed + u64::from(f)) % 3) as u8, 0, 0)?;
                    assert!((3..=6).contains(&r.size) && r.rank <= 4 && r.mask.count_ones() <= 5);
                    assert!(r.choose(&page, 0, 0, 0).is_err());
                }
            }
            assert_eq!(fights, 8);
            assert_eq!(r.active(), ["end"]);
            assert_eq!(r.cleared, 12);
        }
        Ok(())
    }
    #[test]
    fn loan_and_risk_are_bounded_to_the_next_fight() -> Result<()> {
        let mut r = Run::begin(45, 0);
        r.floor = 3;
        r.choose("event-3", 1, 0, 0)?;
        let aid = r.fight();
        assert!(aid.starts_with("aid-"));
        r.finish(false);
        assert_eq!(r.fight(), aid);
        r.finish(true);
        assert_eq!(r.route, 0);
        assert!(r.fight().starts_with("fight-"));
        r.reward = false;
        r.floor = 8;
        r.choose("event-8", 2, 0, 0)?;
        assert_eq!(r.encounter().hp, 115);
        r.finish(true);
        assert!(r.active()[0].starts_with("risk-9-"));
        Ok(())
    }
    #[test]
    fn highest_weekly_award_and_monday_boundary() {
        let mut paid = 0;
        for (floor, delta) in [(2, 0), (6, 30000), (3, 0), (9, 30000), (12, 40000), (12, 0)] {
            let extra = (quota(floor) - paid).max(0);
            assert_eq!(extra, delta);
            paid += extra;
        }
        assert_eq!(paid, 100000);
        assert_eq!(Run::begin(1, 345599).week + 1, Run::begin(1, 345600).week);
    }

    #[test]
    fn frozen_battle_survives_reload_and_failed_settlement() -> Result<()> {
        let db = Connection::open_in_memory()?;
        schema(&db)?;
        let mut run = Run::begin(3, 1);
        run.floor = 12;
        let scenes:Vec<_>=[run.fight(),"menu-12-2".into(),"leave".into(),"end".into()].iter().enumerate().map(|(i,id)|json!({"id":id,"quest_id":40+i,"spot_id":100+i,"script_id":200+i,"dialogue":["OK"],"ending_id":"out"})).collect();
        let story: Story = serde_json::from_value(
            json!({"pack_id":ID,"title":"Tower","version":"1","war_id":WAR,"scenes":scenes}),
        )?;
        let manifest = Manifest {
            pack_id: ID.into(),
            title: "Tower".into(),
            version: "1".into(),
            enabled: true,
            overlay: Value::Null,
            sha256: Map::from([("story.json".into(), "test".into())]),
        };
        let pack = Pack {
            story,
            manifest,
            files: Map::new(),
        };
        let lib = Library {
            master: bytes::Bytes::new(),
            packs: Map::from([(ID.into(), pack)]),
            accounts: Map::new(),
            db: Mutex::new(db),
        };
        lib.corridor(7, |r, _| {
            *r = run;
            Ok(())
        })?;
        let frozen =
            lib.start_corridor(7, 40, |_| Ok(json!({"battle":{"id":101,"questId":40}})))?;
        assert_eq!(
            lib.start_corridor(7, 40, |_| anyhow::bail!("rebuilt"))?,
            frozen
        );
        assert!(
            lib.settle_corridor(7, 101, true, |_| anyhow::bail!("reject"))
                .is_err()
        );
        assert_eq!(lib.corridor_snapshot(7)?, Some(frozen));
        lib.settle_corridor(7, 101, true, |_| Ok(()))?;
        assert!(lib.corridor_snapshot(7)?.is_none());
        assert!(lib.settle_corridor(7, 101, true, |_| Ok(())).is_err());
        assert_eq!(lib.corridor_awards(7)?, vec![(0, 100000)]);
        assert!(lib.corridor_awards(8)?.is_empty());
        Ok(())
    }
}
