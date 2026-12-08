//! TLS for the socket layer.
//!
//! rustls runs on the thread that already owns the socket, so the isolate
//! thread still never touches TLS state — the same boundary native.rs draws for
//! plain sockets. `TlsIo` exists because a client and a server connection are
//! two different rustls types and the read/write pump must not be written
//! twice.

use std::io::{Cursor, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    ClientConfig, ClientConnection, DigitallySignedStruct, RootCertStore, ServerConfig,
    ServerConnection, SignatureScheme,
};

/// One provider for the whole process: rustls builds its cipher suites from it,
/// and constructing one per connection costs more than a handshake's worth of
/// work on a short-lived socket.
///
/// `ring` is the only provider this build links — the alternative, aws-lc-rs,
/// drags in a BoringSSL build on both platforms. Ring's provider is marked
/// deprecated for lacking post-quantum key exchange, which is a property of
/// this build and is listed in docs/COMPAT.md rather than hidden.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    static P: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    P.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider()))
        .clone()
}

/// What `rejectUnauthorized: false` buys: the handshake completes and the
/// certificate is stored, but nothing is checked against a root. Node exposes
/// the same switch through `tls.connect`, and local dev servers rely on it.
#[derive(Debug)]
struct TrustAny;

impl ServerCertVerifier for TrustAny {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

fn roots_with(ca_pem: &str) -> Result<RootCertStore, String> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if !ca_pem.trim().is_empty() {
        let mut r = Cursor::new(ca_pem.as_bytes());
        let mut added = 0;
        for c in rustls_pemfile::certs(&mut r) {
            let c = c.map_err(|e| format!("ca: {}", e))?;
            roots
                .add(c)
                .map_err(|e| format!("ca: {}", e))?;
            added += 1;
        }
        if added == 0 {
            return Err("ca: no PEM certificate in the string".into());
        }
    }
    Ok(roots)
}

/// The default client config — Mozilla's root set, no client certificate — is
/// shared, because every `https` request in a job would otherwise pay for
/// loading ~150 anchors.
pub fn default_client() -> Arc<ClientConfig> {
    static C: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    C.get_or_init(|| {
        build_client("", true).expect("the built-in root set loads")
    })
    .clone()
}

pub fn build_client(ca_pem: &str, reject_unauthorized: bool) -> Result<Arc<ClientConfig>, String> {
    build_client_alpn(ca_pem, reject_unauthorized, &[])
}

/// The same, offering `alpn` as the protocol list. `http2.connect` offers
/// `h2`; `fetch` and `https` offer nothing, which is what keeps them on the
/// HTTP/1.1 path the server already answers.
pub fn build_client_alpn(
    ca_pem: &str,
    reject_unauthorized: bool,
    alpn: &[&[u8]],
) -> Result<Arc<ClientConfig>, String> {
    let b = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    let mut cfg = if reject_unauthorized {
        let roots = roots_with(ca_pem)?;
        b.with_root_certificates(roots).with_no_client_auth()
    } else {
        b.dangerous()
            .with_custom_certificate_verifier(Arc::new(TrustAny))
            .with_no_client_auth()
    };
    if !alpn.is_empty() {
        cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    }
    Ok(Arc::new(cfg))
}

pub fn build_server(cert_pem: &str, key_pem: &str) -> Result<Arc<ServerConfig>, String> {
    build_server_alpn(cert_pem, key_pem, &[])
}

/// The same, advertising `alpn`. A server that answers both protocols offers
/// `h2` first and keeps `http/1.1` behind it, which is the whole of
/// `allowHTTP1`: the client picks, and the handshake records what it picked in
/// `alpn_protocol()`.
pub fn build_server_alpn(
    cert_pem: &str,
    key_pem: &str,
    alpn: &[&[u8]],
) -> Result<Arc<ServerConfig>, String> {
    let mut r = Cursor::new(cert_pem.as_bytes());
    let certs: Vec<CertificateDer<'static>> = rustls_pemfile::certs(&mut r)
        .collect::<Result<_, _>>()
        .map_err(|e| format!("cert: {}", e))?;
    if certs.is_empty() {
        return Err("cert: no PEM certificate in the string".into());
    }
    let key_src = if key_pem.trim().is_empty() {
        cert_pem
    } else {
        key_pem
    };
    let mut kr = Cursor::new(key_src.as_bytes());
    let key = rustls_pemfile::private_key(&mut kr)
        .map_err(|e| format!("key: {}", e))?
        .ok_or_else(|| "key: no PEM private key in the string".to_string())?;
    let mut cfg = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("cert/key: {}", e))?;
    if !alpn.is_empty() {
        cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
        // The server's order, not the client's, decides: a client that offers
        // both must get `h2`, which is what listing `h2` first means. rustls
        // otherwise follows the client's preference, and a client that lists
        // `http/1.1` first would silently never see HTTP/2.
        cfg.ignore_client_order = true;
    }
    Ok(Arc::new(cfg))
}

/// Any connected stream, plain or TLS — what `fetch` writes one request into.
pub trait Conn: Read + Write + Send {}
impl<T: Read + Write + Send> Conn for T {}

