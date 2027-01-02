use crate::business::Gateway;
use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Semaphore, watch};

// Record only a fixed category when there is no route template. Never expose
// nested URLs, query strings, file names or account-specific path segments.
fn notice_category(path: &str) -> Option<&'static str> {
    if path.starts_with("/webview/https://") {
        Some("/webview/{wrapped}")
    } else if path.starts_with("/webview/") {
        Some("/webview/{page}")
    } else if path.starts_with("/offline-info/banners/") || path.starts_with("/banners/terminal/") {
        Some("/banners/terminal/{image}")
    } else if path.starts_with("/offline-info/") {
        Some("/offline-info/{page}")
    } else {
        None
    }
}

// Only fixed categories and a numeric image ID may enter the receipt.
fn banner_receipt(path: &str, referer: Option<&str>, status: u16) -> Option<Value> {
    let (category, tail) = if let Some((_, tail)) = path.rsplit_once("/banners/terminal/") {
        ("terminal", tail)
    } else if let Some((_, tail)) = path.rsplit_once("/offline-info/banners/") {
        ("notice", tail)
    } else {
        return None;
    };
    let id = tail
        .strip_prefix("terminal_banner_")
        .and_then(|s| s.strip_suffix(".png"))
        .filter(|s| s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u32>().ok());
    let page = match referer
        .and_then(|s| s.parse::<axum::http::Uri>().ok())
        .as_ref()
        .map(|v| v.path())
    {
        Some("/" | "/webview/") => "terminal",
        Some("/offline-info/benefits") => "benefits",
        Some("/offline-info/disclaimer") => "disclaimer",
        Some("/offline-info/changes") => "changes",
        _ => "unknown",
    };
    Some(json!({"category":category,"image":id,"page":page,"status":status}))
}
#[test]
fn banner_receipts_exclude_untrusted_text() {
    let log = banner_receipt(
        "/webview//banners/terminal/terminal_banner_42.png",
        Some("/offline-info/changes?hidden=1"),
        404,
    )
    .unwrap();
    assert_eq!(
        log,
        json!({"category":"terminal","image":42,"page":"changes","status":404})
    );
    assert_eq!(
        banner_receipt("/offline-info/banners/untrusted.png", Some("/unknown"), 200).unwrap(),
        json!({"category":"notice","image":null,"page":"unknown","status":200})
    );
}
#[derive(Default)]
pub struct Metrics {
    sessions: Mutex<crate::panel_access::Sessions>,
    pub projection: Mutex<Value>,
    pub mounted: Value,
    localized: std::collections::HashMap<String, bool>,
    hits: AtomicU64,
    fallback: AtomicU64,
    pub count: AtomicU64,
    pub micros: AtomicU64,
    pub errors: AtomicU64,
    pub slow: AtomicU64,
    pub recent: Mutex<std::collections::VecDeque<Value>>,
    pub snapshot: Mutex<Option<(Instant, Value)>>,
    pub progress: AtomicU64,
    pub cancel: std::sync::atomic::AtomicBool,
}
impl Metrics {
    pub fn configure(&mut self, profile: &Value) {
        self.mounted = profile.clone();
        for row in profile["bundles"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
        {
            if let Some(route) = row["route"].as_str() {
                self.localized.insert(route.into(), row["derived"] == true);
            }
        }
        for entry in profile["labels"].as_array().into_iter().flatten() {
            if let Some(route) = entry["route"].as_str() {
                self.localized.insert(route.into(), true);
            }
        }
        if let Some(route) = profile["ui"]["route"].as_str() {
            self.localized.insert(
                route.into(),
                profile["identity"]["language_profile"] == "zh_CN",
            );
        }
    }
    pub fn invalidate(&self) {
        *self.snapshot.lock().unwrap() = None;
    }
    pub async fn observe(
        &self,
        req: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        let start = Instant::now();
        let notice = notice_category(req.uri().path());
        let route = req
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .map(|v| v.as_str())
            .or(notice)
            .unwrap_or_default()
            .to_owned();
        let resource = self.localized.get(req.uri().path());
        let post = req.method() == axum::http::Method::POST;
        let write = post && route != "/gamedata/top";
        let download = req.method() == axum::http::Method::GET;
        let receipts = std::env::var_os("LSG_ROUTE_RECEIPTS").is_some();
        let banner = if receipts {
            banner_receipt(
                req.uri().path(),
                req.headers().get("referer").and_then(|v| v.to_str().ok()),
                0,
            )
        } else {
            None
        };
        let res = next.run(req).await;
        if let Some(mut row) = banner {
            row["status"] = json!(res.status().as_u16());
            eprintln!("{row}");
        } else if receipts
            && (post
                || route == "/webview/summonDetail"
                || route == "/"
                || notice.is_some()
                || !res.status().is_success()
                || route == "/gamedata/top")
        {
            eprintln!(
                "{}",
                json!({"route":route,"status":res.status().as_u16(),"seconds":start.elapsed().as_secs_f64()})
            );
        }
        let us = start.elapsed().as_micros() as u64;
        if write && res.status().is_success() {
            self.invalidate();
        }
        self.count.fetch_add(1, Ordering::Relaxed);
        self.micros.fetch_add(us, Ordering::Relaxed);
        if !res.status().is_success() {
            self.errors.fetch_add(1, Ordering::Relaxed);
        } else if download && let Some(localized) = resource {
            if *localized {
                self.hits.fetch_add(1, Ordering::Relaxed);
            } else if self.mounted["identity"]["language_profile"] == "zh_CN" {
                self.fallback.fetch_add(1, Ordering::Relaxed);
            }
        }
        // Matched template or a fixed category, never raw request data.
        if post
            || notice.is_some()
            || matches!(
                route.as_str(),
                "/" | "/webview/"
                    | "/webview"
                    | crate::ANDROID_INDEX
                    | "/AssetStorages/Android/{name}"
            )
            || !res.status().is_success()
            || us > 500000
        {
            let mut log = self.recent.lock().unwrap();
            if log.len() >= 100 {
                log.pop_back();
            }
            let at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs_f64();
            log.push_front(
                json!({"at":at,"route":route,"status":res.status().as_u16(),"seconds":us as f64 / 1_000_000.0}),
            );
        }
        if us > 500000 {
            self.slow.fetch_add(1, Ordering::Relaxed);
        }
        res
    }
}
pub struct Panel {
    pub gateway: Option<Arc<Mutex<Gateway>>>,
    pub root: PathBuf,
    pub mode: String,
    pub lang: String,
    pub start: Instant,
    pub stop: watch::Sender<bool>,
    pub metrics: Arc<Metrics>,
    pub jobs: Arc<Semaphore>,
    pub key: String,
}
pub fn app(p: Panel) -> Router {
    Router::new()
        .route("/", get(|| async { Html(include_str!("panel.html")) }))
        .route("/api", post(handle))
        .layer(axum::middleware::from_fn(no_cache))
        .with_state(Arc::new(p))
}
async fn no_cache(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let mut r = next.run(req).await;
    r.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-store"),
    );
    r.headers_mut().insert(
        "x-frame-options",
        axum::http::HeaderValue::from_static("DENY"),
    );
    r
}
async fn handle(
    State(p): State<Arc<Panel>>,
    headers: HeaderMap,
    Json(v): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let action = v["action"].as_str().unwrap_or_default().to_owned();
    let key = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    {
        let mut sessions = p.metrics.sessions.lock().unwrap();
        let now = Instant::now();
        let admin = p.key.len() >= 32 && key == p.key;
        if action == "login" && admin {
            let token = sessions
                .create(now)
                .ok_or(StatusCode::INTERNAL_SERVER_ERROR)?;
            return Ok(Json(json!({"session":token,"idle_seconds":900})));
        }
        if !admin && !sessions.authorize(key, now) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if action == "logout" {
            sessions.revoke(key);
            return Ok(Json(json!({"ok":true})));
        }
    }
    if !matches!(action.as_str(), "status" | "mods" | "mods_preview") && v["confirm"] != true {
        return Err(StatusCode::BAD_REQUEST);
    }
    let permit = if matches!(action.as_str(), "status" | "cancel" | "progress") {
        None
    } else {
        Some(
            p.jobs
                .clone()
                .try_acquire_owned()
                .map_err(|_| StatusCode::CONFLICT)?,
        )
    };
    tokio::task::spawn_blocking(move || {
        let _guard = permit;
        let response = p.run(&action, &v);
        #[cfg(target_os = "android")]
        let response = response.map(|mut value| {
            if action == "status"
                && let Ok(rollup) = fs::read_to_string("/proc/self/smaps_rollup")
            {
                value["rust_pss_kib"] = json!(rollup.lines().find_map(|line| {
                    line.strip_prefix("Pss:")?
                        .split_whitespace()
                        .next()?
                        .parse::<u64>()
                        .ok()
                }));
            }
            value
        });
        response.map(Json).map_err(|e| {
            eprintln!("management: {e}");
            StatusCode::UNPROCESSABLE_ENTITY
        })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}
pub fn checked(db: &rusqlite::Connection) -> Result<()> {
    ensure!(
        db.query_row("pragma quick_check", [], |r| r.get::<_, String>(0))? == "ok",
        "SQLite check"
    );
    Ok(())
}
// Only the masked status read can use a previous snapshot while a game request
// holds the gateway. Writes and the explicit reveal path always lock live state.
fn use_snapshot<T>(age: std::time::Duration, gateway: &Mutex<T>) -> bool {
    age.as_secs() < 3
        || (age.as_secs() < 30
            && matches!(gateway.try_lock(), Err(std::sync::TryLockError::WouldBlock)))
}
impl Panel {
    fn run(&self, action: &str, v: &Value) -> Result<Value> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let root = &self.root;
        let backups = root.join("backups");
        let lock = || {
            self.gateway
                .as_ref()
                .context("disabled")?
                .lock()
                .map_err(|_| anyhow::anyhow!("gateway"))
        };
        let id = || v["id"].as_u64().context("slot").map(|i| i as usize);
        match action {
            "mods" | "mods_preview" | "mods_save" => {
                let report = crate::business::pack::mods::manage(
                    self.gateway.as_ref().context("disabled")?,
                    action,
                    v,
                )?;
                if action == "mods_save" {
                    *self.metrics.snapshot.lock().unwrap() = None;
                }
                return Ok(report);
            }
            "bookmark" => return lock()?.panel_bookmark(id()?),
            "status" | "reveal" => {
                let m = &self.metrics;
                let read = |name: &str| fs::read_to_string(root.join(name)).unwrap_or_default();
                let mut history = vec![];
                if backups.exists() {
                    for entry in fs::read_dir(backups)? {
                        let dir = entry?.path();
                        if dir.join("complete").is_file() {
                            history.push(dir.file_name().unwrap().to_string_lossy().to_string())
                        }
                    }
                }
                history.sort();
                history.reverse();
                let exports: Vec<_> = fs::read_dir(root.join("exports"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| e.path().join("complete").is_file())
                    .filter_map(|e| e.file_name().into_string().ok())
                    .collect();
                let mut snapshot_age_s = 0.0;
                let slots = if let Some(gateway) = &self.gateway {
                    if action == "reveal" {
                        lock()?.panel(true)?
                    } else {
                        let mut cached = m.snapshot.lock().unwrap();
                        if let Some((at, value)) = &*cached
                            && use_snapshot(at.elapsed(), gateway)
                        {
                            snapshot_age_s = at.elapsed().as_secs_f64();
                            value.clone()
                        } else {
                            let value = lock()?.panel(false)?;
                            *cached = Some((Instant::now(), value.clone()));
                            value
                        }
                    }
                } else {
                    json!([])
                };
                let flags = [
                    "HISTORICAL_WINDOWS",
                    "FIRST_CLEAR_ITEMS",
                    "MIXED_NPC",
                    "PERSONAL_BOSS",
                    "SCOPED_BOND",
                    "ORDERED_CALLS",
                ]
                .map(|s| std::env::var(format!("LSG_{s}")).as_deref() == Ok("1"));
                let gaps: Value = serde_json::from_str(&read("gaps.json")).unwrap_or_default();
                let pending=["in_scope","excluded_reference_only"].iter().flat_map(|k|gaps[*k].as_array().into_iter().flatten()).map(|x|json!({"questId":x["questId"],"phase":x["phase"],"category":x["category"]})).collect::<Vec<_>>();
                let info =
                    |name: &str| serde_json::from_str::<Value>(&read(name)).unwrap_or_default();
                return Ok(
                    json!({"snapshot_age_s":snapshot_age_s,"exports":exports,"recent":m.recent.lock().unwrap().clone(),"slots":slots,"uptime":self.start.elapsed().as_secs(),"mode":self.mode,"lang":self.lang,"next":read("selection.txt"),"flags":flags,"version":env!("CARGO_PKG_VERSION"),"commit":read("version.txt"),"requests":m.count.load(Ordering::Relaxed),"seconds":m.micros.load(Ordering::Relaxed) as f64 / 1_000_000.0,"errors":m.errors.load(Ordering::Relaxed),"slow":m.slow.load(Ordering::Relaxed),"history":history,"system":info("system.json"),"models":info("models/extended-battle-runtime.private.json")["models"]["records"],"gaps":gaps["summary"],"pending":pending,"story":m.mounted["cache_key"],"projection":m.projection.lock().unwrap().clone(),"ui_version":m.mounted["ui"]["sha256"],"label_count":m.mounted["labels"].as_array().into_iter().flatten().filter_map(|e|e["entries"].as_u64()).sum::<u64>(),"ui_rows":m.mounted["ui"]["entries"],"hits":m.hits.load(Ordering::Relaxed),"fallback":m.fallback.load(Ordering::Relaxed),"notes":read("logs/issues.jsonl").lines().rev().take(50).collect::<Vec<_>>()}),
                );
            }
            "reload" => {
                ensure!(self.lang == "zh_CN", "Chinese profile required");
                let candidate = crate::business::reload_projection(
                    self.gateway.as_ref().context("disabled")?,
                    true,
                )?;
                *self.metrics.projection.lock().unwrap() = candidate;
            }
            "verify_assets" => {
                let mounted = &self.metrics.mounted;
                ensure!(mounted.is_object());
                let folder = self.root.join(&self.lang);
                let pins: Value = serde_json::from_slice(&fs::read(self.root.join("pins.json"))?)?;
                let canonical = folder.join("profile.canonical.json");
                let (profile, tag) = if self.mode == "canonical" && canonical.is_file() {
                    (canonical, format!("canonical-{}", self.lang))
                } else {
                    (folder.join("profile.json"), self.lang.clone())
                };
                ensure!(super::story_profile::digest(&profile)? == pins[&tag]);
                ensure!(
                    serde_json::from_slice::<Value>(&fs::read(&profile)?)? == *mounted,
                    "profile changed since launch"
                );
                for name in ["index", "route_map"] {
                    let file = mounted["assets"][name].as_str().context("asset path")?;
                    let pin = if name == "index" {
                        "index_sha256"
                    } else {
                        "routes_sha256"
                    };
                    ensure!(
                        super::story_profile::digest(std::path::Path::new(file))?
                            == mounted["identity"][pin]
                    );
                }
                for (name, row) in mounted["bundles"].as_object().context("bundles")? {
                    ensure!(
                        super::story_profile::digest(std::path::Path::new(
                            row["path"].as_str().context("path")?
                        ))? == mounted["identity"]["bundle_sha256"][name]
                    );
                }
                for entry in mounted["labels"].as_array().into_iter().flatten() {
                    ensure!(
                        super::story_profile::digest(std::path::Path::new(
                            entry["path"].as_str().context("label path")?
                        ))? == entry["sha256"],
                        "label checksum"
                    );
                }
                if let Some(ui) = mounted.get("ui") {
                    ensure!(
                        super::story_profile::digest(std::path::Path::new(
                            ui["path"].as_str().context("ui path")?
                        ))? == ui["sha256"]
                    );
                }
            }
            "rename" | "transfer" | "resume" | "retire" | "history_activate" | "history_reset" => {
                // Back up both stores first. The gateway refuses any intervening write.
                self.run("backup", v)?;
                let outcome = lock()?.panel_operation(id()?, action, v);
                *self.metrics.snapshot.lock().unwrap() = None;
                let mut log = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(root.join("operations.jsonl"))?;
                use std::io::Write;
                writeln!(
                    log,
                    "{}",
                    json!({"at":now,"action":action,"slot":id()?,"ok":outcome.is_ok()})
                )?;
                outcome?;
            }
            "create" | "switch" => {
                lock()?.panel_change(action, id()?)?;
                *self.metrics.snapshot.lock().unwrap() = None;
            }
            "progress" => {
                return Ok(json!({"percent":self.metrics.progress.load(Ordering::Relaxed)}));
            }
            "cancel" => self.metrics.cancel.store(true, Ordering::Relaxed),
            "backup" | "export" | "check" => {
                self.metrics.progress.store(0, Ordering::Relaxed);
                self.metrics.cancel.store(false, Ordering::Relaxed);
                let (name, pair) = lock()?.panel_snapshot(id()?)?;
                let folder = if action == "export" {
                    root.join("exports")
                } else {
                    backups
                };
                ensure!(
                    name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                    "invalid slot name"
                );
                let dir = folder.join(format!("{now}-{name}"));
                if action != "check" {
                    fs::create_dir_all(&folder)?;
                    fs::create_dir(&dir)?;
                }
                for (db, path) in pair.iter().zip(["hot.sqlite", "cold.sqlite"]) {
                    if action != "check" {
                        let dst = dir.join(path);
                        let mut output = rusqlite::Connection::open(&dst)?;
                        {
                            use rusqlite::backup::{Backup, StepResult};
                            let task = Backup::new(db, &mut output)?;
                            loop {
                                ensure!(!self.metrics.cancel.load(Ordering::Relaxed), "cancelled");
                                let step = task.step(256)?;
                                let p = task.progress();
                                let base = if path == "hot.sqlite" { 0 } else { 50 };
                                self.metrics.progress.store(
                                    base + 49 * (p.pagecount - p.remaining) as u64
                                        / p.pagecount.max(1) as u64,
                                    Ordering::Relaxed,
                                );
                                match step {
                                    StepResult::Done => break,
                                    StepResult::More => continue,
                                    _ => anyhow::bail!("database busy"),
                                }
                            }
                        }
                        if action == "export" {
                            // A portable export must not depend on a WAL or shared-memory file.
                            let mode: String =
                                output.query_row("PRAGMA journal_mode=DELETE", [], |row| {
                                    row.get(0)
                                })?;
                            ensure!(mode.eq_ignore_ascii_case("delete"), "export journal");
                        }
                        drop(output);
                        checked(&lsg_store::readonly(&dst)?)?;
                    } else {
                        checked(db)?;
                    }
                }
                if action != "check" {
                    ensure!(!self.metrics.cancel.load(Ordering::Relaxed), "cancelled");
                    if action == "export" {
                        let manifest = json!({"schema":1,"slot":name,"hot":crate::story_profile::digest(&dir.join("hot.sqlite"))?,"cold":crate::story_profile::digest(&dir.join("cold.sqlite"))?});
                        fs::write(dir.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
                        ensure!(!self.metrics.cancel.load(Ordering::Relaxed), "cancelled");
                    }
                    fs::write(dir.join("complete"), name)?;
                    self.metrics.progress.store(100, Ordering::Relaxed);
                }
            }
            "mode" => {
                let mode = v["mode"].as_str().context("mode")?;
                ensure!(matches!(
                    mode,
                    "offline_boosted-zh_CN"
                        | "canonical-zh_CN"
                        | "offline_boosted-ja_JP"
                        | "canonical-ja_JP"
                ));
                lsg_config::Config::load(&root.join(format!("{mode}.toml")))?;
                let mut selection = tempfile::NamedTempFile::new_in(root)?;
                selection.write_all(mode.as_bytes())?;
                selection.as_file().sync_all()?;
                selection.persist(root.join("selection.txt"))?;
            }
            "note" => {
                let note = v["text"].as_str().context("note")?.trim();
                ensure!(!note.is_empty() && note.len() <= 4096);
                let screenshot = if let Some(s) = v["image"].as_str() {
                    use base64::Engine;
                    let raw = base64::engine::general_purpose::STANDARD.decode(s)?;
                    ensure!(raw.starts_with(b"\x89PNG\r\n\x1a\n") && raw.len() <= 1048576);
                    let file = format!("issue-{now}.png");
                    fs::write(root.join("logs").join(&file), raw)?;
                    Some(file)
                } else {
                    None
                };
                let path = root.join("logs/issues.jsonl");
                if path.metadata().is_ok_and(|d| d.len() > 1048576) {
                    fs::rename(&path, path.with_extension("old"))?;
                }
                writeln!(
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)?,
                    "{}",
                    json!({"at":now,"text":note,"screenshot":screenshot})
                )?;
            }
            "stop" => {
                self.stop.send(true)?;
            }
            _ => anyhow::bail!("unknown command"),
        }
        Ok(json!({"ok":true}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn busy_snapshot_has_a_hard_expiry() {
        let lock = Mutex::new(());
        let age = std::time::Duration::from_secs;
        assert!(use_snapshot(age(2), &lock));
        assert!(!use_snapshot(age(3), &lock));
        let _busy = lock.lock().unwrap();
        assert!(use_snapshot(age(12), &lock));
        assert!(!use_snapshot(age(30), &lock));
    }
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    #[tokio::test]
    async fn notice_metrics_do_not_record_unmatched_path_data() -> Result<()> {
        let metrics = Arc::new(Metrics::default());
        let state = metrics.clone();
        let app = Router::new()
            .route("/offline-info/changes", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn(move |req, next| {
                let state = state.clone();
                async move { state.observe(req, next).await }
            }));
        for (path, expected, status) in [
            (
                "/offline-info/changes?test=private",
                "/offline-info/changes",
                200,
            ),
            (
                "/webview/https://private.invalid/p?test=private",
                "/webview/{wrapped}",
                404,
            ),
            ("/webview/private", "/webview/{page}", 404),
            ("/offline-info/private", "/offline-info/{page}", 404),
            (
                "/banners/terminal/private.png",
                "/banners/terminal/{image}",
                404,
            ),
            ("/unrelated/private", "", 404),
        ] {
            let res = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty())?)
                .await?;
            assert_eq!(res.status(), status);
            let recent = metrics.recent.lock().unwrap();
            assert_eq!(recent.front().unwrap()["route"], expected);
            assert!(!serde_json::to_string(&*recent)?.contains("private"));
        }
        Ok(())
    }
    #[tokio::test]
    async fn access_and_confirmation_are_required() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (stop, _receiver) = watch::channel(false);
        let key = "1".repeat(64);
        let app = app(Panel {
            gateway: None,
            root: root.path().into(),
            mode: "canonical".into(),
            lang: "ja_JP".into(),
            start: Instant::now(),
            stop,
            metrics: Arc::default(),
            jobs: Arc::new(Semaphore::new(1)),
            key: key.clone(),
        });
        for (token, op, code) in [
            ("", "status", 401),
            ("", "mods", 401),
            ("", "mods_preview", 401),
            ("", "mods_save", 401),
            (&key, "mods_save", 400),
            (&key, "mods", 422),
            (&key, "mods_preview", 422),
            (&key, "stop", 400),
            (&key, "status", 200),
        ] {
            let request = Request::post("/api")
                .header("content-type", "application/json")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::from(json!({"action":op}).to_string()))?;
            assert_eq!(app.clone().oneshot(request).await?.status(), code);
        }
        Ok(())
    }
}
