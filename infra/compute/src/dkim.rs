//! DKIM selector management for the control plane.
//!
//! Each operation checks the key-encryption key, then changes one domain's selectors in one
//! instance database transaction. Activation and mark-removed look at the published record first,
//! through the injected [`TxtResolver`], so tests can answer for DNS.

pub(crate) mod signing;

use std::{
    fmt,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::Compute;
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use haku_auth::dkim::{
    DnsLookupError, GeneratedKey, KeyBinding, KeyEncryptionKey, KeyError, RecordRejection,
    SelectorName, TxtResolver, generate_rsa_2048, record_name, record_value, seal_private_key,
    verify_record,
};
use haku_contract::{
    DkimDisposition, DkimDomainMode, DkimDomainResponse, DkimErrorResponse, DkimRequest,
    DkimSelectorResponse, DkimSelectorState, KeyEncryptionKeyReadiness,
};
use haku_storage::{
    DkimConflict, DkimError, DkimMode, DomainDkim, InstanceDatabases, InstanceId, NewSelector,
    RetentionSeconds, SelectorRecord, SelectorState,
};

/// A service for tests that do not configure a key-encryption key.
#[cfg(test)]
pub(crate) fn unconfigured() -> DkimService<haku_auth::dkim::HickoryTxtResolver> {
    configured_for_test(None)
}

/// A service for tests that do not look up DKIM records.
#[cfg(test)]
pub(crate) fn configured_for_test(
    kek: Option<KeyEncryptionKey>,
) -> DkimService<haku_auth::dkim::HickoryTxtResolver> {
    DkimService::new(
        kek,
        haku_auth::dkim::HickoryTxtResolver::from_name_server(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            53,
        )))
        .expect("a resolver for a local name server can be built without DNS"),
        0,
    )
}

/// Largest DKIM request body: an instance id, a domain and a selector name, with JSON escapes.
pub(crate) const DKIM_BODY_LIMIT: usize = 4 * 1024;

const SECONDS_PER_DAY: i64 = 86_400;

/// The DNS lookups, key material and settings that DKIM operations need.
pub(crate) struct DkimService<R> {
    key_encryption_key: Option<KeyEncryptionKey>,
    resolver: R,
    /// How long a demoted selector's record stays published: the longest retry window a Worker
    /// holds a Message for, plus a transit margin for servers that deliver it late.
    retention: RetentionSeconds,
}

/// The moment an operation happens: the Unix time, and the random bytes a generated name needs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moment {
    pub(crate) now: i64,
    pub(crate) random: [u8; haku_auth::dkim::GENERATED_SELECTOR_RANDOM_LENGTH],
}

/// A DKIM operation was refused or could not complete.
#[derive(Debug)]
pub(crate) enum DkimFailure {
    /// No key-encryption key is configured, so no key can be sealed or opened.
    KeyEncryptionKeyMissing,
    /// The instance's state refuses the change.
    Conflict(DkimConflict),
    /// The selector name breaks the DNS label rules.
    InvalidSelectorName,
    /// A key could not be generated, sealed or opened.
    Key(KeyError),
    /// The task that generated a key did not finish.
    KeyTask(tokio::task::JoinError),
    /// The selector's record is still published, so it cannot be marked removed.
    DnsRecordPresent,
    /// The published record does not authorise the staged key.
    DnsRecordRejected(RecordRejection),
    /// The DNS lookup failed, so the record's state is unknown.
    DnsUnavailable(DnsLookupError),
    /// The instance database failed.
    Database(sqlx::Error),
}

impl fmt::Display for DkimFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (_status, reason) = self.refusal();
        write!(formatter, "the DKIM operation failed ({reason})")
    }
}

impl std::error::Error for DkimFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Key(cause) => Some(cause),
            Self::KeyTask(cause) => Some(cause),
            Self::Database(cause) => Some(cause),
            Self::DnsUnavailable(cause) => Some(cause),
            Self::KeyEncryptionKeyMissing
            | Self::Conflict(_)
            | Self::InvalidSelectorName
            | Self::DnsRecordPresent
            | Self::DnsRecordRejected(_) => None,
        }
    }
}

impl From<KeyError> for DkimFailure {
    fn from(cause: KeyError) -> Self {
        Self::Key(cause)
    }
}

impl From<DkimError> for DkimFailure {
    fn from(error: DkimError) -> Self {
        match error {
            DkimError::Conflict(conflict) => Self::Conflict(conflict),
            DkimError::Database(cause) => Self::Database(cause),
        }
    }
}

impl<R: TxtResolver> DkimService<R> {
    /// Uses the key-encryption key, if one is configured, the resolver for record checks and
    /// the retention of demoted selectors' records.
    pub(crate) fn new(
        key_encryption_key: Option<KeyEncryptionKey>,
        resolver: R,
        retention: RetentionSeconds,
    ) -> Self {
        Self {
            key_encryption_key,
            resolver,
            retention,
        }
    }

    /// Runs one request and returns the domain's state afterwards.
    ///
    /// The caller has already checked that the domain is routed to the request's instance.
    pub(crate) async fn perform(
        &self,
        databases: &InstanceDatabases,
        request: DkimRequest,
        moment: Moment,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let instance = InstanceId::from(request.instance_id());
        match request {
            DkimRequest::Status { domain, .. } => {
                self.status(databases, instance, &domain, moment.now).await
            }
            DkimRequest::Stage {
                domain, selector, ..
            } => {
                self.stage(databases, instance, &domain, selector.as_deref(), moment)
                    .await
            }
            DkimRequest::Activate {
                domain, selector, ..
            } => {
                self.activate(databases, instance, &domain, &selector, moment)
                    .await
            }
            DkimRequest::Discard {
                domain, selector, ..
            } => {
                self.discard(databases, instance, &domain, &selector, moment)
                    .await
            }
            DkimRequest::Revoke {
                domain, selector, ..
            } => {
                self.revoke(databases, instance, &domain, &selector, moment)
                    .await
            }
            DkimRequest::MarkRemoved {
                domain,
                selector,
                force,
                ..
            } => {
                self.mark_removed(databases, instance, &domain, &selector, force, moment)
                    .await
            }
            DkimRequest::SetMode { domain, mode, .. } => {
                self.set_mode(databases, instance, &domain, mode, moment)
                    .await
            }
        }
    }

