//! DKIM selector lifecycle in an instance database.
//!
//! Each change runs in one `BEGIN IMMEDIATE` transaction, so a cutover is never observed half
//! done. Callers check the key records against the DNS before they call the activation.

use std::fmt;

use sqlx::{Connection, Row, Sqlite, Transaction};

use crate::{InstanceDatabases, InstanceId};

/// The state of a DKIM selector, as the lifecycle in the architecture defines it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectorState {
    /// Staged and published, but never used for signing.
    Pending,
    /// The one selector that signs a domain's new Submissions.
    Active,
    /// Demoted. Its key is deleted, and its record stays published through the grace window.
    Retiring,
    /// Withdrawn for compromise or discarded. Its key is deleted.
    Revoked,
    /// Its DNS record has been removed. Its name stays reserved.
    Removed,
}

impl SelectorState {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Retiring => "retiring",
            Self::Revoked => "revoked",
            Self::Removed => "removed",
        }
    }

    fn parse(text: &str) -> Result<Self, sqlx::Error> {
        match text {
            "pending" => Ok(Self::Pending),
            "active" => Ok(Self::Active),
            "retiring" => Ok(Self::Retiring),
            "revoked" => Ok(Self::Revoked),
            "removed" => Ok(Self::Removed),
            _ => Err(sqlx::Error::Protocol(
                "unsupported DKIM selector state".into(),
            )),
        }
    }
}

/// Whether a domain signs its outbound mail with a Haku key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DkimMode {
    /// The external provider signs. Haku holds no key for the domain.
    ProviderManaged,
    /// Compute signs with the domain's active selector.
    HakuManaged,
}

impl DkimMode {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ProviderManaged => "provider_managed",
            Self::HakuManaged => "haku_managed",
        }
    }

    fn parse(text: &str) -> Result<Self, sqlx::Error> {
        match text {
            "provider_managed" => Ok(Self::ProviderManaged),
            "haku_managed" => Ok(Self::HakuManaged),
            _ => Err(sqlx::Error::Protocol("unsupported DKIM mode".into())),
        }
    }
}

/// The active selector and its encrypted private key from one signing snapshot.
pub struct ActiveSelector {
    /// The selector name used in the signature and the encryption binding.
    pub name: String,
    /// The nonce used to seal the key.
    pub nonce: Vec<u8>,
    /// The encrypted private key and authentication tag.
    pub ciphertext: Vec<u8>,
    /// The identifier of the KEK that sealed the key.
    pub kek_id: String,
}

impl fmt::Debug for ActiveSelector {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ActiveSelector")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// One stored selector, with its public key and timestamps. The private key is never returned.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectorRecord {
    /// The selector name.
    pub name: String,
    /// The current state.
    pub state: SelectorState,
    /// The public key as a DER `SubjectPublicKeyInfo`.
    pub public_key_spki_der: Vec<u8>,
    /// The key-encryption key identifier that seals this selector's private key, if one is kept.
    pub kek_id: Option<String>,
    /// When the selector was staged, in Unix seconds.
    pub created_at: i64,
    /// When the selector was activated, in Unix seconds.
    pub activated_at: Option<i64>,
    /// When the selector was demoted, in Unix seconds.
    pub retired_at: Option<i64>,
    /// When the selector was revoked or discarded, in Unix seconds.
    pub revoked_at: Option<i64>,
    /// When the selector was marked removed, in Unix seconds.
    pub removed_at: Option<i64>,
    /// The earliest time its DNS record may be removed, in Unix seconds.
    pub remove_dns_after: Option<i64>,
}

/// The stored DKIM state of one domain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DomainDkim {
    /// The domain's signing mode. A domain without a stored mode is provider-managed.
    pub mode: DkimMode,
    /// Every selector of the domain, oldest first.
    pub selectors: Vec<SelectorRecord>,
}

