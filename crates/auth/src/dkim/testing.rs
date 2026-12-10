//! DKIM verification against a key held in memory, for tests of signing.

use std::{borrow::Borrow, hash::Hash, time::Instant};

pub use mail_auth::DkimResult;
use mail_auth::{
    AuthenticatedMessage, DnsCache, MessageAuthenticator, NoCache, Parameters, ResolverCache,
    TxtRecord,
    dkim::DomainKey,
    dns::TxtRecordParser,
    hickory_resolver::config::{ResolverConfig, ResolverOpts},
};

use super::{record_name, record_value};

/// The outcome of checking a Message that carries one DKIM signature.
#[derive(Debug)]
pub struct Verification {
    /// What a verifier concludes about the signature.
    pub result: DkimResult,
    /// The names in the signature's `h=` tag, in order and in the case they were signed.
    pub signed_headers: Vec<String>,
}

/// Verifies the one signature on `message` against the key record a selector would publish.
///
/// No DNS query leaves the process: only the record at `<selector>._domainkey.<domain>` exists.
///
/// # Errors
///
/// Returns an error if the record or the Message cannot be parsed, or the Message does not carry
/// exactly one readable signature.
pub async fn verify(
    message: &[u8],
    selector: &str,
    domain: &str,
    public_key_spki_der: &[u8],
) -> Result<Verification, Box<dyn std::error::Error + Send + Sync>> {
    let published = Published {
        name: format!("{}.", record_name(selector, domain)),
        record: DomainKey::parse(record_value(public_key_spki_der).as_bytes())?.into(),
    };
    let verifier = MessageAuthenticator::new(
        ResolverConfig::from_name_servers(Vec::new()),
        ResolverOpts::default(),
    )?;
    let message = AuthenticatedMessage::parse(message).ok_or("the Message cannot be parsed")?;
    let results = verifier
        .verify_dkim(Parameters::new(&message).with_cache(&published))
        .await;
    let [output] = results.as_slice() else {
        return Err("the Message does not carry exactly one signature".into());
    };
    let signature = output.signature().ok_or("the signature cannot be read")?;
    Ok(Verification {
        result: output.result().clone(),
        signed_headers: signature.h.iter().map(ToString::to_string).collect(),
    })
}

/// A resolver cache that holds the one published key record.
struct Published {
    name: String,
    record: TxtRecord,
}

impl ResolverCache<Box<str>, TxtRecord> for Published {
    fn get<Q>(&self, name: &Q) -> Option<TxtRecord>
    where
        Box<str>: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let published: Box<str> = self.name.as_str().into();
        (Borrow::<Q>::borrow(&published) == name).then(|| self.record.clone())
    }

    fn remove<Q>(&self, _name: &Q) -> Option<TxtRecord>
    where
        Box<str>: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        None
    }

    fn insert(&self, _name: Box<str>, _record: TxtRecord, _valid_until: Instant) {}
}

impl DnsCache for Published {
    type Txt = Self;
    type Mx = NoCache;
    type Ipv4 = NoCache;
    type Ipv6 = NoCache;
    type Ptr = NoCache;

    fn txt(&self) -> Option<&Self::Txt> {
        Some(self)
    }

    fn mx(&self) -> Option<&Self::Mx> {
        None
    }

    fn ipv4(&self) -> Option<&Self::Ipv4> {
        None
    }

    fn ipv6(&self) -> Option<&Self::Ipv6> {
        None
    }

    fn ptr(&self) -> Option<&Self::Ptr> {
        None
    }
}
