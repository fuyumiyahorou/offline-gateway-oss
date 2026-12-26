use serde_json::json;
use std::{fs, path::Path};

fn fixture(root: &Path, events: serde_json::Value) -> anyhow::Result<()> {
    let dir = root.join("assets");
    fs::create_dir_all(&dir)?;
    for file in ["sky.jpg", "eyes.png", "click.wav"] {
        fs::write(dir.join(file), file)?;
    }
    fs::write(
        root.join("story.json"),
        serde_json::to_vec(&json!({
            "pack_id":"sequence","title":"Signal","version":"1","war_id":1820000000,
            "native":{"script_base":1900800},
            "scenes":[{"id":"start","quest_id":1820000001,"spot_id":1820000002,"script_id":1820000003,
            "timeline":events,"dialogue":["One\nTwo","Three"],"ending_id":"end"}]
        }))?,
    )?;
    Ok(())
}

#[test]
fn timed_media_and_explicit_line_breaks() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fixture(
        root,
        json!([
            {"op":"back","at":0,"id":900010,"file":"sky.jpg"},
            {"op":"speaker","at":0,"name":"Relay"},
            {"op":"show","at":0,"id":1700000030,"position":"right","file":"eyes.png"},
            {"op":"hide","at":1,"position":"right"},
            {"op":"stop_bgm","cue":"BGM_EVENT_998","at":1},
            {"op":"sound","kind":"se","at":1,"file":"click.wav","cue":"98_switchtest"}
        ]),
    )?;
    let pack = story_dlc::compile(root, &root.join("out"))?;
    let avg = fs::read_to_string(pack.join("avg/0190080010.txt"))?;
    assert!(avg.contains("[scene 900010]") && avg.contains("[charaFadein C 0.2 2]"));
    assert!(avg.contains("＠Relay\nOne[r]Two[k]"));
    assert!(avg.contains("[charaFadeout C 0.2]"));
    assert!(avg.find("[bgmStop BGM_EVENT_998 0.1]").unwrap() < avg.find("[cueSe").unwrap());
    assert!(avg.find("[cueSe SE_98 98_switchtest]").unwrap() < avg.find("Three").unwrap());
    assert_eq!(fs::read(pack.join("assets/click.wav"))?, b"click.wav");
    Ok(())
}

#[test]
fn expanded_reserved_cues_keep_the_full_effect_sheet() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fixture(
        root,
        json!([
            {"op":"sound","kind":"bgm","at":0,"file":"click.wav","cue":"BGM_EVENT_91234"},
            {"op":"sound","kind":"se","at":0,"file":"click.wav","cue":"91234_switchtest"},
            {"op":"sound","kind":"se","at":0,"file":"click.wav","cue":"AA_switchtest"},
            {"op":"stop_bgm","at":1,"cue":"BGM_EVENT_91234"}
        ]),
    )?;
    let pack = story_dlc::compile(root, &root.join("out"))?;
    let avg = fs::read_to_string(pack.join("avg/0190080010.txt"))?;
    assert!(avg.contains("[bgm BGM_EVENT_91234 0.1]"));
    assert!(avg.contains("[cueSe SE_91234 91234_switchtest]"));
    assert!(avg.contains("[cueSe SE_AA AA_switchtest]"));
    assert!(avg.contains("[bgmStop BGM_EVENT_91234 0.1]"));
    Ok(())
}

#[test]
fn external_sound_settings_roundtrip() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fixture(
        root,
        json!([{"op":"sound","kind":"bgm","at":0,"file":"click.wav",
                "cue":"BGM_EVENT_998","input_gain":0.9,
                "loop_start":44100,"loop_end":88200}]),
    )?;
    let pack = story_dlc::compile(root, &root.join("out"))?;
    let story: serde_json::Value = serde_json::from_slice(&fs::read(pack.join("story.json"))?)?;
    let event = &story["scenes"][0]["timeline"][0];
    assert_eq!(event["input_gain"], json!(0.9));
    assert_eq!(event["loop_start"], 44100);
    assert_eq!(event["loop_end"], 88200);
    assert!(
        fs::read_to_string(pack.join("avg/0190080010.txt"))?.contains("[bgm BGM_EVENT_998 0.1]")
    );
    for (index, settings) in [
        json!({"input_gain": 0.0}),
        json!({"input_gain": 1.1}),
        json!({"loop_start": 44100}),
        json!({"loop_start": 88200, "loop_end": 44100}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut event = json!({"op":"sound","kind":"bgm","at":0,
                               "file":"click.wav","cue":"BGM_EVENT_998"});
        event
            .as_object_mut()
            .unwrap()
            .extend(settings.as_object().unwrap().clone());
        fixture(root, json!([event]))?;
        assert!(story_dlc::compile(root, &root.join(format!("invalid-{index}"))).is_err());
    }
    Ok(())
}

