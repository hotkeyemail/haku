//! The `/set` and `Email/import` request parsing, patching and errors (RFC 8620 §5.3, RFC 8621).

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{
    query::parse_utc_date, request::Arguments, session::MAX_SIZE_MAILBOX_NAME, state::State,
};

/// Maximum length of a JMAP Email keyword in octets (RFC 8621 section 4.1.1).
const MAX_KEYWORD_LENGTH: usize = 255;

/// Maximum length of a Mailbox role name in octets.
const MAX_ROLE_LENGTH: usize = 64;

/// Characters forbidden in Email keywords (RFC 8621 section 4.1.1 / RFC 3501 atom-specials).
const FORBIDDEN_KEYWORD_BYTES: &[u8] = b"(){}%*\"\\]";

/// The arguments of an `Email/set` call (RFC 8620 section 5.3).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SetArguments {
    /// The account the client modifies.
    pub account_id: String,
    /// Required state before applying changes, if given.
    #[serde(default)]
    pub if_in_state: Option<String>,
    /// Objects to create, keyed by client creation ID.
    #[serde(default)]
    pub create: Option<Map<String, Value>>,
    /// Objects to update, keyed by object ID.
    #[serde(default)]
    pub update: Option<Map<String, Value>>,
    /// Object IDs to destroy.
    #[serde(default)]
    pub destroy: Option<Vec<String>>,
}

/// The arguments of a `Mailbox/set` call (RFC 8621 section 2.5).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MailboxSetArguments {
    /// The account the client modifies.
    pub account_id: String,
    /// Required state before applying changes, if given.
    #[serde(default)]
    pub if_in_state: Option<String>,
    /// Mailboxes to create, keyed by client creation ID.
    #[serde(default)]
    pub create: Option<Map<String, Value>>,
    /// Mailboxes to update, keyed by Mailbox ID.
    #[serde(default)]
    pub update: Option<Map<String, Value>>,
    /// Mailbox IDs to destroy.
    #[serde(default)]
    pub destroy: Option<Vec<String>>,
    /// Whether destroying a non-empty Mailbox removes it from its Emails.
    #[serde(default)]
    pub on_destroy_remove_emails: bool,
}

/// The arguments of an `Email/import` call (RFC 8621 section 4.8).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmailImportArguments {
    /// The account the client imports into.
    pub account_id: String,
    /// Required state before importing, if given.
    #[serde(default)]
    pub if_in_state: Option<String>,
    /// Emails to import, keyed by client creation ID.
    pub emails: Map<String, Value>,
}

/// The kind of a `/set` or `/import` per-item error (RFC 8620 §5.3, RFC 8621).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SetErrorKind {
    /// The client does not have permission to perform the action.
    Forbidden,
    /// A value exceeds a server size limit.
    TooLarge,
    /// The ID does not match an existing object.
    NotFound,
    /// A `PatchObject` is malformed or conflicts with another path.
    InvalidPatch,
    /// The object is also being destroyed in this `/set` call.
    WillDestroy,
    /// One or more properties are invalid or missing.
    InvalidProperties,
    /// Another object with the same unique key already exists.
    AlreadyExists,
    /// The Mailbox still contains Emails and `onDestroyRemoveEmails` is false.
    MailboxHasEmail,
    /// The Mailbox still has child Mailboxes not destroyed in this call.
    MailboxHasChild,
    /// The referenced blob does not exist or has expired.
    BlobNotFound,
    /// The imported blob could not be parsed as an RFC 5322 message.
    InvalidEmail,
}

/// An error for one object in a `/set` or `/import` call (RFC 8620 section 5.3).
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetError {
    /// The standard JMAP error type.
    #[serde(rename = "type")]
    pub kind: SetErrorKind,
    /// Human-readable details for the client's developer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Property names that caused an `invalidProperties` error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<Vec<String>>,
}