/// A newly generated selector, ready to store. Its private key is already sealed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewSelector {
    /// The selector name, already validated and lowercased.
    pub name: String,
    /// The public key as a DER `SubjectPublicKeyInfo`.
    pub public_key_spki_der: Vec<u8>,
    /// The nonce that sealed the private key.
    pub private_key_nonce: Vec<u8>,
    /// The sealed private key with its authentication tag.
    pub private_key_ciphertext: Vec<u8>,
    /// The identifier of the key-encryption key that sealed it.
    pub kek_id: String,
}

/// A lifecycle change was refused because of the instance's current state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum DkimConflict {
    /// The domain already has a pending selector.
    PendingSelectorExists,
    /// The name is already used by a selector of this domain, in any state.
    NameTaken,
    /// No selector of this domain has that name.
    SelectorNotFound,
    /// The selector is not pending.
    SelectorNotPending,
    /// The selector is not active.
    SelectorNotActive,
    /// The selector is neither retiring nor revoked, so it cannot be marked removed.
    SelectorNotRemovable,
    /// The domain has no active selector to switch to Haku-managed DKIM with.
    NoActiveSelector,
    /// Stored private keys were sealed with a different key-encryption key.
    KeyEncryptionKeyMismatch,
}

impl DkimConflict {
    /// The stable reason shown to the Administrator.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::PendingSelectorExists => "pending_selector_exists",
            Self::NameTaken => "name_taken",
            Self::SelectorNotFound => "selector_not_found",
            Self::SelectorNotPending => "selector_not_pending",
            Self::SelectorNotActive => "selector_not_active",
            Self::SelectorNotRemovable => "selector_not_removable",
            Self::NoActiveSelector => "no_active_selector",
            Self::KeyEncryptionKeyMismatch => "kek_mismatch",
        }
    }
}

impl fmt::Display for DkimConflict {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.reason())
    }
}

/// A DKIM change could not be stored.
#[derive(Debug, thiserror::Error)]
pub enum DkimError {
    /// The instance's state refuses the change.
    #[error("the DKIM change conflicts with the domain's state ({0})")]
    Conflict(DkimConflict),
    /// The instance database failed.
    #[error("could not access the DKIM selectors")]
    Database(#[from] sqlx::Error),
}

/// How long a demoted selector's record stays published, in seconds.
pub type RetentionSeconds = i64;

impl InstanceDatabases {
    /// Reads a domain's DKIM mode and selectors.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or read.
    pub async fn dkim_domain(
        &self,
        instance_id: InstanceId,
        domain: &str,
    ) -> Result<DomainDkim, DkimError> {
        let mut connection = self.open(instance_id).await?;
        let stored =
            sqlx::query_scalar::<_, String>("SELECT mode FROM dkim_domains WHERE domain = ?")
                .bind(domain)
                .fetch_optional(&mut connection)
                .await?;
        let mode = match stored {
            Some(text) => DkimMode::parse(&text)?,
            None => DkimMode::ProviderManaged,
        };
        let selectors = read_selectors(&mut connection, domain).await?;
        Ok(DomainDkim { mode, selectors })
    }

    /// Reads the Domain's mode and active selector together, so a mode switch or cutover
    /// cannot mix values from different versions of the Domain's DKIM state.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or read.
    pub async fn dkim_signing_state(
        &self,
        instance_id: InstanceId,
        domain: &str,
    ) -> Result<(DkimMode, Option<ActiveSelector>), DkimError> {
        let mut connection = self.open(instance_id).await?;
        let row = sqlx::query(
            "SELECT d.mode, s.name, s.private_key_nonce, s.private_key_ciphertext, s.kek_id
             FROM dkim_domains d
             LEFT JOIN dkim_selectors s ON s.domain = d.domain AND s.state = 'active'
             WHERE d.domain = ?",
        )
        .bind(domain)
        .fetch_optional(&mut connection)
        .await?;
        let Some(row) = row else {
            return Ok((DkimMode::ProviderManaged, None));
        };
        let mode = DkimMode::parse(row.try_get("mode")?)?;
        let Some(name) = row.try_get("name")? else {
            return Ok((mode, None));
        };
        Ok((
            mode,
            Some(ActiveSelector {
                name,
                nonce: row.try_get("private_key_nonce")?,
                ciphertext: row.try_get("private_key_ciphertext")?,
                kek_id: row.try_get("kek_id")?,
            }),
        ))
    }

