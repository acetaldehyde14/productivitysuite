use std::sync::{Arc, OnceLock};

use ps_core::{Error, Result};
use rustls_platform_verifier::ConfigVerifierExt;
use tokio::net::TcpStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::{client::TlsStream, TlsConnector};

/// TLS settings shared by every connection. Certificates are checked by
/// the operating system, so a company CA installed on the laptop works.
fn config() -> Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<std::result::Result<Arc<ClientConfig>, String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            ClientConfig::with_platform_verifier()
                .map(Arc::new)
                .map_err(|e| e.to_string())
        })
        .clone()
        .map_err(|e| Error::Mail(format!("could not set up TLS: {e}")))
}

/// Wraps a TCP stream in TLS and checks the server's certificate for `host`.
pub(crate) async fn upgrade(tcp: TcpStream, host: &str) -> Result<TlsStream<TcpStream>> {
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| Error::Invalid(format!("{host} is not a valid server name")))?;
    TlsConnector::from(config()?)
        .connect(name, tcp)
        .await
        .map_err(|e| Error::Mail(format!("secure connection to {host} failed: {e}")))
}
