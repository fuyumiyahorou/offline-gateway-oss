//! Offline account gateway. Every account uses the same WAL schema and handlers.
use anyhow::{Context, Result, bail, ensure};
use axum::{
    Router,
    body::Bytes,
    extract::{OriginalUri, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use lsg_config::Config;
use lsg_crypto_codec::{auth, cache::DeliveredCache, digest};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

mod a23p3_invariants;
mod account;
mod ap;
mod append;
pub mod battle_catalog;
pub mod battle_components;
pub mod battle_continue;
pub mod battle_control;
mod battle_display;
pub mod battle_drops;
pub mod battle_engine;
mod battle_extended;
pub mod battle_features;
mod battle_http;
pub mod battle_main;
pub mod battle_npc;
pub mod battle_party;
mod battle_progression;
mod battle_rewards;
pub mod battle_role_drops;
pub mod battle_runtime;
mod battle_snapshot;
pub mod battle_support;
mod battle_tea;
mod chapter_party;
mod chapter_passives;
mod chapter_scale;
mod class_board;
mod client_info;
mod client_read_contracts;
pub mod client_route_parity;
mod collection;
pub mod command_spells;
mod commands;
mod corridor;
mod costume;
mod craft;
mod dlc_battle;
pub mod economy_rules;
mod event_party;
mod friend_gacha;
pub mod full_routes;
mod gacha;
mod grand;
mod historical;
mod history;
mod history_calls;
pub mod history_wave;
pub mod interlude_gifts;
mod inventory;
pub(crate) mod kaleidoscope;
pub mod legacy_battle_routes;
pub mod main_release;
mod master_view;
mod mission;
pub mod mission_parity;
mod mission_wal;
mod native_friends;
pub mod native_packet;
mod npc_release;
pub mod ort_reset;
pub mod pack;
pub mod parallel_replay;
mod performance;
mod periodic;
mod personal_boss;
pub mod phone_export;
pub mod post_battle_missions;
mod present;
pub mod present_history;
mod progression;
mod quest_add;
pub mod quest_ap;
pub mod quest_catalog;
pub mod quest_release;
pub mod quest_view;
mod quest_war;
pub mod servant_quest_growth;
pub mod servant_voice;
#[cfg(test)]
mod small_inventory;
mod social;
pub mod starter_story_growth;
pub mod story_delivery;
pub mod story_engine;
pub mod story_http;
pub mod story_item_rewards;
pub mod story_release;
pub mod story_routes;
pub mod story_scenarios;
pub mod story_special_gifts;
pub mod summon_detail;
pub mod summon_rules;
#[cfg(test)]
mod supplemental_http;
mod support_projection;
mod teaching_support;
#[cfg(test)]
mod tests;
mod training;
mod transfer_contracts;
mod treasure;
pub mod tutorial_completion;
mod tutorial_gacha;
mod workload;
mod workshop;

type Fields = Map<String, Value>;
#[derive(Clone, Serialize, Deserialize)]
struct Identity {
    user_id: u64,
    auth_key: String,
    secret_key: String,
    salt: String,
    password_hash: String,
}
struct Slot {
    name: String,
    hot: Connection,
    cold: Connection,
    tables: Value,
    identity: Identity,
    cache: DeliveredCache,
    counters: BTreeMap<String, i64>,
}
pub struct Gateway {
    config: Config,
    master: Arc<Value>,
    panel_quests: BTreeMap<i64, (i64, i64)>,
    managed_projection: Option<Arc<lsg_assets_master::Projection>>,
    workshop_master: Option<Value>,
    summon_catalog: Option<summon_rules::Catalog>,
    command_spells: Option<command_spells::Rules>,
    battle_engine: Option<battle_engine::Engine>,
    battle_names: battle_display::Names,
    story_engine: Option<story_engine::Engine>,
    slots: Vec<Slot>,
    missions: mission::Policy,
    active_slot: Option<usize>,
    title_slot: Option<usize>,
    pending_delivery: Option<(usize, DeliveredCache)>,
    master_sha256: String,
    master_wire: Option<(String, std::path::PathBuf)>,
    streaming: bool,
    pack: Option<pack::Pack>,
}
fn random_key() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("OS entropy: {e}"))?;
    Ok(STANDARD.encode(bytes))
}
// Without an explicit initial password, transfers require authenticated preparation.
// A random value outside the accepted password alphabet cannot be used for login.
fn initial_password_hash(salt: &str, config: &Config) -> Result<String> {
    let pass = &config.business.default_transfer_password;
    if pass.is_empty() {
        Ok(password_hash(salt, &random_key()?))
    } else {
        Ok(password_hash(salt, pass))
    }
}
fn password_hash(salt: &str, password: &str) -> String {
    digest(format!("{salt}:{password}").as_bytes())
}
fn validate_password(password: &str) -> Result<()> {
    ensure!(
        (4..=12).contains(&password.len()) && password.bytes().all(|b| b.is_ascii_alphanumeric()),
        "password must have 4 to 12 letters or digits"
    );
    Ok(())
}
#[cfg(test)]
mod draw_fixture;
fn stamp() -> Result<i64> {
    #[cfg(test)]
    if let Some(&(at, _)) = draw_fixture::RUN.get() {
        return Ok(at);
    }
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}
fn number(fields: &Fields, name: &str) -> Result<i64> {
    fields
        .get(name)
        .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
        .with_context(|| format!("integer {name} required"))
}
fn text<'a>(fields: &'a Fields, name: &str) -> Result<&'a str> {
    fields
        .get(name)
        .and_then(Value::as_str)
        .with_context(|| format!("text {name} required"))
}
fn rows<'a>(tables: &'a Value, name: &str) -> Result<&'a Vec<Value>> {
    tables[name]
        .as_array()
        .with_context(|| format!("missing table {name}"))
}
fn rows_mut<'a>(tables: &'a mut Value, name: &str) -> Result<&'a mut Vec<Value>> {
    if tables.get(name).is_none() {
        tables[name] = json!([]);
    }
    tables[name]
        .as_array_mut()
        .with_context(|| format!("invalid table {name}"))
}
fn unpack(value: &Value) -> Result<Value> {
    if let Some(s) = value.as_str() {
        if s.starts_with('[') || s.starts_with('{') {
            return Ok(serde_json::from_str(s)?);
        }
        return lsg_crypto_codec::msgpack_decode(&STANDARD.decode(s)?);
    }
    Ok(value.clone())
}
fn array_field(fields: &Fields, name: &str) -> Result<Vec<Value>> {
    unpack(fields.get(name).context("array field missing")?)?
        .as_array()
        .cloned()
        .context("array required")
}
fn canonical_code(code: &str) -> Result<String> {
    ensure!(
        (code.len() == 9 || code.len() == 10 && code.starts_with('0'))
            && code.bytes().all(|b| b.is_ascii_digit()),
        "nine-digit friend code required"
    );
    Ok(code[code.len() - 9..].to_owned())
}
fn packet(nid: &str, success: Value, tables: Value, at: i64) -> Value {
    native_packet::packet((!nid.is_empty()).then_some(nid), success, tables, at)
        .expect("internally generated native response and daily notice")
}
fn dlc_quests(lib: &story_dlc::Library, user: u64, tables: &Value, at: i64) -> Result<Value> {
    let mut quests = tables["userQuest"]
        .as_array()
        .context("quest progress")?
        .to_vec();
    for row in lib.quest_rows(user, at)? {
        quests.push(serde_json::to_value(row)?);
    }
    Ok(json!(quests))
}
fn revision(db: &Connection) -> Result<i64> {
    Ok(db.query_row(
        "SELECT CAST(v AS INTEGER) FROM metadata WHERE k='revision'",
        [],
        |r| r.get(0),
    )?)
}
fn metadata(db: &Connection, key: &str) -> Result<Option<String>> {
    Ok(db
        .query_row("SELECT v FROM metadata WHERE k=?", [key], |r| r.get(0))
        .optional()?)
}

impl Gateway {
    pub(crate) fn patch_layer(&self) -> Option<Arc<pack::patches::Layer>> {
        Some(self.pack.as_ref()?.patches.clone())
    }
    pub(crate) fn story_assets(&self) -> Option<Arc<crate::dlc_assets::Assets>> {
        self.pack.as_ref()?.assets.clone()
    }
    fn replay_source_view(
        &self,
        index: usize,
        fields: &Fields,
        at: i64,
    ) -> Result<Option<(Fields, Value)>> {
        let Some(q) = fields.get("questId").and_then(Value::as_i64) else {
            return Ok(None);
        };
        let Some(catalog) = self.battle_engine.as_ref().and_then(|e| e.parallel()) else {
            return Ok(None);
        };
        let Some((model, source)) = catalog.quest(q)? else {
            return Ok(None);
        };
        let slot = &self.slots[index];
        let scope = slot.identity.user_id as i64;
        let stage = tutorial_completion::stage(&slot.hot)?;
        let current = model
            .current(&stage, scope)?
            .context("initialized replay round required")?;
        model.admit(
            &slot.tables,
            &stage,
            scope,
            (source, number(fields, "questPhase")?),
            current["round"].as_i64().context("replay round")?,
        )?;
        let mut mapped = fields.clone();
        mapped.insert("questId".into(), json!(source));
        Ok(Some((
            mapped,
            model.source_view(&slot.tables, &stage, scope, at)?,
        )))
    }
    pub fn load(config: &Config) -> Result<Self> {
        if let Some(dir) = &config.business.runtime_pack {
            return pack::Pack::load(config, dir);
        }
        let master_bytes = std::fs::read(&config.assets.master)?;
        let master_sha256 = digest(&master_bytes);
        let (summon_catalog, mut master) = workload::pair(
            || {
                config
                    .business
                    .summon_catalog
                    .as_ref()
                    .map(|path| summon_rules::Catalog::load(path, &master_sha256))
                    .transpose()
            },
            || lsg_crypto_codec::msgpack_decode(&master_bytes),
        )?;
        drop(master_bytes);
        if config.business.economy == "private_boosted" {
            for &name in progression::PRIVATE_RECIPES {
                if let Some(table) = master.get_mut(name) {
                    progression::private_recipe(name, table)?;
                }
            }
        }
        let command_spells = master
            .get("mstCommandSpell")
            .map(|_| command_spells::Rules::load(&master))
            .transpose()?;
        let (mut battle_engine, mut story_engine) = workload::pair(
            || {
                config
                    .business
                    .battle_runtime
                    .as_ref()
                    .map(|path| {
                        battle_engine::Engine::load(
                            path,
                            &master,
                            &master_sha256,
                            config.business.boosted(),
                        )
                        .map(|engine| engine.with_difficulty(&config.business.difficulty))
                    })
                    .transpose()
            },
            || {
                config
                    .business
                    .story_runtime
                    .as_ref()
                    .map(|path| {
                        story_engine::Engine::load(path, &master_sha256, config.business.boosted())
                    })
                    .transpose()
            },
        )?;
        if let Some(e) = &mut battle_engine {
            e.private_boosted = config.business.economy == "private_boosted";
        }
        if let Some(e) = &mut story_engine {
            e.private_boosted = config.business.economy == "private_boosted";
        }
        let workshop_master = if config.business.boosted() && master.get("mstShop").is_some() {
            Some(workshop::boosted_master(&master_view::workshop_input(
                &master,
            ))?)
        } else {
            None
        };
        let slots = Self::load_slots(config)?;
        Ok(Self {
            battle_names: battle_display::Names::load(config, &master, &master_sha256)?,
            active_slot: None,
            title_slot: None,
            pending_delivery: None,
            master_sha256,
            master_wire: None,
            pack: None,
            streaming: false,
            missions: mission::Policy::load(&master)?,
            config: config.clone(),
            panel_quests: management::quest_index(&master),
            master: Arc::new(master),
            managed_projection: None,
            workshop_master,
            summon_catalog,
            command_spells,
            battle_engine,
            story_engine,
            slots,
        })
    }

