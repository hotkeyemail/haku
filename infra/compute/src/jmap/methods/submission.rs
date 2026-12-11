//! JMAP Identity and `EmailSubmission` methods.

use std::collections::{BTreeMap, HashMap, HashSet};

use haku_core::{
    delivery::RecipientDelivery,
    message::MessageId,
    submission::{MAX_SUBMISSION_RECIPIENTS, SubmissionId, SubmissionRejection},
};
use haku_protocol::jmap::{
    changes::{ChangesArguments, page},
    query::{GetArguments, utc_date},
    request::{Arguments, Invocation, MethodError, MethodErrorKind, decode_arguments},
    set::{SetArguments, SetError, SetResponse, resolve_creation_id},
    state::State,
    submission::{EnvelopeError, SubmissionCreate, SubmissionSetArguments, envelope_recipients},
};
use haku_storage::{
    JmapSubmissionCommit, JmapSubmissionRow, NewJmapSubmission, NewSubmission,
    RecordSubmissionError, SubmissionGuard, SubmissionQuota, SubmissionSource,
};
use serde_json::{Map, Value, json};

use crate::{
    Compute,
    delivery::{new_uuid, received_at},
    submission::{FlaggedWriteError, StoredSubmission, SubmissionAccount},
};

use super::{Reader, get_response, properties, select, server_fail_caused_by};

/// Properties of Haku's one immutable Identity (RFC 8621 section 6).
const IDENTITY_PROPERTIES: [&str; 8] = [
    "id",
    "name",
    "email",
    "replyTo",
    "bcc",
    "textSignature",
    "htmlSignature",
    "mayDelete",
];

impl Reader<'_> {
    pub(super) async fn identity_call(
        &self,
        name: &str,
        arguments: Arguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        match name {
            "Identity/get" => {
                self.identity_get(decode_arguments(arguments)?, created_ids)
                    .await
            }
            "Identity/changes" => self.identity_changes(&decode_arguments(arguments)?),
            "Identity/set" => self.identity_set(decode_arguments(arguments)?, created_ids),
            _ => Err(MethodError::new(MethodErrorKind::UnknownMethod)),
        }
    }

    async fn identity_get(
        &self,
        arguments: GetArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let properties = properties(arguments.properties, &IDENTITY_PROPERTIES)?;
        let address = self
            .databases
            .submission_mail_account(self.instance_id, self.mail_account_id)
            .await
            .map_err(|cause| server_fail_caused_by("cannot read Identity", cause))?;
        let id = self.mail_account_id.as_str();
        let identity = address.map(|address| {
            select(
                &json!({
                    "id": id, "name": "", "email": address, "replyTo": null, "bcc": null,
                    "textSignature": "", "htmlSignature": "", "mayDelete": false,
                }),
                &properties,
            )
        });
        let (list, not_found) = match arguments.ids {
            None => (identity.into_iter().collect(), Vec::new()),
            Some(ids) => {
                let (found, missing): (Vec<_>, Vec<_>) = ids.into_iter().partition(|raw| {
                    identity.is_some() && resolve_creation_id(raw, created_ids) == id
                });
                let list = if found.is_empty() {
                    Vec::new()
                } else {
                    identity.into_iter().collect()
                };
                (list, missing)
            }
        };
        Ok(get_response(
            &arguments.account_id,
            State::new(0),
            list,
            not_found,
        ))
    }

    fn identity_changes(&self, arguments: &ChangesArguments) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        Ok(page(
            arguments.since()?,
            State::new(0),
            &[],
            arguments.max_changes,
        )?
        .into_arguments(&arguments.account_id, None))
    }

    fn identity_set(
        &self,
        arguments: SetArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_set_size(super::write::count_set_items(
            arguments.create.as_ref(),
            arguments.update.as_ref(),
            arguments.destroy.as_ref(),
        ))?;
        let state = State::new(0);
        if arguments
            .if_in_state
            .is_some_and(|expected| expected != state.to_string())
        {
            return Err(MethodError::new(MethodErrorKind::StateMismatch));
        }
        let refuse = |raw: String| {
            let id = resolve_creation_id(&raw, created_ids);
            let error = if id == self.mail_account_id.as_str() {
                "forbidden"
            } else {
                "notFound"
            };
            (id, json!({"type": error}))
        };
        Ok(SetResponse {
            account_id: arguments.account_id,
            old_state: state,
            new_state: state,
            created: Map::new(),
            updated: Map::new(),
            destroyed: Vec::new(),
            not_created: arguments
                .create
                .unwrap_or_default()
                .into_iter()
                .map(|(id, _)| (id, json!({"type": "forbidden"})))
                .collect(),
            not_updated: arguments
                .update
                .unwrap_or_default()
                .into_iter()
                .map(|(id, _)| refuse(id))
                .collect(),
            not_destroyed: arguments
                .destroy
                .unwrap_or_default()
                .into_iter()
                .map(refuse)
                .collect(),
        }
        .into_arguments())
    }
}

