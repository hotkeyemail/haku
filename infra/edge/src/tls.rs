//! TLS for every protocol Edge serves, with certificate files the operator provides.
//!
//! The files are read again on an interval, and a changed pair is used for
//! handshakes from then on. Connections already in TLS keep the keys they
//! negotiated, so a reload never drops them.

use std::{
    fmt,
    path::PathBuf,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use rustls::{
    ServerConfig,
    crypto::{CryptoProvider, aws_lc_rs},
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};
use tokio_rustls::TlsAcceptor;

/// How often Edge checks the certificate files for changes.
pub(crate) const RELOAD_INTERVAL: Duration = Duration::from_secs(60);

/// Where the operator keeps the certificate chain and its private key, both PEM.
#[derive(Clone, Debug)]
pub(crate) struct CertificateFiles {
    pub(crate) chain: PathBuf,
    pub(crate) key: PathBuf,
}

/// The certificate set in use, shared by every listener.
pub(crate) struct Certificates {
    files: CertificateFiles,
    provider: Arc<CryptoProvider>,
    current: RwLock<Loaded>,
}

struct Loaded {
    pem: (Vec<u8>, Vec<u8>),
    key: Arc<CertifiedKey>,
}

impl fmt::Debug for Certificates {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Certificates")
            .field("files", &self.files)
            .finish_non_exhaustive()
    }
}

impl Certificates {
    /// Loads the files, failing if they do not hold a matching chain and key.
    pub(crate) fn load(files: CertificateFiles) -> Result<Arc<Self>> {
        let provider = Arc::new(aws_lc_rs::default_provider());
        let pem = read(&files)?;
        let key = certified_key(&pem, &provider)?;
        Ok(Arc::new(Self {
            files,
            provider,
            current: RwLock::new(Loaded { pem, key }),
        }))
    }

    /// Reads the files again and uses them if they changed; returns whether they did.
    ///
    /// # Errors
    ///
    /// Returns an error, and keeps the certificate in use, if the files cannot be
    /// read or no longer hold a matching chain and key.
    pub(crate) fn reload(&self) -> Result<bool> {
        let pem = read(&self.files)?;
        if self
            .current
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .pem
            == pem
        {
            return Ok(false);
        }
        let key = certified_key(&pem, &self.provider)?;
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = Loaded { pem, key };
        Ok(true)
    }

    /// Reloads the files every `interval`, for the life of the process.
    pub(crate) async fn watch(self: Arc<Self>, interval: Duration) {
        let mut ticks = tokio::time::interval(interval);
        ticks.tick().await;
        loop {
            ticks.tick().await;
            self.reload_and_log();
        }
    }

    fn reload_and_log(&self) {
        match self.reload() {
            Ok(true) => {
                tracing::info!(event = "tls.reloaded", "reloaded the TLS certificate files");
            }
            Ok(false) => {}
            Err(error) => log_reload_failure(&error),
        }
    }

    /// Returns an acceptor whose handshakes use the certificate in use at the time.
    ///
    /// # Errors
    ///
    /// Returns an error if the crypto provider offers no safe protocol versions.
    pub(crate) fn acceptor(self: &Arc<Self>) -> Result<TlsAcceptor> {
        let config = ServerConfig::builder_with_provider(Arc::clone(&self.provider))
            .with_safe_default_protocol_versions()
            .context("cannot configure TLS")?
            .with_no_client_auth()
            .with_cert_resolver(Arc::clone(self) as Arc<dyn ResolvesServerCert>);
        Ok(TlsAcceptor::from(Arc::new(config)))
    }
}

impl ResolvesServerCert for Certificates {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(
            &self
                .current
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .key,
        ))
    }
}

fn log_reload_failure(error: &anyhow::Error) {
    tracing::error!(
        event = "tls.reload_failed",
        error = format!("{error:#}"),
        "cannot reload the TLS certificate files; keeping the loaded ones"
    );
}

fn read(files: &CertificateFiles) -> Result<(Vec<u8>, Vec<u8>)> {
    let chain = std::fs::read(&files.chain)
        .with_context(|| format!("cannot read {}", files.chain.display()))?;
    let key = std::fs::read(&files.key)
        .with_context(|| format!("cannot read {}", files.key.display()))?;
    Ok((chain, key))
}

fn certified_key(
    (chain, key): &(Vec<u8>, Vec<u8>),
    provider: &CryptoProvider,
) -> Result<Arc<CertifiedKey>> {
    let chain = CertificateDer::pem_slice_iter(chain)
        .collect::<Result<Vec<_>, _>>()
        .context("the certificate file must hold PEM certificates")?;
    ensure!(
        !chain.is_empty(),
        "the certificate file holds no certificate"
    );
    let key =
        PrivateKeyDer::from_pem_slice(key).context("the key file must hold a PEM private key")?;
    let key = CertifiedKey::from_der(chain, key, provider)
        .context("the private key must match the certificate")?;
    Ok(Arc::new(key))
}

#[cfg(test)]
pub(crate) mod testing {
    //! Self-signed certificates and a client that trusts them.

