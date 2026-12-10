//! The JMAP methods, run for one signed-in mail account of one instance.

mod content_filter;
mod query_changes;
mod submission;
mod write;

use std::{
    collections::{HashMap, HashSet},
    fmt::Display,
};

use haku_core::message::{MessageId, ThreadId};
use haku_protocol::jmap::{
    CORE_CAPABILITY, Limits, MAIL_CAPABILITY, SUBMISSION_CAPABILITY,
    changes::{ChangesArguments, LoggedChange, page},
    email::{EmailGetArguments, EmailRecord},
    query::{
        Comparator, EmailCondition, Filter, GetArguments, MailboxCondition, Operator,
        QueryArguments, parse_filter, parse_utc_date,
    },
    request::{
        Arguments, Invocation, MethodError, MethodErrorKind, Request, Response, decode_arguments,
        resolve_references,
    },
    session::COLLATION,
    set::resolve_creation_id,
    state::State,
};
use haku_storage::{
    ChangeLog, DataType, EmailFilter, EmailQuery, EmailSort, EmailSortProperty, InstanceDatabases,
    InstanceId, MailAccountId, MailboxRow, MessageStorage,
};
use serde_json::{Map, Value, json};

/// The Mailbox properties (RFC 8621 section 2).
const MAILBOX_PROPERTIES: [&str; 11] = [
    "id",
    "name",
    "parentId",
    "role",
    "sortOrder",
    "totalEmails",
    "unreadEmails",
    "totalThreads",
    "unreadThreads",
    "myRights",
    "isSubscribed",
];

/// The Mailbox properties a delivery changes, reported by `Mailbox/changes`.
const MAILBOX_COUNTS: [&str; 4] = [
    "totalEmails",
    "unreadEmails",
    "totalThreads",
    "unreadThreads",
];

/// The Thread properties (RFC 8621 section 3).
const THREAD_PROPERTIES: [&str; 2] = ["id", "emailIds"];

/// One signed-in mail account and the stores its data lives in.
pub(crate) struct Reader<'a> {
    pub(crate) databases: &'a InstanceDatabases,
    pub(crate) compute: Option<&'a crate::Compute>,
    pub(crate) message_storage: &'a MessageStorage,
    pub(crate) registry: Option<&'a sqlx::PgPool>,
    pub(crate) instance_id: InstanceId,
    pub(crate) mail_account_id: &'a MailAccountId,
    pub(crate) limits: &'a Limits,
}

/// Runs each call in order, resolving its references against earlier responses.
pub(crate) async fn execute(
    mail: &Reader<'_>,
    request: Request,
    session_state: String,
) -> Response {
    let using = Using {
        core: request.uses(CORE_CAPABILITY),
        mail: request.uses(MAIL_CAPABILITY),
        submission: request.uses(SUBMISSION_CAPABILITY),
    };
    let had_created_ids = request.created_ids.is_some();
    let mut created_ids = request.created_ids.unwrap_or_default();
    let initial_created_len = created_ids.len();
    let mut responses: Vec<Invocation> = Vec::with_capacity(request.method_calls.len());
    for call in request.method_calls {
        let result = match resolve_references(call.arguments, &responses) {
            Ok(arguments) if call.name == "EmailSubmission/set" && using.submission => {
                match Box::pin(mail.submission_set_call(&call.call_id, arguments, &mut created_ids))
                    .await
                {
                    Ok(replies) => {
                        responses.extend(replies);
                        continue;
                    }
                    Err(error) => Err(error),
                }
            }
            Ok(arguments) => {
                mail.call(&call.name, arguments, using, &mut created_ids)
                    .await
            }
            Err(error) => Err(error),
        };
        responses.push(match result {
            Ok(arguments) => Invocation {
                name: call.name,
                arguments,
                call_id: call.call_id,
            },
            Err(error) => error.into_invocation(call.call_id),
        });
    }
    let created_ids =
        (had_created_ids || created_ids.len() > initial_created_len).then_some(created_ids);
    Response {
        method_responses: responses,
        created_ids,
        session_state,
    }
}

/// The capabilities the request listed in `using`.
#[derive(Clone, Copy, Debug)]
struct Using {
    core: bool,
    mail: bool,
    submission: bool,
}

