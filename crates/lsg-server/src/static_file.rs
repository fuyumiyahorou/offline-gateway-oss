//! Read-only mapped file chunks. Bytes owns each mapping: no asset copy or heap-sized read.
use axum::{
    body::Body,
    http::{Method, Response, StatusCode, header},
};
use bytes::Bytes;
use std::{
    convert::Infallible,
    fs::{File, OpenOptions},
    path::PathBuf,
};
struct Mapping {
    _file: File,
    map: memmap2::Mmap,
}
impl AsRef<[u8]> for Mapping {
    fn as_ref(&self) -> &[u8] {
        &self.map
    }
}
fn open(path: PathBuf) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    // Windows denies concurrent writers/deleters for the lifetime of this mapping.
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    options.open(path)
}

// Each window owns only its own pages. Once TLS has consumed the last slice
// of a window, it can be unmapped even while the rest of the reply is queued.
pub(crate) fn master_chunks(path: PathBuf) -> std::io::Result<Vec<Bytes>> {
    let file = open(path)?;
    let len = file.metadata()?.len();
    let mut chunks = Vec::new();
    const WINDOW: usize = 512 * 1024;
    for offset in (0..len).step_by(WINDOW) {
        let size = (len - offset).min(WINDOW as u64) as usize;
        // SAFETY: immutable compiled pack, same sharing contract as mapped().
        let map = unsafe {
            memmap2::MmapOptions::new()
                .offset(offset)
                .len(size)
                .map(&file)?
        };
        #[cfg(windows)]
        let bytes = Bytes::from_owner(Mapping {
            _file: file.try_clone()?,
            map,
        });
        #[cfg(not(windows))]
        let bytes = Bytes::from_owner(map);
        for start in (0..size).step_by(65536) {
            chunks.push(bytes.slice(start..(start + 65536).min(size)));
        }
    }
    Ok(chunks)
}
pub(crate) fn mapped(path: PathBuf) -> std::io::Result<Bytes> {
    let file = open(path)?;
    if file.metadata()?.len() == 0 {
        return Ok(Bytes::new());
    }
    // SAFETY: configured inputs are immutable. On Windows the file handle additionally
    // excludes write/delete sharing, preventing truncation while any Bytes slice lives.
    let map = unsafe { memmap2::MmapOptions::new().map(&file)? };
    Ok(Bytes::from_owner(Mapping { _file: file, map }))
}
pub async fn serve(path: PathBuf, method: Method, content_type: &'static str) -> Response<Body> {
    if method != Method::GET && method != Method::HEAD {
        return Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .body(Body::empty())
            .expect("static status");
    }
    let data = match tokio::task::spawn_blocking(move || mapped(path)).await {
        Ok(Ok(data)) => data,
        _ => {
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Body::empty())
                .expect("static status");
        }
    };
    let len = data.len();
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let chunks = (0..len)
            .step_by(64 * 1024)
            .map(move |start| Ok::<_, Infallible>(data.slice(start..(start + 64 * 1024).min(len))));
        Body::from_stream(futures_util::stream::iter(chunks))
    };
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, len)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .body(body)
        .expect("static file headers")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn master_windows_keep_order_and_tail() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("master");
        let data = (0..1_250_013).map(|n| (n % 251) as u8).collect::<Vec<_>>();
        std::fs::write(&path, &data)?;
        let chunks = master_chunks(path)?;
        assert!(chunks.iter().all(|chunk| chunk.len() <= 65536));
        assert_eq!(chunks.concat(), data);
        Ok(())
    }
    #[tokio::test]
    async fn mapped_chunks_and_head() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("asset");
        let data = vec![91u8; 180_001];
        std::fs::write(&path, &data)?;
        let response = serve(path.clone(), Method::GET, "application/octet-stream").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            axum::body::to_bytes(response.into_body(), data.len())
                .await?
                .as_ref(),
            data
        );
        let response = serve(path, Method::HEAD, "application/octet-stream").await;
        assert_eq!(
            response.headers()[header::CONTENT_LENGTH],
            data.len().to_string()
        );
        assert!(
            axum::body::to_bytes(response.into_body(), 1)
                .await?
                .is_empty()
        );
        Ok(())
    }
}
