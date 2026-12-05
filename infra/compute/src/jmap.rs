//! Edge's JMAP operations: the session, API requests and blob downloads.
//!
//! Edge passes each client request whole, with the client's `Authorization`
//! value in [`MAIL_AUTHORIZATION_HEADER`]. Compute signs the client in with
//! HTTP Basic and the mail account's credentials, then executes the request
//! against that mail account's instance only.

mod methods;

use std::sync::{Arc, LazyLock};

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::Engine;
use haku_contract::{JMAP_ORIGIN_HEADER, MAIL_AUTHORIZATION_HEADER};
use haku_core::email_address::EmailAddress;
use haku_protocol::jmap::{
    Limits,
    email::{part_content, split_blob_id},
    request::parse_request,
    session::Session,
};
use haku_storage::{InstanceId, MailAccountId, MessageObjectKey};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use crate::{Compute, MAIL_PASSWORD_SALT_LENGTH, hash_password, internal_error};

/// The challenge sent with 401, naming the charset RFC 7617 section 2.1 allows.
const BASIC_CHALLENGE: &str = r#"Basic realm="Haku", charset="UTF-8""#;

/// The limits Compute enforces and the session advertises.
pub(crate) const LIMITS: Limits = Limits::DEFAULT;

/// A hash checked when the address has no mail account, so a failed sign-in
/// takes as long whether or not the mail account exists.
static UNKNOWN_MAIL_ACCOUNT_HASH: LazyLock<Option<String>> = LazyLock::new(|| {
    hash_password(
        &SecretString::from("no mail account"),
        &[0; MAIL_PASSWORD_SALT_LENGTH],
    )
    .ok()
});

/// The mail account a request signed in as.
#[derive(Debug)]
struct SignedIn {
    instance_id: InstanceId,
    mail_account_id: MailAccountId,
    address: EmailAddress,
}

pub(crate) async fn session(
    State(compute): State<Arc<Compute>>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    let origin = headers
        .get(JMAP_ORIGIN_HEADER)
        .and_then(|origin| origin.to_str().ok())
        .ok_or_else(|| StatusCode::BAD_REQUEST.into_response())?;
    let session = Session {
        origin,
        username: signed_in.address.as_str(),
        account_id: signed_in.mail_account_id.as_str(),
        limits: &LIMITS,
    };
    Ok(no_store(Json(session.to_json()).into_response()))
}

pub(crate) async fn api(
    State(compute): State<Arc<Compute>>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    // Requiring JSON makes a cross-origin request preflight, so a page on
    // another origin cannot use a browser's remembered Basic credentials.
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media_type| media_type.trim().eq_ignore_ascii_case("application/json"));
    let request = if is_json {
        parse_request(&body, &LIMITS)
    } else {
        Err(haku_protocol::jmap::request::RequestError::NotJson)
    };
    let request = match request {
        Ok(request) => request,
        Err(error) => {
            let mut response = (StatusCode::BAD_REQUEST, Json(error.problem())).into_response();
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/problem+json"),
            );
            return Ok(response);
        }
    };
    let mail = methods::Reader {
        databases: &compute.databases,
        message_storage: &compute.message_storage,
        instance_id: signed_in.instance_id,
        mail_account_id: &signed_in.mail_account_id,
        limits: &LIMITS,
    };
    let session_state = Session {
        origin: "",
        username: signed_in.address.as_str(),
        account_id: signed_in.mail_account_id.as_str(),
        limits: &LIMITS,
    }
    .state();
    let response = methods::execute(&mail, request, session_state).await;
    Ok(no_store(Json(response).into_response()))
}

/// The media type the client wants the blob served as (RFC 8620 section 6.2).
#[derive(Debug, Deserialize)]
pub(crate) struct DownloadQuery {
    #[serde(rename = "type")]
    media_type: Option<String>,
}