    /// Prepare the in-memory view before committing the verified SQLite backup.
    pub fn import_save(
        &mut self,
        hot: &std::path::Path,
        source: &std::path::Path,
        install: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        // Newly registered accounts may not occur in the static slot list.
        // Bind to the actual open file, independently of directory ordering.
        let target = hot.canonicalize()?;
        let slot = self
            .slots
            .iter_mut()
            .find(|s| {
                s.hot.path().is_some_and(|path| {
                    std::path::Path::new(path)
                        .canonicalize()
                        .is_ok_and(|p| p == target)
                })
            })
            .context("unknown slot")?;
        let db = lsg_store::readonly(source)?;
        let tables = lsg_store::state(&db)?;
        let identity: Identity =
            serde_json::from_str(&metadata(&db, "a23:identity")?.context("identity")?)?;
        ensure!(identity.user_id == slot.identity.user_id);
        let counters = db
            .prepare("SELECT k,v FROM counters")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        drop(db);
        install()?;
        slot.identity = identity;
        slot.counters = counters;
        slot.tables = tables;
        slot.cache = DeliveredCache::default();
        self.pending_delivery = None;
        Ok(())
    }
    pub fn published_slots(config: &Config) -> Result<Vec<lsg_config::BusinessSlot>> {
        let mut entries = config.business.slots.clone();
        if config.runtime.saves.is_dir() {
            for entry in std::fs::read_dir(&config.runtime.saves)? {
                let path = entry?.path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if name.starts_with("account-") && name.ends_with(".complete.json") {
                    let marker: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
                    let cold = std::path::PathBuf::from(
                        marker["cold"].as_str().context("published cold path")?,
                    );
                    let hot = path.with_file_name(name.replace(".complete.json", ".sqlite"));
                    let cold = if marker["schema"] == 2 {
                        config
                            .runtime
                            .audit
                            .join(hot.file_name().context("account")?)
                    } else {
                        cold
                    };
                    ensure!(
                        cold.canonicalize()?
                            .starts_with(config.runtime.audit.canonicalize()?),
                        "published account escapes runtime audit"
                    );
                    if !entries.iter().any(|e| e.hot == hot) {
                        entries.push(lsg_config::BusinessSlot {
                            name: name.trim_end_matches(".complete.json").into(),
                            hot,
                            cold,
                        });
                    }
                }
            }
        }
        Ok(entries)
    }
    fn load_slots(config: &Config) -> Result<Vec<Slot>> {
        let mut slots = Vec::new();
        let mut codes = BTreeSet::new();
        let mut scopes = BTreeSet::new();
        for entry in &Self::published_slots(config)? {
            let (mut hot, mut cold) = lsg_store::open_pair(&entry.hot, &entry.cold)?;
            lsg_store::flush_audit(&mut hot, &mut cold)?;
            let tables = lsg_store::state(&hot)?;
            let game = &tables["userGame"][0];
            let user_id = game["userId"].as_u64().context("account scope")?;
            let code = canonical_code(game["friendCode"].as_str().context("friend code")?)?;
            ensure!(
                scopes.insert(user_id) && codes.insert(code),
                "duplicate account identity"
            );
            let identity = if let Some(v) = metadata(&hot, "a23:identity")? {
                serde_json::from_str(&v)?
            } else {
                let salt = random_key()?;
                let identity = Identity {
                    user_id,
                    auth_key: random_key()?,
                    secret_key: random_key()?,
                    password_hash: initial_password_hash(&salt, config)?,
                    salt,
                };
                let values =
                    BTreeMap::from([("a23:identity".into(), serde_json::to_string(&identity)?)]);
                let rev = revision(&hot)?;
                lsg_store::commit_operation(
                    &mut hot,
                    rev,
                    &Map::new(),
                    &values,
                    &BTreeMap::new(),
                    &json!({"kind":"account.identity.initialized"}),
                )?;
                lsg_store::flush_audit(&mut hot, &mut cold)?;
                identity
            };
            ensure!(identity.user_id == user_id, "identity does not match slot");
            let counters = {
                let mut s = hot.prepare("SELECT k,v FROM counters")?;
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            slots.push(Slot {
                name: entry.name.clone(),
                hot,
                cold,
                tables,
                identity,
                cache: DeliveredCache::default(),
                counters,
            });
        }
        native_friends::recover(config, &mut slots)?;
        Ok(slots)
    }
    fn transfer(&mut self, path: &str, fields: &Fields, at: i64) -> Result<Value> {
        let code = canonical_code(text(fields, "continueKey")?)?;
        let password = text(fields, "continuePass")?;
        validate_password(password)?;
        let index = self
            .slots
            .iter()
            .position(|s| s.tables["userGame"][0]["friendCode"] == code)
            .context("transfer refused")?;
        let slot = &mut self.slots[index];
        ensure!(
            lsg_crypto_codec::verify_digest(
                &slot.identity.password_hash,
                &password_hash(&slot.identity.salt, password)
            ),
            "transfer refused"
        );
        if path == "/continue/input" {
            return transfer_contracts::preview(&slot.tables["userGame"][0], at);
        }
        ensure!(
            number(fields, "continueType")? == 1,
            "only local type 1 transfer is supported"
        );
        let rev = revision(&slot.hot)?;
        let mut changed = Map::new();
        let mut meta = BTreeMap::new();
        if transfer_contracts::needs_signup(&slot.tables) {
            // A transferred authsave skips the registration/signup exchange.
            let mut next = slot.tables.clone();
            account::signup(&self.master, &mut next, at)?;
            for (name, value) in next.as_object().context("signup tables")? {
                if slot.tables.get(name) != Some(value) {
                    changed.insert(name.clone(), value.clone());
                }
            }
            meta.insert(
                tutorial_completion::STAGE.into(),
                json!({
                    "registered":true,"signed_up":true,"completed":false,"teaching_deck_saved":false
                })
                .to_string(),
            );
        }
        lsg_store::commit_operation(
            &mut slot.hot,
            rev,
            &changed,
            &meta,
            &BTreeMap::new(),
            &json!({"kind":"transfer.selected","slot":slot.name,"friendCode":code,"at":at,"reusable":true}),
        )?;
        for (name, value) in changed {
            slot.tables[name] = value;
        }
        lsg_store::flush_audit(&mut slot.hot, &mut slot.cold)?;
        slot.cache.reset();
        self.active_slot = Some(index);
        self.title_slot = Some(index);
        let _ =
            transfer_contracts::remember_title(&self.config.runtime.cache, slot.identity.user_id);
        transfer_contracts::decide(
            slot.identity.user_id,
            &slot.identity.auth_key,
            &slot.identity.secret_key,
            &slot.tables["userGame"][0],
            at,
        )
    }

    fn execute(&mut self, path: &str, raw: &str) -> Result<Value> {
        let mut result = self.dispatch(path, raw, None)?;
        // Also cover replayed responses that bypass the per-slot delta builder.
        account::project_banners(&self.config, &mut result);
        Ok(result)
    }
    // Only a confirmed local panel request can supply an exact retirement.
    fn execute_operation(
        &mut self,
        path: &str,
        raw: &str,
        retirement: Option<i64>,
    ) -> Result<Value> {
        let trace = performance::Trace::new("gateway", path == "/battle/result");
        native_friends::ensure_ready(&self.config)?;
        self.pending_delivery = None;
        let mut fields = lsg_crypto_codec::parse_form(raw)?;
        let raw_fields = auth::raw_form(raw)?;
        for key in [
            "continueKey",
            "continuePass",
            "name",
            "message",
            "idempotencyKey",
            "slot",
            "friendCode",
            "deckName",
        ] {
            if let Some(value) = raw_fields.get(key) {
                fields.insert(key.into(), json!(value));
            }
        }
        let at = stamp()?;
        if matches!(path, "/continue/input" | "/continue/decide") {
            return self.transfer(path, &fields, at);
        }
        if path == "/gamedata/top" {
            return self.gamedata(&fields, at);
        }
        let index = if path == "/account/regist" {
            let key = text(&fields, "idempotencyKey")?;
            ensure!(
                !key.is_empty() && key.len() <= 128,
                "bounded registration request key required"
            );
            let key = digest(key.as_bytes());
            let mut existing = None;
            for (i, slot) in self.slots.iter().enumerate() {
                if metadata(&slot.hot, "a23:registration-key")?.as_deref() == Some(&key) {
                    existing = Some(i);
                    break;
                }
            }
            if let Some(i) = existing {
                i
            } else if let Some(name) = fields.get("slot").and_then(Value::as_str) {
                self.slots
                    .iter()
                    .position(|s| {
                        s.name == name && s.tables["userSvt"].as_array().is_some_and(Vec::is_empty)
                    })
                    .context("empty slot required")?
            } else if let Some(i) = self.active_slot.filter(|i| {
                self.slots[*i].tables["userSvt"]
                    .as_array()
                    .is_some_and(Vec::is_empty)
            }) {
                i
            } else {
                self.create_slot(at, &key)?
            }
        } else {
            let scope = u64::try_from(number(&fields, "userId")?)?;
            // The native title screen asks for external-link availability
            // before transfer. Local IDs can overlap across installations.
            // Return a constant with no slot access, even for a known ID.
            if path == "/accountLinkageAnx/info" && fields.contains_key("appVer") {
                return Ok(client_info::linkage_status(json!({}), at));
            }
            let i = self
                .slots
                .iter()
                .position(|s| s.identity.user_id == scope)
                .context("authentication refused")?;
            let id = &self.slots[i].identity;
            let verify = if path == "/battle/setup" {
                auth::verify_battle_setup
            } else {
                auth::verify_request
            };
            verify(
                raw,
                scope,
                &lsg_crypto_codec::auth_digest(scope, &id.auth_key),
                &id.secret_key,
            )?;
            i
        };
        // Native raid maps poll separately from login. Send a complete read-only
        // snapshot even if the session delta cache already contains these rows.
        if path == "/Home/RaidAutoUpdate" {
            let tables = &self.slots[index].tables;
            let mut view = json!({
                "mstEventRaid":tables["mstEventRaid"],
                "totalEventRaid":tables["totalEventRaid"],
            });
            if let Some(pack) = &self.pack {
                story_engine::project_raid_rows(&mut view, &pack.raid_cache)?;
            } else if let Some(engine) = &self.story_engine {
                engine.project_raid_cache(&mut view)?;
            }
            for key in ["mstEventRaid", "totalEventRaid"] {
                if view[key].is_null() {
                    view[key] = json!([]);
                }
            }
            return native_packet::packet(Some("home_raid_auto_update"), json!({}), view, at);
        }
        if let Some(lib) = self.pack.as_ref().and_then(|p| p.dlc.clone()) {
            let user = self.slots[index].identity.user_id;
            if matches!(path, "/tutorial/eventSet" | "/tutorial/eventFlagSet")
                && number(&fields, "eventId")? == -1
                && rows(&self.slots[index].tables, "battle")?.is_empty()
                && lib.corridor_snapshot(user)?.is_some()
            {
                return corridor::tutorial(
                    &self.master,
                    &self.slots[index].tables,
                    path,
                    &fields,
                    at,
                );
            }
            if path == "/battle/resume"
                && let Some(frozen) = lib.corridor_snapshot(user)?
                && frozen["battle"]["id"] == number(&fields, "battleId")?
            {
                // The isolated combat builder has no account or story progress.
                // Resume replaces client tables, so retain the actual login view.
                let mut shadow = self.slots[index].tables.clone();
                shadow["userQuest"] = dlc_quests(&lib, user, &shadow, at)?;
                shadow["battle"] = json!([frozen["battle"]]);
                return battle_control::resume(&self.master, &shadow, &fields, at, None);
            }
            if matches!(path, "/home/top" | "/login/top" | "/present/list") {
                self.corridor_pay(&lib, index, at)?;
            }
        }
        if path == "/battle/routeSelect"
            && let Some(lib) = self.pack.as_ref().and_then(|p| p.dlc.clone())
            && let Ok(q) = u32::try_from(number(&fields, "questId")?)
            && lib.is_corridor(q)
        {
            ensure!(
                number(&fields, "questPhase")? == 1,
                "invalid corridor phase"
            );
            let routes: Vec<i64> =
                serde_json::from_value(json!(array_field(&fields, "routeSelect")?))?;
            let user = self.slots[index].identity.user_id;
            lib.corridor_epilogue(user, q, text(&fields, "idempotencyKey")?, &routes)?;
            self.corridor_pay(&lib, index, at)?;
            let quests = dlc_quests(&lib, user, &self.slots[index].tables, at)?;
            return Ok(packet(
                account::nid(path)?,
                json!({}),
                json!({"userQuest":quests}),
                at,
            ));
        }
        if story_engine::ROUTES.contains(&path)
            && let Some(p) = &self.pack
            && kaleidoscope::owns(number(&fields, "questId")?, p.readers)
        {
            return kaleidoscope::read(path, &fields, &self.slots[index].tables, at);
        }
        if story_engine::ROUTES.contains(&path)
            && let Some(lib) = self.pack.as_ref().and_then(|p| p.dlc.as_ref())
            && let Ok(q) = u32::try_from(number(&fields, "questId")?)
            && lib.contains(q)
        {
            let (_, phase, route) = story_engine::Engine::fields(path, &fields)?;
            ensure!(phase == 1, "invalid native story phase");
            let choices: Vec<i64> = serde_json::from_value(route)?;
            let slot = &self.slots[index];
            let user = slot.identity.user_id;
            let setup = path == "/battle/setupScenario";
            let old = dlc_quests(lib, user, &slot.tables, at)?;
            lib.scenario(
                user,
                q,
                text(&fields, "idempotencyKey")?,
                (!setup).then_some(choices.as_slice()),
            )?;
            let quests = dlc_quests(lib, user, &slot.tables, at)?;
            let (nid, success) = if setup {
                ("battle_setup_scenario", json!({}))
            } else {
                (
                    "battle_scenario",
                    json!({"battleId":0,"battleResult":1,"freeShopIds":[],"returnRarePriShopIds":[],"oldUserGame":slot.tables["userGame"],"oldUserQuest":old,"oldUserSvt":slot.tables["userSvt"],"oldUserSvtCollection":slot.tables["userSvtCollection"],"oldUserEquip":[],"phaseClearQp":0,"originalPhaseClearQp":0,"friendshipExpBase":0,"rewardInfos":[]}),
                )
            };
            let result = packet(nid, success, json!({"userQuest":quests}), at);
            if lib.is_corridor(q) {
                self.corridor_pay(&lib.clone(), index, at)?;
            }
            return Ok(result);
        }
        let mut dlc_menu = None;
        if let Some(lib) = self.pack.as_ref().and_then(|p| p.dlc.clone()) {
            if path == "/eventDeck/setup"
                && let Ok(q) = u32::try_from(number(&fields, "questId")?)
                && let Some(battle) = lib.battle(q).filter(|b| b.locked())
            {
                let slot = &self.slots[index];
                let user = slot.identity.user_id;
                let overlay = &self.pack.as_ref().context("missing DLC")?.native_rows;
                let deck = dlc_battle::locked_event(&fields, q, battle, overlay)?;
                ensure!(lib.active_battle(user, q)?, "inactive encounter");
                return Ok(packet(
                    "event_deck_setup",
                    json!({}),
                    json!({"userEventDeck":[{"userId":user,"eventId":0,"deckNo":q,"deckInfo":deck}]}),
                    at,
                ));
            }
            if matches!(
                path,
                "/follower/list" | "/follower/recommendSupportList" | "/battle/setup"
            ) && let Some(q) = fields
                .get("questId")
                .and_then(Value::as_i64)
                .and_then(|v| u32::try_from(v).ok())
                && lib.contains(q)
            {
                let source = lib.source(q).context("no combat source")?;
                fields.insert("questId".into(), json!(source));
                if path == "/battle/setup" {
                    return self.dlc_setup(&lib, index, q, &fields, at);
                }
                dlc_menu = Some(q);
            }
            if path == "/battle/result"
                && retirement.is_none()
                && rows(&self.slots[index].tables, "battle")?.is_empty()
            {
                let report = lsg_crypto_codec::battle::decode_result(text(&fields, "result")?)?;
                if report["battleId"].as_i64().is_some_and(dlc_battle::owns) {
                    let result = self.dlc_result(&lib, index, &report, at)?;
                    self.corridor_pay(&lib, index, at)?;
                    return Ok(result);
                }
            }
        }
        if native_friends::ROUTES.contains(&path) {
            let mut payload = native_friends::coordinate(
                &self.config,
                &mut self.slots,
                index,
                path,
                &fields,
                at,
            )?;
            self.missions.refresh_snapshot(
                &mut payload["cache"]["replaced"],
                &self.slots[index],
                at,
            )?;
            account::project_banners(&self.config, &mut payload);
            let (payload, cache) = self.slots[index].cache.prepare_owned(path, payload);
            self.pending_delivery = Some((index, cache));
            return Ok(payload);
        }
        if path == "/checkDateVersion/check" {
            return self.gamedata_reply(&fields, at, Some(index));
        }
        if path == "/follow/assign" {
            let target = number(&fields, "followId")?;
            ensure!(
                target > 0
                    && self
                        .slots
                        .iter()
                        .enumerate()
                        .any(|(i, s)| i != index && s.identity.user_id == target as u64),
                "follow target is not a registered local player"
            );
        }
        if client_info::ROUTES.contains(&path) {
            let slot = &mut self.slots[index];
            let mut payload = client_info::reply(path, &fields, &slot.tables, at)?;
            self.missions
                .refresh_snapshot(&mut payload["cache"]["replaced"], slot, at)?;
            // Full informational replies can overwrite the login deck before the first edit.
            teaching_support::preview_guest(
                &mut payload["cache"]["replaced"],
                &slot.tables,
                &slot.counters,
                &tutorial_completion::stage(&slot.hot)?,
            )?;
            account::project_banners(&self.config, &mut payload);
            let (payload, next_cache) = slot.cache.prepare(path, &payload);
            self.pending_delivery = Some((index, next_cache));
            return Ok(payload);
        }
        if matches!(
            path,
            "/friend/top" | "/profile/top" | "/follower/list" | "/follower/recommendSupportList"
        ) {
            if path.starts_with("/follower/") && !self.config.business.boosted() {
                let q = number(&fields, "questId")?;
                ensure!(
                    q == quest_catalog::source(q),
                    "welfare support requires boosted economy"
                );
            }
            let mut payload = if path == "/follower/list"
                && let Some(q) = dlc_menu
                && let Some(pack) = self.pack.as_ref()
                && let Some(battle) = pack
                    .dlc
                    .as_ref()
                    .and_then(|lib| lib.battle(q))
                    .filter(|battle| battle.locked())
            {
                let mut payload = client_read_contracts::support_packet(
                    &self.slots[index].tables,
                    json!({}),
                    false,
                    at,
                )?;
                dlc_battle::support_menu(
                    &mut payload,
                    q,
                    battle,
                    &pack.native_rows,
                    self.slots[index].identity.user_id,
                    at,
                )?;
                if pack.dlc.as_ref().is_some_and(|lib| lib.is_corridor(q)) {
                    payload["cache"]["updated"]["userFollower"][0]["expireAt"] = json!(at + 1);
                }
                payload
            } else if let Some((mapped, view)) = self.replay_source_view(index, &fields, at)? {
                let canonical = std::mem::replace(&mut self.slots[index].tables, view);
                let result = social::read(&self.master, &self.slots, index, path, &mapped, at);
                self.slots[index].tables = canonical;
                let mut payload = result?;
                for zone in ["updated", "replaced"] {
                    for wrapper in payload["cache"][zone]
                        .get_mut("npcFollower")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        wrapper["questId"] = fields["questId"].clone();
                    }
                }
                payload
            } else {
                social::read(&self.master, &self.slots, index, path, &fields, at)?
            };
            // Selection validates the source wrapper ID, but the client filters by public quest.
            if let Some(q) = dlc_menu {
                for zone in ["updated", "replaced"] {
                    if let Some(rows) = payload["cache"][zone]
                        .get_mut("npcFollower")
                        .and_then(Value::as_array_mut)
                    {
                        for row in rows {
                            row["questId"] = json!(q);
                        }
                    }
                }
            }
            if path == "/follower/list"
                && fields.get("questId") == Some(&json!(teaching_support::QUEST))
                && fields.get("questPhase") == Some(&json!(1))
            {
                teaching_support::menu(
                    &self.master,
                    &mut self.slots[index],
                    &fields,
                    at,
                    &mut payload,
                )?;
            }
            self.missions.refresh_snapshot(
                &mut payload["cache"]["replaced"],
                &self.slots[index],
                at,
            )?;
            account::project_banners(&self.config, &mut payload);
            let (payload, next_cache) = self.slots[index].cache.prepare_owned(path, payload);
            self.pending_delivery = Some((index, next_cache));
            return Ok(payload);
        }
        let support_selection = if path == "/battle/setup" {
            let key = text(&fields, "idempotencyKey")?;
            ensure!(
                !key.is_empty() && key.len() <= 128,
                "bounded operation key required"
            );
            let operation = format!(
                "a23:operation:{}",
                digest(format!("{path}:{key}").as_bytes())
            );
            if metadata(&self.slots[index].hot, &operation)?.is_some()
                || teaching_support::selected(
                    &fields,
                    &tutorial_completion::stage(&self.slots[index].hot)?,
                )
            {
                None
            } else {
                if let Some((mapped, view)) = self.replay_source_view(index, &fields, at)? {
                    let mapped = self
                        .battle_engine
                        .as_ref()
                        .context("replay engine")?
                        .selected_fields(&self.master, &view, &mapped)?;
                    let canonical = std::mem::replace(&mut self.slots[index].tables, view);
                    let result = battle_support::select(
                        &self.master,
                        &self.slots,
                        index,
                        &mapped,
                        at,
                        self.config.business.boosted(),
                    );
                    self.slots[index].tables = canonical;
                    result?
                } else {
                    let selected = if let Some(engine) = &self.battle_engine {
                        engine.selected_fields(&self.master, &self.slots[index].tables, &fields)?
                    } else {
                        fields.clone()
                    };
                    battle_support::select(
                        &self.master,
                        &self.slots,
                        index,
                        &selected,
                        at,
                        self.config.business.boosted(),
                    )?
                }
            }
        } else {
            None
        };
        let slot = &mut self.slots[index];
        if path == "/battle/resume" {
            let mut resume_fields = fields.clone();
            if let Some(catalog) = self.battle_engine.as_ref().and_then(|e| e.parallel())
                && let Some((_, q)) = catalog.quest(number(&fields, "questId")?)?
            {
                resume_fields.insert("questId".into(), json!(q));
            }
            let coordinate = metadata(
                &slot.hot,
                &battle_control::coordinate_key(number(&fields, "battleId")?),
            )?
            .map(|value| serde_json::from_str::<Value>(&value))
            .transpose()?;
            let mut payload = battle_control::resume(
                &self.master,
                &slot.tables,
                &resume_fields,
                at,
                coordinate.as_ref(),
            )?;
            if let Some(pack) = &self.pack
                && let Some(battle) = payload.pointer_mut("/cache/replaced/battle/0")
                && history_calls::missing(battle)
            {
                pack.restore_calls(battle)?;
            }
            if self.config.language.profile == "zh_CN"
                && payload["response"][0]["fail"]["action"] == "invalid_battle"
            {
                let fail = &mut payload["response"][0]["fail"];
                fail["title"] = json!(crate::byo::label("No active battle"));
                fail["detail"] = json!(crate::byo::label("No battle to resume."));
            }
            if payload["cache"]["replaced"].get("userItem").is_some() {
                account::wallet_projection(&mut payload["cache"]["replaced"])?;
            }
            if let Some((selected, code)) = battle_support::stored_projection(
                &self.master,
                slot,
                number(&fields, "battleId")?,
                at,
            )? {
                battle_support::project(&mut payload, &selected, &code)?;
            }
            teaching_support::project_active(&mut payload, &self.master)?;
            if let Some(catalog) = self.battle_engine.as_ref().and_then(|e| e.parallel()) {
                catalog.project(
                    &mut payload,
                    &slot.tables,
                    &tutorial_completion::stage(&slot.hot)?,
                    slot.identity.user_id as i64,
                    at,
                )?;
            }
            self.battle_names.project(
                &mut payload,
                &self.config,
                &self.master,
                &self.master_sha256,
            )?;
            self.missions
                .refresh_snapshot(&mut payload["cache"]["replaced"], slot, at)?;
            account::project_banners(&self.config, &mut payload);
            let (_, next_cache) = slot.cache.prepare(path, &payload);
            self.pending_delivery = Some((index, next_cache));
            return Ok(payload);
        }
        let is_read = matches!(
            path,
            "/mission/list"
                | "/mission/top"
                | "/login/top"
                | "/home/top"
                | "/present/list"
                | "/present/history"
                | "/friend/top"
                | "/follower/list"
                | "/follower/recommendSupportList"
                | "/profile/top"
                | "/gacha/drawHistory"
                | "/battle/setupScenario"
        );
        let mut success = json!({});
        let gift = path == "/present/receive";
        let mut next = if gift {
            present::working_set(&slot.tables)
        } else {
            slot.tables.clone()
        };
        let mut meta = BTreeMap::new();
        let mut counters = slot.counters.clone();
        if matches!(path, "/login/top" | "/home/top") {
            collection::repair(&mut next)?;
            workshop::restore_exchange_coins(&self.master, &mut next, &mut counters, at)?;
            interlude_gifts::recover_copies(&self.master, &mut next, &mut counters, at)?;
            full_routes::restore_special_privilege(&self.master, &mut next, at)?;
        }
        if matches!(path, "/login/top" | "/home/top" | "/gacha/draw")
            && self.config.business.historical_events
        {
            historical::reconcile(&self.master["_history"], &next, &mut counters);
        }
        let active_pickups = if let Some(catalog) = &self.summon_catalog
            && matches!(path, "/login/top" | "/home/top" | "/gacha/draw")
        {
            catalog.active(&self.master, &next, &mut counters, at)?
        } else {
            vec![]
        };
        let nid;
        let mut replay = false;
        let mut operation_key = None;
        let mut follower_delivery = None;
        if !is_read {
            let key = text(&fields, "idempotencyKey")?;
            ensure!(
                !key.is_empty() && key.len() <= 128,
                "bounded operation key required"
            );
            let kh = format!(
                "a23:operation:{}",
                digest(format!("{path}:{key}").as_bytes())
            );
            let battle_transport_retry = event_party::ROUTES.contains(&path)
                || battle_engine::ROUTES.contains(&path)
                || [
                    "/battle/commandSpell",
                    "/battle/useContinue",
                    "/battle/useContinueItem",
                    "/signup/top",
                    "/tutorial/set",
                    "/tutorial/clear",
                    "/deck/setup",
                    "/gacha/draw",
                    "/mission/receive",
                    "/eventMission/receive",
                ]
                .contains(&path);
            let business: Fields = if path == "/battle/scenario" || path == "/battle/routeSelect" {
                // Native story identity is its decoded business, not per-send transport time/version.
                json!({"questId":number(&fields,"questId")?,"questPhase":number(&fields,"questPhase")?,"routeSelect":array_field(&fields,"routeSelect")?}).as_object().context("native story business")?.clone()
            } else {
                fields
                    .iter()
                    .filter(|(k, _)| {
                        !["authKey", "authCode", "idempotencyKey"].contains(&k.as_str())
                            && !(battle_transport_retry
                                && ["lastAccessTime", "dateVer", "verCode"].contains(&k.as_str()))
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            };
            let rh = digest(&lsg_crypto_codec::json_encode(&json!(business))?);
            if let Some(prior) = metadata(&slot.hot, &kh)? {
                let prior: Value = serde_json::from_str(&prior)?;
                // Receipts written before transport normalization still accept
                // their original signed business without rewriting the ledger.
                let legacy_matches = if battle_transport_retry && prior["request"] != rh {
                    let legacy: Fields = fields
                        .iter()
                        .filter(|(k, _)| {
                            !["authKey", "authCode", "idempotencyKey"].contains(&k.as_str())
                        })
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    prior["request"] == digest(&lsg_crypto_codec::json_encode(&json!(legacy))?)
                } else {
                    false
                };
                ensure!(
                    prior["request"] == rh || legacy_matches,
                    "operation key payload conflict"
                );
                success = prior["success"].clone();
                replay = true;
            }
            operation_key = Some((kh, rh));
        }
        if is_read {
            nid = match path {
                "/battle/setupScenario" => "battle_setup_scenario",
                "/login/top" => "login",
                "/home/top" => "home",
                "/present/list" => "",
                "/present/history" => "userdata",
                "/mission/list" | "/mission/top" => "event_mission_list",
                "/friend/top" => "friend_top",
                "/profile/top" => "profile",
                "/gacha/drawHistory" => "card_statussync",
                _ => "userdata",
            };
            if path == "/present/list" {
                full_routes::exact(&fields, &[], &[])?;
            }
            if path == "/battle/setupScenario" {
                let (q, p, _) = story_engine::Engine::fields(path, &fields)?;
                let key = text(&fields, "idempotencyKey")?;
                ensure!(
                    !key.is_empty() && key.len() <= 128,
                    "bounded scenario preflight key required"
                );
                let stage = tutorial_completion::stage(&slot.hot)?;
                if (1_500_000_000..1_800_000_000).contains(&q)
                    && self
                        .battle_engine
                        .as_ref()
                        .and_then(|e| e.parallel())
                        .is_some()
                {
                    self.battle_engine
                        .as_ref()
                        .context("battle runtime")?
                        .preflight_parallel(
                            self.story_engine.as_ref().context("story runtime")?,
                            &self.master,
                            &next,
                            &stage,
                            (q, p),
                            at,
                        )?;
                } else {
                    self.story_engine
                        .as_ref()
                        .context("configure story runtime")?
                        .admit(&self.master, &next, &stage, (q, p), at)?;
                }
            }
            if path == "/login/top" && !rows(&next, "userSvt")?.is_empty() {
                workshop::bind_master_face(
                    &mut next,
                    &mut counters,
                    &tutorial_completion::stage(&slot.hot)?,
                )?;
                success = periodic::login_language(
                    &self.master,
                    &mut next,
                    &mut counters,
                    at,
                    self.config.language.profile == "zh_CN",
                )?;
            }
        } else if replay {
            nid = account::nid(path)
                .or_else(|_| full_routes::nid(path))
                .or_else(|e| {
                    if path == "/event/resetDataLostBattle" {
                        Ok("reset_data_lost_battle")
                    } else {
                        Err(e)
                    }
                })?;
        } else {
            nid = account::nid(path)
                .or_else(|_| full_routes::nid(path))
                .or_else(|e| {
                    if path == "/event/resetDataLostBattle" {
                        Ok("reset_data_lost_battle")
                    } else {
                        Err(e)
                    }
                })?;
            match path {
                "/userformation/Setup" => {
                    success = full_routes::master_equipment(&self.master, &mut next, &fields, at)?;
                }
                "/commandSpell/use" => {
                    success = full_routes::refuse_command_recovery(&self.master, &fields)?;
                }
                "/event/resetDataLostBattle" => {
                    let model = ort_reset::load(
                        self.config
                            .business
                            .ort_reset_model
                            .as_ref()
                            .context("configure pinned ORT reset model")?,
                    )?;
                    success = ort_reset::reset(
                        &self.master,
                        &mut next,
                        &fields,
                        &tutorial_completion::stage(&slot.hot)?,
                        &model,
                        at,
                    )?;
                }
                "/card/voice" => {
                    full_routes::exact(&fields, &["voicePlayedList"], &[])?;
                    success = servant_voice::apply(&self.master, &mut next, &fields, at)?;
                }
                "/card/lockSync" | "/card/statusSync" => {
                    success = full_routes::lock(&self.master, &mut next, path, &fields, at)?;
                }
                "/follow/assign" => {
                    success = full_routes::follow(&self.master, &mut next, &fields, at)?;
                }
                "/card/combineLimitSpecial" => {
                    success = full_routes::special_ascension(&self.master, &mut next, &fields, at)?;
                }
                "/card/friendshipExceed" => {
                    success = full_routes::bond_cap(&self.master, &mut next, &fields, at)?;
                }
                "/eventDeck/setup" => {
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    let engine = self
                        .battle_engine
                        .as_ref()
                        .context("configure battle runtime")?;
                    if engine
                        .parallel()
                        .map(|c| c.quest(number(&fields, "questId")?))
                        .transpose()?
                        .flatten()
                        .is_some()
                    {
                        success = engine.save_parallel_party(
                            &self.master,
                            &next,
                            &fields,
                            &mut stage,
                            at,
                        )?;
                        meta.insert(
                            tutorial_completion::STAGE.into(),
                            serde_json::to_string(&stage)?,
                        );
                    } else {
                        success = engine.save_chapter_party(
                            &self.master,
                            &mut next,
                            &fields,
                            &stage,
                            at,
                        )?;
                    }
                }
                "/battle/scenario" => {
                    let (q, p, choices) = story_engine::Engine::fields(path, &fields)?;
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    let reset = self
                        .battle_engine
                        .as_ref()
                        .and_then(|e| e.parallel())
                        .is_some_and(|c| c.reset_node(q).is_some());
                    let (after, nxt, result, detail) = if reset {
                        let result = self
                            .battle_engine
                            .as_ref()
                            .context("battle runtime")?
                            .reset_parallel(&next, &mut stage, q, p, &choices, at)?;
                        (
                            next.clone(),
                            counters.clone(),
                            result,
                            json!({"parallel_replay_reset":true}),
                        )
                    } else if self
                        .battle_engine
                        .as_ref()
                        .and_then(|e| e.parallel())
                        .map(|c| c.quest(q))
                        .transpose()?
                        .flatten()
                        .is_some()
                    {
                        let (result, detail) = self
                            .battle_engine
                            .as_ref()
                            .context("battle runtime")?
                            .scenario_parallel(
                                self.story_engine.as_ref().context("story runtime")?,
                                &self.master,
                                &mut next,
                                &mut counters,
                                &mut stage,
                                story_engine::Completion {
                                    key: (q, p),
                                    choices: &choices,
                                    at,
                                },
                            )?;
                        (next.clone(), counters.clone(), result, detail)
                    } else {
                        self.story_engine
                            .as_ref()
                            .context("configure story runtime")?
                            .complete(
                                &self.master,
                                &next,
                                &counters,
                                &stage,
                                story_engine::Completion {
                                    key: (q, p),
                                    choices: &choices,
                                    at,
                                },
                            )?
                    };
                    next = after;
                    counters = nxt;
                    success = result;
                    let (kh, _) = operation_key
                        .as_ref()
                        .context("scenario operation identity")?;
                    meta.insert(format!("{kh}:story"), serde_json::to_string(&detail)?);
                    meta.insert(
                        tutorial_completion::STAGE.into(),
                        serde_json::to_string(&stage)?,
                    );
                }
                "/battle/routeSelect" => {
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    if self
                        .battle_engine
                        .as_ref()
                        .and_then(|e| e.parallel())
                        .map(|c| c.quest(number(&fields, "questId")?))
                        .transpose()?
                        .flatten()
                        .is_some()
                    {
                        self.battle_engine
                            .as_ref()
                            .context("battle runtime")?
                            .route_parallel(&self.master, &next, &fields, &mut stage, at)?;
                    } else {
                        story_routes::http(&self.master, &mut next, &fields, &stage)?;
                    }
                    meta.insert(
                        tutorial_completion::STAGE.into(),
                        serde_json::to_string(&stage)?,
                    );
                }
                "/battle/result" => {
                    ensure!(
                        fields.keys().all(|k| [
                            "result",
                            "userId",
                            "authKey",
                            "appVer",
                            "dateVer",
                            "lastAccessTime",
                            "verCode",
                            "idempotencyKey",
                            "dataVer",
                            "authCode"
                        ]
                        .contains(&k.as_str())),
                        "native result field set differs"
                    );
                    let report = if let Some(id) = retirement {
                        json!({"battleId":id,"battleResult":3,"action":""})
                    } else {
                        lsg_crypto_codec::battle::decode_result(text(&fields, "result")?)?
                    };
                    let battle = rows(&next, "battle")?
                        .first()
                        .context("active battle required")?;
                    let (binding, pin) = command_spells::setup_binding(battle)?;
                    ensure!(
                        metadata(&slot.hot, &binding)?.as_deref() == Some(pin.as_str()),
                        "frozen result setup binding missing or changed"
                    );
                    let engine = self
                        .battle_engine
                        .as_ref()
                        .context("configure battle runtime")?;
                    if report["battleResult"] == 1 {
                        let key = format!("a23:battle:{}:rewards", battle["id"]);
                        let receipt: Value = serde_json::from_str(
                            &metadata(&slot.hot, &key)?
                                .context("frozen victory rewards missing")?,
                        )?;
                        let settlement = battle_engine::Settlement {
                            report: &report,
                            receipt: &receipt,
                            at,
                        };
                        success = if receipt["domain"] == "teaching"
                            && receipt["parallel_replay_rewards"] != true
                        {
                            let mut stage = tutorial_completion::stage(&slot.hot)?;
                            let success = engine.win_teaching(
                                &self.master,
                                &mut next,
                                &mut counters,
                                &mut stage,
                                settlement,
                            )?;
                            meta.insert(
                                tutorial_completion::STAGE.into(),
                                serde_json::to_string(&stage)?,
                            );
                            success
                        } else {
                            let mut stage = tutorial_completion::stage(&slot.hot)?;
                            if stage
                                .get("active_parallel_replay")
                                .is_some_and(|v| !v.is_null())
                            {
                                let success = engine.finish_parallel(
                                    &self.master,
                                    &mut next,
                                    &mut counters,
                                    &mut stage,
                                    settlement,
                                )?;
                                meta.insert(
                                    tutorial_completion::STAGE.into(),
                                    serde_json::to_string(&stage)?,
                                );
                                success
                            } else {
                                engine.win(&self.master, &mut next, &mut counters, settlement)?
                            }
                        };
                        ensure!(
                            record_daily_victory(
                                &mut counters,
                                slot.identity.user_id,
                                at,
                                text(&fields, "idempotencyKey")?
                            )?,
                            "battle daily receipt already recorded"
                        );
                        let announces = self.missions.auto_daily(
                            &self.master,
                            &mut next,
                            &mut counters,
                            at,
                            battle_engine::frozen_boosted(&receipt)?,
                        )?;
                        self.missions.project_into(&mut next, &counters, at)?;
                        periodic::weekly_project(&mut next, &counters, at)?;
                        if announces.as_array().is_some_and(|v| !v.is_empty()) {
                            success["eventMissionAnnounce"] = announces;
                        }
                    } else {
                        let q = battle["questId"]
                            .as_i64()
                            .context("negative result quest")?;
                        let p = battle["questPhase"]
                            .as_i64()
                            .context("negative result phase")?;
                        let receipt: Value =
                            metadata(&slot.hot, &format!("a23:battle:{}:rewards", battle["id"]))?
                                .map(|s| serde_json::from_str(&s))
                                .transpose()?
                                .unwrap_or(Value::Null);
                        let settlement = battle_engine::Settlement {
                            report: &report,
                            receipt: &receipt,
                            at,
                        };
                        let mut stage = tutorial_completion::stage(&slot.hot)?;
                        if stage
                            .get("active_parallel_replay")
                            .is_some_and(|v| !v.is_null())
                        {
                            success = engine.finish_parallel(
                                &self.master,
                                &mut next,
                                &mut counters,
                                &mut stage,
                                settlement,
                            )?;
                            meta.insert(
                                tutorial_completion::STAGE.into(),
                                serde_json::to_string(&stage)?,
                            );
                        } else {
                            success = engine.retire(&self.master, &mut next, settlement)?;
                        }
                        if battle_engine::Engine::teaching_key(q, p) && stage["completed"] == false
                        {
                            if let Some(fields) = stage.as_object_mut() {
                                fields.remove("active_ap_quote");
                                fields.remove("active_economy");
                            }
                            meta.insert(
                                tutorial_completion::STAGE.into(),
                                serde_json::to_string(&stage)?,
                            );
                        }
                    }
                }
                "/battle/setup" => {
                    if self.master["mstQuest"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|r| {
                            r["id"] == number(&fields, "questId").unwrap_or(0)
                                && (r["type"] == 2
                                    || r["type"] == 1
                                        && !(number(&fields, "questPhase").ok() == Some(1)
                                            && (1000000..=1000003).contains(
                                                &number(&fields, "questId").unwrap_or(0),
                                            )))
                        })
                    {
                        ensure!(
                            tutorial_completion::stage(&slot.hot)?["completed"] == true,
                            "ordinary battle requires completed tutorial"
                        );
                    }
                    let mut seed;
                    loop {
                        seed = economy_rules::random_below(i32::MAX as u64)? as i64 + 1;
                        if !counters.contains_key(&format!("tutorial:seed:{seed}")) {
                            break;
                        }
                    }
                    let engine = self
                        .battle_engine
                        .as_ref()
                        .context("configure battle runtime")?;
                    let request = battle_engine::Setup {
                        fields: &fields,
                        at,
                        seed,
                        selection: support_selection.as_ref(),
                    };
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    let key = (number(&fields, "questId")?, number(&fields, "questPhase")?);
                    tutorial_completion::repair_phone_intro(&slot.hot, &next, &mut stage, key)?;
                    if battle_engine::Engine::teaching_key(key.0, key.1)
                        && stage["completed"] == false
                    {
                        meta.extend(engine.setup_teaching(
                            &self.master,
                            &mut next,
                            &mut counters,
                            &mut stage,
                            request,
                        )?);
                        meta.insert(
                            tutorial_completion::STAGE.into(),
                            serde_json::to_string(&stage)?,
                        );
                    } else {
                        if engine
                            .parallel()
                            .map(|c| c.quest(number(&fields, "questId")?))
                            .transpose()?
                            .flatten()
                            .is_some()
                        {
                            meta.extend(engine.setup_parallel(
                                &self.master,
                                &mut next,
                                &mut counters,
                                &mut stage,
                                request,
                            )?);
                            meta.insert(
                                tutorial_completion::STAGE.into(),
                                serde_json::to_string(&stage)?,
                            );
                        } else {
                            meta.extend(engine.setup(
                                &self.master,
                                &mut next,
                                &mut counters,
                                request,
                            )?);
                        }
                    }
                    if let Some(selection) = support_selection.as_ref() {
                        let battle = &next["battle"][0];
                        let id = battle["id"].as_i64().context("support battle ID")?;
                        follower_delivery = battle_support::projection(
                            &self.master,
                            &json!({"selection":selection,"battle":battle}),
                            at,
                        )?;
                        meta.insert(
                            battle_support::key(id),
                            battle_support::pack(selection, battle)?,
                        );
                        let (operation, _) =
                            operation_key.as_ref().context("setup operation identity")?;
                        meta.insert(format!("{operation}:support"), id.to_string());
                    }
                }
                "/battle/useContinue" | "/battle/useContinueItem" | "/battle/commandSpell" => {
                    let battle = rows(&next, "battle")?
                        .first()
                        .context("active continuation battle required")?;
                    let (binding, pin) = command_spells::setup_binding(battle)?;
                    ensure!(
                        metadata(&slot.hot, &binding)?.as_deref() == Some(pin.as_str()),
                        "frozen continuation setup binding missing or changed"
                    );
                    let receipt =
                        metadata(&slot.hot, &format!("a23:battle:{}:rewards", battle["id"]))?
                            .map(|v| serde_json::from_str::<Value>(&v))
                            .transpose()?;
                    let boosted = if let Some(receipt) = receipt {
                        battle_engine::frozen_boosted(&receipt)?
                    } else {
                        ensure!(
                            path == "/battle/commandSpell",
                            "frozen continuation economy missing"
                        );
                        self.config.business.boosted()
                    };
                    battle_continue::plan(
                        &self.master,
                        &mut next,
                        &mut counters,
                        battle_continue::Request {
                            path,
                            fields: &fields,
                            at,
                            boosted,
                            spells: self.command_spells.as_ref(),
                        },
                    )?;
                }
                "/account/regist" => {
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    stage["registered"] = json!(true);
                    meta.insert(
                        tutorial_completion::STAGE.into(),
                        serde_json::to_string(&stage)?,
                    );
                    meta.insert(
                        "a23:registration-key".into(),
                        digest(text(&fields, "idempotencyKey")?.as_bytes()),
                    );
                    account::normalize_capacity(&self.master, &mut next)?;
                    success = native_packet::registration(
                        slot.identity.user_id,
                        &slot.identity.auth_key,
                        &slot.identity.secret_key,
                        at,
                    )?["response"][0]["success"]
                        .clone();
                }
                "/signup/top" => {
                    account::signup(&self.master, &mut next, at)?;
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    stage["signed_up"] = json!(true);
                    meta.insert(
                        tutorial_completion::STAGE.into(),
                        serde_json::to_string(&stage)?,
                    );
                }
                "/continue/prepare" => {
                    let password = text(&fields, "continuePass")?;
                    validate_password(password)?;
                    let mut identity = slot.identity.clone();
                    identity.salt = random_key()?;
                    identity.password_hash = password_hash(&identity.salt, password);
                    meta.insert("a23:identity".into(), serde_json::to_string(&identity)?);
                    next["userContinue"] = transfer_contracts::prepared_rows(
                        identity.user_id,
                        next["userGame"][0]["friendCode"]
                            .as_str()
                            .context("transfer public code")?,
                        at,
                    )?;
                }
                "/present/receive" => {
                    let mut snapshots = BTreeMap::new();
                    let ids = array_field(&fields, "presentIds")?;
                    ensure!(ids.len() <= 100, "present batch outside limit");
                    for value in ids {
                        let id = value.as_i64().context("present id")?;
                        if let Some(data) = metadata(&slot.hot, &format!("corridor:gift:{id}"))? {
                            snapshots.insert(id, serde_json::from_str(&data)?);
                        }
                    }
                    success = present::receive_mode(
                        &self.master,
                        &mut next,
                        &fields,
                        &mut counters,
                        at,
                        None,
                        &snapshots,
                    )?;
                    for id in snapshots.keys() {
                        if !rows(&next, "userPresentBox")?
                            .iter()
                            .any(|v| v["presentId"] == *id)
                        {
                            meta.insert(format!("corridor:gift:{id}"), "null".into());
                        }
                    }
                }
                "/storage/takein" | "/storage/takeout" => {
                    success = inventory::transfer(&self.master, &mut next, path, &fields)?;
                }
                "/shop/sellSvt" => {
                    success = inventory::sell(&self.master, &mut next, &fields, at)?;
                }
                "/svtEquip/combine" => {
                    success = craft::combine(
                        &self.master,
                        &mut next,
                        &fields,
                        economy_rules::Economy::parse(&self.config.business.economy)?,
                        at,
                        economy_rules::random_below(1000)?,
                    )?;
                }
                "/card/combineLimit" => {
                    success = progression::ascend(&self.master, &mut next, &fields, at)?;
                }
                "/card/combineSkill" => {
                    success = progression::skill(&self.master, &mut next, &fields, at)?;
                }
                "/card/combineExceed" => {
                    success = progression::grail(&self.master, &mut next, &fields, at)?;
                }
                "/tutorial/set" | "/tutorial/clear" | "/tutorial/progress" => {
                    let flag = if path == "/tutorial/clear" {
                        102
                    } else {
                        number(&fields, "flagId")?
                    };
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    if flag == 102 {
                        tutorial_completion::complete(&mut next, &counters, &mut stage)?;
                        meta.insert(
                            tutorial_completion::STAGE.into(),
                            serde_json::to_string(&stage)?,
                        );
                    } else {
                        if flag == 101 && stage["completed"] == false {
                            ensure!(
                                counters.get("tutorial:gacha101:draws") == Some(&1),
                                "actual tutorial summon must precede flag101"
                            );
                        }
                        account::edit(&self.master, &mut next, path, &fields, at)?;
                    }
                }
                "/deck/setup" => {
                    let mut stage = tutorial_completion::stage(&slot.hot)?;
                    if stage["completed"] == false {
                        ensure!(
                            stage["signed_up"] == true
                                && counters.get("tutorial:gacha101:draws") == Some(&1)
                                && next["userGame"][0]["tutorial1"]
                                    .as_i64()
                                    .is_some_and(|f| f & 2 != 0),
                            "actual summon and flag101 required before teaching formation"
                        );
                    }
                    account::edit(&self.master, &mut next, path, &fields, at)?;
                    if stage["completed"] == false {
                        stage["teaching_deck_saved"] = json!(true);
                        meta.insert(
                            tutorial_completion::STAGE.into(),
                            serde_json::to_string(&stage)?,
                        );
                    }
                }
                "/gacha/draw" => {
                    let catalog = self
                        .summon_catalog
                        .as_ref()
                        .context("configure summon catalogue")?;
                    let gid = number(&fields, "gachaId")?;
                    if gid == 1 {
                        success = friend_gacha::draw(
                            &self.master,
                            catalog,
                            &mut next,
                            &mut counters,
                            &fields,
                            at,
                            &mut economy_rules::random_below,
                        )?;
                    } else if gid == 101 {
                        success = tutorial_gacha::draw(
                            &self.master,
                            catalog,
                            &mut next,
                            &mut counters,
                            &fields,
                            at,
                            &mut economy_rules::random_below,
                        )?;
                    } else {
                        ensure!(
                            active_pickups.contains(&gid) || gid == 21001,
                            "pool not active in account catalogue"
                        );
                        let story_pool = if gid == 21001 {
                            let (pool, adjusts) = catalog.story_pool(&next)?;
                            let mut requested = array_field(&fields, "storyAdjustIds")?
                                .iter()
                                .map(|v| v.as_i64().context("story adjust identity"))
                                .collect::<Result<Vec<_>>>()?;
                            requested.sort();
                            ensure!(
                                requested == adjusts,
                                "story adjustment selection differs from account progress"
                            );
                            Some(pool)
                        } else {
                            None
                        };
                        let pool = story_pool
                            .as_ref()
                            .or_else(|| catalog.pools.iter().find(|p| p.gacha_id == gid))
                            .context("pickup pool not configured")?;
                        gacha::initialize(&self.master, &mut next, &mut counters, pool)?;
                        success = gacha::draw(
                            &self.master,
                            &mut next,
                            &mut counters,
                            pool,
                            &fields,
                            (
                                economy_rules::Economy::parse(&self.config.business.economy)?,
                                at,
                            ),
                            #[cfg(test)]
                            &mut draw_fixture::ticket,
                            #[cfg(not(test))]
                            &mut economy_rules::random_below,
                        )?;
                    }
                }
                "/card/combineAppendPassiveSkill" => {
                    success = append::combine(&self.master, &mut next, &fields, at)?;
                }
                "/card/combineTd" => {
                    success = treasure::combine(&self.master, &mut next, &fields, at)?;
                }
                "/card/commandCardExceed" => {
                    success = commands::footprint(&self.master, &mut next, &fields, at)?;
                }
                "/commandCode/unlock" | "/commandCode/attach" | "/commandCode/detach" => {
                    success = commands::code(&self.master, &mut next, path, &fields, at)?;
                }
                "/classBoard/releaseSquare" | "/classBoard/releaseLock" => {
                    success = class_board::release(&self.master, &mut next, path, &fields, at)?;
                }
                "/grand/SetupSvt" | "/grand/SetupSvtEquip" => {
                    success = grand::setup(&self.master, &mut next, path, &fields, at)?;
                }
                "/card/combineCostume" => {
                    success = costume::combine(&self.master, &mut next, &fields, at)?;
                }
                "/card/exchangeAppendPassiveSkill" => {
                    success = append::exchange(&self.master, &mut next, &fields, at)?;
                }
                "/card/combine" => {
                    success = training::combine(
                        &self.master,
                        &mut next,
                        &fields,
                        economy_rules::Economy::parse(&self.config.business.economy)?,
                        at,
                        economy_rules::random_below(1000)?,
                    )?;
                }
                "/shop/purchase" | "/shop/resetPurchaseNum" | "/coinRoom/put" => {
                    if path == "/shop/purchase" && number(&fields, "id").ok() == Some(13000000) {
                        ap::execute(&mut next, path, &fields, at, ap::interval(&self.master)?)?;
                    } else {
                        let master = self.workshop_master.as_ref().unwrap_or(&self.master);
                        success = if path == "/shop/purchase" {
                            workshop::purchase(master, &mut next, &mut counters, &fields, at)?
                        } else if path == "/coinRoom/put" {
                            workshop::coin_room(master, &mut next, &mut counters, &fields, at)?
                        } else {
                            workshop::reset(master, &mut next, &mut counters, &fields, at)?
                        };
                    }
                }
                "/item/recover" | "/shop/purchaseByStone" => {
                    ap::execute(&mut next, path, &fields, at, ap::interval(&self.master)?)?;
                }
                "/mission/receive" | "/eventMission/receive" => {
                    let ids = array_field(&fields, "missionIds")?
                        .iter()
                        .map(|v| v.as_i64().context("mission id"))
                        .collect::<Result<Vec<_>>>()?;
                    success = self.missions.receive(
                        &self.master,
                        &mut next,
                        &mut counters,
                        at,
                        &ids,
                        self.config.business.boosted(),
                    )?;
                }
                _ => account::edit(&self.master, &mut next, path, &fields, at)?,
            }
        }
        if matches!(path, "/home/top" | "/login/top") {
            let announces = self.missions.auto_daily(
                &self.master,
                &mut next,
                &mut counters,
                at,
                self.config.business.boosted(),
            )?;
            if announces.as_array().is_some_and(|a| !a.is_empty()) {
                success["eventMissionAnnounce"] = announces;
            }
            if path == "/login/top" {
                success = account::login_success(&next, success);
            }
        }
        if path == "/battle/result" {
            if let Some(id) = success["battleId"].as_i64() {
                follower_delivery = battle_support::stored_projection(&self.master, slot, id, at)?;
            }
        } else if path == "/battle/setup" && replay {
            let (operation, _) = operation_key.as_ref().context("setup replay identity")?;
            if let Some(id) = metadata(&slot.hot, &format!("{operation}:support"))? {
                follower_delivery =
                    battle_support::stored_projection(&self.master, slot, id.parse()?, at)?;
            }
        }
        if !replay && (next["userItem"] != slot.tables["userItem"] || path == "/login/top") {
            account::sync_mana(&mut next, at)?;
        }
        if !replay
            && matches!(path, "/battle/setup" | "/battle/scenario")
            && self.config.business.historical_events
            && let Some(family) = historical::family(&self.master, number(&fields, "questId")?)
        {
            historical::activate(family, &mut counters)?;
        }
        if !replay
            && self.config.business.historical_events
            && matches!(path, "/battle/result" | "/battle/scenario")
            && next["userQuest"] != slot.tables["userQuest"]
        {
            let quest = if path == "/battle/scenario" {
                Some(number(&fields, "questId")?)
            } else {
                slot.tables["battle"][0]["questId"].as_i64()
            };
            if let Some(id) = quest {
                historical::settle(&self.master, id, &next, &mut counters);
            }
        }
        let mut started_replay = false;
        if !replay
            && (matches!(path, "/login/top" | "/home/top")
                || (matches!(path, "/battle/result" | "/battle/scenario")
                    && next["userQuest"] != slot.tables["userQuest"]))
            && let Some(catalog) = self.battle_engine.as_ref().and_then(|e| e.parallel())
        {
            // A chapter clear may have proposed a newer stage in this transaction.
            let mut stage = match meta.get(tutorial_completion::STAGE) {
                Some(value) => serde_json::from_str(value)?,
                None => tutorial_completion::stage(&slot.hot)?,
            };
            started_replay =
                catalog.start_missing(&next, &mut stage, slot.identity.user_id as i64, at)?;
            if started_replay {
                meta.insert(
                    tutorial_completion::STAGE.into(),
                    serde_json::to_string(&stage)?,
                );
            }
        }
        native_packet::validate_success(&success)?;
        let mut changed = Map::new();
        trace.mark("business-complete");
        let mut migrate_expansion = false;
        if !replay
            && let Some(pack) = &self.pack
            && let Some(binding) =
                pack::expansion::dependency(&pack.identity["story_expansion"], &next)?
            && metadata(&slot.hot, pack::expansion::REQUIRED)?.is_none()
            && (!is_read || path == "/login/top")
        {
            meta.insert(pack::expansion::REQUIRED.into(), binding);
            migrate_expansion = true;
        }
        if (!is_read
            || started_replay
            || migrate_expansion
            || next != slot.tables
            || counters != slot.counters)
            && !replay
        {
            for (name, value) in next.as_object().context("account tables")? {
                if slot.tables.get(name) != Some(value) {
                    changed.insert(name.clone(), value.clone());
                }
            }
            if let Some((kh, rh)) = operation_key {
                meta.insert(
                    kh,
                    serde_json::to_string(&json!({"request":rh,"success":success}))?,
                );
            }
            let rev = revision(&slot.hot)?;
            let mut event = json!({"kind":"business.operation","path":path,"tables":changed.keys().collect::<Vec<_>>(),"at":at});
            if path == "/battle/result" {
                event["native_battle"] = json!({"battle_id":success["battleId"],"result":success["battleResult"],"victory_rewards_granted":success["battleResult"]==1});
            } else if path == "/battle/scenario" {
                event["native_scenario"] = json!({"quest_id":number(&fields,"questId")?,"phase":number(&fields,"questPhase")?,"battle_created":false,"completed":true});
            } else if [
                "/battle/commandSpell",
                "/battle/useContinue",
                "/battle/useContinueItem",
            ]
            .contains(&path)
            {
                event["native_battle"] = json!({"battle_id":number(&fields,"battleId")?,"control":path,"victory_rewards_granted":false});
            }
            if path == "/present/receive" {
                event["native_present"] = present_history::event(&slot.tables, &next, &fields)?;
            }
            if path == "/gacha/draw" {
                let awards: Vec<_> = success["gachaInfos"]
                    .as_array()
                    .context("draw awards")?
                    .iter()
                    .map(|r| json!({"type":r["type"],"objectId":r["objectId"],"num":r["num"]}))
                    .collect();
                event["native_draw"] = json!({"gachaId":number(&fields,"gachaId")?,"success":{"gachaInfos":awards,"gachaExtraGifts":success["gachaExtraGifts"]}});
            }
            lsg_store::commit_operation(&mut slot.hot, rev, &changed, &meta, &counters, &event)?;
            if gift {
                for key in changed.keys() {
                    slot.tables[key] = next[key].take();
                }
            } else {
                slot.tables = next.take();
            }
            slot.counters = counters;
            if let Some(id) = meta.get("a23:identity") {
                slot.identity = serde_json::from_str(id)?;
            }
            lsg_store::flush_audit(&mut slot.hot, &mut slot.cold)?;
        }
        drop(next);
        trace.mark("durable-commit-complete");
        let mut projection = if matches!(path, "/login/top" | "/home/top") {
            let mut view = self.missions.project(&slot.tables, &slot.counters, at)?;
            if let Some(pack) = &self.pack {
                story_engine::project_raid_rows(&mut view, &pack.raid_cache)?;
            } else if let Some(engine) = &self.story_engine {
                engine.project_raid_cache(&mut view)?;
            }
            view
        } else if matches!(path, "/mission/list" | "/mission/top") {
            let mut projected = self.missions.project(&slot.tables, &slot.counters, at)?;
            periodic::weekly_project(&mut projected, &slot.counters, at)?;
            json!({"userEventMission":projected["userEventMission"],"userEventMissionConditionDetail":projected["userEventMissionConditionDetail"],"userEventMissionFix":projected["userEventMissionFix"]})
        } else if path == "/gacha/drawHistory" {
            let gid = number(&fields, "gachaId")?;
            ensure!(gid > 0, "history pool identity");
            json!({"userGachaDrawHistory":history::draws(&self.master,&slot.cold,slot.identity.user_id as i64,gid)?})
        } else if matches!(path, "/present/list" | "/battle/setupScenario") || replay {
            let mut snapshot = slot.tables.clone();
            self.missions.refresh_snapshot(&mut snapshot, slot, at)?;
            snapshot
        } else if is_read {
            json!({})
        } else {
            Value::Object(changed)
        };
        if matches!(path, "/login/top" | "/home/top") {
            periodic::weekly_project(&mut projection, &slot.counters, at)?;
            account::wallet_projection(&mut projection)?;
            projection["mstBanner"] = account::banners(&self.config);
            if let Some(lib) = self.pack.as_ref().and_then(|p| p.dlc.as_ref()) {
                projection["userQuest"] = dlc_quests(lib, slot.identity.user_id, &projection, at)?;
            }
        }
        if matches!(path, "/mission/receive" | "/eventMission/receive") {
            let mut current = self.missions.project(&slot.tables, &slot.counters, at)?;
            periodic::weekly_project(&mut current, &slot.counters, at)?;
            for table in [
                "userEventMission",
                "userEventMissionConditionDetail",
                "userEventMissionFix",
            ] {
                projection[table] = current[table].clone();
            }
        }
        if !is_read
            && !story_engine::ROUTES.contains(&path)
            && !story_routes::ROUTES.contains(&path)
            && (projection.get("userGame").is_some() || projection.get("userItem").is_some())
        {
            let mut wallet =
                json!({"userGame":slot.tables["userGame"],"userItem":slot.tables["userItem"]});
            account::wallet_projection(&mut wallet)?;
            projection["userGame"] = wallet["userGame"].clone();
        }
        if self.config.business.boosted() && !active_pickups.is_empty() {
            let mut progress_view = json!({"userGame":slot.tables["userGame"],"userGacha":slot.tables["userGacha"],"userGachaExtraCount":slot.tables["userGachaExtraCount"],"userGachaPickupCollateral":slot.tables["userGachaPickupCollateral"]});
            economy_rules::project_pickup_progress(
                &self.master,
                &mut progress_view,
                &active_pickups,
                slot.counters
                    .get("global_pickup_pity")
                    .copied()
                    .unwrap_or(0),
            )?;
            for table in [
                "userGacha",
                "userGachaExtraCount",
                "userGachaPickupCollateral",
            ] {
                projection[table] = progress_view[table].clone();
            }
        }
        if story_engine::ROUTES.contains(&path) || story_routes::ROUTES.contains(&path) {
            for game in projection
                .get_mut("userGame")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(game) = game.as_object_mut() {
                    game.remove("syntheticTestAccount");
                    game.remove("derivedTestAccount");
                }
            }
        }
        if path == "/account/regist" {
            projection = json!({});
        }
        if path == "/present/history" {
            full_routes::exact(&fields, &[], &[])?;
            projection = json!({"userPresentHistory":present_history::read(&slot.cold, slot.identity.user_id as i64)?});
        }
        if matches!(
            path,
            "/deck/setup" | "/login/top" | "/home/top" | "/tutorial/set" | "/gacha/draw"
        ) || projection.get("userDeck").is_some()
        {
            teaching_support::preview_guest(
                &mut projection,
                &slot.tables,
                &slot.counters,
                &tutorial_completion::stage(&slot.hot)?,
            )?;
        }
        if self.config.language.profile == "zh_CN" {
            for table in ["userPresentBox", "userPresentHistory"] {
                if let Some(rows) = projection.get_mut(table).and_then(Value::as_array_mut) {
                    for row in rows {
                        if row["message"] == "Story reward"
                            || row["message"] == crate::byo::label("Story reward")
                        {
                            row["message"] = json!(crate::byo::alternate("Story reward"));
                        }
                    }
                }
            }
        }
        let mut payload =
            native_packet::packet((!nid.is_empty()).then_some(nid), success, projection, at)?;
        if let Some(catalog) = self.battle_engine.as_ref().and_then(|e| e.parallel()) {
            catalog.project(
                &mut payload,
                &slot.tables,
                &tutorial_completion::stage(&slot.hot)?,
                slot.identity.user_id as i64,
                at,
            )?;
        }
        account::project_banners(&self.config, &mut payload);
        let (mut payload, next_cache) = slot.cache.prepare_owned(path, payload);
        if path == "/eventDeck/setup"
            && let Some(row) = event_party::history::editor_row(
                &self.master,
                &slot.tables,
                number(&fields, "questId")?,
                number(&fields, "phase")?,
            )
        {
            let cache = &mut payload["cache"];
            let zone = if cache["replaced"].get("userEventDeck").is_some() {
                "replaced"
            } else {
                "updated"
            };
            if cache[zone].get("userEventDeck").is_none() {
                cache[zone]["userEventDeck"] = json!([]);
            }
            let entries = cache[zone]["userEventDeck"]
                .as_array_mut()
                .context("event editor rows")?;
            entries.retain(|r| r["eventId"] != 0 || r["deckNo"] != 1);
            entries.push(row);
        }
        teaching_support::project_active(&mut payload, &self.master)?;
        self.battle_names.project(
            &mut payload,
            &self.config,
            &self.master,
            &self.master_sha256,
        )?;
        if let Some((selected, code)) = follower_delivery {
            battle_support::project(&mut payload, &selected, &code)?;
        }
        if matches!(path, "/login/top" | "/account/regist") {
            self.title_slot = Some(index);
            // A cache write failure must not turn a committed login into an error.
            let _ = transfer_contracts::remember_title(
                &self.config.runtime.cache,
                self.slots[index].identity.user_id,
            );
        }
        self.pending_delivery = Some((index, next_cache));
        trace.mark("delivery-cache-complete");
        Ok(payload)
    }

    pub fn check_bootstrap(&mut self) -> Result<()> {
        let value = self.gamedata(&Fields::new(), stamp()?)?;
        let wire = value["response"][0]["success"]["master"]
            .as_str()
            .context("missing encoded master")?;
        let plain = lsg_crypto_codec::decode_master(wire.as_bytes())?;
        ensure!(!plain.is_empty(), "empty bootstrap");
        Ok(())
    }
    fn gamedata(&mut self, fields: &Fields, at: i64) -> Result<Value> {
        self.gamedata_reply(fields, at, None)
    }
    fn gamedata_reply(
        &mut self,
        fields: &Fields,
        at: i64,
        authenticated: Option<usize>,
    ) -> Result<Value> {
        let mut packet: Value = match &self.config.business.bootstrap {
            Some(template) => serde_json::from_slice(&std::fs::read(template)?)?,
            None => {
                json!({"response":[{"nid":"gamedata_top","resCode":"00","success":{"dataVer":1}}],"cache":{}})
            }
        };
        let projection = if let Some(p) = &self.managed_projection {
            p.clone()
        } else if let Some(p) = &self.pack {
            Arc::new(lsg_assets_master::Projection::identity_only(
                p.identity.clone(),
            ))
        } else {
            Arc::new(lsg_assets_master::Projection::load(
                &self.config.language.profile,
                &self.master_sha256,
                &self.config.language.patch,
                &self.config.language.glossary,
            )?)
        };
        let success = &mut packet["response"][0]["success"];
        if let Some(view) = success.get_mut("webview") {
            localize_webview(view, &self.config.network.webview_origin)?;
        }
        let original = success["dataVer"]
            .as_u64()
            .context("bootstrap data version")?;
        let mut data_version = projection.data_version(original)?
            + if self.config.business.economy == "private_boosted" {
                30_000_005
            } else if self.config.business.boosted() {
                20_000_005
            } else {
                0
            };
        let mut exchanges = BTreeSet::new();
        let history = self.pack.as_ref().and_then(|p| p.history.as_ref());
        let catalog_view = if self.summon_catalog.is_some() || history.is_some() {
            let fallback = self.active_slot.or_else(|| {
                if authenticated.is_some() || self.title_slot.is_some() {
                    return None;
                }
                transfer_contracts::restored_title(
                    &self.config.runtime.cache,
                    self.slots.iter().map(|s| {
                        (
                            s.identity.user_id,
                            s.tables["userLogin"][0]["lastLoginAt"]
                                .as_i64()
                                .unwrap_or(0),
                        )
                    }),
                )
            });
            let index = transfer_contracts::catalog_slot(authenticated, self.title_slot, fallback);
            // Before first registration, project the first account's empty view
            // without creating an account or advancing any durable counter.
            let empty = json!({"userGame":[{"userId":1}],"userQuest":[]});
            let (scope, tables, mut counts, stage) = if let Some(slot) = self.slots.get(index) {
                (
                    slot.identity.user_id,
                    &slot.tables,
                    slot.counters.clone(),
                    tutorial_completion::stage(&slot.hot)?,
                )
            } else {
                ensure!(
                    self.slots.is_empty() && authenticated.is_none(),
                    "unknown title slot"
                );
                (
                    1,
                    &empty,
                    BTreeMap::new(),
                    tutorial_completion::blank_stage(),
                )
            };
            if let Some(history) = history {
                historical::reconcile(history, tables, &mut counts);
                exchanges = workshop::open_events(history, &counts);
            }
            if let Some(catalog) = &self.summon_catalog {
                let mut active = catalog.active(&self.master, tables, &mut counts, at)?;
                tutorial_gacha::include_pending(&mut active, &stage, tables, &counts);
                let weekly = catalog.weekly(scope as i64, at, &mut counts)?;
                Some((active, weekly, scope))
            } else {
                None
            }
        } else {
            None
        };
        let quest_view = self
            .story_engine
            .as_ref()
            .and_then(story_engine::Engine::client_projection);
        // Map decorations changed without a source master update.
        // Retire the pre-update wire cache even when the upstream dataVer is unchanged.
        let mut identity = json!({"source":self.master_sha256,"projection":projection.identity,"economy":self.config.business.economy,"business_projection":"prism-login-original-coins-v10-native-chapter-maps","quest_view":quest_view.map(quest_view::Plan::identity).or_else(||self.pack.as_ref()?.quest.as_deref()),"day":mission::day_start(at),"week":periodic::week_start(at),"summon_catalog":catalog_view});
        std::fs::create_dir_all(&self.config.runtime.cache)?;
        let mut db = Connection::open(self.config.runtime.cache.join("versions.sqlite"))?;
        let alternate_guide = exchanges.contains(&workshop::ExchangeWindow::GUIDE_EVENT)
            && crate::asset_routes::use_alternate_guide(
                &self.config,
                workshop::ExchangeWindow::ORIGINAL,
                workshop::ExchangeWindow::ALTERNATE,
            );
        if let Some(data) = self.pack.as_ref().and_then(|p| p.history.as_ref()) {
            if alternate_guide {
                identity["alternate_exchange_guide"] = json!(true);
            }
            identity["exchange_events"] = json!(exchanges);
            identity["history_v7"] = json!(digest(&lsg_crypto_codec::json_encode(data)?));
        }
        if let Some(lib) = self.pack.as_ref().and_then(|p| p.dlc.as_ref()) {
            identity["story_dlc"] = json!(lib.pin()?);
        }
        if let Some(layer) = self.patch_layer()
            && !layer.pin.is_empty()
        {
            identity["patches"] = json!(layer.pin);
            data_version += 1 + u64::from_str_radix(&layer.pin[..6], 16)?;
            ensure!(data_version <= i32::MAX as u64, "patch version overflow");
        }
        if let Some(assets) = self.story_assets() {
            identity["story_assets"] = json!(assets.pin);
            data_version += 1 + u64::from_str_radix(&assets.pin[..6], 16)?;
            ensure!(data_version <= i32::MAX as u64, "asset version overflow");
        }
        // A fresh companion may start with an empty version ledger while
        // Unity still holds the previous release's first dateVer.
        let date_version = lsg_assets_master::allocate_version(
            &mut db,
            &identity,
            if history.is_some() {
                lsg_assets_master::HISTORY_VERSION_BASE
            } else {
                2122000000
            },
        )?;
        if authenticated.is_some() {
            let mut result = full_routes::check_version(fields, i64::try_from(date_version)?)?;
            if self.config.language.profile == "zh_CN" && result["response"][0]["resCode"] == "99" {
                let fail = &mut result["response"][0]["fail"];
                fail["title"] = json!(crate::byo::label("Catalog changed"));
                fail["detail"] = json!(crate::byo::label("Return to the title to refresh."));
            }
            return Ok(result);
        }
        success["dataVer"] = json!(data_version);
        success["dateVer"] = json!(date_version);
        if number(fields, "dataVer").ok() == Some(data_version as i64)
            && number(fields, "dateVer").ok() == Some(date_version as i64)
        {
            success["master"] = json!("");
        } else {
            let pin = digest(&lsg_crypto_codec::json_encode(&identity)?);
            if self.master_wire.as_ref().is_none_or(|(old, _)| *old != pin) {
                if let Some(file) = self
                    .pack
                    .as_ref()
                    .map(|p| p.dir.join(format!("{pin}.wire")))
                    .filter(|p| p.is_file())
                {
                    self.master_wire = Some((pin, file));
                } else {
                    let catalog =
                        self.summon_catalog.as_ref().zip(catalog_view.as_ref()).map(
                            |(c, (active, weekly, _))| (c, active.as_slice(), weekly.as_slice()),
                        );
                    let path = if let Some(pack) = &self.pack {
                        pack.wire(self, &pin, at, catalog, &exchanges, alternate_guide)?
                    } else {
                        let master = &self.master;
                        let view = master_view::compile(
                            master,
                            &projection,
                            &self.missions,
                            self.config.business.boosted(),
                            at,
                            catalog,
                            quest_view,
                        )?;
                        let plain = lsg_crypto_codec::master_stream::encode_overlay(master, &view)?;
                        lsg_assets_master::cached_master_bytes(&self.config.runtime.cache, &plain)?
                    };
                    self.master_wire = Some((pin, path));
                }
            }
            success["master"] = if self.streaming {
                json!("__LSG_MASTER_WIRE__")
            } else {
                json!(std::fs::read_to_string(
                    &self.master_wire.as_ref().context("compiled master")?.1
                )?)
            };
        }
        if packet.get("cache").is_some() {
            packet["cache"]["serverTime"] = json!(at);
        }
        Ok(packet)
    }
    fn create_slot(&mut self, at: i64, registration_key: &str) -> Result<usize> {
        let number = (1..1_000_000_000_u64)
            .find(|n| {
                !self.slots.iter().any(|s| {
                    s.identity.user_id == *n
                        || s.tables["userGame"][0]["friendCode"] == format!("{n:09}")
                })
            })
            .context("account codes exhausted")?;
        let code = format!("{number:09}");
        let name = format!("account-{code}");
        let tables = account::blank(&self.master, number, &code, at)?;
        let hot_path = self.config.runtime.saves.join(format!("{name}.sqlite"));
        let cold_path = self.config.runtime.audit.join(format!("{name}.sqlite"));
        lsg_store::create_account(&hot_path, &cold_path, &tables)?;
        let (mut hot, mut cold) = lsg_store::open_pair(&hot_path, &cold_path)?;
        let salt = random_key()?;
        let identity = Identity {
            user_id: number,
            auth_key: random_key()?,
            secret_key: random_key()?,
            password_hash: initial_password_hash(&salt, &self.config)?,
            salt,
        };
        lsg_store::commit_operation(
            &mut hot,
            0,
            &Map::new(),
            &BTreeMap::from([
                ("a23:identity".into(), serde_json::to_string(&identity)?),
                ("a23:registration-key".into(), registration_key.into()),
                (
                    tutorial_completion::STAGE.into(),
                    serde_json::to_string(
                        &json!({"registered":false,"signed_up":false,"completed":false,"teaching_deck_saved":false}),
                    )?,
                ),
            ]),
            &BTreeMap::new(),
            &json!({"kind":"account.created","friendCode":code,"at":at}),
        )?;
        lsg_store::flush_audit(&mut hot, &mut cold)?;
        let index = self.slots.len();
        self.slots.push(Slot {
            name,
            hot,
            cold,
            tables,
            identity,
            cache: DeliveredCache::default(),
            counters: BTreeMap::new(),
        });
        self.active_slot = Some(index);
        Ok(index)
    }
}
/// Pure settlement component for A23.4 to include in its enclosing battle transaction.
pub fn settle_daily_benefits(
    master: &Value,
    tables: &mut Value,
    counters: &mut BTreeMap<String, i64>,
    at: i64,
    boosted: bool,
) -> Result<Value> {
    mission::Policy::load(master)?.auto_daily(master, tables, counters, at, boosted)
}
/// Record one authenticated battle receipt exactly once before daily settlement.
pub fn record_daily_victory(
    counters: &mut BTreeMap<String, i64>,
    scope: u64,
    at: i64,
    operation_key: &str,
) -> Result<bool> {
    ensure!(
        scope > 0 && at > 0 && !operation_key.is_empty() && operation_key.len() <= 128,
        "bounded battle receipt identity required"
    );
    let receipt = format!(
        "a23:daily-victory:{}",
        digest(format!("{scope}:{operation_key}").as_bytes())
    );
    if counters.contains_key(&receipt) {
        return Ok(false);
    }
    let key = format!(
        "master-mission:v1:{scope}:daily:{}:victories",
        mission::day_start(at)
    );
    let next = counters
        .get(&key)
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .context("daily victory overflow")?;
    counters.insert(key, next);
    counters.insert(receipt, at);
    Ok(true)
}

pub fn router(config: &Config) -> Result<Router> {
    shared_router(Arc::new(Mutex::new(Gateway::load(config)?)))
}
mod management;
pub use management::reload_projection;
pub fn shared_router(gateway: Arc<Mutex<Gateway>>) -> Result<Router> {
    let mut router = Router::new();
    for path in account::ROUTES
        .iter()
        .chain(inventory::ROUTES)
        .chain(workshop::ROUTES)
        .chain(training::ROUTES)
        .chain(progression::ROUTES)
        .chain(gacha::ROUTES)
        .chain(append::ROUTES)
        .chain(treasure::ROUTES)
        .chain(commands::ROUTES)
        .chain(class_board::ROUTES)
        .chain(client_info::ROUTES)
        .chain(grand::ROUTES)
        .chain(event_party::ROUTES)
        .chain(costume::ROUTES)
        .chain(full_routes::ROUTES)
        .chain(native_friends::ROUTES)
        .chain(ort_reset::ROUTES)
        .chain(ap::ROUTES)
        .chain(command_spells::ROUTES)
        .chain(battle_control::ROUTES)
        .chain(battle_continue::ROUTES)
        .chain(battle_engine::ROUTES)
        .chain(story_routes::ROUTES)
        .chain(story_engine::ROUTES)
        .copied()
        .chain([
            "/gamedata/top",
            "/login/top",
            "/home/top",
            "/Home/RaidAutoUpdate",
            "/continue/input",
            "/continue/decide",
            "/present/list",
            "/friend/top",
            "/follower/list",
            "/follower/recommendSupportList",
            "/profile/top",
            "/gacha/drawHistory",
            "/mission/list",
            "/mission/top",
            "/card/voice",
            "/present/history",
        ])
    {
        router = router.route(path, post(handle));
    }
    router = router.route("/gamedata/top", axum::routing::get(handle));
    router = router.route(
        summon_detail::PATH,
        axum::routing::any(summon_detail::handle),
    );
    {
        let guard = gateway
            .lock()
            .map_err(|_| anyhow::anyhow!("gateway lock"))?;
        for origin in guard.config.network.webview_origins() {
            router = router.route(
                &format!("/webview/{origin}/webview/summonDetail"),
                axum::routing::any(summon_detail::handle),
            );
        }
    }
    let lib = gateway
        .lock()
        .map_err(|_| anyhow::anyhow!("gateway lock"))?
        .pack
        .as_ref()
        .and_then(|p| p.dlc.clone());
    let router = router.with_state(gateway);
    Ok(match lib {
        Some(lib) => story_dlc::routes(router, lib),
        None => router,
    })
}

// Unity reads terminal image URLs from the compressed bootstrap, independently
// of the APK defaults. Never pass through an absolute link from the archive.
fn localize_webview(wire: &mut Value, origin: &str) -> Result<()> {
    use lsg_crypto_codec::{decode_master, encode_master, msgpack_decode, msgpack_encode};
    let mut view = msgpack_decode(&decode_master(
        wire.as_str().context("webview wire")?.as_bytes(),
    )?)?;
    let paths = view["filePass"].as_object_mut().context("webview paths")?;
    for path in paths.values_mut() {
        let value = path.as_str().context("webview link")?;
        if !value.starts_with('/')
            || value.starts_with("//")
            || value.contains('\\')
            || value.contains("://")
        {
            *path = json!("/offline-info/disclaimer");
        }
    }
    view["baseURL"] = json!(origin);
    view["contactURL"] = json!(origin);
    *wire = json!(encode_master(&msgpack_encode(&view)?)?);
    Ok(())
}

#[test]
fn webview_wire_keeps_banner_template_and_removes_external_urls() -> Result<()> {
    use lsg_crypto_codec::{decode_master, encode_master, msgpack_decode, msgpack_encode};
    crate::byo::synthetic();
    let source = json!({"baseURL":"https://old.invalid","contactURL":"https://old.invalid",
        "filePass":{"news":"/","tBanner":"/banners/terminal/terminal_banner_{0}.png",
        "contact":"//old.invalid","privacyPolicy":"https://old.invalid/privacy"}});
    let mut wire = json!(encode_master(&msgpack_encode(&source)?)?);
    localize_webview(&mut wire, "https://localhost:8893")?;
    let view = msgpack_decode(&decode_master(wire.as_str().unwrap().as_bytes())?)?;
    assert!(!view.to_string().contains("old.invalid"));
    assert_eq!(view["baseURL"], "https://localhost:8893");
    assert_eq!(view["filePass"]["tBanner"], source["filePass"]["tBanner"]);
    Ok(())
}
pub fn verify_a23p3(config: &Config, path: &std::path::Path) -> Result<Value> {
    let mut master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    let mut boosted_master = workshop::boosted_master(&master_view::workshop_input(&master))?;
    boosted_master
        .as_object_mut()
        .context("workshop overlay")?
        .retain(|k, _| {
            ["mstShop", "mstShopRelease", "mstShopReset", "mstItem"].contains(&k.as_str())
        });
    let summon_policy = config
        .validation
        .evidence
        .join("summon-policy.private.json");
    let summon_catalog = if summon_policy.exists() {
        Some(summon_rules::Catalog::load(
            &summon_policy,
            &digest(&std::fs::read(&config.assets.master)?),
        )?)
    } else {
        None
    };
    let mut weekly_counters = BTreeMap::new();
    let file = std::fs::File::open(path)?;
    let cases: Box<dyn Iterator<Item = std::result::Result<Value, serde_json::Error>>> =
        if path.extension().is_some_and(|e| e == "jsonl") {
            Box::new(
                serde_json::Deserializer::from_reader(std::io::BufReader::new(file))
                    .into_iter::<Value>(),
            )
        } else {
            let vectors: Vec<Value> = serde_json::from_reader(std::io::BufReader::new(file))?;
            Box::new(vectors.into_iter().map(Ok))
        };
    let mut reports = Vec::new();
    for case in cases {
        let case = case?;
        let mut actual = case["before"].clone();
        let path = case["path"].as_str().context("golden path")?;
        let fields = case["fields"].as_object().context("golden fields")?;
        let at = case["at"].as_i64().context("golden time")?;
        let master_view = master_view::SwappedMaster::new(
            &mut master,
            &mut boosted_master,
            case["boosted"] == true,
        )?;
        let master = &*master_view;
        let mut counters: BTreeMap<String, i64> = if case.get("before_counters").is_some() {
            serde_json::from_value(case["before_counters"].clone())?
        } else {
            BTreeMap::new()
        };
        let result = match path {
            "/ap/status-rules" => ap::status(
                &actual["userGame"][0],
                at,
                case["interval"].as_i64().context("AP vector interval")?,
            ),
            "/ap/spend-rules" => ap::spend(
                &mut actual["userGame"][0],
                at,
                number(fields, "cost")?,
                case["interval"].as_i64().context("AP vector interval")?,
                fields["allowZero"] == true,
            ),
            "/item/recover" | "/shop/purchaseByStone" => ap::execute(
                &mut actual,
                path,
                fields,
                at,
                case["interval"].as_i64().context("AP vector interval")?,
            ),
            "/gacha/draw" => {
                let catalog = summon_catalog
                    .as_ref()
                    .context("summon policy for vectors")?;
                let gid = number(fields, "gachaId")?;
                let story_pool = if gid == 21001 {
                    Some(catalog.story_pool(&actual)?.0)
                } else {
                    None
                };
                let pool = story_pool
                    .as_ref()
                    .or_else(|| catalog.pools.iter().find(|p| p.gacha_id == gid));
                let tape = case["tape"].as_array().context("RNG tape")?;
                let mut cursor = 0;
                let mut rng = |bound: u64| -> Result<u64> {
                    let entry = tape.get(cursor).context("RNG tape exhausted")?;
                    ensure!(
                        entry[0] == bound,
                        "RNG distribution differs at {cursor}: {bound}"
                    );
                    cursor += 1;
                    entry[1].as_u64().context("RNG tape ticket")
                };
                let result = if gid == 101 {
                    tutorial_gacha::draw(
                        master,
                        catalog,
                        &mut actual,
                        &mut counters,
                        fields,
                        at,
                        &mut rng,
                    )
                } else if gid == 1 {
                    friend_gacha::draw(
                        master,
                        catalog,
                        &mut actual,
                        &mut counters,
                        fields,
                        at,
                        &mut rng,
                    )
                } else {
                    gacha::draw(
                        master,
                        &mut actual,
                        &mut counters,
                        pool.context("summon vector pool")?,
                        fields,
                        (
                            if case["boosted"] == true {
                                economy_rules::Economy::OfflineBoosted
                            } else {
                                economy_rules::Economy::Canonical
                            },
                            at,
                        ),
                        &mut rng,
                    )
                };
                ensure!(result.is_err() || cursor == tape.len(), "unused RNG tape");
                result
            }
            "/gacha/rules" => {
                let catalog = summon_catalog
                    .as_ref()
                    .context("summon policy for vectors")?;
                let pool = catalog
                    .pools
                    .iter()
                    .find(|p| p.gacha_id == number(fields, "gachaId").unwrap_or(0))
                    .context("summon vector pool")?;
                let tape = fields["tape"].as_array().context("RNG tape")?;
                let mut cursor = 0;
                let mut rng = |bound: u64| -> Result<u64> {
                    let entry = tape.get(cursor).context("RNG tape exhausted")?;
                    ensure!(
                        entry[0] == bound,
                        "RNG distribution differs at {cursor}: {bound}"
                    );
                    cursor += 1;
                    entry[1].as_u64().context("RNG tape ticket")
                };
                let (cards, progress) = pool.batch(
                    number(fields, "count")? as usize,
                    economy_rules::Economy::Canonical,
                    number(fields, "progress")?,
                    &mut rng,
                )?;
                ensure!(cursor == tape.len(), "unused RNG tape");
                actual = json!({"cards":cards.iter().map(|c|c.id).collect::<Vec<_>>(),"progress":progress});
                Ok(json!({}))
            }
            "/gacha/active-rules" => {
                let catalog = summon_catalog.as_ref().context("summon policy")?;
                let active = catalog.active(master, &actual, &mut counters, at)?;
                actual = json!({"active":active});
                Ok(json!({}))
            }
            "/gacha/master-rules" => {
                let catalog = summon_catalog.as_ref().context("summon policy")?;
                let ids = |key: &str| -> Result<Vec<i64>> {
                    fields[key]
                        .as_array()
                        .context("pool ids")?
                        .iter()
                        .map(|v| v.as_i64().context("pool id"))
                        .collect()
                };
                let subset = Value::Object(
                    master
                        .as_object()
                        .context("master object")?
                        .iter()
                        .filter(|(k, _)| k.starts_with("mstGacha") || k.as_str() == "mstConstant")
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                );
                let projected = catalog.project_master(
                    &subset,
                    &ids("active")?,
                    &ids("weekly")?,
                    at,
                    economy_rules::Economy::Canonical,
                )?;
                actual = Value::Object(
                    projected
                        .as_object()
                        .context("master")?
                        .iter()
                        .filter(|(k, _)| k.starts_with("mstGacha"))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect(),
                );
                Ok(json!({}))
            }
            "/gacha/weekly-rules" => {
                let catalog = summon_catalog
                    .as_ref()
                    .context("summon policy for vectors")?;
                let selected =
                    catalog.weekly(number(fields, "scope")?, at, &mut weekly_counters)?;
                let mut remaining: Vec<_> = catalog
                    .b_entries
                    .iter()
                    .filter_map(|e| {
                        weekly_counters
                            .get(&format!("catalog:remaining:{}", e.gacha_id))
                            .filter(|v| **v > 0)
                            .map(|rank| (*rank, e.gacha_id))
                    })
                    .collect();
                remaining.sort();
                actual = json!({"selected":selected,"cycle":weekly_counters["catalog:cycle"],"remaining":remaining.iter().map(|(_,id)|id).collect::<Vec<_>>()});
                Ok(json!({}))
            }
            "/storage/takein" | "/storage/takeout" => {
                inventory::transfer(master, &mut actual, path, fields)
            }
            "/shop/sellSvt" => inventory::sell(master, &mut actual, fields, at),
            "/shop/purchase" if number(fields, "id").ok() == Some(13000000) => ap::execute(
                &mut actual,
                path,
                fields,
                at,
                case["interval"].as_i64().context("AP vector interval")?,
            ),
            "/shop/purchase" => workshop::purchase(master, &mut actual, &mut counters, fields, at),
            "/shop/resetPurchaseNum" => {
                workshop::reset(master, &mut actual, &mut counters, fields, at)
            }
            "/coinRoom/put" => workshop::coin_room(master, &mut actual, &mut counters, fields, at),
            "/svtEquip/combine" => craft::combine(
                master,
                &mut actual,
                fields,
                if case["boosted"] == true {
                    economy_rules::Economy::OfflineBoosted
                } else {
                    economy_rules::Economy::Canonical
                },
                at,
                case["roll"].as_u64().context("craft vector roll")?,
            ),
            "/card/combineLimit" => progression::ascend(master, &mut actual, fields, at),
            "/card/combineSkill" => progression::skill(master, &mut actual, fields, at),
            "/card/combineExceed" => progression::grail(master, &mut actual, fields, at),
            "/card/combineAppendPassiveSkill" => append::combine(master, &mut actual, fields, at),
            "/card/combineTd" => treasure::combine(master, &mut actual, fields, at),
            "/card/commandCardExceed" => commands::footprint(master, &mut actual, fields, at),
            "/commandCode/unlock" | "/commandCode/attach" | "/commandCode/detach" => {
                commands::code(master, &mut actual, path, fields, at)
            }
            "/classBoard/releaseSquare" | "/classBoard/releaseLock" => {
                class_board::release(master, &mut actual, path, fields, at)
            }
            "/grand/SetupSvt" | "/grand/SetupSvtEquip" => {
                grand::setup(master, &mut actual, path, fields, at)
            }
            "/card/combineCostume" => costume::combine(master, &mut actual, fields, at),
            "/card/exchangeAppendPassiveSkill" => append::exchange(master, &mut actual, fields, at),
            "/card/combine" => training::combine(
                master,
                &mut actual,
                fields,
                if case["boosted"] == true {
                    economy_rules::Economy::OfflineBoosted
                } else {
                    economy_rules::Economy::Canonical
                },
                at,
                case["roll"].as_u64().context("training vector roll")?,
            ),
            _ => bail!("unrecognized A23.3 vector path"),
        };
        if case["rejected"] == true {
            ensure!(result.is_err(), "{} must reject", case["label"]);
        } else {
            let success = result.with_context(|| format!("{}", case["label"]))?;
            if case.get("expected_counters").is_some() {
                ensure!(
                    json!(counters) == case["expected_counters"],
                    "{} counters differ: {}",
                    case["label"],
                    first_difference(&json!(counters), &case["expected_counters"], "$")
                        .unwrap_or_default()
                );
            }
            ensure!(
                success == case["success"],
                "{} response differs",
                case["label"]
            );
            let difference = first_difference(&actual, &case["expected"], "$");
            ensure!(
                difference.is_none(),
                "{}: {}",
                case["label"],
                difference.unwrap_or_default()
            );
        }
        reports.push(json!({"label":case["label"],"path":case["path"],"slot":case["slot"],"passed":true,"rejected":case["rejected"] == true}));
        eprintln!("Verified {}", case["label"]);
    }
    Ok(json!({"passed":true,"cases":reports}))
}
pub fn verify_a23p3_invariants(config: &Config) -> Result<Value> {
    a23p3_invariants::verify(config)
}
pub fn verify_vectors(config: &Config, path: &std::path::Path) -> Result<Value> {
    let master = lsg_crypto_codec::msgpack_decode(&std::fs::read(&config.assets.master)?)?;
    let file = std::fs::File::open(path)?;
    let cases: Box<dyn Iterator<Item = std::result::Result<Value, serde_json::Error>>> =
        if path.extension().is_some_and(|e| e == "jsonl") {
            Box::new(
                serde_json::Deserializer::from_reader(std::io::BufReader::new(file))
                    .into_iter::<Value>(),
            )
        } else {
            let values: Vec<Value> = serde_json::from_reader(std::io::BufReader::new(file))?;
            Box::new(values.into_iter().map(Ok))
        };
    let mut reports = Vec::new();
    let mut slot_before = BTreeMap::new();
    for case in cases {
        let case = case?;
        if let Some(slot) = case["slot"].as_u64() {
            slot_before
                .entry(slot)
                .or_insert_with(|| case["before"].clone());
        }
        if case["kind"] == "baseline" {
            continue;
        }
        let mut actual = case["before"].clone();
        let path = case["path"].as_str().context("golden path")?;
        let fields = case["fields"].as_object().context("golden fields")?;
        let at = case["at"].as_i64().context("golden time")?;
        let mut counters: BTreeMap<String, i64> = if case.get("before_counters").is_some() {
            serde_json::from_value(case["before_counters"].clone())?
        } else {
            BTreeMap::new()
        };
        let boosted = fields
            .get("boosted")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let success = if path == "/npc/contract" {
            actual = json!(
                array_field(fields, "wrappers")?
                    .iter()
                    .map(|r| npc_release::evaluate(&master, &actual, r, at))
                    .collect::<Result<Vec<_>>>()?
            );
            json!({})
        } else if path == "/profile/starter-form-contract" {
            let mut leader =
                json!({"userId":actual["userGame"][0]["userId"],"userSvtId":fields["userSvtId"]});
            support_projection::decorate(&master, &actual, &mut leader, at)?;
            actual = json!({"hp":leader["hp"],"atk":leader["atk"]});
            json!({})
        } else if path == "/profile/contract" {
            actual = social::profile(&master, &actual, at)?;
            json!({})
        } else if path == "/offline/mission/auto-receive" {
            settle_daily_benefits(&master, &mut actual, &mut counters, at, boosted)?
        } else if path == "/eventMission/receive" {
            let ids = array_field(fields, "missionIds")?
                .iter()
                .map(|v| v.as_i64().context("mission id"))
                .collect::<Result<Vec<_>>>()?;
            periodic::weekly_receive(&master, &mut actual, &mut counters, at, &ids, boosted)?
        } else if path == "/mission/receive" {
            let ids = array_field(fields, "missionIds")?
                .iter()
                .map(|v| v.as_i64().context("mission id"))
                .collect::<Result<Vec<_>>>()?;
            mission::Policy::load(&master)?.receive(
                &master,
                &mut actual,
                &mut counters,
                at,
                &ids,
                boosted,
            )?
        } else if path == "/login/top" {
            periodic::login(&master, &mut actual, &mut counters, at)?
        } else if path == "/present/receive" {
            present::receive(&master, &mut actual, fields, &mut counters, at)?
        } else {
            if path == "/signup/top" {
                account::signup(&master, &mut actual, at)?;
            } else {
                account::edit(&master, &mut actual, path, fields, at)?;
            }
            json!({})
        };
        if case.get("success").is_some() {
            ensure!(
                success == case["success"],
                "{} slot {} response contract differs",
                case["label"],
                case["slot"]
            );
            ensure!(
                json!(counters) == case["expected_counters"],
                "{} counters differ",
                case["label"]
            );
        }
        let difference = first_difference(&actual, &case["expected"], "$");
        ensure!(
            difference.is_none(),
            "{} slot {}: {}",
            case["label"],
            case["slot"],
            difference.unwrap_or_default()
        );
        reports.push(
            json!({"label":case["label"],"path":case["path"],"slot":case["slot"],"passed":true}),
        );
    }
    let policy = mission::Policy::load(&master)?;
    let public: Value =
        serde_json::from_slice(&std::fs::read(path.with_file_name("golden-public.json"))?)?;
    ensure!(
        account::banners(config) == public["banners"],
        "home banner contract differs"
    );
    let expected_economy: Value =
        serde_json::from_slice(&std::fs::read(path.with_file_name("golden-economy.json"))?)?;
    // Oracle presentation checks need only these affected tables. Keep the sole
    // canonical decoded master borrowed instead of cloning all 441 tables twice.
    let economy_input = Value::Object(
        expected_economy["tables"]
            .as_object()
            .context("economy tables")?
            .keys()
            .map(String::as_str)
            .chain(["mstEventCampaign"])
            .filter_map(|name| master.get(name).map(|rows| (name.to_owned(), rows.clone())))
            .collect(),
    );
    let actual_economy = mission::project_economy(
        &policy.master_windows(
            &economy_input,
            expected_economy["at"].as_i64().context("projection time")?,
        )?,
        true,
    )?;
    for (name, expected) in expected_economy["tables"]
        .as_object()
        .context("economy projection")?
    {
        let difference = first_difference(&actual_economy[name], expected, name);
        ensure!(
            difference.is_none(),
            "economy: {}",
            difference.unwrap_or_default()
        );
    }
    reports.push(json!({"label":"boosted-economy-master-projection","passed":true}));
    let mission_path = path.with_file_name("golden-missions.json");
    let golden: Value = serde_json::from_slice(&std::fs::read(mission_path)?)?;
    ensure!(
        json!(policy.extra_ids()) == golden["extra_ids"],
        "Extra mission admission differs"
    );
    for case in golden["results"].as_array().context("mission vectors")? {
        let slot = case["slot"].as_u64().context("slot")?;
        let before = slot_before.get(&slot).context("slot tables")?;
        let counts: BTreeMap<String, i64> = serde_json::from_value(case["counters"].clone())?;
        let actual = serde_json::to_value(policy.evaluate(
            before,
            &counts,
            case["at"].as_i64().context("at")?,
        )?)?;
        let difference = first_difference(&actual, &case["values"], "$missions");
        ensure!(
            difference.is_none(),
            "slot {slot}: {}",
            difference.unwrap_or_default()
        );
        reports.push(json!({"label":"2047-extra-predicates","slot":slot,"passed":true}));
    }
    Ok(json!({"passed":true,"checks":reports}))
}
pub fn verify_bootstrap(config: &Config, path: &std::path::Path) -> Result<Value> {
    let artifact: Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let packet = &artifact["packet"];
    let success = &packet["response"][0]["success"];
    let at = artifact["serverTime"]
        .as_i64()
        .context("HTTP server time")?;
    let plain = lsg_crypto_codec::decode_master(
        success["master"]
            .as_str()
            .context("native master wire")?
            .as_bytes(),
    )?;
    let wire_sha = digest(&plain);
    drop(plain);
    let source = std::fs::read(&config.assets.master)?;
    let source_sha = digest(&source);
    let source = lsg_crypto_codec::msgpack_decode(&source)?;
    let projection = lsg_assets_master::Projection::load(
        &config.language.profile,
        &source_sha,
        &config.language.patch,
        &config.language.glossary,
    )?;
    let catalog = config
        .business
        .summon_catalog
        .as_ref()
        .map(|path| summon_rules::Catalog::load(path, &source_sha))
        .transpose()?;
    let catalog_view = if let Some(catalog) = &catalog {
        let slot = config
            .business
            .slots
            .first()
            .context("bootstrap account slot")?;
        let db = lsg_store::readonly(&slot.hot)?;
        let tables = lsg_store::state(&db)?;
        let mut counts: BTreeMap<String, i64> = db
            .prepare("SELECT k,v FROM counters")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let active = catalog.active(&source, &tables, &mut counts, at)?;
        let weekly = catalog.weekly(
            tables["userGame"][0]["userId"].as_i64().context("scope")?,
            at,
            &mut counts,
        )?;
        Some((active, weekly))
    } else {
        None
    };
    let story_engine = config
        .business
        .story_runtime
        .as_ref()
        .map(|path| story_engine::Engine::load(path, &source_sha, config.business.boosted()))
        .transpose()?;
    let quest_view = story_engine
        .as_ref()
        .and_then(story_engine::Engine::client_projection);
    let overlay = master_view::compile(
        &source,
        &projection,
        &mission::Policy::load(&source)?,
        config.business.boosted(),
        at,
        catalog
            .as_ref()
            .zip(catalog_view.as_ref())
            .map(|(c, (active, weekly))| (c, active.as_slice(), weekly.as_slice())),
        quest_view,
    )?;
    let table_count = source
        .as_object()
        .context("master tables")?
        .keys()
        .chain(overlay.as_object().context("overlay tables")?.keys())
        .collect::<BTreeSet<_>>()
        .len();
    let (expected_sha, _) = lsg_crypto_codec::master_stream::digest_overlay(&source, &overlay)?;
    ensure!(wire_sha == expected_sha, "HTTP master digest differs");
    let template: Value = serde_json::from_slice(&std::fs::read(
        config
            .business
            .bootstrap
            .as_ref()
            .context("bootstrap template")?,
    )?)?;
    for (key, value) in template["response"][0]["success"]
        .as_object()
        .context("bootstrap success")?
    {
        if !["master", "dataVer", "dateVer"].contains(&key.as_str()) {
            ensure!(
                success[key] == *value,
                "native bootstrap field {key} differs"
            );
        }
    }
    Ok(
        json!({"passed":true,"table_count":table_count,"source_sha256":source_sha,"master_plain_sha256":wire_sha,"data_version":success["dataVer"],"date_version":success["dateVer"],"native_bootstrap_fields_matched":true}),
    )
}
fn first_difference(a: &Value, b: &Value, path: &str) -> Option<String> {
    if a == b {
        return None;
    }
    if let (Some(a), Some(b)) = (a.as_object(), b.as_object()) {
        for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
            match (a.get(key), b.get(key)) {
                (Some(a), Some(b)) => {
                    if let Some(diff) = first_difference(a, b, &format!("{path}.{key}")) {
                        return Some(diff);
                    }
                }
                _ => return Some(format!("{path}.{key}: key presence differs")),
            }
        }
    } else if let (Some(a), Some(b)) = (a.as_array(), b.as_array()) {
        if a.len() != b.len() {
            return Some(format!("{path}: lengths {} != {}", a.len(), b.len()));
        }
        for (i, (a, b)) in a.iter().zip(b).enumerate() {
            if let Some(diff) = first_difference(a, b, &format!("{path}[{i}]")) {
                return Some(diff);
            }
        }
    }
    Some(format!("{path}: {a} != {b}"))
}
async fn handle(
    State(gateway): State<Arc<Mutex<Gateway>>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().to_owned();
    let encoding = headers
        .get("x-offline-codec")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("json")
        .to_owned();
    if !["json", "msgpack", "rijndael"].contains(&encoding.as_str()) {
        return (StatusCode::BAD_REQUEST, "unknown offline response encoding").into_response();
    }
    let content_type = match encoding.as_str() {
        "msgpack" => "application/msgpack",
        "rijndael" => "text/plain; charset=utf-8",
        _ => "application/json; charset=utf-8",
    };
    let raw = if body.is_empty() {
        uri.query().unwrap_or("").as_bytes().to_vec()
    } else {
        body.to_vec()
    };
    let worker = gateway.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<_> {
        let raw = std::str::from_utf8(&raw)?;
        let mut gateway = worker
            .lock()
            .map_err(|_| anyhow::anyhow!("gateway unavailable"))?;
        gateway.streaming = path == "/gamedata/top" && encoding == "json";
        let outcome = gateway.execute(&path, raw);
        gateway.streaming = false;
        let value = outcome.inspect_err(|error| {
            if path == "/battle/setup" {
                eprintln!(
                    "{}",
                    battle_engine::refusal_shape(raw, error, gateway.battle_engine.is_some())
                );
            }
        })?;
        // Encode once in the requested wire format. Only successful encoding
        // transfers the pending cache to the response body for delivery.
        let bytes = match encoding.as_str() {
            "json" => lsg_crypto_codec::json_encode(&value),
            "msgpack" => lsg_crypto_codec::msgpack_encode(&value),
            "rijndael" => Ok(
                lsg_crypto_codec::encode_master(&lsg_crypto_codec::msgpack_encode(&value)?)?
                    .into_bytes(),
            ),
            _ => bail!("unknown response encoding"),
        }?;
        let parts = if path == "/gamedata/top"
            && value["response"][0]["success"]["master"] == "__LSG_MASTER_WIRE__"
        {
            let marker = b"__LSG_MASTER_WIRE__";
            let i = bytes
                .windows(marker.len())
                .position(|w| w == marker)
                .context("wire field")?;
            let data = Bytes::from(bytes);
            let wire = crate::static_file::master_chunks(
                gateway.master_wire.as_ref().context("wire path")?.1.clone(),
            )?;
            let mut parts = vec![data.slice(..i)];
            parts.extend(wire);
            parts.push(data.slice(i + marker.len()..));
            parts
        } else {
            vec![Bytes::from(bytes)]
        };
        Ok((
            parts,
            gateway.pending_delivery.take(),
            value["cache"]["serverTime"]
                .as_i64()
                .unwrap_or(stamp()?)
                .to_string(),
        ))
    })
    .await;
    match result {
        Ok(Ok((bytes, pending, at))) => {
            let stream = futures_util::stream::unfold(
                (bytes.into_iter(), pending, gateway),
                |(mut parts, pending, gateway)| async move {
                    if let Some(bytes) = parts.next() {
                        Some((
                            Ok::<Bytes, std::convert::Infallible>(bytes),
                            (parts, pending, gateway),
                        ))
                    } else {
                        if let Some((index, cache)) = pending
                            && let Ok(mut gateway) = gateway.lock()
                        {
                            gateway.slots[index].cache = cache;
                        }
                        None
                    }
                },
            );
            (
                [
                    ("content-type", content_type),
                    ("cache-control", "no-store"),
                    ("x-server-time", &at),
                ],
                axum::body::Body::from_stream(stream),
            )
                .into_response()
        }
        Ok(Err(error)) => {
            if std::env::var_os("LSG_PROFILE_BATTLE").is_some() {
                eprintln!("offline-request-validation: {}", error.root_cause());
            }
            (StatusCode::BAD_REQUEST, "offline request refused").into_response()
        }
        _ => (StatusCode::BAD_REQUEST, "offline request refused").into_response(),
    }
}