/// Maximum preflight attempts while concurrent Submissions change which creates fit.
const QUOTA_ATTEMPTS: usize = 4;

/// Properties of an `EmailSubmission` (RFC 8621 section 7).
const SUBMISSION_PROPERTIES: [&str; 10] = [
    "id",
    "identityId",
    "emailId",
    "threadId",
    "envelope",
    "sendAt",
    "undoStatus",
    "deliveryStatus",
    "dsnBlobIds",
    "mdnBlobIds",
];

struct Candidate {
    creation_id: String,
    source: SubmissionSource,
    stored: StoredSubmission,
    /// What `created` reports once the Submission commits.
    created: Value,
}

#[derive(Default)]
struct PreparedCreates {
    candidates: Vec<Candidate>,
    rejected: Vec<Refused>,
}

/// A create that `notCreated` reports, with the ID its log event carries.
struct Refused {
    creation_id: String,
    id: SubmissionId,
    refusal: Refusal,
}

/// Why one create was refused.
struct Refusal {
    /// The `SetError` the client receives, which can name addresses.
    error: Value,
    /// The fixed reason code that is safe to log.
    reason: &'static str,
}

enum CommitCreates {
    Committed(JmapSubmissionCommit),
    QuotaChanged,
    Refused(SubmissionRejection),
}

enum CreateError {
    Item(Refusal),
    Method(MethodError),
}

impl From<MethodError> for CreateError {
    fn from(error: MethodError) -> Self {
        Self::Method(error)
    }
}