    async fn discard(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        domain: &str,
        selector: &str,
        moment: Moment,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let kek = self.require_key_encryption_key()?;
        let name = parse_name(selector)?;
        databases
            .dkim_discard(instance_id, domain, name.as_str(), kek.id(), moment.now)
            .await?;
        self.status(databases, instance_id, domain, moment.now)
            .await
    }

    async fn revoke(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        domain: &str,
        selector: &str,
        moment: Moment,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let kek = self.require_key_encryption_key()?;
        let name = parse_name(selector)?;
        databases
            .dkim_revoke(instance_id, domain, name.as_str(), kek.id(), moment.now)
            .await?;
        self.status(databases, instance_id, domain, moment.now)
            .await
    }

    async fn status(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        domain: &str,
        now: i64,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let stored = databases.dkim_domain(instance_id, domain).await?;
        let readiness = self.readiness(databases, instance_id).await?;
        Ok(domain_response(domain, &stored, readiness, now))
    }

    async fn stage(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        domain: &str,
        requested: Option<&str>,
        moment: Moment,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let kek = self.require_key_encryption_key()?;
        let name = match requested {
            Some(requested) => parse_name(requested)?,
            None => SelectorName::generated(&utc_date_stamp(moment.now), moment.random)
                .map_err(|_invalid| DkimFailure::InvalidSelectorName)?,
        };
        let generated = generate_key().await?;
        let sealed = seal_private_key(
            kek,
            KeyBinding {
                instance_id: &instance_id.to_string(),
                domain,
                selector: name.as_str(),
            },
            generated.private_key_pkcs8_der.expose(),
        )?;
        let selector = NewSelector {
            name: name.as_str().to_owned(),
            public_key_spki_der: generated.public_key_spki_der,
            private_key_nonce: sealed.nonce.to_vec(),
            private_key_ciphertext: sealed.ciphertext,
            kek_id: kek.id().to_owned(),
        };
        databases
            .dkim_stage(instance_id, domain, &selector, moment.now)
            .await?;
        self.status(databases, instance_id, domain, moment.now)
            .await
    }

    async fn activate(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        domain: &str,
        selector: &str,
        moment: Moment,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let kek = self.require_key_encryption_key()?;
        let name = parse_name(selector)?;
        let stored = databases.dkim_domain(instance_id, domain).await?;
        let record = find_selector(&stored, &name)?;
        if record.state != SelectorState::Pending {
            return Err(DkimFailure::Conflict(DkimConflict::SelectorNotPending));
        }
        // The lookup is made after the staged key is read, so the check uses the key that will
        // be promoted.
        let published = self
            .resolver
            .txt_records(&record_name(name.as_str(), domain))
            .await
            .map_err(DkimFailure::DnsUnavailable)?;
        verify_record(&published, &record.public_key_spki_der)
            .map_err(DkimFailure::DnsRecordRejected)?;
        databases
            .dkim_activate(
                instance_id,
                domain,
                name.as_str(),
                kek.id(),
                moment.now,
                self.retention,
            )
            .await?;
        self.status(databases, instance_id, domain, moment.now)
            .await
    }

    async fn mark_removed(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        domain: &str,
        selector: &str,
        force: bool,
        moment: Moment,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let kek = self.require_key_encryption_key()?;
        let name = parse_name(selector)?;
        let stored = databases.dkim_domain(instance_id, domain).await?;
        let record = find_selector(&stored, &name)?;
        if !matches!(
            record.state,
            SelectorState::Retiring | SelectorState::Revoked
        ) {
            return Err(DkimFailure::Conflict(DkimConflict::SelectorNotRemovable));
        }
        if !force {
            let published = self
                .resolver
                .txt_records(&record_name(name.as_str(), domain))
                .await
                .map_err(DkimFailure::DnsUnavailable)?;
            if !published.is_empty() {
                return Err(DkimFailure::DnsRecordPresent);
            }
        }
        databases
            .dkim_mark_removed(instance_id, domain, name.as_str(), kek.id(), moment.now)
            .await?;
        self.status(databases, instance_id, domain, moment.now)
            .await
    }

    async fn set_mode(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
        domain: &str,
        mode: DkimDomainMode,
        moment: Moment,
    ) -> Result<DkimDomainResponse, DkimFailure> {
        let kek = self.require_key_encryption_key()?;
        databases
            .dkim_set_mode(
                instance_id,
                domain,
                storage_mode(mode),
                kek.id(),
                moment.now,
                self.retention,
            )
            .await?;
        self.status(databases, instance_id, domain, moment.now)
            .await
    }

    fn require_key_encryption_key(&self) -> Result<&KeyEncryptionKey, DkimFailure> {
        self.key_encryption_key
            .as_ref()
            .ok_or(DkimFailure::KeyEncryptionKeyMissing)
    }

    /// Whether a change in this instance would be accepted, for any of its domains.
    async fn readiness(
        &self,
        databases: &InstanceDatabases,
        instance_id: InstanceId,
    ) -> Result<KeyEncryptionKeyReadiness, DkimFailure> {
        let Some(kek) = &self.key_encryption_key else {
            return Ok(KeyEncryptionKeyReadiness::Missing);
        };
        let mismatched = databases
            .dkim_sealed_with_another_key(instance_id, kek.id())
            .await?;
        Ok(if mismatched {
            KeyEncryptionKeyReadiness::Mismatch
        } else {
            KeyEncryptionKeyReadiness::Ready
        })
    }
}

