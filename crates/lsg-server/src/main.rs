use lsg_server::{companion, story_profile};
mod maintenance;
mod phone_sync;
mod private_tls;
mod wireless;
use anyhow::{Context, Result};
use lsg_config::Config;
use std::sync::{Arc, Mutex};
#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let path = match std::env::args_os().nth(1) {
        Some(p) => p,
        None => std::env::current_exe()?
            .parent()
            .and_then(|p| p.parent())
            .context("gateway directory")?
            .join("config.toml")
            .into_os_string(),
    };
    if path == "--init-synthetic" {
        return lsg_server::synthetic::create(std::path::Path::new(
            &std::env::args_os().nth(2).context("new output directory")?,
        ));
    }
    let path = if path == "--root" {
        std::path::PathBuf::from(std::env::args_os().nth(2).context("missing root")?)
            .join("config.toml")
    } else {
        std::path::PathBuf::from(path)
    };
    let config = Config::load(&path)?;
    if std::env::args().nth(2).as_deref() == Some("--stage-phone") {
        let root = std::path::Path::new(&path)
            .parent()
            .context("release root")?;
        let stage = lsg_server::business::phone_export::stage(
            &config,
            root,
            &std::env::args().nth(3).context("slot")?,
            std::env::args().nth(4).as_deref(),
        )?;
        println!(
            "{}",
            stage.file_name().context("stage name")?.to_string_lossy()
        );
        return Ok(());
    }
    let mobile =
        cfg!(target_os = "android") || std::env::args_os().nth(2).is_some_and(|v| v == "--mobile");
    if mobile {
        anyhow::ensure!(
            config.assets.micro
                && config.business.enabled
                && config.business.runtime_pack.is_some()
                && config.network.bind.to_string() == "127.0.0.1"
                && config.network.game_port == 8893
                && config.network.companion_port == 8894,
            "expected a loopback mobile runtime"
        );
    }
    let base = std::path::Path::new(&path).parent().context("parent")?;
    let cmd = std::env::args().nth(
        if std::env::args_os().nth(1).is_some_and(|p| p == "--root") {
            3
        } else {
            2
        },
    );
    lsg_server::byo::install_with_report(&config, cmd.as_deref() == Some("--check-byo"))?;
    if cmd.as_deref() == Some("--check-layout") {
        println!("{}", lsg_server::business::pack::inspect(&config, true)?);
        return Ok(());
    }
    if cmd.as_deref() == Some("--check-byo") {
        lsg_server::business::pack::check_byo(&config)?;
        println!("OK BYO runtime profile and model labels");
        return Ok(());
    }
    if cmd.as_deref() == Some("--compare") {
        return maintenance::compare(
            &config,
            std::path::Path::new(&std::env::args().nth(3).context("old glossary")?),
        );
    }
    let _lock = if config.business.enabled {
        std::fs::create_dir_all(&config.runtime.root)?;
        let lock = std::fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(config.runtime.root.join("gateway.lock"))?;
        lock.try_lock().context("runtime busy")?;
        Some(lock)
    } else {
        None
    };
    if cmd.as_deref() == Some("--import") {
        anyhow::ensure!(!base.join("restore.pending").exists(), "incomplete restore");
        return maintenance::import(&config, base, &std::env::args().nth(3).context("export")?);
    }
    if cmd.as_deref() == Some("--restore") {
        return maintenance::restore(&config, base, &std::env::args().nth(3).context("backup")?);
    }
    anyhow::ensure!(!base.join("restore.pending").exists(), "incomplete restore");
    if cmd.as_deref() == Some("--upgrade-backup") {
        return phone_sync::upgrade_backup(&config, base);
    }
    if cmd.as_deref() == Some("--wireless") {
        return wireless::run(&config, base);
    }
    if matches!(cmd.as_deref(), Some("--phone-sync" | "--phone-listen")) {
        return phone_sync::run(&config, cmd.as_deref() == Some("--phone-listen"));
    }
    let mut config = match (
        std::env::var_os("LSG_STORY_ROOT"),
        std::env::var_os("LSG_STORY_PROFILE_SHA256"),
    ) {
        (None, None) => config,
        (Some(dir), Some(pin)) => {
            let (selected, _, _) = story_profile::bind(
                &config,
                std::path::Path::new(&dir),
                pin.to_str().context("story pin encoding")?,
            )?;
            selected
        }
        _ => anyhow::bail!("incomplete story projection selection"),
    };
    let root = std::path::Path::new(&path)
        .parent()
        .context("config parent")?
        .to_owned();
    if cmd.as_deref() == Some("--build-runtime-pack") {
        return lsg_server::business::pack::build(
            &config,
            &std::path::PathBuf::from(std::env::args_os().last().context("output directory")?),
        );
    }
    if config
        .assets
        .route_map
        .extension()
        .is_some_and(|e| e == "tsv")
        && !config.assets.index.try_exists()?
    {
        let a = &config.assets;
        let mount = lsg_assets_master::AssetMount::load(&a.root, &a.overlays, &a.route_map)?;
        let wire = mount.encoded_index(
            config
                .codec
                .index_header
                .as_deref()
                .unwrap_or("@LocalDataVersion1,"),
        )?;
        std::fs::create_dir_all(&config.runtime.cache)?;
        config.assets.index = config.runtime.cache.join("generated-index.wire");
        std::fs::write(&config.assets.index, wire)?;
    }
    anyhow::ensure!(config.assets.index.is_file(), "missing encoded index");
    let gateway = if config.business.enabled {
        let gateway = if std::env::var_os("LSG_STORY_ROOT").is_some() {
            lsg_server::business::Gateway::load(&config)?
        } else {
            let (selected, g) = lsg_server::business::pack::with_dlc_fallback(
                &config,
                lsg_server::business::Gateway::load,
            )?;
            config = selected;
            g
        };
        Some(Arc::new(Mutex::new(gateway)))
    } else {
        None
    };
    let mut metrics = companion::Metrics::default();
    if let Some(g) = &gateway {
        *metrics.projection.lock().unwrap() = lsg_server::business::reload_projection(g, false)?;
    }
    let profile = if std::env::var_os("LSG_STORY_ROOT").is_some() {
        serde_json::from_slice(&std::fs::read(story_profile::profile_file(&root, &config))?)?
    } else {
        serde_json::Value::Null
    };
    metrics.configure(&profile);
    let metrics = Arc::new(metrics);
    let stats = metrics.clone();
    let app =
        lsg_server::router_shared(&config, gateway.clone())?.layer(axum::middleware::from_fn(
            move |req: axum::extract::Request, next: axum::middleware::Next| {
                let m = stats.clone();
                async move { m.observe(req, next).await }
            },
        ));
    let key_root = config
        .byo
        .layout
        .as_ref()
        .map(|p| p.join("keys"))
        .unwrap_or_else(|| root.clone());
    let tls_port = config.network.tls_port.unwrap_or(config.network.game_port);
    anyhow::ensure!(
        config.network.tls_port.is_none() || key_root.join("private-tls.json").is_file(),
        "configured TLS requires private-tls.json"
    );
    if cmd.as_deref() == Some("--check") {
        lsg_crypto_codec::decode_index(&std::fs::read(&config.assets.index)?)?;
        let _tls =
            private_tls::bind(&key_root, [tls_port, config.network.companion_port], mobile).await?;
        if let Some(g) = &gateway {
            g.lock()
                .map_err(|_| anyhow::anyhow!("gateway lock"))?
                .check_bootstrap()?;
        }
        println!("OK configuration, codec, assets, projection, routes and configured TLS");
        return Ok(());
    }
    let game = if mobile {
        None
    } else {
        Some(tokio::net::TcpListener::bind((config.network.bind, config.network.game_port)).await?)
    };
    let admin = tokio::net::TcpListener::bind(("127.0.0.1", config.network.companion_port)).await?;
    let (stop, mut a) = tokio::sync::watch::channel(false);
    #[cfg(target_os = "android")]
    {
        let shutdown = stop.clone();
        std::thread::spawn(move || {
            let _ = std::io::stdin().read_line(&mut String::new());
            let _ = shutdown.send(true);
        });
    }
    let mut b = a.clone();
    let key = std::fs::read_to_string(key_root.join("admin.key"))
        .unwrap_or_default()
        .trim()
        .to_owned();
    let private =
        private_tls::bind(&key_root, [tls_port, config.network.companion_port], mobile).await?;
    anyhow::ensure!(!mobile || private.is_some(), "missing mobile TLS");
    let secure_game = match &gateway {
        Some(g) if !mobile && private.is_some() => {
            wireless::attach(app.clone(), &root, g.clone(), config.clone())?
        }
        _ => app.clone(),
    };
    let panel = companion::app(companion::Panel {
        gateway,
        root,
        mode: config.business.economy,
        lang: config.language.profile,
        start: std::time::Instant::now(),
        stop,
        metrics,
        jobs: Arc::new(tokio::sync::Semaphore::new(1)),
        key,
    });
    let mut c = a.clone();
    let mut d = a.clone();

    let secure_panel = panel.clone();
    tokio::try_join!(
        async move {
            if let Some((g, p)) = private {
                tokio::try_join!(
                    async move {
                        axum::serve(g, secure_game)
                            .with_graceful_shutdown(async move {
                                let _ = c.changed().await;
                            })
                            .await
                    },
                    async move {
                        let Some(p) = p else { return Ok(()) };
                        axum::serve(p, secure_panel)
                            .with_graceful_shutdown(async move {
                                let _ = d.changed().await;
                            })
                            .await
                    }
                )?;
            }
            Ok::<_, std::io::Error>(())
        },
        async move {
            let Some(game) = game else { return Ok(()) };
            axum::serve(game, app)
                .with_graceful_shutdown(async move {
                    let _ = a.changed().await;
                })
                .await
        },
        async move {
            axum::serve(admin, panel)
                .with_graceful_shutdown(async move {
                    let _ = b.changed().await;
                })
                .await
        }
    )?;
    Ok(())
}