impl Using {
    fn supports(self, name: &str) -> bool {
        // RFC 8620 section 3.6.2: a method whose capability is not in `using` is unknown.
        match name {
            "Core/echo" => self.core,
            "Identity/get"
            | "Identity/set"
            | "Identity/changes"
            | "EmailSubmission/get"
            | "EmailSubmission/changes" => self.submission,
            "Mailbox/get"
            | "Mailbox/changes"
            | "Mailbox/query"
            | "Mailbox/set"
            | "Thread/get"
            | "Thread/changes"
            | "Email/get"
            | "Email/changes"
            | "Email/query"
            | "Email/set"
            | "Email/import"
            | "Email/queryChanges"
            | "Mailbox/queryChanges" => self.mail,
            _ => false,
        }
    }
}

impl Reader<'_> {
    async fn call(
        &self,
        name: &str,
        arguments: Arguments,
        using: Using,
        created_ids: &mut Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        if !using.supports(name) {
            return Err(MethodError::new(MethodErrorKind::UnknownMethod));
        }
        match name {
            "Core/echo" => Ok(arguments),
            "Identity/get" | "Identity/set" | "Identity/changes" => {
                self.identity_call(name, arguments, created_ids).await
            }
            "EmailSubmission/get" => {
                self.submission_get(decode_arguments(arguments)?, created_ids)
                    .await
            }
            "EmailSubmission/changes" => {
                self.changes(
                    &decode_arguments(arguments)?,
                    DataType::EmailSubmission,
                    None,
                )
                .await
            }
            "Mailbox/get" => {
                self.mailbox_get(decode_arguments(arguments)?, created_ids)
                    .await
            }
            "Mailbox/changes" => {
                let arguments = decode_arguments(arguments)?;
                self.changes(&arguments, DataType::Mailbox, Some(&MAILBOX_COUNTS))
                    .await
            }
            "Mailbox/query" => {
                self.mailbox_query(decode_arguments(arguments)?, created_ids)
                    .await
            }
            "Mailbox/set" | "Email/set" | "Email/import" => {
                self.write_call(name, arguments, created_ids).await
            }
            "Thread/get" => self.thread_get(decode_arguments(arguments)?).await,
            "Thread/changes" => {
                self.changes(&decode_arguments(arguments)?, DataType::Thread, None)
                    .await
            }
            "Email/get" => {
                self.email_get(decode_arguments(arguments)?, created_ids)
                    .await
            }
            "Email/changes" => {
                self.changes(&decode_arguments(arguments)?, DataType::Email, None)
                    .await
            }
            "Email/query" => {
                self.email_query(decode_arguments(arguments)?, created_ids)
                    .await
            }
            "Email/queryChanges" | "Mailbox/queryChanges" => {
                self.query_changes(
                    decode_arguments(arguments)?,
                    created_ids,
                    query_changes::data_type(name),
                )
                .await
            }
            _ => Err(MethodError::new(MethodErrorKind::UnknownMethod)),
        }
    }

    /// Only the signed-in mail account's own data is readable.
    fn check_account(&self, account_id: &str) -> Result<(), MethodError> {
        if account_id == self.mail_account_id.as_str() {
            Ok(())
        } else {
            Err(MethodError::new(MethodErrorKind::AccountNotFound))
        }
    }

    fn check_get_size(&self, ids: Option<&Vec<String>>) -> Result<(), MethodError> {
        if ids.is_some_and(|ids| ids.len() > self.limits.max_objects_in_get) {
            return Err(MethodError::described(
                MethodErrorKind::RequestTooLarge,
                "more IDs than maxObjectsInGet",
            ));
        }
        Ok(())
    }

    async fn mailbox_get(
        &self,
        arguments: GetArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let properties = properties(arguments.properties, &MAILBOX_PROPERTIES)?;
        let snapshot = self
            .databases
            .mailboxes(self.instance_id, self.mail_account_id)
            .await
            .map_err(|cause| server_fail_caused_by("cannot read mailboxes", cause))?;
        let mut not_found = Vec::new();
        let rows: Vec<&MailboxRow> = match &arguments.ids {
            None => snapshot.mailboxes.iter().collect(),
            Some(ids) => ids
                .iter()
                .filter_map(|raw_id| {
                    let resolved = resolve_creation_id(raw_id, created_ids);
                    let row = snapshot.mailboxes.iter().find(|row| row.id == resolved);
                    if row.is_none() {
                        not_found.push(raw_id.clone());
                    }
                    row
                })
                .collect(),
        };
        let list = rows
            .into_iter()
            .map(|row| select(&mailbox_object(row), &properties))
            .collect();
        Ok(get_response(
            &arguments.account_id,
            State::new(snapshot.change_counter),
            list,
            not_found,
        ))
    }

    async fn mailbox_query(
        &self,
        arguments: QueryArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        let (state, ids, can_calculate_changes) =
            self.mailbox_query_result(&arguments, created_ids).await?;
        let mut response = arguments.window(ids)?.into_arguments(
            &arguments.account_id,
            state,
            arguments.calculate_total,
        );
        response.insert("canCalculateChanges".into(), can_calculate_changes.into());
        Ok(response)
    }

    async fn mailbox_query_result(
        &self,
        arguments: &QueryArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<(State, Vec<String>, bool), MethodError> {
        self.check_account(&arguments.account_id)?;
        let filter = arguments
            .filter
            .clone()
            .map(parse_filter::<MailboxCondition>)
            .transpose()?;
        let sort = mailbox_sort(arguments.sort.as_deref().unwrap_or_default())?;
        let snapshot = self
            .databases
            .mailboxes(self.instance_id, self.mail_account_id)
            .await
            .map_err(|cause| server_fail_caused_by("cannot read mailboxes", cause))?;
        let by_id: HashMap<&str, &MailboxRow> = snapshot
            .mailboxes
            .iter()
            .map(|row| (row.id.as_str(), row))
            .collect();
        let mut rows: Vec<&MailboxRow> = snapshot
            .mailboxes
            .iter()
            .filter(|row| {
                filter.as_ref().is_none_or(|filter| {
                    if arguments.filter_as_tree {
                        mailbox_matches_tree(row, filter, &by_id, created_ids)
                    } else {
                        mailbox_matches(row, filter, created_ids)
                    }
                })
            })
            .collect();
        let ids = if arguments.sort_as_tree {
            sort_mailboxes_as_tree(&rows, &sort)
        } else {
            sort_mailbox_slice(&mut rows, &sort);
            rows.into_iter().map(|row| row.id.clone()).collect()
        };
        Ok((
            State::new(snapshot.change_counter),
            ids,
            !arguments.sort_as_tree && !arguments.filter_as_tree,
        ))
    }

    async fn thread_get(&self, arguments: GetArguments) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let properties = properties(arguments.properties, &THREAD_PROPERTIES)?;
        let ids = match arguments.ids {
            Some(ids) => ids,
            None => self.all_email_ids(true).await?,
        };
        self.check_get_size(Some(&ids))?;
        let (thread_ids, mut not_found) = parse_ids(&ids, ThreadId::from);
        let snapshot = self
            .databases
            .threads(self.instance_id, self.mail_account_id, &thread_ids)
            .await
            .map_err(|cause| server_fail_caused_by("cannot read threads", cause))?;
        let found: Vec<String> = snapshot
            .threads
            .iter()
            .map(|(id, _)| id.to_string())
            .collect();
        not_found.extend(
            thread_ids
                .iter()
                .map(ToString::to_string)
                .filter(|id| !found.contains(id)),
        );
        let list = snapshot
            .threads
            .iter()
            .map(|(id, emails)| {
                let thread = json!({
                    "id": id.to_string(),
                    "emailIds": emails.iter().map(ToString::to_string).collect::<Vec<_>>(),
                });
                select(&thread, &properties)
            })
            .collect();
        Ok(get_response(
            &arguments.account_id,
            State::new(snapshot.change_counter),
            list,
            not_found,
        ))
    }

    async fn email_get(
        &self,
        arguments: EmailGetArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let projection = arguments.projection()?;
        let raw_ids = match arguments.ids.as_ref() {
            Some(ids) => ids.clone(),
            None => self.all_email_ids(false).await?,
        };
        self.check_get_size(Some(&raw_ids))?;
        let resolved_ids: Vec<String> = raw_ids
            .iter()
            .map(|id| resolve_creation_id(id, created_ids))
            .collect();
        let (message_ids, mut not_found) = parse_ids(&resolved_ids, MessageId::from);
        let snapshot = self
            .databases
            .emails(self.instance_id, self.mail_account_id, &message_ids)
            .await
            .map_err(|cause| server_fail_caused_by("cannot read messages", cause))?;
        let found: Vec<String> = snapshot
            .emails
            .iter()
            .map(|row| row.id.to_string())
            .collect();
        not_found.extend(
            message_ids
                .iter()
                .map(ToString::to_string)
                .filter(|id| !found.contains(id)),
        );
        let mut list = Vec::with_capacity(snapshot.emails.len());
        for (row, id) in snapshot.emails.iter().zip(&found) {
            let message = if projection.needs_message() {
                let bytes = self
                    .message_storage
                    .get(self.instance_id, &row.message_object)
                    .await
                    .map_err(|cause| {
                        server_fail_caused_by("cannot read a message object", cause)
                    })?;
                Some(bytes)
            } else {
                None
            };
            let thread_id = row.thread_id.to_string();
            let record = EmailRecord {
                id,
                blob_id: row.message_object.as_str(),
                thread_id: &thread_id,
                mailbox_ids: &row.mailbox_ids,
                keywords: &row.keywords,
                size: row.size,
                received_at: row.received_at,
            };
            list.push(Value::Object(projection.email(&record, message.as_deref())));
        }
        Ok(get_response(
            &arguments.account_id,
            State::new(snapshot.change_counter),
            list,
            not_found,
        ))
    }

    async fn all_email_ids(&self, threads: bool) -> Result<Vec<String>, MethodError> {
        let result = self
            .databases
            .query_emails(
                self.instance_id,
                self.mail_account_id,
                &EmailQuery {
                    filter: None,
                    sort: Vec::new(),
                    collapse_threads: threads,
                },
            )
            .await
            .map_err(|cause| server_fail_caused_by("cannot list messages", cause))?;
        Ok(result
            .emails
            .into_iter()
            .map(|(email, thread)| {
                if threads {
                    thread.to_string()
                } else {
                    email.to_string()
                }
            })
            .collect())
    }

    async fn email_query(
        &self,
        arguments: QueryArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<Arguments, MethodError> {
        let (state, ids, can_calculate_changes) =
            self.email_query_result(&arguments, created_ids).await?;
        let mut response = arguments.window(ids)?.into_arguments(
            &arguments.account_id,
            state,
            arguments.calculate_total,
        );
        response.insert("canCalculateChanges".into(), can_calculate_changes.into());
        Ok(response)
    }

    async fn email_query_result(
        &self,
        arguments: &QueryArguments,
        created_ids: &Map<String, Value>,
    ) -> Result<(State, Vec<String>, bool), MethodError> {
        self.check_account(&arguments.account_id)?;
        let parsed_filter = arguments
            .filter
            .clone()
            .map(parse_filter::<EmailCondition>)
            .transpose()?;
        if let Some(filter) = &parsed_filter {
            content_filter::validate(filter)?;
        }
        let needs_content = parsed_filter
            .as_ref()
            .is_some_and(content_filter::needs_content);
        let filter = if needs_content {
            None
        } else {
            parsed_filter
                .as_ref()
                .map(|filter| email_filter(filter, created_ids))
                .transpose()?
        };
        let sort = arguments
            .sort
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(email_sort)
            .collect::<Result<_, _>>()?;
        let result = self
            .databases
            .query_emails(
                self.instance_id,
                self.mail_account_id,
                &EmailQuery {
                    filter,
                    sort,
                    collapse_threads: arguments.collapse_threads && !needs_content,
                },
            )
            .await
            .map_err(|cause| server_fail_caused_by("cannot query messages", cause))?;
        let ids = if needs_content {
            let message_ids: Vec<_> = result.emails.iter().map(|(id, _)| *id).collect();
            let snapshot = self
                .databases
                .emails(self.instance_id, self.mail_account_id, &message_ids)
                .await
                .map_err(|cause| server_fail_caused_by("cannot read messages", cause))?;
            if snapshot.change_counter != result.change_counter {
                return Err(server_fail("messages changed while evaluating the query"));
            }
            let needs_message = parsed_filter
                .as_ref()
                .is_some_and(content_filter::needs_message);
            let mut ids = Vec::new();
            let mut threads = HashSet::new();
            for row in &snapshot.emails {
                let bytes = if needs_message {
                    self.message_storage
                        .get(self.instance_id, &row.message_object)
                        .await
                        .map_err(|cause| {
                            server_fail_caused_by("cannot read a message object", cause)
                        })?
                } else {
                    Vec::new()
                };
                if parsed_filter.as_ref().is_some_and(|filter| {
                    content_filter::matches(filter, row, &snapshot.emails, &bytes, created_ids)
                }) && (!arguments.collapse_threads || threads.insert(row.thread_id))
                {
                    ids.push(row.id.to_string());
                }
            }
            ids
        } else {
            result.emails.iter().map(|(id, _)| id.to_string()).collect()
        };
        Ok((
            State::new(result.change_counter),
            ids,
            !arguments.collapse_threads
                && !parsed_filter
                    .as_ref()
                    .is_some_and(content_filter::has_thread_keyword),
        ))
    }

    async fn changes(
        &self,
        arguments: &ChangesArguments,
        data_type: DataType,
        counts: Option<&[&str]>,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        let since = arguments.since()?;
        let ChangeLog {
            change_counter,
            entries,
        } = self
            .databases
            .changes(
                self.instance_id,
                self.mail_account_id,
                data_type,
                since.change_counter(),
            )
            .await
            .map_err(|cause| server_fail_caused_by("cannot read the change log", cause))?;
        let log: Vec<LoggedChange> = entries
            .into_iter()
            .map(|entry| LoggedChange {
                change: entry.change,
                entity_id: entry.entity_id,
                created_at: entry.created_at,
                counts_only: entry.counts_only,
                destroyed: entry.destroyed,
            })
            .collect();
        Ok(page(
            since,
            State::new(change_counter),
            &log,
            arguments.max_changes,
        )?
        .into_arguments(&arguments.account_id, counts))
    }
}

