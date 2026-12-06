//! SPF, DKIM and DMARC checks.
//!
//! [`Authenticator::authentication_results`] checks a received message and
//! returns the `Authentication-Results` header (RFC 8601) to record with it.
//! Checks never fail: a DNS error or timeout is recorded as `temperror`.

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use mail_auth::{
    AuthenticatedMessage, AuthenticationResults, MessageAuthenticator,
    dmarc::verify::DmarcParameters,
    hickory_resolver::{
        config::{ConnectionConfig, NameServerConfig, ResolverConfig, ResolverOpts},
        system_conf::read_system_conf,
    },
    spf::verify::SpfParameters,
};

/// How long one DNS query may take before it is recorded as a temporary error.
pub const DNS_TIMEOUT: Duration = Duration::from_secs(2);

/// The bound on all checks for one message, so a slow resolver never delays acceptance for long.
pub const CHECK_TIMEOUT: Duration = Duration::from_secs(5);

/// The SMTP details of the transaction that carried a message.
#[derive(Clone, Copy, Debug)]
pub struct Envelope<'a> {
    /// The address of the connecting client.
    pub client_ip: IpAddr,
    /// The domain from `HELO` or `EHLO`.
    pub helo: &'a str,
    /// The `MAIL FROM` address; empty for the null reverse-path.
    pub mail_from: &'a str,
}

/// The resolver configuration could not be read or used.
#[derive(Debug, thiserror::Error)]
#[error("cannot configure the DNS resolver")]
pub struct ResolverError(#[source] Box<dyn std::error::Error + Send + Sync>);

/// Checks messages against DNS with short timeouts.
#[derive(Clone)]
pub struct Authenticator {
    inner: MessageAuthenticator,
}

impl std::fmt::Debug for Authenticator {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Authenticator")
            .finish_non_exhaustive()
    }
}

impl Authenticator {
    /// Uses the system's resolvers.
    ///
    /// # Errors
    ///
    /// Returns an error if the system resolver configuration cannot be read.
    pub fn from_system() -> Result<Self, ResolverError> {
        let (config, options) =
            read_system_conf().map_err(|error| ResolverError(Box::new(error)))?;
        Self::build(config, options)
    }

    /// Uses these name servers over UDP only.
    ///
    /// # Errors
    ///
    /// Returns an error if the resolver cannot be built.
    pub fn with_name_servers(name_servers: &[SocketAddr]) -> Result<Self, ResolverError> {
        let servers = name_servers
            .iter()
            .map(|address| {
                let mut connection = ConnectionConfig::udp();
                connection.port = address.port();
                NameServerConfig::new(address.ip(), true, vec![connection])
            })
            .collect();
        Self::build(
            ResolverConfig::from_name_servers(servers),
            ResolverOpts::default(),
        )
    }

    fn build(config: ResolverConfig, mut options: ResolverOpts) -> Result<Self, ResolverError> {
        options.timeout = DNS_TIMEOUT;
        options.attempts = 1;
        let inner = MessageAuthenticator::new(config, options)
            .map_err(|error| ResolverError(Box::new(error)))?;
        Ok(Self { inner })
    }

    /// Checks SPF, DKIM and DMARC and returns the `Authentication-Results` header line, ending in CRLF.
    ///
    /// `authserv_id` names the host that received the message (RFC 8601 section 2.5).
    pub async fn authentication_results(
        &self,
        authserv_id: &str,
        envelope: Envelope<'_>,
        message: &[u8],
    ) -> String {
        let authserv_id = sanitize(authserv_id);
        let results =
            tokio::time::timeout(CHECK_TIMEOUT, self.check(&authserv_id, envelope, message))
                .await
                .unwrap_or_else(|_elapsed| {
                    ";\r\n\tspf=temperror;\r\n\tdkim=temperror;\r\n\tdmarc=temperror".to_owned()
                });
        format!("Authentication-Results: {authserv_id}{results}\r\n")
    }

    /// Returns the results as `;`-led entries.
    async fn check(&self, authserv_id: &str, envelope: Envelope<'_>, message: &[u8]) -> String {
        let helo = sanitize(envelope.helo);
        let spf_parameters = SpfParameters::helo_and_mail_from(
            envelope.client_ip,
            &helo,
            authserv_id,
            envelope.mail_from,
        );
        let spf = self.inner.verify_spf(spf_parameters).await;
        let mut results = AuthenticationResults::new("")
            .with_spf_result(&spf, &spf_parameters)
            .to_string();
        let Some(message) = AuthenticatedMessage::parse(message) else {
            results.push_str(";\r\n\tdkim=permerror;\r\n\tdmarc=permerror");
            return results;
        };
        let dkim = self.inner.verify_dkim(&message).await;
        if dkim.is_empty() {
            results.push_str(";\r\n\tdkim=none");
        } else {
            results.push_str(
                &AuthenticationResults::new("")
                    .with_dkim_results(&dkim, message.first_from_address())
                    .to_string(),
            );
        }
        // DMARC aligns with the domain SPF checked: MAIL FROM's, or HELO's for the null reverse-path.
        let spf_domain = envelope
            .mail_from
            .rsplit_once('@')
            .map_or(helo.as_str(), |(_, domain)| domain);
        let dmarc = self
            .inner
            .verify_dmarc(DmarcParameters::new(&message, &dkim, spf_domain, &spf))
            .await;
        results.push_str(
            &AuthenticationResults::new("")
                .with_dmarc_result(&dmarc)
                .to_string(),
        );
        results
    }
}

/// Keeps only characters that cannot break the header's syntax.
fn sanitize(value: &str) -> String {
    value
        .chars()
        .filter(|character| {
            character.is_ascii_alphanumeric()
                || matches!(character, '.' | '-' | '_' | '[' | ']' | ':')
        })
        .collect()
}

#[cfg(test)]
mod tests;
