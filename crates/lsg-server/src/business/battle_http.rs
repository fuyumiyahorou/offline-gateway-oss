//! Acceptance HTTP harness with an ephemeral loopback listener and orderly stop.
use super::*;
use std::{
    future::Future,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    task::{Context as TaskContext, Poll},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
};
use tower::{Service, ServiceExt};
struct Control {
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<std::io::Result<()>>>,
}
#[derive(Clone)]
pub(super) struct Harness {
    router: Option<Router>,
    address: Option<SocketAddr>,
    control: Option<Arc<Mutex<Control>>>,
}
impl Harness {
    pub async fn start(config: &Config, loopback: bool) -> Result<Self> {
        Self::from_router(super::router(config)?, loopback).await
    }
    pub async fn from_router(router: Router, loopback: bool) -> Result<Self> {
        if !loopback {
            return Ok(Self {
                router: Some(router),
                address: None,
                control: None,
            });
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let (stop, receiver) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = receiver.await;
                })
                .await
        });
        Ok(Self {
            router: None,
            address: Some(address),
            control: Some(Arc::new(Mutex::new(Control {
                stop: Some(stop),
                task: Some(task),
            }))),
        })
    }
    pub async fn stop(self) -> Result<()> {
        if let Some(control) = &self.control {
            let (stop, task) = {
                let mut control = control
                    .lock()
                    .map_err(|_| anyhow::anyhow!("HTTP acceptance control poisoned"))?;
                (control.stop.take(), control.task.take())
            };
            if let Some(stop) = stop {
                let _ = stop.send(());
            }
            if let Some(task) = task {
                task.await??;
            }
        }
        // Await destruction before another complete master can be loaded.
        drop(self);
        Ok(())
    }
}
async fn exchange(
    address: SocketAddr,
    request: axum::http::Request<axum::body::Body>,
) -> Result<Response> {
    ensure!(
        address.ip().is_loopback(),
        "acceptance HTTP is loopback-only"
    );
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, 64 * 1024 * 1024).await?;
    let path = parts.uri.path_and_query().map_or("/", |v| v.as_str());
    let mut head = format!(
        "{} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {}\r\n",
        parts.method,
        body.len()
    );
    for (name, value) in &parts.headers {
        if !["host", "connection", "content-length"].contains(&name.as_str()) {
            head.push_str(name.as_str());
            head.push_str(": ");
            head.push_str(value.to_str()?);
            head.push_str("\r\n");
        }
    }
    head.push_str("\r\n");
    let mut stream = TcpStream::connect(address).await?;
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&body).await?;
    let mut wire = Vec::new();
    stream
        .take(64 * 1024 * 1024 + 65536)
        .read_to_end(&mut wire)
        .await?;
    let split = wire
        .windows(4)
        .position(|v| v == b"\r\n\r\n")
        .context("loopback HTTP response headers missing")?;
    let headers = std::str::from_utf8(&wire[..split])?;
    let mut lines = headers.split("\r\n");
    let status = lines
        .next()
        .context("HTTP status line")?
        .split_ascii_whitespace()
        .nth(1)
        .context("HTTP status code")?
        .parse::<u16>()?;
    let mut builder = axum::http::Response::builder().status(status);
    let mut length = None;
    let mut chunked = false;
    for line in lines {
        let (name, value) = line.split_once(':').context("HTTP header syntax")?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            ensure!(
                value.eq_ignore_ascii_case("chunked"),
                "unsupported loopback transfer coding"
            );
            chunked = true;
            continue;
        }
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.parse::<usize>()?);
        }
        builder = builder.header(name, value);
    }
    let raw = &wire[split + 4..];
    let body = if chunked {
        ensure!(length.is_none(), "ambiguous loopback HTTP length");
        let mut cursor = 0_usize;
        let mut decoded = Vec::new();
        loop {
            let line = raw[cursor..]
                .windows(2)
                .position(|v| v == b"\r\n")
                .context("HTTP chunk size line missing")?;
            let text = std::str::from_utf8(&raw[cursor..cursor + line])?;
            let size = usize::from_str_radix(
                text.split(';').next().context("HTTP chunk size")?.trim(),
                16,
            )?;
            cursor += line + 2;
            if size == 0 {
                if raw.get(cursor..cursor + 2) == Some(b"\r\n") {
                    cursor += 2;
                } else {
                    let trailers = raw[cursor..]
                        .windows(4)
                        .position(|v| v == b"\r\n\r\n")
                        .context("HTTP chunk trailers incomplete")?;
                    cursor += trailers + 4;
                }
                ensure!(cursor == raw.len(), "HTTP chunk stream has trailing bytes");
                break;
            }
            let end = cursor
                .checked_add(size)
                .context("HTTP chunk length overflow")?;
            let chunk = raw.get(cursor..end).context("HTTP chunk truncated")?;
            ensure!(
                decoded
                    .len()
                    .checked_add(size)
                    .is_some_and(|v| v <= 64 * 1024 * 1024),
                "HTTP response too large"
            );
            decoded.extend_from_slice(chunk);
            ensure!(
                raw.get(end..end + 2) == Some(b"\r\n"),
                "HTTP chunk delimiter missing"
            );
            cursor = end + 2;
        }
        builder = builder.header("content-length", decoded.len());
        decoded
    } else {
        ensure!(
            length == Some(raw.len()),
            "loopback HTTP body length differs"
        );
        raw.to_vec()
    };
    Ok(builder.body(axum::body::Body::from(body))?)
}
impl Service<axum::http::Request<axum::body::Body>> for Harness {
    type Response = Response;
    type Error = anyhow::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Response>> + Send>>;
    fn poll_ready(&mut self, _: &mut TaskContext<'_>) -> Poll<Result<()>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, request: axum::http::Request<axum::body::Body>) -> Self::Future {
        if let Some(address) = self.address {
            // Initial master compilation is independent of hot battle budgets.
            let seconds = if request.uri().path() == "/gamedata/top" {
                60
            } else {
                5
            };
            return Box::pin(async move {
                tokio::time::timeout(
                    std::time::Duration::from_secs(seconds),
                    exchange(address, request),
                )
                .await?
            });
        }
        let app = self
            .router
            .as_ref()
            .expect("in-process acceptance router")
            .clone();
        Box::pin(async move { Ok(app.oneshot(request).await?) })
    }
}
