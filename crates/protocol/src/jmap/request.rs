//! The request and response envelope, result references and errors (RFC 8620 section 3).

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Limits, SUPPORTED_CAPABILITIES};

/// Arguments of a method call or response: a JSON object.
pub type Arguments = Map<String, Value>;

/// A method call or response: name, arguments and the client's call ID (RFC 8620 section 3.2).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    from = "(String, Arguments, String)",
    into = "(String, Arguments, String)"
)]
pub struct Invocation {
    /// The method name, such as `Mailbox/get`, or `error` in a response.
    pub name: String,
    /// The named arguments.
    pub arguments: Arguments,
    /// The client's ID that ties a response to its call.
    pub call_id: String,
}

impl From<(String, Arguments, String)> for Invocation {
    fn from((name, arguments, call_id): (String, Arguments, String)) -> Self {
        Self {
            name,
            arguments,
            call_id,
        }
    }
}

impl From<Invocation> for (String, Arguments, String) {
    fn from(invocation: Invocation) -> Self {
        (invocation.name, invocation.arguments, invocation.call_id)
    }
}

/// A JMAP API request (RFC 8620 section 3.3).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    /// The capabilities the client uses.
    pub using: Vec<String>,
    /// The method calls, processed in order.
    pub method_calls: Vec<Invocation>,
    /// Creation IDs from earlier requests, echoed in the response.
    #[serde(default)]
    pub created_ids: Option<Map<String, Value>>,
}

impl Request {
    /// Returns whether the client listed the capability in `using`.
    #[must_use]
    pub fn uses(&self, capability: &str) -> bool {
        self.using.iter().any(|used| used == capability)
    }
}

/// A JMAP API response (RFC 8620 section 3.4).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// The responses, in the order the calls were processed.
    pub method_responses: Vec<Invocation>,
    /// Creation IDs, present when the request had them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_ids: Option<Map<String, Value>>,
    /// The session state, so the client knows when to refetch the session.
    pub session_state: String,
}

/// A request rejected as a whole (RFC 8620 section 3.6.1).
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum RequestError {
    /// The client used a capability the server does not support.
    #[error("the server does not support the capability {0}")]
    UnknownCapability(String),
    /// The body is not JSON.
    #[error("the request is not JSON")]
    NotJson,
    /// The body is JSON but not a JMAP request.
    #[error("the request is not a JMAP request object")]
    NotRequest,
    /// The request exceeds the named limit from the session.
    #[error("the request exceeds the server's {0} limit")]
    Limit(&'static str),
}

impl RequestError {
    /// The problem details (RFC 7807) to return with HTTP status 400.
    #[must_use]
    pub fn problem(&self) -> Value {
        let (kind, limit) = match self {
            Self::UnknownCapability(_) => ("unknownCapability", None),
            Self::NotJson => ("notJSON", None),
            Self::NotRequest => ("notRequest", None),
            Self::Limit(limit) => ("limit", Some(*limit)),
        };
        let mut problem = Map::new();
        problem.insert(
            "type".into(),
            format!("urn:ietf:params:jmap:error:{kind}").into(),
        );
        problem.insert("status".into(), 400.into());
        problem.insert("detail".into(), self.to_string().into());
        if let Some(limit) = limit {
            problem.insert("limit".into(), limit.into());
        }
        problem.into()
    }
}

/// Parses a request body and checks it against the limits and supported capabilities.
///
/// # Errors
///
/// Returns the request-level error RFC 8620 section 3.6.1 names for the problem.
pub fn parse_request(body: &[u8], limits: &Limits) -> Result<Request, RequestError> {
    if u64::try_from(body.len()).map_or(true, |size| size > limits.max_size_request) {
        return Err(RequestError::Limit("maxSizeRequest"));
    }
    let value: Value = serde_json::from_slice(body).map_err(|_json_error| RequestError::NotJson)?;
    let request: Request =
        serde_json::from_value(value).map_err(|_shape_error| RequestError::NotRequest)?;
    if request.method_calls.len() > limits.max_calls_in_request {
        return Err(RequestError::Limit("maxCallsInRequest"));
    }
    if let Some(unknown) = request
        .using
        .iter()
        .find(|capability| !SUPPORTED_CAPABILITIES.contains(&capability.as_str()))
    {
        return Err(RequestError::UnknownCapability(unknown.clone()));
    }
    Ok(request)
}

/// The kind of a method-level error (RFC 8620 sections 3.6.2 and 5, RFC 8621).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MethodErrorKind {
    /// The server failed while processing the call.
    ServerFail,
    /// A temporary dependency failure prevented any changes.
    ServerUnavailable,
    /// The server could not determine whether its changes committed.
    ServerPartialFail,
    /// The method is not known, or its capability is not in `using`.
    UnknownMethod,
    /// An argument is missing, of the wrong type or otherwise invalid.
    InvalidArguments,
    /// A result reference could not be resolved.
    InvalidResultReference,
    /// The account ID is not one the client may use.
    AccountNotFound,
    /// The call asked for more than a server limit allows.
    RequestTooLarge,
    /// The server cannot list changes since the given state.
    CannotCalculateChanges,
    /// The query has more changes than the client requested.
    TooManyChanges,
    /// The query used a filter the server does not support.
    UnsupportedFilter,
    /// The query used a sort the server does not support.
    UnsupportedSort,
    /// The query's anchor is not in the results.
    AnchorNotFound,
    /// A `/set` or `/import` `ifInState` did not match the server's current state.
    StateMismatch,
}