impl SetError {
    /// Creates a `forbidden` error.
    #[must_use]
    pub fn forbidden(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::Forbidden, description)
    }

    /// Creates a `tooLarge` error.
    #[must_use]
    pub fn too_large(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::TooLarge, description)
    }

    /// Creates a `notFound` error.
    #[must_use]
    pub fn not_found(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::NotFound, description)
    }

    /// Creates an `invalidPatch` error.
    #[must_use]
    pub fn invalid_patch(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::InvalidPatch, description)
    }

    /// Creates a `willDestroy` error.
    #[must_use]
    pub fn will_destroy(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::WillDestroy, description)
    }

    /// Creates an `invalidProperties` error naming the offending properties.
    #[must_use]
    pub fn invalid_properties(
        properties: impl IntoIterator<Item = impl Into<String>>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            kind: SetErrorKind::InvalidProperties,
            description: Some(description.into()),
            properties: Some(properties.into_iter().map(Into::into).collect()),
        }
    }

    /// Creates an `alreadyExists` error.
    #[must_use]
    pub fn already_exists(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::AlreadyExists, description)
    }

    /// Creates a `mailboxHasEmail` error.
    #[must_use]
    pub fn mailbox_has_email(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::MailboxHasEmail, description)
    }

    /// Creates a `mailboxHasChild` error.
    #[must_use]
    pub fn mailbox_has_child(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::MailboxHasChild, description)
    }

    /// Creates a `blobNotFound` error.
    #[must_use]
    pub fn blob_not_found(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::BlobNotFound, description)
    }

    /// Creates an `invalidEmail` error.
    #[must_use]
    pub fn invalid_email(description: impl Into<String>) -> Self {
        Self::described(SetErrorKind::InvalidEmail, description)
    }

    fn described(kind: SetErrorKind, description: impl Into<String>) -> Self {
        Self {
            kind,
            description: Some(description.into()),
            properties: None,
        }
    }
}

impl fmt::Display for SetErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Forbidden => "forbidden",
            Self::TooLarge => "tooLarge",
            Self::NotFound => "notFound",
            Self::InvalidPatch => "invalidPatch",
            Self::WillDestroy => "willDestroy",
            Self::InvalidProperties => "invalidProperties",
            Self::AlreadyExists => "alreadyExists",
            Self::MailboxHasEmail => "mailboxHasEmail",
            Self::MailboxHasChild => "mailboxHasChild",
            Self::BlobNotFound => "blobNotFound",
            Self::InvalidEmail => "invalidEmail",
        };
        formatter.write_str(name)
    }
}

impl fmt::Display for SetError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.kind)?;
        if let Some(description) = &self.description {
            write!(formatter, ": {description}")?;
        }
        Ok(())
    }
}

impl std::error::Error for SetError {}

/// The response payload of a `/set` method call (RFC 8620 section 5.3).
#[derive(Clone, Debug, PartialEq)]
pub struct SetResponse {
    /// The account ID.
    pub account_id: String,
    /// The account state before the call.
    pub old_state: State,
    /// The account state after the call.
    pub new_state: State,
    /// Successfully created objects by creation ID.
    pub created: Map<String, Value>,
    /// Successfully updated objects by ID.
    pub updated: Map<String, Value>,
    /// Successfully destroyed IDs.
    pub destroyed: Vec<String>,
    /// Failed creations by creation ID.
    pub not_created: Map<String, Value>,
    /// Failed updates by ID.
    pub not_updated: Map<String, Value>,
    /// Failed destructions by ID.
    pub not_destroyed: Map<String, Value>,
}

