//! A23.6 startup adapter. No global state, sockets, save access or hot reload.
use anyhow::{Context, Result, ensure};
use lsg_assets_master::AssetMount;
use lsg_config::Config;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};

pub fn digest(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut buf = [0u8; 65536];
    let mut h = Sha256::new();
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

pub fn profile_file(dir: &Path, config: &Config) -> std::path::PathBuf {
    let folder = dir.join(&config.language.profile);
    let canonical = folder.join("profile.canonical.json");
    if config.business.economy == "canonical" && canonical.is_file() {
        canonical
    } else {
        folder.join("profile.json")
    }
}
/// Select a previously verified profile by its external, trusted SHA-256 pin.
/// Call once with the unmodified base config, before constructing the router.
pub fn bind(base: &Config, dir: &Path, profile_sha256: &str) -> Result<(Config, String, usize)> {
    let lang = base.language.profile.as_str();
    ensure!(matches!(lang, "ja_JP" | "zh_CN"), "unsupported language");
    let bytes = fs::read(profile_file(dir, base))?;
    ensure!(
        format!("{:x}", Sha256::digest(&bytes)) == profile_sha256,
        "profile pin"
    );
    let p: Value = serde_json::from_slice(&bytes)?;
    let id = &p["identity"];
    ensure!(
        id["schema"] == "A23.6.asset-projection.v2" && id["language_profile"] == lang,
        "language or schema"
    );
    let cache = p["cache_key"].as_str().context("cache key")?;
    ensure!(
        cache.len() == 64 && cache.bytes().all(|b| b.is_ascii_hexdigit()),
        "bad cache id"
    );
    let spec = &p["assets"];
    let mut a = base.assets.clone();
    for (field, path) in [
        ("root", &a.root),
        ("master", &a.master),
        ("verified_manifest", &a.verified_manifest),
    ] {
        ensure!(
            Path::new(spec[field].as_str().context("base field")?) == path,
            "base field mismatch"
        );
    }
    ensure!(spec["index_route"] == a.index_route, "changed native route");
    a.index = spec["index"].as_str().context("index")?.into();
    a.route_map = spec["route_map"].as_str().context("routes")?.into();
    a.overlays.clear();
    for value in spec["overlays"].as_array().context("overlays")? {
        a.overlays
            .push(value.as_str().context("mount path")?.into());
    }
    ensure!(
        id["base_index"] == digest(&base.assets.index)?
            && id["routes_sha256"] == digest(&a.route_map)?
            && id["index_sha256"] == digest(&a.index)?,
        "index or routes"
    );
    let mut target = base.clone();
    target.assets = a;
    target.runtime.cache = base.runtime.cache.join("story").join(cache);
    target.validate()?;
    let a = &target.assets;
    let mounted = AssetMount::load(&a.root, &a.overlays, &a.route_map)?;
    let rows = p["bundles"].as_object().context("no bundles")?;
    ensure!(
        rows.len() == 16 && rows.len() == id["bundle_sha256"].as_object().context("no pins")?.len(),
        "bundle count"
    );
    for (name, row) in rows {
        let route = row["route"].as_str().context("route")?;
        let actual = mounted.routes.get(route).context("unmounted resource")?;
        ensure!(
            actual == &fs::canonicalize(row["path"].as_str().context("path")?)?
                && id["bundle_sha256"][name] == digest(actual)?,
            "wrong resource {}",
            name
        );
        ensure!(
            lang == "zh_CN" || row["derived"] == false,
            "ja_JP points at derived resource"
        );
    }
    if let Some(labels) = p.get("labels") {
        ensure!(lang == "zh_CN", "label language");
        let mut seen = std::collections::BTreeSet::new();
        for entry in labels.as_array().context("label manifest")? {
            let route = entry["route"].as_str().context("label route")?;
            let actual = mounted.routes.get(route).context("missing label")?;
            ensure!(
                seen.insert(route)
                    && *actual == fs::canonicalize(entry["path"].as_str().context("label path")?)?
                    && entry["entries"].as_u64().is_some_and(|n| n > 0)
                    && entry["sha256"] == digest(actual)?,
                "label integrity"
            );
        }
    }
    if let Some(ui) = p.get("ui") {
        ensure!(
            ui["economy"] == base.business.economy && (lang == "zh_CN" || ui["entries"] == 0),
            "unexpected localization overlay"
        );
        let file = mounted
            .routes
            .get(ui["route"].as_str().context("localization route")?)
            .context("localization mount")?;
        ensure!(
            *file == fs::canonicalize(ui["path"].as_str().context("localization path")?)?
                && id["ui_sha256"] == ui["sha256"]
                && ui["sha256"] == digest(file)?,
            "localization mismatch"
        );
    } else {
        ensure!(id.get("ui_sha256").is_none(), "missing localization record");
    }
    Ok((target, cache.to_owned(), mounted.routes.len()))
}
