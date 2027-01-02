//! Mutable dictionaries produce private, immutable sparse layers. The last
//! reader drops the old layer. Never edit a file backing a mapped response.
use super::*;
use lsg_crypto_codec::master_stream::{encode_stream, write_canonical};
use std::io::Write;

// Older localized packs copied the first level's percentage to all ten
// detail IDs. Restore the native per-level formatter, including the short
// tooltip. Leave dynamic descriptions and unrelated numeric effects alone.
fn append_descriptions(view: &mut Value) -> Result<()> {
    for row in view.as_array_mut().context("skill detail rows")? {
        let Some(id) = row["id"].as_i64() else {
            continue;
        };
        let literal = match (id / 1000, id % 1000) {
            (3001, 0..=9) => "30%",
            (3003..=3032, 0..=9) => "20%",
            _ => continue,
        };
        for field in ["detail", "detailShort"] {
            let Some(text) = row[field].as_str() else {
                continue;
            };
            if let Some(prefix) = text
                .strip_suffix("[{0}]")
                .and_then(|s| s.strip_suffix(literal))
                && !prefix.contains("{{")
                && !prefix.contains('%')
                && !prefix.ends_with(|c: char| c.is_ascii_digit() || c == '.')
            {
                row[field] = json!(prefix.to_owned() + "{{1:Value:m}}%[{0}]");
            }
        }
    }
    Ok(())
}

#[test]
fn append_details_keep_scaling_and_scope() -> Result<()> {
    let mut v = json!([
        {"id":3001009,"detail":"A30%[{0}]","detailShort":"B30%[{0}]"},
        {"id":3013001,"detail":"C20%[{0}]"},
        {"id":3002000,"detail":"D20%[{0}]"},
        {"id":3001010,"detail":"E30%[{0}]"},
        {"id":3013000,"detail":"F120%[{0}]"},
        {"id":3032009,"detail":"G{{1:Value:m}}%[{0}]"}
    ]);
    let mut expected = v.clone();
    expected[0]["detail"] = json!("A{{1:Value:m}}%[{0}]");
    expected[0]["detailShort"] = json!("B{{1:Value:m}}%[{0}]");
    expected[1]["detail"] = json!("C{{1:Value:m}}%[{0}]");
    append_descriptions(&mut v)?;
    append_descriptions(&mut v)?;
    assert_eq!(v, expected);
    Ok(())
}

// The first Starter NP reveal renders the locked side at level zero. The
// client looks up its short description by (treaureDeviceId, lv), even
// for the unknown NP. Keep this display row out of the battle master.
pub(super) fn starter_locked_np_display(view: &mut Value) -> Result<()> {
    let rows = view.as_array_mut().context("NP level table")?;
    let locked = |r: &&Value| r["treaureDeviceId"] == 800100;
    if rows.iter().filter(locked).any(|r| r["lv"] == 0) {
        return Ok(());
    }
    if let Some(mut row) = rows
        .iter()
        .filter(locked)
        .find(|r| r["lv"] == 1 && r["detailId"] == 800100)
        .cloned()
    {
        row["lv"] = json!(0);
        rows.push(row);
    }
    Ok(())
}

#[test]
fn starter_display_only_extends_the_locked_np_once() -> Result<()> {
    let original = json!([{"treaureDeviceId":800100,"lv":1,"detailId":800100},
        {"treaureDeviceId":800101,"lv":1,"detailId":800101}]);
    let mut view = original.clone();
    starter_locked_np_display(&mut view)?;
    starter_locked_np_display(&mut view)?;
    let mut expected = original;
    expected
        .as_array_mut()
        .unwrap()
        .push(json!({"treaureDeviceId":800100,"lv":0,"detailId":800100}));
    assert_eq!(view, expected);
    Ok(())
}

// Replay-map projections in older packs replaced mstWarAdd with replay rows.
// Preserve those rows and recover the native terminal visibility conditions.
pub(super) fn restore_terminal_rules(view: &mut Value, source: &Value) -> Result<()> {
    let rows = view.as_array_mut().context("terminal rules")?;
    for rule in source.as_array().context("source terminal rules")? {
        if rule["type"] == 15
            && matches!(rule["warId"].as_i64(), Some(8395 | 40501))
            && !rows.iter().any(|r| {
                r["warId"] == rule["warId"]
                    && r["type"] == rule["type"]
                    && r["priority"] == rule["priority"]
            })
        {
            rows.push(rule.clone());
        }
    }
    Ok(())
}