    /// Whether any private key in the instance, of any domain, is sealed with a key-encryption
    /// key other than `kek_id`. Every change is refused while one is, so this tells a caller
    /// whether a change would be accepted.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened or read.
    pub async fn dkim_sealed_with_another_key(
        &self,
        instance_id: InstanceId,
        kek_id: &str,
    ) -> Result<bool, DkimError> {
        let mut connection = self.open(instance_id).await?;
        Ok(sealed_with_another_key(&mut connection, kek_id).await?)
    }

    /// Stores a pending selector with its sealed private key.
    ///
    /// # Errors
    ///
    /// Returns a conflict if the domain already has a pending selector, the name is taken, or the
    /// stored keys use another key-encryption key.
    pub async fn dkim_stage(
        &self,
        instance_id: InstanceId,
        domain: &str,
        selector: &NewSelector,
        now: i64,
    ) -> Result<(), DkimError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        require_key_encryption_key(&mut transaction, &selector.kek_id).await?;
        sqlx::query("INSERT OR IGNORE INTO dkim_domains (domain) VALUES (?)")
            .bind(domain)
            .execute(&mut *transaction)
            .await?;
        if has_selector_in_state(&mut transaction, domain, SelectorState::Pending).await? {
            return Err(DkimError::Conflict(DkimConflict::PendingSelectorExists));
        }
        if name_is_taken(&mut transaction, domain, &selector.name).await? {
            return Err(DkimError::Conflict(DkimConflict::NameTaken));
        }
        sqlx::query(
            "INSERT INTO dkim_selectors (
                 domain, name, state, public_key_spki_der,
                 private_key_nonce, private_key_ciphertext, kek_id, created_at
             ) VALUES (?, ?, 'pending', ?, ?, ?, ?, ?)",
        )
        .bind(domain)
        .bind(&selector.name)
        .bind(&selector.public_key_spki_der)
        .bind(&selector.private_key_nonce)
        .bind(&selector.private_key_ciphertext)
        .bind(&selector.kek_id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Promotes a pending selector and demotes the active one, in one transaction. The demoted
    /// selector's private key is deleted, and its record stays published for `retention`.
    ///
    /// The caller has already checked the selector's DNS record.
    ///
    /// # Errors
    ///
    /// Returns a conflict if the selector is missing or not pending, or the stored keys use
    /// another key-encryption key.
    pub async fn dkim_activate(
        &self,
        instance_id: InstanceId,
        domain: &str,
        name: &str,
        kek_id: &str,
        now: i64,
        retention: RetentionSeconds,
    ) -> Result<(), DkimError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        require_key_encryption_key(&mut transaction, kek_id).await?;
        let state = selector_state(&mut transaction, domain, name).await?;
        if state != SelectorState::Pending {
            return Err(DkimError::Conflict(DkimConflict::SelectorNotPending));
        }
        demote_active(&mut transaction, domain, now, retention).await?;
        sqlx::query(
            "UPDATE dkim_selectors SET state = 'active', activated_at = ?
             WHERE domain = ? AND name = ?",
        )
        .bind(now)
        .bind(domain)
        .bind(name)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Discards a pending selector. Its key is deleted and its name stays reserved. Its record is
    /// no longer needed, so it may be removed at once.
    ///
    /// # Errors
    ///
    /// Returns a conflict if the selector is missing or not pending, or the stored keys use
    /// another key-encryption key.
    pub async fn dkim_discard(
        &self,
        instance_id: InstanceId,
        domain: &str,
        name: &str,
        kek_id: &str,
        now: i64,
    ) -> Result<(), DkimError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        require_key_encryption_key(&mut transaction, kek_id).await?;
        let state = selector_state(&mut transaction, domain, name).await?;
        if state != SelectorState::Pending {
            return Err(DkimError::Conflict(DkimConflict::SelectorNotPending));
        }
        withdraw(&mut transaction, domain, name, now).await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Revokes the active selector after a compromise. Its key is deleted and its record may be
    /// removed at once.
    ///
    /// # Errors
    ///
    /// Returns a conflict if the selector is missing or not active, or the stored keys use
    /// another key-encryption key.
    pub async fn dkim_revoke(
        &self,
        instance_id: InstanceId,
        domain: &str,
        name: &str,
        kek_id: &str,
        now: i64,
    ) -> Result<(), DkimError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        require_key_encryption_key(&mut transaction, kek_id).await?;
        let state = selector_state(&mut transaction, domain, name).await?;
        if state != SelectorState::Active {
            return Err(DkimError::Conflict(DkimConflict::SelectorNotActive));
        }
        withdraw(&mut transaction, domain, name, now).await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Records that a retiring or revoked selector's DNS record has been removed.
    ///
    /// # Errors
    ///
    /// Returns a conflict if the selector is missing or neither retiring nor revoked, or the
    /// stored keys use another key-encryption key.
    pub async fn dkim_mark_removed(
        &self,
        instance_id: InstanceId,
        domain: &str,
        name: &str,
        kek_id: &str,
        now: i64,
    ) -> Result<(), DkimError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        require_key_encryption_key(&mut transaction, kek_id).await?;
        let state = selector_state(&mut transaction, domain, name).await?;
        if !matches!(state, SelectorState::Retiring | SelectorState::Revoked) {
            return Err(DkimError::Conflict(DkimConflict::SelectorNotRemovable));
        }
        sqlx::query(
            "UPDATE dkim_selectors SET state = 'removed', removed_at = ?
             WHERE domain = ? AND name = ?",
        )
        .bind(now)
        .bind(domain)
        .bind(name)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Changes a domain's signing mode in one transaction.
    ///
    /// Enabling Haku-managed DKIM needs an active selector. Switching to provider-managed DKIM
    /// demotes the active selector, which starts its grace window.
    ///
    /// # Errors
    ///
    /// Returns a conflict if Haku-managed DKIM has no active selector, or the stored keys use
    /// another key-encryption key.
    pub async fn dkim_set_mode(
        &self,
        instance_id: InstanceId,
        domain: &str,
        mode: DkimMode,
        kek_id: &str,
        now: i64,
        retention: RetentionSeconds,
    ) -> Result<(), DkimError> {
        let mut connection = self.open(instance_id).await?;
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        require_key_encryption_key(&mut transaction, kek_id).await?;
        sqlx::query("INSERT OR IGNORE INTO dkim_domains (domain) VALUES (?)")
            .bind(domain)
            .execute(&mut *transaction)
            .await?;
        match mode {
            DkimMode::HakuManaged => {
                if !has_selector_in_state(&mut transaction, domain, SelectorState::Active).await? {
                    return Err(DkimError::Conflict(DkimConflict::NoActiveSelector));
                }
            }
            DkimMode::ProviderManaged => {
                demote_active(&mut transaction, domain, now, retention).await?;
            }
        }
        sqlx::query("UPDATE dkim_domains SET mode = ? WHERE domain = ?")
            .bind(mode.as_str())
            .bind(domain)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }
}

async fn read_selectors(
    connection: &mut sqlx::SqliteConnection,
    domain: &str,
) -> Result<Vec<SelectorRecord>, DkimError> {
    let rows = sqlx::query(
        "SELECT name, state, public_key_spki_der, kek_id, created_at, activated_at,
                retired_at, revoked_at, removed_at, remove_dns_after
         FROM dkim_selectors WHERE domain = ? ORDER BY id",
    )
    .bind(domain)
    .fetch_all(connection)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(SelectorRecord {
                name: row.try_get("name")?,
                state: SelectorState::parse(&row.try_get::<String, _>("state")?)?,
                public_key_spki_der: row.try_get("public_key_spki_der")?,
                kek_id: row.try_get("kek_id")?,
                created_at: row.try_get("created_at")?,
                activated_at: row.try_get("activated_at")?,
                retired_at: row.try_get("retired_at")?,
                revoked_at: row.try_get("revoked_at")?,
                removed_at: row.try_get("removed_at")?,
                remove_dns_after: row.try_get("remove_dns_after")?,
            })
        })
        .collect::<Result<Vec<_>, DkimError>>()
}