impl SetResponse {
    /// Converts the response into method response arguments.
    #[must_use]
    pub fn into_arguments(self) -> Arguments {
        let mut arguments = Map::new();
        arguments.insert("accountId".into(), self.account_id.into());
        arguments.insert("oldState".into(), self.old_state.to_string().into());
        arguments.insert("newState".into(), self.new_state.to_string().into());
        arguments.insert("created".into(), map_or_null(self.created));
        arguments.insert("updated".into(), map_or_null(self.updated));
        arguments.insert(
            "destroyed".into(),
            if self.destroyed.is_empty() {
                Value::Null
            } else {
                Value::from(self.destroyed)
            },
        );
        arguments.insert("notCreated".into(), map_or_null(self.not_created));
        arguments.insert("notUpdated".into(), map_or_null(self.not_updated));
        arguments.insert("notDestroyed".into(), map_or_null(self.not_destroyed));
        arguments
    }
}

/// The response payload of an `Email/import` call (RFC 8621 section 4.8).
#[derive(Clone, Debug, PartialEq)]
pub struct ImportResponse {
    /// The account ID.
    pub account_id: String,
    /// The account state before the call.
    pub old_state: State,
    /// The account state after the call.
    pub new_state: State,
    /// Successfully imported Emails by creation ID.
    pub created: Map<String, Value>,
    /// Failed imports by creation ID.
    pub not_created: Map<String, Value>,
}

impl ImportResponse {
    /// Converts the response into method response arguments.
    #[must_use]
    pub fn into_arguments(self) -> Arguments {
        let mut arguments = Map::new();
        arguments.insert("accountId".into(), self.account_id.into());
        arguments.insert("oldState".into(), self.old_state.to_string().into());
        arguments.insert("newState".into(), self.new_state.to_string().into());
        arguments.insert("created".into(), map_or_null(self.created));
        arguments.insert("notCreated".into(), map_or_null(self.not_created));
        arguments
    }
}

fn map_or_null(map: Map<String, Value>) -> Value {
    if map.is_empty() {
        Value::Null
    } else {
        Value::Object(map)
    }
}

/// Inserts a [`SetError`] into a `/set` error map.
pub fn insert_set_error(map: &mut Map<String, Value>, id: String, error: &SetError) {
    let serialized = serde_json::to_value(error).unwrap_or_else(|_err| Value::Object(Map::new()));
    map.insert(id, serialized);
}

/// Resolves a `#creationId` reference if present in `created_ids`.
#[must_use]
pub fn resolve_creation_id(id: &str, created_ids: &Map<String, Value>) -> String {
    id.strip_prefix('#')
        .and_then(|creation_id| created_ids.get(creation_id))
        .and_then(Value::as_str)
        .map_or_else(|| id.to_owned(), str::to_owned)
}

/// A validated `Mailbox` creation payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MailboxCreate {
    /// The Mailbox display name.
    pub name: String,
    /// Optional parent Mailbox ID (`None` if omitted, `Some(None)` if explicitly `null`).
    pub parent_id: Option<Option<String>>,
    /// Optional special-use role (`None` if omitted, `Some(None)` if explicitly `null`).
    pub role: Option<Option<String>>,
    /// Sort order (`None` if omitted, defaulting to zero).
    pub sort_order: Option<i64>,
    /// Subscription state (`None` if omitted, defaulting to false).
    pub is_subscribed: Option<bool>,
}

/// A validated `Mailbox` update patch.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct MailboxPatch {
    /// New display name, if patched.
    pub name: Option<String>,
    /// New parent ID (`Some(None)` clears it), if patched.
    pub parent_id: Option<Option<String>>,
    /// New role (`Some(None)` clears it), if patched.
    pub role: Option<Option<String>>,
    /// New sort order, if patched.
    pub sort_order: Option<i64>,
    /// New subscription state, if patched.
    pub is_subscribed: Option<bool>,
}

/// A validated `Email` update patch covering `keywords` and `mailboxIds`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EmailPatch {
    /// Full replacement of `keywords`, if the patch replaced the whole map.
    pub replace_keywords: Option<Vec<String>>,
    /// Individual keywords to add via `keywords/<kw>: true`.
    pub set_keywords: Vec<String>,
    /// Individual keywords to remove via `keywords/<kw>: null`.
    pub clear_keywords: Vec<String>,
    /// Full replacement of `mailboxIds`, if the patch replaced the whole map.
    pub replace_mailboxes: Option<Vec<String>>,
    /// Individual Mailboxes to add via `mailboxIds/<id>: true`.
    pub add_mailboxes: Vec<String>,
    /// Individual Mailboxes to remove via `mailboxIds/<id>: null`.
    pub remove_mailboxes: Vec<String>,
}

