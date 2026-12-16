//! Native title handoff wire contracts, independent of permanent-code policy.
use super::*;

// The native title fetches master data before authenticating. Remember only
// the catalogue owner, never a slot index or an authentication credential.
pub(super) fn remember_title(cache: &std::path::Path, owner: u64) -> Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(cache)?;
    let mut file = tempfile::NamedTempFile::new_in(cache)?;
    write!(file, "{owner}")?;
    file.persist(cache.join("title-catalog-owner"))?;
    Ok(())
}

pub(super) fn restored_title(
    cache: &std::path::Path,
    owners: impl Iterator<Item = (u64, i64)>,
) -> Option<usize> {
    let saved = std::fs::read_to_string(cache.join("title-catalog-owner"))
        .ok()
        .and_then(|s| s.parse::<u64>().ok());
    let mut latest = 0;
    let mut result = None;
    for (index, (owner, login)) in owners.enumerate() {
        if Some(owner) == saved {
            return Some(index);
        }
        // Migration from servers that kept title_slot only in memory.
        if login > latest {
            latest = login;
            result = Some(index);
        }
    }
    result
}

#[test]
fn title_catalogue_survives_restart_and_slot_reordering() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let select = |accounts: &[(u64, i64)]| restored_title(dir.path(), accounts.iter().copied());
    assert_eq!(select(&[(9, 0), (2, 0)]), None);
    assert_eq!(select(&[(9, 10), (2, 20)]), Some(1));
    remember_title(dir.path(), 9)?;
    assert_eq!(select(&[(2, 20), (9, 10)]), Some(1));
    remember_title(dir.path(), 2)?;
    assert_eq!(select(&[(9, 30), (2, 20)]), Some(1));
    assert_eq!(select(&[(9, 30)]), Some(0));
    Ok(())
}
pub fn prepared_rows(scope: u64, code: &str, at: i64) -> Result<Value> {
    ensure!(scope > 0 && at > 0, "owned transfer issuance coordinate");
    let code = canonical_code(code)?;
    Ok(json!([{"userId":scope,"isDel":0,"continueKey":format!("0{code}"),"remakeAt":at}]))
}
pub fn prepare_packet(scope: u64, code: &str, at: i64) -> Result<Value> {
    Ok(packet(
        "continue_prepare",
        json!({}),
        json!({"userContinue":prepared_rows(scope,code,at)?}),
        at,
    ))
}
pub(super) fn catalog_slot(
    authenticated: Option<usize>,
    title: Option<usize>,
    panel: Option<usize>,
) -> usize {
    authenticated.or(title).or(panel).unwrap_or(0)
}

#[test]
fn title_follows_transfer_and_version_checks_are_request_scoped() {
    assert_eq!(catalog_slot(None, Some(2), Some(1)), 2);
    assert_eq!(catalog_slot(Some(0), Some(2), Some(1)), 0);
    assert_eq!(catalog_slot(None, Some(0), Some(2)), 0);
    assert_eq!(catalog_slot(None, None, Some(1)), 1);
}

pub(super) fn needs_signup(tables: &Value) -> bool {
    let game = &tables["userGame"][0];
    game["lv"] == 1
        && game["tutorial1"] == 0
        && game["name"] == ""
        && tables["userSvt"].as_array().is_some_and(Vec::is_empty)
}

#[test]
fn signup_only_for_uninitialized_transfers() {
    let mut t = json!({"userGame":[{"lv":1,"tutorial1":0,"name":""}],"userSvt":[]});
    assert!(needs_signup(&t));
    t["userSvt"] = json!([{"id":1}]);
    assert!(!needs_signup(&t));
    t["userSvt"] = json!([]);
    t["userGame"][0]["tutorial1"] = json!(1);
    assert!(!needs_signup(&t));
}

pub fn preview(game: &Value, at: i64) -> Result<Value> {
    let name = game["name"]
        .as_str()
        .context("native transfer preview name")?;
    let level = game["lv"]
        .as_i64()
        .context("native transfer preview level")?;
    // The naming step happens after registration. This label belongs to
    // the confirmation dialog only, never to the selected save.
    let name = if name.is_empty() && level == 1 && game["tutorial1"] == 0 {
        crate::byo::label("New profile")
    } else {
        name
    };
    let code = match &game["friendCode"] {
        Value::String(v) => v.to_string(),
        Value::Number(v) => v.to_string(),
        _ => bail!("native preview friend code"),
    };
    ensure!(
        at > 0
            && (1..=128).contains(&name.chars().count())
            && level > 0
            && (1..=20).contains(&code.len())
            && code.bytes().all(|b| b.is_ascii_digit()),
        "native transfer preview display/time"
    );
    Ok(packet(
        "continue_input",
        json!({"userGame":{"friendCode":game["friendCode"],"name":name,"lv":level}}),
        json!({}),
        at,
    ))
}

#[test]
fn preview_unnamed_new_slot_without_changing_the_save() -> Result<()> {
    let mut game = json!({"name":"","lv":1,"tutorial1":0,"friendCode":"012345678"});
    let wire = preview(&game, 1)?;
    let user = &wire["response"][0]["success"]["userGame"];
    assert_eq!(user["name"], crate::byo::label("New profile"));
    assert_eq!(user["friendCode"], "012345678");
    assert_eq!(game["name"], "");
    game["tutorial1"] = json!(1);
    assert!(preview(&game, 1).is_err());
    Ok(())
}
pub fn decide(
    scope: u64,
    native_key: &str,
    native_secret: &str,
    game: &Value,
    at: i64,
) -> Result<Value> {
    ensure!(
        scope > 0 && game["userId"] == scope && at > 0,
        "selected native transfer identity/game/time"
    );
    let mut game = game.clone();
    let object = game.as_object_mut().context("native selected game")?;
    object.remove("syntheticTestAccount");
    object.remove("derivedTestAccount");
    Ok(packet(
        "continue_decide",
        json!({"userId":scope.to_string(),"authKey":native_key,"secretKey":native_secret}),
        json!({"userGame":[game]}),
        at,
    ))
}