/// Logs a server failure that has no underlying error, and returns the method error to send.
fn server_fail(message: &'static str) -> MethodError {
    tracing::error!(event = "jmap.server_fail", message);
    MethodError::new(MethodErrorKind::ServerFail)
}

/// Logs a server failure with the error that caused it, and returns the method error to send.
fn server_fail_caused_by(message: &'static str, cause: impl Display) -> MethodError {
    tracing::error!(event = "jmap.server_fail", %cause, message);
    MethodError::new(MethodErrorKind::ServerFail)
}

/// Checks requested properties against the type's, always including `id`.
fn properties(requested: Option<Vec<String>>, all: &[&str]) -> Result<Vec<String>, MethodError> {
    let Some(mut requested) = requested else {
        return Ok(all.iter().map(|property| (*property).to_owned()).collect());
    };
    if let Some(unknown) = requested
        .iter()
        .find(|property| !all.contains(&property.as_str()))
    {
        return Err(MethodError::invalid_arguments(format!(
            "unknown property {unknown}"
        )));
    }
    if !requested.iter().any(|property| property == "id") {
        requested.insert(0, "id".into());
    }
    Ok(requested)
}

fn select(object: &Value, properties: &[String]) -> Value {
    Value::Object(
        properties
            .iter()
            .map(|property| (property.clone(), object[property.as_str()].clone()))
            .collect(),
    )
}