/// A validated `Email/import` entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmailImportItem {
    /// The uploaded or existing message blob ID.
    pub blob_id: String,
    /// Target Mailbox IDs (at least one).
    pub mailbox_ids: Vec<String>,
    /// Initial keywords to attach to the Email.
    pub keywords: Vec<String>,
    /// Explicit `receivedAt` timestamp, or `None` to use the server's current time.
    pub received_at: Option<i64>,
}

/// Returns whether a string is a valid JMAP Email keyword (RFC 8621 section 4.1.1).
#[must_use]
pub fn validate_keyword(keyword: &str) -> bool {
    (1..=MAX_KEYWORD_LENGTH).contains(&keyword.len())
        && keyword
            .bytes()
            .all(|byte| (0x21..=0x7e).contains(&byte) && !FORBIDDEN_KEYWORD_BYTES.contains(&byte))
}

/// Validates and parses a `Mailbox/set` creation object.
///
/// # Errors
///
/// Returns a [`SetError`] describing invalid, oversized or server-set properties.
pub fn parse_mailbox_create(value: &Value) -> Result<MailboxCreate, SetError> {
    let Some(object) = value.as_object() else {
        return Err(SetError::invalid_properties(
            Vec::<String>::new(),
            "Mailbox must be a JSON object",
        ));
    };
    let mut name: Option<String> = None;
    let mut parent_id: Option<Option<String>> = None;
    let mut role: Option<Option<String>> = None;
    let mut sort_order: Option<i64> = None;
    let mut is_subscribed: Option<bool> = None;

    for (key, field) in object {
        match key.as_str() {
            "name" => name = Some(parse_mailbox_name(field)?),
            "parentId" => parent_id = Some(parse_optional_id(field, "parentId")?),
            "role" => role = Some(parse_mailbox_role(field)?),
            "sortOrder" => sort_order = Some(parse_sort_order(field, false)?),
            "isSubscribed" => is_subscribed = Some(parse_is_subscribed(field, false)?),
            other => {
                return Err(SetError::invalid_properties(
                    [other],
                    format!("property {other} cannot be set on Mailbox create"),
                ));
            }
        }
    }

    let name = name
        .ok_or_else(|| SetError::invalid_properties(["name"], "Mailbox create requires a name"))?;
    Ok(MailboxCreate {
        name,
        parent_id,
        role,
        sort_order,
        is_subscribed,
    })
}

/// Validates and parses a `Mailbox/set` update `PatchObject`.
///
/// # Errors
///
/// Returns a [`SetError`] for malformed patch paths, conflicts or invalid property values.
pub fn parse_mailbox_patch(value: &Value) -> Result<MailboxPatch, SetError> {
    let entries = parse_patch_object(value)?;
    let mut patch = MailboxPatch::default();
    for (tokens, field) in entries {
        let top = tokens[0].as_str();
        if tokens.len() > 1 {
            return Err(match top {
                "name" | "parentId" | "role" | "sortOrder" | "isSubscribed" => {
                    SetError::invalid_patch(format!("cannot patch inside scalar property {top}"))
                }
                _ => SetError::invalid_properties([top], format!("property {top} cannot be set")),
            });
        }
        match top {
            "name" => patch.name = Some(parse_mailbox_name(field)?),
            "parentId" => patch.parent_id = Some(parse_optional_id(field, "parentId")?),
            "role" => patch.role = Some(parse_mailbox_role(field)?),
            "sortOrder" => patch.sort_order = Some(parse_sort_order(field, true)?),
            "isSubscribed" => patch.is_subscribed = Some(parse_is_subscribed(field, true)?),
            other => {
                return Err(SetError::invalid_properties(
                    [other],
                    format!("property {other} cannot be set"),
                ));
            }
        }
    }
    Ok(patch)
}