impl Reader<'_> {
    pub(super) async fn submission_get(
        &self,
        arguments: GetArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let properties = properties(arguments.properties, &SUBMISSION_PROPERTIES)?;
        let resolved = arguments.ids.as_ref().map(|ids| {
            ids.iter()
                .map(|id| resolve_creation_id(id, created_ids))
                .collect::<Vec<_>>()
        });
        let ids = resolved
            .as_ref()
            .map(|ids| super::parse_ids(ids, SubmissionId::from).0);
        let limit = self.limits.max_objects_in_get.saturating_add(1);
        let (state, rows) = self
            .databases
            .jmap_submissions(
                self.instance_id,
                self.mail_account_id,
                ids.as_deref(),
                limit,
            )
            .await
            .map_err(|_cause| unavailable("read_submissions"))?;
        if rows.len() >= limit {
            return Err(MethodError::new(MethodErrorKind::RequestTooLarge));
        }
        let found: HashSet<_> = rows.iter().map(|row| row.id.to_string()).collect();
        let not_found = resolved
            .into_iter()
            .flatten()
            .filter(|id| !found.contains(id))
            .collect();
        let list = rows
            .iter()
            .map(|row| {
                select(
                    &submission_object(self.mail_account_id.as_str(), row),
                    &properties,
                )
            })
            .collect();
        Ok(get_response(
            &arguments.account_id,
            State::new(state),
            list,
            not_found,
        ))
    }

    pub(super) async fn submission_set_call(
        &self,
        call_id: &str,
        arguments: Arguments,
        created_ids: &mut Map<String, Value>,
    ) -> Result<Vec<Invocation>, MethodError> {
        let arguments: SubmissionSetArguments = decode_arguments(arguments)?;
        let (response, follow_up) = self.submission_set(arguments, created_ids).await?;
        let mut responses = vec![Invocation {
            name: "EmailSubmission/set".into(),
            arguments: response.into_arguments(),
            call_id: call_id.into(),
        }];
        if let Some(follow_up) = follow_up {
            let response = match self.email_set(follow_up, created_ids).await {
                Ok(arguments) => Invocation {
                    name: "Email/set".into(),
                    arguments,
                    call_id: call_id.into(),
                },
                Err(error) => error.into_invocation(call_id.into()),
            };
            responses.push(response);
        }
        Ok(responses)
    }

    async fn submission_set(
        &self,
        mut arguments: SubmissionSetArguments,
        created_ids: &mut Map<String, Value>,
    ) -> Result<(SetResponse, Option<SetArguments>), MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_set_size(super::write::count_set_items(
            arguments.create.as_ref(),
            arguments.update.as_ref(),
            arguments.destroy.as_ref(),
        ))?;
        let if_in_state = arguments
            .if_in_state
            .as_deref()
            .map(str::parse::<State>)
            .transpose()
            .map_err(|_invalid| MethodError::new(MethodErrorKind::StateMismatch))?
            .map(State::change_counter);
        let raw_creates = arguments.create.take().unwrap_or_default();
        // Read before accepting anything, so that a failure here can still report no changes.
        let mut existing = self.existing_submissions(&arguments, created_ids).await?;
        let (commit, prepared) = self
            .accept_creates(raw_creates, created_ids, if_in_state)
            .await?;
        self.publish_change(commit.old_state, commit.new_state)
            .await;
        let mut response = SetResponse {
            account_id: arguments.account_id.clone(),
            old_state: State::new(commit.old_state),
            new_state: State::new(commit.new_state),
            created: Map::new(),
            updated: Map::new(),
            destroyed: Vec::new(),
            not_created: self.report_refusals(prepared.rejected),
            not_updated: Map::new(),
            not_destroyed: Map::new(),
        };
        let accepted_sources =
            self.apply_create_results(&mut response, prepared.candidates, created_ids);
        let follow_up = follow_up(&mut arguments, &accepted_sources);
        existing.extend(
            response
                .created
                .values()
                .filter_map(|created| created["id"].as_str().map(str::to_owned)),
        );
        let refuse = |key: String, patch: Option<&Value>| {
            let id = resolve_creation_id(&key, created_ids);
            // Haku hands a Submission off at once, so it can never be unsent.
            let error = if !existing.contains(&id) {
                "notFound"
            } else if patch.and_then(|patch| patch.get("undoStatus")) == Some(&json!("canceled")) {
                "cannotUnsend"
            } else {
                "forbidden"
            };
            (id, json!({"type": error}))
        };
        response.not_updated = arguments
            .update
            .unwrap_or_default()
            .into_iter()
            .map(|(key, patch)| refuse(key, Some(&patch)))
            .collect();
        response.not_destroyed = arguments
            .destroy
            .unwrap_or_default()
            .into_iter()
            .map(|key| refuse(key, None))
            .collect();
        Ok((response, follow_up))
    }

    /// The Submissions named by `update` or `destroy` that this Mail Account has.
    async fn existing_submissions(
        &self,
        arguments: &SubmissionSetArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<HashSet<String>, MethodError> {
        let ids: Vec<_> = arguments
            .update
            .iter()
            .flat_map(Map::keys)
            .chain(arguments.destroy.iter().flatten())
            .map(|id| resolve_creation_id(id, created_ids))
            .collect();
        if ids.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = super::parse_ids(&ids, SubmissionId::from).0;
        let (_, rows) = self
            .databases
            .jmap_submissions(
                self.instance_id,
                self.mail_account_id,
                Some(&ids),
                ids.len(),
            )
            .await
            .map_err(|_cause| unavailable("read_submissions"))?;
        Ok(rows.iter().map(|row| row.id.to_string()).collect())
    }

    async fn accept_creates(
        &self,
        raw_creates: Map<String, Value>,
        created_ids: &Map<String, Value>,
        if_in_state: Option<u64>,
    ) -> Result<(JmapSubmissionCommit, PreparedCreates), MethodError> {
        let unchanged = self.unchanged_submission_state(if_in_state).await?;
        if raw_creates.is_empty() {
            return Ok((unchanged, PreparedCreates::default()));
        }

        let compute = self
            .compute
            .ok_or_else(|| unavailable("start_submission"))?;
        let sender = self
            .databases
            .submission_mail_account(self.instance_id, self.mail_account_id)
            .await
            .map_err(|_cause| unavailable("read_submission_identity"))?
            .ok_or_else(|| MethodError::new(MethodErrorKind::AccountNotFound))?;
        let account = SubmissionAccount {
            instance_id: self.instance_id,
            mail_account_id: self.mail_account_id,
            sender: &sender,
            now: received_at().ok_or_else(|| unavailable("read_clock"))?,
        };
        self.prepare_and_commit(compute, &account, raw_creates, created_ids, if_in_state)
            .await
    }

    async fn unchanged_submission_state(
        &self,
        if_in_state: Option<u64>,
    ) -> Result<JmapSubmissionCommit, MethodError> {
        let (state, _) = self
            .databases
            .change_summary(self.instance_id, self.mail_account_id, None)
            .await
            .map_err(|_cause| unavailable("read_submission_state"))?;
        if if_in_state.is_some_and(|expected| state != expected) {
            return Err(MethodError::new(MethodErrorKind::StateMismatch));
        }
        Ok(JmapSubmissionCommit {
            old_state: state,
            new_state: state,
        })
    }

    async fn prepare_and_commit(
        &self,
        compute: &Compute,
        account: &SubmissionAccount<'_>,
        raw_creates: Map<String, Value>,
        created_ids: &Map<String, Value>,
        if_in_state: Option<u64>,
    ) -> Result<(JmapSubmissionCommit, PreparedCreates), MethodError> {
        // A JSON object has no defined order (RFC 8259 §4).
        let raw_creates: BTreeMap<_, _> = raw_creates.into_iter().collect();
        for _attempt in 0..QUOTA_ATTEMPTS {
            let quota = self
                .databases
                .submission_quota(
                    self.instance_id,
                    self.mail_account_id,
                    account.sender,
                    account.now,
                )
                .await
                .map_err(|_cause| unavailable("read_submission_quota"))?;
            let mut prepared = self
                .prepare_creates(compute, account, &raw_creates, created_ids, quota)
                .await?;
            if prepared.candidates.is_empty() {
                let unchanged = self.unchanged_submission_state(if_in_state).await?;
                return Ok((unchanged, prepared));
            }
            let guard = SubmissionGuard {
                limits: compute.sending_limits,
                if_in_state,
            };
            match self
                .commit_creates(compute, account, &prepared.candidates, &guard)
                .await?
            {
                CommitCreates::Committed(commit) => return Ok((commit, prepared)),
                CommitCreates::QuotaChanged => {}
                CommitCreates::Refused(reason) => {
                    let unchanged = self.unchanged_submission_state(if_in_state).await?;
                    for candidate in prepared.candidates.drain(..) {
                        match map_rejection(reason, compute.max_message_size) {
                            CreateError::Item(refusal) => prepared.rejected.push(Refused {
                                creation_id: candidate.creation_id,
                                id: candidate.stored.id(),
                                refusal,
                            }),
                            CreateError::Method(error) => return Err(error),
                        }
                    }
                    return Ok((unchanged, prepared));
                }
            }
        }
        Err(unavailable("recheck_submission_quota"))
    }

    async fn prepare_creates(
        &self,
        compute: &Compute,
        account: &SubmissionAccount<'_>,
        raw_creates: &BTreeMap<String, Value>,
        created_ids: &Map<String, Value>,
        quota: SubmissionQuota,
    ) -> Result<PreparedCreates, MethodError> {
        let mut prepared = PreparedCreates::default();
        let mut earlier_recipients = 0;
        for (key, value) in raw_creates {
            let id = new_uuid()
                .map(SubmissionId::from)
                .map_err(|_cause| unavailable("assign_submission_id"))?;
            match self
                .prepare_create(
                    compute,
                    account,
                    id,
                    value.clone(),
                    created_ids,
                    (quota, earlier_recipients),
                )
                .await
            {
                Ok((source, stored, derived_envelope)) => {
                    earlier_recipients += stored.recipient_count();
                    let created = created_object(
                        self.mail_account_id.as_str(),
                        &stored.record(account),
                        source,
                        derived_envelope,
                    );
                    prepared.candidates.push(Candidate {
                        creation_id: key.clone(),
                        source,
                        stored,
                        created,
                    });
                }
                Err(CreateError::Item(refusal)) => prepared.rejected.push(Refused {
                    creation_id: key.clone(),
                    id,
                    refusal,
                }),
                Err(CreateError::Method(error)) => return Err(error),
            }
        }
        Ok(prepared)
    }

    async fn prepare_create(
        &self,
        compute: &Compute,
        account: &SubmissionAccount<'_>,
        id: SubmissionId,
        value: Value,
        created_ids: &Map<String, Value>,
        quota: (SubmissionQuota, usize),
    ) -> Result<(SubmissionSource, StoredSubmission, bool), CreateError> {
        let request: SubmissionCreate = serde_json::from_value(value)
            .map_err(|_invalid| invalid_properties(&["identityId", "emailId", "envelope"]))?;
        if resolve_creation_id(&request.identity_id, created_ids) != self.mail_account_id.as_str() {
            return Err(invalid_properties(&["identityId"]));
        }
        let (source, bytes) = self
            .submission_source(&request, created_ids, compute.max_message_size)
            .await?;
        let recipients = envelope_recipients(request.envelope.as_ref(), &bytes, account.sender)
            .map_err(|error| map_envelope_error(error, compute.max_message_size))?;
        let stored = compute
            .prepare_and_store(account, id, recipients, &bytes, b"", Some(quota))
            .await
            .map_err(|reason| map_rejection(reason, compute.max_message_size))?;
        Ok((source, stored, request.envelope.is_none()))
    }

    async fn submission_source(
        &self,
        request: &SubmissionCreate,
        created_ids: &Map<String, Value>,
        max_size: u64,
    ) -> Result<(SubmissionSource, Vec<u8>), CreateError> {
        let id = resolve_creation_id(&request.email_id, created_ids);
        let id = id
            .parse::<uuid::Uuid>()
            .ok()
            .filter(|uuid| uuid.to_string() == id)
            .map(MessageId::from)
            .ok_or_else(|| invalid_properties(&["emailId"]))?;
        let row = self
            .databases
            .emails(self.instance_id, self.mail_account_id, &[id])
            .await
            .map_err(|_cause| unavailable("read_submission_email"))?
            .emails
            .into_iter()
            .next()
            .ok_or_else(|| invalid_properties(&["emailId"]))?;
        if row.size > max_size {
            return Err(map_rejection(SubmissionRejection::TooLarge, max_size));
        }
        let bytes = self
            .message_storage
            .get(self.instance_id, &row.message_object)
            .await
            .map_err(|_cause| unavailable("read_submission_source"))?;
        Ok((
            SubmissionSource {
                email_id: id,
                thread_id: row.thread_id,
            },
            bytes,
        ))
    }

    async fn commit_creates(
        &self,
        compute: &Compute,
        account: &SubmissionAccount<'_>,
        candidates: &[Candidate],
        guard: &SubmissionGuard,
    ) -> Result<CommitCreates, MethodError> {
        let batch: Vec<_> = candidates
            .iter()
            .map(|candidate| NewJmapSubmission {
                submission: candidate.stored.record(account),
                source: candidate.source,
            })
            .collect();
        let ids: Vec<_> = batch.iter().map(|entry| entry.submission.id).collect();
        let outcome = compute
            .flagged_write(
                self.instance_id,
                account.sender.domain(),
                |flag| {
                    self.databases.record_jmap_submissions(
                        self.instance_id,
                        self.mail_account_id,
                        &batch,
                        flag,
                        guard,
                    )
                },
                || {
                    self.databases.recover_jmap_submissions(
                        self.instance_id,
                        self.mail_account_id,
                        &ids,
                    )
                },
            )
            .await;
        match outcome {
            Ok(Some(commit)) => Ok(CommitCreates::Committed(commit)),
            Err(FlaggedWriteError::Write(RecordSubmissionError::QuotaChanged)) => {
                Ok(CommitCreates::QuotaChanged)
            }
            Err(FlaggedWriteError::Flag(reason)) => Ok(CommitCreates::Refused(reason)),
            Err(FlaggedWriteError::Write(RecordSubmissionError::MailAccountChanged)) => Ok(
                CommitCreates::Refused(SubmissionRejection::ForbiddenMailFrom),
            ),
            Ok(None) => {
                tracing::warn!(event = "submission.commit_unknown", instance_id = %self.instance_id, mail_account_id = self.mail_account_id.as_str(), "Submission batch commit could not be determined");
                Err(MethodError::new(MethodErrorKind::ServerPartialFail))
            }
            Err(FlaggedWriteError::Write(RecordSubmissionError::StateMismatch)) => {
                Err(MethodError::new(MethodErrorKind::StateMismatch))
            }
            Err(FlaggedWriteError::Write(_) | FlaggedWriteError::AttemptsExhausted) => {
                Err(unavailable("commit_submissions"))
            }
        }
    }

    /// Logs every refused create and returns the `notCreated` map.
    ///
    /// Called once the batch is settled, so a quota recheck never logs a refusal twice.
    fn report_refusals(&self, rejected: Vec<Refused>) -> Map<String, Value> {
        rejected
            .into_iter()
            .map(|refused| {
                let id = refused.id;
                tracing::info!(
                    event = "submission.rejected", instance_id = %self.instance_id,
                    mail_account_id = self.mail_account_id.as_str(),
                    submission_id = %id, job_id = %id, reason = refused.refusal.reason,
                    "refused JMAP Submission",
                );
                (refused.creation_id, refused.refusal.error)
            })
            .collect()
    }

    /// Reports every committed candidate and returns their source Emails by creation ID.
    fn apply_create_results(
        &self,
        response: &mut SetResponse,
        candidates: Vec<Candidate>,
        created_ids: &mut Map<String, Value>,
    ) -> HashMap<String, MessageId> {
        let mut sources = HashMap::new();
        for candidate in candidates {
            let id = candidate.stored.id();
            tracing::info!(
                event = "submission.accepted", instance_id = %self.instance_id,
                mail_account_id = self.mail_account_id.as_str(),
                submission_id = %id, job_id = %id, "accepted JMAP Submission",
            );
            let key = candidate.creation_id;
            created_ids.insert(key.clone(), Value::String(id.to_string()));
            sources.insert(key.clone(), candidate.source.email_id);
            response.created.insert(key, candidate.created);
        }
        sources
    }
}

