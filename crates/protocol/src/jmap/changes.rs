//! The `/changes` method: which objects changed since a state (RFC 8620 section 5.2).

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::{
    request::{Arguments, MethodError, MethodErrorKind},
    state::State,
};

/// The arguments of a `/changes` call.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChangesArguments {
    /// The account the client reads.
    pub account_id: String,
    /// The state the client has.
    pub since_state: String,
    /// The most object IDs to return, if the client set a limit.
    #[serde(default)]
    pub max_changes: Option<u64>,
}

impl ChangesArguments {
    /// The state to list changes from.
    ///
    /// # Errors
    ///
    /// Returns `cannotCalculateChanges` for a string this server did not hand out.
    pub fn since(&self) -> Result<State, MethodError> {
        self.since_state.parse().map_err(|_unknown| {
            MethodError::described(MethodErrorKind::CannotCalculateChanges, "unknown state")
        })
    }
}

/// One entry of a mail account's change log for one data type.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoggedChange {
    /// The change counter value that recorded it.
    pub change: u64,
    /// The ID of the object that changed.
    pub entity_id: String,
    /// The change that created the object, if the log has it.
    pub created_at: Option<u64>,
    /// Whether only the object's counts changed, not its own properties.
    pub counts_only: bool,
    /// Whether this entry destroyed the object.
    pub destroyed: bool,
}

/// One page of changes, ready to become a `/changes` response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChangesPage {
    /// The state the client asked from.
    pub old_state: State,
    /// The state this page brings the client to.
    pub new_state: State,
    /// Whether the client must call again from `new_state`.
    pub has_more_changes: bool,
    /// Objects created since `old_state`.
    pub created: Vec<String>,
    /// Objects that existed at `old_state` and changed since.
    pub updated: Vec<String>,
    /// Objects destroyed since `old_state`.
    pub destroyed: Vec<String>,
    /// Whether every update in the page changed only counts (RFC 8621 section 2.2).
    pub counts_only: bool,
}

/// Pages the log entries after `since`, cutting only between change counter values.
///
/// `log` holds the type's entries with `change` above `since`, in ascending
/// order. A page never splits one change, so `new_state` is always a state
/// the client could have been handed, and the next call resumes from it.
///
/// # Errors
///
/// Returns `cannotCalculateChanges` if `since` is ahead of `current`, or if
/// one change alone touches more objects than `max_changes`, and
/// `invalidArguments` if `max_changes` is zero.
pub fn page(
    since: State,
    current: State,
    log: &[LoggedChange],
    max_changes: Option<u64>,
) -> Result<ChangesPage, MethodError> {
    if since > current {
        return Err(MethodError::described(
            MethodErrorKind::CannotCalculateChanges,
            "the state is newer than the server's",
        ));
    }
    if max_changes == Some(0) {
        return Err(MethodError::invalid_arguments(
            "maxChanges must be positive",
        ));
    }
    let limit = max_changes.map_or(usize::MAX, |max| usize::try_from(max).unwrap_or(usize::MAX));
    let mut objects: BTreeSet<&str> = BTreeSet::new();
    let mut included = 0;
    let mut new_state = since;
    while included < log.len() {
        let change = log[included].change;
        let group_end = log[included..]
            .iter()
            .position(|entry| entry.change != change)
            .map_or(log.len(), |offset| included + offset);
        let mut grown = objects.clone();
        grown.extend(
            log[included..group_end]
                .iter()
                .map(|entry| entry.entity_id.as_str()),
        );
        if grown.len() > limit {
            if included == 0 {
                return Err(MethodError::described(
                    MethodErrorKind::CannotCalculateChanges,
                    "one change touches more objects than maxChanges",
                ));
            }
            break;
        }
        objects = grown;
        included = group_end;
        new_state = State::new(change);
    }
    let has_more_changes = included < log.len();
    if !has_more_changes {
        new_state = current;
    }
    Ok(summarize(
        since,
        new_state,
        has_more_changes,
        &log[..included],
    ))
}

fn summarize(
    since: State,
    new_state: State,
    has_more_changes: bool,
    entries: &[LoggedChange],
) -> ChangesPage {
    let mut created = Vec::new();
    let mut updated = Vec::new();
    let mut destroyed = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in entries.iter().rev() {
        if !seen.insert(entry.entity_id.as_str()) {
            continue;
        }
        if entry.destroyed {
            if !created_since(entry, since) {
                destroyed.push(entry.entity_id.clone());
            }
        } else if created_since(entry, since) {
            created.push(entry.entity_id.clone());
        } else {
            updated.push(entry.entity_id.clone());
        }
    }
    created.reverse();
    updated.reverse();
    destroyed.reverse();
    let counts_only = !updated.is_empty()
        && entries
            .iter()
            .filter(|entry| !entry.destroyed && !created_since(entry, since))
            .all(|entry| entry.counts_only);
    ChangesPage {
        old_state: since,
        new_state,
        has_more_changes,
        created,
        updated,
        destroyed,
        counts_only,
    }
}

