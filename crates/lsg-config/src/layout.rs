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
    let opts: Options =
        toml::from_str(text).map_err(|_| anyhow::anyhow!("invalid short configuration"))?;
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
    let mut gate = None;
    let mut modules = Vec::new();
    for module in children(&data.join("dlc"))? {
        let id = module
            .file_name()
            .and_then(|x| x.to_str())
            .context("invalid module id")?;
        if id == "kaleidoscope-gate" {
            gate = Some(module);
            continue;
        }
        ensure!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
            "invalid module id"
        );
        modules.push(id.to_owned());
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
