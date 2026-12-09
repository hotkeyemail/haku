//! JMAP over HTTP: Edge passes each request whole to Compute and relays the answer.
//!
//! Edge reads the sign-in name for rate limiting; Compute verifies the
//! credentials and executes the request. Edge adds the CORS headers that let
//! a web client on another origin call the API ([ADR 0012]).
//!
//! [ADR 0012]: ../../../docs/adr/0012-jmap-cors-allows-any-origin.md

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use haku_contract::{
    JMAP_API_PATH, JMAP_BASIC_CHALLENGE, JMAP_DOWNLOAD_PATH, JMAP_EVENT_SOURCE_PATH,
    JMAP_SESSION_PATH, JMAP_UPLOAD_PATH,
};
use haku_protocol::jmap::{
    Limits,
    session::{API_PATH, DOWNLOAD_PATH, EVENT_SOURCE_PATH, UPLOAD_PATH, WELL_KNOWN_PATH},
};

use crate::{compute::Compute, sign_in::SignInLimits};

/// Response headers relayed from Compute to the client.
const RELAYED_HEADERS: [HeaderName; 4] = [
    header::CONTENT_TYPE,
    header::CONTENT_DISPOSITION,
    header::CACHE_CONTROL,
    header::WWW_AUTHENTICATE,
];

/// How long a browser may reuse a preflight answer, in seconds.
const PREFLIGHT_MAX_AGE: &str = "600";

/// The state each JMAP route needs.
#[derive(Clone, Debug)]
struct Jmap {
    compute: Compute,
    origin: HeaderValue,
}

/// The JMAP routes, calling Compute and naming `origin` as the public origin in sessions.
pub(crate) fn router(compute: Compute, origin: HeaderValue, limits: SignInLimits) -> Router {
    let request_limit = usize::try_from(Limits::DEFAULT.max_size_request).unwrap_or(usize::MAX);
    Router::new()
        .route(WELL_KNOWN_PATH, get(session))
        .route(
            API_PATH,
            post(api).layer(DefaultBodyLimit::max(request_limit)),
        )
        .route(&format!("{DOWNLOAD_PATH}/{{*blob}}"), get(download))
        .route(
            &format!("{UPLOAD_PATH}/{{*rest}}"),
            post(upload).layer(DefaultBodyLimit::disable()),
        )
        .route(EVENT_SOURCE_PATH, get(event_source))
        .with_state(Jmap { compute, origin })
        .layer(middleware::from_fn_with_state(limits, limit_sign_in))
        .layer(middleware::from_fn(cors))
}

async fn limit_sign_in(
    State(limits): State<SignInLimits>,
    ConnectInfo(crate::jmap_tls::Peer(peer)): ConnectInfo<crate::jmap_tls::Peer>,
    request: Request,
    next: Next,
) -> Response {
    let Some(authorization) = request.headers().get(header::AUTHORIZATION) else {
        return next.run(request).await;
    };
    let username = basic_username(authorization);
    let Some(attempt) = limits.begin(peer.ip(), username.as_deref()) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, JMAP_BASIC_CHALLENGE)],
        )
            .into_response();
    };
    let response = next.run(request).await;
    if response.status() == StatusCode::UNAUTHORIZED {
        attempt.rejected();
    }
    response
}

fn basic_username(authorization: &HeaderValue) -> Option<String> {
    let (scheme, encoded) = authorization.to_str().ok()?.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = STANDARD.decode(encoded.trim()).ok()?;
    let (username, _password) = std::str::from_utf8(&decoded).ok()?.split_once(':')?;
    Some(username.to_owned())
}

async fn session(State(jmap): State<Jmap>, headers: HeaderMap) -> Response {
    relay(
        jmap.compute
            .jmap(
                Method::GET,
                JMAP_SESSION_PATH,
                &headers,
                Some(&jmap.origin),
                Bytes::new(),
            )
            .await,
    )
}

async fn api(State(jmap): State<Jmap>, headers: HeaderMap, body: Bytes) -> Response {
    relay(
        jmap.compute
            .jmap(Method::POST, JMAP_API_PATH, &headers, None, body)
            .await,
    )
}

async fn event_source(State(jmap): State<Jmap>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.query().map_or_else(
        || JMAP_EVENT_SOURCE_PATH.to_owned(),
        |query| format!("{JMAP_EVENT_SOURCE_PATH}?{query}"),
    );
    relay(
        jmap.compute
            .jmap(Method::GET, &path, &headers, None, Bytes::new())
            .await,
    )
}

async fn download(State(jmap): State<Jmap>, uri: Uri, headers: HeaderMap) -> Response {
    let Some(rest) = uri.path().strip_prefix(DOWNLOAD_PATH) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = match uri.query() {
        Some(query) => format!("{JMAP_DOWNLOAD_PATH}{rest}?{query}"),
        None => format!("{JMAP_DOWNLOAD_PATH}{rest}"),
    };
    relay(
        jmap.compute
            .jmap(Method::GET, &path, &headers, None, Bytes::new())
            .await,
    )
}

