//! DKIM selector names, keys and published records.
//!
//! Generation, sealing and record checks are pure or take their randomness and DNS from callers,
//! except [`generate_rsa_2048`], which draws from the operating system's random source, and
//! [`HickoryTxtResolver`], the production DNS lookup.

use std::{fmt, future::Future, net::SocketAddr};

use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    digest,
    encoding::{AsDer, Pkcs8V1Der, PublicKeyX509Der},
    rand,
    rsa::{KeyPair, KeySize},
    signature::KeyPair as _,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use haku_telemetry::redact::Redacted;
use mail_auth::hickory_resolver::{
    TokioResolver,
    config::{NameServerConfig, ResolverConfig, ResolverOpts},
    net::{NetError, runtime::TokioRuntimeProvider},
    proto::rr::{Name, RData},
    system_conf::read_system_conf,
};
use mail_parser::{HeaderName, MessageParser};

#[cfg(any(test, feature = "testing"))]
pub mod testing;

/// The longest DNS label, which bounds a selector name.
pub const SELECTOR_NAME_MAX_LENGTH: usize = 63;

/// The prefix of every generated selector name, so they can be recognised in DNS.
pub const GENERATED_SELECTOR_PREFIX: &str = "haku";

/// Octets of random data in a generated selector name, rendered as six hexadecimal digits.
pub const GENERATED_SELECTOR_RANDOM_LENGTH: usize = 3;

/// The length of the key-encryption key in octets: an AES-256 key.
pub const KEY_ENCRYPTION_KEY_LENGTH: usize = 32;

/// The DNS value of a DKIM key record's `v=` tag, RFC 6376 section 3.6.1.
const DKIM_VERSION: &str = "DKIM1";

/// The DKIM key type of the RSA keys Haku generates, RFC 6376 section 3.6.1 (`k=`).
const RSA_KEY_TYPE: &str = "rsa";

/// The single-value headers a signature protects against a second occurrence, RFC 6376
/// section 5.4.2.
const CRITICAL_SIGNED_HEADERS: [(&str, HeaderName<'static>); 4] = [
    ("From", HeaderName::From),
    ("Subject", HeaderName::Subject),
    ("Date", HeaderName::Date),
    ("Message-ID", HeaderName::MessageId),
];

/// The other headers a signature covers when the Message has them, RFC 6376 section 5.4.1.
const OPTIONAL_SIGNED_HEADERS: [(&str, HeaderName<'static>); 8] = [
    ("To", HeaderName::To),
    ("Cc", HeaderName::Cc),
    ("Reply-To", HeaderName::ReplyTo),
    ("In-Reply-To", HeaderName::InReplyTo),
    ("References", HeaderName::References),
    ("MIME-Version", HeaderName::MimeVersion),
    ("Content-Type", HeaderName::ContentType),
    (
        "Content-Transfer-Encoding",
        HeaderName::ContentTransferEncoding,
    ),
];

/// Domain separation for the key-encryption key identifier.
const KEK_ID_CONTEXT: &[u8] = b"haku dkim key-encryption key id\0";

/// Domain separation for the associated data that binds a sealed private key.
const PRIVATE_KEY_BINDING_CONTEXT: &[u8] = b"haku dkim private key\0";

/// The size of an RSA-2048 `SubjectPublicKeyInfo` in DER, which is what DNS carries in `p=`.
pub const RSA_2048_SPKI_LENGTH: usize = 294;

/// A DKIM selector name: a DNS label of letters, digits and interior hyphens, stored lowercase.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SelectorName(String);

/// A selector name breaks the DNS label rules.
#[derive(Debug, thiserror::Error)]
#[error(
    "a selector name is 1 to 63 letters, digits and hyphens, without a leading or trailing hyphen"
)]
pub struct InvalidSelectorName;

impl SelectorName {
    /// Accepts a name as a DNS label and stores it in lowercase, because DNS names are not case
    /// sensitive.
    ///
    /// # Errors
    ///
    /// Returns an error if the name is empty, longer than 63 octets, or has characters other than
    /// letters, digits and hyphens, or a leading or trailing hyphen.
    pub fn new(name: &str) -> Result<Self, InvalidSelectorName> {
        let valid = (1..=SELECTOR_NAME_MAX_LENGTH).contains(&name.len())
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            && !name.starts_with('-')
            && !name.ends_with('-');
        if valid {
            Ok(Self(name.to_ascii_lowercase()))
        } else {
            Err(InvalidSelectorName)
        }
    }

    /// Builds the generated name `haku-<yyyymmdd>-<six hex digits>`.
    ///
    /// The caller supplies the UTC date as eight digits and the random suffix, so the function
    /// has no hidden inputs.
    ///
    /// # Errors
    ///
    /// Returns an error if the date is not eight ASCII digits.
    pub fn generated(
        utc_date: &str,
        random: [u8; GENERATED_SELECTOR_RANDOM_LENGTH],
    ) -> Result<Self, InvalidSelectorName> {
        if utc_date.len() != 8 || !utc_date.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(InvalidSelectorName);
        }
        Self::new(&format!(
            "{GENERATED_SELECTOR_PREFIX}-{utc_date}-{}",
            hex(&random)
        ))
    }

    /// The name as it appears in DNS and in the registry.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SelectorName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The DNS name that holds a selector's key record, RFC 6376 section 3.6.2.1.