impl MethodErrorKind {
    /// The `type` value of the error response.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ServerFail => "serverFail",
            Self::ServerUnavailable => "serverUnavailable",
            Self::ServerPartialFail => "serverPartialFail",
            Self::UnknownMethod => "unknownMethod",
            Self::InvalidArguments => "invalidArguments",
            Self::InvalidResultReference => "invalidResultReference",
            Self::AccountNotFound => "accountNotFound",
            Self::RequestTooLarge => "requestTooLarge",
            Self::CannotCalculateChanges => "cannotCalculateChanges",
            Self::TooManyChanges => "tooManyChanges",
            Self::UnsupportedFilter => "unsupportedFilter",
            Self::UnsupportedSort => "unsupportedSort",
            Self::AnchorNotFound => "anchorNotFound",
            Self::StateMismatch => "stateMismatch",
        }
    }
}

/// A method call that failed; its response is an `error` invocation (RFC 8620 section 3.6.2).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MethodError {
    kind: MethodErrorKind,
    description: Option<String>,
}

impl MethodError {
    /// An error of this kind without a description.
    #[must_use]
    pub fn new(kind: MethodErrorKind) -> Self {
        Self {
            kind,
            description: None,
        }
    }

    /// An error of this kind with a description for the client's developer.
    #[must_use]
    pub fn described(kind: MethodErrorKind, description: impl Into<String>) -> Self {
        Self {
            kind,
            description: Some(description.into()),
        }
    }

    /// An `invalidArguments` error naming the problem.
    #[must_use]
    pub fn invalid_arguments(description: impl Into<String>) -> Self {
        Self::described(MethodErrorKind::InvalidArguments, description)
    }

    /// The kind of error.
    #[must_use]
    pub fn kind(&self) -> MethodErrorKind {
        self.kind
    }

    /// The `error` response to the call with this ID.
    #[must_use]
    pub fn into_invocation(self, call_id: String) -> Invocation {
        let mut arguments = Map::new();
        arguments.insert("type".into(), self.kind.as_str().into());
        if let Some(description) = self.description {
            arguments.insert("description".into(), description.into());
        }
        Invocation {
            name: "error".into(),
            arguments,
            call_id,
        }
    }
}

impl std::error::Error for MethodError {}

impl fmt::Display for MethodError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.kind.as_str())?;
        if let Some(description) = &self.description {
            write!(formatter, ": {description}")?;
        }
        Ok(())
    }
}

/// Decodes a call's arguments into a typed value, reporting a mismatch as `invalidArguments`.
///
/// # Errors
///
/// Returns `invalidArguments` with serde's description of the mismatch.
pub fn decode_arguments<T: serde::de::DeserializeOwned>(
    arguments: Arguments,
) -> Result<T, MethodError> {
    serde_json::from_value(Value::Object(arguments))
        .map_err(|error| MethodError::invalid_arguments(error.to_string()))
}

/// A reference to an earlier call's result (RFC 8620 section 3.7).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResultReference {
    result_of: String,
    name: String,
    path: String,
}