/// Validates and parses an `Email/set` update `PatchObject`.
///
/// # Errors
///
/// Returns a [`SetError`] for malformed patch paths, conflicts, immutable properties or invalid values.
pub fn parse_email_patch(value: &Value) -> Result<EmailPatch, SetError> {
    let entries = parse_patch_object(value)?;
    let mut patch = EmailPatch::default();
    for (tokens, field) in entries {
        match tokens.as_slice() {
            [top] if top == "keywords" => {
                patch.replace_keywords = Some(parse_keywords_map(field)?);
            }
            [top, keyword] if top == "keywords" => {
                apply_keyword_patch(&mut patch, keyword, field)?;
            }
            [top] if top == "mailboxIds" => {
                patch.replace_mailboxes = Some(parse_mailbox_ids_map(field, true)?);
            }
            [top, mailbox_id] if top == "mailboxIds" => {
                apply_mailbox_patch(&mut patch, mailbox_id, field)?;
            }
            [top, ..] if top == "keywords" || top == "mailboxIds" => {
                return Err(SetError::invalid_patch("patch path goes past a map entry"));
            }
            [other, ..] => {
                return Err(SetError::invalid_properties(
                    [other.as_str()],
                    format!("property {other} cannot be modified on Email"),
                ));
            }
            [] => {
                return Err(SetError::invalid_patch("empty patch path"));
            }
        }
    }
    Ok(patch)
}

/// Validates and parses one `Email/import` entry.
///
/// # Errors
///
/// Returns a [`SetError`] if required fields are missing or invalid.
pub fn parse_email_import(value: &Value) -> Result<EmailImportItem, SetError> {
    let Some(object) = value.as_object() else {
        return Err(SetError::invalid_properties(
            Vec::<String>::new(),
            "Email import entry must be a JSON object",
        ));
    };
    let mut blob_id: Option<String> = None;
    let mut mailbox_ids: Option<Vec<String>> = None;
    let mut keywords: Vec<String> = Vec::new();
    let mut received_at: Option<i64> = None;

    for (key, field) in object {
        match key.as_str() {
            "blobId" => {
                let id = field.as_str().filter(|id| !id.is_empty()).ok_or_else(|| {
                    SetError::invalid_properties(["blobId"], "blobId must be a non-empty string")
                })?;
                blob_id = Some(id.to_owned());
            }
            "mailboxIds" => {
                mailbox_ids = Some(parse_mailbox_ids_map(field, false)?);
            }
            "keywords" => {
                if !field.is_null() {
                    keywords = parse_keywords_map(field)?;
                }
            }
            "receivedAt" => {
                if !field.is_null() {
                    let text = field.as_str().ok_or_else(|| {
                        SetError::invalid_properties(["receivedAt"], "receivedAt must be a UTCDate")
                    })?;
                    let timestamp = parse_utc_date(text).map_err(|_invalid| {
                        SetError::invalid_properties(["receivedAt"], "receivedAt must be a UTCDate")
                    })?;
                    received_at = Some(timestamp);
                }
            }
            other => {
                return Err(SetError::invalid_properties(
                    [other],
                    format!("unknown property {other} in Email/import"),
                ));
            }
        }
    }

    let blob_id = blob_id
        .ok_or_else(|| SetError::invalid_properties(["blobId"], "Email/import requires blobId"))?;
    let mailbox_ids = mailbox_ids.ok_or_else(|| {
        SetError::invalid_properties(["mailboxIds"], "Email/import requires mailboxIds")
    })?;
    Ok(EmailImportItem {
        blob_id,
        mailbox_ids,
        keywords,
        received_at,
    })
}

