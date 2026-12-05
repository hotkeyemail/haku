//! Exercise provisioning against real SQLite files.

use haku_storage::{InstanceDatabases, InstanceId};
use sqlx::SqlitePool;

#[tokio::test]
async fn concurrent_first_writes_migrate_once_and_keep_the_first_credential()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let databases = InstanceDatabases::new(directory.path().to_owned());
    let instance = InstanceId::from(uuid::Uuid::from_u128(1));
    let address = "mail@example.test".parse()?;

    let (first, second) = tokio::join!(
        databases.create_mail_account(instance, &address, "first"),
        databases.create_mail_account(instance, &address, "second"),
    );

    let first = first?;
    assert_ne!(first, second?);
    assert!(
        !databases
            .create_mail_account(instance, &address, "retry")
            .await?
    );

    let file = directory.path().join(format!("{instance}.sqlite3"));
    let database = SqlitePool::connect(&format!("sqlite://{}", file.display())).await?;
    let hashes = sqlx::query_scalar::<_, String>("SELECT password_hash FROM mail_accounts")
        .fetch_all(&database)
        .await?;
    assert_eq!(hashes, [if first { "first" } else { "second" }]);

    let other_instance = InstanceId::from(uuid::Uuid::from_u128(2));
    assert!(
        databases
            .create_mail_account(other_instance, &address, "other")
            .await?
    );
    Ok(())
}
