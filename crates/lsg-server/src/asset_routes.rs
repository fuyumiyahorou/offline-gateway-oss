//! One indexed handler instead of one Axum route per asset.
use super::*;
use anyhow::Context;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::{
    path::{Component, Path, PathBuf},
    sync::Mutex,
};
struct Routes {
    db: Mutex<Connection>,
    base: Option<PathBuf>,
    overlay: PathBuf,
}
impl Routes {
    fn resolve(&self, name: &str) -> Result<Option<PathBuf>> {
        let db = self.db.lock().map_err(|_| anyhow::anyhow!("asset index"))?;
        let row:Option<(String,Option<String>)>=db.prepare_cached(
 "SELECT name,overlay FROM files WHERE name=coalesce((SELECT hash FROM aliases WHERE name=?1),?1)")?
 .query_row([name],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
        let Some((file, overlay)) = row else {
            return Ok(None);
        };
        let (dir, rel) = match overlay {
            Some(path) => (&self.overlay, path),
            None => {
                let Some(dir) = &self.base else {
                    return Ok(None);
                };
                (dir, file)
            }
        };
        anyhow::ensure!(
            !rel.is_empty()
                && Path::new(&rel)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_))),
            "asset path"
        );
        let file = dir.join(rel).canonicalize()?;
        anyhow::ensure!(file.starts_with(dir), "asset escape");
        Ok(Some(file))
    }
}
pub(super) fn attach(mut router: Router, c: &Config) -> Result<Router> {
    let a = &c.assets;
    let db = Connection::open_with_flags(&a.route_map, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA cache_size=-512;")?;
    db.prepare("SELECT name,overlay FROM files LIMIT 1")?;
    let routes = Arc::new(Routes {
        db: Mutex::new(db),
        base: if a.micro {
            // Optional USB-seeded phone cache, still restricted to indexed files.
            std::env::var_os("LSG_MOBILE_CACHE")
                .map(PathBuf::from)
                .map(|dir| dir.canonicalize())
                .transpose()?
        } else {
            Some(a.root.canonicalize()?)
        },
        overlay: a
            .overlays
            .first()
            .context("overlay mount")?
            .canonicalize()?,
    });
    let prefix = a
        .index_route
        .strip_suffix("/AssetStorage.txt")
        .context("index route")?;
    let mut prefixes = vec![prefix];
    if a.index_route != ANDROID_INDEX {
        let index = a.index.clone();
        router = router.route(
            ANDROID_INDEX,
            axum::routing::any(move |method| {
                static_file::serve(index.clone(), method, "text/plain")
            }),
        );
        prefixes.push("/AssetStorages/Android");
    }
    for p in prefixes {
        let files = routes.clone();
        router = router.route(
            &format!("{p}/{{name}}"),
            axum::routing::any(move |uri: axum::http::Uri, method: axum::http::Method| {
                let files = files.clone();
                async move {
                    use axum::response::IntoResponse;
                    let file = tokio::task::spawn_blocking(move || {
                        files.resolve(uri.path().rsplit('/').next().unwrap_or(""))
                    })
                    .await;
                    match file {
                        Ok(Ok(Some(p))) => {
                            static_file::serve(p, method, "application/octet-stream").await
                        }
                        _ => StatusCode::NOT_FOUND.into_response(),
                    }
                }
            }),
        );
    }
    Ok(router)
}
