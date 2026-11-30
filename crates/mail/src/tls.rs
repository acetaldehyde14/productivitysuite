use std::sync::{Arc, OnceLock};

use ps_core::{Error, Result};
use rustls_platform_verifier::{ConfigVerifierExt, Verifier};
use tokio::net::TcpStream;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::crypto::{aws_lc_rs, CryptoProvider};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme,
};
use tokio_rustls::{client::TlsStream, TlsConnector};

type Cached = OnceLock<std::result::Result<Arc<ClientConfig>, String>>;

/// TLS settings shared by every connection. Certificates are checked by
/// the operating system, so a company CA installed on the laptop works.
/// With `any_name`, a certificate made out to another server name is
/// accepted when it is otherwise valid (see [`AnyNameVerifier`]).
fn config(any_name: bool) -> Result<Arc<ClientConfig>> {
    static STRICT: Cached = OnceLock::new();
    static ANY_NAME: Cached = OnceLock::new();
    let cell = if any_name { &ANY_NAME } else { &STRICT };
    cell.get_or_init(|| {
        if any_name {
            any_name_config()
        } else {
            ClientConfig::with_platform_verifier()
                .map(Arc::new)
                .map_err(|e| e.to_string())
        }
    })
    .clone()
    .map_err(|e| Error::Mail(format!("could not set up TLS: {e}")))
}

fn any_name_config() -> std::result::Result<Arc<ClientConfig>, String> {
    let provider = CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(aws_lc_rs::default_provider()));
    let inner = Verifier::new(provider.clone()).map_err(|e| e.to_string())?;
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyNameVerifier { inner }))
        .with_no_client_auth();
    Ok(Arc::new(config))
}

/// Wraps a TCP stream in TLS and checks the server's certificate for
/// `host`, or for any name when `any_name` is set.
pub(crate) async fn upgrade(
    tcp: TcpStream,
    host: &str,
    any_name: bool,
) -> Result<TlsStream<TcpStream>> {
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| Error::Invalid(format!("{host} is not a valid server name")))?;
    TlsConnector::from(config(any_name)?)
        .connect(name, tcp)
        .await
        .map_err(|e| Error::Mail(tls_failure(host, &e.to_string())))
}

/// Runs the operating system's full check. When the only problem is the
/// server name, it checks the certificate again against a name the
/// certificate itself covers. Windows reports one problem per check, so
/// this second pass is what catches an untrusted, expired or revoked
/// certificate hiding behind the name mismatch.
#[derive(Debug)]
struct AnyNameVerifier {
    inner: Verifier,
}

impl ServerCertVerifier for AnyNameVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, TlsError> {
        let first = self.inner.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        );
        if !matches!(&first, Err(e) if is_name_mismatch(e)) {
            return first;
        }
        let Some(own) = own_name(end_entity) else {
            return first;
        };
        let own_name = ServerName::try_from(own.clone())
            .map_err(|_| TlsError::InvalidCertificate(CertificateError::NotValidForName))?;
        let verified = self.inner.verify_server_cert(
            end_entity,
            intermediates,
            &own_name,
            ocsp_response,
            now,
        )?;
        tracing::warn!(
            server = %server_name.to_str(),
            certificate = %own,
            "accepted a certificate made out to a different server name"
        );
        Ok(verified)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, TlsError> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

fn is_name_mismatch(e: &TlsError) -> bool {
    matches!(
        e,
        TlsError::InvalidCertificate(
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }
        )
    )
}

/// A server name the certificate covers, taken from its subject
/// alternative names. A wildcard such as `*.host.net` becomes a name it
/// matches, so the second check can pass.
fn own_name(cert: &CertificateDer<'_>) -> Option<String> {
    let cert = webpki::EndEntityCert::try_from(cert).ok()?;
    let name = cert.valid_dns_names().next()?;
    Some(match name.strip_prefix("*.") {
        Some(rest) => format!("mail.{rest}"),
        None => name.to_string(),
    })
}

/// Turns a TLS error into advice. Shared hosting often serves mail under
/// the customer's domain with a certificate made out to the hosting
/// company's own server name, so a name mismatch has a known fix.
pub(crate) fn tls_failure(host: &str, err: &str) -> String {
    let lower = err.to_ascii_lowercase();
    if lower.contains("notvalidforname") || lower.contains("not valid for name") {
        format!(
            "{host} sent a certificate made out to a different server name. \
             Use the server name its certificate covers, or turn on \
             \"Accept a certificate for a different server name\" for this account."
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
    use super::{tls_failure, upgrade};
    use tokio::net::TcpStream;

    async fn handshake(host: &str, port: u16, any_name: bool) -> ps_core::Result<()> {
        let tcp = TcpStream::connect((host, port)).await.unwrap();
        upgrade(tcp, host, any_name).await.map(drop)
    }

    /// Needs the internet. Checks that accepting another server name still
    /// refuses untrusted and expired certificates.
    /// `cargo test -p ps-mail tls::tests::live_any_name -- --ignored --nocapture`
    /// Add `PS_LIVE_TLS_HOST=mail.example.com PS_LIVE_TLS_PORT=995` to also
    /// try a real mail server.
    #[tokio::test]
    #[ignore]
    async fn live_any_name() {
        assert!(handshake("wrong.host.badssl.com", 443, false)
            .await
            .is_err());
        assert!(handshake("wrong.host.badssl.com", 443, true).await.is_ok());
        assert!(handshake("untrusted-root.badssl.com", 443, true)
            .await
            .is_err());
        assert!(handshake("self-signed.badssl.com", 443, true)
            .await
            .is_err());
        assert!(handshake("expired.badssl.com", 443, true).await.is_err());
        if let Ok(host) = std::env::var("PS_LIVE_TLS_HOST") {
            let port = std::env::var("PS_LIVE_TLS_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(995);
            println!("strict:   {:?}", handshake(&host, port, false).await);
            println!("any name: {:?}", handshake(&host, port, true).await);
            assert!(handshake(&host, port, true).await.is_ok());
        }
    }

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
