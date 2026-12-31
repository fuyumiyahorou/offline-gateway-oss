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
        let overlay: Overlay = serde_json::from_slice(&raw)?;
        let art_only = packs.is_empty() && overlay.gate.is_empty();
        if auto {
            ensure!(
                art_only && overlay.gate_art && overlay.packs.is_empty(),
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
            let blob = read(&alias)?;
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
        let encoded = lsg_crypto_codec::encode_index(&format!(
            "~{}\n{body}",
            crc32fast::hash(body.as_bytes())
        ))?;
        files.insert("AssetStorage.txt".into(), encoded.into());
        Ok(Some(Arc::new(Self {
            pin: hash(&raw),
            gate_art: overlay.gate_art,
            gate: overlay.gate,
            gate_labels: overlay.gate_labels,
            files,
        })))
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
