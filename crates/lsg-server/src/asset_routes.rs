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
fn open_routes(c: &Config) -> Result<Routes> {
    let a = &c.assets;
    let db = Connection::open_with_flags(&a.route_map, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA cache_size=-512;")?;
    db.prepare("SELECT name,overlay FROM files LIMIT 1")?;
    Ok(Routes {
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
    })
}

// A micro pack may have no server-side copy of assets cached by the client.
// In that case the route index, not the local directory, determines availability.
impl Routes {
    fn figure_available(&self, id: i64) -> Result<bool> {
        let name = format!("CharaFigure_{id}0.unity3d");
        if self.base.is_none() {
            return Ok(self.db.lock().map_err(|_| anyhow::anyhow!("asset index"))?
                .query_row("SELECT EXISTS(SELECT 1 FROM files WHERE name=coalesce((SELECT hash FROM aliases WHERE name=?1),?1))", [&name], |r| r.get(0))?);
        }
        match self.resolve(&name) {
            Ok(Some(path)) => Ok(path.is_file() && path.metadata()?.len() > 0),
            Ok(None) => Ok(false),
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }
    fn needs_guide(&self, original: i64, alternate: i64) -> Result<bool> {
        Ok(!self.figure_available(original)? && self.figure_available(alternate)?)
    }
}

pub(super) fn use_alternate_guide(c: &Config, original: i64, alternate: i64) -> bool {
    // Without an indexed map the absence of a named route is inconclusive.
    c.assets
        .route_map
        .extension()
        .is_some_and(|e| e == "sqlite")
        && open_routes(c)
            .and_then(|r| r.needs_guide(original, alternate))
            .unwrap_or(false)
}

pub(super) fn attach(mut router: Router, c: &Config) -> Result<Router> {
    let a = &c.assets;
    let routes = Arc::new(open_routes(c)?);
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

#[cfg(test)]
mod guide_tests {
    use super::*;
    #[test]
    fn guide_requires_missing_original_and_resolvable_alternate() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().canonicalize()?;
        let db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE files(name TEXT PRIMARY KEY,overlay TEXT);CREATE TABLE aliases(name TEXT PRIMARY KEY,hash TEXT);INSERT INTO aliases VALUES('CharaFigure_110.unity3d','first'),('CharaFigure_220.unity3d','next');INSERT INTO files VALUES('next',NULL);")?;
        let mut routes = Routes {
            db: Mutex::new(db),
            base: Some(dir.clone()),
            overlay: dir.clone(),
        };
        assert!(!routes.needs_guide(11, 22)?);
        std::fs::write(dir.join("next"), b"test")?;
        assert!(routes.needs_guide(11, 22)?);
        routes
            .db
            .lock()
            .unwrap()
            .execute("INSERT INTO files VALUES ('first','original')", [])?;
        assert!(routes.needs_guide(11, 22)?);
        std::fs::write(dir.join("original"), b"test")?;
        assert!(!routes.needs_guide(11, 22)?);
        routes.base = None;
        assert!(!routes.needs_guide(11, 22)?);
        routes
            .db
            .lock()
            .unwrap()
            .execute("DELETE FROM files WHERE name='first'", [])?;
        assert!(routes.needs_guide(11, 22)?);
        assert!(!routes.needs_guide(11, 33)?);
        Ok(())
    }
}