#[must_use]
pub fn record_name(selector: &str, domain: &str) -> String {
    format!("{selector}._domainkey.{domain}")
}

/// The value of a selector's key record for an RSA `SubjectPublicKeyInfo`.
///
/// The value is one string. A DNS server or provider splits it into character strings, and
/// verification rejoins them.
#[must_use]
pub fn record_value(public_key_spki_der: &[u8]) -> String {
    format!(
        "v={DKIM_VERSION}; k={RSA_KEY_TYPE}; p={}",
        STANDARD.encode(public_key_spki_der)
    )
}

/// A new RSA-2048 key pair, with the public key ready for DNS and the private key ready to seal.
#[derive(Debug)]
pub struct GeneratedKey {
    /// The public key as a DER `SubjectPublicKeyInfo`, the form `p=` carries.
    pub public_key_spki_der: Vec<u8>,
    /// The private key as a PKCS #8 DER structure. It must be sealed before it is stored.
    pub private_key_pkcs8_der: Redacted<Vec<u8>>,
}

/// Generates an RSA-2048 key pair from the operating system's random source.
///
/// # Errors
///
/// Returns an error if the random source or the cryptographic library fails.
pub fn generate_rsa_2048() -> Result<GeneratedKey, KeyError> {
    let pair = KeyPair::generate(KeySize::Rsa2048).map_err(|_unspecified| KeyError::Generate)?;
    let public: PublicKeyX509Der<'static> = pair
        .public_key()
        .as_der()
        .map_err(|_unspecified| KeyError::Generate)?;
    let private: Pkcs8V1Der<'static> = pair.as_der().map_err(|_unspecified| KeyError::Generate)?;
    Ok(GeneratedKey {
        public_key_spki_der: public.as_ref().to_vec(),
        private_key_pkcs8_der: Redacted::new(private.as_ref().to_vec()),
    })
}

/// The key that seals stored DKIM private keys, read from deployment configuration.
pub struct KeyEncryptionKey {
    bytes: [u8; KEY_ENCRYPTION_KEY_LENGTH],
    id: String,
}

impl fmt::Debug for KeyEncryptionKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("KeyEncryptionKey")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The key-encryption key setting is not 64 hexadecimal digits.
#[derive(Debug, thiserror::Error)]
#[error("the key-encryption key must be 64 hexadecimal digits")]
pub struct InvalidKeyEncryptionKey;

impl KeyEncryptionKey {
    /// Reads a key written as 64 hexadecimal digits, as `openssl rand -hex 32` prints it.
    ///
    /// # Errors
    ///
    /// Returns an error unless the text is exactly 64 hexadecimal digits.
    pub fn from_hex(text: &str) -> Result<Self, InvalidKeyEncryptionKey> {
        // Checked up front because integer parsing below would also accept a leading `+`.
        if text.len() != 2 * KEY_ENCRYPTION_KEY_LENGTH
            || !text.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(InvalidKeyEncryptionKey);
        }
        let mut bytes = [0; KEY_ENCRYPTION_KEY_LENGTH];
        for (index, byte) in bytes.iter_mut().enumerate() {
            let pair = &text[2 * index..2 * index + 2];
            *byte = u8::from_str_radix(pair, 16).map_err(|_not_hex| InvalidKeyEncryptionKey)?;
        }
        let digest = digest::digest(&digest::SHA256, &[KEK_ID_CONTEXT, &bytes].concat());
        let id = hex(&digest.as_ref()[..8]);
        Ok(Self { bytes, id })
    }

    /// A public identifier of this key, stored beside each sealed key so a mismatch is detected
    /// before decryption is attempted. It reveals nothing useful about the key itself.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// The identity a sealed private key is bound to. Opening a key with any other identity fails.
#[derive(Clone, Copy, Debug)]
pub struct KeyBinding<'a> {
    /// The instance that owns the selector.
    pub instance_id: &'a str,
    /// The domain the selector signs for.
    pub domain: &'a str,
    /// The selector name.
    pub selector: &'a str,
}

/// A private key encrypted with a key-encryption key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SealedPrivateKey {
    /// The random nonce used for this seal.
    pub nonce: [u8; NONCE_LEN],
    /// The ciphertext with its authentication tag.
    pub ciphertext: Vec<u8>,
}

/// Encrypts a private key for storage, bound to its instance, domain and selector.
///
/// # Errors
///
/// Returns an error if the random source or the cipher fails.
pub fn seal_private_key(
    key_encryption_key: &KeyEncryptionKey,
    binding: KeyBinding<'_>,
    private_key_pkcs8_der: &[u8],
) -> Result<SealedPrivateKey, KeyError> {
    let cipher = cipher(key_encryption_key)?;
    let mut nonce = [0; NONCE_LEN];
    rand::fill(&mut nonce).map_err(|_unspecified| KeyError::Seal)?;
    let mut ciphertext = private_key_pkcs8_der.to_vec();
    cipher
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(associated_data(binding)),
            &mut ciphertext,
        )
        .map_err(|_unspecified| KeyError::Seal)?;
    Ok(SealedPrivateKey { nonce, ciphertext })
}