/// The server-set properties of a new `EmailSubmission` (RFC 8620 section 5.3).
fn created_object(
    account: &str,
    record: &NewSubmission<'_>,
    source: SubmissionSource,
    derived_envelope: bool,
) -> Value {
    let row = JmapSubmissionRow {
        id: record.id,
        source,
        accepted_at: record.accepted_at,
        sender: record.sender.clone(),
        recipients: record
            .recipients
            .iter()
            .map(|recipient| (recipient.clone(), None))
            .collect(),
    };
    let mut object = submission_object(account, &row);
    if let Value::Object(properties) = &mut object {
        // The client already knows what it set itself.
        properties.remove("identityId");
        properties.remove("emailId");
        if !derived_envelope {
            properties.remove("envelope");
        }
    }
    object
}

fn follow_up(
    arguments: &mut SubmissionSetArguments,
    sources: &HashMap<String, MessageId>,
) -> Option<SetArguments> {
    let updates = arguments.on_success_update_email.take();
    let destroys = arguments.on_success_destroy_email.take();
    let email_id = |reference: &str| {
        reference
            .strip_prefix('#')
            .and_then(|key| sources.get(key))
            .map(ToString::to_string)
    };
    let mut update = Map::new();
    for (reference, patch) in updates.unwrap_or_default() {
        if let Some(id) = email_id(&reference) {
            match (update.get_mut(&id), patch) {
                (Some(Value::Object(previous)), Value::Object(patch)) => previous.extend(patch),
                (_, patch) => {
                    update.insert(id, patch);
                }
            }
        }
    }
    let destroy: Vec<_> = destroys
        .unwrap_or_default()
        .into_iter()
        .filter_map(|reference| email_id(&reference))
        .collect();
    if update.is_empty() && destroy.is_empty() {
        return None;
    }
    Some(SetArguments {
        account_id: arguments.account_id.clone(),
        if_in_state: None,
        create: None,
        update: Some(update),
        destroy: Some(destroy),
    })
}