/// Generates a key pair on the blocking pool: RSA key generation is far too slow for a thread that
/// serves requests.
async fn generate_key() -> Result<GeneratedKey, DkimFailure> {
    Ok(tokio::task::spawn_blocking(generate_rsa_2048)
        .await
        .map_err(DkimFailure::KeyTask)??)
}

fn parse_name(text: &str) -> Result<SelectorName, DkimFailure> {
    SelectorName::new(text).map_err(|_invalid| DkimFailure::InvalidSelectorName)
}

fn find_selector<'a>(
    stored: &'a DomainDkim,
    name: &SelectorName,
) -> Result<&'a SelectorRecord, DkimFailure> {
    stored
        .selectors
        .iter()
        .find(|selector| selector.name == name.as_str())
        .ok_or(DkimFailure::Conflict(DkimConflict::SelectorNotFound))
}

fn storage_mode(mode: DkimDomainMode) -> DkimMode {
    match mode {
        DkimDomainMode::ProviderManaged => DkimMode::ProviderManaged,
        DkimDomainMode::HakuManaged => DkimMode::HakuManaged,
    }
}

fn domain_response(
    domain: &str,
    stored: &DomainDkim,
    readiness: KeyEncryptionKeyReadiness,
    now: i64,
) -> DkimDomainResponse {
    DkimDomainResponse {
        domain: domain.to_owned(),
        mode: match stored.mode {
            DkimMode::ProviderManaged => DkimDomainMode::ProviderManaged,
            DkimMode::HakuManaged => DkimDomainMode::HakuManaged,
        },
        key_encryption_key: readiness,
        selectors: stored
            .selectors
            .iter()
            .map(|selector| selector_response(domain, selector, now))
            .collect(),
    }
}

fn selector_response(domain: &str, selector: &SelectorRecord, now: i64) -> DkimSelectorResponse {
    DkimSelectorResponse {
        name: selector.name.clone(),
        state: match selector.state {
            SelectorState::Pending => DkimSelectorState::Pending,
            SelectorState::Active => DkimSelectorState::Active,
            SelectorState::Retiring => DkimSelectorState::Retiring,
            SelectorState::Revoked => DkimSelectorState::Revoked,
            SelectorState::Removed => DkimSelectorState::Removed,
        },
        dns_name: record_name(&selector.name, domain),
        txt_value: record_value(&selector.public_key_spki_der),
        private_key_present: selector.kek_id.is_some(),
        disposition: disposition(selector, now),
        remove_dns_after: selector.remove_dns_after,
    }
}

/// What to do with a selector's record. Only demoted and withdrawn selectors have one.
fn disposition(selector: &SelectorRecord, now: i64) -> Option<DkimDisposition> {
    match selector.state {
        SelectorState::Retiring => selector.remove_dns_after.map(|remove_after| {
            if now < remove_after {
                DkimDisposition::KeepPublished
            } else {
                DkimDisposition::SafeToRemove
            }
        }),
        SelectorState::Revoked => Some(DkimDisposition::RemoveImmediately),
        SelectorState::Pending | SelectorState::Active | SelectorState::Removed => None,
    }
}

/// The UTC calendar date of a Unix time, as `yyyymmdd`, for generated selector names.
///
/// Uses the proleptic Gregorian calendar, which the civil-from-days algorithm of Howard Hinnant
/// describes.
fn utc_date_stamp(unix_seconds: i64) -> String {
    let days = unix_seconds.div_euclid(SECONDS_PER_DAY) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}")
}

/// The control plane's registry check: the domain must be routed to the instance it names.
///
/// A domain routed elsewhere, or not routed, is reported the same way, so the answer does not
/// reveal another instance's domains.
pub(crate) fn ensure_owned(
    route: Option<InstanceId>,
    instance_id: InstanceId,
) -> Result<(), StatusCode> {
    if route == Some(instance_id) {
        Ok(())
    } else {
        Err(StatusCode::NOT_FOUND)
    }
}

/// Handles one control-plane DKIM request.
pub(crate) async fn dkim(
    State(compute): State<Arc<Compute>>,
    request: Result<Json<DkimRequest>, JsonRejection>,
) -> Response {
    // JSON rejection details can echo the rejected input, so only the status is returned.
    let Json(request) = match request {
        Ok(request) => request,
        Err(rejection) => return rejection.status().into_response(),
    };
    let instance_id = InstanceId::from(request.instance_id());
    let domain = request.domain().to_owned();
    let route = match compute.route(&domain).await {
        Ok(route) => route,
        Err(status) => return status.into_response(),
    };
    if let Err(status) = ensure_owned(route, instance_id) {
        return refusal(status, "domain_not_owned");
    }
    let moment = match moment() {
        Ok(moment) => moment,
        Err(status) => return status.into_response(),
    };
    match compute
        .dkim
        .perform(&compute.databases, request, moment)
        .await
    {
        Ok(response) => Json(response).into_response(),
        Err(failure) => failure_response(&failure),
    }
}