fn apply_keyword_patch(
    patch: &mut EmailPatch,
    keyword: &str,
    field: &Value,
) -> Result<(), SetError> {
    if !validate_keyword(keyword) {
        return Err(SetError::invalid_properties(
            ["keywords"],
            "invalid Email keyword",
        ));
    }
    match field {
        Value::Bool(true) => patch.set_keywords.push(keyword.to_owned()),
        Value::Null => patch.clear_keywords.push(keyword.to_owned()),
        Value::Bool(false)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_) => {
            return Err(SetError::invalid_properties(
                ["keywords"],
                "keyword patch values must be true or null",
            ));
        }
    }
    Ok(())
}

fn apply_mailbox_patch(
    patch: &mut EmailPatch,
    mailbox_id: &str,
    field: &Value,
) -> Result<(), SetError> {
    if mailbox_id.is_empty() {
        return Err(SetError::invalid_properties(
            ["mailboxIds"],
            "mailbox ID must not be empty",
        ));
    }
    match field {
        Value::Bool(true) => patch.add_mailboxes.push(mailbox_id.to_owned()),
        Value::Null => patch.remove_mailboxes.push(mailbox_id.to_owned()),
        Value::Bool(false)
        | Value::Number(_)
        | Value::String(_)
        | Value::Array(_)
        | Value::Object(_) => {
            return Err(SetError::invalid_properties(
                ["mailboxIds"],
                "mailboxIds patch values must be true or null",
            ));
        }
    }
    Ok(())
}

fn parse_mailbox_name(field: &Value) -> Result<String, SetError> {
    let Some(name) = field.as_str() else {
        return Err(SetError::invalid_properties(
            ["name"],
            "Mailbox name must be a string",
        ));
    };
    if name.is_empty() {
        return Err(SetError::invalid_properties(
            ["name"],
            "Mailbox name must not be empty",
        ));
    }
    if name.len() > MAX_SIZE_MAILBOX_NAME as usize {
        return Err(SetError::too_large(
            "Mailbox name exceeds maxSizeMailboxName",
        ));
    }
    if name.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return Err(SetError::invalid_properties(
            ["name"],
            "Mailbox name must not contain control characters",
        ));
    }
    Ok(name.to_owned())
}

fn parse_optional_id(field: &Value, property: &str) -> Result<Option<String>, SetError> {
    match field {
        Value::Null => Ok(None),
        Value::String(id) if !id.is_empty() => Ok(Some(id.clone())),
        Value::String(_)
        | Value::Bool(_)
        | Value::Number(_)
        | Value::Array(_)
        | Value::Object(_) => Err(SetError::invalid_properties(
            [property],
            format!("{property} must be a non-empty ID string or null"),
        )),
    }
}

fn parse_mailbox_role(field: &Value) -> Result<Option<String>, SetError> {
    match field {
        Value::Null => Ok(None),
        Value::String(role)
            if (1..=MAX_ROLE_LENGTH).contains(&role.len())
                && role.bytes().all(|byte| {
                    byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                }) =>
        {
            Ok(Some(role.clone()))
        }
        Value::String(_)
        | Value::Bool(_)
        | Value::Number(_)
        | Value::Array(_)
        | Value::Object(_) => Err(SetError::invalid_properties(
            ["role"],
            "Mailbox role must be null or lowercase ASCII",
        )),
    }
}

fn parse_sort_order(field: &Value, allow_null_default: bool) -> Result<i64, SetError> {
    if allow_null_default && field.is_null() {
        return Ok(0);
    }
    field
        .as_u64()
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(|| {
            SetError::invalid_properties(["sortOrder"], "sortOrder must be an UnsignedInt")
        })
}

fn parse_is_subscribed(field: &Value, allow_null_default: bool) -> Result<bool, SetError> {
    if allow_null_default && field.is_null() {
        return Ok(false);
    }
    field.as_bool().ok_or_else(|| {
        SetError::invalid_properties(["isSubscribed"], "isSubscribed must be a boolean")
    })
}

