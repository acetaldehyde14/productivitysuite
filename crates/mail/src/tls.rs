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
        .map_err(|e| Error::Mail(tls_failure(host, &e.to_string())))
}

/// Turns a TLS error into advice. Shared hosting often serves mail under
/// the customer's domain with a certificate made out to the hosting
/// company's own server name, so a name mismatch has a known fix.
fn tls_failure(host: &str, err: &str) -> String {
    let lower = err.to_ascii_lowercase();
    if lower.contains("notvalidforname") || lower.contains("not valid for name") {
        format!(
            "{host} sent a certificate made out to a different server name. \
             Ask your mail host for the server name its certificate covers and use that instead."
        )
    } else if lower.contains("unknownissuer")
        || lower.contains("selfsigned")
        || lower.contains("self-signed")
        || lower.contains("self signed")
    {
        format!(
            "{host} sent a certificate this computer does not trust, often a self made one. \
             Use the mail host's main server name instead, which usually has a valid certificate."
        )
    } else if lower.contains("expired") {
        format!("{host} sent an expired certificate. Tell your mail host.")
    } else {
        format!("secure connection to {host} failed: {err}")
    }
}

#[cfg(test)]
mod tests {
    use super::tls_failure;

    #[test]
    fn certificate_errors_get_advice() {
        let m = tls_failure("mail.maxi.sg", "invalid peer certificate: NotValidForName");
        assert!(m.contains("different server name"));
        let m = tls_failure("mail.maxi.sg", "invalid peer certificate: UnknownIssuer");
        assert!(m.contains("does not trust"));
        let m = tls_failure("h", "connection reset");
        assert!(m.contains("connection reset"));
    }
}