/// Parses client IDs; IDs that cannot be the server's are reported not found.
fn parse_ids<T>(ids: &[String], from: impl Fn(uuid::Uuid) -> T) -> (Vec<T>, Vec<String>) {
    let mut parsed = Vec::new();
    let mut not_found = Vec::new();
    for id in ids {
        match uuid::Uuid::try_parse(id) {
            // Only the hyphenated lowercase form is an ID this server hands out.
            Ok(uuid) if uuid.to_string() == *id => parsed.push(from(uuid)),
            Ok(_) | Err(_) => not_found.push(id.clone()),
        }
    }
    (parsed, not_found)
}

fn get_response(
    account_id: &str,
    state: State,
    list: Vec<Value>,
    not_found: Vec<String>,
) -> Arguments {
    let mut arguments = Map::new();
    arguments.insert("accountId".into(), account_id.into());
    arguments.insert("state".into(), state.to_string().into());
    arguments.insert("list".into(), list.into());
    arguments.insert("notFound".into(), not_found.into());
    arguments
}

fn mailbox_object(row: &MailboxRow) -> Value {
    let is_inbox = row.role.as_deref() == Some("inbox");
    json!({
        "id": row.id,
        "name": row.name,
        "parentId": row.parent_id,
        "role": row.role,
        "sortOrder": row.sort_order,
        "totalEmails": row.total_emails,
        "unreadEmails": row.unread_emails,
        "totalThreads": row.total_threads,
        "unreadThreads": row.unread_threads,
        "myRights": {
            "mayReadItems": true,
            "mayAddItems": true,
            "mayRemoveItems": true,
            "maySetSeen": true,
            "maySetKeywords": true,
            "mayCreateChild": true,
            "mayRename": !is_inbox,
            "mayDelete": !is_inbox,
            "maySubmit": true,
        },
        "isSubscribed": row.is_subscribed,
    })
}