/// Refuses the change unless every private key the instance holds is sealed with this key.
async fn require_key_encryption_key(
    transaction: &mut Transaction<'_, Sqlite>,
    kek_id: &str,
) -> Result<(), DkimError> {
    if sealed_with_another_key(transaction, kek_id).await? {
        return Err(DkimError::Conflict(DkimConflict::KeyEncryptionKeyMismatch));
    }
    Ok(())
}

/// The one test of whether a key-encryption key matches an instance, for both the guard on each
/// change and the readiness that status reports.
async fn sealed_with_another_key(
    connection: &mut sqlx::SqliteConnection,
    kek_id: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM dkim_selectors WHERE kek_id IS NOT NULL AND kek_id <> ?)",
    )
    .bind(kek_id)
    .fetch_one(connection)
    .await
}

/// Whether the domain has a selector in the given state.
async fn has_selector_in_state(
    transaction: &mut Transaction<'_, Sqlite>,
    domain: &str,
    state: SelectorState,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM dkim_selectors WHERE domain = ? AND state = ?)",
    )
    .bind(domain)
    .bind(state.as_str())
    .fetch_one(&mut **transaction)
    .await
}

/// Whether the domain already has a selector with this name, in any state.
async fn name_is_taken(
    transaction: &mut Transaction<'_, Sqlite>,
    domain: &str,
    name: &str,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM dkim_selectors WHERE domain = ? AND name = ?)",
    )
    .bind(domain)
    .bind(name)
    .fetch_one(&mut **transaction)
    .await
}

