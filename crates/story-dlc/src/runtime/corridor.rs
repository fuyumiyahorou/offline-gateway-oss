//! Native-only choice graph. No progression is stored in account quest rows.
use super::*;
pub const WAR: u32 = 1_855_000_000;
const ID: &str = "nameless-corridor";
const TRIOS: [[u8; 3]; 20] = [
    [1, 2, 3],
    [2, 3, 5],
    [3, 1, 4],
    [1, 2, 4],
    [1, 2, 5],
    [1, 2, 6],
    [1, 3, 5],
    [1, 3, 6],
    [1, 4, 5],
    [1, 4, 6],
    [1, 5, 6],
    [2, 3, 4],
    [2, 3, 6],
    [2, 4, 5],
    [2, 4, 6],
    [2, 5, 6],
    [3, 4, 5],
    [3, 4, 6],
    [3, 5, 6],
    [4, 5, 6],
];
const RELICS: [[u32; 3]; 5] = [
    [991376, 990367, 992381],
    [990417, 994401, 5135001],
    [3034000, 990015, 990035],
    [990081, 990411, 991284],
    [960528, 990414, 992808],
];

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
    #[serde(default)]
    boosted: u8,
    mask: u8,
    reward: bool,
    route: u8,
    #[serde(default)]
    risk: bool,
    #[serde(default)]
    early_gold: bool,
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
    fn variant(&self, group: usize) -> usize {
        if group == 4 && self.early_gold {
            return 0;
        }
        ((self.seed / 3u64.pow(group as u32 + 1)) % 3) as usize
    }
    fn bag(&self, start: usize) -> String {
        if let Some(group) = (start..5).find(|g| self.mask & (1 << g) != 0) {
            format!("bag-{group}-{}", self.variant(group))
        } else if start == 0 {
            "bag-empty".into()
        } else {
            format!("team-{}-{}-{}", self.team, self.size, self.swap as u8)
        }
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
                .filter_map(|(i, v)| (self.mask & (1 << i) != 0).then_some(v[self.variant(i)]))
                .collect(),
        }
    }
    fn trio(&self) -> [u8; 3] {
        TRIOS[usize::from(self.team)]
    }
    fn recruit(&self) -> u8 {
        (1..=6)
            .filter(|v| !self.trio().contains(v))
            .nth(usize::from(self.floor % 3))
            .unwrap()
    }
    fn fight(&self) -> String {
        format!(
            "{}-{}-{}-{}-{}-{}-{}",
            if self.floor == 12 {
                "final"
            } else if self.route == 4 {
                "aid"
            } else {
                "fight"
            },
            self.team,
            self.size,
            self.swap as u8,
            self.rank,
            self.ce as u8,
            self.boosted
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
        let option = self.roll() % 2
            + 2 * match f {
                1 => self.variant(0),
                4 => self.variant(1),
                6 => self.variant(2),
                9 => self.variant(3),
                10 => self.variant(4),
                _ => 0,
            } as u64;
        let main = match f {
            3 | 8 => format!("event-{f}"),
            5 | 11 => format!("camp-{f}"),
            10 if self.reward && self.mask & 16 != 0 => "last".into(),
            4 | 9 if self.reward && self.risk => {
                format!("risk-{f}-{}-{}-{}", self.team, self.size, option)
            }
            _ if self.reward => format!("pick-{f}-{}-{}-{}", self.team, self.size, option),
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
                self.page = format!("prize-{}-{}-{}", self.team, self.size, self.swap as u8)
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
            self.active().iter().any(|s| s == id)
                && (i < 3 || (id.starts_with("prize-") && i <= self.size)),
            "stale corridor action"
        );
        self.page.clear();
        match id {
            "start" => match i {
                0 => *self = Self::begin(seed, at),
                1 => self.page = "rules".into(),
                _ => {}
            },
            _ if id.starts_with("prize-") => {
                ensure!(
                    self.floor == 12
                        && self.cleared == 12
                        && self.frozen.is_none()
                        && i <= self.size,
                    "not cleared"
                );
                self.page = "end".into()
            }
            "rules" => {}
            "leave" => {
                if i == 1 {
                    self.page = "exit".into()
                }
            }
            "end" => {
                self.page = match i {
                    0 => "report".into(),
                    1 => self.bag(0),
                    _ => "exit".into(),
                }
            }
            "loss" => self.page = "exit".into(),
            "report" => self.page = "end".into(),
            _ if id.starts_with("menu-") => match i {
                0 => self.page = self.bag(0),
                1 => self.swap = !self.swap,
                _ => self.page = "leave".into(),
            },
            _ if id.starts_with("bag-") => {
                self.page = self.bag(if id == "bag-empty" {
                    5
                } else {
                    1 + id[4..5].parse::<usize>()?
                })
            }
            _ if id.starts_with("team-") => {
                if self.cleared == 12 {
                    self.page = "end".into()
                }
            }
            _ if id.starts_with("replace-") => {
                let mut members = self.trio();
                let slot = usize::from(if self.swap { 2 - i } else { i });
                if members[slot] == self.boosted {
                    self.boosted = 0;
                }
                members[slot] = self.recruit();
                self.team = TRIOS
                    .iter()
                    .position(|t| members.iter().all(|m| t.contains(m)))
                    .context("unknown trio")? as u8;
                self.next();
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
                    (4, 2) if self.risk => {
                        self.mask |= 16;
                        self.early_gold = true;
                    }
                    (9, 2) if self.risk => self.route = 5,
                    (2 | 4 | 7 | 9 | 10, 2) if self.roll() % 2 == 1 => self.route = 5,
                    (1, 2) => self.mask |= 1,
                    (4, 0) => self.mask |= 2,
                    (6, 0) => self.mask |= 4,
                    (9, 0) => self.mask |= 8,
                    (10, 0) => self.mask |= 16,
                    (6, 1) => self.boosted = self.trio()[0],
                    (2 | 7, 1) => self.equip(),
                    (1 | 2 | 7, 0) | (4 | 9 | 10, 1) | (6, 2) => {
                        self.page = format!(
                            "replace-{}-{}-{}",
                            self.team,
                            self.swap as u8,
                            self.recruit()
                        );
                        return Ok(());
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
        CREATE TABLE IF NOT EXISTS corridor_prize(user INTEGER,run TEXT,data TEXT NOT NULL,PRIMARY KEY(user,run));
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
            run = serde_json::from_slice(data)?;
            ensure!(
                pin == identity || (run.floor == 0 && run.page.is_empty() && run.frozen.is_none()),
                "corridor version mismatch"
            );
        }
        ensure!(
            run.floor == 0 || (run.size == 3 && usize::from(run.team) < TRIOS.len()),
            "invalid trio"
        );
        let value = op(&mut run, &tx)?;
        if run.page.starts_with("prize-") || matches!(run.page.as_str(), "exit" | "loss" | "end") {
            tx.execute("INSERT INTO corridor_week VALUES(?,?,?) ON CONFLICT(user,week) DO UPDATE SET amount=max(amount,excluded.amount)",(i64::try_from(user)?,run.week,quota(run.cleared)))?;
            if run.page == "exit" {
                run = Run::default()
            }
        }
        for id in run.active() {
            p.story.scene(&id)?;
        }
        let data = serde_json::to_vec(&run)?;
        if row.is_none_or(|(pin, old)| &pin != identity || old != data) {
            tx.execute(
                "INSERT OR REPLACE INTO corridor_run VALUES(?,?,?)",
                (i64::try_from(user)?, identity, data),
            )?;
        }
        tx.commit()?;
        Ok(value)
    }
    pub fn corridor_prizes(&self, user: u64) -> Result<Vec<(String, String)>> {
        if !self.packs.contains_key(ID) {
            return Ok(vec![]);
        }
        let db = self
            .db
            .lock()
            .map_err(|_| anyhow::anyhow!("store unavailable"))?;
        let mut stmt =
            db.prepare("SELECT run,data FROM corridor_prize WHERE user=? ORDER BY rowid")?;
        Ok(stmt
            .query_map([i64::try_from(user)?], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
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
    pub fn corridor_epilogue(&self, user: u64, q: u32, key: &str, choices: &[i64]) -> Result<()> {
        let pack = self.packs.get(ID).context("missing corridor")?;
        let scene = pack
            .story
            .scenes
            .iter()
            .find(|s| s.quest_id == q && s.id.starts_with("final-"))
            .context("not a finale")?;
        ensure!((1..=128).contains(&key.len()), "invalid operation key");
        let name = scene
            .id
            .split('-')
            .skip(1)
            .take(3)
            .collect::<Vec<_>>()
            .join("-");
        let page = pack.story.scene(&format!("prize-{name}"))?;
        self.submit(user, page, key, Some(choices), Some(&scene.id))
    }
    pub(super) fn action(
        &self,
        user: u64,
        s: &Scene,
        key: &str,
        choices: Option<&[i64]>,
    ) -> Result<()> {
        self.submit(user, s, key, choices, None)
    }
    fn submit(
        &self,
        user: u64,
        s: &Scene,
        key: &str,
        choices: Option<&[i64]>,
        finale: Option<&str>,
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
            if let Some(id) = finale {
                ensure!(r.fight() == id, "wrong final party");
            }
            let Some(route) = choices else { return Ok(()) };
            let i = match route {
                [] if !s.choices.is_empty() => return Ok(()),
                [] => 0,
                [n] if (1..=4).contains(n) && *n as usize <= s.choices.len() => (*n - 1) as u8,
                _ => anyhow::bail!("invalid corridor choice"),
            };
            let (seed, at): (i64, i64) =
                tx.query_row("SELECT random(),unixepoch()", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
            if s.id.starts_with("prize-") {
                // Read the locked party from the pinned pack. The client supplies only
                // the route. No combat stats, equipment or passives cross this boundary.
                let final_scene = self.packs[ID].story.scene(&r.fight())?;
                let party = &final_scene
                    .battle_encounter
                    .as_ref()
                    .context("missing final party")?
                    .npcs;
                ensure!(
                    party.len() == 3 && r.size == 3 && party.len() + 1 == s.choices.len(),
                    "invalid finalist count"
                );
                let prize = if i == r.size {
                    Value::Null
                } else {
                    let g = &party[usize::from(i)];
                    let form = if g.svt_id == 600100 { 4 } else { 3 };
                    ensure!(
                        g.slot == i + 1
                            && matches!(
                                g.svt_id,
                                100100 | 200100 | 300100 | 400100 | 500100 | 600100
                            )
                            && g.level == 60
                            && g.ascension == form
                            && g.skill_levels == [8; 3]
                            && (1..=2).contains(&g.np_level),
                        "invalid finalist"
                    );
                    json!({
                        "svtId":g.svt_id, "lv":g.level, "limitCount":g.ascension,
                        "skillLv1":g.skill_levels[0], "skillLv2":g.skill_levels[1],
                        "skillLv3":g.skill_levels[2], "treasureDeviceLv":g.np_level
                    })
                };
                tx.execute(
                    "INSERT INTO corridor_prize VALUES(?,?,?)",
                    (i64::try_from(user)?, r.seed.to_string(), prize.to_string()),
                )?;
            }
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
    fn pool_matches_pages_and_has_one_per_group() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..729 {
            let mut r = Run::begin(seed, 0);
            r.mask = 31;
            let items = r.encounter().relics;
            for (group, id) in items.into_iter().enumerate() {
                seen.insert(id);
                assert_eq!(r.bag(group), format!("bag-{group}-{}", r.variant(group)));
                assert_eq!(id, RELICS[group][r.variant(group)]);
            }
            assert!(r.bag(5).starts_with("team-"));
        }
        assert_eq!(seen.len(), 15);
        let mut r = Run::begin(1, 0);
        assert!(r.choose("prize-1-3-0", 0, 0, 0).is_err());
        r.floor = 12;
        r.finish(false);
        assert!(r.choose("prize-1-3-0", 0, 0, 0).is_err());
    }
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
                    if r.page.starts_with("replace-") {
                        let candidate = r.recruit();
                        let before = r.trio();
                        assert!(!before.contains(&candidate));
                        r.choose(&r.page.clone(), (seed % 3) as u8, 0, 0)?;
                        assert!(r.trio().contains(&candidate));
                        assert_eq!(before.iter().filter(|v| r.trio().contains(v)).count(), 2);
                    }
                    assert!(r.size == 3 && r.rank <= 4 && r.mask.count_ones() <= 5);
                    assert!(r.choose(&page, 0, 0, 0).is_err());
                }
            }
            assert_eq!(fights, 8);
            let page = r.active()[0].clone();
            assert!(page.starts_with("prize-"));
            r.choose(&page, r.size, 0, 0)?;
            assert!(r.choose(&page, 0, 0, 0).is_err());
            assert_eq!(r.active(), ["end"]);
            assert_eq!(r.cleared, 12);
        }
        Ok(())
    }
    #[test]
    fn recruitment_tracks_the_selected_member_after_swap() -> Result<()> {
        for team in 0..TRIOS.len() as u8 {
            for swap in [false, true] {
                for choice in 0..3 {
                    let mut r = Run::begin(3, 1);
                    r.floor = 7;
                    r.reward = true;
                    r.rank = 3;
                    r.team = team;
                    r.swap = swap;
                    let before = r.trio();
                    r.boosted = before[0];
                    let candidate = r.recruit();
                    let pick = r.active()[0].clone();
                    r.choose(&pick, (3 - (r.roll() % 2) as u8) % 3, 0, 0)?;
                    let page = r.page.clone();
                    assert!(page.starts_with("replace-"));
                    assert_eq!(r.floor, 7);
                    r.choose(&page, choice, 0, 0)?;
                    assert!(r.choose(&page, choice, 0, 0).is_err());
                    let gone = before[usize::from(if swap { 2 - choice } else { choice })];
                    assert!(!r.trio().contains(&gone));
                    assert!(r.trio().contains(&candidate));
                    assert_eq!(r.boosted, if gone == before[0] { 0 } else { before[0] });
                    assert_eq!(r.floor, 8);
                    assert_eq!(r.size, 3);
                }
            }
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
        let mut scenes:Vec<_>=[run.fight(),"menu-12-2".into(),"leave".into(),"end".into(),"prize-0-3-0".into()].iter().enumerate().map(|(i,id)|json!({"id":id,"quest_id":40+i,"spot_id":100+i,"script_id":200+i,"dialogue":["OK"],"ending_id":"out"})).collect();
        let npcs:Vec<_>=(1..=3).map(|i|json!({"slot":i,"svt_id":i*100000+100,"level":60,"ascension":3,"hp":9999,"atk":9999,"skill_ids":[1,2,3],"skill_levels":[8,8,8],"np_id":1,"np_level":2})).collect();
        scenes[0]["battle_encounter"] = json!({"name":"Final","hp":1,"npcs":npcs});
        scenes[4]["choices"] = json!(vec![json!({"label":"Pick","goto_scene":"end"}); 4]);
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
        assert!(lib.corridor_epilogue(7, 40, "early", &[1]).is_err());
        lib.settle_corridor(7, 101, true, |_| Ok(()))?;
        assert!(lib.corridor_snapshot(7)?.is_none());
        assert!(lib.settle_corridor(7, 101, true, |_| Ok(())).is_err());
        assert_eq!(lib.corridor_awards(7)?, vec![(0, 100000)]);
        assert!(lib.corridor_awards(8)?.is_empty());
        let s = lib.packs[ID].story.scene("prize-0-3-0")?;
        assert!(lib.action(8, s, "other", Some(&[1])).is_err());
        lib.action(7, s, "skip", Some(&[]))?;
        assert!(lib.corridor_prizes(7)?.is_empty());
        assert!(lib.corridor_epilogue(7, 41, "other", &[1]).is_err());
        lib.corridor_epilogue(7, 40, "same", &[2])?;
        lib.corridor_epilogue(7, 40, "same", &[2])?;
        assert!(lib.corridor_epilogue(7, 40, "changed", &[1]).is_err());
        assert!(lib.action(7, s, "same", Some(&[3])).is_err());
        assert!(lib.action(7, s, "second", Some(&[4])).is_err());
        let prizes = lib.corridor_prizes(7)?;
        assert_eq!(prizes.len(), 1);
        let p: Value = serde_json::from_str(&prizes[0].1)?;
        assert_eq!(p["svtId"], 200100);
        assert_eq!(p["treasureDeviceLv"], 2);
        assert!(p.get("hp").is_none());
        lib.corridor(9, |r, _| {
            *r = Run::begin(3, 1);
            r.floor = 12;
            r.finish(true);
            Ok(())
        })?;
        lib.action(9, s, "qp", Some(&[4]))?;
        assert_eq!(
            lib.corridor_prizes(9)?,
            [("3".to_owned(), "null".to_owned())]
        );
        assert!(lib.action(9, s, "swap", Some(&[1])).is_err());
        Ok(())
    }
}