fn created_since(entry: &LoggedChange, since: State) -> bool {
    entry
        .created_at
        .is_some_and(|created| created > since.change_counter())
}

impl ChangesPage {
    /// The response arguments; `updated_properties` is set only for a counts-only page.
    #[must_use]
    pub fn into_arguments(self, account_id: &str, counts: Option<&[&str]>) -> Arguments {
        let mut arguments = Map::new();
        arguments.insert("accountId".into(), account_id.into());
        arguments.insert("oldState".into(), self.old_state.to_string().into());
        arguments.insert("newState".into(), self.new_state.to_string().into());
        arguments.insert("hasMoreChanges".into(), self.has_more_changes.into());
        arguments.insert("created".into(), self.created.into());
        arguments.insert("updated".into(), self.updated.into());
        arguments.insert("destroyed".into(), self.destroyed.into());
        if let Some(counts) = counts {
            let updated_properties = if self.counts_only {
                Value::from(counts.to_vec())
            } else {
                Value::Null
            };
            arguments.insert("updatedProperties".into(), updated_properties);
        }
        arguments
    }
}

#[cfg(test)]
mod tests {
    use super::{LoggedChange, MethodErrorKind, State, page};

    fn entry(change: u64, entity_id: &str, created_at: u64) -> LoggedChange {
        LoggedChange {
            change,
            entity_id: entity_id.into(),
            created_at: Some(created_at),
            counts_only: false,
            destroyed: false,
        }
    }

    #[test]
    fn objects_created_after_the_state_are_created_not_updated() -> Result<(), super::MethodError> {
        let log = [entry(3, "old", 1), entry(4, "new", 4), entry(5, "new", 4)];
        let page = page(State::new(2), State::new(5), &log, None)?;
        assert_eq!(page.created, ["new"]);
        assert_eq!(page.updated, ["old"]);
        assert_eq!(page.new_state, State::new(5));
        assert!(!page.has_more_changes);
        Ok(())
    }

    #[test]
    fn paging_resumes_without_losing_or_splitting_a_change() -> Result<(), super::MethodError> {
        let log = [
            entry(1, "a", 1),
            entry(2, "b", 2),
            entry(2, "c", 2),
            entry(3, "d", 3),
        ];
        let first = page(State::new(0), State::new(3), &log, Some(2))?;
        assert_eq!(first.created, ["a"]);
        assert_eq!(first.new_state, State::new(1));
        assert!(first.has_more_changes);
        let rest: Vec<_> = log.iter().filter(|e| e.change > 1).cloned().collect();
        let second = page(first.new_state, State::new(3), &rest, Some(2))?;
        assert_eq!(second.created, ["b", "c"]);
        assert_eq!(second.new_state, State::new(2));
        assert!(second.has_more_changes);
        Ok(())
    }

    #[test]
    fn unanswerable_states_cannot_calculate_changes() {
        let kind = |result: Result<_, super::MethodError>| result.map_err(|error| error.kind());
        assert_eq!(
            kind(page(State::new(9), State::new(3), &[], None)),
            Err(MethodErrorKind::CannotCalculateChanges)
        );
        let wide = [entry(1, "a", 1), entry(1, "b", 1)];
        assert_eq!(
            kind(page(State::new(0), State::new(1), &wide, Some(1))),
            Err(MethodErrorKind::CannotCalculateChanges)
        );
        assert_eq!(
            kind(page(State::new(0), State::new(1), &wide, Some(0))),
            Err(MethodErrorKind::InvalidArguments)
        );
    }

    #[test]
    fn counts_only_page_lists_updated_properties() -> Result<(), super::MethodError> {
        let counts = LoggedChange {
            counts_only: true,
            ..entry(2, "inbox", 0)
        };
        let arguments = page(
            State::new(1),
            State::new(2),
            std::slice::from_ref(&counts),
            None,
        )?
        .into_arguments("acc", Some(&["totalEmails"]));
        assert_eq!(
            arguments["updatedProperties"],
            serde_json::json!(["totalEmails"])
        );
        let renamed = LoggedChange {
            counts_only: false,
            ..entry(3, "inbox", 0)
        };
        let arguments = page(State::new(1), State::new(3), &[counts, renamed], None)?
            .into_arguments("acc", Some(&["totalEmails"]));
        assert_eq!(arguments["updatedProperties"], serde_json::Value::Null);
        Ok(())
    }

    #[test]
    fn destroyed_objects_report_destroyed_unless_created_in_window()
    -> Result<(), super::MethodError> {
        let log = [
            entry(2, "kept", 1),
            LoggedChange {
                destroyed: true,
                ..entry(3, "existing", 1)
            },
            entry(4, "ephemeral", 4),
            LoggedChange {
                destroyed: true,
                ..entry(5, "ephemeral", 4)
            },
        ];
        let result = page(State::new(1), State::new(5), &log, None)?;
        assert_eq!(result.created, Vec::<String>::new());
        assert_eq!(result.updated, ["kept"]);
        assert_eq!(result.destroyed, ["existing"]);
        Ok(())
    }
}
