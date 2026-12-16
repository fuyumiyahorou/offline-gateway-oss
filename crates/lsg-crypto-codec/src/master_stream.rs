//! Canonical msgpack over borrowed values, with an optional sparse table overlay.
//! No canonicalized copy of the decoded 441-table master is constructed.
use anyhow::{Context, Result, ensure};
use serde::{
    Serialize, Serializer,
    ser::{SerializeMap, SerializeSeq},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Write};

struct Canonical<'a>(&'a Value);
impl Serialize for Canonical<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self.0 {
            Value::Object(object) => {
                let ordered: BTreeMap<_, _> = object.iter().collect();
                let mut map = serializer.serialize_map(Some(ordered.len()))?;
                for (key, value) in ordered {
                    map.serialize_entry(key, &Canonical(value))?;
                }
                map.end()
            }
            Value::Array(array) => {
                let mut seq = serializer.serialize_seq(Some(array.len()))?;
                for value in array {
                    seq.serialize_element(&Canonical(value))?;
                }
                seq.end()
            }
            value => value.serialize(serializer),
        }
    }
}

struct Overlay<'a> {
    tables: BTreeMap<&'a str, &'a Value>,
}
impl<'a> Overlay<'a> {
    fn new(source: &'a Value, overlay: &'a Value) -> Result<Self> {
        let mut tables: BTreeMap<_, _> = source
            .as_object()
            .context("master object required")?
            .iter()
            .map(|(k, v)| (k.as_str(), v))
            .collect();
        for (key, value) in overlay
            .as_object()
            .context("table overlay object required")?
        {
            tables.insert(key.as_str(), value);
        }
        Ok(Self { tables })
    }
}
impl Serialize for Overlay<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.tables.len()))?;
        for (key, value) in &self.tables {
            map.serialize_entry(key, &Canonical(value))?;
        }
        map.end()
    }
}

/// Write the same bytes as msgpack_encode(canonical(value)), without cloning it.
pub fn write_canonical(mut writer: impl Write, value: &Value) -> Result<()> {
    rmp_serde::encode::write_named(&mut writer, &Canonical(value))?;
    Ok(())
}

/// Emit a master with replaced/added tables, preserving every other source table.
pub fn encode_overlay(source: &Value, overlay: &Value) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    rmp_serde::encode::write_named(&mut bytes, &Overlay::new(source, overlay)?)?;
    ensure!(bytes.len() <= super::LIMIT, "projected master size");
    Ok(bytes)
}

struct HashWriter {
    hash: Sha256,
    bytes: usize,
}
impl Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.hash.update(bytes);
        self.bytes += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Digest directly from canonical serialization; retains no serialized tree.
pub fn digest_overlay(source: &Value, overlay: &Value) -> Result<(String, usize)> {
    let mut writer = HashWriter {
        hash: Sha256::new(),
        bytes: 0,
    };
    rmp_serde::encode::write_named(&mut writer, &Overlay::new(source, overlay)?)?;
    ensure!(writer.bytes <= super::LIMIT, "projected master size");
    Ok((format!("{:x}", writer.hash.finalize()), writer.bytes))
}

/// The IV depends on the entire plaintext. Hash and gzip in one pass,
/// then encrypt the compressed scratch file with bounded CBC buffers.
pub fn encode_stream<S: std::io::Read + std::io::Write + std::io::Seek>(
    scratch: S,
    out: impl Write,
    emit: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> Result<()> {
    use super::{Compression, GzBuilder, STANDARD, keys, rijndael};
    use std::io::{BufWriter, Read};
    struct Tee<W> {
        gzip: W,
        hash: Sha256,
        count: usize,
    }
    impl<W: Write> Write for Tee<W> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if buf.len() > super::LIMIT - self.count {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "master size",
                ));
            }
            self.gzip.write_all(buf)?;
            self.hash.update(buf);
            self.count += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.gzip.flush()
        }
    }
    let gzip = GzBuilder::new()
        .mtime(0)
        .operating_system(3)
        .write(scratch, Compression::fast());
    let mut hash = Sha256::new();
    hash.update(b"explicit offline entry projection");
    let mut writer = BufWriter::with_capacity(
        65536,
        Tee {
            gzip,
            hash,
            count: 0,
        },
    );
    emit(&mut writer)?;
    let tee = writer.into_inner().map_err(|e| e.into_error())?;
    ensure!(tee.count > 0, "empty master");
    let mut scratch = tee.gzip.finish()?;
    let mut iv: [u8; 32] = tee.hash.finalize().into();
    let mut b64 = base64::write::EncoderWriter::new(BufWriter::new(out), &STANDARD);
    b64.write_all(&iv)?;
    scratch.rewind()?;
    let mut block = Vec::with_capacity(65536);
    loop {
        block.clear();
        (&mut scratch).take(65536).read_to_end(&mut block)?;
        let last = block.len() < 65536;
        if last {
            block = rijndael::pad(&block);
        }
        let cipher = rijndael::cbc(&block, &keys()?.master, &iv, true)?;
        b64.write_all(&cipher)?;
        if last {
            break;
        }
        iv.copy_from_slice(&cipher[cipher.len() - 32..]);
    }
    b64.finish()?.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bounded_cbc_round_trip_across_buffers() -> Result<()> {
        let mut seed = 37u32;
        let data: Vec<u8> = (0..210_000)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            })
            .collect();
        let mut output = Vec::new();
        encode_stream(std::io::Cursor::new(Vec::new()), &mut output, |w| {
            Ok(w.write_all(&data)?)
        })?;
        assert_eq!(super::super::decode_master(&output)?, data);
        Ok(())
    }
    #[test]
    fn empty_stream_rejected() {
        assert!(encode_stream(std::io::Cursor::new(Vec::new()), Vec::new(), |_| Ok(())).is_err());
    }
    #[test]
    fn stream_matches_previous_canonical_wire_and_hash() -> Result<()> {
        let source = json!({"z":[{"z":false,"a":[null,1,127,128,255,256,65535,65536,-1,-32,-33,-129,i64::MIN,u64::MAX,1.5,-0.0,"sample"]}],"a":{"b":{},"a":[]}});
        let expected = super::super::msgpack_encode(&super::super::canonical(&source))?;
        let mut streamed = Vec::new();
        write_canonical(&mut streamed, &source)?;
        assert_eq!(streamed, expected);
        let (hash, len) = digest_overlay(&source, &json!({}))?;
        assert_eq!(hash, super::super::digest(&expected));
        assert_eq!(len, expected.len());
        Ok(())
    }

    #[test]
    fn sparse_overlay_replaces_adds_and_preserves_source() -> Result<()> {
        let source = json!({"b":[1,2],"a":[{"v":3}],"c":[]});
        let overlay = json!({"b":[],"d":[{"z":8,"a":9}]});
        let original = source.clone();
        let merged = json!({"a":[{"v":3}],"b":[],"c":[],"d":[{"z":8,"a":9}]});
        let expected = super::super::msgpack_encode(&super::super::canonical(&merged))?;
        assert_eq!(encode_overlay(&source, &overlay)?, expected);
        assert_eq!(
            digest_overlay(&source, &overlay)?.0,
            super::super::digest(&expected)
        );
        assert_eq!(source, original);
        assert!(encode_overlay(&source, &Value::Null).is_err());
        Ok(())
    }
}
