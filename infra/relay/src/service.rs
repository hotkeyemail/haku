//! The authenticated HTTP service used by Worker.

use std::{collections::BTreeMap, fmt, num::NonZeroUsize, sync::Arc};

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use haku_delivery::{
    direct_smtp::{ConfigurationError, DirectSmtp},
    relay::{DELIVERY_PATH, DeliveryResponse, SATURATION_STATUS},
};
use secrecy::{ExposeSecret, SecretString};
use serde::Serialize;
use subtle::ConstantTimeEq;

use crate::destination::{
    AddressFamilies, Policy, RouteHost, Settings, StaticRoutes, dns::Resolver, random::Source,
};

mod attempt;
mod diagnostics;
mod limiter;
mod request;

/// Default maximum concurrent attempts across all destination domains.
const DEFAULT_GLOBAL_CONCURRENCY: NonZeroUsize = NonZeroUsize::new(16).expect("positive limit");
/// Default maximum concurrent attempts to any single destination domain.
const DEFAULT_PER_DOMAIN_CONCURRENCY: NonZeroUsize = NonZeroUsize::new(2).expect("positive limit");

/// The global and per-destination limits for concurrent attempts.
#[derive(Clone, Copy, Debug)]
pub struct Concurrency {
    /// Maximum concurrent attempts across all destination domains.
    pub global: NonZeroUsize,
    /// Maximum concurrent attempts to any single destination domain.
    pub per_domain: NonZeroUsize,
}

impl Default for Concurrency {
    fn default() -> Self {
        Self {
            global: DEFAULT_GLOBAL_CONCURRENCY,
            per_domain: DEFAULT_PER_DOMAIN_CONCURRENCY,
        }
    }
}

/// A Relay service with its destination policy and HTTP settings.
pub struct Relay<R, S> {
    policy: Policy<R, S>,
    smtp: DirectSmtp,
    body_limit: u64,
    status: Status,
    limiter: limiter::Limiter,
    credential: SecretString,
}

impl<R, S> fmt::Debug for Relay<R, S> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Relay").finish_non_exhaustive()
    }
}

impl<R: Resolver + 'static, S: Source + 'static> Relay<R, S> {
    /// Creates a Relay with the supplied DNS resolver, randomness and configuration.
    ///
    /// # Errors
    ///
    /// Returns an error if the local SMTP host name or TLS configuration is invalid.
    pub fn new(
        dns: R,
        random: S,
        settings: Settings,
        concurrency: Concurrency,
        body_limit: u64,
        credential: SecretString,
        ehlo_name: String,
    ) -> Result<Self, ConfigurationError> {
        let status = Status::new(&settings, concurrency);
        Ok(Self {
            policy: Policy::new(dns, random, settings),
            smtp: DirectSmtp::new(ehlo_name)?,
            body_limit,
            status,
            limiter: limiter::Limiter::new(concurrency),
            credential,
        })
    }

    /// Emits one startup event for each configured static route.
    pub fn log_static_routes(&self) {
        for (domain, route) in &self.status.static_routes {
            tracing::info!(
                event = "relay.static_route",
                destination_domain = %domain,
                host = %route.host,
                port = route.port,
                "Relay static route enabled"
            );
        }
    }

    /// Builds the Relay's authenticated HTTP routes.
    pub fn router(self: Arc<Self>) -> Router {
        Router::new()
            .route("/status", get(status::<R, S>))
            .route(DELIVERY_PATH, post(deliver::<R, S>))
            .with_state(Arc::clone(&self))
            .route_layer(middleware::from_fn_with_state(
                self,
                require_credential::<R, S>,
            ))
    }
}

#[derive(Clone, Serialize)]
struct Status {
    global_concurrency: NonZeroUsize,
    per_domain_concurrency: NonZeroUsize,
    address_families: &'static str,
    static_routes: BTreeMap<String, ReportedRoute>,
}

#[derive(Clone, Serialize)]
struct ReportedRoute {
    host: String,
    port: u16,
}

impl Status {
    fn new(settings: &Settings, concurrency: Concurrency) -> Self {
        Self {
            global_concurrency: concurrency.global,
            per_domain_concurrency: concurrency.per_domain,
            address_families: match settings.address_families() {
                AddressFamilies::Ipv4 => "ipv4",
                AddressFamilies::Ipv6 => "ipv6",
                AddressFamilies::Both => "both",
            },
            static_routes: reported_routes(settings.static_routes()),
        }
    }
}

fn reported_routes(routes: &StaticRoutes) -> BTreeMap<String, ReportedRoute> {
    routes
        .iter()
        .map(|(domain, route)| {
            let host = match route.host() {
                RouteHost::Name(name) => name.to_string(),
                RouteHost::Address(address) => address.to_string(),
            };
            (
                domain.to_string(),
                ReportedRoute {
                    host,
                    port: route.port(),
                },
            )
        })
        .collect()
}

async fn status<R, S>(State(relay): State<Arc<Relay<R, S>>>) -> Json<Status> {
    Json(relay.status.clone())
}

async fn require_credential<R, S>(
    State(relay): State<Arc<Relay<R, S>>>,
    request: Request,
    next: Next,
) -> Response {
    if authorized(request.headers(), &relay.credential) {
        next.run(request).await
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

fn authorized(headers: &HeaderMap, credential: &SecretString) -> bool {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let Some(token) = values
        .next()
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
    else {
        return false;
    };
    values.next().is_none()
        && !token.is_empty()
        && bool::from(token.ct_eq(credential.expose_secret().as_bytes()))
}

async fn deliver<R: Resolver, S: Source>(
    State(relay): State<Arc<Relay<R, S>>>,
    request: Request,
) -> Result<Json<DeliveryResponse>, StatusCode> {
    let delivery = request::Delivery::parse(request.headers(), relay.body_limit)?;
    let Some(_permit) = relay.limiter.acquire(&delivery.destination) else {
        diagnostics::saturated(&delivery);
        return Err(StatusCode::from_u16(SATURATION_STATUS).expect("valid HTTP saturation status"));
    };
    let outcomes = relay.attempt(&delivery, request.into_body()).await;
    Ok(Json(DeliveryResponse {
        attempt_id: delivery.attempt_id,
        outcomes,
    }))
}
