//! Mail persistence and storage adapters.

use std::{fmt, path::PathBuf, time::Duration};

use haku_core::email_address::EmailAddress;
use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
use uuid::Uuid;

/// Registry identity used to select a local instance database.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstanceId(Uuid);

impl From<Uuid> for InstanceId {
    fn from(id: Uuid) -> Self {
        Self(id)
    }
}

impl fmt::Display for InstanceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Local SQLite instance databases rooted in Compute's data directory.
#[derive(Debug)]
pub struct InstanceDatabases {
    directory: PathBuf,
}

/// A mail account write could not be completed.
#[derive(Debug, thiserror::Error)]
#[error("could not write the mail account")]
pub struct CreateMailAccountError(#[from] sqlx::Error);

/// Migrations in schema-version order, starting at version one.
const MIGRATIONS: &[&str] = &[include_str!("../migrations/0001_mail_accounts.sql")];

/// How long provisioning waits for another writer on the same instance file.
const SQLITE_BUSY_TIMEOUT: Duration = Duration::from_secs(10);

impl InstanceDatabases {
    /// Uses an existing directory writable by Compute.
    #[must_use]
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    /// Migrates the instance database and inserts a mail account if it is absent.
    ///
    /// An existing mail account retains its credential and returns false.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or written.
    pub async fn create_mail_account(
        &self,
        instance_id: InstanceId,
        address: &EmailAddress,
        password_hash: &str,
    ) -> Result<bool, CreateMailAccountError> {
        let options = SqliteConnectOptions::new()
            .filename(self.directory.join(format!("{instance_id}.sqlite3")))
            .create_if_missing(true)
            .busy_timeout(SQLITE_BUSY_TIMEOUT);
        let mut connection = SqliteConnection::connect_with(&options).await?;
        // Reserve the write lock before reading the version so two Compute
        // processes cannot both try to apply the same migration.
        let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
        let version = sqlx::query_scalar::<_, i32>("PRAGMA user_version")
            .fetch_one(&mut *transaction)
            .await?;
        let pending = usize::try_from(version)
            .ok()
            .and_then(|version| MIGRATIONS.get(version..))
            .ok_or_else(|| sqlx::Error::Protocol("unsupported instance schema version".into()))?;
        for migration in pending {
            sqlx::raw_sql(*migration).execute(&mut *transaction).await?;
        }
        if !pending.is_empty() {
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "PRAGMA user_version = {}",
                MIGRATIONS.len()
            )))
            .execute(&mut *transaction)
            .await?;
        }
        let result = sqlx::query(
            "INSERT INTO mail_accounts (address, password_hash) VALUES (?, ?)
             ON CONFLICT (address) DO NOTHING",
        )
        .bind(address.as_str())
        .bind(password_hash)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(result.rows_affected() == 1)
    }
}
