//! Build a disposable local profile from original synthetic records only.
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub fn master() -> Value {
    let mut m = json!({});
    for table in "mstSvt mstQuest mstEventMission mstGift mstEventMissionCondition mstEventMissionConditionDetail mstSvtLimit mstSpot mstWar mstQuestScriptMaterialNext mstGacha mstGachaPickupCollateralGroup mstConstantLong mstItem npcSvtFollower npcFollower mstQuestRelease mstQuestPhase mstStage mstQuestPhaseDetail mstQuestPhaseIndividuality mstShop mstShopRelease mstShopReset mstMasterMission mstMasterMissionDisplayInfo mstEventMissionAdd mstMissionItemDisplay mstEvent mstEventCampaign".split_whitespace(){
 m[table]=json!([]);
 }
    m["mstConstant"] = json!([{"name":"USER_ACT","value":20},{"name":"USER_COST","value":20},{"name":"USER_FREE_STONE","value":0},{"name":"FRIEND_NUM","value":10},{"name":"MAX_USER_SVT","value":1100},{"name":"MAX_USER_SVT_EQUIP","value":1100},{"name":"USER_FRIEND_POINT","value":0}]);
    m["mstSvt"] = json!([{"id":800100,"classId":1,"type":1,"name":"Starter","flag":0}]);
    m["mstSvtLimit"] =
        json!([{"svtId":800100,"limitCount":0,"hpBase":10,"atkBase":10,"rarity":3,"lvMax":20}]);
    m["mstConstant"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"FIRST_EQUIP_ID","value":1}));
    m
}

pub fn create(root: &Path) -> Result<()> {
    ensure!(
        !root.try_exists()?,
        "choose a new synthetic profile directory"
    );
    fs::create_dir(root)?;
    let input = root.join("input");
    fs::create_dir_all(input.join("assets"))?;
    fs::write(input.join("assets/sample.txt"), "Local sample\n")?;
    fs::write(
        input.join("asset_index.tsv"),
        "route\tfile\n/AssetStorages/Android/sample.txt\tsample.txt\n",
    )?;
    fs::write(
        input.join("master.msgpack"),
        lsg_crypto_codec::msgpack_encode(&master())?,
    )?;
    fs::write(
        input.join("row-keys.json"),
        r#"{"userItem":["userId","itemId"]}"#,
    )?;
    for (name, length) in [("master.hex", 32), ("material.hex", 64)] {
        let mut bytes = vec![0; length];
        getrandom::fill(&mut bytes).map_err(|_| anyhow::anyhow!("entropy unavailable"))?;
        let text = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        fs::write(input.join(name), text)?;
    }
    let text = include_str!("../../../config.example.toml")
        .replace("# key_file =", "key_file =")
        .replace("# material_file =", "material_file =")
        .replace("# cache_keys =", "cache_keys =")
        .replace("tls_port = 8895", "# tls_port = 8895")
        .replace("https://localhost:8895", "http://localhost:8893");
    let file = root.join("config.toml");
    fs::write(&file, text)?;
    let mut c = lsg_config::Config::load(&file)?;
    fs::create_dir_all(&c.runtime.root)?;
    crate::byo::install(&c)?;
    let dir = c.business.runtime_pack.take().context("sample pack")?;
    crate::business::pack::build(&c, &dir)
}