fn mailbox_matches_tree(
    row: &MailboxRow,
    filter: &Filter<MailboxCondition>,
    by_id: &HashMap<&str, &MailboxRow>,
    created_ids: &Map<String, Value>,
) -> bool {
    let mut cursor = Some(row);
    let mut visited = HashSet::new();
    while let Some(current) = cursor {
        if !visited.insert(current.id.as_str()) {
            return false;
        }
        if !mailbox_matches(current, filter, created_ids) {
            return false;
        }
        cursor = current
            .parent_id
            .as_deref()
            .and_then(|parent_id| by_id.get(parent_id).copied());
    }
    true
}

fn mailbox_matches(
    row: &MailboxRow,
    filter: &Filter<MailboxCondition>,
    created_ids: &Map<String, Value>,
) -> bool {
    match filter {
        Filter::Operator(operator) => {
            let mut matches = operator
                .conditions
                .iter()
                .map(|filter| mailbox_matches(row, filter, created_ids));
            match operator.operator {
                Operator::And => matches.all(|matched| matched),
                Operator::Or => matches.any(|matched| matched),
                Operator::Not => !matches.any(|matched| matched),
            }
        }
        Filter::Condition(condition) => {
            let parent_matches = condition.parent_id.as_ref().is_none_or(|expected| {
                let resolved = expected
                    .as_deref()
                    .map(|id| resolve_creation_id(id, created_ids));
                row.parent_id.as_deref() == resolved.as_deref()
            });
            parent_matches
                && condition.name.as_ref().is_none_or(|name| {
                    row.name
                        .to_ascii_lowercase()
                        .contains(&name.to_ascii_lowercase())
                })
                && condition
                    .role
                    .as_ref()
                    .is_none_or(|role| row.role.as_deref() == role.as_deref())
                && condition
                    .has_any_role
                    .is_none_or(|has_role| row.role.is_some() == has_role)
                && condition
                    .is_subscribed
                    .is_none_or(|subscribed| row.is_subscribed == subscribed)
        }
    }
}