/// Decrypts a stored private key. It fails unless the key-encryption key and the binding match
/// the ones used to seal it.
///
/// # Errors
///
/// Returns an error if the key does not authenticate under this key and binding.
pub fn open_private_key(
    key_encryption_key: &KeyEncryptionKey,
    binding: KeyBinding<'_>,
    sealed: &SealedPrivateKey,
) -> Result<Redacted<Vec<u8>>, KeyError> {
    let cipher = cipher(key_encryption_key)?;
    let mut in_out = sealed.ciphertext.clone();
    let length = cipher
        .open_in_place(
            Nonce::assume_unique_for_key(sealed.nonce),
            Aad::from(associated_data(binding)),
            &mut in_out,
        )
        .map_err(|_unspecified| KeyError::Open)?
        .len();
    // Decrypted in place, so the plaintext is not copied: only the tag is cut off.
    in_out.truncate(length);
    Ok(Redacted::new(in_out))
}

/// Signs a prepared RFC 5322 Message and returns the header to prepend to its bytes.
///
/// # Errors
///
/// Returns an error if the RSA private key could not be decoded or signing failed.
pub fn signature_header(
    domain: &str,
    selector: &SelectorName,
    private_key: &Redacted<Vec<u8>>,
    message: &[u8],
) -> Result<String, KeyError> {
    use mail_auth::{
        crypto::{RsaKey, Sha256},
        dkim::{Canonicalization, DkimSigner},
        headers::HeaderWriter,
    };
    use rustls_pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

    let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(private_key.expose().as_slice()));
    let key = RsaKey::<Sha256>::from_key_der(der).map_err(|_cause| KeyError::Sign)?;
    let signature = DkimSigner::from_key(key)
        .domain(domain)
        .selector(selector.as_str())
        .headers(signed_header_names(message)?)
        .header_canonicalization(Canonicalization::Relaxed)
        .body_canonicalization(Canonicalization::Relaxed)
        .sign(message)
        .map_err(|_cause| KeyError::Sign)?;
    Ok(signature.to_header())
}

/// The names to give the signer for the `h=` tag of a signature over `message`.
///
/// mail-auth signs every occurrence of a listed name, then appends each list entry that matched
/// no header, which signs that no such header exists (RFC 6376 section 5.4). A critical
/// single-value header is therefore listed twice when present, so no second one can be added,
/// and once when absent. Other headers are listed only when present, so a later hop can still
/// add one.
fn signed_header_names(message: &[u8]) -> Result<Vec<&'static str>, KeyError> {
    let parsed = MessageParser::new()
        .parse_headers(message)
        .ok_or(KeyError::Sign)?;
    let present = |name: &HeaderName<'static>| parsed.headers().all(name.clone()).next().is_some();
    let mut names = Vec::new();
    for (name, header) in CRITICAL_SIGNED_HEADERS {
        names.push(name);
        if present(&header) {
            names.push(name);
        }
    }
    names.extend(
        OPTIONAL_SIGNED_HEADERS
            .into_iter()
            .filter_map(|(name, header)| present(&header).then_some(name)),
    );
    Ok(names)
}

/// Renders bytes as lowercase hexadecimal digits.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|byte| {
            [
                DIGITS[usize::from(byte >> 4)],
                DIGITS[usize::from(byte & 0x0f)],
            ]
        })
        .map(char::from)
        .collect()
}

fn cipher(key_encryption_key: &KeyEncryptionKey) -> Result<LessSafeKey, KeyError> {
    let unbound = UnboundKey::new(&AES_256_GCM, &key_encryption_key.bytes)
        .map_err(|_unspecified| KeyError::Seal)?;
    Ok(LessSafeKey::new(unbound))
}

fn associated_data(binding: KeyBinding<'_>) -> Vec<u8> {
    [
        PRIVATE_KEY_BINDING_CONTEXT,
        binding.instance_id.as_bytes(),
        b"\0",
        binding.domain.as_bytes(),
        b"\0",
        binding.selector.as_bytes(),
    ]
    .concat()
}

/// A DKIM key could not be generated, sealed or opened.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    /// The key pair could not be generated.
    #[error("cannot generate a DKIM key")]
    Generate,
    /// The private key could not be sealed.
    #[error("cannot seal a DKIM private key")]
    Seal,
    /// The sealed private key does not authenticate under this key and binding.
    #[error("cannot open a DKIM private key")]
    Open,
    /// A private key could not produce a DKIM signature.
    #[error("cannot sign a prepared Message")]
    Sign,
}

/// Why a published key record does not authorise a staged key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecordRejection {
    /// No TXT record exists at the selector's name.
    Missing,
    /// More than one TXT record exists at the selector's name.
    Conflicting,
    /// The record does not parse as a DKIM key record, or has no usable `p=`.
    Malformed,
    /// The record names a key type other than RSA.
    KeyTypeMismatch,
    /// The record's `t=` tag puts the key in testing mode.
    TestingFlag,
    /// The record's key is not the staged key.
    KeyMismatch,
}

