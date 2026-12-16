//! Immutable, process-wide inputs shared by worker threads.
use anyhow::{Context, Result, ensure};
use lsg_config::{Codec, Config};
use lsg_crypto_codec::{CodecKeyProvider, CodecKeys};
use std::{collections::BTreeMap, path::PathBuf, sync::OnceLock};
static SCRIPT: OnceLock<String> = OnceLock::new();
pub fn script_origin() -> &'static str {
    SCRIPT
        .get()
        .map_or("https://example.invalid", String::as_str)
}
static LABELS: OnceLock<BTreeMap<String, String>> = OnceLock::new();
static WINDOWS: OnceLock<Vec<[i64; 3]>> = OnceLock::new();

fn hex<const N: usize>(
    name: &str,
    inline: &Option<String>,
    file: &Option<PathBuf>,
) -> Result<[u8; N]> {
    ensure!(
        inline.is_none() || file.is_none(),
        "duplicate source for {name}"
    );
    let raw = match std::env::var(name) {
        Ok(v) => v,
        Err(std::env::VarError::NotPresent) => match file {
            Some(p) => std::fs::read_to_string(p)?,
            None => inline.clone().with_context(|| format!("missing {name}"))?,
        },
        Err(e) => return Err(e.into()),
    };
    let raw = raw.trim();
    ensure!(
        raw.len() == 2 * N && raw.is_ascii(),
        "wrong length for {name}"
    );
    let mut result = [0; N];
    for (i, v) in result.iter_mut().enumerate() {
        *v = u8::from_str_radix(&raw[2 * i..2 * i + 2], 16)
            .with_context(|| format!("invalid hex for {name}"))?;
    }
    Ok(result)
}
struct Inputs<'a>(&'a Codec);
impl CodecKeyProvider for Inputs<'_> {
    fn load_keys(&self) -> Result<CodecKeys> {
        let c = self.0;
        Ok(CodecKeys {
            master: hex("LSG_CODEC_MASTER_KEY", &c.codec_master_key, &c.key_file)?,
            material: hex(
                "LSG_CODEC_MATERIAL_HEX",
                &c.codec_material_hex,
                &c.material_file,
            )?,
            index_header: c
                .index_header
                .clone()
                .unwrap_or_else(|| "@LocalDataVersion1,".into()),
            cache_keys: match &c.cache_keys {
                Some(p) => serde_json::from_slice(&std::fs::read(p)?)?,
                None => BTreeMap::new(),
            },
        })
    }
}
pub fn install(config: &Config) -> Result<()> {
    let mut windows: Vec<[i64; 3]> = match &config.byo.historical_windows {
        Some(path) if path.try_exists()? => serde_json::from_slice(&std::fs::read(path)?)?,
        _ => vec![],
    };
    windows.sort_by_key(|r| (r[0], r[1]));
    ensure!(
        windows.windows(2).all(|w| w[0][..2] != w[1][..2]),
        "duplicate window"
    );
    let labels = match &config.byo.labels {
        Some(path) => serde_json::from_slice(&std::fs::read(path)?)?,
        None => BTreeMap::new(),
    };
    lsg_crypto_codec::install(&Inputs(&config.codec))?;
    if let Some(origin) = &config.byo.script_origin {
        SCRIPT
            .set(origin.clone())
            .map_err(|_| anyhow::anyhow!("already initialized"))?;
    }
    WINDOWS
        .set(windows)
        .map_err(|_| anyhow::anyhow!("already initialized"))?;
    LABELS
        .set(labels)
        .map_err(|_| anyhow::anyhow!("already initialized"))?;
    Ok(())
}
pub fn label(key: &'static str) -> &'static str {
    display(key)
}
pub fn display(key: &str) -> &str {
    LABELS
        .get()
        .and_then(|m| m.get(key))
        .map_or(key, String::as_str)
}
pub fn windows() -> &'static [[i64; 3]] {
    WINDOWS.get().map_or(&[], Vec::as_slice)
}
#[cfg(test)]
pub(crate) fn synthetic() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        struct Test;
        impl CodecKeyProvider for Test {
            fn load_keys(&self) -> Result<CodecKeys> {
                Ok(CodecKeys {
                    master: [0; 32],
                    material: [0; 64],
                    index_header: "@LocalDataVersion1,".into(),
                    cache_keys: BTreeMap::from([(
                        "userItem".into(),
                        vec!["userId".into(), "itemId".into()],
                    )]),
                })
            }
        }
        lsg_crypto_codec::install(&Test).unwrap();
    });
}