fn moment() -> Result<Moment, StatusCode> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_before_epoch| StatusCode::INTERNAL_SERVER_ERROR)?;
    let now =
        i64::try_from(now.as_secs()).map_err(|_overflow| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut random = [0; haku_auth::dkim::GENERATED_SELECTOR_RANDOM_LENGTH];
    getrandom::fill(&mut random).map_err(|cause| {
        tracing::error!(
            event = "dkim.random_failed",
            %cause,
            "cannot generate a DKIM selector suffix"
        );
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(Moment { now, random })
}

fn failure_response(failure: &DkimFailure) -> Response {
    log_server_failure(failure);
    let (status, reason) = failure.refusal();
    refusal(status, &reason)
}

impl DkimFailure {
    /// The HTTP status and stable reason that describe this failure to the caller.
    fn refusal(&self) -> (StatusCode, String) {
        let (status, reason) = match self {
            Self::KeyEncryptionKeyMissing => (StatusCode::SERVICE_UNAVAILABLE, "kek_missing"),
            Self::Conflict(DkimConflict::KeyEncryptionKeyMismatch) => {
                (StatusCode::SERVICE_UNAVAILABLE, "kek_mismatch")
            }
            Self::Conflict(conflict) => {
                return (StatusCode::CONFLICT, conflict.reason().to_owned());
            }
            Self::InvalidSelectorName => {
                (StatusCode::UNPROCESSABLE_ENTITY, "invalid_selector_name")
            }
            Self::DnsRecordPresent => (StatusCode::CONFLICT, "dns_record_present"),
            Self::DnsRecordRejected(rejection) => {
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("dns_{}", rejection.reason()),
                );
            }
            Self::DnsUnavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, "dns_unavailable"),
            Self::Key(_) | Self::KeyTask(_) => (StatusCode::INTERNAL_SERVER_ERROR, "key_failure"),
            Self::Database(_) => (StatusCode::INTERNAL_SERVER_ERROR, "database_failure"),
        };
        (status, reason.to_owned())
    }
}

/// Logs the cause of a server-side failure. The caller learns only the reason.
fn log_server_failure(failure: &DkimFailure) {
    match failure {
        DkimFailure::Key(cause) => log_key_failure(cause),
        DkimFailure::KeyTask(cause) => log_key_task_failure(cause),
        DkimFailure::Database(cause) => log_database_failure(cause),
        DkimFailure::DnsUnavailable(cause) => log_dns_failure(cause),
        DkimFailure::KeyEncryptionKeyMissing
        | DkimFailure::Conflict(_)
        | DkimFailure::InvalidSelectorName
        | DkimFailure::DnsRecordPresent
        | DkimFailure::DnsRecordRejected(_) => {}
    }
}

fn log_key_failure(cause: &KeyError) {
    tracing::error!(event = "dkim.key_failed", %cause, "DKIM key operation failed");
}

fn log_key_task_failure(cause: &tokio::task::JoinError) {
    tracing::error!(
        event = "dkim.keygen_task_failed",
        %cause,
        "DKIM key generation task failed"
    );
}

fn log_dns_failure(cause: &DnsLookupError) {
    // The Debug form includes the resolver's error, which names the DNS failure.
    tracing::warn!(
        event = "dkim.lookup_failed",
        ?cause,
        "DKIM record lookup failed"
    );
}

fn log_database_failure(cause: &sqlx::Error) {
    tracing::error!(event = "dkim.database_failed", %cause, "DKIM database operation failed");
}

