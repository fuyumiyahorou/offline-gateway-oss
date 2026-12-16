use anyhow::{Context, Result, ensure};
use std::{collections::BTreeMap, sync::OnceLock};

pub struct CodecKeys {
    pub master: [u8; 32],
    pub material: [u8; 64],
    pub cache_keys: BTreeMap<String, Vec<String>>,
    pub index_header: String,
}
pub trait CodecKeyProvider {
    fn load_keys(&self) -> Result<CodecKeys>;
}
static KEYS: OnceLock<CodecKeys> = OnceLock::new();
pub fn install(provider: &dyn CodecKeyProvider) -> Result<()> {
    let value = provider.load_keys()?;
    ensure!(
        value.index_header.starts_with('@')
            && value.index_header.ends_with(',')
            && !value.index_header.contains(['\n', '\r']),
        "invalid index header"
    );
    ensure!(
        value
            .cache_keys
            .iter()
            .all(|(k, v)| !k.is_empty() && !v.is_empty() && v.iter().all(|s| !s.is_empty())),
        "invalid row index"
    );
    KEYS.set(value)
        .map_err(|_| anyhow::anyhow!("codec already initialized"))
}
pub(crate) fn keys() -> Result<&'static CodecKeys> {
    #[cfg(test)]
    KEYS.get_or_init(|| CodecKeys {
        master: [0; 32],
        material: [0; 64],
        cache_keys: BTreeMap::from([
            ("userItem".into(), vec!["userId".into(), "itemId".into()]),
            ("userQuest".into(), vec!["userId".into(), "questId".into()]),
            ("userGacha".into(), vec!["userId".into(), "gachaId".into()]),
        ]),
        index_header: "@LocalDataVersion1,".into(),
    });
    KEYS.get().context("install a codec key provider first")
}
#[test]
fn index_round_trip() -> Result<()> {
    let body = "@LocalDataVersion1,1\nsample,12\n";
    let text = format!("~{}\n{body}", crc32fast::hash(body.as_bytes()));
    assert_eq!(crate::decode_index(&crate::encode_index(&text)?)?, text);
    Ok(())
}
