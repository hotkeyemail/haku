//! JMAP `EventSource` push, driven by persisted change counters.

use std::{collections::BTreeMap, convert::Infallible, sync::Arc, time::Duration};

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response, Sse, sse::Event},
};
use haku_storage::InstanceId;
use serde::Deserialize;
use serde_json::json;
use tokio::{
    sync::broadcast,
    time::{Instant, sleep_until},
};
use tracing::Instrument;

use super::{SignedIn, sign_in};
use crate::{Compute, changes::WAIT_TIMEOUT, internal_error_caused_by};

#[derive(Deserialize)]
pub(crate) struct EventQuery {
    types: Option<String>,
    closeafter: Option<CloseAfter>,
    ping: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum CloseAfter {
    State,
    No,
}

struct Watch {
    compute: Arc<Compute>,
    signed_in: SignedIn,
    hints: broadcast::Receiver<InstanceId>,
    query: EventQuery,
    counter: u64,
    refresh: Instant,
    ping: Option<Duration>,
    last_event: Instant,
    finished: bool,
}

pub(crate) async fn event_source(
    State(compute): State<Arc<Compute>>,
    Query(query): Query<EventQuery>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    let signed_in = sign_in(&compute, &headers).await?;
    if query.types.as_ref().is_some_and(|types| {
        types != "*"
            && types
                .split(',')
                .any(|name| name.is_empty() || name.contains('*'))
    }) {
        return Err(StatusCode::BAD_REQUEST.into_response());
    }
    let hints = compute.mail_changes.subscribe();
    let (current, _) = compute
        .databases
        .change_summary(signed_in.instance_id, &signed_in.mail_account_id, None)
        .await
        .map_err(|cause| {
            internal_error_caused_by("cannot read the current mail state", cause).into_response()
        })?;
    let counter = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(':'))
        .filter(|(account, _)| *account == signed_in.mail_account_id.as_str())
        .and_then(|(_, counter)| counter.parse::<u64>().ok())
        .filter(|counter| *counter <= current)
        .unwrap_or(current);
    let ping = query
        .ping
        .filter(|seconds| *seconds != 0)
        .map(|seconds| Duration::from_secs(seconds.clamp(1, 300)));
    let now = Instant::now();
    let watch = Watch {
        compute,
        signed_in,
        hints,
        query,
        counter,
        refresh: now,
        ping,
        last_event: now,
        finished: false,
    };
    // The stream outlives this handler, so it carries the request's span itself.
    let span = tracing::Span::current();
    let stream = futures_util::stream::unfold(watch, move |mut watch| {
        async move {
            let event = watch.next().await?;
            Some((Ok::<_, Infallible>(event), watch))
        }
        .instrument(span.clone())
    });
    Ok(Sse::new(stream).into_response())
}

impl Watch {
    async fn next(&mut self) -> Option<Event> {
        match self.next_event().await {
            Ok(event) => event,
            Err(_storage_error) => {
                tracing::warn!(event = "jmap.state_watch_failed", instance_id = %self.signed_in.instance_id, "JMAP state watch failed");
                None
            }
        }
    }

    async fn next_event(&mut self) -> Result<Option<Event>, haku_storage::ReadMailError> {
        while !self.finished {
            let ping_at = self.ping.map(|ping| self.last_event + ping);
            tokio::select! {
                () = sleep_until(self.refresh) => {
                    self.refresh = Instant::now() + WAIT_TIMEOUT;
                    if let Some(event) = self.state().await? {
                        return Ok(Some(event));
                    }
                }
                hint = self.hints.recv() => match hint {
                    Ok(instance) if instance != self.signed_in.instance_id => {}
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => self.refresh = Instant::now(),
                    Err(broadcast::error::RecvError::Closed) => return Ok(None),
                },
                () = sleep_until(ping_at.unwrap_or(self.refresh)), if ping_at.is_some() => {
                    self.last_event = Instant::now();
                    let interval = self.ping.map_or(0, |ping| ping.as_secs());
                    return Ok(Some(Event::default().event("ping").data(json!({"interval": interval}).to_string())));
                }
            }
        }
        Ok(None)
    }

    async fn state(&mut self) -> Result<Option<Event>, haku_storage::ReadMailError> {
        let (counter, types) = self
            .compute
            .databases
            .change_summary(
                self.signed_in.instance_id,
                &self.signed_in.mail_account_id,
                Some(self.counter),
            )
            .await?;
        self.counter = counter;
        let changed: BTreeMap<_, _> = types
            .into_iter()
            .filter(|kind| {
                self.query
                    .types
                    .as_deref()
                    .is_none_or(|types| types == "*" || types.split(',').any(|name| name == kind))
            })
            .map(|kind| (kind, counter.to_string()))
            .collect();
        if changed.is_empty() {
            return Ok(None);
        }
        let account = self.signed_in.mail_account_id.as_str();
        let data = json!({"@type": "StateChange", "changed": {account: changed}});
        self.finished = matches!(self.query.closeafter, Some(CloseAfter::State));
        self.last_event = Instant::now();
        Ok(Some(
            Event::default()
                .event("state")
                .id(format!("{account}:{counter}"))
                .data(data.to_string()),
        ))
    }
}
