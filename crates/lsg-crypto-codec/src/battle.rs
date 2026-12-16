//! Battle result: Rijndael-256 CBC, PKCS padding and a single MsgPack map.
use super::*;
use serde::Deserialize;

pub fn decode_result(text: &str) -> Result<Value> {
    ensure!(
        !text.is_empty() && text.len() <= 65536,
        "invalid encoded battle result size"
    );
    let raw = STANDARD.decode(text)?;
    ensure!(
        !raw.is_empty() && raw.len().is_multiple_of(32),
        "invalid battle ciphertext length"
    );
    let material = &keys()?.material;
    let mut key = [0; 32];
    let mut iv = [0; 32];
    for index in 0..32 {
        key[index] = material[index] ^ 4;
        iv[index] = material[index + 32] ^ 8;
    }
    let padded = rijndael::cbc(&raw, &key, &iv, false)?;
    let plain = rijndael::unpad(&padded)?;
    let mut decoder = rmp_serde::Deserializer::new(std::io::Cursor::new(plain));
    let value = Value::deserialize(&mut decoder)?;
    ensure!(
        value.is_object() && decoder.get_ref().position() as usize == plain.len(),
        "single battle result object required"
    );
    Ok(value)
}
