//! Immutable, process-wide inputs shared by worker threads.
mod discovery;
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
fn load_labels(byo: &lsg_config::Byo) -> Result<BTreeMap<String, String>> {
    let Some(path) = &byo.labels else {
        ensure!(
            byo.labels_sha256.is_none(),
            "byo.labels_sha256 requires byo.labels"
        );
        return Ok(BTreeMap::new());
    };
    let raw = std::fs::read(path).context("cannot read byo.labels")?;
    if let Some(expected) = byo.labels_sha256.as_deref() {
        use sha2::{Digest, Sha256};
        ensure!(
            expected.len() == 64 && expected.bytes().all(|v| v.is_ascii_hexdigit()),
            "byo.labels_sha256 must contain exactly 64 hexadecimal characters"
        );
        let actual = format!("{:x}", Sha256::digest(&raw));
        ensure!(
            actual.eq_ignore_ascii_case(expected),
            "byo.labels_sha256 mismatch: restore the verified labels file for this pack"
        );
    }
    serde_json::from_slice(&raw).context("expected a JSON string dictionary in byo.labels")
}

#[test]
fn check_label_file_before_install() -> Result<()> {
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("labels.json");
    let data = br#"{"serviceError":"fixtureFlag"}"#;
    std::fs::write(&file, data)?;
    let mut byo = lsg_config::Byo::default();
    assert!(load_labels(&byo)?.is_empty());
    byo.labels_sha256 = Some(format!("{:X}", Sha256::digest(data)));
    assert!(load_labels(&byo).is_err());
    byo.labels = Some(file.clone());
    assert_eq!(load_labels(&byo)?["serviceError"], "fixtureFlag");
    std::fs::write(&file, br#"{"serviceError":"otherFlag"}"#)?;
    assert!(
        load_labels(&byo)
            .unwrap_err()
            .to_string()
            .contains("mismatch")
    );
    for invalid in ["", "00", &"z".repeat(64)] {
        byo.labels_sha256 = Some(invalid.into());
        assert!(load_labels(&byo).is_err());
    }
    byo.labels_sha256 = None;
    assert_eq!(load_labels(&byo)?["serviceError"], "otherFlag");
    Ok(())
}

pub fn install(config: &Config) -> Result<()> {
    install_with_report(config, false)
}

pub fn install_with_report(config: &Config, report: bool) -> Result<()> {
    let mut windows: Vec<[i64; 3]> = match &config.byo.historical_windows {
        Some(path) if path.try_exists()? => serde_json::from_slice(&std::fs::read(path)?)?,
        _ => vec![],
    };
    windows.sort_by_key(|r| (r[0], r[1]));
    ensure!(
        windows.windows(2).all(|w| w[0][..2] != w[1][..2]),
        "duplicate window"
    );
    let labels = discovery::resolve(config, load_labels(&config.byo)?, report)?;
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
/// Alternate locale keys fall back to the neutral label for small packs.
pub fn alternate(key: &'static str) -> &'static str {
    LABELS
        .get()
        .and_then(|m| m.get(&format!("{key} alternate")))
        .map_or_else(|| label(key), String::as_str)
}

const FIRST: &str = "offline-intro-first-support-v1";
const REQUIRED: &[&str] = &[
    FIRST,
    "offline-intro-first-support-formation-v1",
    "offline-pre-russia-starter-growth-v2",
    "offline-starter-first-native-np-unlock-v1",
    "chapter_scaleCapability",
    "c-chapter_scale-user-confirmed-capability-v1",
    "offline-main-chapter_scale-source-",
    "offline-local-workshop-v1",
    "offline-catalog-daily-multiple-chests-v1",
    "Expiry marker",
    "serviceError",
];

fn validate_tags(tags: &BTreeMap<String, String>, rule: &str, origin: Option<&str>) -> Result<()> {
    let mut errors = Vec::new();
    let external = rule != FIRST;
    for &key in REQUIRED {
        let value = tags.get(key).map(String::as_str);
        if value.is_some_and(|v| v.trim().is_empty() || v.trim() != v)
            || (external && matches!(key, FIRST | discovery::FORMATION) && value.is_none())
        {
            errors.push(format!("missing or blank byo.labels[{key}]"));
        }
    }
    if rule.is_empty() || tags.get(FIRST).map_or(FIRST, String::as_str) != rule {
        errors.push(format!(
            "byo.labels[{FIRST}] must match the packed tutorial policy offline_rule"
        ));
    }
    if external && origin.is_none() {
        errors.push("set byo.script_origin from the narrative metadata".into());
    }
    for key in ["serviceError", "chapter_scaleCapability"] {
        if tags.get(key).is_some_and(|v| {
            v.contains('.') || v == "notificationType" || v == "myDeck" || v == "userSvt"
        }) {
            errors.push(format!("invalid or conflicting field byo.labels[{key}]"));
        }
    }
    ensure!(
        errors.is_empty(),
        "BYO compatibility check failed: {}",
        errors.join(", ")
    );
    Ok(())
}

pub(crate) fn validate_models(teaching: Option<&serde_json::Value>) -> Result<()> {
    let Some(data) = teaching else { return Ok(()) };
    let models = data["models"].as_array().context("tutorial models")?;
    let Some(first) = models
        .iter()
        .find(|m| m["key"][0] == 1000003 && m["key"][1] == 1)
    else {
        // A standalone introductory battle has no support contract.
        ensure!(
            models.len() == 1
                && models[0]["key"] == serde_json::json!([1000000, 1])
                && models[0]["dream_party"].is_object(),
            "missing first tutorial support model"
        );
        return Ok(());
    };
    let rule = first["npc_support"]["policy"]["offline_rule"]
        .as_str()
        .context("missing first tutorial support policy offline_rule")?;
    validate_tags(
        LABELS.get().unwrap_or(&BTreeMap::new()),
        rule,
        SCRIPT.get().map(String::as_str),
    )
}

#[test]
fn external_policy_requires_matching_support_and_formation() -> Result<()> {
    let mut tags = BTreeMap::new();
    validate_tags(&tags, FIRST, None)?;
    let err = validate_tags(&tags, "fixture-support", None)
        .unwrap_err()
        .to_string();
    for k in [FIRST, discovery::FORMATION] {
        assert!(err.contains(k));
        tags.insert(k.into(), k.into());
    }
    assert!(validate_tags(&tags, "fixture-support", Some("https://example.invalid")).is_err());
    tags.insert(FIRST.into(), "fixture-support".into());
    validate_tags(&tags, "fixture-support", Some("https://example.invalid"))?;
    for key in [FIRST, discovery::FORMATION] {
        let mut partial = tags.clone();
        partial.remove(key);
        assert!(
            validate_tags(&partial, "fixture-support", Some("https://example.invalid")).is_err()
        );
    }
    Ok(())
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