    use std::{path::Path, sync::Arc};

    use rustls::{
        ClientConfig, RootCertStore,
        crypto::aws_lc_rs,
        pki_types::{CertificateDer, ServerName},
    };
    use tokio::io::{AsyncRead, AsyncWrite};
    use tokio_rustls::{TlsConnector, client::TlsStream};

    use super::CertificateFiles;

    /// The hostname every test certificate names.
    pub(crate) const HOSTNAME: &str = "mx.example.test";

    /// A self-signed certificate for [`HOSTNAME`].
    pub(crate) struct TestCertificate {
        pub(crate) der: CertificateDer<'static>,
        pub(crate) chain_pem: String,
        pub(crate) key_pem: String,
    }

    impl TestCertificate {
        pub(crate) fn generate() -> anyhow::Result<Self> {
            let generated = rcgen::generate_simple_self_signed(vec![HOSTNAME.to_owned()])?;
            Ok(Self {
                der: generated.cert.der().clone(),
                chain_pem: generated.cert.pem(),
                key_pem: generated.key_pair.serialize_pem(),
            })
        }

        /// Writes the pair into `directory` as the operator would.
        pub(crate) fn write(&self, directory: &Path) -> anyhow::Result<CertificateFiles> {
            let files = CertificateFiles {
                chain: directory.join("chain.pem"),
                key: directory.join("key.pem"),
            };
            std::fs::write(&files.chain, &self.chain_pem)?;
            std::fs::write(&files.key, &self.key_pem)?;
            Ok(files)
        }
    }

    /// Opens TLS to [`HOSTNAME`] over `stream`, trusting only `trusted`.
    pub(crate) async fn connect<S>(
        stream: S,
        trusted: &CertificateDer<'static>,
    ) -> anyhow::Result<TlsStream<S>>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let mut roots = RootCertStore::empty();
        roots.add(trusted.clone())?;
        let config = ClientConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = TlsConnector::from(Arc::new(config));
        Ok(connector
            .connect(ServerName::try_from(HOSTNAME)?, stream)
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::{
        Certificates,
        testing::{TestCertificate, connect},
    };

    #[tokio::test]
    async fn handshake_presents_the_operator_certificate() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let certificate = TestCertificate::generate()?;
        let acceptor = Certificates::load(certificate.write(directory.path())?)?.acceptor()?;
        let (client, server) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(async move { acceptor.accept(server).await });
        let client = connect(client, &certificate.der).await?;
        server.await??;
        assert_eq!(
            client.get_ref().1.peer_certificates(),
            Some(&[certificate.der][..])
        );
        Ok(())
    }

    #[tokio::test]
    async fn reload_serves_new_files_without_dropping_open_connections() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let old = TestCertificate::generate()?;
        let certificates = Certificates::load(old.write(directory.path())?)?;
        let acceptor = certificates.acceptor()?;

        let (client, server) = tokio::io::duplex(64 * 1024);
        let accepting = acceptor.clone();
        let echo = tokio::spawn(async move {
            let mut server = accepting.accept(server).await?;
            let mut byte = [0; 1];
            server.read_exact(&mut byte).await?;
            server.write_all(&byte).await?;
            server.flush().await?;
            anyhow::Ok(())
        });
        let mut open = connect(client, &old.der).await?;

        assert!(!certificates.reload()?);
        let new = TestCertificate::generate()?;
        new.write(directory.path())?;
        assert!(certificates.reload()?);

        let (client, server) = tokio::io::duplex(64 * 1024);
        let accepting = acceptor.clone();
        let next = tokio::spawn(async move { accepting.accept(server).await });
        let fresh = connect(client, &new.der).await?;
        next.await??;
        assert_eq!(fresh.get_ref().1.peer_certificates(), Some(&[new.der][..]));

        open.write_all(b"x").await?;
        open.flush().await?;
        let mut byte = [0; 1];
        open.read_exact(&mut byte).await?;
        assert_eq!(&byte, b"x");
        echo.await??;
        Ok(())
    }

    #[tokio::test]
    async fn broken_files_keep_the_loaded_certificate() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let certificate = TestCertificate::generate()?;
        let files = certificate.write(directory.path())?;
        let certificates = Certificates::load(files.clone())?;
        let acceptor = certificates.acceptor()?;

        let other = TestCertificate::generate()?;
        std::fs::write(&files.key, &other.key_pem)?;
        assert!(certificates.reload().is_err());
        std::fs::write(&files.key, "not a key")?;
        assert!(certificates.reload().is_err());

        let (client, server) = tokio::io::duplex(64 * 1024);
        let server = tokio::spawn(async move { acceptor.accept(server).await });
        let _client = connect(client, &certificate.der).await?;
        server.await??;
        Ok(())
    }

    #[test]
    fn mismatched_key_is_refused_at_startup() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let files = TestCertificate::generate()?.write(directory.path())?;
        std::fs::write(&files.key, TestCertificate::generate()?.key_pem)?;
        assert!(Certificates::load(files).is_err());
        Ok(())
    }
}