fn submission_object(account: &str, row: &JmapSubmissionRow) -> Value {
    let recipients = row
        .recipients
        .iter()
        .map(|(address, _)| json!({"email": address, "parameters": null}))
        .collect::<Vec<_>>();
    let status: Map<String, Value> = row
        .recipients
        .iter()
        .map(|(address, delivery)| {
            let (delivered, smtp_reply) = RecipientDelivery::client_status(delivery.as_ref());
            (
                address.to_string(),
                json!({"smtpReply": smtp_reply, "delivered": delivered, "displayed": "unknown"}),
            )
        })
        .collect();
    json!({
        "id": row.id,
        "identityId": account,
        "emailId": row.source.email_id.to_string(),
        "threadId": row.source.thread_id.to_string(),
        "envelope": {"mailFrom": {"email": row.sender, "parameters": null}, "rcptTo": recipients},
        "sendAt": utc_date(row.accepted_at),
        "undoStatus": "final",
        "deliveryStatus": status,
        "dsnBlobIds": [],
        "mdnBlobIds": [],
    })
}

/// Log reason for a create whose properties or Email could not be used.
const INVALID_PROPERTIES_REASON: &str = "invalid_properties";

fn refusal(error: Value, reason: &'static str) -> CreateError {
    CreateError::Item(Refusal { error, reason })
}