impl RecordRejection {
    /// The stable reason shown to the Administrator and in the control-plane output.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Conflicting => "conflicting",
            Self::Malformed => "malformed",
            Self::KeyTypeMismatch => "key_type_mismatch",
            Self::TestingFlag => "testing_flag",
            Self::KeyMismatch => "key_mismatch",
        }
    }
}

/// Checks the TXT records at a selector's name against the staged key.
///
/// Each record is a list of character strings. They are rejoined in order, as RFC 6376 section
/// 3.6.2.2 requires, before the tags are read.
///
/// # Errors
///
/// Returns the reason the records do not authorise the key. Exactly one record must match.
pub fn verify_record(
    records: &[Vec<Vec<u8>>],
    staged_public_key_spki_der: &[u8],
) -> Result<(), RecordRejection> {
    let record = match records {
        [] => return Err(RecordRejection::Missing),
        [record] => record,
        _ => return Err(RecordRejection::Conflicting),
    };
    let text =
        String::from_utf8(record.concat()).map_err(|_not_text| RecordRejection::Malformed)?;
    let tags = parse_tags(&text).ok_or(RecordRejection::Malformed)?;
    // RFC 6376 section 3.6.1: `v=` may be left out, but when present it is the first tag.
    if tags
        .iter()
        .enumerate()
        .any(|(position, (name, value))| *name == "v" && (position != 0 || *value != DKIM_VERSION))
    {
        return Err(RecordRejection::Malformed);
    }
    let key_type = tags
        .iter()
        .find_map(|(name, value)| (*name == "k").then_some(*value))
        .unwrap_or(RSA_KEY_TYPE);
    if key_type != RSA_KEY_TYPE {
        return Err(RecordRejection::KeyTypeMismatch);
    }
    let key = tags
        .iter()
        .find_map(|(name, value)| (*name == "p").then_some(*value))
        .ok_or(RecordRejection::Malformed)?;
    let key: String = key
        .chars()
        .filter(|character| !character.is_ascii_whitespace())
        .collect();
    if key.is_empty() {
        return Err(RecordRejection::Malformed);
    }
    let published = STANDARD
        .decode(key)
        .map_err(|_invalid_base64| RecordRejection::Malformed)?;
    let testing = tags
        .iter()
        .any(|(name, value)| *name == "t" && value.split(':').any(|flag| flag.trim() == "y"));
    if testing {
        return Err(RecordRejection::TestingFlag);
    }
    if published != staged_public_key_spki_der {
        return Err(RecordRejection::KeyMismatch);
    }
    Ok(())
}

/// Splits a DKIM tag list into `name` and `value` pairs. Returns `None` if the list is malformed,
/// including a repeated tag, which RFC 6376 section 3.2 forbids.
fn parse_tags(text: &str) -> Option<Vec<(&str, &str)>> {
    if !text.is_ascii() {
        return None;
    }
    let mut tags: Vec<(&str, &str)> = Vec::new();
    for segment in text.split(';') {
        if segment.trim().is_empty() {
            continue;
        }
        let (name, value) = segment.split_once('=')?;
        let name = name.trim();
        if name.is_empty() || tags.iter().any(|(existing, _)| *existing == name) {
            return None;
        }
        tags.push((name, value.trim()));
    }
    Some(tags)
}