#[test]
fn unsafe_timeline_is_rejected() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    for events in [
        json!([{"op":"native_bgm","at":0,"cue":"track]"}]),
        json!([{"op":"native_se","at":0,"cue":"fx","file":"click.wav"}]),
        json!([{"op":"stop_native_bgm","at":0,"cue":""}]),
        json!([{"op":"stop_native_se","at":0,"cue":"../fx"}]),
        json!([{"op":"native_bgm","at":0,"cue":"a".repeat(65)}]),
        json!([{"op":"back","at":0,"id":10000,"file":"sky.jpg"}]),
        json!([{"op":"speaker","at":1,"name":"[end]"}]),
        json!([{"op":"hide","at":3,"position":"left"}]),
        json!([{"op":"hide","at":1,"position":"right"},{"op":"hide","at":0,"position":"left"}]),
        json!([{"op":"back","at":0,"id":900001,"file":"../sky.jpg"}]),
        json!([{"op":"sound","kind":"se","at":0,"file":"click.wav","cue":"bad"}]),
        json!([{"op":"back","at":0,"id":900001,"file":"eyes.png"},{"op":"back","at":1,"id":900001,"file":"sky.jpg"}]),
    ] {
        fixture(root, events)?;
        assert!(story_dlc::compile(root, &root.join("out")).is_err());
    }
    Ok(())
}

#[test]
fn kag_branch_hooks_compile_to_native_routes() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let source = root.join("source");
    let ir = root.join("ir");
    fs::create_dir(&source)?;
    fs::write(
        source.join("first.ks"),
        "*start|Landing\n#Guide\n@music id=Track_A\n@effect id=Pulse\nOne[r]Two[p]\n@effectoff id=Pulse\n@musicoff id=Track_A\n@music id=Track_B\n@pick target=*route text=Go\n[s]",
    )?;
    fs::write(
        source.join("more.ks"),
        "*route\n[eval exp=\"f.x=2\"][if exp=\"f.x>=2\"][jump target=*clear][else][jump target=*other][endif]\n*clear\nDay[p]\n*other\nNight[p]",
    )?;
    let mut macros: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/signal/macro-map.json"))?;
    macros["pick"] = json!("select");
    fs::write(source.join("macro-map.json"), serde_json::to_vec(&macros)?)?;
    fs::write(
        source.join("hooks.json"),
        r#"{"clear":{"ending_id":"day"},"other":{"ending_id":"night"}}"#,
    )?;
    let python = std::env::var_os("PYTHON")
        .unwrap_or_else(|| if cfg!(windows) { "py" } else { "python3" }.into());
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/kag2ir.py");
    let result = std::process::Command::new(python)
        .args(["-I", "-B"])
        .arg(script)
        .arg(&source)
        .arg(&ir)
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let pack = story_dlc::compile(&ir, &root.join("out"))?;
    let story: serde_json::Value = serde_json::from_slice(&fs::read(pack.join("story.json"))?)?;
    let choice = &story["scenes"][0]["choices"][0];
    assert_eq!(choice["set_flags"]["f.x"], 2);
    assert_eq!(choice["goto_scene"], "clear");
    assert_eq!(story["scenes"][1]["ending_id"], "day");
    let text = fs::read_to_string(pack.join("avg/0190020010.txt"))?;
    let mut remaining = text.as_str();
    for step in [
        "[bgm Track_A 0.1]",
        "[se Pulse]",
        "One[r]Two[k]",
        "[seStop Pulse 0.1]",
        "[bgmStop Track_A 0.1]",
        "[bgm Track_B 0.1]",
        "？1,1：Go",
    ] {
        remaining = remaining.split_once(step).expect("ordered resident cues").1;
    }
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(pack.join("dlc.json"))?)?;
    assert!(!manifest["sha256"].as_object().unwrap().keys().any(
        |path| (path.starts_with("assets/") && path != "assets/beacon.png")
            || path.starts_with("Audio/")
    ));
    assert!(text.contains("One[r]Two[k]") && text.contains("？1,1：Go"));
    Ok(())
}
