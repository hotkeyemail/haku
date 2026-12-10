//! What a JMAP client learns about delivery after acceptance. Like the other `EmailSubmission`
//! tests, these return early without a Platform Registry.

use anyhow::{Context, Result, anyhow};
use haku_contract::{RecipientStatus, SubmissionStatusUpdate};
use haku_core::{
    delivery::{Outcome, RecipientDelivery},
    submission::SubmissionId,
};
use haku_storage::{MailAccountId, SendingLimits};
use serde_json::{Value, json};

use super::submission::{draft, request};
use crate::submission::tests::Fixture;

const ADDRESS: &str = "reader@example.test";
const DAY: i64 = 86_400;

/// One JMAP client of an activated Mail Account with a draft to send.
struct Client {
    fixture: Fixture,
    account: MailAccountId,
    email: String,
}

impl Client {
    async fn new() -> Result<Option<Self>> {
        let Some(fixture) = Fixture::new(SendingLimits::default()).await? else {
            return Ok(None);
        };
        fixture.activate().await?;
        let account = fixture.mail_account(&ADDRESS.parse()?).await?;
        let (email, _) = draft(&fixture, &account, ADDRESS).await?;
        Ok(Some(Self {
            fixture,
            account,
            email,
        }))
    }

    /// Calls one method and returns its response arguments.
    async fn call(&self, method: &str, mut arguments: Value) -> Result<Value> {
        arguments["accountId"] = self.account.as_str().into();
        let mut responses = request(
            &self.fixture,
            &self.account,
            json!([[method, arguments, "c"]]),
        )
        .await?;
        let response = responses.remove(0);
        anyhow::ensure!(response[0] == method, "{response}");
        Ok(response[1].clone())
    }

    async fn state(&self) -> Result<String> {
        let reply = self.call("EmailSubmission/get", json!({"ids": []})).await?;
        Ok(reply["state"].as_str().context("state")?.to_owned())
    }

    async fn submit(&self, recipients: &[&str]) -> Result<String> {
        let recipients: Vec<_> = recipients
            .iter()
            .map(|email| json!({"email": email}))
            .collect();
        let reply = self
            .call(
                "EmailSubmission/set",
                json!({"create": {"a": {
                    "identityId": self.account.as_str(), "emailId": self.email,
                    "envelope": {"mailFrom": {"email": ADDRESS}, "rcptTo": recipients},
                }}}),
            )
            .await?;
        Ok(reply["created"]["a"]["id"]
            .as_str()
            .with_context(|| format!("not accepted: {reply}"))?
            .to_owned())
    }

    /// Applies a status the way Worker reports it.
    async fn report(&self, id: &str, version: u64, outcomes: &[RecipientDelivery]) -> Result<()> {
        let update = SubmissionStatusUpdate {
            instance_id: self.fixture.instance.into(),
            submission_id: SubmissionId::from(id.parse::<uuid::Uuid>()?),
            version,
            recipients: (0..)
                .zip(outcomes)
                .map(|(position, delivery)| RecipientStatus {
                    position,
                    delivery: delivery.clone(),
                })
                .collect(),
        };
        self.fixture
            .compute
            .apply_status(update)
            .await
            .map_err(|status| anyhow!("{status}"))
    }

    /// The `created`, `updated` and `destroyed` IDs since a state.
    async fn changes(&self, since: &str) -> Result<Value> {
        let reply = self
            .call("EmailSubmission/changes", json!({"sinceState": since}))
            .await?;
        Ok(json!([
            reply["created"],
            reply["updated"],
            reply["destroyed"]
        ]))
    }

    /// The data types an `EventSource` connection that saw `since` is told about.
    async fn pushed_types(&self, since: &str) -> Result<Vec<String>> {
        let (_, types) = self
            .fixture
            .compute
            .databases
            .change_summary(self.fixture.instance, &self.account, Some(since.parse()?))
            .await?;
        Ok(types)
    }

    async fn found(&self, id: &str) -> Result<bool> {
        let reply = self
            .call("EmailSubmission/get", json!({"ids": [id]}))
            .await?;
        Ok(reply["notFound"] == json!([]))
    }
}

fn delivery(outcome: Outcome) -> RecipientDelivery {
    RecipientDelivery {
        outcome,
        terminal_reason: None,
        stage: None,
        reason: None,
        smtp_code: None,
        enhanced_status: None,
        smtp_reply_summary: None,
    }
}

