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
    packs: BTreeMap<String, String>,
    index: String,
    bundles: BTreeMap<String, String>,
}
pub(crate) struct Assets {
    pub pin: String,
    files: BTreeMap<String, Bytes>,
}
fn hash(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
impl Assets {
    pub fn load(c: &Config, lib: &story_dlc::Library) -> Result<Option<Arc<Self>>> {
        let packs = lib.native_packs();
        if packs.is_empty() {
            return Ok(None);
        }
        let root = c
            .business
            .story_assets
            .as_ref()
            .context("native packs require story_assets")?
            .canonicalize()?;
        let read = |name: &str| -> Result<Vec<u8>> {
            let file = root.join(name).canonicalize()?;
            ensure!(file.starts_with(&root), "overlay escaped root");
            Ok(fs::read(file)?)
        };
        let raw = read("overlay.json")?;
        let overlay: Overlay = serde_json::from_slice(&raw)?;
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
        for required in [
            "Banner/DownloadBanner",
            "ScriptActionEncrypt/01",
            "ScriptActionEncrypt/ScriptFileList",
        ] {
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
        ensure!(pending.is_empty(), "unknown asset overlay");
        let encoded = lsg_crypto_codec::encode_index(&format!(
            "~{}\n{body}",
            crc32fast::hash(body.as_bytes())
        ))?;
        files.insert("AssetStorage.txt".into(), encoded.into());
        Ok(Some(Arc::new(Self {
            pin: hash(&raw),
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