/// Replaces each `#name` argument with the value its result reference points to.
///
/// `responses` are the responses already produced for this request.
///
/// # Errors
///
/// Returns `invalidArguments` if an argument appears both with and without
/// `#`, and `invalidResultReference` if a reference is malformed or points
/// to no value (RFC 8620 section 3.7).
pub fn resolve_references(
    arguments: Arguments,
    responses: &[Invocation],
) -> Result<Arguments, MethodError> {
    let mut resolved = Map::new();
    for (key, value) in &arguments {
        let Some(name) = key.strip_prefix('#') else {
            continue;
        };
        if arguments.contains_key(name) {
            return Err(MethodError::invalid_arguments(format!(
                "{name} is given both directly and as a result reference"
            )));
        }
        let reference: ResultReference = serde_json::from_value(value.clone())
            .map_err(|_shape_error| invalid_reference("malformed result reference"))?;
        resolved.insert(name.to_owned(), evaluate_reference(&reference, responses)?);
    }
    for (key, value) in arguments {
        if !key.starts_with('#') {
            resolved.insert(key, value);
        }
    }
    Ok(resolved)
}

fn evaluate_reference(
    reference: &ResultReference,
    responses: &[Invocation],
) -> Result<Value, MethodError> {
    let response = responses
        .iter()
        .find(|response| response.call_id == reference.result_of)
        .ok_or_else(|| invalid_reference("no response with that call ID"))?;
    if response.name != reference.name {
        return Err(invalid_reference("the response has a different name"));
    }
    let tokens = pointer_tokens(&reference.path)
        .ok_or_else(|| invalid_reference("malformed JSON pointer"))?;
    evaluate_pointer(&Value::Object(response.arguments.clone()), &tokens)
        .ok_or_else(|| invalid_reference("the path does not point to a value"))
}

fn invalid_reference(description: &str) -> MethodError {
    MethodError::described(MethodErrorKind::InvalidResultReference, description)
}

/// Splits a JSON pointer (RFC 6901) into unescaped reference tokens.
fn pointer_tokens(path: &str) -> Option<Vec<String>> {
    if path.is_empty() {
        return Some(Vec::new());
    }
    path.strip_prefix('/')?
        .split('/')
        .map(|token| {
            let mut unescaped = String::with_capacity(token.len());
            let mut characters = token.chars();
            while let Some(character) = characters.next() {
                if character == '~' {
                    match characters.next() {
                        Some('0') => unescaped.push('~'),
                        Some('1') => unescaped.push('/'),
                        Some(_) | None => return None,
                    }
                } else {
                    unescaped.push(character);
                }
            }
            Some(unescaped)
        })
        .collect()
}