#[derive(Clone, Copy)]
enum MailboxSortField {
    SortOrder,
    Name,
}

#[derive(Clone, Copy)]
struct MailboxSortCriterion {
    field: MailboxSortField,
    is_ascending: bool,
}

fn mailbox_sort(sort: &[Comparator]) -> Result<Vec<MailboxSortCriterion>, MethodError> {
    let mut criteria = Vec::with_capacity(sort.len());
    for comparator in sort {
        check_collation(comparator)?;
        let field = match comparator.property.as_str() {
            "sortOrder" => MailboxSortField::SortOrder,
            "name" => MailboxSortField::Name,
            _ => return Err(unsupported_sort(&comparator.property)),
        };
        criteria.push(MailboxSortCriterion {
            field,
            is_ascending: comparator.is_ascending,
        });
    }
    Ok(criteria)
}

fn sort_mailbox_slice(rows: &mut [&MailboxRow], criteria: &[MailboxSortCriterion]) {
    if criteria.is_empty() {
        return;
    }
    rows.sort_by(|left, right| compare_mailboxes(left, right, criteria));
}

fn compare_mailboxes(
    left: &MailboxRow,
    right: &MailboxRow,
    criteria: &[MailboxSortCriterion],
) -> std::cmp::Ordering {
    for criterion in criteria {
        let ordering = match criterion.field {
            MailboxSortField::SortOrder => left.sort_order.cmp(&right.sort_order),
            MailboxSortField::Name => left
                .name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase()),
        };
        let ordering = if criterion.is_ascending {
            ordering
        } else {
            ordering.reverse()
        };
        if ordering != std::cmp::Ordering::Equal {
            return ordering;
        }
    }
    left.name.cmp(&right.name)
}

