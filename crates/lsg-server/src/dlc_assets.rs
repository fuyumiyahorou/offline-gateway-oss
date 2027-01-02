//! Immutable replacements bound to one exact base index and set of packs.
use super::*;
use anyhow::{Context, ensure};
use bytes::Bytes;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Overlay {
    #[serde(default)]
    gate_art: bool,
    #[serde(default)]
    gate_labels: Vec<String>,
    #[serde(default)]
    gate: crate::business::kaleidoscope::Chapters,
    packs: BTreeMap<String, String>,
    index: String,
    bundles: BTreeMap<String, String>,
    #[serde(default)]
    additions: BTreeMap<String, String>,
}
/// Optional locally compiled reader. A combined bundle is specific to one exact native overlay.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReaderOverlay {
    native: String,
    gate: crate::business::kaleidoscope::Chapters,
    gate_labels: Vec<String>,
    bundles: BTreeMap<String, String>,
}
impl ReaderOverlay {
    fn apply(self, overlay: &mut Overlay, expected: &str) -> Result<()> {
        ensure!(
            self.native == expected
                && !self.gate.is_empty()
                && overlay.gate.is_empty()
                && overlay.gate_art,
            "reader overlay mismatch"
        );
        ensure!(
            self.bundles.len() == 3
                && [
                    "Banner/DownloadBanner",
                    "ScriptActionEncrypt/01",
                    "ScriptActionEncrypt/ScriptFileList"
                ]
                .iter()
                .all(|k| self.bundles.contains_key(*k) && overlay.bundles.contains_key(*k)),
            "reader must replace exactly the script pair and atlas"
        );
        overlay.bundles.extend(self.bundles);
        overlay.gate = self.gate;
        overlay.gate_labels = self.gate_labels;
        Ok(())
    }
}
pub(crate) struct Assets {
    pub pin: String,
    pub gate_art: bool,
    pub gate_labels: Vec<String>,
    pub gate: crate::business::kaleidoscope::Chapters,
    files: BTreeMap<String, Bytes>,
}
fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
impl Assets {
    pub fn has_menu(c: &Config) -> bool {
        c.business.historical_events
            && c.assets
                .index
                .parent()
                .is_some_and(|p| p.join("gate-art/overlay.json").is_file())
    }