async fn upload(State(jmap): State<Jmap>, uri: Uri, headers: HeaderMap, body: Body) -> Response {
    let Some(rest) = uri.path().strip_prefix(UPLOAD_PATH) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = match uri.query() {
        Some(query) => format!("{JMAP_UPLOAD_PATH}{rest}?{query}"),
        None => format!("{JMAP_UPLOAD_PATH}{rest}"),
    };
    let streamed = reqwest::Body::wrap_stream(body.into_data_stream());
    relay(
        jmap.compute
            .jmap(Method::POST, &path, &headers, None, streamed)
            .await,
    )
}

/// Turns Compute's answer into the client's, or 502 if Compute could not be reached.
fn relay(response: Result<reqwest::Response, reqwest::Error>) -> Response {
    let response = match response {
        Ok(response) => response,
        Err(error) => {
            tracing::warn!(event = "jmap.compute_request_failed", error = %error.without_url(), "JMAP request to Compute failed");
            return StatusCode::BAD_GATEWAY.into_response();
        }
    };
    let mut relayed = Response::builder().status(response.status().as_u16());
    for name in RELAYED_HEADERS {
        if let Some(value) = response.headers().get(name.as_str())
            && let Ok(value) = HeaderValue::from_bytes(value.as_bytes())
        {
            relayed = relayed.header(name, value);
        }
    }
    relayed
        .body(Body::from_stream(response.bytes_stream()))
        .unwrap_or_else(|_invalid_response| StatusCode::BAD_GATEWAY.into_response())
}

