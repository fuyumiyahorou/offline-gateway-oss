//! Native offline resource and response codecs. No network client.
mod provider;
use provider::keys;
pub use provider::{CodecKeyProvider, CodecKeys, install};
pub mod auth;
pub mod battle;
pub mod cache;
pub mod master_stream;
pub mod rijndael;
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{
    Compression, GzBuilder,
    read::{GzDecoder, ZlibDecoder},
    write::ZlibEncoder,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
pub const LIMIT: usize = 256 * 1024 * 1024;
pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
pub fn bounded(reader: impl Read) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    reader.take((LIMIT + 1) as u64).read_to_end(&mut out)?;
    ensure!(out.len() <= LIMIT, "decompression limit");
    Ok(out)
}
pub fn gzip(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = GzBuilder::new()
        .mtime(0)
        .operating_system(3)
        .write(Vec::new(), Compression::fast());
    out.write_all(data)?;
    Ok(out.finish()?)
}
pub fn zlib(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = ZlibEncoder::new(Vec::new(), Compression::fast());
    out.write_all(data)?;
    Ok(out.finish()?)
}
pub fn unzlib(data: &[u8]) -> Result<Vec<u8>> {
    bounded(ZlibDecoder::new(data))
}
pub fn encode_master(plain: &[u8]) -> Result<String> {
    ensure!(!plain.is_empty() && plain.len() <= LIMIT, "master length");
    let mut hash = Sha256::new();
    hash.update(b"explicit offline entry projection");
    hash.update(plain);
    let iv: [u8; 32] = hash.finalize().into();
    let mut out = iv.to_vec();
    out.extend(rijndael::cbc(
        &rijndael::pad(&gzip(plain)?),
        &keys()?.master,
        &iv,
        true,
    )?);
    Ok(STANDARD.encode(out))
}
pub fn decode_master(encoded: &[u8]) -> Result<Vec<u8>> {
    ensure!(encoded.len() <= LIMIT * 2, "encoded size");
    let raw = STANDARD.decode(encoded)?;
    ensure!(
        raw.len() >= 64 && raw.len() <= LIMIT && raw.len().is_multiple_of(32),
        "master wire size"
    );
    let data = rijndael::cbc(&raw[32..], &keys()?.master, raw[..32].try_into()?, false)?;
    bounded(GzDecoder::new(rijndael::unpad(&data)?))
}
fn index_material() -> Result<([u8; 32], [u8; 32])> {
    let material = &keys()?.material;
    let mut k = [0; 32];
    let mut iv = [0; 32];
    for i in 0..32 {
        k[i] = material[2 * i];
        iv[i] = material[2 * i + 1];
    }
    Ok((k, iv))
}
pub fn validate_index(text: &str) -> Result<&str> {
    ensure!(
        text.len() <= 16 * 1024 * 1024 && !text.contains('\r'),
        "index LF/size"
    );
    let (header, body) = text
        .split_once('\n')
        .ok_or_else(|| anyhow::anyhow!("index header"))?;
    let sum: u32 = header
        .strip_prefix('~')
        .ok_or_else(|| anyhow::anyhow!("checksum"))?
        .parse()?;
    ensure!(
        crc32fast::hash(body.as_bytes()) == sum && body.starts_with(&keys()?.index_header),
        "index checksum/version"
    );
    Ok(body)
}
pub fn encode_index(text: &str) -> Result<Vec<u8>> {
    validate_index(text)?;
    let bytes: Vec<u8> = text.bytes().map(|x| x ^ 255).collect();
    let mut bz = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    bz.write_all(&bytes)?;
    let (key, iv) = index_material()?;
    Ok(STANDARD
        .encode(rijndael::cbc(
            &rijndael::pad(&bz.finish()?),
            &key,
            &iv,
            true,
        )?)
        .into_bytes())
}
pub fn decode_index(encoded: &[u8]) -> Result<String> {
    ensure!(encoded.len() <= LIMIT, "index wire size");
    let raw = STANDARD.decode(encoded)?;
    let (key, iv) = index_material()?;
    let padded = rijndael::cbc(&raw, &key, &iv, false)?;
    let data = rijndael::unpad(&padded)?;
    let plain = if data.starts_with(b"BZh") {
        bounded(bzip2::read::BzDecoder::new(data))?
    } else {
        bounded(GzDecoder::new(data))?
    };
    let mut plain: Vec<u8> = plain.into_iter().map(|x| x ^ 255).collect();
    while plain.last() == Some(&0) {
        plain.pop();
    }
    let text = String::from_utf8(plain)?;
    let text = text.trim_start_matches('\u{feff}').to_string();
    validate_index(&text)?;
    Ok(text)
}
pub fn msgpack_encode(value: &Value) -> Result<Vec<u8>> {
    Ok(rmp_serde::to_vec_named(value)?)
}
pub fn msgpack_decode(data: &[u8]) -> Result<Value> {
    ensure!(data.len() <= LIMIT, "msgpack size");
    Ok(rmp_serde::from_slice(data)?)
}
pub fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(o) => {
            let mut keys: Vec<_> = o.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|k| (k.clone(), canonical(&o[k])))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(canonical).collect()),
        v => v.clone(),
    }
}
pub fn json_encode(value: &Value) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&CanonicalJson(value, None))?)
}
/// Encode sorted JSON by borrowing rows; do not build a second decoded tree.
struct CanonicalJson<'a>(&'a Value, Option<&'a str>);
impl serde::Serialize for CanonicalJson<'_> {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::{SerializeMap, SerializeSeq};
        match self.0 {
            Value::Object(object) => {
                // Preserve canonical key order without hashing every key again.
                let mut entries: Vec<_> = object
                    .iter()
                    .filter(|(k, _)| self.1 != Some(k.as_str()))
                    .collect();
                entries.sort_unstable_by_key(|(k, _)| *k);
                let mut map = serializer.serialize_map(Some(entries.len()))?;
                for (key, value) in entries {
                    map.serialize_entry(key, &CanonicalJson(value, None))?;
                }
                map.end()
            }
            Value::Array(values) => {
                let mut sequence = serializer.serialize_seq(Some(values.len()))?;
                for value in values {
                    sequence.serialize_element(&CanonicalJson(value, None))?;
                }
                sequence.end()
            }
            value => serde::Serialize::serialize(value, serializer),
        }
    }
}
/// A sealed object's digest omits its top-level seal, retaining nested keys.
pub fn json_encode_without(value: &Value, key: &str) -> Result<Vec<u8>> {
    ensure!(value.is_object(), "sealed JSON object required");
    Ok(serde_json::to_vec(&CanonicalJson(value, Some(key)))?)
}
pub fn parse_form(data: &str) -> Result<serde_json::Map<String, Value>> {
    ensure!(data.len() <= 4 * 1024 * 1024, "form size");
    for (i, x) in data.bytes().enumerate() {
        if x == b'%' {
            ensure!(
                data.as_bytes()
                    .get(i + 1..i + 3)
                    .is_some_and(|b| b.iter().all(u8::is_ascii_hexdigit)),
                "bad percent escape"
            );
        }
    }
    if !data.is_empty() {
        for pair in data.split('&') {
            ensure!(pair.contains('='), "form pair must contain equals");
        }
    }
    percent_encoding::percent_decode_str(&data.replace('+', " ")).decode_utf8()?;
    let mut result = serde_json::Map::new();
    for (k, v) in form_urlencoded::parse(data.as_bytes()) {
        ensure!(
            result.len() < 128 && !result.contains_key(k.as_ref()),
            "duplicate/large form"
        );
        let decoded = serde_json::from_str(&v).unwrap_or(Value::String(v.into_owned().into()));
        result.insert(k.into_owned(), decoded);
    }
    Ok(result)
}
pub fn auth_digest(scope: u64, auth_key: &str) -> String {
    digest(&serde_json::to_vec(&serde_json::json!([scope, auth_key])).expect("scalar JSON"))
}
pub fn verify_digest(expected: &str, actual: &str) -> bool {
    use subtle::ConstantTimeEq;
    expected.as_bytes().ct_eq(actual.as_bytes()).into()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_map_coordinates_keep_exact_binary_values_through_json() -> Result<()> {
        for value in [
            22.296180725097656_f64,
            131.77073669433594,
            -5.342747211456299,
            42.79859924316406,
            -3.4653055667877197,
            35.97480010986328,
        ] {
            let encoded = json_encode(&serde_json::json!({"coordinate":value}))?;
            let decoded: Value = serde_json::from_slice(&encoded)?;
            assert_eq!(
                decoded["coordinate"].as_f64().unwrap().to_bits(),
                value.to_bits()
            );
            assert_eq!(json_encode(&decoded)?, encoded);
        }
        Ok(())
    }
    #[test]
    fn borrowed_canonical_json_keeps_exact_bytes_and_nested_seals() -> Result<()> {
        let value: Value = serde_json::from_str(
            r#"{"z":[{"sha256":"nested","k":"v","a":-0.25},null,true,18446744073709551615],"sha256":"outer","a":"\\\"\n"}"#,
        )?;
        assert_eq!(
            json_encode(&value)?,
            serde_json::to_vec(&canonical(&value))?
        );
        let mut unsigned = value.clone();
        unsigned.as_object_mut().unwrap().remove("sha256");
        assert_eq!(
            json_encode_without(&value, "sha256")?,
            json_encode(&unsigned)?
        );
        assert_eq!(value["sha256"], "outer");
        assert_eq!(value["z"][0]["sha256"], "nested");
        assert!(json_encode_without(&serde_json::json!([]), "sha256").is_err());
        Ok(())
    }
    #[test]
    fn wire_roundtrips() {
        let p = b"{\"message\":\"offline\"}";
        assert_eq!(
            decode_master(encode_master(p).unwrap().as_bytes()).unwrap(),
            p
        );
        assert_eq!(unzlib(&zlib(p).unwrap()).unwrap(), p);
        let v = serde_json::json!({"cache":{"updated":{}},"n":700000174});
        assert_eq!(msgpack_decode(&msgpack_encode(&v).unwrap()).unwrap(), v);
    }
    #[test]
    fn refuse_bad_inputs() {
        assert!(decode_master(b"bad").is_err());
        assert!(parse_form("x=1&x=2").is_err());
        assert!(parse_form("x=%GG").is_err());
        assert!(validate_index("~0\nwrong").is_err());
    }
    #[test]
    fn independent_python_cache_and_zlib_vectors() -> Result<()> {
        let vectors: Value = serde_json::from_str(include_str!("../tests/protocol-vectors.json"))?;
        let mut cache = cache::DeliveredCache::default();
        for step in vectors["cache_steps"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("cache vectors"))?
        {
            let (out, next) = cache.prepare(step["path"].as_str().unwrap(), &step["input"]);
            assert_eq!(out, step["expected"]);
            cache = next;
        }
        for case in vectors["zlib"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("zlib vectors"))?
        {
            let plain = STANDARD.decode(case["plain"].as_str().unwrap())?;
            let wire = STANDARD.decode(case["wire"].as_str().unwrap())?;
            assert_eq!(unzlib(&wire)?, plain);
        }
        Ok(())
    }
}