    pub fn load(c: &Config, lib: Option<&story_dlc::Library>) -> Result<Option<Arc<Self>>> {
        let packs = lib.map(|l| l.native_packs()).unwrap_or_default();
        let auto = c.business.story_assets.is_none();
        let root = if let Some(root) = &c.business.story_assets {
            root.canonicalize()?
        } else {
            ensure!(packs.is_empty(), "native packs require story_assets");
            if !Self::has_menu(c) {
                return Ok(None);
            }
            let parent = c
                .assets
                .index
                .parent()
                .context("asset directory")?
                .canonicalize()?;
            let root = parent.join("gate-art").canonicalize()?;
            ensure!(root.starts_with(parent), "menu outside asset directory");
            root
        };
        let read = |name: &str| -> Result<Vec<u8>> {
            let file = root.join(name).canonicalize()?;
            ensure!(file.starts_with(&root), "overlay escaped root");
            Ok(fs::read(file)?)
        };
        let raw = read("overlay.json")?;
        let mut overlay: Overlay = serde_json::from_slice(&raw)?;
        let mut identity = hash(&raw);
        let parent = c.assets.index.parent().context("index directory")?;
        let reader = parent.join("reader").join(&identity);
        if c.byo.split_gate {
            ensure!(
                overlay.gate_art && !overlay.gate.is_empty(),
                "独立万华镜组合缺少阅读目录或入口图集"
            );
        }
        let reader_root =
            if !c.byo.split_gate && !auto && c.byo.layout.is_some() && reader.try_exists()? {
                let dir = reader.canonicalize()?;
                let manifest = dir.join("reader.json").canonicalize()?;
                ensure!(
                    dir.starts_with(parent.canonicalize()?) && manifest.starts_with(&dir),
                    "external reader"
                );
                let bytes = fs::read(manifest)?;
                let extra: ReaderOverlay = serde_json::from_slice(&bytes)?;
                extra.apply(&mut overlay, &identity)?;
                identity = hash(&bytes);
                Some(dir)
            } else {
                None
            };
        let art_only = packs.is_empty() && overlay.gate.is_empty();
        if auto {
            ensure!(
                overlay.gate_art
                    && overlay.packs.is_empty()
                    && (art_only || c.byo.layout.is_some()),
                "expected menu-only overlay"
            );
        }
        if art_only {
            if !overlay.gate_art || !overlay.packs.is_empty() {
                return Ok(None);
            }
            ensure!(
                overlay.bundles.len() == 1
                    && overlay.bundles.contains_key("Banner/DownloadBanner")
                    && overlay.additions.is_empty()
                    && overlay.gate_labels.is_empty(),
                "gate-only overlay must contain exactly the banner atlas"
            );
        }
        ensure!(
            overlay.gate.is_empty()
                || (overlay.gate_labels.len() == 24
                    && overlay
                        .gate_labels
                        .iter()
                        .all(|s| (1..=24).contains(&s.chars().count()))),
            "invalid gate labels"
        );
        let base = fs::read(&c.assets.index)?;
        ensure!(
            overlay.packs == packs && overlay.index == hash(&base),
            "rebuild stale native overlay"
        );
        let db =
            Connection::open_with_flags(&c.assets.route_map, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let decoded = lsg_crypto_codec::decode_index(&base)?;
        let text = lsg_crypto_codec::validate_index(&decoded)?;
        let mut body = String::new();
        let mut files = BTreeMap::new();
        let mut pending = overlay.bundles;
        for key in overlay.additions.keys() {
            ensure!(pending.contains_key(key), "missing media digest {key}");
        }
        let required_bundles = [
            "Banner/DownloadBanner",
            "ScriptActionEncrypt/01",
            "ScriptActionEncrypt/ScriptFileList",
        ];
        let count = if art_only { 1 } else { required_bundles.len() };
        for &required in &required_bundles[..count] {
            ensure!(
                pending.contains_key(required),
                "missing native bundle {required}"
            );
        }
        for line in text.split_inclusive('\n') {
            let mut fields: Vec<_> = line.trim_end_matches('\n').split(',').collect();
            let Some(&name) = fields.get(4) else {
                body.push_str(line);
                continue;
            };
            ensure!(
                !overlay.additions.contains_key(name),
                "media collides with base index {name}"
            );
            let Some(pin) = pending.remove(name) else {
                body.push_str(line);
                continue;
            };
            ensure!(
                matches!(
                    name,
                    "Banner/DownloadBanner"
                        | "ScriptActionEncrypt/01"
                        | "ScriptActionEncrypt/ScriptFileList"
                ),
                "unexpected asset override"
            );
            let alias = format!("{}.unity3d", name.replace('/', "_"));
            let filename: String =
                db.query_row("SELECT hash FROM aliases WHERE name=?", [&alias], |row| {
                    row.get(0)
                })?;
            ensure!(
                filename
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.')
                    && !filename.starts_with('.'),
                "bad asset filename"
            );
            let blob = if let Some(dir) = &reader_root {
                let path = dir.join(&alias).canonicalize()?;
                ensure!(path.starts_with(dir), "external reader file");
                fs::read(path)?
            } else {
                read(&alias)?
            };
            ensure!(hash(&blob) == pin, "invalid bundle digest {name}");
            let size = blob.len().to_string();
            let crc = crc32fast::hash(&blob).to_string();
            fields[2] = &size;
            fields[3] = &crc;
            body.push_str(&fields.join(","));
            if line.ends_with('\n') {
                body.push('\n')
            }
            let bytes = Bytes::from(blob);
            files.insert(alias, bytes.clone());
            files.insert(filename, bytes);
        }
        let expected = if packs.is_empty() {
            Default::default()
        } else {
            lib.context("missing library")?.native_media()?
        };
        ensure!(
            expected.iter().eq(overlay.additions.keys()),
            "native media set mismatch"
        );
        if !expected.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        for (path, filename) in overlay.additions {
            let pin = pending.remove(&path).context("missing media digest")?;
            let audio = path.starts_with("Audio/");
            let alias = if audio {
                path.replace('/', "_")
            } else {
                format!("{}.unity3d", path.replace('/', "_"))
            };
            ensure!(
                if audio {
                    filename.len() == 32 && filename.bytes().all(|c| c.is_ascii_hexdigit())
                } else {
                    filename.len() == 44
                        && filename.ends_with(".bin")
                        && filename.as_bytes()[..40].iter().all(u8::is_ascii_hexdigit)
                },
                "invalid media route"
            );
            let collision: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM aliases WHERE name=?1 OR hash=?2 UNION ALL SELECT 1 FROM files WHERE name=?2)",
                [&alias, &filename],
                |row| row.get(0),
            )?;
            ensure!(
                !collision && !files.contains_key(&filename) && !files.contains_key(&alias),
                "media collides with existing route"
            );
            let blob = read(&alias)?;
            ensure!(!audio || blob.starts_with(b"CPK "), "expected CPK");
            ensure!(
                !blob.is_empty() && hash(&blob) == pin,
                "invalid media digest"
            );
            body.push_str(&format!(
                "1,SYSTEM,{},{},{}\n",
                blob.len(),
                crc32fast::hash(&blob),
                path
            ));
            let bytes = Bytes::from(blob);
            files.insert(alias, bytes.clone());
            files.insert(filename, bytes);
        }
        ensure!(pending.is_empty(), "unknown asset overlay");
        let pin = mount_media(c, &base, &db, &mut body, &mut files, identity)?;
        let encoded = lsg_crypto_codec::encode_index(&format!(
            "~{}\n{body}",
            crc32fast::hash(body.as_bytes())
        ))?;
        files.insert("AssetStorage.txt".into(), encoded.into());
        Ok(Some(Arc::new(Self {
            pin,
            gate_art: overlay.gate_art,
            gate: overlay.gate,
            gate_labels: overlay.gate_labels,
            files,
        })))
    }
    pub(crate) fn check_routes(
        &self,
        c: &Config,
        patches: &crate::business::pack::patches::Layer,
    ) -> Result<()> {
        let prefix = c
            .assets
            .index_route
            .strip_suffix("AssetStorage.txt")
            .context("asset prefix")?;
        for route in patches.files.keys() {
            if !c.byo.split_gate && patches.mod_routes.contains(route) {
                continue;
            }
            ensure!(
                route != &c.assets.index_route,
                "uncomposed asset index override"
            );
            let file = route
                .strip_prefix(prefix)
                .or_else(|| route.strip_prefix(ANDROID_PREFIX));
            ensure!(
                !file.is_some_and(|name| self.files.contains_key(name)),
                "patch would shadow mounted DLC asset"
            );
        }
        Ok(())
    }
    pub fn layer(self: Arc<Self>, router: Router, c: &Config) -> Result<Router> {
        let prefix = c
            .assets
            .index_route
            .strip_suffix("AssetStorage.txt")
            .context("asset prefix")?
            .to_owned();
        Ok(
            router.layer(middleware::from_fn(move |req: Request, next: Next| {
                let uri = req.uri().path();
                let name = uri
                    .strip_prefix(&prefix)
                    .or_else(|| uri.strip_prefix(ANDROID_PREFIX))
                    .or_else(|| (uri == "/AssetStorage.txt").then_some("AssetStorage.txt"));
                let file = name.and_then(|n| {
                    self.files
                        .get(n)
                        .map(|f| (n == "AssetStorage.txt", f.clone()))
                });
                async move {
                    if let Some((index, bytes)) = file {
                        if std::env::var_os("LSG_ROUTE_RECEIPTS").is_some() {
                            eprintln!(
                                "{}",
                                serde_json::json!({"dlc_bytes":bytes.len(),"sha256":hash(&bytes)})
                            );
                        }
                        let mut builder = Response::builder()
                            .header(
                                "content-type",
                                if index {
                                    "text/plain"
                                } else {
                                    "application/octet-stream"
                                },
                            )
                            .header("content-length", bytes.len());
                        let body = match *req.method() {
                            axum::http::Method::GET => axum::body::Body::from(bytes),
                            axum::http::Method::HEAD => axum::body::Body::empty(),
                            _ => {
                                builder = Response::builder().status(405);
                                axum::body::Body::empty()
                            }
                        };
                        return builder.body(body).expect("static native response");
                    }
                    next.run(req).await
                }
            })),
        )
    }
}

