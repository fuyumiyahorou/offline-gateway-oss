//! Game TLS never implicitly enables a second management listener.
use anyhow::{Context, Result, ensure};
use std::{
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
    server::TlsStream,
};
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    address: Ipv4Addr,
    peers: Vec<Ipv4Addr>,
    certificate: PathBuf,
    key: PathBuf,
    companion: Option<LocalCompanion>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LocalCompanion {
    address: Ipv4Addr,
    peers: Vec<Ipv4Addr>,
}
impl LocalCompanion {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.address.is_loopback()
                && !self.peers.is_empty()
                && self.peers.iter().all(Ipv4Addr::is_loopback),
            "companion must stay on loopback"
        );
        Ok(())
    }
}
fn private(ip: Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
}
pub struct Listener {
    tcp: TcpListener,
    acceptor: TlsAcceptor,
    peers: Vec<Ipv4Addr>,
    handshakes: tokio::task::JoinSet<Option<(TlsStream<TcpStream>, SocketAddr)>>,
}
impl axum::serve::Listener for Listener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
            result=self.handshakes.join_next(),if !self.handshakes.is_empty()=>{
            if let Some(Ok(Some(s)))=result{return s}
            },
            accepted=self.tcp.accept(),if self.handshakes.len()<32=>{
            let Ok((socket,addr))=accepted else{tokio::time::sleep(Duration::from_secs_f64(0.2)).await;continue};
            if !self.peers.iter().any(|ip|addr.ip()==*ip){continue}
            let tls=self.acceptor.clone();
            self.handshakes.spawn(async move{
            let stream=tokio::time::timeout(Duration::from_secs(5),tls.accept(socket)).await.ok()?.ok()?;
            Some((stream,addr))
            });
            }
            }
        }
    }
    fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.tcp.local_addr()
    }
}
pub async fn bind(
    root: &Path,
    ports: [u16; 2],
    mobile: bool,
) -> Result<Option<(Listener, Option<Listener>)>> {
    let file = root.join("private-tls.json");
    if !file.try_exists()? {
        return Ok(None);
    }
    let s: Settings = serde_json::from_slice(&std::fs::read(file)?)?;
    if mobile {
        ensure!(
            s.address == Ipv4Addr::LOCALHOST
                && s.peers == [Ipv4Addr::LOCALHOST]
                && s.companion.is_none(),
            "mobile TLS must stay local"
        );
    }
    ensure!(
        private(s.address) && !s.peers.is_empty() && s.peers.iter().all(|p| private(*p)),
        "explicit private addresses required"
    );
    let cert =
        CertificateDer::pem_file_iter(root.join(&s.certificate))?.collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(root.join(&s.key)).context("TLS key")?;
    #[expect(
        deprecated,
        reason = "ring is the configured provider for the local Android TLS 1.2/1.3 endpoint"
    )]
    let config = ServerConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(cert, key)?;
    let tls = TlsAcceptor::from(Arc::new(config));
    let listener = |address: Ipv4Addr, port, peers| {
        let tls = &tls;
        async move {
            let tcp = TcpListener::bind((address, port)).await?;
            Ok::<_, std::io::Error>(Listener {
                tcp,
                acceptor: tls.clone(),
                peers,
                handshakes: Default::default(),
            })
        }
    };
    let panel = if let Some(p) = s.companion {
        p.validate()?;
        Some(listener(p.address, ports[1], p.peers).await?)
    } else {
        None
    };
    Ok(Some((listener(s.address, ports[0], s.peers).await?, panel)))
}
#[cfg(test)]
mod tests {
    #[test]
    fn game_peers_never_authorize_management() {
        let settings: super::Settings = serde_json::from_str(r#"{"address":"192.168.137.1","peers":["192.168.137.2"],"certificate":"cert","key":"key"}"#).unwrap();
        assert!(settings.companion.is_none());
        let mut local = super::LocalCompanion {
            address: "127.0.0.2".parse().unwrap(),
            peers: vec![std::net::Ipv4Addr::LOCALHOST],
        };
        assert!(local.validate().is_ok());
        local.address = settings.address;
        assert!(local.validate().is_err());
        local.address = std::net::Ipv4Addr::LOCALHOST;
        local.peers = settings.peers;
        assert!(local.validate().is_err());
    }
    #[test]
    fn explicit_private_only() {
        for (ip, expected) in [
            ("0.0.0.0", false),
            ("203.0.113.4", false),
            ("100.64.0.5", true),
            ("127.0.0.2", true),
            ("100.128.0.1", false),
        ] {
            assert_eq!(super::private(ip.parse().unwrap()), expected);
        }
    }
}