/// A DNS lookup of the TXT records at a name. The result has no cache, because activation must
/// see the record as it is now.
pub trait TxtResolver: Send + Sync {
    /// Returns each TXT record at `name` as its character strings. A name with no TXT records
    /// returns an empty list. `name` is absolute, with or without its trailing dot, so an
    /// implementation never appends a search domain to it.
    ///
    /// # Errors
    ///
    /// Returns an error if the lookup fails for a reason other than the name having no records.
    fn txt_records(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<Vec<Vec<Vec<u8>>>, DnsLookupError>> + Send;
}

/// A TXT lookup failed in a way that does not tell whether the record exists.
#[derive(Debug, thiserror::Error)]
#[error("the DNS lookup failed")]
pub struct DnsLookupError(#[source] Box<dyn std::error::Error + Send + Sync>);

impl DnsLookupError {
    /// Records why a [`TxtResolver`] could not answer.
    pub fn new(cause: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self(cause.into())
    }
}

/// Looks up TXT records through hickory, with caching turned off.
pub struct HickoryTxtResolver {
    resolver: TokioResolver,
}

impl fmt::Debug for HickoryTxtResolver {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HickoryTxtResolver")
            .finish_non_exhaustive()
    }
}

/// The resolver could not be configured.
#[derive(Debug, thiserror::Error)]
#[error("cannot configure the DKIM DNS resolver")]
pub struct ResolverConfigError(#[source] NetError);

impl HickoryTxtResolver {
    /// Uses the system's name servers.
    ///
    /// # Errors
    ///
    /// Returns an error if the system configuration cannot be read or the resolver cannot be built.
    pub fn from_system() -> Result<Self, ResolverConfigError> {
        let (config, options) =
            read_system_conf().map_err(|cause| ResolverConfigError(cause.into()))?;
        Self::build(config, options)
    }

    /// Uses one name server, for deployments whose DNS is not the system's. It is asked over UDP,
    /// and over TCP for an answer too large for UDP.
    ///
    /// # Errors
    ///
    /// Returns an error if the resolver cannot be built.
    pub fn from_name_server(address: SocketAddr) -> Result<Self, ResolverConfigError> {
        let mut server = NameServerConfig::udp_and_tcp(address.ip());
        for connection in &mut server.connections {
            connection.port = address.port();
        }
        Self::build(
            ResolverConfig::from_name_servers(vec![server]),
            ResolverOpts::default(),
        )
    }

    fn build(
        config: ResolverConfig,
        mut options: ResolverOpts,
    ) -> Result<Self, ResolverConfigError> {
        options.cache_size = 0;
        let resolver = TokioResolver::builder_with_config(config, TokioRuntimeProvider::default())
            .with_options(options)
            .build()
            .map_err(ResolverConfigError)?;
        Ok(Self { resolver })
    }
}

impl TxtResolver for HickoryTxtResolver {
    async fn txt_records(&self, name: &str) -> Result<Vec<Vec<Vec<u8>>>, DnsLookupError> {
        let mut name = Name::from_str_relaxed(name).map_err(DnsLookupError::new)?;
        // A relative name would be tried under the system's search domains, where a wildcard or a
        // broken zone could answer for the record.
        name.set_fqdn(true);
        match self.resolver.txt_lookup(name).await {
            Ok(lookup) => Ok(lookup
                .answers()
                .iter()
                .filter_map(|record| {
                    let RData::TXT(text) = &record.data else {
                        return None;
                    };
                    Some(
                        text.txt_data
                            .iter()
                            .map(|character_string| character_string.to_vec())
                            .collect(),
                    )
                })
                .collect()),
            Err(error) if no_records(&error) => Ok(Vec::new()),
            Err(error) => Err(DnsLookupError::new(error)),
        }
    }
}

fn no_records(error: &NetError) -> bool {
    error.is_no_records_found() || error.is_nx_domain()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use aws_lc_rs::signature::{RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256, UnparsedPublicKey};
    use hickory_proto::{
        op::{Message, MessageType, ResponseCode},
        rr::{Record, rdata::TXT},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, UdpSocket},
    };

    use mail_auth::hickory_resolver::config::ConnectionConfig;

    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A name server that answers everything with `code` and records each name it is asked for.
    async fn recording_dns(
        code: ResponseCode,
        asked: Arc<Mutex<Vec<String>>>,
    ) -> Result<SocketAddr, Box<dyn std::error::Error>> {
        let socket = UdpSocket::bind("127.0.0.1:0").await?;
        let address = socket.local_addr()?;
        tokio::spawn(async move {
            let mut buffer = vec![0; 4096];
            while let Ok((length, peer)) = socket.recv_from(&mut buffer).await {
                let Ok(query) = Message::from_vec(&buffer[..length]) else {
                    continue;
                };
                let Some(question) = query.queries.first().cloned() else {
                    continue;
                };
                if let Ok(mut asked) = asked.lock() {
                    asked.push(question.name().to_ascii());
                }
                let mut reply = Message::new(
                    query.metadata.id,
                    MessageType::Response,
                    query.metadata.op_code,
                );
                reply.metadata.response_code = code;
                reply.add_query(question);
                let Ok(reply) = reply.to_vec() else {
                    continue;
                };
                if socket.send_to(&reply, peer).await.is_err() {
                    break;
                }
            }
        });
        Ok(address)
    }

    /// The reply to a one-question query: truncated and empty, or complete with one TXT record.
    fn txt_reply(query: &[u8], value: &str, truncated: bool) -> Option<Vec<u8>> {
        let query = Message::from_vec(query).ok()?;
        let question = query.queries.first()?.clone();
        let mut reply = Message::new(
            query.metadata.id,
            MessageType::Response,
            query.metadata.op_code,
        );
        reply.metadata.truncation = truncated;
        reply.add_query(question.clone());
        if !truncated {
            reply.add_answer(Record::from_rdata(
                question.name().clone(),
                60,
                hickory_proto::rr::RData::TXT(
                    TXT::try_new(std::iter::once(value.as_bytes().to_vec())).ok()?,
                ),
            ));
        }
        reply.to_vec().ok()
    }

    /// A name server whose answers do not fit in UDP, so they can only be read over TCP.
    async fn tcp_only_answers(
        value: &'static str,
    ) -> Result<SocketAddr, Box<dyn std::error::Error>> {
        let udp = UdpSocket::bind("127.0.0.1:0").await?;
        let address = udp.local_addr()?;
        let tcp = TcpListener::bind(address).await?;
        tokio::spawn(async move {
            let mut buffer = vec![0; 4096];
            while let Ok((length, peer)) = udp.recv_from(&mut buffer).await {
                let Some(reply) = txt_reply(&buffer[..length], value, true) else {
                    continue;
                };
                if udp.send_to(&reply, peer).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Ok((mut stream, _peer)) = tcp.accept().await {
                // Each message on a DNS TCP connection follows its length, RFC 1035 4.2.2.
                while let Ok(length) = stream.read_u16().await {
                    let mut query = vec![0; usize::from(length)];
                    if stream.read_exact(&mut query).await.is_err() {
                        break;
                    }
                    let Some(reply) = txt_reply(&query, value, false) else {
                        break;
                    };
                    let Ok(length) = u16::try_from(reply.len()) else {
                        break;
                    };
                    if stream.write_u16(length).await.is_err()
                        || stream.write_all(&reply).await.is_err()
                    {
                        break;
                    }
                }
            }
        });
        Ok(address)
    }

    #[tokio::test]
    async fn a_configured_name_server_is_asked_again_over_tcp_when_udp_truncates() -> TestResult {
        let server = tcp_only_answers("v=DKIM1; p=").await?;
        let records = HickoryTxtResolver::from_name_server(server)?
            .txt_records("haku-a._domainkey.example.test")
            .await?;
        assert_eq!(records, [[b"v=DKIM1; p=".to_vec()]]);
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_lookup_keeps_its_cause() -> TestResult {
        let server = recording_dns(ResponseCode::ServFail, Arc::default()).await?;
        let failed = HickoryTxtResolver::from_name_server(server)?
            .txt_records("haku-a._domainkey.example.test")
            .await;
        let Err(error) = failed else {
            return Err("a server failure must fail the lookup".into());
        };
        assert!(std::error::Error::source(&error).is_some());
        Ok(())
    }

    #[tokio::test]
    async fn a_lookup_asks_for_the_absolute_name_and_never_a_search_domain() -> TestResult {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let server = recording_dns(ResponseCode::NXDomain, Arc::clone(&asked)).await?;
        let mut connection = ConnectionConfig::udp();
        connection.port = server.port();
        let config = ResolverConfig::from_parts(
            None,
            vec![Name::from_ascii("corp.test.")?],
            vec![NameServerConfig::new(server.ip(), true, vec![connection])],
        );
        // Container platforms often raise ndots, which puts the search domains first.
        let mut options = ResolverOpts::default();
        options.ndots = 5;
        let resolver = HickoryTxtResolver::build(config, options)?;

        let records = resolver
            .txt_records(&record_name("haku-a", "example.test"))
            .await?;

        assert_eq!(records, Vec::<Vec<Vec<u8>>>::new());
        let asked = asked.lock().map_err(|_poisoned| "poisoned")?.clone();
        assert_eq!(asked, ["haku-a._domainkey.example.test."]);
        Ok(())
    }

    const KEY_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const OTHER_KEY_HEX: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";
    const INSTANCE: &str = "ddd38c02-be36-4a2e-a537-b104ddebeea0";

    fn split_into(record: &str, width: usize) -> Vec<Vec<u8>> {
        record
            .as_bytes()
            .chunks(width)
            .map(<[u8]>::to_vec)
            .collect()
    }

    fn published(record: &str) -> Vec<Vec<Vec<u8>>> {
        vec![split_into(record, 7)]
    }

    #[test]
    fn selector_names_follow_dns_label_rules_and_are_stored_lowercase() -> TestResult {
        assert_eq!(SelectorName::new("Haku-Test-1")?.as_str(), "haku-test-1");
        assert_eq!(SelectorName::new("a")?.as_str(), "a");
        assert_eq!(SelectorName::new(&"a".repeat(63))?.as_str(), "a".repeat(63));
        for invalid in ["", "-a", "a-", "a_b", "a.b", "a b", "é", &"a".repeat(64)] {
            assert!(
                SelectorName::new(invalid).is_err(),
                "{invalid:?} must be rejected"
            );
        }
        Ok(())
    }

    #[test]
    fn generated_selector_names_have_the_documented_shape() -> TestResult {
        let name = SelectorName::generated("20261210", [0xab, 0x01, 0xff])?;
        assert_eq!(name.as_str(), "haku-20261210-ab01ff");
        assert!(SelectorName::generated("2026121", [0; 3]).is_err());
        assert!(SelectorName::generated("2026-1210", [0; 3]).is_err());
        Ok(())
    }

    #[test]
    fn record_name_places_the_key_under_domainkey() {
        assert_eq!(
            record_name("haku-20261210-ab01ff", "example.test"),
            "haku-20261210-ab01ff._domainkey.example.test"
        );
    }

    #[test]
    fn a_published_record_verifies_after_its_character_strings_are_rejoined() {
        let key = b"staged public key bytes";
        let record = record_value(key);
        for width in [1, 7, 100, 255] {
            let records = vec![split_into(&record, width)];
            assert_eq!(verify_record(&records, key), Ok(()), "split width {width}");
        }
    }

    #[test]
    fn a_key_with_whitespace_inside_p_still_verifies() {
        let key = b"staged public key bytes";
        let encoded = STANDARD.encode(key);
        let (head, tail) = encoded.split_at(6);
        let record = format!("v=DKIM1; k=rsa; p={head} {tail};");
        assert_eq!(verify_record(&published(&record), key), Ok(()));
    }

    #[test]
    fn verification_gives_each_failure_its_reason() {
        let staged = b"staged public key bytes";
        let other = b"another key entirely";
        let good = record_value(staged);
        let cases: Vec<(Vec<Vec<Vec<u8>>>, RecordRejection)> = vec![
            (Vec::new(), RecordRejection::Missing),
            (
                vec![split_into(&good, 50), split_into(&good, 50)],
                RecordRejection::Conflicting,
            ),
            (
                published(&good.replace("DKIM1", "DKIM2")),
                RecordRejection::Malformed,
            ),
            (published("v=DKIM1; k=rsa"), RecordRejection::Malformed),
            (published("v=DKIM1; k=rsa; p="), RecordRejection::Malformed),
            (
                published("v=DKIM1; k=rsa; p=!!!"),
                RecordRejection::Malformed,
            ),
            (published("v=DKIM1; garbage"), RecordRejection::Malformed),
            (
                published(&format!("{good}; p={}", STANDARD.encode(staged))),
                RecordRejection::Malformed,
            ),
            (
                published(&format!("k=ed25519; p={}", STANDARD.encode(staged))),
                RecordRejection::KeyTypeMismatch,
            ),
            (
                published(&format!("{good}; t=y")),
                RecordRejection::TestingFlag,
            ),
            (
                published(&format!("{good}; t=s:y")),
                RecordRejection::TestingFlag,
            ),
            (
                published(&record_value(other)),
                RecordRejection::KeyMismatch,
            ),
        ];
        for (records, expected) in cases {
            assert_eq!(verify_record(&records, staged), Err(expected));
        }
    }

    #[test]
    fn a_version_tag_is_optional_but_must_come_first_when_present() {
        let key = b"staged public key bytes";
        let encoded = STANDARD.encode(key);
        assert_eq!(
            verify_record(&published(&format!("k=rsa; v=DKIM1; p={encoded}")), key),
            Err(RecordRejection::Malformed)
        );
        assert_eq!(
            verify_record(&published(&format!("k=rsa; p={encoded}")), key),
            Ok(())
        );
    }

    #[test]
    fn a_testing_flag_that_is_not_y_does_not_block_verification() {
        let key = b"staged public key bytes";
        let record = format!("{}; t=s", record_value(key));
        assert_eq!(verify_record(&published(&record), key), Ok(()));
    }

    #[test]
    fn a_key_encryption_key_must_be_64_hexadecimal_digits() {
        assert!(KeyEncryptionKey::from_hex(KEY_HEX).is_ok());
        assert!(KeyEncryptionKey::from_hex(&KEY_HEX[1..]).is_err());
        assert!(KeyEncryptionKey::from_hex(&format!("{KEY_HEX}00")).is_err());
        assert!(KeyEncryptionKey::from_hex(&KEY_HEX.replacen('0', "g", 1)).is_err());
        // Integer parsing accepts a sign, which is not a hexadecimal digit.
        assert!(KeyEncryptionKey::from_hex(&format!("+a{}", &KEY_HEX[2..])).is_err());
        assert!(KeyEncryptionKey::from_hex(&"+a".repeat(32)).is_err());
    }

    #[test]
    fn the_key_encryption_key_id_identifies_the_key_without_revealing_it() -> TestResult {
        let first = KeyEncryptionKey::from_hex(KEY_HEX)?;
        let second = KeyEncryptionKey::from_hex(OTHER_KEY_HEX)?;
        assert_eq!(first.id().len(), 16);
        assert_ne!(first.id(), second.id());
        assert_eq!(first.id(), KeyEncryptionKey::from_hex(KEY_HEX)?.id());
        assert!(!format!("{first:?}").contains(KEY_HEX));
        Ok(())
    }

    fn binding<'a>(domain: &'a str, selector: &'a str) -> KeyBinding<'a> {
        KeyBinding {
            instance_id: INSTANCE,
            domain,
            selector,
        }
    }

    #[test]
    fn a_sealed_private_key_opens_only_under_its_binding_and_key() -> TestResult {
        let kek = KeyEncryptionKey::from_hex(KEY_HEX)?;
        let other_kek = KeyEncryptionKey::from_hex(OTHER_KEY_HEX)?;
        let secret = b"pkcs8 bytes that stand in for a private key";
        let sealed = seal_private_key(&kek, binding("example.test", "haku-a"), secret)?;

        assert_ne!(sealed.ciphertext.as_slice(), secret.as_slice());
        let opened = open_private_key(&kek, binding("example.test", "haku-a"), &sealed)?;
        assert_eq!(format!("{opened:?}"), "[redacted]");
        assert_eq!(opened.expose(), secret);
        assert!(open_private_key(&kek, binding("example.test", "haku-b"), &sealed).is_err());
        assert!(open_private_key(&kek, binding("other.test", "haku-a"), &sealed).is_err());
        assert!(open_private_key(&other_kek, binding("example.test", "haku-a"), &sealed).is_err());
        let other_instance = KeyBinding {
            instance_id: "00000000-0000-4000-8000-000000000000",
            domain: "example.test",
            selector: "haku-a",
        };
        assert!(open_private_key(&kek, other_instance, &sealed).is_err());
        Ok(())
    }

    #[test]
    fn sealing_the_same_key_twice_uses_fresh_nonces() -> TestResult {
        let kek = KeyEncryptionKey::from_hex(KEY_HEX)?;
        let secret = b"same plaintext";
        let first = seal_private_key(&kek, binding("example.test", "haku-a"), secret)?;
        let second = seal_private_key(&kek, binding("example.test", "haku-a"), secret)?;
        assert_ne!(first.nonce, second.nonce);
        assert_ne!(first.ciphertext, second.ciphertext);
        Ok(())
    }

    #[test]
    fn a_generated_rsa_2048_key_publishes_its_own_public_key() -> TestResult {
        let generated = generate_rsa_2048()?;
        // The field redacts itself, wherever it is moved or printed from.
        assert_eq!(
            format!("{:?}", generated.private_key_pkcs8_der),
            "[redacted]"
        );
        let spki = &generated.public_key_spki_der;
        assert_eq!(spki.len(), RSA_2048_SPKI_LENGTH);
        assert_eq!(&spki[..4], &[0x30, 0x82, 0x01, 0x22]);

        // The RSAPublicKey is the BIT STRING's content, the last 270 octets of the SPKI.
        let pkcs1 = &spki[spki.len() - 270..];
        assert_eq!(&pkcs1[..4], &[0x30, 0x82, 0x01, 0x0a]);

        let pair = aws_lc_rs::rsa::KeyPair::from_pkcs8(generated.private_key_pkcs8_der.expose())?;
        let message = b"synthetic signed message";
        let mut signature = vec![0; pair.public_modulus_len()];
        pair.sign(
            &RSA_PKCS1_SHA256,
            &aws_lc_rs::rand::SystemRandom::new(),
            message,
            &mut signature,
        )?;
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, pkcs1).verify(message, &signature)?;
        Ok(())
    }

    /// A prepared Submission: a trace, an 8-bit body, and no optional header.
    const PREPARED: &[u8] =
        "Received: from client.example.test by mail.example.test with ESMTPSA; \
        Thu, 10 Dec 2026 10:00:00 +0000\r\n\
        From: mail@example.test\r\nSubject: synthetic\r\n\
        Date: Thu, 10 Dec 2026 10:00:00 +0000\r\nMessage-ID: <1@example.test>\r\n\r\n\
        Un caf\u{e9}, s'il vous pla\u{ee}t.\r\n"
            .as_bytes();

    /// Signs `message` with a fresh key and returns the signed bytes and the public key.
    fn signed(message: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Box<dyn std::error::Error>> {
        let key = generate_rsa_2048()?;
        let header = signature_header(
            "example.test",
            &SelectorName::new("mail")?,
            &key.private_key_pkcs8_der,
            message,
        )?;
        Ok((
            [header.as_bytes(), message].concat(),
            key.public_key_spki_der,
        ))
    }

    async fn verified(
        message: &[u8],
        public_key: &[u8],
    ) -> Result<testing::Verification, Box<dyn std::error::Error>> {
        Ok(testing::verify(message, "mail", "example.test", public_key)
            .await
            .map_err(|error| error.to_string())?)
    }

    /// The `h=` names, lowercased and sorted, so that counts can be compared.
    fn names(signed_headers: &[String]) -> Vec<String> {
        let mut names: Vec<String> = signed_headers
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_prepared_submission_verifies() -> TestResult {
        let (message, public_key) = signed(PREPARED)?;
        let verification = verified(&message, &public_key).await?;
        assert_eq!(verification.result, testing::DkimResult::Pass);
        Ok(())
    }

    #[tokio::test]
    async fn headers_a_later_hop_adds_where_none_was_keep_the_signature_valid() -> TestResult {
        let (message, public_key) = signed(PREPARED)?;
        let added: &[u8] = b"To: undisclosed-recipients:;\r\nReply-To: list@example.test\r\n";
        let verification = verified(&[added, &message].concat(), &public_key).await?;
        assert_eq!(verification.result, testing::DkimResult::Pass);
        Ok(())
    }

    #[tokio::test]
    async fn a_second_subject_breaks_the_signature() -> TestResult {
        let (message, public_key) = signed(PREPARED)?;
        let added: &[u8] = b"Subject: added in transit\r\n";
        let verification = verified(&[added, &message].concat(), &public_key).await?;
        assert!(matches!(verification.result, testing::DkimResult::Fail(_)));
        Ok(())
    }

    #[tokio::test]
    async fn only_critical_headers_are_signed_beyond_the_ones_present() -> TestResult {
        let (message, public_key) = signed(PREPARED)?;
        let verification = verified(&message, &public_key).await?;
        assert_eq!(
            names(&verification.signed_headers),
            [
                "date",
                "date",
                "from",
                "from",
                "message-id",
                "message-id",
                "subject",
                "subject",
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn each_present_header_is_listed_and_an_absent_critical_one_once() -> TestResult {
        let (message, public_key) = signed(
            b"From: mail@example.test\r\nto: a@external.test\r\nTO: b@external.test\r\n\
              Content-Type: text/plain\r\nBcc: blind@external.test\r\n\r\nbody\r\n",
        )?;
        let verification = verified(&message, &public_key).await?;
        assert_eq!(verification.result, testing::DkimResult::Pass);
        assert_eq!(
            names(&verification.signed_headers),
            [
                "content-type",
                "date",
                "from",
                "from",
                "message-id",
                "subject",
                "to",
                "to",
            ]
        );
        Ok(())
    }
}