#[derive(Deserialize)]
struct Media {
    index: String,
    routes: BTreeMap<String, Route>,
}
#[derive(Deserialize)]
struct Route {
    file: String,
    sha256: String,
    line: String,
    replace: bool,
    size: usize,
}
fn mount_media(
    c: &Config,
    base: &[u8],
    db: &Connection,
    body: &mut String,
    files: &mut BTreeMap<String, Bytes>,
    mut pin: String,
) -> Result<String> {
    for story in &c.business.story_mounts {
        let Some(parent) = story.parent() else {
            continue;
        };
        let root = parent
            .join("expansion")
            .join(story.file_name().context("missing story name")?);
        if !root.try_exists()? {
            continue;
        }
        let root = root.canonicalize()?;
        ensure!(
            root.starts_with(parent.canonicalize()?),
            "expansion escaped package"
        );
        let read = |name: &str| -> Result<Vec<u8>> {
            let path = root.join(name).canonicalize()?;
            ensure!(path.starts_with(&root), "escaped expansion file");
            Ok(fs::read(path)?)
        };
        let manifest: serde_json::Value = serde_json::from_slice(&read("manifest.json")?)?;
        let Some(expected) = manifest.get("media") else {
            continue;
        };
        let raw = read("media.json")?;
        let digest = hash(&raw);
        ensure!(expected.as_str() == Some(digest.as_str()), "media digest");
        let media: Media = serde_json::from_slice(&raw)?;
        ensure!(media.index == hash(base), "media base changed");
        pin = hash(format!("{pin}{digest}").as_bytes());
        let mut changes = BTreeMap::new();
        for (key, row) in media.routes {
            let f = &row.file;
            ensure!(
                f.len() == 44
                    && f.ends_with(".bin")
                    && f.as_bytes()[..40].iter().all(u8::is_ascii_hexdigit),
                "bad expansion filename"
            );
            let fields: Vec<_> = row.line.split(',').collect();
            ensure!(
                !row.line.chars().any(char::is_control)
                    && (5..=6).contains(&fields.len())
                    && fields[0] == "1"
                    && fields[4] == key
                    && key.split('/').all(|s| !s.is_empty()
                        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')),
                "bad expansion entry"
            );
            let alias = format!("{}.unity3d", key.replace('/', "_"));
            let exists: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM aliases WHERE name=? AND hash=?)",
                [&alias, f],
                |r| r.get(0),
            )?;
            if row.replace {
                ensure!(
                    exists
                        && matches!(
                            key.as_str(),
                            "SummonBanners/DownloadSummonBanner"
                                | "Faces/DownloadFace"
                                | "EquipFaces/DownloadEquipFace"
                                | "FaceBattle/DownloadFaceBattle"
                                | "Coins/DownloadCoin"
                        ),
                    "unexpected shared atlas"
                );
            } else {
                let occupied:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM aliases WHERE name=?1 OR hash=?2 UNION ALL SELECT 1 FROM files WHERE name=?2)",[&alias,f],|r|r.get(0))?;
                ensure!(
                    !occupied
                        && (matches!(
                            key.split('/').next(),
                            Some(
                                "Bg" | "Servants"
                                    | "CharaFigure"
                                    | "CharaGraph"
                                    | "NarrowFigure"
                                    | "NoblePhantasm"
                            )
                        ) || is_weapon_effect(&key)),
                    "expansion route collision"
                );
            }
            let blob = read(&format!("media/{f}"))?;
            ensure!(
                blob.len() == row.size
                    && fields[2] == row.size.to_string()
                    && fields[3] == crc32fast::hash(&blob).to_string()
                    && hash(&blob) == row.sha256,
                "invalid expansion asset"
            );
            let data = Bytes::from(blob);
            ensure!(
                files.insert(alias, data.clone()).is_none()
                    && files.insert(f.clone(), data).is_none(),
                "conflicting story media"
            );
            changes.insert(key, row);
        }
        let mut merged = String::with_capacity(body.len());
        for line in body.lines() {
            if let Some(k) = line.split(',').nth(4)
                && let Some(row) = changes.remove(k)
            {
                ensure!(row.replace, "existing expansion key");
                merged.push_str(&row.line);
            } else {
                merged.push_str(line);
            }
            merged.push('\n');
        }
        for row in changes.values() {
            ensure!(!row.replace, "missing shared atlas");
            merged.push_str(&row.line);
            merged.push('\n');
        }
        *body = merged;
    }
    Ok(pin)
}