#[test]
fn terminal_rules_retain_replay_and_do_not_duplicate() -> Result<()> {
    let mut view = json!([{"warId":777,"type":7}]);
    let source = json!([{"warId":40501,"type":15,"priority":1,"targetId":4000426},
        {"warId":8395,"type":15,"priority":1,"targetId":10145401},
        {"warId":8395,"type":3,"priority":2}]);
    restore_terminal_rules(&mut view, &source)?;
    restore_terminal_rules(&mut view, &source)?;
    assert_eq!(view.as_array().unwrap().len(), 3);
    assert_eq!(view[0]["warId"], 777);
    assert_eq!(view[1]["targetId"], 4000426);
    assert_eq!(view[2]["targetId"], 10145401);
    Ok(())
}
pub(super) struct Layer {
    dir: tempfile::TempDir,
    names: BTreeSet<String>,
}
impl Pack {
    pub(in crate::business) fn dictionary(
        &self,
        file: &Path,
    ) -> Result<lsg_assets_master::Projection> {
        let patch = read(&self.db, "meta", &"patch_index")?;
        lsg_assets_master::Projection::with_dictionary(
            patch,
            self.identity["patch_sha256"]
                .as_str()
                .context("Chinese pack")?,
            file,
        )
    }
    pub(in crate::business) fn reproject(
        &mut self,
        next: &lsg_assets_master::Projection,
        cache: &Path,
    ) -> Result<usize> {
        ensure!(
            self.identity["patch_sha256"] == next.identity["patch_sha256"],
            "patch differs: rebuild pack"
        );
        let base: Value = read(&self.db, "meta", &"glossary")?;
        let names = next.changed_tables(&base)?;
        std::fs::create_dir_all(cache)?;
        let dir = tempfile::tempdir_in(cache)?;
        let mut count = 0;
        for name in &names {
            ensure!(
                self.tables.contains(name)
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "unknown dictionary table"
            );
            let mut source = json!({});
            source[name] = read(&self.db, "table", name)?;
            let mut view = source.clone();
            let structural: Option<Vec<u8>> = self
                .db
                .lock()
                .map_err(|_| anyhow::anyhow!("pack"))?
                .query_row(
                    "SELECT payload FROM records WHERE kind='structural' AND id=?",
                    [rmp_serde::to_vec(name)?],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(bytes) = structural {
                view[name] = rmp_serde::from_slice(&bytes)?;
            }
            let mut scoped = next.for_table(name);
            if scoped.patch_table(name).is_some() {
                scoped.set_patch_table(name, read(&self.db, "patch", name)?);
            }
            let (translated, n) = scoped.project(&source, &view)?;
            count += n;
            let file = std::fs::File::create(dir.path().join(name))?;
            let mut out = std::io::BufWriter::new(file);
            write_canonical(&mut out, &translated[name])?;
            out.flush()?;
        }
        self.layer = Some(Arc::new(Layer { dir, names }));
        self.identity = next.identity.clone();
        Ok(count)
    }
    pub(super) fn projected_table(&self, table: &str) -> Result<Value> {
        Ok(if let Some(file) = self.override_path(table) {
            rmp_serde::from_slice(&std::fs::read(file)?)?
        } else {
            let db = self.db.lock().map_err(|_| anyhow::anyhow!("pack"))?;
            let mut stmt =
                db.prepare_cached("SELECT data FROM canonical WHERE name=? ORDER BY part")?;
            let mut rows = stmt.query([table])?;
            let mut bytes = Vec::new();
            while let Some(row) = rows.next()? {
                bytes.extend_from_slice(row.get_ref(0)?.as_blob()?);
            }
            rmp_serde::from_slice(&bytes)?
        })
    }

    fn override_path(&self, k: &str) -> Option<PathBuf> {
        let layer = self.layer.as_ref()?;
        layer.names.contains(k).then(|| layer.dir.path().join(k))
    }
    pub(in crate::business) fn wire(
        &self,
        g: &Gateway,
        pin: &str,
        at: i64,
        catalog: Option<(&summon_rules::Catalog, &[i64], &[i64])>,
        exchanges: &BTreeSet<i64>,
        alternate_guide: bool,
    ) -> Result<PathBuf> {
        let cache = &g.config.runtime.cache;
        let path = cache.join(format!("{pin}.wire"));
        if path.is_file() {
            return Ok(path);
        }
        // Each window is independent. Spool the transformed tables so the
        // shop, missions and summon catalog never occupy the heap together.
        let dir = tempfile::tempdir_in(cache)?;
        let mut names: BTreeSet<String> = self.tables.iter().cloned().collect();
        let mut changed = BTreeSet::new();
        let mut exchange = workshop::ExchangeWindow::default();
        for group in 0..3 {
            let mut window = json!({});
            for k in self.tables.iter().filter(|k| dynamic(k)) {
                let kind = if k.starts_with("mstShop") {
                    0
                } else if k.starts_with("mstGacha") || k == "mstConstant" {
                    1
                } else {
                    2
                };
                if kind != group {
                    continue;
                }
                window[k] = if let Some(file) = self.override_path(k) {
                    rmp_serde::from_read(std::io::BufReader::new(std::fs::File::open(file)?))?
                } else {
                    read(&self.db, "window", k)?
                };
            }
            let projected = match group {
                0 => {
                    let mut projected = workshop::project_with_items(
                        &window,
                        &json!({"mstItem":self.projected_table("mstItem")?,"mstSetItem":if names.contains("mstSetItem") {self.projected_table("mstSetItem")?}else{json!([])}}),
                        at,
                    )?;
                    if !exchanges.is_empty()
                        && let Some(history) = &self.history
                    {
                        let shop: Option<Value> = read(&self.db, "meta", &"shop")?;
                        exchange = workshop::ExchangeWindow::project(
                            &mut projected,
                            shop.as_ref().unwrap_or(&window),
                            history,
                            exchanges,
                            at,
                        )?;
                    }
                    projected
                }
                1 => {
                    if let Some((catalog, active, weekly)) = catalog {
                        let mode = economy_rules::Economy::parse(&g.config.business.economy)?;
                        catalog.project_master(&window, active, weekly, at, mode)?
                    } else {
                        window
                    }
                }
                _ => g.missions.master_windows(&window, at)?,
            };
            for (key, value) in projected.as_object().context("window")? {
                ensure!(
                    key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                    "table name"
                );
                names.insert(key.clone());
                changed.insert(key.clone());
                let mut out = std::io::BufWriter::new(std::fs::File::create(dir.path().join(key))?);
                write_canonical(&mut out, value)?;
                out.flush()?;
            }
        }
        let mut visible = BTreeSet::new();
        let mut overrides = vec![
            "mstWarAdd",
            "mstTreasureDeviceLv",
            "mstEvent",
            "mstLoginQuest",
        ];
        if g.config.language.profile == "zh_CN" {
            overrides.push("mstSkillDetail");
        }
        if g.config.business.economy == "private_boosted" {
            overrides.extend_from_slice(progression::PRIVATE_RECIPES);
        }
        if !exchanges.is_empty() {
            overrides.extend_from_slice(&["mstItem", "mstEventDetail"]);
        }
        if alternate_guide {
            overrides.push("mstEventRewardScene");
        }
        for table in overrides.into_iter().chain(
            self.native_rows
                .as_object()
                .into_iter()
                .flat_map(|o| o.keys().map(String::as_str)),
        ) {
            if !names.contains(table) {
                continue;
            }
            let mut view = self.projected_table(table)?;
            if progression::PRIVATE_RECIPES.contains(&table) {
                progression::private_recipe(table, &mut view)?;
            } else if table == "mstSkillDetail" {
                append_descriptions(&mut view)?;
            } else if table == "mstLoginQuest" {
                master_view::login_notices(&mut view, at)?;
            } else if table == "mstEvent" {
                visible = exchange.events(&mut view, at)?;
            } else if table == "mstEventDetail" {
                if visible.is_empty() {
                    continue;
                }
                workshop::ExchangeWindow::complete_details(&mut view, &visible)?;
            } else if table == "mstEventRewardScene" && alternate_guide {
                if !workshop::ExchangeWindow::restore_guide(&mut view, &visible)? {
                    continue;
                }
            } else if table == "mstItem" {
                exchange.items(&mut view, at)?;
            } else if table == "mstWarAdd" {
                let source: Value = read(&self.db, "table", &table)?;
                restore_terminal_rules(&mut view, &source)?;
            } else if table == "mstTreasureDeviceLv" {
                starter_locked_np_display(&mut view)?;
            } else {
                let rows = view.as_array_mut().context("native projection table")?;
                let mut overlay = self.native_rows[table].clone();
                if matches!(table, "mstStage" | "mstQuestPhase")
                    && let Some(lib) = &self.dlc
                {
                    for (id, source) in lib.battle_sources() {
                        let waves = lib.battle(id).context("missing encounter")?.waves.len();
                        if table == "mstStage" && waves > 0 {
                            let base = rows
                                .iter()
                                .find(|r| {
                                    r["questId"] == i64::from(source)
                                        && r["questPhase"] == 1
                                        && r["wave"] == 1
                                })
                                .context("missing battle stage")?;
                            for i in 1..=waves {
                                let mut stage = base.clone();
                                stage["questId"] = json!(id);
                                stage["wave"] = json!(i);
                                overlay.as_array_mut().context("stages")?.push(stage);
                            }
                            continue;
                        }
                        for base in rows
                            .iter()
                            .filter(|row| row["questId"] == i64::from(source))
                        {
                            if table == "mstStage" && base["questPhase"] == 1 {
                                let mut stage = base.clone();
                                stage["questId"] = json!(id);
                                overlay.as_array_mut().context("stages")?.push(stage);
                            } else if table == "mstQuestPhase" && base["phase"] == 1 {
                                let phase = overlay
                                    .as_array_mut()
                                    .context("phases")?
                                    .iter_mut()
                                    .find(|r| r["questId"] == i64::from(id))
                                    .context("missing encounter")?;
                                for key in
                                    ["classIds", "battleBgId", "battleBgType", "individuality"]
                                {
                                    if key != "classIds" || waves == 0 {
                                        phase[key] = base[key].clone();
                                    }
                                }
                            }
                        }
                    }
                }
                kaleidoscope::migrate(
                    table,
                    rows,
                    &overlay,
                    self.readers > 0 || self.assets.as_ref().is_some_and(|a| a.gate_art),
                )?;
                if table == "mstWar" && self.readers > 0 {
                    let labels = &self.assets.as_ref().context("gate art")?.gate_labels;
                    kaleidoscope::localize(
                        rows.iter_mut()
                            .chain(overlay.as_array_mut().context("war rows")?),
                        labels,
                    );
                }
                rows.extend(overlay.as_array().context("native rows")?.iter().cloned());
            }
            let mut out = std::io::BufWriter::new(std::fs::File::create(dir.path().join(table))?);
            write_canonical(&mut out, &view)?;
            out.flush()?;
            changed.insert(table.to_owned());
        }
        let mut output = tempfile::NamedTempFile::new_in(cache)?;
        encode_stream(tempfile::tempfile_in(cache)?, output.as_file_mut(), |w| {
            // MessagePack map16, matching rmp-serde for the 441-table master.
            ensure!((16..=65535).contains(&names.len()), "table count");
            w.write_all(&[0xde])?;
            w.write_all(&(names.len() as u16).to_be_bytes())?;
            let db = self.db.lock().map_err(|_| anyhow::anyhow!("pack"))?;
            let mut stmt =
                db.prepare_cached("SELECT data FROM canonical WHERE name=? ORDER BY part")?;
            for name in &names {
                w.write_all(&rmp_serde::to_vec(name)?)?;
                if changed.contains(name) {
                    std::io::copy(&mut std::fs::File::open(dir.path().join(name))?, w)?;
                } else if let Some(file) = self.override_path(name) {
                    std::io::copy(&mut std::fs::File::open(file)?, w)?;
                } else {
                    let mut rows = stmt.query([name])?;
                    let mut written = false;
                    while let Some(row) = rows.next()? {
                        w.write_all(row.get_ref(0)?.as_blob()?)?;
                        written = true;
                    }
                    ensure!(written, "missing canonical table");
                }
            }
            Ok(())
        })?;
        output.as_file().sync_all()?;
        lsg_files::publish(output.into_temp_path(), &path)?;
        Ok(path)
    }
}
