//! Edge's mailbox access operations: signing in and reading mailboxes and messages.

use std::sync::Arc;

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use axum::{Json, extract::State, http::StatusCode};
use haku_contract::{
    AuthenticateMailAccountRequest, AuthenticateMailAccountResponse, ListMailboxesRequest,
    ListMailboxesResponse, MailAccountAccess, MailboxContents, MailboxMessage, ReadMailboxRequest,
    ReadMailboxResponse, ReadMessageRequest,
};
use haku_core::email_address::EmailAddress;
use haku_storage::{InstanceId, MailAccountId};
use secrecy::{ExposeSecret, SecretString};

use crate::{Compute, MAX_MAIL_PASSWORD_LENGTH, internal_error_caused_by};

/// Allows a mail account reference, a mailbox name or a credential encoded as JSON.
pub(crate) const ACCESS_BODY_LIMIT: usize = 16 * 1024;

type JsonRequest<T> = Result<Json<T>, axum::extract::rejection::JsonRejection>;

/// Checks the credentials and names the mail account they belong to.
///
/// An unknown address is checked against a stand-in hash, so a wrong
/// address takes as long as a wrong password.
pub(crate) async fn authenticate(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<AuthenticateMailAccountRequest>,
) -> Result<Json<AuthenticateMailAccountResponse>, StatusCode> {
    // JSON rejection details can contain rejected input, including a credential.
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let password_length = request.password.expose_secret().len();
    if !(1..=MAX_MAIL_PASSWORD_LENGTH).contains(&password_length) {
        return Ok(Json(AuthenticateMailAccountResponse { mail_account: None }));
    }
    let candidate = match request.username.parse::<EmailAddress>() {
        Ok(address) => compute.credential(&address).await?,
        Err(_) => None,
    };
    let (password_hash, access) = match candidate {
        Some((hash, access)) => (hash, Some(access)),
        None => (compute.stand_in_password_hash.clone(), None),
    };
    let password = request.password;
    let verified = tokio::task::spawn_blocking(move || verify_password(&password, &password_hash))
        .await
        .map_err(|cause| internal_error_caused_by("mail credential check failed", cause))?;
    Ok(Json(AuthenticateMailAccountResponse {
        mail_account: access.filter(|_| verified),
    }))
}

pub(crate) async fn list_mailboxes(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<ListMailboxesRequest>,
) -> Result<Json<ListMailboxesResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let names = compute
        .databases
        .mailbox_names(instance_id, &mail_account_id)
        .await
        .map_err(|cause| internal_error_caused_by("cannot list mailboxes", cause))?;
    Ok(Json(ListMailboxesResponse { names }))
}

pub(crate) async fn read_mailbox(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<ReadMailboxRequest>,
) -> Result<Json<ReadMailboxResponse>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    if let Some(after) = request.after_change {
        let mut hints = compute.mail_changes.subscribe();
        let log = compute
            .databases
            .change_summary(instance_id, &mail_account_id, Some(after))
            .await
            .map_err(|cause| internal_error_caused_by("cannot read mailbox changes", cause))?;
        if log.0 <= after {
            let _elapsed = tokio::time::timeout(crate::changes::WAIT_TIMEOUT, async {
                loop {
                    match hints.recv().await {
                        Ok(instance) if instance != instance_id => {}
                        Ok(_) | Err(_) => break,
                    }
                }
            })
            .await;
        }
    }
    let contents = compute
        .databases
        .mailbox_contents(instance_id, &mail_account_id, &request.name)
        .await
        .map_err(|cause| internal_error_caused_by("cannot read a mailbox", cause))?;
    Ok(Json(ReadMailboxResponse {
        mailbox: contents.map(|contents| MailboxContents {
            id: contents.id,
            uid_validity: contents.uid_validity,
            uid_next: contents.uid_next,
            change_counter: contents.change_counter,
            messages: contents
                .messages
                .into_iter()
                .map(|entry| MailboxMessage {
                    uid: entry.uid,
                    size: entry.size,
                    received_at: entry.received_at,
                    deleted: entry.deleted,
                    keywords: entry.keywords,
                    envelope: entry.envelope,
                    body_structure: entry.body_structure,
                })
                .collect(),
        }),
    }))
}

/// Returns the stored message as the response body.
pub(crate) async fn read_message(
    State(compute): State<Arc<Compute>>,
    request: JsonRequest<ReadMessageRequest>,
) -> Result<Vec<u8>, StatusCode> {
    let Json(request) = request.map_err(|rejection| rejection.status())?;
    let (instance_id, mail_account_id) = parse_access(&request.mail_account)?;
    let key = compute
        .databases
        .mailbox_message(
            instance_id,
            &mail_account_id,
            &request.mailbox_id,
            request.uid,
        )
        .await
        .map_err(|cause| internal_error_caused_by("cannot look up a message", cause))?
        .ok_or(StatusCode::NOT_FOUND)?;
    compute
        .message_storage
        .get(instance_id, &key)
        .await
        .map_err(|cause| internal_error_caused_by("cannot read a message object", cause))
}

impl Compute {
    /// Finds the mail account an address names, through the registry's route for its domain.
    async fn credential(
        &self,
        address: &EmailAddress,
    ) -> Result<Option<(String, MailAccountAccess)>, StatusCode> {
        let Some(instance_id) = self.route(address.domain()).await? else {
            return Ok(None);
        };
        let credential = self
            .databases
            .mail_account_credential(instance_id, address)
            .await
            .map_err(|cause| internal_error_caused_by("cannot read a mail credential", cause))?;
        Ok(credential.map(|credential| {
            (
                credential.password_hash,
                MailAccountAccess {
                    instance_id: instance_id.to_string(),
                    mail_account_id: credential.id.as_str().to_owned(),
                },
            )
        }))
    }
}

pub(crate) fn parse_access(
    access: &MailAccountAccess,
) -> Result<(InstanceId, MailAccountId), StatusCode> {
    let instance_id = access
        .instance_id
        .parse::<uuid::Uuid>()
        .map_err(|_uuid_error| StatusCode::BAD_REQUEST)?;
    Ok((
        InstanceId::from(instance_id),
        access
            .mail_account_id
            .parse()
            .map_err(|_invalid_id| StatusCode::BAD_REQUEST)?,
    ))
}

/// Checks a password against a stored Argon2id hash; a malformed hash never matches.
pub(crate) fn verify_password(password: &SecretString, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.expose_secret().as_bytes(), &hash)
            .is_ok()
    })
}

#[cfg(test)]
mod tests {
    use secrecy::SecretString;

    use super::verify_password;
    use crate::{MAIL_PASSWORD_SALT_LENGTH, hash_password};

    #[test]
    fn password_matches_only_its_own_hash() -> anyhow::Result<()> {
        let hash = hash_password(
            &SecretString::from("synthetic credential"),
            &[3; MAIL_PASSWORD_SALT_LENGTH],
        )?;
        assert!(verify_password(
            &SecretString::from("synthetic credential"),
            &hash
        ));
        assert!(!verify_password(&SecretString::from("other"), &hash));
        assert!(!verify_password(&SecretString::from("x"), "not a hash"));
        Ok(())
    }
}