/// Parses a full replacement map of Email keywords.
///
/// # Errors
///
/// Refuses invalid keyword names or values other than true.
pub fn parse_keywords_map(field: &Value) -> Result<Vec<String>, SetError> {
    let Some(map) = field.as_object() else {
        return Err(SetError::invalid_properties(
            ["keywords"],
            "keywords must be a JSON object",
        ));
    };
    let mut keywords: Vec<String> = Vec::with_capacity(map.len());
    for (keyword, value) in map {
        if !validate_keyword(keyword) || value.as_bool() != Some(true) {
            return Err(SetError::invalid_properties(
                ["keywords"],
                "keywords entries must map valid keywords to true",
            ));
        }
        if !keywords
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(keyword))
        {
            keywords.push(keyword.clone());
        }
    }
    Ok(keywords)
}

/// Parses the mailbox membership map of an Email.
///
/// # Errors
///
/// Refuses unknown value shapes and an empty membership on creation.
pub fn parse_mailbox_ids_map(field: &Value, is_patch: bool) -> Result<Vec<String>, SetError> {
    let Some(map) = field.as_object() else {
        return Err(SetError::invalid_properties(
            ["mailboxIds"],
            "mailboxIds must be a JSON object",
        ));
    };
    if map.is_empty() {
        let description = if is_patch {
            "Email must belong to at least one Mailbox"
        } else {
            "mailboxIds must contain at least one Mailbox"
        };
        return Err(SetError::invalid_properties(["mailboxIds"], description));
    }
    let mut ids = Vec::with_capacity(map.len());
    for (id, value) in map {
        if id.is_empty() || value.as_bool() != Some(true) {
            return Err(SetError::invalid_properties(
                ["mailboxIds"],
                "mailboxIds entries must map Mailbox IDs to true",
            ));
        }
        ids.push(id.clone());
    }
    Ok(ids)
}

fn parse_patch_object(value: &Value) -> Result<Vec<(Vec<String>, &Value)>, SetError> {
    let Some(map) = value.as_object() else {
        return Err(SetError::invalid_patch("PatchObject must be a JSON object"));
    };
    let mut parsed = Vec::with_capacity(map.len());
    for (path, field) in map {
        let tokens = parse_patch_path(path)?;
        parsed.push((tokens, field));
    }
    for (index, (left, _)) in parsed.iter().enumerate() {
        for (other_index, (right, _)) in parsed.iter().enumerate() {
            if index != other_index && left.len() < right.len() && right[..left.len()] == left[..] {
                return Err(SetError::invalid_patch(
                    "PatchObject must not contain prefix-overlapping paths",
                ));
            }
        }
    }
    Ok(parsed)
}

