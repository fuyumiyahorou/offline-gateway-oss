//! Only attached to the peer-filtered desktop TLS listener.
use crate::phone_sync::{LIMIT, Slot, decision};
use anyhow::{Context, Result, bail, ensure};
use axum::{Router, http::StatusCode, response::IntoResponse};
use lsg_config::Config;
use lsg_server::business::Gateway;
use std::{
    fs,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_rustls::rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
    pki_types::{CertificateDer, pem::PemObject},
};

const PATH: &str = "/private/save-sync";
fn credential(root: &Path) -> Result<String> {
    let key = fs::read_to_string(root.join("sync.key"))?;
    let key = key.trim();
    ensure!(
        key.len() == 64 && key.bytes().all(|x| x.is_ascii_hexdigit()),
        "invalid sync.key"
    );
    Ok(format!("Bearer {key}"))
}

pub fn attach(
    app: Router,
    root: &Path,
    gateway: Arc<Mutex<Gateway>>,
    config: Config,
) -> Result<Router> {
    if !root.join("sync.key").try_exists()? {
        return Ok(app);
    }
    let expected = credential(root)?;
    let route = axum::routing::post(move |request: axum::extract::Request| async move {
        let auth = request
            .headers()
            .get("authorization")
            .map(|x| x.as_bytes())
            .unwrap_or_default();
        let hash = |s: &[u8]| ring::digest::digest(&ring::digest::SHA256, s);
        if hash(auth).as_ref() != hash(expected.as_bytes()).as_ref() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let Ok(data) = tokio::time::timeout(
            Duration::from_secs(45),
            axum::body::to_bytes(request.into_body(), LIMIT),
        )
        .await
        .unwrap_or_else(|_| Err(axum::Error::new("timeout"))) else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        match tokio::task::spawn_blocking(move || exchange(&config, &gateway, &data)).await {
            Ok(Ok(reply)) => ([("cache-control", "no-store")], reply).into_response(),
            Ok(Err(e)) => {
                let reason = match e.to_string().as_str() {
                    "older revision blocked" => "older revision blocked",
                    "unfinished battle" => "unfinished battle",
                    "userId mismatch" => "userId mismatch",
                    _ => "save verification failed",
                };
                (StatusCode::CONFLICT, reason).into_response()
            }
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    });
    Ok(app.route(PATH, route))
}

fn slot<'a>(config: &'a Config, name: &'a str) -> Result<Slot<'a>> {
    ensure!(
        name.strip_prefix("slot-")
            .is_some_and(|x| x.parse::<u32>().is_ok())
    );
    let entry = config
        .business
        .slots
        .iter()
        .find(|s| s.hot == config.runtime.saves.join(format!("{name}.sqlite")))
        .context("unknown slot")?;
    Ok(Slot {
        hot: &entry.hot,
        bookmarks: &config.runtime.bookmarks,
        name,
    })
}

fn exchange(config: &Config, gateway: &Mutex<Gateway>, data: &[u8]) -> Result<Vec<u8>> {
    let (&mode, data) = data.split_first().context("mode")?;
    ensure!(matches!(mode, 1 | 2 | 4 | 5));
    let n = data.iter().take(20).position(|&x| x == 0).context("slot")?;
    let slot = slot(config, std::str::from_utf8(&data[..n])?)?;
    let (phone, file) = slot.stage(&data[n + 1..])?;
    let mut guard = gateway
        .lock()
        .map_err(|_| anyhow::anyhow!("gateway unavailable"))?;
    let (pc, mut bytes) = slot.snapshot()?;
    let action = decision(&pc, &phone, mode)?;
    if action == 2 {
        guard.import_save(slot.hot, &file.path().join("incoming.sqlite"), || {
            slot.install(&pc, &phone, file)
        })?;
    }
    if action != 1 {
        bytes.clear()
    }
    bytes.insert(0, action);
    Ok(bytes)
}

pub fn run(config: &Config, root: &Path) -> Result<()> {
    let name = std::env::args().nth(3).context("slot")?;
    let slot = slot(config, &name)?;
    let mode = match std::env::args().nth(4).as_deref() {
        Some("pull") => 1,
        Some("push") => 2,
        Some("rollback-pull") => 4,
        Some("rollback-push") => 5,
        _ => bail!("direction"),
    };
    let auth = credential(root)?;
    let (phone, bytes) = slot.snapshot()?;
    let mut ca = RootCertStore::empty();
    ca.add(CertificateDer::from_pem_file(root.join("tls/CA.pem"))?)?;
    #[expect(deprecated, reason = "ring matches the private TLS listener")]
    let tls = ClientConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(ca)
    .with_no_client_auth();
    let host = config.network.wireless_host.as_str();
    let port = config.network.tls_port.unwrap_or(config.network.game_port);
    let addr = (host, port)
        .to_socket_addrs()?
        .find(|a| matches!(a.ip(),std::net::IpAddr::V4(v) if v.is_private() || v.is_loopback()))
        .context("private Wi-Fi address required")?;
    let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(6))?;
    let timeout = Some(Duration::from_secs(40));
    socket.set_read_timeout(timeout)?;
    socket.set_write_timeout(timeout)?;
    let mut stream = StreamOwned::new(
        ClientConnection::new(Arc::new(tls), host.to_owned().try_into()?)?,
        socket,
    );
    write!(
        stream,
        "POST {PATH} HTTP/1.1\r\nHost: {host}:{port}\r\nAuthorization: {auth}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len() + 2 + name.len()
    )?;
    stream.write_all(&[mode])?;
    stream.write_all(name.as_bytes())?;
    stream.write_all(&[0])?;
    stream.write_all(&bytes)?;
    stream.flush()?;
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        ensure!(header.len() < 4096);
        let mut b = [0];
        stream.read_exact(&mut b)?;
        header.push(b[0]);
    }
    let header = std::str::from_utf8(&header)?;
    let size: usize = header
        .lines()
        .find_map(|s| {
            s.split_once(':')
                .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .map(|(_, v)| v.trim())
        })
        .context("response length")?
        .parse()?;
    ensure!((1..=LIMIT).contains(&size));
    let mut reply = vec![0; size];
    stream.read_exact(&mut reply)?;
    if header.starts_with("HTTP/1.1 409 ") {
        bail!("{}", String::from_utf8_lossy(&reply))
    }
    ensure!(
        header.starts_with("HTTP/1.1 200 "),
        "sync authentication or HTTP failure"
    );
    match reply[0] {
        0 => println!("Unchanged · revision {}", phone.revision),
        1 if mode == 1 || mode == 4 => {
            let (pc, file) = slot.stage(&reply[1..])?;
            ensure!(decision(&pc, &phone, mode)? == 1);
            slot.install(&phone, &pc, file)?;
            println!("Pulled · revision {} · integrity_check ok", pc.revision)
        }
        2 if mode == 2 || mode == 5 => {
            println!("Pushed · revision {} · integrity_check ok", phone.revision)
        }
        _ => bail!("unexpected reply"),
    }
    Ok(())
}