fn is_weapon_effect(key: &str) -> bool {
    key.strip_prefix("Effect/weapon/").is_some_and(|id| {
        id.parse::<i32>()
            .is_ok_and(|n| n > 0 && n.to_string() == id)
    })
}

#[test]
fn only_numbered_weapon_effects_are_admitted() {
    assert!(is_weapon_effect("Effect/weapon/9910"));
    for key in [
        "Effect/weapon/",
        "Effect/weapon/01",
        "Effect/weapon/0",
        "Effect/weapon/-3",
        "Effect/weapon/2/sub",
        "Effect/other/9",
        "Effect/weapon/2147483648",
    ] {
        assert!(!is_weapon_effect(key));
    }
}

#[cfg(test)]
mod reader_tests {
    use super::*;
    #[test]
    fn reader_requires_exact_native_manifest_and_bundle_set() -> Result<()> {
        let mut base: Overlay = serde_json::from_str(
            r#"{"gate_art":true,"index":"","packs":{},"bundles":{"Banner/DownloadBanner":"a","ScriptActionEncrypt/01":"b","ScriptActionEncrypt/ScriptFileList":"c"}}"#,
        )?;
        let reader = || {
            serde_json::from_str::<ReaderOverlay>(
                r#"{"native":"pin","gate":{"1":[[2,3]]},"gate_labels":[],"bundles":{"Banner/DownloadBanner":"d","ScriptActionEncrypt/01":"e","ScriptActionEncrypt/ScriptFileList":"f"}}"#,
            )
        };
        assert!(reader()?.apply(&mut base, "other").is_err());
        let mut malformed = reader()?;
        malformed.bundles.insert("unexpected".into(), "x".into());
        assert!(malformed.apply(&mut base, "pin").is_err());
        reader()?.apply(&mut base, "pin")?;
        assert_eq!(base.bundles["Banner/DownloadBanner"], "d");
        assert!(reader()?.apply(&mut base, "pin").is_err());
        Ok(())
    }
}

