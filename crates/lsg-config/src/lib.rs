//! Explicit external mounts. No inferred sibling repositories or device access.
mod layout;
use anyhow::{Result, ensure};
pub use layout::{ModEntry, mod_order, with_mod_order};
use serde::Deserialize;
use std::{
    net::IpAddr,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub codec: Codec,
    #[serde(default)]
    pub byo: Byo,
    #[serde(default)]
    pub business: Business,
    pub assets: Assets,
    pub language: Language,
    pub runtime: Runtime,
    pub network: Network,
    #[serde(default)]
    pub validation: Validation,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Business {
    pub story_mounts: Vec<PathBuf>,
    pub story_assets: Option<PathBuf>,
    pub story_accounts: std::collections::BTreeMap<String, String>,
    pub historical_events: bool,
    pub runtime_pack: Option<PathBuf>,
    pub bootstrap: Option<PathBuf>,
    pub summon_catalog: Option<PathBuf>,
    pub battle_runtime: Option<PathBuf>,
    pub story_runtime: Option<PathBuf>,
    pub ort_reset_model: Option<PathBuf>,
    pub enabled: bool,
    pub economy: String,
    pub difficulty: String,
    pub default_transfer_password: String,
    pub slots: Vec<BusinessSlot>,
}
impl Business {
    pub fn boosted(&self) -> bool {
        matches!(self.economy.as_str(), "offline_boosted" | "private_boosted")
    }
    pub fn pack_economy(&self) -> &str {
        if self.boosted() {
            "offline_boosted"
        } else {
            &self.economy
        }
    }
    pub fn display_economy(&self) -> &str {
        match self.economy.as_str() {
            "canonical" => "原版",
            "offline_boosted" => "懒狗",
            "private_boosted" => "超懒狗",
            other => other,
        }
    }
}
impl Default for Business {
    fn default() -> Self {
        Self {
            story_mounts: vec![],
            story_assets: None,
            story_accounts: Default::default(),
            historical_events: false,
            runtime_pack: None,
            bootstrap: None,
            summon_catalog: None,
            battle_runtime: None,
            story_runtime: None,
            ort_reset_model: None,
            enabled: false,
            economy: "offline_boosted".into(),
            difficulty: "normal".into(),
            default_transfer_password: String::new(),
            slots: vec![],
        }
    }
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusinessSlot {
    pub name: String,
    pub hot: PathBuf,
    pub cold: PathBuf,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assets {
    #[serde(default)]
    pub micro: bool,
    pub root: PathBuf,
    pub overlays: Vec<PathBuf>,
    pub index: PathBuf,
    pub index_route: String,
    pub route_map: PathBuf,
    pub master: PathBuf,
    pub verified_manifest: PathBuf,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    pub profile: String,
    pub patch: PathBuf,
    pub glossary: PathBuf,
    pub banners: PathBuf,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    pub root: PathBuf,
    pub saves: PathBuf,
    pub audit: PathBuf,
    pub bookmarks: PathBuf,
    pub transfers: PathBuf,
    pub errors: PathBuf,
    pub cache: PathBuf,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    #[serde(default = "default_origin")]
    pub webview_origin: String,
    #[serde(default)]
    pub webview_aliases: Vec<String>,
    #[serde(default = "local_name")]
    pub wireless_host: String,
    pub tls_port: Option<u16>,
    #[serde(default = "loopback")]
    pub bind: IpAddr,
    #[serde(default = "local_hosts")]
    pub allowed_hosts: Vec<String>,
    pub game_port: u16,
    pub companion_port: u16,
}
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Validation {
    pub oracle_source: PathBuf,
    pub oracle_config: PathBuf,
    pub sources: Option<Vec<PathBuf>>,
    pub evidence: PathBuf,
}
impl Network {
    pub fn webview_origins(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.webview_origin).chain(&self.webview_aliases)
    }
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && path.file_name().is_some_and(|n| n == "config.toml")
                    && path.parent().is_some_and(|r| r.join("data/base").is_dir()) =>
            {
                String::new()
            }
            other => other?,
        };
        let table: toml::Table =
            toml::from_str(&text).map_err(|_| anyhow::anyhow!("invalid configuration"))?;
        if !table.contains_key("assets") && !table.contains_key("business") {
            return layout::load(path, &text);
        }
        let mut config: Self = toml::from_str(&text).map_err(|e| {
            anyhow::anyhow!(
                "invalid configuration near byte {:?}",
                e.span().map(|s| s.start)
            )
        })?;
        let base = std::path::absolute(path)?.parent().unwrap().to_owned();
        let resolve = |p: &mut PathBuf| {
            if p.is_relative() && !p.as_os_str().is_empty() {
                *p = base.join(p.strip_prefix(".").unwrap_or(p));
            }
        };
        let a = &mut config.assets;
        let l = &mut config.language;
        let r = &mut config.runtime;
        let v = &mut config.validation;
        let b = &mut config.business;
        for p in [
            &mut a.root,
            &mut a.index,
            &mut a.route_map,
            &mut a.master,
            &mut a.verified_manifest,
            &mut l.patch,
            &mut l.glossary,
            &mut l.banners,
            &mut r.root,
            &mut r.saves,
            &mut r.audit,
            &mut r.bookmarks,
            &mut r.transfers,
            &mut r.errors,
            &mut r.cache,
            &mut v.oracle_source,
            &mut v.oracle_config,
            &mut v.evidence,
        ]
        .into_iter()
        .chain(&mut a.overlays)
        .chain(&mut b.story_mounts)
        .chain(v.sources.iter_mut().flatten())
        .chain(
            [
                &mut config.codec.key_file,
                &mut config.codec.material_file,
                &mut config.codec.cache_keys,
                &mut config.byo.labels,
                &mut config.byo.historical_windows,
                &mut b.story_assets,
                &mut b.runtime_pack,
                &mut b.bootstrap,
                &mut b.summon_catalog,
                &mut b.story_runtime,
                &mut b.battle_runtime,
                &mut b.ort_reset_model,
            ]
            .into_iter()
            .flatten(),
        ) {
            resolve(p);
        }
        for slot in &mut b.slots {
            resolve(&mut slot.hot);
            resolve(&mut slot.cold);
        }

        config.business.economy = layout::economy(&config.business.economy).to_owned();
        config.validate()?;
        Ok(config)
    }
    pub fn validate(&self) -> Result<()> {
        for origin in self
            .network
            .webview_origins()
            .chain(self.byo.script_origin.iter())
        {
            let authority = origin
                .strip_prefix("https://")
                .or_else(|| origin.strip_prefix("http://"))
                .ok_or_else(|| anyhow::anyhow!("expected HTTP origin"))?;
            let (name, port) = authority
                .split_once(':')
                .map_or((authority, None), |(n, p)| (n, Some(p)));
            ensure!(
                valid_host(name) && port.is_none_or(|v| v.parse::<u16>().is_ok_and(|n| n > 0)),
                "invalid origin"
            );
        }
        let mut origins = std::collections::BTreeSet::new();
        ensure!(
            self.network.webview_origins().all(|s| origins.insert(s)),
            "duplicate webview origin"
        );
        ensure!(valid_host(&self.network.wireless_host), "invalid sync peer");
        if let Some(port) = self.network.tls_port {
            ensure!(
                port > 0 && port != self.network.game_port && port != self.network.companion_port,
                "TLS needs a distinct port"
            );
        }

        for path in self
            .business
            .bootstrap
            .iter()
            .chain(self.business.runtime_pack.iter())
            .chain(self.business.summon_catalog.iter())
            .chain(self.business.battle_runtime.iter())
            .chain(self.business.story_runtime.iter())
            .chain(self.business.ort_reset_model.iter())
        {
            ensure!(
                path.is_absolute()
                    && !path.components().any(|c| matches!(
                        c,
                        std::path::Component::ParentDir | std::path::Component::CurDir
                    )),
                "absolute bootstrap template path required"
            );
        }
        ensure!(
            ["canonical", "offline_boosted", "private_boosted"]
                .contains(&self.business.economy.as_str()),
            "unknown economy"
        );
        ensure!(
            ["normal", "hp1"].contains(&self.business.difficulty.as_str()),
            "unknown battle difficulty"
        );
        ensure!(
            self.business.default_transfer_password.is_empty()
                || (4..=12).contains(&self.business.default_transfer_password.len())
                    && self
                        .business
                        .default_transfer_password
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric()),
            "invalid default transfer password"
        );
        for slot in &self.business.slots {
            ensure!(
                !slot.name.is_empty()
                    && slot.hot.is_absolute()
                    && slot.cold.is_absolute()
                    && slot.hot.starts_with(&self.runtime.saves)
                    && slot.cold.starts_with(&self.runtime.audit),
                "business slot must reside in runtime mounts"
            );
            ensure!(
                !slot
                    .hot
                    .components()
                    .chain(slot.cold.components())
                    .any(|c| matches!(
                        c,
                        std::path::Component::ParentDir | std::path::Component::CurDir
                    )),
                "business slot traversal"
            );
        }
        ensure!(
            self.assets.index_route.starts_with('/') && !self.assets.index_route.contains(".."),
            "explicit index route required"
        );
        ensure!(
            ["ja_JP", "zh_CN"].contains(&self.language.profile.as_str()),
            "unknown language"
        );
        ensure!(
            self.network.game_port != self.network.companion_port
                && self.network.game_port != 0
                && self.network.companion_port != 0,
            "distinct nonzero ports required"
        );
        ensure!(
            !self.network.allowed_hosts.is_empty(),
            "explicit hosts required"
        );
        let mut paths = vec![
            &self.assets.root,
            &self.assets.index,
            &self.assets.route_map,
            &self.assets.master,
            &self.assets.verified_manifest,
            &self.language.patch,
            &self.language.glossary,
            &self.language.banners,
        ];
        paths.extend(
            [
                &self.validation.oracle_source,
                &self.validation.oracle_config,
                &self.validation.evidence,
            ]
            .into_iter()
            .filter(|p| !p.as_os_str().is_empty()),
        );
        paths.extend(
            [
                &self.codec.key_file,
                &self.codec.material_file,
                &self.codec.cache_keys,
                &self.byo.historical_windows,
                &self.byo.labels,
            ]
            .into_iter()
            .flatten(),
        );
        paths.extend(self.assets.overlays.iter());
        paths.extend(self.validation.sources.iter().flatten());
        paths.extend([
            &self.runtime.root,
            &self.runtime.saves,
            &self.runtime.audit,
            &self.runtime.bookmarks,
            &self.runtime.transfers,
            &self.runtime.errors,
            &self.runtime.cache,
        ]);
        for path in paths {
            ensure!(
                path.is_absolute(),
                "absolute path required: {}",
                path.display()
            );
            ensure!(
                !path.components().any(|c| matches!(
                    c,
                    std::path::Component::ParentDir | std::path::Component::CurDir
                )),
                "path traversal in configuration"
            );
        }
        for path in [
            &self.runtime.saves,
            &self.runtime.audit,
            &self.runtime.bookmarks,
            &self.runtime.transfers,
            &self.runtime.errors,
            &self.runtime.cache,
        ] {
            ensure!(
                path.starts_with(&self.runtime.root),
                "runtime path escapes root"
            );
        }
        for source in self
            .validation
            .sources
            .iter()
            .flatten()
            .chain([
                &self.assets.root,
                &self.language.patch,
                &self.validation.oracle_source,
            ])
            .filter(|p| !p.as_os_str().is_empty())
        {
            ensure!(
                !self.runtime.root.starts_with(source) && !source.starts_with(&self.runtime.root),
                "read/write mounts overlap"
            );
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> Config {
        Config::load(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("config.example.toml"),
        )
        .unwrap()
    }
    #[test]
    fn webview_aliases_are_distinct_origins() {
        let mut config = example();
        assert!(config.network.webview_aliases.is_empty());
        config.network.webview_aliases = vec!["https://legacy.invalid:8893".into()];
        config.validate().unwrap();
        config
            .network
            .webview_aliases
            .push(config.network.webview_origin.clone());
        assert!(config.validate().is_err());
        config.network.webview_aliases = vec!["https://legacy.invalid/path".into()];
        assert!(config.validate().is_err());
    }
    #[test]
    fn explicit_network_and_mounts() -> Result<()> {
        let mut config = example();
        config.validate()?;
        assert_eq!(config.network.game_port, 8893);
        assert_eq!(config.network.companion_port, 8894);
        assert!(
            config
                .network
                .allowed_hosts
                .iter()
                .any(|h| h == "localhost")
        );
        config.network.bind = "127.0.0.2".parse()?;
        config.validate()?;
        Ok(())
    }
    #[test]
    fn refuse_relative_overlapping_and_unknown_configuration() {
        let mut c = example();
        c.assets.root = "relative".into();
        assert!(c.validate().is_err());
        let mut c = example();
        c.runtime.root = c.assets.root.clone();
        assert!(c.validate().is_err());
        let mut c = example();
        c.runtime.saves = c.runtime.root.join("../protected");
        assert!(c.validate().is_err());
        assert!(toml::from_str::<Config>("unknown = true").is_err());
    }
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Codec {
    pub codec_master_key: Option<String>,
    pub codec_material_hex: Option<String>,
    pub key_file: Option<PathBuf>,
    pub material_file: Option<PathBuf>,
    pub cache_keys: Option<PathBuf>,
    pub index_header: Option<String>,
}
impl std::fmt::Debug for Codec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Codec(redacted)")
    }
}
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Byo {
    #[serde(skip)]
    pub layout: Option<PathBuf>,
    #[serde(skip)]
    pub layout_config: Option<PathBuf>,
    #[serde(skip)]
    pub active_dlc: Vec<String>,
    #[serde(skip)]
    pub skipped_dlc: Vec<String>,
    #[serde(skip)]
    pub split_gate: bool,
    #[serde(skip)]
    pub dlc_media_keys: std::collections::BTreeMap<PathBuf, Option<PathBuf>>,
    pub script_origin: Option<String>,
    pub historical_windows: Option<PathBuf>,
    pub labels: Option<PathBuf>,
    pub labels_sha256: Option<String>,
}

fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}
fn loopback() -> IpAddr {
    std::net::Ipv4Addr::LOCALHOST.into()
}
fn local_name() -> String {
    "localhost".into()
}
fn local_hosts() -> Vec<String> {
    vec![loopback().to_string(), local_name()]
}
fn default_origin() -> String {
    "https://localhost:8895".into()
}
