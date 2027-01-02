//! Headless static resources and the explicitly configured offline business gateway.
use anyhow::Result;
mod asset_routes;
pub mod business;
pub mod byo;
pub mod companion;
mod dlc_assets;
mod panel_access;
pub mod static_file;
pub mod story_profile;
pub mod synthetic;
use axum::{
    Router,
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::{Html, Response},
};
use lsg_config::Config;
use std::sync::Arc;
const ANDROID_PREFIX: &str = "/AssetStorages/Android/";
const ANDROID_INDEX: &str = "/AssetStorages/Android/AssetStorage.txt";

// The arm64 client uses both plain asset names and hashes without the CDN
// version segment. Resolve only aliases of files already mounted by this profile.
fn android_routes(
    mut router: Router,
    config: &Config,
    mount: &lsg_assets_master::AssetMount,
) -> Result<Router> {
    use sha2::{Digest, Sha256};
    use std::collections::BTreeMap;
    let Some(prefix) = config.assets.index_route.strip_suffix("/AssetStorage.txt") else {
        return Ok(router);
    };
    if config.assets.index_route == ANDROID_INDEX || !prefix.ends_with("/Android") {
        return Ok(router);
    }
    let index = config.assets.index.clone();
    router = router.route(
        ANDROID_INDEX,
        axum::routing::any(move |method| static_file::serve(index.clone(), method, "text/plain")),
    );
    let mut aliases = BTreeMap::new();
    for (route, path) in &mount.routes {
        if let Some(name) = route.strip_prefix(prefix).and_then(|s| s.strip_prefix('/'))
            && !name.contains('/')
        {
            aliases.insert(name.to_owned(), path.clone());
        }
    }
    let file = config.validation.oracle_source.join("android-named.json");
    if !config.validation.oracle_source.as_os_str().is_empty() && file.try_exists()? {
        let raw = std::fs::read(file)?;
        anyhow::ensure!(
            format!("{:x}", Sha256::digest(&raw))
                == "46890bf21d79e2db9d463aa496cb9523cde88de05802898c80c9995a5e2ff032",
            "unexpected Android alias inventory"
        );
        for (route, hash) in serde_json::from_slice::<BTreeMap<String, String>>(&raw)? {
            if let Some(name) = route.strip_prefix(ANDROID_PREFIX)
                && let Some(path) = mount.routes.get(&format!("{prefix}/{hash}"))
            {
                anyhow::ensure!(
                    !name.contains('/') && !name.contains(".."),
                    "invalid Android alias"
                );
                if let Some(prior) = aliases.insert(name.to_owned(), path.clone()) {
                    anyhow::ensure!(prior == *path, "conflicting Android alias");
                }
            }
        }
    }
    let aliases = Arc::new(aliases);
    Ok(router.route(
        "/AssetStorages/Android/{name}",
        axum::routing::any(move |uri: axum::http::Uri, method: axum::http::Method| {
            let file = uri
                .path()
                .strip_prefix(ANDROID_PREFIX)
                .and_then(|n| aliases.get(n))
                .cloned();
            async move {
                match file {
                    Some(path) => {
                        static_file::serve(path, method, "application/octet-stream").await
                    }
                    None => axum::response::IntoResponse::into_response(StatusCode::NOT_FOUND),
                }
            }
        }),
    ))
}
pub fn router(config: &Config) -> Result<Router> {
    router_shared(config, None)
}
pub fn router_shared(
    config: &Config,
    gateway: Option<Arc<std::sync::Mutex<business::Gateway>>>,
) -> Result<Router> {
    let business_ready = config.business.enabled;
    let mut router = Router::new().route(
        "/healthz",
        axum::routing::get(move || async move {
            axum::Json(
                serde_json::json!({"status":"ok","milestone":if business_ready{"A23.2"}else{"A23.1"},"business_ready":business_ready}),
            )
        }),
    );
    let pages = [
        (
            "disclaimer",
            "Scope",
            include_str!("notices/disclaimer.html"),
        ),
        (
            "changes",
            "Configuration",
            include_str!("notices/changes.html"),
        ),
        (
            "benefits",
            "Features",
            include_str!("notices/benefits.html"),
        ),
    ];
    const POLICY: [(&str, &str); 1] = [(
        "Content-Security-Policy",
        "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    )];
    let document = |title: &str, body: &str| {
        (
            POLICY,
            Html(format!(
                r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title><style>{}</style></head><body><main><h1>{title}</h1>{body}</main></body></html>"#,
                include_str!("notices/style.css")
            )),
        )
    };
    let notice = move || async move {
        document(
            "Local gateway",
            r#"<nav><a href="/offline-info/disclaimer">Scope</a> <a href="/offline-info/changes">Configuration</a> <a href="/offline-info/benefits">Features</a></nav>"#,
        )
    };
    let custom: Vec<_> = config
        .network
        .webview_origins()
        .map(|s| format!("/webview/{s}/"))
        .collect();
    let wrappers = || {
        ["/webview/", "/webview//"]
            .into_iter()
            .chain(custom.iter().map(String::as_str))
    };
    for path in ["/", "/webview"].into_iter().chain(wrappers()) {
        router = router.route(path, axum::routing::get(notice));
    }
    // A client may prepend its WebView prefix to the full page path.
    // Match exact local aliases only. Never fetch an embedded URL.
    let policy_page = || async { (POLICY, Html(include_str!("notices/userpolicy.html"))) };
    for prefix in ["/"].into_iter().chain(wrappers()) {
        router = router.route(
            &format!("{prefix}webview/userpolicy/index.html"),
            axum::routing::get(policy_page),
        );
    }
    for (slug, title, body) in pages {
        let page = move || async move { document(title, body) };
        for prefix in ["/"].into_iter().chain(wrappers()) {
            router = router.route(
                &format!("{prefix}offline-info/{slug}"),
                axum::routing::get(page),
            );
        }
    }
    if config
        .assets
        .route_map
        .extension()
        .is_some_and(|e| e == "sqlite")
    {
        router = asset_routes::attach(router, config)?;
    } else {
        anyhow::ensure!(!config.assets.micro, "micro requires compiled routes");
        let mount = lsg_assets_master::AssetMount::load(
            &config.assets.root,
            &config.assets.overlays,
            &config.assets.route_map,
        )?;
        router = android_routes(router, config, &mount)?;
        for (route, path) in mount.routes {
            router = router.route(
                &route,
                axum::routing::any(move |method: axum::http::Method| {
                    static_file::serve(path.clone(), method, "application/octet-stream")
                }),
            );
        }
    }
    router = router.route_service(
        "/AssetStorage.txt",
        tower_http::services::ServeFile::new(&config.assets.index),
    );
    let index_path = config.assets.index.clone();
    router = router.route(
        &config.assets.index_route,
        axum::routing::any(move |method: axum::http::Method| {
            static_file::serve(index_path.clone(), method, "text/plain")
        }),
    );
    router = router.nest_service(
        "/offline-info/banners",
        tower_http::services::ServeDir::new(&config.language.banners),
    );
    router = router.nest_service(
        "/banners/terminal",
        tower_http::services::ServeDir::new(&config.language.banners),
    );
    // The view base ends in a slash. Only expose the three local images
    // when a leading slash or a WebView wrapper is also present.
    for prefix in ["//"].into_iter().chain(wrappers()) {
        for id in 121..=123 {
            let file = format!("terminal_banner_920220{id}.png");
            router = router.route_service(
                &format!("{prefix}banners/terminal/{file}"),
                tower_http::services::ServeFile::new(config.language.banners.join(file)),
            );
        }
    }
    for path in [
        "/newsupdate",
        "//newsupdate",
        "/favicon.ico",
        "//favicon.ico",
    ] {
        router = router.route(
            path,
            axum::routing::get(|| async { StatusCode::NO_CONTENT }),
        );
    }
    if config.business.enabled {
        let gateway = match gateway {
            None if config.byo.layout.is_some()
                || dlc_assets::Assets::has_menu(config)
                || config.business.story_assets.is_some()
                || !config.business.story_mounts.is_empty() =>
            {
                Some(Arc::new(std::sync::Mutex::new(business::Gateway::load(
                    config,
                )?)))
            }
            other => other,
        };
        if let Some(g) = gateway.clone() {
            router = router.layer(middleware::from_fn(move |req: Request, next: Next| {
                let bytes = if req.uri().path().starts_with("/AssetStorages/") {
                    g.lock()
                        .ok()
                        .and_then(|gateway| gateway.patch_layer())
                        .and_then(|layer| layer.files.get(req.uri().path()).cloned())
                } else {
                    None
                };
                async move {
                    if let Some(bytes) = bytes {
                        let len = bytes.len();
                        let body = match *req.method() {
                            axum::http::Method::GET => axum::body::Body::from(bytes),
                            axum::http::Method::HEAD => axum::body::Body::empty(),
                            _ => {
                                return Response::builder()
                                    .status(405)
                                    .body(axum::body::Body::empty())
                                    .unwrap();
                            }
                        };
                        return Response::builder()
                            .header("content-length", len)
                            .header("content-type", "application/octet-stream")
                            .body(body)
                            .unwrap();
                    }
                    next.run(req).await
                }
            }));
        }
        if let Some(g) = &gateway
            && let Some(assets) = g
                .lock()
                .map_err(|_| anyhow::anyhow!("gateway lock"))?
                .story_assets()
        {
            router = assets.layer(router, config)?;
        }
        router = router.merge(match gateway {
            Some(g) => business::shared_router(g)?,
            None => business::router(config)?,
        });
    } else {
        router = story_dlc::attach(router, config)?;
    }
    let hosts = Arc::new(config.network.allowed_hosts.clone());
    Ok(
        router.layer(middleware::from_fn(move |request: Request, next: Next| {
            let hosts = hosts.clone();
            async move {
                let allowed = request.headers().get_all("host").iter().count() == 1
                    && request
                        .headers()
                        .get("host")
                        .and_then(|h| h.to_str().ok())
                        .is_some_and(|h| {
                            h.parse::<axum::http::uri::Authority>()
                                .ok()
                                .is_some_and(|a| {
                                    hosts
                                        .iter()
                                        .any(|allowed| a.host().eq_ignore_ascii_case(allowed))
                                })
                        });
                if !allowed {
                    return Response::builder()
                        .status(StatusCode::MISDIRECTED_REQUEST)
                        .body(axum::body::Body::empty())
                        .expect("static response");
                }
                next.run(request).await
            }
        })),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;
    #[tokio::test]
    async fn standalone_routes_and_allowlisted_assets() -> Result<()> {
        use lsg_config::{Assets, Language, Network, Runtime, Validation};
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        std::fs::create_dir(root.join("assets"))?;
        std::fs::create_dir(root.join("banners"))?;
        std::fs::write(root.join("assets/fixture"), b"mapped offline asset")?;
        std::fs::write(
            root.join("routes.json"),
            br#"{"/AssetStorages/fixture":"fixture","/AssetStorages/test/Android/a.bin":"fixture"}"#,
        )?;
        std::fs::write(root.join("index.wire"), b"offline index")?;
        for id in [121, 122, 123] {
            std::fs::write(
                root.join(format!("banners/terminal_banner_920220{id}.png")),
                b"fixture banner",
            )?;
        }
        let config = Config {
            codec: Default::default(),
            byo: Default::default(),
            business: Default::default(),
            assets: Assets {
                micro: false,
                root: root.join("assets"),
                overlays: vec![],
                index: root.join("index.wire"),
                index_route: "/AssetStorages/test/Android/AssetStorage.txt".into(),
                route_map: root.join("routes.json"),
                master: root.join("master"),
                verified_manifest: root.join("manifest"),
            },
            language: Language {
                profile: "ja_JP".into(),
                patch: root.join("patch"),
                glossary: root.join("glossary"),
                banners: root.join("banners"),
            },
            runtime: Runtime {
                root: root.join("runtime"),
                saves: root.join("runtime/saves"),
                audit: root.join("runtime/audit"),
                bookmarks: root.join("runtime/bookmarks"),
                transfers: root.join("runtime/transfers"),
                errors: root.join("runtime/errors"),
                cache: root.join("runtime/cache"),
            },
            network: Network {
                webview_origin: "https://localhost:8893".into(),
                webview_aliases: vec!["https://legacy.invalid:8893".into()],
                wireless_host: "localhost".into(),
                tls_port: None,
                bind: "127.0.0.1".parse()?,
                allowed_hosts: vec!["127.0.0.1".into(), "localhost".into()],
                game_port: 8893,
                companion_port: 8894,
            },
            validation: Validation {
                oracle_source: root.join("oracle/src"),
                oracle_config: root.join("oracle/config"),
                sources: None,
                evidence: root.join("evidence"),
            },
        };
        config.validate()?;
        let app = router(&config)?;
        for path in [
            "/",
            "/webview",
            "/webview/",
            "/webview/https://localhost:8893/",
            "/webview/offline-info/changes",
            "/webview//offline-info/benefits",
            "/webview/https://localhost:8893/offline-info/disclaimer",
            "/webview/https://localhost:8893/offline-info/benefits",
            "/healthz",
            "/offline-info/disclaimer",
            "/offline-info/changes",
            "/offline-info/benefits",
            "/offline-info/banners/terminal_banner_920220121.png",
            "/offline-info/banners/terminal_banner_920220122.png",
            "/offline-info/banners/terminal_banner_920220123.png",
            "//banners/terminal/terminal_banner_920220121.png",
            "/webview//banners/terminal/terminal_banner_920220122.png",
            "/AssetStorage.txt",
            ANDROID_INDEX,
            "/AssetStorages/Android/a.bin",
            "/AssetStorages/fixture",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("host", "127.0.0.1")
                        .body(axum::body::Body::empty())?,
                )
                .await?;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024 * 1024).await?;
            assert!(!bytes.is_empty());
            if matches!(
                path,
                "/" | "/webview" | "/webview/" | "/webview/https://localhost:8893/"
            ) {
                let page = std::str::from_utf8(&bytes)?;
                assert!(page.contains("Local gateway") && !page.contains("://"));
            } else if path.contains("/offline-info/") && !path.ends_with(".png") {
                let page = std::str::from_utf8(&bytes)?;
                let title = match path.rsplit('/').next() {
                    Some("disclaimer") => "Scope",
                    Some("benefits") => "Features",
                    Some("changes") => "Configuration",
                    _ => unreachable!(),
                };
                assert_eq!(page.matches("<section>").count(), 1);
                assert!(!page.contains("<script") && !page.contains("url("));
                assert!(page.contains(title) && !page.contains("://"));
            }
        }
        for path in [
            "/webview/userpolicy/index.html",
            "/webview/webview/userpolicy/index.html",
            "/webview//webview/userpolicy/index.html?lang=zh_CN",
            "/webview/https://localhost:8893/webview/userpolicy/index.html",
            "/webview/https://legacy.invalid:8893/webview/userpolicy/index.html",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("host", "127.0.0.1")
                        .body(axum::body::Body::empty())?,
                )
                .await?;
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            let headers = response.headers();
            assert!(headers["content-type"].to_str()?.starts_with("text/html"));
            assert!(
                headers["content-security-policy"]
                    .to_str()?
                    .contains("default-src 'none'")
            );
            let bytes = axum::body::to_bytes(response.into_body(), 32768).await?;
            let page = std::str::from_utf8(&bytes)?;
            assert!(page.contains("非官方页面") && page.contains("不会提交同意"));
            for external in ["<script", "<form", "://", "href=", "src="] {
                assert!(!page.contains(external));
            }
        }
        for path in [
            "/webview/https://localhost:8893/terms",
            "/webview/https://other.invalid/webview/userpolicy/index.html",
            "/webview/https://legacy.invalid:8894/webview/userpolicy/index.html",
            "/webview/userpolicy/missing.html",
            "/webview/https://other.invalid/",
            "/webview/offline-info/unknown",
            "/webview/https://localhost:8893.evil.invalid/",
        ] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .uri(path)
                        .header("host", "127.0.0.1")
                        .body(axum::body::Body::empty())?,
                )
                .await?;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path}");
        }
        for (path, code) in [
            ("/AssetStorages/Android/unknown.bin", 404),
            ("/AssetStorages/Android/a.bin", 405),
            ("/webview/https://localhost:8893/", 405),
        ] {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(path)
                        .header("host", "127.0.0.1")
                        .body(axum::body::Body::empty())?,
                )
                .await?;
            assert_eq!(resp.status(), code);
        }
        assert_eq!(
            app.oneshot(
                Request::builder()
                    .uri("/healthz")
                    .header("host", "unknown.invalid")
                    .body(axum::body::Body::empty())?
            )
            .await?
            .status(),
            StatusCode::MISDIRECTED_REQUEST
        );
        Ok(())
    }
}
