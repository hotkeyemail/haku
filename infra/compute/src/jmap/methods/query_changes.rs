//! Changes to the ordered result of a JMAP query.

use std::collections::BTreeMap;

use haku_protocol::jmap::{
    query::{Comparator, EmailCondition, Filter, QueryArguments, parse_filter},
    request::{Arguments, MethodError, MethodErrorKind},
    state::State,
};
use haku_storage::{DataType, LoggedChangeRow};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{Reader, content_filter, server_fail_caused_by};

#[derive(Debug, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "JMAP defines these independent boolean arguments"
)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct QueryChangesArguments {
    account_id: String,
    #[serde(default)]
    filter: Option<Value>,
    #[serde(default)]
    sort: Option<Vec<Comparator>>,
    since_query_state: String,
    #[serde(default)]
    max_changes: Option<u64>,
    #[serde(default)]
    up_to_id: Option<String>,
    #[serde(default)]
    calculate_total: bool,
    #[serde(default)]
    collapse_threads: bool,
    #[serde(default)]
    sort_as_tree: bool,
    #[serde(default)]
    filter_as_tree: bool,
}

impl Reader<'_> {
    pub(super) async fn query_changes(
        &self,
        arguments: QueryChangesArguments,
        created_ids: &Map<String, Value>,
        data_type: DataType,
    ) -> Result<Arguments, MethodError> {
        self.check_account(&arguments.account_id)?;
        let since: State = arguments.since_query_state.parse().map_err(|_error| {
            MethodError::described(
                MethodErrorKind::CannotCalculateChanges,
                "unknown query state",
            )
        })?;
        if i64::try_from(since.change_counter()).is_err() {
            return Err(MethodError::new(MethodErrorKind::CannotCalculateChanges));
        }
        let email_filter = match data_type {
            DataType::Email => arguments
                .filter
                .clone()
                .map(parse_filter::<EmailCondition>)
                .transpose()?,
            DataType::Mailbox => None,
            DataType::Thread | DataType::EmailSubmission => {
                return Err(MethodError::new(MethodErrorKind::UnknownMethod));
            }
        };
        let immutable = matches!(data_type, DataType::Email)
            && !email_filter.as_ref().is_some_and(has_mutable_email_filter);
        if arguments.collapse_threads
            || arguments.sort_as_tree
            || arguments.filter_as_tree
            || email_filter
                .as_ref()
                .is_some_and(content_filter::has_thread_keyword)
        {
            return Err(MethodError::new(MethodErrorKind::CannotCalculateChanges));
        }
        let query = QueryArguments {
            account_id: arguments.account_id.clone(),
            filter: arguments.filter,
            sort: arguments.sort,
            position: 0,
            anchor: None,
            anchor_offset: 0,
            limit: None,
            calculate_total: true,
            collapse_threads: false,
            sort_as_tree: false,
            filter_as_tree: false,
        };
        let (query_state, ids, _) = match data_type {
            DataType::Email => self.email_query_result(&query, created_ids).await?,
            DataType::Mailbox => self.mailbox_query_result(&query, created_ids).await?,
            DataType::Thread | DataType::EmailSubmission => {
                return Err(MethodError::new(MethodErrorKind::UnknownMethod));
            }
        };
        let log = self
            .databases
            .changes(
                self.instance_id,
                self.mail_account_id,
                data_type,
                since.change_counter(),
            )
            .await
            .map_err(|cause| server_fail_caused_by("cannot read query changes", cause))?;
        let current = State::new(log.change_counter);
        if since > current || query_state != current {
            return Err(MethodError::new(MethodErrorKind::CannotCalculateChanges));
        }
        let (removed, added) = calculate_changes(
            log.entries,
            since,
            &ids,
            immutable,
            arguments.up_to_id.as_deref(),
        );
        if arguments
            .max_changes
            .is_some_and(|max| u64::try_from(removed.len() + added.len()).unwrap_or(u64::MAX) > max)
        {
            return Err(MethodError::new(MethodErrorKind::TooManyChanges));
        }
        let mut response = Map::new();
        response.insert("accountId".into(), arguments.account_id.into());
        response.insert("oldQueryState".into(), arguments.since_query_state.into());
        response.insert("newQueryState".into(), current.to_string().into());
        response.insert("removed".into(), removed.into());
        response.insert("added".into(), added.into());
        if arguments.calculate_total {
            response.insert("total".into(), ids.len().into());
        }
        Ok(response)
    }
}

fn calculate_changes(
    entries: Vec<LoggedChangeRow>,
    since: State,
    ids: &[String],
    immutable: bool,
    up_to_id: Option<&str>,
) -> (Vec<String>, Vec<Value>) {
    let mut changed = BTreeMap::new();
    for entry in entries {
        changed.insert(
            entry.entity_id,
            (
                entry
                    .created_at
                    .is_some_and(|created| created > since.change_counter()),
                entry.destroyed,
            ),
        );
    }
    if immutable {
        changed.retain(|_, (created, destroyed)| *created || *destroyed);
    }
    let removed: Vec<_> = changed
        .iter()
        .filter(|(_, (created, _))| !*created)
        .map(|(id, _)| id.clone())
        .collect();
    let end = if immutable {
        up_to_id
            .and_then(|up_to| ids.iter().position(|id| id == up_to))
            .map_or(ids.len(), |index| index + 1)
    } else {
        ids.len()
    };
    let added: Vec<_> = ids
        .iter()
        .take(end)
        .enumerate()
        .filter(|(_, id)| changed.contains_key(*id))
        .map(|(index, id)| json!({"id": id, "index": index}))
        .collect();
    (removed, added)
}

/// Selects the type for the two queryChanges methods.
pub(super) fn data_type(name: &str) -> DataType {
    if name == "Email/queryChanges" {
        DataType::Email
    } else {
        DataType::Mailbox
    }
}

/// Membership or keyword updates can change the results of these filters.
fn has_mutable_email_filter(filter: &Filter<EmailCondition>) -> bool {
    match filter {
        Filter::Operator(operator) => operator.conditions.iter().any(has_mutable_email_filter),
        Filter::Condition(condition) => {
            condition.has_keyword.is_some()
                || condition.not_keyword.is_some()
                || condition.in_mailbox.is_some()
                || condition.in_mailbox_other_than.is_some()
        }
    }
}
