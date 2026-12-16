//! Saved-client authCode: Base64(SHA1(sorted raw form fields joined by '&', then ':secret')).
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;

pub fn raw_form(body: &str) -> Result<BTreeMap<String, String>> {
    super::parse_form(body)?; // size, duplicate names, percent escapes and strict UTF-8
    Ok(form_urlencoded::parse(body.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect())
}
pub fn auth_code(fields: &BTreeMap<String, String>, secret_key: &str) -> Result<String> {
    sign(fields, secret_key, false)
}
/// The ASCII battle setup field names have one ordering difference between
/// ordinal and .NET invariant collation. The original field bytes stay signed.
pub fn battle_setup_auth_code(
    fields: &BTreeMap<String, String>,
    secret_key: &str,
) -> Result<String> {
    sign(fields, secret_key, true)
}
fn sign(fields: &BTreeMap<String, String>, secret_key: &str, setup_order: bool) -> Result<String> {
    ensure!(
        !secret_key.is_empty() && secret_key.len() <= 4096,
        "bounded secret required"
    );
    ensure!(
        !fields.contains_key("secretKey"),
        "secretKey must never be transmitted in form data"
    );
    let mut hash = Sha1::new();
    let mut first = true;
    let mut pairs: Vec<_> = fields
        .iter()
        .filter(|(k, _)| k.as_str() != "authCode")
        .collect();
    if setup_order {
        let pos = pairs
            .iter()
            .position(|(k, _)| k.as_str() == "useRewardAddItemIds")
            .context("missing setup item list")?;
        ensure!(
            pairs
                .get(pos + 1)
                .is_some_and(|(k, _)| k.as_str() == "userEquipId"),
            "expected setup equipment field"
        );
        pairs.swap(pos, pos + 1);
    }
    for (key, value) in pairs {
        if !first {
            hash.update(b"&");
        }
        first = false;
        hash.update(key.as_bytes());
        hash.update(b"=");
        hash.update(value.as_bytes());
    }
    hash.update(b":");
    hash.update(secret_key.as_bytes());
    Ok(STANDARD.encode(hash.finalize()))
}
pub fn encode_form(fields: &BTreeMap<String, String>) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
}
pub fn verify_request(
    body: &str,
    scope: u64,
    expected_auth_digest: &str,
    secret_key: &str,
) -> Result<()> {
    verify(body, scope, expected_auth_digest, secret_key, false)
}
pub fn verify_battle_setup(
    body: &str,
    scope: u64,
    expected_auth_digest: &str,
    secret_key: &str,
) -> Result<()> {
    verify(body, scope, expected_auth_digest, secret_key, true)
}
fn verify(
    body: &str,
    scope: u64,
    expected_auth_digest: &str,
    secret_key: &str,
    setup: bool,
) -> Result<()> {
    let fields = raw_form(body)?;
    let user: serde_json::Value =
        serde_json::from_str(fields.get("userId").context("missing userId")?)?;
    ensure!(user.as_u64() == Some(scope), "authentication refused");
    let raw = fields.get("authKey").context("missing authKey")?;
    let key: serde_json::Value =
        serde_json::from_str(raw).unwrap_or_else(|_| serde_json::Value::String(raw.clone().into()));
    let key = key.as_str().context("authKey must be text")?;
    ensure!(
        !key.is_empty() && key.chars().count() <= 4096,
        "bounded authKey required"
    );
    ensure!(
        super::verify_digest(expected_auth_digest, &super::auth_digest(scope, key)),
        "authentication refused"
    );
    let actual = fields.get("authCode").context("missing authCode")?;
    ensure!(
        super::verify_digest(actual, &auth_code(&fields, secret_key)?)
            || setup
                && battle_setup_auth_code(&fields, secret_key)
                    .is_ok_and(|code| super::verify_digest(actual, &code)),
        "signature refused"
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invariant_setup_signature_still_binds_every_field() -> Result<()> {
        let mut fields = raw_form(
            "userId=12&userEquipId=0&useRewardAddItemIds=%5B%5D&authKey=fixture&questId=1000000",
        )?;
        let secret = "fixture-secret";
        let pin = super::super::auth_digest(12, "fixture");
        // Independent .NET StringComparer.InvariantCulture and SHA1.HashData.
        let signature = "D/qHQiyOlraEgAaMBS94IbTniv0=";
        assert_eq!(battle_setup_auth_code(&fields, secret)?, signature);
        fields.insert("authCode".into(), signature.into());
        let body = encode_form(&fields);
        verify_battle_setup(&body, 12, &pin, secret)?;
        assert!(verify_request(&body, 12, &pin, secret).is_err());
        assert!(verify_battle_setup(&body, 12, "wrong", secret).is_err());
        assert!(verify_battle_setup(&body, 12, &pin, "other").is_err());
        for key in fields.keys() {
            let mut changed = fields.clone();
            changed.get_mut(key).unwrap().push('1');
            assert!(verify_battle_setup(&encode_form(&changed), 12, &pin, secret).is_err());
            changed.remove(key);
            assert!(verify_battle_setup(&encode_form(&changed), 12, &pin, secret).is_err());
        }
        Ok(())
    }
    #[test]
    fn python_signatures_and_mutation_rejection() -> Result<()> {
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../tests/protocol-vectors.json"))?;
        for case in vectors["signatures"].as_array().context("vectors")? {
            let fields: BTreeMap<String, String> = serde_json::from_value(case["fields"].clone())?;
            let secret = case["secret"].as_str().context("synthetic secret")?;
            assert_eq!(auth_code(&fields, secret)?, case["expected"]);
            let mut signed = fields.clone();
            signed.insert(
                "authCode".into(),
                case["expected"].as_str().context("digest")?.into(),
            );
            let body = encode_form(&signed);
            verify_request(
                &body,
                7,
                &super::super::auth_digest(7, "synthetic-test"),
                secret,
            )?;
            signed.insert("num".into(), "999".into());
            assert!(
                verify_request(
                    &encode_form(&signed),
                    7,
                    &super::super::auth_digest(7, "synthetic-test"),
                    secret
                )
                .is_err()
            );
        }
        Ok(())
    }
}