#[test]
fn split_gate_requires_one_explicit_language_and_package_set() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let cfg = tmp.path().join("config.toml");
    let data = tmp.path().join("data");
    fs::create_dir_all(data.join("base"))?;
    let gate = data.join("dlc/kaleidoscope-gate");
    let standalone = gate.join("standalone/zh_CN/offline_boosted");
    fs::create_dir_all(&standalone)?;
    fs::write(standalone.join("overlay.json"), "{}")?;
    let only = Config::load(&cfg)?;
    assert!(only.byo.split_gate);
    assert_eq!(only.business.story_assets.as_ref(), Some(&standalone));
    for id in ["module-b", "module-a"] {
        let folder = data.join("dlc").join(id).join("chapter");
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("dlc.json"), "{}")?;
    }
    assert_eq!(
        Config::load(&cfg)?.business.story_assets,
        Some(standalone.clone())
    );
    let combined = gate.join("combined/zh_CN/offline_boosted/module-a+module-b/native");
    fs::create_dir_all(&combined)?;
    fs::write(combined.join("overlay.json"), "{}")?;
    let full = Config::load(&cfg)?;
    assert_eq!(full.business.story_mounts.len(), 2);
    assert_eq!(full.business.story_assets, Some(combined));
    fs::write(&cfg, "language = \"ja_JP\"")?;
    assert!(Config::load(&cfg)?.business.story_assets.is_none());
    Ok(())
}