fn invalid_properties(properties: &[&str]) -> CreateError {
    refusal(
        json!({"type": "invalidProperties", "properties": properties}),
        INVALID_PROPERTIES_REASON,
    )
}

fn map_envelope_error(error: EnvelopeError, max_size: u64) -> CreateError {
    match error {
        EnvelopeError::Refused(reason) => map_rejection(reason, max_size),
        EnvelopeError::InvalidProperties(error) => item_error(&error, INVALID_PROPERTIES_REASON),
        EnvelopeError::InvalidRecipients(addresses) => refusal(
            json!({"type": "invalidRecipients", "invalidRecipients": addresses}),
            SubmissionRejection::InvalidAddress.as_str(),
        ),
    }
}

fn item_error(error: &SetError, reason: &'static str) -> CreateError {
    refusal(json!(error), reason)
}

fn map_rejection(reason: SubmissionRejection, max_size: u64) -> CreateError {
    let value = match reason {
        SubmissionRejection::InvalidAddress | SubmissionRejection::ForbiddenMailFrom => {
            json!({"type":"forbiddenMailFrom"})
        }
        SubmissionRejection::ForbiddenFrom => json!({"type":"forbiddenFrom"}),
        SubmissionRejection::NoRecipients => json!({"type":"noRecipients"}),
        SubmissionRejection::TooManyRecipients => {
            json!({"type":"tooManyRecipients","maxRecipients":MAX_SUBMISSION_RECIPIENTS})
        }
        SubmissionRejection::TooLarge => json!({"type":"tooLarge","maxSize":max_size}),
        SubmissionRejection::BareLineEnding => {
            return item_error(
                &SetError::invalid_email(
                    "the Email contains a bare CR or LF; line endings must be CRLF",
                ),
                reason.as_str(),
            );
        }
        SubmissionRejection::RateLimit => json!({"type":"rateLimit"}),
        SubmissionRejection::Unavailable => {
            return CreateError::Method(unavailable("prepare_submission"));
        }
        SubmissionRejection::NoActivation
        | SubmissionRejection::NotVerified
        | SubmissionRejection::MissingConnection
        | SubmissionRejection::SettingsMismatch
        | SubmissionRejection::SecretMismatch
        | SubmissionRejection::DkimNoActiveSelector
        | SubmissionRejection::DkimKekMissing
        | SubmissionRejection::DkimKekMismatch
        | SubmissionRejection::DkimUnavailable => json!({
            "type":"forbiddenToSend", "description": reason.as_str(),
        }),
    };
    refusal(value, reason.as_str())
}

fn unavailable(stage: &'static str) -> MethodError {
    tracing::warn!(
        event = "submission.dependency_failed",
        stage,
        "JMAP Submission dependency unavailable"
    );
    MethodError::new(MethodErrorKind::ServerUnavailable)
}