fn replied(outcome: Outcome, code: u16, enhanced: &str, summary: &str) -> RecipientDelivery {
    RecipientDelivery {
        smtp_code: Some(code),
        enhanced_status: Some(enhanced.into()),
        smtp_reply_summary: Some(summary.into()),
        ..delivery(outcome)
    }
}

fn status(delivered: &str, smtp_reply: &str) -> Value {
    json!({"smtpReply": smtp_reply, "delivered": delivered, "displayed": "unknown"})
}

#[tokio::test]
async fn reported_status_reaches_get_changes_and_push() -> Result<()> {
    let Some(client) = Client::new().await? else {
        return Ok(());
    };
    let before = client.state().await?;
    let id = client
        .submit(&["a@example.net", "b@example.net", "c@example.net"])
        .await?;
    assert_eq!(client.changes(&before).await?, json!([[id], [], []]));
    let accepted = client.state().await?;

    let first = [
        delivery(Outcome::AcceptedByRemote),
        replied(Outcome::TemporaryFailed, 451, "4.2.1", "Try again later"),
        delivery(Outcome::HandoffUnconfirmedRetrying),
    ];
    client.report(&id, 1, &first).await?;
    let reply = client
        .call("EmailSubmission/get", json!({"ids": [id]}))
        .await?;
    assert_eq!(
        reply["list"][0]["deliveryStatus"],
        json!({
            "a@example.net": status("unknown", ""),
            "b@example.net": status("queued", "451 4.2.1 Try again later"),
            "c@example.net": status("queued", ""),
        })
    );
    assert_eq!(client.changes(&accepted).await?, json!([[], [id], []]));
    assert_eq!(client.pushed_types(&accepted).await?, ["EmailSubmission"]);

    // A newer version that shows the client nothing new is no change.
    let reported = client.state().await?;
    client.report(&id, 2, &first).await?;
    assert_eq!(client.state().await?, reported);

    client
        .report(
            &id,
            3,
            &[
                delivery(Outcome::AcceptedByRemote),
                replied(Outcome::RetryExhausted, 451, "4.2.1", "Try again later"),
                replied(Outcome::Unconfirmed, 550, "5.1.1", "No such user"),
            ],
        )
        .await?;
    let reply = client
        .call("EmailSubmission/get", json!({"ids": [id]}))
        .await?;
    assert_eq!(
        reply["list"][0]["deliveryStatus"],
        json!({
            "a@example.net": status("unknown", ""),
            "b@example.net": status("no", "451 4.2.1 Try again later"),
            "c@example.net": status("unknown", "550 5.1.1 No such user"),
        })
    );
    assert_eq!(client.changes(&reported).await?, json!([[], [id], []]));
    client.fixture.cleanup().await
}

#[tokio::test]
async fn a_finished_submission_expires_as_a_removal_and_stays_removed() -> Result<()> {
    let Some(client) = Client::new().await? else {
        return Ok(());
    };
    let compute = &client.fixture.compute;
    let before = client.state().await?;
    let finished = client.submit(&["done@example.net"]).await?;
    let active = client.submit(&["waiting@example.net"]).await?;
    compute.sweep_outbox().await?;
    let accepted = [delivery(Outcome::AcceptedByRemote)];
    client.report(&finished, 1, &accepted).await?;
    client
        .report(&active, 1, &[delivery(Outcome::TemporaryFailed)])
        .await?;
    let reported = client.state().await?;
    let now = crate::delivery::received_at().context("system clock")?;

    compute.expire_submissions(now + 30 * DAY - 60).await?;
    assert!(client.found(&finished).await?);
    assert_eq!(client.state().await?, reported);

    compute.expire_submissions(now + 30 * DAY + 60).await?;
    assert!(!client.found(&finished).await?);
    assert!(client.found(&active).await?, "delivery is still active");
    assert_eq!(
        client.changes(&reported).await?,
        json!([[], [], [finished]])
    );
    assert_eq!(client.pushed_types(&reported).await?, ["EmailSubmission"]);
    // A client that never saw it is told nothing about it.
    assert_eq!(client.changes(&before).await?, json!([[active], [], []]));

    // Worker repeats an update whose acknowledgement it lost.
    let expired = client.state().await?;
    for version in [1, 2] {
        client.report(&finished, version, &accepted).await?;
    }
    assert!(!client.found(&finished).await?);
    assert_eq!(client.state().await?, expired);
    client.fixture.cleanup().await
}