async fn selector_state(
    transaction: &mut Transaction<'_, Sqlite>,
    domain: &str,
    name: &str,
) -> Result<SelectorState, DkimError> {
    let text = sqlx::query_scalar::<_, String>(
        "SELECT state FROM dkim_selectors WHERE domain = ? AND name = ?",
    )
    .bind(domain)
    .bind(name)
    .fetch_optional(&mut **transaction)
    .await?
    .ok_or(DkimError::Conflict(DkimConflict::SelectorNotFound))?;
    Ok(SelectorState::parse(&text)?)
}

/// Demotes the domain's active selector to retiring and deletes its private key.
async fn demote_active(
    transaction: &mut Transaction<'_, Sqlite>,
    domain: &str,
    now: i64,
    retention: RetentionSeconds,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE dkim_selectors
         SET state = 'retiring', retired_at = ?, remove_dns_after = ?,
             private_key_nonce = NULL, private_key_ciphertext = NULL, kek_id = NULL
         WHERE domain = ? AND state = 'active'",
    )
    .bind(now)
    .bind(now.saturating_add(retention))
    .bind(domain)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Moves a pending or active selector to revoked, deletes its key and lets its record go at once.
async fn withdraw(
    transaction: &mut Transaction<'_, Sqlite>,
    domain: &str,
    name: &str,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE dkim_selectors
         SET state = 'revoked', revoked_at = ?, remove_dns_after = ?,
             private_key_nonce = NULL, private_key_ciphertext = NULL, kek_id = NULL
         WHERE domain = ? AND name = ?",
    )
    .bind(now)
    .bind(now)
    .bind(domain)
    .bind(name)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}