fn refusal(status: StatusCode, reason: &str) -> Response {
    (
        status,
        Json(DkimErrorResponse {
            error: reason.to_owned(),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    use haku_auth::dkim::{DnsLookupError, KeyEncryptionKey, KeyError, TxtResolver, record_value};
    use haku_contract::{DkimDisposition, DkimRequest, KeyEncryptionKeyReadiness};
    use haku_storage::{InstanceDatabases, InstanceId};

    use super::{
        DkimFailure, DkimService, Moment, generate_key, log_server_failure, utc_date_stamp,
    };
    use haku_storage::DkimConflict;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const OTHER_KEK_HEX: &str = "ffeeddccbbaa99887766554433221100ffeeddccbbaa99887766554433221100";
    const DOMAIN: &str = "example.test";
    const NOW: i64 = 1_796_860_800;
    const RANDOM: [u8; 3] = [0xab, 0x01, 0xff];
    const DAY: i64 = 86_400;
    const RETENTION: i64 = 12 * DAY;

    /// The character strings of each TXT record at a name.
    type Records = Vec<Vec<Vec<u8>>>;

    /// Answers TXT lookups from a table the test edits. An entry of `None` makes the lookup fail.
    #[derive(Default)]
    struct FakeDns {
        records: Mutex<HashMap<String, Option<Records>>>,
    }

    impl FakeDns {
        fn publish(&self, name: &str, records: Vec<Vec<Vec<u8>>>) {
            self.set(name, Some(records));
        }

        fn withdraw(&self, name: &str) {
            self.set(name, Some(Vec::new()));
        }

        fn fail(&self, name: &str) {
            self.set(name, None);
        }

        fn set(&self, name: &str, entry: Option<Records>) {
            if let Ok(mut records) = self.records.lock() {
                records.insert(name.to_owned(), entry);
            }
        }
    }

    impl TxtResolver for FakeDns {
        fn txt_records(
            &self,
            name: &str,
        ) -> impl std::future::Future<Output = Result<Records, DnsLookupError>> + Send {
            let answer = match self.records.lock() {
                Ok(records) => match records.get(name) {
                    Some(Some(entry)) => Ok(entry.clone()),
                    Some(None) => Err(DnsLookupError::new("the test failed this lookup")),
                    None => Ok(Vec::new()),
                },
                Err(_poisoned) => Err(DnsLookupError::new("the record table is poisoned")),
            };
            std::future::ready(answer)
        }
    }

    /// Changes the published record of a selector, before the activation is attempted.
    type PublishRecord = Box<dyn Fn(&Fixture, &str, &str)>;

    /// Publishes a value the way a DNS provider does: split into character strings.
    fn split(value: &str) -> Vec<Vec<u8>> {
        value.as_bytes().chunks(100).map(<[u8]>::to_vec).collect()
    }

    struct Fixture {
        _directory: tempfile::TempDir,
        databases: InstanceDatabases,
        instance: InstanceId,
        service: DkimService<FakeDns>,
    }

    fn fixture(kek_hex: Option<&str>) -> Result<Fixture, Box<dyn std::error::Error>> {
        let directory = tempfile::tempdir()?;
        let kek = kek_hex.map(KeyEncryptionKey::from_hex).transpose()?;
        Ok(Fixture {
            databases: InstanceDatabases::new(directory.path().to_path_buf()),
            _directory: directory,
            instance: InstanceId::from(uuid::Uuid::from_u128(1)),
            service: DkimService::new(kek, FakeDns::default(), RETENTION),
        })
    }

    fn moment(now: i64) -> Moment {
        Moment {
            now,
            random: RANDOM,
        }
    }

    /// A moment with fresh randomness, so every generated name is new.
    fn fresh_moment(now: i64) -> Result<Moment, getrandom::Error> {
        let mut random = [0; haku_auth::dkim::GENERATED_SELECTOR_RANDOM_LENGTH];
        getrandom::fill(&mut random)?;
        Ok(Moment { now, random })
    }

    fn stage_request(instance: InstanceId, selector: Option<&str>) -> DkimRequest {
        DkimRequest::Stage {
            instance_id: instance.into(),
            domain: DOMAIN.to_owned(),
            selector: selector.map(str::to_owned),
        }
    }

    fn named(instance: InstanceId, action: &str, selector: &str) -> DkimRequest {
        let instance_id = instance.into();
        let domain = DOMAIN.to_owned();
        let selector = selector.to_owned();
        match action {
            "activate" => DkimRequest::Activate {
                instance_id,
                domain,
                selector,
            },
            "discard" => DkimRequest::Discard {
                instance_id,
                domain,
                selector,
            },
            "revoke" => DkimRequest::Revoke {
                instance_id,
                domain,
                selector,
            },
            _ => DkimRequest::MarkRemoved {
                instance_id,
                domain,
                selector,
                force: false,
            },
        }
    }

    fn forced_removal(instance: InstanceId, selector: &str) -> DkimRequest {
        DkimRequest::MarkRemoved {
            instance_id: instance.into(),
            domain: DOMAIN.to_owned(),
            selector: selector.to_owned(),
            force: true,
        }
    }

    fn status_request(instance: InstanceId) -> DkimRequest {
        DkimRequest::Status {
            instance_id: instance.into(),
            domain: DOMAIN.to_owned(),
        }
    }

    /// Stages a selector and returns its generated name and record value.
    async fn stage(
        fixture: &Fixture,
        now: i64,
    ) -> Result<(String, String), Box<dyn std::error::Error>> {
        let response = fixture
            .service
            .perform(
                &fixture.databases,
                stage_request(fixture.instance, None),
                fresh_moment(now)?,
            )
            .await?;
        let pending = response
            .selectors
            .iter()
            .find(|selector| selector.state == haku_contract::DkimSelectorState::Pending)
            .ok_or("staging must leave a pending selector")?;
        Ok((pending.name.clone(), pending.txt_value.clone()))
    }

    fn publish_for(fixture: &Fixture, name: &str, value: &str) {
        fixture
            .service
            .resolver
            .publish(&format!("{name}._domainkey.{DOMAIN}"), vec![split(value)]);
    }

    /// Stages a selector, publishes its record and activates it.
    async fn activate_new(
        fixture: &Fixture,
        now: i64,
    ) -> Result<String, Box<dyn std::error::Error>> {
        let (name, value) = stage(fixture, now).await?;
        publish_for(fixture, &name, &value);
        fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "activate", &name),
                moment(now),
            )
            .await?;
        Ok(name)
    }

    fn state_of(
        response: &haku_contract::DkimDomainResponse,
        name: &str,
    ) -> Option<haku_contract::DkimSelectorState> {
        response
            .selectors
            .iter()
            .find(|selector| selector.name == name)
            .map(|selector| selector.state)
    }

    /// Collects the log lines written while a test runs.
    #[derive(Clone, Default)]
    struct LogBuffer(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if let Ok(mut buffer) = self.0.lock() {
                buffer.extend_from_slice(bytes);
            }
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn every_logged_failure_names_its_event() -> TestResult {
        let aborted = tokio::spawn(std::future::pending::<()>());
        aborted.abort();
        let Err(join_error) = aborted.await else {
            return Err("an aborted task must not complete".into());
        };
        let failures = [
            DkimFailure::Key(KeyError::Seal),
            DkimFailure::KeyTask(join_error),
            DkimFailure::DnsUnavailable(DnsLookupError::new("synthetic")),
            DkimFailure::Database(sqlx::Error::PoolClosed),
        ];
        let buffer = LogBuffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .json()
            .flatten_event(true)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            failures.iter().for_each(log_server_failure);
        });

        let written = buffer.0.lock().map_err(|_poisoned| "poisoned")?.clone();
        let events = String::from_utf8(written)?
            .lines()
            .map(|line| Ok(serde_json::from_str::<serde_json::Value>(line)?["event"].clone()))
            .collect::<Result<Vec<_>, serde_json::Error>>()?;
        assert_eq!(
            events,
            [
                "dkim.key_failed",
                "dkim.keygen_task_failed",
                "dkim.lookup_failed",
                "dkim.database_failed",
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn generating_a_key_leaves_the_runtime_free_for_other_requests() -> TestResult {
        // The test runtime has one thread, so the other task runs before the key is ready only if
        // generation does not hold that thread.
        let ran = Arc::new(AtomicBool::new(false));
        let other = tokio::spawn({
            let ran = Arc::clone(&ran);
            async move { ran.store(true, Ordering::SeqCst) }
        });
        generate_key().await?;
        assert!(ran.load(Ordering::SeqCst));
        other.await?;
        Ok(())
    }

    #[test]
    fn utc_dates_follow_the_calendar_across_leap_days_and_the_epoch() {
        assert_eq!(utc_date_stamp(0), "19700101");
        assert_eq!(utc_date_stamp(951_782_400), "20000229");
        assert_eq!(utc_date_stamp(1_700_000_000), "20231114");
        assert_eq!(utc_date_stamp(NOW), "20261210");
        assert_eq!(utc_date_stamp(NOW + 86_399), "20261210");
        assert_eq!(utc_date_stamp(NOW + 86_400), "20261211");
    }

    #[tokio::test]
    async fn staging_generates_a_named_selector_and_its_record() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let response = fixture
            .service
            .perform(
                &fixture.databases,
                stage_request(fixture.instance, None),
                moment(NOW),
            )
            .await?;
        let [selector] = response.selectors.as_slice() else {
            return Err("staging must store exactly one selector".into());
        };
        assert_eq!(selector.name, "haku-20261210-ab01ff");
        assert_eq!(
            selector.dns_name,
            "haku-20261210-ab01ff._domainkey.example.test"
        );
        assert!(selector.txt_value.starts_with("v=DKIM1; k=rsa; p="));
        assert!(selector.private_key_present);
        assert_eq!(
            response.key_encryption_key,
            KeyEncryptionKeyReadiness::Ready
        );
        assert_eq!(
            response.mode,
            haku_contract::DkimDomainMode::ProviderManaged
        );
        Ok(())
    }

    #[tokio::test]
    async fn only_one_pending_selector_may_exist_per_domain() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        stage(&fixture, NOW).await?;
        let refused = fixture
            .service
            .perform(
                &fixture.databases,
                stage_request(fixture.instance, None),
                fresh_moment(NOW)?,
            )
            .await;
        assert!(matches!(
            refused,
            Err(DkimFailure::Conflict(DkimConflict::PendingSelectorExists))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn a_discarded_name_stays_reserved_and_its_key_is_deleted() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        fixture
            .service
            .perform(
                &fixture.databases,
                stage_request(fixture.instance, Some("Mail-2026")),
                moment(NOW),
            )
            .await?;
        let discarded = fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "discard", "mail-2026"),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            state_of(&discarded, "mail-2026"),
            Some(haku_contract::DkimSelectorState::Revoked)
        );
        assert!(!discarded.selectors[0].private_key_present);
        assert_eq!(
            discarded.selectors[0].disposition,
            Some(DkimDisposition::RemoveImmediately)
        );

        let reused = fixture
            .service
            .perform(
                &fixture.databases,
                stage_request(fixture.instance, Some("mail-2026")),
                moment(NOW),
            )
            .await;
        assert!(matches!(
            reused,
            Err(DkimFailure::Conflict(DkimConflict::NameTaken))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn an_invalid_administrator_name_is_refused_before_any_key_is_made() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let refused = fixture
            .service
            .perform(
                &fixture.databases,
                stage_request(fixture.instance, Some("no_underscores")),
                moment(NOW),
            )
            .await;
        assert!(matches!(refused, Err(DkimFailure::InvalidSelectorName)));
        let status = fixture
            .service
            .perform(
                &fixture.databases,
                status_request(fixture.instance),
                moment(NOW),
            )
            .await?;
        assert_eq!(status.selectors, Vec::new());
        Ok(())
    }

    #[tokio::test]
    async fn activation_promotes_a_selector_whose_split_record_matches() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let (name, value) = stage(&fixture, NOW).await?;
        publish_for(&fixture, &name, &value);
        let active = fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "activate", &name),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            state_of(&active, &name),
            Some(haku_contract::DkimSelectorState::Active)
        );
        assert!(active.selectors[0].private_key_present);
        Ok(())
    }

    #[tokio::test]
    async fn a_bad_record_leaves_the_active_selector_and_its_key_in_place() -> TestResult {
        let cases: Vec<(&str, PublishRecord)> = vec![
            (
                "missing",
                Box::new(|_fixture: &Fixture, _name: &str, _value: &str| {}),
            ),
            (
                "conflicting",
                Box::new(|fixture: &Fixture, name: &str, value: &str| {
                    fixture.service.resolver.publish(
                        &format!("{name}._domainkey.{DOMAIN}"),
                        vec![split(value), split(value)],
                    );
                }),
            ),
            (
                "malformed",
                Box::new(|fixture: &Fixture, name: &str, value: &str| {
                    publish_for(fixture, name, &value.replace("DKIM1", "DKIM2"));
                }),
            ),
            (
                "key_mismatch",
                Box::new(|fixture: &Fixture, name: &str, _value: &str| {
                    publish_for(fixture, name, &record_value(b"some other key"));
                }),
            ),
            (
                "testing_flag",
                Box::new(|fixture: &Fixture, name: &str, value: &str| {
                    publish_for(fixture, name, &format!("{value}; t=y"));
                }),
            ),
            (
                "dns_error",
                Box::new(|fixture: &Fixture, name: &str, _value: &str| {
                    fixture
                        .service
                        .resolver
                        .fail(&format!("{name}._domainkey.{DOMAIN}"));
                }),
            ),
        ];
        for (case, publish) in cases {
            let fixture = fixture(Some(KEK_HEX))?;
            let active = activate_new(&fixture, NOW).await?;
            let (pending, value) = stage(&fixture, NOW).await?;
            publish(&fixture, &pending, &value);

            let refused = fixture
                .service
                .perform(
                    &fixture.databases,
                    named(fixture.instance, "activate", &pending),
                    moment(NOW),
                )
                .await;
            assert!(refused.is_err(), "{case}: activation must be refused");

            let status = fixture
                .service
                .perform(
                    &fixture.databases,
                    status_request(fixture.instance),
                    moment(NOW),
                )
                .await?;
            assert_eq!(
                state_of(&status, &active),
                Some(haku_contract::DkimSelectorState::Active),
                "{case}"
            );
            assert_eq!(
                state_of(&status, &pending),
                Some(haku_contract::DkimSelectorState::Pending),
                "{case}"
            );
            let active_record = status
                .selectors
                .iter()
                .find(|selector| selector.name == active);
            assert!(
                active_record.is_some_and(|selector| selector.private_key_present),
                "{case}: the active key stays"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn cutover_demotes_the_previous_selector_and_deletes_its_key() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let old = activate_new(&fixture, NOW).await?;
        let (new, value) = stage(&fixture, NOW).await?;
        publish_for(&fixture, &new, &value);
        let cut = fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "activate", &new),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            state_of(&cut, &new),
            Some(haku_contract::DkimSelectorState::Active)
        );
        let retired = cut.selectors.iter().find(|selector| selector.name == old);
        let Some(retired) = retired else {
            return Err("the previous selector must stay in the history".into());
        };
        assert_eq!(retired.state, haku_contract::DkimSelectorState::Retiring);
        assert!(!retired.private_key_present);
        assert_eq!(retired.remove_dns_after, Some(NOW + RETENTION));
        assert_eq!(retired.disposition, Some(DkimDisposition::KeepPublished));
        Ok(())
    }

    #[tokio::test]
    async fn a_configured_window_is_stamped_on_each_demoted_selector() -> TestResult {
        let mut fixture = fixture(Some(KEK_HEX))?;
        fixture.service = DkimService::new(
            Some(KeyEncryptionKey::from_hex(KEK_HEX)?),
            FakeDns::default(),
            3 * DAY,
        );
        let first = activate_new(&fixture, NOW).await?;
        let second = activate_new(&fixture, NOW).await?;
        let switched = fixture
            .service
            .perform(
                &fixture.databases,
                DkimRequest::SetMode {
                    instance_id: fixture.instance.into(),
                    domain: DOMAIN.to_owned(),
                    mode: haku_contract::DkimDomainMode::ProviderManaged,
                },
                moment(NOW + DAY),
            )
            .await?;
        let remove_after = |name: &str| {
            switched
                .selectors
                .iter()
                .find(|selector| selector.name == name)
                .and_then(|selector| selector.remove_dns_after)
        };
        // One demoted by the cutover, one by the mode switch a day later.
        assert_eq!(remove_after(&first), Some(NOW + 3 * DAY));
        assert_eq!(remove_after(&second), Some(NOW + 4 * DAY));
        Ok(())
    }

    #[tokio::test]
    async fn a_retiring_record_is_kept_until_its_window_ends() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let old = activate_new(&fixture, NOW).await?;
        let (new, value) = stage(&fixture, NOW).await?;
        publish_for(&fixture, &new, &value);
        fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "activate", &new),
                moment(NOW),
            )
            .await?;

        let before = fixture
            .service
            .perform(
                &fixture.databases,
                status_request(fixture.instance),
                moment(NOW + RETENTION - 1),
            )
            .await?;
        let after = fixture
            .service
            .perform(
                &fixture.databases,
                status_request(fixture.instance),
                moment(NOW + RETENTION),
            )
            .await?;
        let disposition = |response: &haku_contract::DkimDomainResponse| {
            response
                .selectors
                .iter()
                .find(|selector| selector.name == old)
                .and_then(|selector| selector.disposition)
        };
        assert_eq!(disposition(&before), Some(DkimDisposition::KeepPublished));
        assert_eq!(disposition(&after), Some(DkimDisposition::SafeToRemove));
        Ok(())
    }

    #[tokio::test]
    async fn revocation_withdraws_the_active_selector_at_once() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let active = activate_new(&fixture, NOW).await?;
        let revoked = fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "revoke", &active),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            state_of(&revoked, &active),
            Some(haku_contract::DkimSelectorState::Revoked)
        );
        assert!(!revoked.selectors[0].private_key_present);
        assert_eq!(
            revoked.selectors[0].disposition,
            Some(DkimDisposition::RemoveImmediately)
        );

        let refused = fixture
            .service
            .perform(
                &fixture.databases,
                DkimRequest::SetMode {
                    instance_id: fixture.instance.into(),
                    domain: DOMAIN.to_owned(),
                    mode: haku_contract::DkimDomainMode::HakuManaged,
                },
                moment(NOW),
            )
            .await;
        assert!(matches!(
            refused,
            Err(DkimFailure::Conflict(DkimConflict::NoActiveSelector))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn mark_removed_waits_until_the_record_is_gone_unless_forced() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let old = activate_new(&fixture, NOW).await?;
        let (new, value) = stage(&fixture, NOW).await?;
        publish_for(&fixture, &new, &value);
        fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "activate", &new),
                moment(NOW),
            )
            .await?;
        let still_published = fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "mark_removed", &old),
                moment(NOW),
            )
            .await;
        assert!(matches!(
            still_published,
            Err(DkimFailure::DnsRecordPresent)
        ));

        let forced = fixture
            .service
            .perform(
                &fixture.databases,
                forced_removal(fixture.instance, &old),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            state_of(&forced, &old),
            Some(haku_contract::DkimSelectorState::Removed)
        );
        Ok(())
    }

    #[tokio::test]
    async fn mark_removed_succeeds_once_the_record_is_withdrawn_from_dns() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let old = activate_new(&fixture, NOW).await?;
        let (new, value) = stage(&fixture, NOW).await?;
        publish_for(&fixture, &new, &value);
        fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "activate", &new),
                moment(NOW),
            )
            .await?;
        fixture
            .service
            .resolver
            .withdraw(&format!("{old}._domainkey.{DOMAIN}"));
        let removed = fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "mark_removed", &old),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            state_of(&removed, &old),
            Some(haku_contract::DkimSelectorState::Removed)
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_dns_check_stops_mark_removed() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let old = activate_new(&fixture, NOW).await?;
        let (new, value) = stage(&fixture, NOW).await?;
        publish_for(&fixture, &new, &value);
        fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "activate", &new),
                moment(NOW),
            )
            .await?;
        fixture
            .service
            .resolver
            .fail(&format!("{old}._domainkey.{DOMAIN}"));
        let refused = fixture
            .service
            .perform(
                &fixture.databases,
                named(fixture.instance, "mark_removed", &old),
                moment(NOW),
            )
            .await;
        assert!(matches!(refused, Err(DkimFailure::DnsUnavailable(_))));
        Ok(())
    }

    #[tokio::test]
    async fn without_a_key_encryption_key_changes_are_refused_and_status_says_so() -> TestResult {
        let fixture = fixture(None)?;
        let refused = fixture
            .service
            .perform(
                &fixture.databases,
                stage_request(fixture.instance, None),
                moment(NOW),
            )
            .await;
        assert!(matches!(refused, Err(DkimFailure::KeyEncryptionKeyMissing)));
        let status = fixture
            .service
            .perform(
                &fixture.databases,
                status_request(fixture.instance),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            status.key_encryption_key,
            KeyEncryptionKeyReadiness::Missing
        );
        Ok(())
    }

    #[tokio::test]
    async fn keys_sealed_with_another_key_encryption_key_block_changes() -> TestResult {
        let first = fixture(Some(KEK_HEX))?;
        stage(&first, NOW).await?;
        let other = DkimService::new(
            Some(KeyEncryptionKey::from_hex(OTHER_KEK_HEX)?),
            FakeDns::default(),
            RETENTION,
        );
        let refused = other
            .perform(
                &first.databases,
                stage_request(first.instance, None),
                moment(NOW),
            )
            .await;
        assert!(matches!(
            refused,
            Err(DkimFailure::Conflict(
                DkimConflict::KeyEncryptionKeyMismatch
            ))
        ));
        let status = other
            .perform(
                &first.databases,
                status_request(first.instance),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            status.key_encryption_key,
            KeyEncryptionKeyReadiness::Mismatch
        );
        Ok(())
    }

    #[tokio::test]
    async fn readiness_covers_the_keys_of_every_domain_in_the_instance() -> TestResult {
        let first = fixture(Some(KEK_HEX))?;
        stage(&first, NOW).await?;
        let other = DkimService::new(
            Some(KeyEncryptionKey::from_hex(OTHER_KEK_HEX)?),
            FakeDns::default(),
            RETENTION,
        );
        // A domain without keys of its own is blocked by the other domain's keys, so its status
        // must not say that a change would work.
        let status = other
            .perform(
                &first.databases,
                DkimRequest::Status {
                    instance_id: first.instance.into(),
                    domain: "other.test".to_owned(),
                },
                moment(NOW),
            )
            .await?;
        assert_eq!(status.selectors, Vec::new());
        assert_eq!(
            status.key_encryption_key,
            KeyEncryptionKeyReadiness::Mismatch
        );
        Ok(())
    }

    #[tokio::test]
    async fn haku_signing_needs_an_active_selector_and_switching_away_retires_it() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let set = |mode| DkimRequest::SetMode {
            instance_id: fixture.instance.into(),
            domain: DOMAIN.to_owned(),
            mode,
        };
        let refused = fixture
            .service
            .perform(
                &fixture.databases,
                set(haku_contract::DkimDomainMode::HakuManaged),
                moment(NOW),
            )
            .await;
        assert!(matches!(
            refused,
            Err(DkimFailure::Conflict(DkimConflict::NoActiveSelector))
        ));

        let active = activate_new(&fixture, NOW).await?;
        let enabled = fixture
            .service
            .perform(
                &fixture.databases,
                set(haku_contract::DkimDomainMode::HakuManaged),
                moment(NOW),
            )
            .await?;
        assert_eq!(enabled.mode, haku_contract::DkimDomainMode::HakuManaged);

        let switched = fixture
            .service
            .perform(
                &fixture.databases,
                set(haku_contract::DkimDomainMode::ProviderManaged),
                moment(NOW),
            )
            .await?;
        assert_eq!(
            switched.mode,
            haku_contract::DkimDomainMode::ProviderManaged
        );
        let demoted = switched
            .selectors
            .iter()
            .find(|selector| selector.name == active);
        assert_eq!(
            demoted.map(|selector| selector.state),
            Some(haku_contract::DkimSelectorState::Retiring)
        );
        assert_eq!(
            demoted.map(|selector| selector.private_key_present),
            Some(false)
        );
        Ok(())
    }

    #[tokio::test]
    async fn the_selector_key_is_sealed_for_its_own_instance_domain_and_selector() -> TestResult {
        let fixture = fixture(Some(KEK_HEX))?;
        let (name, _value) = stage(&fixture, NOW).await?;
        let stored = fixture
            .databases
            .dkim_domain(fixture.instance, DOMAIN)
            .await?;
        let record = stored
            .selectors
            .iter()
            .find(|selector| selector.name == name)
            .ok_or("the staged selector must be stored")?;
        assert_eq!(
            record.kek_id.as_deref(),
            Some(KeyEncryptionKey::from_hex(KEK_HEX)?.id())
        );
        Ok(())
    }
}
