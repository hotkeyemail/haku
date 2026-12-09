//! SPF, DKIM, DMARC, ARC and reverse DNS checks.
//!
//! [`Authenticator::authentication_results`] checks a received message and
//! returns the `Authentication-Results` header (RFC 8601) to record with it.
//! Checks never fail: a DNS error or timeout is recorded as `temperror`.

pub mod dkim;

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

/// Maximum DNS responses retained by the shared resolver cache.
/// This internal tuning bound keeps memory use finite without a deployment setting.
pub const DNS_CACHE_SIZE: u64 = 8_192;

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
        options.cache_size = DNS_CACHE_SIZE;
        options.positive_min_ttl = None;
        options.negative_min_ttl = None;
        let inner = MessageAuthenticator::new(config, options)
            .map_err(|error| ResolverError(Box::new(error)))?;
        Ok(Self { inner })
    }

    /// Checks mail authentication and returns the `Authentication-Results` header line, ending in CRLF.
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
                    ";\r\n\tspf=temperror;\r\n\tdkim=temperror;\r\n\tdmarc=temperror;\r\n\tarc=temperror;\r\n\tiprev=temperror".to_owned()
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
        let iprev = self.inner.verify_iprev(envelope.client_ip).await;
        results.push_str(
            &AuthenticationResults::new("")
                .with_iprev_result(&iprev, envelope.client_ip)
                .to_string(),
        );
        let Some(message) = AuthenticatedMessage::parse(message) else {
            results.push_str(";\r\n\tdkim=permerror;\r\n\tdmarc=permerror;\r\n\tarc=permerror");
            return results;
        };
        let arc = self.inner.verify_arc(&message).await;
        results.push_str(
            &AuthenticationResults::new("")
                .with_arc_result(&arc, envelope.client_ip)
                .to_string(),
        );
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

/// Removes `Authentication-Results` fields that claim `authserv_id` (RFC 8601 section 5).
/// Every other header and the message body are kept byte for byte.
#[must_use]
pub fn strip_authentication_results(message: &[u8], authserv_id: &str) -> Vec<u8> {
    let target = sanitize(authserv_id);
    if target.is_empty() {
        return message.to_vec();
    }
    let mut output = Vec::with_capacity(message.len());
    let mut offset = 0;
    let mut header_start: Option<usize> = None;

    while let Some(line) = next_line(&message[offset..]) {
        if line == b"\r\n" || line == b"\n" {
            flush_header(message, header_start, offset, &target, &mut output);
            output.extend_from_slice(&message[offset..]);
            return output;
        }
        let continuation = line
            .first()
            .is_some_and(|&byte| byte == b' ' || byte == b'\t');
        if !continuation {
            flush_header(message, header_start, offset, &target, &mut output);
            header_start = Some(offset);
        } else if header_start.is_none() {
            // A leading folded line has no field name, so it cannot match.
            output.extend_from_slice(line);
        }
        offset += line.len();
    }
    flush_header(message, header_start, offset, &target, &mut output);
    output
}

fn flush_header(
    message: &[u8],
    header_start: Option<usize>,
    header_end: usize,
    target: &str,
    output: &mut Vec<u8>,
) {
    let Some(start) = header_start else {
        return;
    };
    let field = &message[start..header_end];
    if !has_matching_authserv_id(field, target) {
        output.extend_from_slice(field);
    }
}

fn next_line(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.is_empty() {
        return None;
    }
    let end = bytes
        .iter()
        .position(|&byte| byte == b'\n')
        .map_or(bytes.len(), |index| index + 1);
    bytes.get(..end)
}

fn has_matching_authserv_id(field: &[u8], target: &str) -> bool {
    let first_line_end = field
        .iter()
        .position(|&byte| byte == b'\r' || byte == b'\n')
        .unwrap_or(field.len());
    let Some(colon) = field[..first_line_end]
        .iter()
        .position(|&byte| byte == b':')
    else {
        return false;
    };
    if !field[..colon]
        .trim_ascii_end()
        .eq_ignore_ascii_case(b"authentication-results")
    {
        return false;
    }
    parse_authserv_id(&field[colon + 1..])
        .is_some_and(|authserv_id| authserv_id.eq_ignore_ascii_case(target.as_bytes()))
}

fn parse_authserv_id(value: &[u8]) -> Option<Vec<u8>> {
    let pos = skip_cfws(value, 0)?;
    let rest = value.get(pos..)?;
    if rest.first() == Some(&b'"') {
        return parse_quoted_authserv_id(rest);
    }
    let end = rest
        .iter()
        .position(|&byte| is_authserv_delimiter(byte))
        .unwrap_or(rest.len());
    (end > 0).then(|| rest[..end].to_vec())
}

fn parse_quoted_authserv_id(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut result = Vec::new();
    let mut pos = 1;
    while let Some(&byte) = bytes.get(pos) {
        match byte {
            b'"' => {
                pos += 1;
                let valid_end = bytes
                    .get(pos)
                    .is_none_or(|&next| is_authserv_delimiter(next));
                return (valid_end && !result.is_empty()).then_some(result);
            }
            b'\\' => {
                pos += 1;
                let escaped = *bytes.get(pos)?;
                result.push(escaped);
                pos += 1;
            }
            b'\r' | b'\n' => {
                pos += 1;
            }
            _ => {
                result.push(byte);
                pos += 1;
            }
        }
    }
    None
}

fn skip_cfws(bytes: &[u8], mut pos: usize) -> Option<usize> {
    while let Some(&byte) = bytes.get(pos) {
        if matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
            pos += 1;
        } else if byte == b'(' {
            pos = skip_comment(bytes, pos)?;
        } else {
            break;
        }
    }
    Some(pos)
}

fn skip_comment(bytes: &[u8], mut pos: usize) -> Option<usize> {
    let mut depth = 1_usize;
    pos += 1;
    while let Some(&byte) = bytes.get(pos) {
        match byte {
            b'\\' => pos += 2,
            b'(' => {
                depth += 1;
                pos += 1;
            }
            b')' => {
                depth -= 1;
                pos += 1;
                if depth == 0 {
                    return Some(pos);
                }
            }
            _ => pos += 1,
        }
    }
    None
}

fn is_authserv_delimiter(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b'(' | b';')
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