/// Evaluates a pointer, where `*` maps the rest of the path over an array
/// and flattens arrays it collects (RFC 8620 section 3.7).
fn evaluate_pointer(value: &Value, tokens: &[String]) -> Option<Value> {
    let Some((token, rest)) = tokens.split_first() else {
        return Some(value.clone());
    };
    match value {
        Value::Array(items) if token == "*" => {
            let mut collected = Vec::new();
            for item in items {
                match evaluate_pointer(item, rest)? {
                    Value::Array(inner) => collected.extend(inner),
                    other @ (Value::Null
                    | Value::Bool(_)
                    | Value::Number(_)
                    | Value::String(_)
                    | Value::Object(_)) => collected.push(other),
                }
            }
            Some(Value::Array(collected))
        }
        Value::Array(items) => {
            let canonical = token == "0" || !token.starts_with('0');
            let index: usize = token
                .parse()
                .ok()
                .filter(|_| canonical && token.bytes().all(|byte| byte.is_ascii_digit()))?;
            evaluate_pointer(items.get(index)?, rest)
        }
        Value::Object(map) => evaluate_pointer(map.get(token)?, rest),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Invocation, MethodErrorKind, RequestError, parse_request, resolve_references};
    use crate::jmap::Limits;

    fn arguments(value: Value) -> super::Arguments {
        let Value::Object(map) = value else {
            return super::Arguments::new();
        };
        map
    }

    #[test]
    fn request_needs_json_of_the_right_shape() {
        let limits = Limits::DEFAULT;
        assert_eq!(parse_request(b"{", &limits), Err(RequestError::NotJson));
        assert_eq!(
            parse_request(br#"{"using": []}"#, &limits),
            Err(RequestError::NotRequest)
        );
        assert_eq!(
            parse_request(
                br#"{"using": [], "methodCalls": [["a", [], "c"]]}"#,
                &limits
            ),
            Err(RequestError::NotRequest)
        );
    }

    #[test]
    fn request_rejects_unknown_capabilities_and_limits() {
        let limits = Limits {
            max_calls_in_request: 1,
            ..Limits::DEFAULT
        };
        let unknown = br#"{"using": ["urn:ietf:params:jmap:vacationresponse"], "methodCalls": []}"#;
        assert_eq!(
            parse_request(unknown, &limits),
            Err(RequestError::UnknownCapability(
                "urn:ietf:params:jmap:vacationresponse".into()
            ))
        );
        let two_calls = br#"{"using": [], "methodCalls": [["a", {}, "1"], ["b", {}, "2"]]}"#;
        assert_eq!(
            parse_request(two_calls, &limits),
            Err(RequestError::Limit("maxCallsInRequest"))
        );
        let small = Limits {
            max_size_request: 4,
            ..Limits::DEFAULT
        };
        assert_eq!(
            parse_request(b"{ }  ", &small),
            Err(RequestError::Limit("maxSizeRequest"))
        );
        assert_eq!(
            RequestError::Limit("maxCallsInRequest").problem()["limit"],
            "maxCallsInRequest"
        );
    }

    #[test]
    fn request_keeps_calls_in_order() -> Result<(), RequestError> {
        let request = parse_request(
            br#"{"using": ["urn:ietf:params:jmap:core"],
                 "methodCalls": [["Core/echo", {"a": 1}, "first"], ["Core/echo", {}, "second"]]}"#,
            &Limits::DEFAULT,
        )?;
        let ids: Vec<_> = request
            .method_calls
            .iter()
            .map(|call| &call.call_id)
            .collect();
        assert_eq!(ids, ["first", "second"]);
        assert!(request.uses("urn:ietf:params:jmap:core"));
        assert!(!request.uses("urn:ietf:params:jmap:mail"));
        Ok(())
    }

    fn query_response() -> Invocation {
        Invocation {
            name: "Email/query".into(),
            arguments: arguments(json!({"ids": ["a", "b"]})),
            call_id: "t0".into(),
        }
    }

    #[test]
    fn reference_resolves_to_an_earlier_result() -> Result<(), super::MethodError> {
        let resolved = resolve_references(
            arguments(json!({
                "accountId": "x",
                "#ids": {"resultOf": "t0", "name": "Email/query", "path": "/ids"}
            })),
            &[query_response()],
        )?;
        assert_eq!(
            Value::Object(resolved),
            json!({"accountId": "x", "ids": ["a", "b"]})
        );
        Ok(())
    }

    #[test]
    fn wildcard_flattens_arrays_it_collects() -> Result<(), super::MethodError> {
        let threads = Invocation {
            name: "Thread/get".into(),
            arguments: arguments(json!({"list": [
                {"id": "t1", "emailIds": ["a", "b"]},
                {"id": "t2", "emailIds": ["c"]}
            ]})),
            call_id: "t1".into(),
        };
        let resolved = resolve_references(
            arguments(json!({
                "#ids": {"resultOf": "t1", "name": "Thread/get", "path": "/list/*/emailIds"}
            })),
            &[threads],
        )?;
        assert_eq!(resolved["ids"], json!(["a", "b", "c"]));
        Ok(())
    }

    #[test]
    fn reference_errors_name_the_problem() {
        let reference = |result_of: &str, name: &str, path: &str| {
            resolve_references(
                arguments(json!({"#ids": {"resultOf": result_of, "name": name, "path": path}})),
                &[query_response()],
            )
            .map_err(|error| error.kind())
        };
        let invalid = Err(MethodErrorKind::InvalidResultReference);
        assert_eq!(reference("missing", "Email/query", "/ids"), invalid);
        assert_eq!(reference("t0", "Email/get", "/ids"), invalid);
        assert_eq!(reference("t0", "Email/query", "/nothing"), invalid);
        assert_eq!(reference("t0", "Email/query", "/ids/01"), invalid);
        assert_eq!(reference("t0", "Email/query", "ids"), invalid);
        assert!(reference("t0", "Email/query", "/ids/1").is_ok());
        assert_eq!(
            resolve_references(
                arguments(json!({"ids": [], "#ids": {"resultOf": "t0", "name": "Email/query", "path": "/ids"}})),
                &[query_response()],
            )
            .map_err(|error| error.kind()),
            Err(MethodErrorKind::InvalidArguments)
        );
    }

    #[test]
    fn error_invocation_carries_type_and_call_id() {
        let invocation = super::MethodError::described(MethodErrorKind::UnknownMethod, "nope")
            .into_invocation("c1".into());
        assert_eq!(
            serde_json::to_value(invocation).ok(),
            Some(json!(["error", {"type": "unknownMethod", "description": "nope"}, "c1"]))
        );
    }
}