pub(crate) async fn download(
    State(compute): State<Arc<Compute>>,
    Path((account_id, blob_id, name)): Path<(String, String, String)>,
    Query(query): Query<DownloadQuery>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    let not_found = || StatusCode::NOT_FOUND.into_response();
    if account_id != signed_in.mail_account_id.as_str() {
        return Err(not_found());
    }
    let (message_blob, part) = split_blob_id(&blob_id);
    let key: MessageObjectKey = message_blob.parse().map_err(|_invalid_key| not_found())?;
    let owned = compute
        .databases
        .mail_account_has_message_object(signed_in.instance_id, &signed_in.mail_account_id, &key)
        .await
        .map_err(|_storage_error| internal_error("cannot look up a blob").into_response())?;
    if !owned {
        return Err(not_found());
    }
    let message = compute
        .message_storage
        .get(signed_in.instance_id, &key)
        .await
        .map_err(|_storage_error| internal_error("cannot read a message object").into_response())?;
    let content = match part {
        Some(part) => part_content(&message, part).ok_or_else(not_found)?,
        None => message,
    };
    let media_type = query
        .media_type
        .as_deref()
        .and_then(|media_type| HeaderValue::from_str(media_type).ok())
        .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
    let mut response = content.into_response();
    let response_headers = response.headers_mut();
    response_headers.insert(header::CONTENT_TYPE, media_type);
    if let Ok(disposition) = HeaderValue::from_str(&attachment_disposition(&name)) {
        response_headers.insert(header::CONTENT_DISPOSITION, disposition);
    }
    // A blob ID always names the same bytes (RFC 8620 section 6).
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, immutable, max-age=31536000"),
    );
    Ok(response)
}

/// A `Content-Disposition` naming the file, with RFC 8187 encoding for any non-ASCII name.
fn attachment_disposition(name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|character| {
            if character.is_ascii_graphic() && character != '"' && character != '\\'
                || character == ' '
            {
                character
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
    }
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn unauthorized() -> Response {
    let mut response = StatusCode::UNAUTHORIZED.into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static(BASIC_CHALLENGE),
    );
    response
}

/// Signs the client in with the Basic credentials Edge passed along.
async fn sign_in(compute: &Compute, headers: &HeaderMap) -> Result<SignedIn, Response> {
    let (address, password) = basic_credentials(headers).ok_or_else(unauthorized)?;
    let instance_id = compute
        .route(address.domain())
        .await
        .map_err(IntoResponse::into_response)?;
    let credential = match instance_id {
        Some(instance_id) => compute
            .databases
            .mail_account_credential(instance_id, &address)
            .await
            .map_err(|_storage_error| {
                internal_error("cannot look up a mail account").into_response()
            })?
            .map(|credential| (instance_id, credential)),
        None => None,
    };
    let hash = credential.as_ref().map_or_else(
        || UNKNOWN_MAIL_ACCOUNT_HASH.clone(),
        |(_, credential)| Some(credential.password_hash.clone()),
    );
    let verified = tokio::task::spawn_blocking(move || {
        hash.is_some_and(|hash| verify_password(&password, &hash))
    })
    .await
    .map_err(|_join_error| internal_error("mail credential check failed").into_response())?;
    match credential {
        Some((instance_id, credential)) if verified => Ok(SignedIn {
            instance_id,
            mail_account_id: credential.id,
            address,
        }),
        Some(_) | None => {
            tracing::info!(domain = address.domain(), "JMAP sign-in failed");
            Err(unauthorized())
        }
    }
}

fn verify_password(password: &SecretString, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.expose_secret().as_bytes(), &hash)
            .is_ok()
    })
}

/// Reads `Basic` credentials (RFC 7617): a mail account address and its password.
fn basic_credentials(headers: &HeaderMap) -> Option<(EmailAddress, SecretString)> {
    let value = headers.get(MAIL_AUTHORIZATION_HEADER)?.to_str().ok()?;
    let (scheme, encoded) = value.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (username, password) = decoded.split_once(':')?;
    let address = username.parse().ok()?;
    Some((address, SecretString::from(password.to_owned())))
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue};
    use haku_contract::MAIL_AUTHORIZATION_HEADER;
    use secrecy::ExposeSecret;

    use super::{attachment_disposition, basic_credentials};

    fn headers(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(MAIL_AUTHORIZATION_HEADER, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn basic_credentials_split_at_the_first_colon() {
        // "someone@example.test:pa:ss"
        let credentials = basic_credentials(&headers("Basic c29tZW9uZUBleGFtcGxlLnRlc3Q6cGE6c3M="));
        let (address, password) = credentials.expect("the credentials are well formed");
        assert_eq!(address.as_str(), "someone@example.test");
        assert_eq!(password.expose_secret(), "pa:ss");
        assert!(basic_credentials(&headers("Bearer abc")).is_none());
        assert!(basic_credentials(&headers("Basic !!!")).is_none());
        assert!(basic_credentials(&HeaderMap::new()).is_none());
    }

    #[test]
    fn disposition_cannot_break_out_of_the_header() {
        let disposition = attachment_disposition("a\"b\r\nc é.txt");
        assert!(disposition.starts_with("attachment; filename=\"a_b__c _.txt\""));
        assert!(disposition.ends_with("filename*=UTF-8''a%22b%0D%0Ac%20%C3%A9.txt"));
    }
}