/// Read and write on a TLS stream, plus the two calls the pump needs that the
/// std traits do not carry.
pub trait TlsIo: Read + Write + Send {
    fn send_close_notify(&mut self);
    fn set_read_timeout(&self, d: Duration);
    /// The protocol the handshake agreed on: `h2`, `http/1.1`, or nothing when
    /// the client offered no list. This is the whole of `allowHTTP1` — the
    /// server does not decide, the client does, and this reports its answer.
    fn alpn(&self) -> String;
}

/// So the HTTP/2 driver can be written once over `TlsIo` and handed either a
/// TLS stream or a cleartext socket behind one boxed trait object.
impl TlsIo for Box<dyn TlsIo> {
    fn send_close_notify(&mut self) {
        (**self).send_close_notify();
    }
    fn set_read_timeout(&self, d: Duration) {
        (**self).set_read_timeout(d);
    }
    fn alpn(&self) -> String {
        (**self).alpn()
    }
}

macro_rules! tls_io {
    ($t:ty) => {
        impl TlsIo for $t {
            fn send_close_notify(&mut self) {
                self.conn.send_close_notify();
            }
            fn set_read_timeout(&self, d: Duration) {
                let _ = self.sock.set_read_timeout(Some(d));
            }
            fn alpn(&self) -> String {
                self.conn
                    .alpn_protocol()
                    .map(|p| String::from_utf8_lossy(p).to_string())
                    .unwrap_or_default()
            }
        }
    };
}
tls_io!(rustls::StreamOwned<ClientConnection, TcpStream>);
tls_io!(rustls::StreamOwned<ServerConnection, TcpStream>);

/// A cleartext socket, so the HTTP/2 pump can be written once over `TlsIo`
/// instead of twice. `h2c` (`http2.createServer()`, and curl's prior-knowledge
/// form) has no records to close and no certificate to check, so the
/// close-notify is the FIN `shutdown(Write)` sends.
impl TlsIo for TcpStream {
    fn send_close_notify(&mut self) {
        let _ = self.shutdown(std::net::Shutdown::Write);
    }
    fn set_read_timeout(&self, d: Duration) {
        let _ = self.set_read_timeout(Some(d));
    }
    fn alpn(&self) -> String {
        String::new()
    }
}

pub struct Client {
    pub stream: rustls::StreamOwned<ClientConnection, TcpStream>,
    pub peer: String,
}

/// Connect and finish the handshake. The certificate is verified here, before
/// the JS side ever sees an 'open' event, which is why `tls.connect` can emit
/// 'secureConnect' on that event and mean it.
pub fn connect(
    host: &str,
    port: u16,
    server_name: &str,
    cfg: Arc<ClientConfig>,
) -> Result<Client, String> {
    let sock = TcpStream::connect((host, port))
        .map_err(|e| format!("connect {}:{}: {}: {}", host, port, e.kind(), e))?;
    handshake_over(sock, server_name, cfg, format!("{}:{}", host, port))
}

/// The same, to an address the caller already resolved and checked — which is
/// how `fetch` keeps its resolve-once rule while still speaking TLS.
pub fn connect_addr(
    addr: std::net::SocketAddr,
    server_name: &str,
    cfg: Arc<ClientConfig>,
) -> Result<rustls::StreamOwned<ClientConnection, TcpStream>, String> {
    let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(10))
        .map_err(|e| format!("connect {}: {}: {}", addr, e.kind(), e))?;
    Ok(handshake_over(sock, server_name, cfg, addr.to_string())?.stream)
}

fn handshake_over(
    sock: TcpStream,
    server_name: &str,
    cfg: Arc<ClientConfig>,
    peer: String,
) -> Result<Client, String> {
    let _ = sock.set_nodelay(true);
    let name = ServerName::try_from(server_name.to_string())
        .map_err(|_| format!("tls: {:?} is not a server name", server_name))?;
    let conn = ClientConnection::new(cfg, name).map_err(|e| format!("tls: {}", e))?;
    let mut stream = rustls::StreamOwned::new(conn, sock);
    let _ = stream.sock.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.sock.set_write_timeout(Some(Duration::from_secs(15)));
    while stream.conn.is_handshaking() {
        stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(|e| format!("tls handshake: {}", e))?;
    }
    Ok(Client { stream, peer })
}

pub fn accept(
    sock: TcpStream,
    cfg: Arc<ServerConfig>,
) -> Result<rustls::StreamOwned<ServerConnection, TcpStream>, String> {
    let _ = sock.set_nodelay(true);
    let conn = ServerConnection::new(cfg).map_err(|e| format!("tls: {}", e))?;
    let mut stream = rustls::StreamOwned::new(conn, sock);
    let _ = stream.sock.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.sock.set_write_timeout(Some(Duration::from_secs(15)));
    while stream.conn.is_handshaking() {
        stream
            .conn
            .complete_io(&mut stream.sock)
            .map_err(|e| format!("tls handshake: {}", e))?;
    }
    Ok(stream)
}