#[test]
fn public_layout_opts_in_to_fsn_before_resolving_the_overlay() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let cfg = tmp.path().join("config.toml");
    let data = tmp.path().join("data");
    fs::create_dir_all(data.join("base"))?;
    let dlc = data.join("dlc");
    let combined = dlc.join("kaleidoscope-gate/combined/zh_CN/offline_boosted");
    let basic = combined.join("nameless-corridor/native");
    let full = combined.join("fsn+nameless-corridor/native");
    let chapter = dlc.join("nameless-corridor/chapter");
    fs::create_dir_all(&chapter)?;
    fs::write(chapter.join("dlc.json"), "{}")?;
    fs::create_dir_all(&full)?;
    fs::write(full.join("overlay.json"), "{}")?;
    fs::write(&cfg, "enable_fsn = true")?;
    assert!(Config::load(&cfg)?.business.story_assets.is_none());
    let extra = dlc.join("fsn/chapter");
    fs::create_dir_all(&extra)?;
    fs::write(extra.join("dlc.json"), "{}")?;
    fs::remove_file(&cfg)?;
    assert!(Config::load(&cfg)?.business.story_assets.is_none());
    fs::create_dir_all(&basic)?;
    fs::write(basic.join("overlay.json"), "{}")?;
    for text in [None, Some("enable_fsn = false")] {
        if let Some(text) = text {
            fs::write(&cfg, text)?;
        }
        let default = Config::load(&cfg)?;
        assert_eq!(default.business.story_assets.as_ref(), Some(&basic));
        assert_eq!(
            default.business.story_mounts,
            std::slice::from_ref(&chapter)
        );
        assert!(!default.byo.dlc_media_keys.contains_key(&dlc.join("fsn")));
    }
    fs::write(&cfg, "enable_fsn = true")?;
    let enabled = Config::load(&cfg)?;
    assert_eq!(enabled.business.story_assets, Some(full.clone()));
    assert_eq!(enabled.business.story_mounts, [extra, chapter]);
    fs::write(&cfg, "[dlc]\nfsn=true\nnameless-corridor=true")?;
    assert_eq!(Config::load(&cfg)?.business.story_assets, Some(full));
    fs::create_dir_all(dlc.join("broken"))?;
    fs::write(&cfg, "[dlc]\nfsn=false")?;
    let partial = Config::load(&cfg)?;
    assert_eq!(partial.business.story_assets, Some(basic));
    assert_eq!(partial.byo.skipped_dlc, ["broken"]);
    fs::write(&cfg, "[dlc]\nkaleidoscope-gate=false")?;
    assert!(Config::load(&cfg)?.business.story_assets.is_none());
    assert!(enabled.byo.dlc_media_keys.contains_key(&dlc.join("fsn")));
    Ok(())
}