/// Answers preflight requests and lets any origin read responses.
///
/// Clients authenticate with an `Authorization` header they set themselves,
/// never with cookies, so responses do not allow credentials.
async fn cors(request: Request, next: Next) -> Response {
    let mut response = if request.method() == Method::OPTIONS {
        let mut preflight = StatusCode::NO_CONTENT.into_response();
        let headers = preflight.headers_mut();
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST"),
        );
        // A wildcard does not cover Authorization (Fetch standard, CORS protocol).
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Authorization, Content-Type, Accept"),
        );
        headers.insert(
            header::ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static(PREFLIGHT_MAX_AGE),
        );
        preflight
    } else {
        next.run(request).await
    };
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    response
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::{
        Router,
        body::Bytes,
        http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
        routing::{get, post},
    };
    use haku_contract::{
        JMAP_API_PATH, JMAP_ORIGIN_HEADER, JMAP_SESSION_PATH, MAIL_AUTHORIZATION_HEADER,
    };
    use secrecy::SecretString;

    use crate::compute::Compute;

    type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

    /// Starts a fake Compute that records each call and Edge in front of it.
    async fn edge() -> anyhow::Result<(String, Seen)> {
        let seen: Seen = Arc::default();
        let record = |seen: Seen| {
            move |uri: Uri, headers: HeaderMap, body: Bytes| async move {
                let header = |name: &str| {
                    headers
                        .get(name)
                        .and_then(|value| value.to_str().ok())
                        .unwrap_or_default()
                        .to_owned()
                };
                seen.lock().expect("test lock is not poisoned").push((
                    uri.to_string(),
                    format!(
                        "{}|{}",
                        header(MAIL_AUTHORIZATION_HEADER),
                        header(JMAP_ORIGIN_HEADER)
                    ),
                    String::from_utf8_lossy(&body).into_owned(),
                ));
                if header(MAIL_AUTHORIZATION_HEADER).is_empty() {
                    return (
                        StatusCode::UNAUTHORIZED,
                        [(header::WWW_AUTHENTICATE, "Basic realm=\"Haku\"")],
                        "",
                    );
                }
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "application/json")],
                    "{}",
                )
            }
        };
        let compute_application = Router::new()
            .route(JMAP_SESSION_PATH, get(record(Arc::clone(&seen))))
            .route(JMAP_API_PATH, post(record(Arc::clone(&seen))))
            .route(
                "/internal/jmap/download/{*rest}",
                get(record(Arc::clone(&seen))),
            )
            .route(
                "/internal/jmap/upload/{*rest}",
                post(record(Arc::clone(&seen))),
            );
        let compute_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let compute_url = format!("http://{}", compute_listener.local_addr()?).parse()?;
        tokio::spawn(async move { axum::serve(compute_listener, compute_application).await });
        let compute = Compute::new(compute_url, SecretString::from("0".repeat(64)));
        let application = super::router(
            compute,
            HeaderValue::from_static("https://mail.example.test"),
            crate::sign_in::SignInLimits::default(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move {
            axum::serve(
                listener,
                application.into_make_service_with_connect_info::<crate::jmap_tls::Peer>(),
            )
            .await
        });
        Ok((url, seen))
    }

    #[tokio::test]
    async fn https_session_uses_reloaded_certificate() -> anyhow::Result<()> {
        use crate::tls::{
            Certificates,
            testing::{TestCertificate, connect},
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let compute_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let compute_url = format!("http://{}", compute_listener.local_addr()?).parse()?;
        let compute_app = Router::new().route(JMAP_SESSION_PATH, get(|| async { "session" }));
        tokio::spawn(async move { axum::serve(compute_listener, compute_app).await });
        let directory = tempfile::tempdir()?;
        let old = TestCertificate::generate()?;
        let certificates = Certificates::load(old.write(directory.path())?)?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let application = super::router(
            Compute::new(compute_url, SecretString::from("0".repeat(64))),
            HeaderValue::from_static("https://mail.example.test"),
            crate::sign_in::SignInLimits::default(),
        );
        let listener = crate::jmap_tls::JmapTlsListener::new(listener, certificates.acceptor()?);
        tokio::spawn(async move {
            axum::serve(
                listener,
                application.into_make_service_with_connect_info::<crate::jmap_tls::Peer>(),
            )
            .await
        });
        let new = TestCertificate::generate()?;
        for certificate in [&old, &new] {
            if certificate.der == new.der {
                new.write(directory.path())?;
                assert!(certificates.reload()?);
            }
            let tcp = tokio::net::TcpStream::connect(address).await?;
            let mut stream = connect(tcp, &certificate.der).await?;
            stream.write_all(b"GET /.well-known/jmap HTTP/1.1\r\nHost: mx.example.test\r\nAuthorization: Basic abc\r\nConnection: close\r\n\r\n").await?;
            let mut response = String::new();
            stream.read_to_string(&mut response).await?;
            assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
            assert!(response.contains("session"), "{response}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn session_is_fetched_from_compute_with_the_client_credentials() -> anyhow::Result<()> {
        let (edge, seen) = edge().await?;
        let response = reqwest::Client::new()
            .get(format!("{edge}/.well-known/jmap"))
            .header(header::AUTHORIZATION, "Basic abc")
            .send()
            .await?;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        assert_eq!(response.text().await?, "{}");
        let seen = seen.lock().expect("test lock is not poisoned");
        assert_eq!(seen[0].0, JMAP_SESSION_PATH);
        assert_eq!(seen[0].1, "Basic abc|https://mail.example.test");
        Ok(())
    }

    #[tokio::test]
    async fn api_and_download_requests_are_passed_whole() -> anyhow::Result<()> {
        let (edge, seen) = edge().await?;
        let client = reqwest::Client::new();
        client
            .post(format!("{edge}/jmap/api"))
            .header(header::AUTHORIZATION, "Basic abc")
            .header(header::CONTENT_TYPE, "application/json")
            .body(r#"{"using":[]}"#)
            .send()
            .await?
            .error_for_status()?;
        client
            .get(format!(
                "{edge}/jmap/download/a1/b2/notes.txt?type=text/plain"
            ))
            .header(header::AUTHORIZATION, "Basic abc")
            .send()
            .await?
            .error_for_status()?;
        let seen = seen.lock().expect("test lock is not poisoned");
        assert_eq!(seen[0].2, r#"{"using":[]}"#);
        assert_eq!(
            seen[1].0,
            "/internal/jmap/download/a1/b2/notes.txt?type=text/plain"
        );
        Ok(())
    }

    #[tokio::test]
    async fn upload_requests_are_proxied_to_compute() -> anyhow::Result<()> {
        let (edge, seen) = edge().await?;
        let response = reqwest::Client::new()
            .post(format!("{edge}/jmap/upload/a1/"))
            .header(header::AUTHORIZATION, "Basic abc")
            .header(header::CONTENT_TYPE, "message/rfc822")
            .body("Subject: hi\r\n\r\nbody")
            .send()
            .await?
            .error_for_status()?;
        assert_eq!(response.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let seen = seen.lock().expect("test lock is not poisoned");
        assert_eq!(seen[0].0, "/internal/jmap/upload/a1/");
        assert_eq!(seen[0].1, "Basic abc|");
        assert_eq!(seen[0].2, "Subject: hi\r\n\r\nbody");
        Ok(())
    }

    #[tokio::test]
    async fn sign_in_challenge_reaches_the_client() -> anyhow::Result<()> {
        let (edge, _seen) = edge().await?;
        let response = reqwest::get(format!("{edge}/.well-known/jmap")).await?;
        assert_eq!(response.status(), 401);
        assert_eq!(
            response.headers()[header::WWW_AUTHENTICATE],
            "Basic realm=\"Haku\""
        );
        Ok(())
    }

    #[tokio::test]
    async fn preflight_allows_the_authorization_header() -> anyhow::Result<()> {
        let (edge, seen) = edge().await?;
        let response = reqwest::Client::new()
            .request(reqwest::Method::OPTIONS, format!("{edge}/jmap/api"))
            .header(header::ORIGIN, "https://webmail.example")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
            .send()
            .await?;
        assert_eq!(response.status(), 204);
        let headers = response.headers();
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        assert!(
            headers[header::ACCESS_CONTROL_ALLOW_HEADERS]
                .to_str()?
                .contains("Authorization")
        );
        assert!(
            headers
                .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .is_none()
        );
        assert!(seen.lock().expect("test lock is not poisoned").is_empty());
        Ok(())
    }
}
