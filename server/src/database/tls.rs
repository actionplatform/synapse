use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_postgres::tls::{ChannelBinding, MakeTlsConnect, TlsConnect, TlsStream};
use tokio_rustls::rustls::crypto::{ring, CryptoProvider};
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, InvalidDnsNameError, ServerName};
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::{client, TlsConnector};

/// Encrypts the connection to the database and checks the certificate and the name of its server.
#[derive(Clone)]
pub struct Tls(TlsConnector);

#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(ring::default_provider())
}

fn trusted(authority: Option<&Path>) -> Result<RootCertStore, String> {
    let Some(path) = authority else {
        return Ok(RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        });
    };

    let failed = |reason: String| format!("the certificates in {}: {reason}", path.display());
    let mut roots = RootCertStore::empty();

    for certificate in CertificateDer::pem_file_iter(path).map_err(|error| failed(error.to_string()))? {
        let certificate = certificate.map_err(|error| failed(error.to_string()))?;

        roots.add(certificate).map_err(|error| failed(error.to_string()))?;
    }

    if roots.is_empty() {
        return Err(failed("the file has none".into()));
    }

    Ok(roots)
}

impl Tls {
    /// Trusts the certificates in the file `authority` or, without it, the public authorities.
    pub fn new(authority: Option<&Path>) -> Result<Self, String> {
        let config = ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(|error| error.to_string())?
            .with_root_certificates(trusted(authority)?)
            .with_no_client_auth();

        Ok(Self(TlsConnector::from(Arc::new(config))))
    }
}

pub struct Handshake {
    connector: TlsConnector,
    name: ServerName<'static>,
}

pub struct Encrypted<S>(Box<client::TlsStream<S>>);

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> MakeTlsConnect<S> for Tls {
    type Stream = Encrypted<S>;
    type TlsConnect = Handshake;
    type Error = InvalidDnsNameError;

    fn make_tls_connect(&mut self, host: &str) -> Result<Handshake, InvalidDnsNameError> {
        Ok(Handshake {
            connector: self.0.clone(),
            name: ServerName::try_from(host.to_string())?,
        })
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> TlsConnect<S> for Handshake {
    type Stream = Encrypted<S>;
    type Error = io::Error;
    type Future = Pin<Box<dyn Future<Output = io::Result<Encrypted<S>>> + Send>>;

    fn connect(self, stream: S) -> Self::Future {
        Box::pin(async move {
            let stream = self.connector.connect(self.name, stream).await?;

            Ok(Encrypted(Box::new(stream)))
        })
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncRead for Encrypted<S> {
    fn poll_read(mut self: Pin<&mut Self>, context: &mut Context, buffer: &mut ReadBuf) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(context, buffer)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> AsyncWrite for Encrypted<S> {
    fn poll_write(mut self: Pin<&mut Self>, context: &mut Context, bytes: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(context, bytes)
    }

    fn poll_flush(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(context)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, context: &mut Context) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(context)
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> TlsStream for Encrypted<S> {
    fn channel_binding(&self) -> ChannelBinding {
        ChannelBinding::none()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rcgen::{generate_simple_self_signed, CertifiedKey};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio_postgres::Config;
    use tokio_rustls::rustls::pki_types::PrivateKeyDer;
    use tokio_rustls::rustls::ServerConfig;
    use tokio_rustls::TlsAcceptor;

    use super::*;

    fn certificate(name: &str) -> (PathBuf, TlsAcceptor) {
        let CertifiedKey { cert, key_pair } = generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let path = std::env::temp_dir().join(format!("synapse-tls-{}-{name}.pem", std::process::id()));
        let key = PrivateKeyDer::try_from(key_pair.serialize_der()).unwrap();

        std::fs::write(&path, cert.pem()).unwrap();

        let config = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key)
            .unwrap();

        (path, TlsAcceptor::from(Arc::new(config)))
    }

    /// Connects to a server that accepts TLS and returns what it read after the handshake, or nothing without one.
    async fn received(tls: Tls, acceptor: TlsAcceptor, host: &str) -> Option<Vec<u8>> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let config: Config = format!("host={host} hostaddr=127.0.0.1 port={port} user=ana sslmode=require").parse().unwrap();

        let serving = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 8];

            stream.read_exact(&mut request).await.unwrap();
            stream.write_all(b"S").await.unwrap();

            let mut stream = acceptor.accept(stream).await.ok()?;
            let mut startup = vec![0; 256];
            let size = stream.read(&mut startup).await.ok()?;

            startup.truncate(size);

            Some(startup)
        };

        let (received, connected) = tokio::join!(serving, config.connect(tls));

        assert!(connected.is_err());

        received
    }

    #[tokio::test]
    async fn the_startup_goes_over_tls_to_a_server_that_is_trusted() {
        let (path, acceptor) = certificate("trusted");
        let startup = received(Tls::new(Some(&path)).unwrap(), acceptor, "localhost").await.unwrap();

        assert!(startup.windows(3).any(|part| part == b"ana"));

        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_server_that_is_not_trusted_gets_nothing() {
        let (path, acceptor) = certificate("unknown");

        assert_eq!(received(Tls::new(None).unwrap(), acceptor, "localhost").await, None);

        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn a_server_with_another_name_gets_nothing() {
        let (path, acceptor) = certificate("name");

        assert_eq!(received(Tls::new(Some(&path)).unwrap(), acceptor, "database.example").await, None);

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_file_without_certificates_is_refused() {
        let path = std::env::temp_dir().join(format!("synapse-tls-{}-empty.pem", std::process::id()));

        std::fs::write(&path, "nothing").unwrap();

        assert!(Tls::new(Some(&path)).is_err());

        std::fs::remove_file(&path).unwrap();

        assert!(Tls::new(Some(&path)).is_err());
    }
}