/// Parses a JMAP `PatchObject` path (RFC 6901 pointer without a leading slash).
fn parse_patch_path(path: &str) -> Result<Vec<String>, SetError> {
    if path.is_empty() {
        return Err(SetError::invalid_patch("empty patch path"));
    }
    path.split('/')
        .map(|segment| {
            let mut decoded = String::with_capacity(segment.len());
            let mut chars = segment.chars();
            while let Some(character) = chars.next() {
                if character == '~' {
                    match chars.next() {
                        Some('0') => decoded.push('~'),
                        Some('1') => decoded.push('/'),
                        Some(_) | None => {
                            return Err(SetError::invalid_patch("invalid ~ escape in patch path"));
                        }
                    }
                } else {
                    decoded.push(character);
                }
            }
            Ok(decoded)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        SetErrorKind, parse_email_import, parse_email_patch, parse_mailbox_create,
        parse_mailbox_patch, resolve_creation_id, validate_keyword,
    };

    #[test]
    fn keyword_validation_follows_rfc_8621() {
        assert!(validate_keyword("$seen"));
        assert!(validate_keyword("$flagged"));
        assert!(validate_keyword("custom/tag_1"));
        assert!(!validate_keyword(""));
        assert!(!validate_keyword(&"a".repeat(256)));
        for bad in [
            "has space",
            "a\"b",
            "a\\b",
            "a*b",
            "a%b",
            "a(b)",
            "a{b}",
            "a]b",
            "é",
        ] {
            assert!(!validate_keyword(bad), "{bad} should be rejected");
        }
    }

    #[test]
    fn email_patch_supports_full_and_pointer_updates_and_rejects_conflicts()
    -> Result<(), Box<dyn std::error::Error>> {
        let patch = parse_email_patch(&json!({
            "keywords/$seen": true,
            "keywords/$flagged": null,
            "mailboxIds/m1": null,
            "mailboxIds/m2": true,
        }))?;
        assert_eq!(patch.set_keywords, ["$seen"]);
        assert_eq!(patch.clear_keywords, ["$flagged"]);
        assert_eq!(patch.add_mailboxes, ["m2"]);
        assert_eq!(patch.remove_mailboxes, ["m1"]);

        let escaped = parse_email_patch(&json!({
            "keywords/a~1b~0c": true,
        }))?;
        assert_eq!(escaped.set_keywords, ["a/b~c"]);

        let conflict = parse_email_patch(&json!({
            "keywords": {"$seen": true},
            "keywords/$flagged": true,
        }));
        assert_eq!(
            conflict.map_err(|e| e.kind),
            Err(SetErrorKind::InvalidPatch)
        );

        let empty_mailboxes = parse_email_patch(&json!({ "mailboxIds": {} }));
        assert_eq!(
            empty_mailboxes.map_err(|e| e.kind),
            Err(SetErrorKind::InvalidProperties)
        );

        let immutable = parse_email_patch(&json!({ "subject": "New" }));
        assert_eq!(
            immutable.map_err(|e| e.kind),
            Err(SetErrorKind::InvalidProperties)
        );
        Ok(())
    }

    #[test]
    fn mailbox_create_and_patch_validate_properties_and_limits()
    -> Result<(), Box<dyn std::error::Error>> {
        let created = parse_mailbox_create(&json!({ "name": "Archive" }))?;
        assert_eq!(created.name, "Archive");
        assert_eq!(created.parent_id, None);
        assert_eq!(created.is_subscribed, None);

        let too_long = parse_mailbox_create(&json!({ "name": "a".repeat(256) }));
        assert_eq!(too_long.map_err(|e| e.kind), Err(SetErrorKind::TooLarge));

        let bad_role = parse_mailbox_create(&json!({ "name": "Sent", "role": "Sent" }));
        assert_eq!(
            bad_role.map_err(|e| e.kind),
            Err(SetErrorKind::InvalidProperties)
        );

        let patch = parse_mailbox_patch(&json!({
            "parentId": null,
            "sortOrder": 5,
            "isSubscribed": true,
        }))?;
        assert_eq!(patch.parent_id, Some(None));
        assert_eq!(patch.sort_order, Some(5));
        assert_eq!(patch.is_subscribed, Some(true));
        Ok(())
    }

    #[test]
    fn email_import_parses_dates_keywords_and_creation_ids()
    -> Result<(), Box<dyn std::error::Error>> {
        let item = parse_email_import(&json!({
            "blobId": "abc",
            "mailboxIds": { "#m1": true },
            "keywords": { "$seen": true },
            "receivedAt": "2023-11-14T22:13:20Z"
        }))?;
        assert_eq!(item.blob_id, "abc");
        assert_eq!(item.mailbox_ids, ["#m1"]);
        assert_eq!(item.keywords, ["$seen"]);
        assert_eq!(item.received_at, Some(1_700_000_000));

        let mut created = serde_json::Map::new();
        created.insert("m1".into(), json!("real-uuid"));
        assert_eq!(resolve_creation_id("#m1", &created), "real-uuid");
        assert_eq!(resolve_creation_id("m2", &created), "m2");
        Ok(())
    }
}