fn sort_mailboxes_as_tree(rows: &[&MailboxRow], criteria: &[MailboxSortCriterion]) -> Vec<String> {
    let included: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
    let mut by_parent: HashMap<Option<&str>, Vec<&MailboxRow>> = HashMap::new();
    for row in rows {
        let parent = row
            .parent_id
            .as_deref()
            .filter(|parent| included.contains(parent));
        by_parent.entry(parent).or_default().push(*row);
    }
    for siblings in by_parent.values_mut() {
        sort_mailbox_slice(siblings, criteria);
    }
    let mut ordered = Vec::with_capacity(rows.len());
    let mut stack: Vec<&MailboxRow> = Vec::new();
    if let Some(roots) = by_parent.get(&None) {
        for root in roots.iter().rev() {
            stack.push(*root);
        }
    }
    while let Some(node) = stack.pop() {
        ordered.push(node.id.clone());
        if let Some(children) = by_parent.get(&Some(node.id.as_str())) {
            for child in children.iter().rev() {
                stack.push(*child);
            }
        }
    }
    ordered
}

fn email_sort(comparator: &Comparator) -> Result<EmailSort, MethodError> {
    check_collation(comparator)?;
    let property = match comparator.property.as_str() {
        "receivedAt" => EmailSortProperty::ReceivedAt,
        "size" => EmailSortProperty::Size,
        "subject" => EmailSortProperty::Subject,
        _ => return Err(unsupported_sort(&comparator.property)),
    };
    Ok(EmailSort {
        property,
        is_ascending: comparator.is_ascending,
    })
}

fn check_collation(comparator: &Comparator) -> Result<(), MethodError> {
    match comparator.collation.as_deref() {
        None => Ok(()),
        Some(collation) if collation == COLLATION => Ok(()),
        Some(collation) => Err(MethodError::described(
            MethodErrorKind::UnsupportedSort,
            format!("the collation {collation} is not supported"),
        )),
    }
}

fn unsupported_sort(property: &str) -> MethodError {
    MethodError::described(
        MethodErrorKind::UnsupportedSort,
        format!("sorting on {property} is not supported"),
    )
}

fn email_filter(
    filter: &Filter<EmailCondition>,
    created_ids: &Map<String, Value>,
) -> Result<EmailFilter, MethodError> {
    match filter {
        Filter::Operator(operator) => {
            let filters = operator
                .conditions
                .iter()
                .map(|child| email_filter(child, created_ids))
                .collect::<Result<_, _>>()?;
            Ok(match operator.operator {
                Operator::And => EmailFilter::And(filters),
                Operator::Or => EmailFilter::Or(filters),
                Operator::Not => EmailFilter::Not(filters),
            })
        }
        Filter::Condition(condition) => email_condition(condition, created_ids),
    }
}

/// A condition with several properties matches when all of them do (RFC 8621 section 4.4.1).
fn email_condition(
    condition: &EmailCondition,
    created_ids: &Map<String, Value>,
) -> Result<EmailFilter, MethodError> {
    let mut all = Vec::new();
    if let Some(mailbox_id) = &condition.in_mailbox {
        all.push(EmailFilter::InMailbox(resolve_creation_id(
            mailbox_id,
            created_ids,
        )));
    }
    if let Some(mailbox_ids) = &condition.in_mailbox_other_than {
        let resolved = mailbox_ids
            .iter()
            .map(|id| resolve_creation_id(id, created_ids))
            .collect();
        all.push(EmailFilter::InMailboxOtherThan(resolved));
    }
    if let Some(before) = &condition.before {
        all.push(EmailFilter::Before(parse_utc_date(before)?));
    }
    if let Some(after) = &condition.after {
        all.push(EmailFilter::After(parse_utc_date(after)?));
    }
    if let Some(size) = condition.min_size {
        all.push(EmailFilter::MinSize(size));
    }
    if let Some(size) = condition.max_size {
        all.push(EmailFilter::MaxSize(size));
    }
    if let Some(keyword) = &condition.has_keyword {
        all.push(EmailFilter::HasKeyword(keyword.clone()));
    }
    if let Some(keyword) = &condition.not_keyword {
        all.push(EmailFilter::NotKeyword(keyword.clone()));
    }
    if let Some(subject) = &condition.subject {
        all.push(EmailFilter::Subject(subject.clone()));
    }
    Ok(EmailFilter::And(all))
}

#[cfg(test)]
mod tests;
