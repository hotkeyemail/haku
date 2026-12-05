//! The JMAP methods, run for one signed-in mail account of one instance.

use haku_core::message::{MessageId, ThreadId};
use haku_protocol::jmap::{
    CORE_CAPABILITY, Limits, MAIL_CAPABILITY,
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
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    pub(crate) databases: &'a InstanceDatabases,
    pub(crate) message_storage: &'a MessageStorage,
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
    };
    let mut responses: Vec<Invocation> = Vec::with_capacity(request.method_calls.len());
    for call in request.method_calls {
        let result = match resolve_references(call.arguments, &responses) {
            Ok(arguments) => mail.call(&call.name, arguments, using).await,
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
    Response {
        method_responses: responses,
        created_ids: request.created_ids,
        session_state,
    }
}

/// The capabilities the request listed in `using`.
#[derive(Clone, Copy, Debug)]
struct Using {
    core: bool,
    mail: bool,
}

impl Reader<'_> {
    async fn call(
        &self,
        name: &str,
        arguments: Arguments,
        using: Using,
    ) -> Result<Arguments, MethodError> {
        // RFC 8620 section 3.6.2: a method whose capability is not in `using` is unknown.
        let available = match name {
            "Core/echo" => using.core,
            "Mailbox/get" | "Mailbox/changes" | "Mailbox/query" | "Thread/get"
            | "Thread/changes" | "Email/get" | "Email/changes" | "Email/query" => using.mail,
            _ => false,
        };
        if !available {
            return Err(MethodError::new(MethodErrorKind::UnknownMethod));
        }
        match name {
            "Core/echo" => Ok(arguments),
            "Mailbox/get" => self.mailbox_get(decode_arguments(arguments)?).await,
            "Mailbox/changes" => {
                let arguments = decode_arguments(arguments)?;
                self.changes(&arguments, DataType::Mailbox, Some(&MAILBOX_COUNTS))
                    .await
            }
            "Mailbox/query" => self.mailbox_query(decode_arguments(arguments)?).await,
            "Thread/get" => self.thread_get(decode_arguments(arguments)?).await,
            "Thread/changes" => {
                self.changes(&decode_arguments(arguments)?, DataType::Thread, None)
                    .await
            }
            "Email/get" => self.email_get(decode_arguments(arguments)?).await,
            "Email/changes" => {
                self.changes(&decode_arguments(arguments)?, DataType::Email, None)
                    .await
            }
            "Email/query" => self.email_query(decode_arguments(arguments)?).await,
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

    async fn mailbox_get(&self, arguments: GetArguments) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let properties = properties(arguments.properties, &MAILBOX_PROPERTIES)?;
        let snapshot = self
            .databases
            .mailboxes(self.instance_id, self.mail_account_id)
            .await
            .map_err(|_storage_error| server_fail("cannot read mailboxes"))?;
        let mut not_found = Vec::new();
        let rows: Vec<&MailboxRow> = match &arguments.ids {
            None => snapshot.mailboxes.iter().collect(),
            Some(ids) => ids
                .iter()
                .filter_map(|id| {
                    let row = snapshot.mailboxes.iter().find(|row| &row.id == id);
                    if row.is_none() {
                        not_found.push(id.clone());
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

    async fn mailbox_query(&self, arguments: QueryArguments) -> Result<Arguments, MethodError> {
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
            .map_err(|_storage_error| server_fail("cannot read mailboxes"))?;
        let mut rows: Vec<&MailboxRow> = snapshot
            .mailboxes
            .iter()
            .filter(|row| {
                filter
                    .as_ref()
                    .is_none_or(|filter| mailbox_matches(row, filter))
            })
            .collect();
        // Every Mailbox has sortOrder 0 and no parent, so only the name orders them.
        if let Some(ascending) = sort {
            rows.sort_by_key(|row| row.name.to_ascii_lowercase());
            if !ascending {
                rows.reverse();
            }
        }
        let ids = rows.into_iter().map(|row| row.id.clone()).collect();
        Ok(arguments.window(ids)?.into_arguments(
            &arguments.account_id,
            State::new(snapshot.change_counter),
            arguments.calculate_total,
        ))
    }

    async fn thread_get(&self, arguments: GetArguments) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let properties = properties(arguments.properties, &THREAD_PROPERTIES)?;
        let ids = arguments.ids.ok_or_else(|| {
            MethodError::described(MethodErrorKind::RequestTooLarge, "list the Thread IDs")
        })?;
        let (thread_ids, mut not_found) = parse_ids(&ids, ThreadId::from);
        let snapshot = self
            .databases
            .threads(self.instance_id, self.mail_account_id, &thread_ids)
            .await
            .map_err(|_storage_error| server_fail("cannot read threads"))?;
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

    async fn email_get(&self, arguments: EmailGetArguments) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        self.check_get_size(arguments.ids.as_ref())?;
        let projection = arguments.projection()?;
        let ids = arguments.ids.as_ref().ok_or_else(|| {
            MethodError::described(MethodErrorKind::RequestTooLarge, "list the Email IDs")
        })?;
        let (message_ids, mut not_found) = parse_ids(ids, MessageId::from);
        let snapshot = self
            .databases
            .emails(self.instance_id, self.mail_account_id, &message_ids)
            .await
            .map_err(|_storage_error| server_fail("cannot read messages"))?;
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
                    .map_err(|_storage_error| server_fail("cannot read a message object"))?;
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

    async fn email_query(&self, arguments: QueryArguments) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        let filter = arguments
            .filter
            .clone()
            .map(parse_filter::<EmailCondition>)
            .transpose()?
            .map(|filter| email_filter(&filter))
            .transpose()?;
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
                    collapse_threads: arguments.collapse_threads,
                },
            )
            .await
            .map_err(|_storage_error| server_fail("cannot query messages"))?;
        let ids = result.emails.iter().map(|(id, _)| id.to_string()).collect();
        Ok(arguments.window(ids)?.into_arguments(
            &arguments.account_id,
            State::new(result.change_counter),
            arguments.calculate_total,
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
            .map_err(|_storage_error| server_fail("cannot read the change log"))?;
        let log: Vec<LoggedChange> = entries
            .into_iter()
            .map(|entry| LoggedChange {
                change: entry.change,
                entity_id: entry.entity_id,
                created_at: entry.created_at,
                counts_only: entry.counts_only,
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

fn server_fail(message: &'static str) -> MethodError {
    tracing::error!(message);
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
    let has_role = row.role.is_some();
    // Keywords are not stored yet, so every message counts as unread.
    json!({
        "id": row.id,
        "name": row.name,
        "parentId": null,
        "role": row.role,
        "sortOrder": 0,
        "totalEmails": row.total_emails,
        "unreadEmails": row.total_emails,
        "totalThreads": row.total_threads,
        "unreadThreads": row.total_threads,
        "myRights": {
            "mayReadItems": true,
            "mayAddItems": true,
            "mayRemoveItems": true,
            "maySetSeen": true,
            "maySetKeywords": true,
            "mayCreateChild": true,
            "mayRename": !has_role,
            "mayDelete": !has_role,
            "maySubmit": true,
        },
        "isSubscribed": true,
    })
}

fn mailbox_matches(row: &MailboxRow, filter: &Filter<MailboxCondition>) -> bool {
    match filter {
        Filter::Operator(operator) => {
            let mut matches = operator
                .conditions
                .iter()
                .map(|filter| mailbox_matches(row, filter));
            match operator.operator {
                Operator::And => matches.all(|matched| matched),
                Operator::Or => matches.any(|matched| matched),
                Operator::Not => !matches.any(|matched| matched),
            }
        }
        Filter::Condition(condition) => {
            // Every Mailbox is top level and subscribed.
            condition.parent_id.as_ref().is_none_or(Option::is_none)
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
                && condition.is_subscribed.is_none_or(|subscribed| subscribed)
        }
    }
}

/// Returns whether to sort by name ascending, descending, or not at all.
fn mailbox_sort(sort: &[Comparator]) -> Result<Option<bool>, MethodError> {
    let mut by_name = None;
    for comparator in sort {
        check_collation(comparator)?;
        match comparator.property.as_str() {
            "name" => by_name = by_name.or(Some(comparator.is_ascending)),
            "sortOrder" => {}
            _ => return Err(unsupported_sort(&comparator.property)),
        }
    }
    Ok(by_name)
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

fn email_filter(filter: &Filter<EmailCondition>) -> Result<EmailFilter, MethodError> {
    match filter {
        Filter::Operator(operator) => {
            let filters = operator
                .conditions
                .iter()
                .map(email_filter)
                .collect::<Result<_, _>>()?;
            Ok(match operator.operator {
                Operator::And => EmailFilter::And(filters),
                Operator::Or => EmailFilter::Or(filters),
                Operator::Not => EmailFilter::Not(filters),
            })
        }
        Filter::Condition(condition) => email_condition(condition),
    }
}

/// A condition with several properties matches when all of them do (RFC 8621 section 4.4.1).
fn email_condition(condition: &EmailCondition) -> Result<EmailFilter, MethodError> {
    let mut all = Vec::new();
    if let Some(mailbox_id) = &condition.in_mailbox {
        all.push(EmailFilter::InMailbox(mailbox_id.clone()));
    }
    if let Some(mailbox_ids) = &condition.in_mailbox_other_than {
        all.push(EmailFilter::InMailboxOtherThan(mailbox_ids.clone()));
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
    if let Some(subject) = &condition.subject {
        all.push(EmailFilter::Subject(subject.clone()));
    }
    Ok(EmailFilter::And(all))
}

#[cfg(test)]
mod tests;
