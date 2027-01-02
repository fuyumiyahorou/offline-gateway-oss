//! The short form describes a runtime root. No paths are inferred for legacy files.
use super::*;
use anyhow::Context;
use std::fs;

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Options {
    economy: Option<String>,
    data_base: Option<PathBuf>,
    language: Option<String>,
    network: Option<Network>,
    difficulty: Option<String>,
    enable_fsn: bool,
    dlc: std::collections::BTreeMap<String, bool>,
    mods: Option<ModSection>,
}
#[derive(Clone, serde::Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModEntry {
    pub id: String,
    pub enabled: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModSection {
    order: toml::Spanned<Vec<ModEntry>>,
}
fn options(text: &str) -> Result<Options> {
    toml::from_str(text).map_err(|_| anyhow::anyhow!("invalid short configuration"))
}
pub fn mod_order(text: &str) -> Result<Option<Vec<ModEntry>>> {
    Ok(options(text)?.mods.map(|m| m.order.into_inner()))
}

/// Replace only the managed array. Keep comments, other tables and line endings.
pub fn with_mod_order(text: &str, entries: &[ModEntry]) -> Result<String> {
    let section = options(text)?.mods;
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result = text.to_owned();
    let mut value = String::from("[");
    let range = if let Some(m) = section {
        let range = m.order.span();
        let old = text.get(range.clone()).context("invalid mod order span")?;
        ensure!(
            old.starts_with('[') && !old.starts_with("[[") && old.ends_with(']'),
            "use an inline array for mods.order"
        );
        for line in old.lines() {
            if let Some((_, comment)) = line.split_once('#') {
                value.push_str(&format!("{nl}    #{comment}"));
            }
        }
        range
    } else {
        if !result.is_empty() && !result.ends_with('\n') {
            result.push_str(nl);
        }
        if !result.is_empty() {
            result.push_str(nl);
        }
        result.push_str(&format!("[mods]{nl}order = "));
        let i = result.len();
        result.push_str(nl);
        i..i
    };
    for entry in entries {
        ensure!(
            entry
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
            "invalid mod id"
        );
        value.push_str(&format!(
            "{nl}    {{ id = \"{}\", enabled = {} }},",
            entry.id, entry.enabled
        ));
    }
    value.push_str(nl);
    value.push(']');
    result.replace_range(range, &value);
    ensure!(
        mod_order(&result)?.as_deref() == Some(entries),
        "mod order round trip failed"
    );
    Ok(result)
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Format {
    index_header: Option<String>,
    index_route: Option<String>,
    script_origin: Option<String>,
    labels_sha256: Option<String>,
    historical_events: Option<bool>,
    micro: bool,
}
pub(crate) fn economy(name: &str) -> &str {
    match name {
        "原版" => "canonical",
        "懒狗" => "offline_boosted",
        "超懒狗" => "private_boosted",
        other => other,
    }
}
fn children(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs = Vec::new();
    if folder.try_exists()? {
        let root = folder.canonicalize()?;
        for child in fs::read_dir(folder)? {
            let p = child?.path();
            if p.is_dir() && !p.file_name().unwrap().to_string_lossy().starts_with('.') {
                ensure!(
                    p.canonicalize()?.starts_with(&root),
                    "module outside discovery tree"
                );
                dirs.push(p);
            }
        }
    }
    dirs.sort();
    Ok(dirs)
}
fn optional(path: PathBuf) -> Option<PathBuf> {
    path.is_file().then_some(path)
}
pub(super) fn load(path: &Path, text: &str) -> Result<Config> {
    let opts = options(text)?;
    let root = std::path::absolute(path)?
        .parent()
        .context("configuration directory")?
        .to_owned();
    let data = root.join("data");
    let base = root.join(opts.data_base.unwrap_or_else(|| PathBuf::from("data/base")));
    let keys = data.join("keys");
    let state = root.join("saves");
    let real_base = base.canonicalize().context("missing data/base")?;
    let real_state = if state.try_exists()? {
        state.canonicalize()?
    } else {
        root.canonicalize()?.join("saves")
    };
    ensure!(
        !real_base.starts_with(&real_state) && !real_state.starts_with(&real_base),
        "base and saves overlap"
    );
    let metadata = |name: &str| {
        let local = data.join(name);
        if local.is_file() {
            local
        } else {
            base.join(name)
        }
    };
    let file = metadata("layout.toml");
    let format: Format = if file.try_exists()? {
        toml::from_str(&fs::read_to_string(file)?).context("base format")?
    } else {
        Format::default()
    };
    let mut c: Config = toml::from_str(include_str!("../../../config.example.toml"))?;
    c.byo.layout = Some(data.clone());
    c.byo.layout_config = Some(std::path::absolute(path)?);
    if let Some(net) = opts.network {
        c.network = net
    } else if !keys.join("private-tls.json").is_file() {
        c.network.tls_port = None;
    }
    let b = &mut c.business;
    b.economy = economy(opts.economy.as_deref().unwrap_or("超懒狗")).into();
    b.difficulty = opts.difficulty.unwrap_or_else(|| "normal".into());
    b.historical_events = format.historical_events.unwrap_or(true);
    let lang = opts.language.unwrap_or_else(|| "zh_CN".into());
    ensure!(
        matches!(lang.as_str(), "zh_CN" | "ja_JP")
            && matches!(
                b.economy.as_str(),
                "canonical" | "offline_boosted" | "private_boosted"
            ),
        "unsupported profile"
    );
    let runtime = base.join("runtime");
    let pack = runtime.join(format!("{}-{lang}", b.pack_economy()));
    b.runtime_pack = Some(pack.clone());
    b.bootstrap = optional(runtime.join("bootstrap-template.private.json"));
    b.ort_reset_model = optional(runtime.join("ort-reset-model.private.json"));
    let assets = base.join("assets");
    let view = assets.join(&lang).join(b.pack_economy());
    c.assets.root = assets.join("d713");
    c.assets.overlays = vec![assets.join("overlay")];
    c.assets.micro = format.micro;
    c.assets.index = view.join("AssetStorage.txt");
    c.assets.route_map = view.join("routes.sqlite");
    c.assets.verified_manifest = c.assets.route_map.clone();
    c.assets.master = pack.join("runtime_master.sqlite");
    if let Some(route) = format.index_route {
        c.assets.index_route = route;
    }
    c.language = Language {
        profile: lang,
        patch: runtime.join("patch.gz"),
        glossary: runtime.join("glossary.json"),
        banners: assets.join("banners"),
    };
    c.codec.key_file = optional(keys.join("master.hex"));
    c.codec.material_file = optional(keys.join("material.hex"));
    c.codec.cache_keys = optional(metadata("cache_keys.json"));
    c.codec.index_header = format.index_header.or(c.codec.index_header);
    c.byo.script_origin = format.script_origin;
    c.byo.labels = optional(metadata("labels.json"));
    c.byo.labels_sha256 = format.labels_sha256;
    c.byo.historical_windows = optional(metadata("historical_windows.json"));
    c.runtime = Runtime {
        root: state.clone(),
        saves: state.join("saves"),
        audit: state.join("audit"),
        bookmarks: state.join("bookmarks"),
        transfers: state.join("transfers"),
        errors: state.join("errors"),
        cache: state.join("cache"),
    };
    for dir in [
        &c.runtime.saves,
        &c.runtime.audit,
        &c.runtime.bookmarks,
        &c.runtime.transfers,
        &c.runtime.errors,
        &c.runtime.cache,
    ] {
        if dir.try_exists()? {
            ensure!(
                dir.canonicalize()?.starts_with(&real_state),
                "state directory escapes saves"
            );
        }
    }
    if c.runtime.saves.try_exists()? {
        for entry in fs::read_dir(&c.runtime.saves)? {
            let hot = entry?.path();
            if let Some(name) = hot.file_stem().and_then(|x| x.to_str())
                && hot.extension().is_some_and(|x| x == "sqlite")
                && name
                    .strip_prefix("slot-")
                    .is_some_and(|x| x.parse::<u32>().is_ok())
            {
                let cold = c.runtime.audit.join(hot.file_name().unwrap());
                ensure!(
                    cold.is_file()
                        && hot.canonicalize()?.starts_with(&real_state)
                        && cold.canonicalize()?.starts_with(&real_state),
                    "unpaired or external slot"
                );
                b.slots.push(BusinessSlot {
                    name: name.into(),
                    hot,
                    cold,
                });
            }
        }
        b.slots.sort_by(|a, b| a.name.cmp(&b.name));
    }
    c.validate()?;
    let mut enabled = Vec::new();
    let dlc = data.join("dlc");
    if dlc.is_dir() && !dlc.is_symlink() && dlc.canonicalize()?.starts_with(data.canonicalize()?) {
        for entry in fs::read_dir(&dlc)?.flatten() {
            let Ok(id) = entry.file_name().into_string() else {
                continue;
            };
            if id.starts_with('.') || !entry.file_type().is_ok_and(|f| f.is_dir()) {
                continue;
            }
            if !opts
                .dlc
                .get(&id)
                .copied()
                .unwrap_or(!id.eq_ignore_ascii_case("fsn") || opts.enable_fsn)
            {
                continue;
            }
            if !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
                || (id.eq_ignore_ascii_case("fsn") && id != "fsn")
            {
                eprintln!("Skipped DLC folder {id:?}");
                continue;
            }
            enabled.push(id);
        }
    }
    enabled.sort();
    for (id, _) in opts.dlc.iter().filter(|(_, on)| **on) {
        if !enabled.contains(id) {
            eprintln!("DLC unavailable: {id:?}");
        }
    }
    let mut result = choose(&c, &enabled).next().context("no usable layout")?;
    result.byo.skipped_dlc = enabled
        .into_iter()
        .filter(|id| !result.byo.active_dlc.contains(id))
        .collect();
    if !result.byo.skipped_dlc.is_empty() {
        eprintln!(
            "DLC unavailable for this profile: {:?}",
            result.byo.skipped_dlc
        );
    }
    Ok(result)
}

// Try only installed combinations. Never activate a disabled dependency.
fn choose<'a>(base: &'a Config, ids: &'a [String]) -> impl Iterator<Item = Config> + 'a {
    let mut sets = vec![ids.to_vec()];
    let gate = "kaleidoscope-gate";
    if ids.iter().any(|x| x == gate) {
        let dir = base
            .byo
            .layout
            .as_ref()
            .unwrap()
            .join("dlc")
            .join(gate)
            .join("combined")
            .join(&base.language.profile)
            .join(base.business.pack_economy());
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let mut wanted = vec![gate.to_owned()];
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                wanted.extend(name.split('+').map(str::to_owned));
                wanted.sort();
                wanted.dedup();
                if wanted.iter().all(|x| ids.contains(x)) {
                    sets.push(wanted);
                }
            }
        }
        sets.push(vec![gate.to_owned()]);
    }
    let independent: Vec<_> = ids
        .iter()
        .filter(|x| {
            !matches!(
                x.as_str(),
                "kaleidoscope-gate" | "nameless-corridor" | "fsn"
            )
        })
        .cloned()
        .collect();
    if !ids.iter().any(|x| x == gate) {
        for id in ids {
            sets.push(ids.iter().filter(|x| *x != id).cloned().collect());
        }
    }
    if !ids.iter().any(|id| id == gate) {
        sets.push(independent.clone());
        sets.extend(independent.into_iter().map(|id| vec![id]));
    }
    sets.push(vec![]);
    sets.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    sets.dedup();
    sets.into_iter()
        .filter_map(move |set| assemble(base.clone(), set).ok())
}
impl Config {
    pub fn dlc_fallbacks(&self) -> impl Iterator<Item = Config> + '_ {
        choose(self, &self.byo.active_dlc)
            .filter(|c| c.byo.active_dlc != self.byo.active_dlc)
            .map(|mut c| {
                c.byo.skipped_dlc.extend(
                    self.byo
                        .active_dlc
                        .iter()
                        .filter(|id| !c.byo.active_dlc.contains(id))
                        .cloned(),
                );
                c
            })
    }
}
fn assemble(mut c: Config, ids: Vec<String>) -> Result<Config> {
    let data = c.byo.layout.clone().context("layout")?;
    c.byo.split_gate = false;
    c.byo.dlc_media_keys.clear();
    c.byo.active_dlc = ids;
    let b = &mut c.business;
    b.story_assets = None;
    b.story_mounts.clear();
    let mut gate = None;
    let mut modules = Vec::new();
    for id in &c.byo.active_dlc {
        let module = data.join("dlc").join(id);
        ensure!(
            module
                .canonicalize()?
                .starts_with(data.join("dlc").canonicalize()?),
            "external module"
        );
        if id == "kaleidoscope-gate" {
            gate = Some(module);
            continue;
        }
        modules.push(id.clone());
        // Only the component's media namespace may shadow global media keys.
        // Never redirect the gateway's admin, transport or master credentials.
        c.byo
            .dlc_media_keys
            .insert(module.clone(), media_key(&data, &module)?);
        let mut found = false;
        for folder in children(&module)? {
            if folder.file_name().is_some_and(|n| n == "keys") {
                continue;
            }
            if folder.join("dlc.json").is_file() {
                b.story_mounts.push(folder);
                found = true;
            }
        }
        ensure!(found, "missing dlc.json in module");
        let native = module.join("native");
        if native.try_exists()? {
            ensure!(
                native.join("overlay.json").is_file()
                    && native.canonicalize()?.starts_with(module.canonicalize()?)
                    && b.story_assets.is_none(),
                "expected one combined native overlay"
            );
            b.story_assets = Some(native);
        }
    }
    if let Some(gate) = gate {
        ensure!(
            b.story_assets.is_none(),
            "旧版 native 不能与独立万华镜同时挂载，请按扩展组合重新装配"
        );
        let root = if modules.is_empty() {
            gate.join("standalone")
                .join(&c.language.profile)
                .join(b.pack_economy())
        } else {
            gate.join("combined")
                .join(&c.language.profile)
                .join(b.pack_economy())
                .join(modules.join("+"))
                .join("native")
        };
        let manifest = root.join("overlay.json");
        ensure!(
            manifest.is_file() && manifest.canonicalize()?.starts_with(gate.canonicalize()?),
            "缺少万华镜组合制品，语言 {}，规则 {}，模块 {:?}。请安装对应组合或切换受支持的语言和规则。",
            c.language.profile,
            b.pack_economy(),
            modules
        );
        b.story_assets = Some(root);
        c.byo.split_gate = true;
    } else if !modules.is_empty()
        && b.story_assets.is_none()
        && modules
            .iter()
            .any(|v| matches!(v.as_str(), "fsn" | "nameless-corridor"))
    {
        anyhow::bail!("外置剧情或回廊需要安装 kaleidoscope-gate 及匹配组合");
    }
    c.validate()?;
    Ok(c)
}

fn media_key(data: &Path, module: &Path) -> Result<Option<PathBuf>> {
    for root in [module, data] {
        let dir = root.join("keys");
        if !dir.try_exists()? {
            continue;
        }
        let real = dir.canonicalize()?;
        ensure!(
            real.is_dir() && real.starts_with(root.canonicalize()?),
            "invalid key directory"
        );
        let key = dir.join("hca-key.json");
        if key.try_exists()? {
            ensure!(
                key.is_file() && key.canonicalize()?.starts_with(&real),
                "invalid media key path"
            );
            return Ok(Some(key));
        }
    }
    Ok(None)
}