#[tokio::test]
async fn expiry_waits_for_the_outbox_and_the_quota_window() -> Result<()> {
    let Some(mut client) = Client::new().await? else {
        return Ok(());
    };
    client.fixture.compute.submission_retention = 1;
    let id = client.submit(&["done@example.net"]).await?;
    client
        .report(&id, 1, &[delivery(Outcome::AcceptedByRemote)])
        .await?;
    let compute = &client.fixture.compute;
    let now = crate::delivery::received_at().context("system clock")?;

    // The delivery Job is not yet published from this record.
    compute.expire_submissions(now + 2 * DAY).await?;
    assert!(client.found(&id).await?);

    // The record is still the Submission's quota charge.
    compute.sweep_outbox().await?;
    compute.expire_submissions(now + DAY / 2).await?;
    assert!(client.found(&id).await?);

    compute.expire_submissions(now + DAY + 60).await?;
    assert!(!client.found(&id).await?);
    client.fixture.cleanup().await
}

#[tokio::test]
async fn multiple_expiries_are_reported_one_per_changes_page() -> Result<()> {
    let Some(client) = Client::new().await? else {
        return Ok(());
    };
    let first = client.submit(&["first@example.net"]).await?;
    let second = client.submit(&["second@example.net"]).await?;
    let compute = &client.fixture.compute;
    compute.sweep_outbox().await?;
    for id in [&first, &second] {
        client
            .report(id, 1, &[delivery(Outcome::AcceptedByRemote)])
            .await?;
    }
    let before = client.state().await?;
    let now = crate::delivery::received_at().context("system clock")?;
    compute.expire_submissions(now + 31 * DAY).await?;

    let page = client
        .call(
            "EmailSubmission/changes",
            json!({"sinceState": before, "maxChanges": 1}),
        )
        .await?;
    assert_eq!(page["oldState"], before);
    assert_eq!(page["hasMoreChanges"], true);
    let destroyed = page["destroyed"].as_array().context("destroyed IDs")?;
    assert_eq!(destroyed.len(), 1);
    assert!(
        page["newState"]
            .as_str()
            .is_some_and(|state| state != before)
    );

    let last = client
        .call(
            "EmailSubmission/changes",
            json!({"sinceState": page["newState"], "maxChanges": 1}),
        )
        .await?;
    assert_eq!(last["oldState"], page["newState"]);
    assert_eq!(last["hasMoreChanges"], false);
    assert_eq!(last["newState"], client.state().await?);
    let last_destroyed = last["destroyed"].as_array().context("destroyed IDs")?;
    assert_eq!(last_destroyed.len(), 1);
    let mut ids = [
        destroyed[0].as_str().context("first destroyed ID")?,
        last_destroyed[0].as_str().context("second destroyed ID")?,
    ];
    ids.sort_unstable();
    let mut expected = [first.as_str(), second.as_str()];
    expected.sort_unstable();
    assert_eq!(ids, expected);
    client.fixture.cleanup().await
}

#[tokio::test]
async fn a_jmap_submission_expires_after_its_mail_account_is_removed() -> Result<()> {
    let Some(client) = Client::new().await? else {
        return Ok(());
    };
    let id = client.submit(&["done@example.net"]).await?;
    let compute = &client.fixture.compute;
    let instance = client.fixture.instance;
    compute.sweep_outbox().await?;
    assert!(
        compute
            .databases
            .remove_mail_account(instance, &ADDRESS.parse()?)
            .await?
    );
    client
        .report(&id, 1, &[delivery(Outcome::AcceptedByRemote)])
        .await?;
    let submission = SubmissionId::from(id.parse::<uuid::Uuid>()?);
    assert!(
        compute
            .databases
            .submission_status(instance, submission)
            .await?
            .is_some()
    );
    let now = crate::delivery::received_at().context("system clock")?;
    compute.expire_submissions(now + 31 * DAY).await?;
    assert!(
        compute
            .databases
            .submission_status(instance, submission)
            .await?
            .is_none()
    );
    client.fixture.cleanup().await
}
