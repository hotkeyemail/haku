//! The `/get` and `/query` arguments, filters and result windows (RFC 8620 sections 5.1 and 5.5).

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use super::{
    request::{Arguments, MethodError, MethodErrorKind},
    state::State,
};

/// The arguments of a `/get` call for a type without extra arguments.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GetArguments {
    /// The account the client reads.
    pub account_id: String,
    /// The objects to return, or every object when absent.
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    /// The properties to return, or every property when absent.
    #[serde(default)]
    pub properties: Option<Vec<String>>,
}

/// The arguments of a `/query` call.
///
/// The Mailbox and Email extensions (RFC 8621 sections 2.3 and 4.4) are
/// accepted for either type and ignored where they do not apply.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the boolean arguments RFC 8620 and RFC 8621 define"
)]
pub struct QueryArguments {
    /// The account the client reads.
    pub account_id: String,
    /// The filter, parsed per type with [`parse_filter`].
    #[serde(default)]
    pub filter: Option<Value>,
    /// The sort, first comparator first.
    #[serde(default)]
    pub sort: Option<Vec<Comparator>>,
    /// The zero-based index of the first result, negative from the end.
    #[serde(default)]
    pub position: i64,
    /// An ID whose index sets the window, overriding `position`.
    #[serde(default)]
    pub anchor: Option<String>,
    /// Offset from the anchor's index.
    #[serde(default)]
    pub anchor_offset: i64,
    /// The most IDs to return.
    #[serde(default)]
    pub limit: Option<u64>,
    /// Whether to return the total number of results.
    #[serde(default)]
    pub calculate_total: bool,
    /// Email: whether to return only one Email per Thread.
    #[serde(default)]
    pub collapse_threads: bool,
    /// Mailbox: whether to sort parents before children.
    #[serde(default)]
    pub sort_as_tree: bool,
    /// Mailbox: whether a child matches only if its parents do.
    #[serde(default)]
    pub filter_as_tree: bool,
}

/// One sort criterion (RFC 8620 section 5.5).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Comparator {
    /// The property to sort on.
    pub property: String,
    /// Whether smaller values come first.
    #[serde(default = "ascending")]
    pub is_ascending: bool,
    /// The collation for strings, or the server's default.
    #[serde(default)]
    pub collation: Option<String>,
}

fn ascending() -> bool {
    true
}

/// A filter: a condition, or an operator over filters (RFC 8620 section 5.5).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Filter<C> {
    /// Combines filters.
    Operator(FilterOperator<C>),
    /// One condition on the type's properties.
    Condition(C),
}

/// An operator applied to a list of filters.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FilterOperator<C> {
    /// How the filters combine.
    pub operator: Operator,
    /// The filters combined.
    pub conditions: Vec<Filter<C>>,
}

/// How a [`FilterOperator`] combines its filters.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub enum Operator {
    /// Every filter matches.
    #[serde(rename = "AND")]
    And,
    /// At least one filter matches.
    #[serde(rename = "OR")]
    Or,
    /// No filter matches.
    #[serde(rename = "NOT")]
    Not,
}

/// The Email filter conditions Haku supports (RFC 8621 section 4.4.1).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EmailCondition {
    /// In this Mailbox.
    #[serde(default)]
    pub in_mailbox: Option<String>,
    /// In some Mailbox other than these.
    #[serde(default)]
    pub in_mailbox_other_than: Option<Vec<String>>,
    /// Received before this `UTCDate`.
    #[serde(default)]
    pub before: Option<String>,
    /// Received at or after this `UTCDate`.
    #[serde(default)]
    pub after: Option<String>,
    /// At least this many octets.
    #[serde(default)]
    pub min_size: Option<u64>,
    /// Fewer than this many octets.
    #[serde(default)]
    pub max_size: Option<u64>,
    /// The message has this keyword.
    #[serde(default)]
    pub has_keyword: Option<String>,
    /// The message does not have this keyword.
    #[serde(default)]
    pub not_keyword: Option<String>,
    /// Text in the headers or body.
    #[serde(default)]
    pub text: Option<String>,
    /// Sender address or name.
    #[serde(default)]
    pub from: Option<String>,
    /// Recipient address or name.
    #[serde(default)]
    pub to: Option<String>,
    /// Cc address or name.
    #[serde(default)]
    pub cc: Option<String>,
    /// Bcc address or name.
    #[serde(default)]
    pub bcc: Option<String>,
    /// Text in the body.
    #[serde(default)]
    pub body: Option<String>,
    /// Some Email in the Thread has this keyword.
    #[serde(default)]
    pub some_in_thread_have_keyword: Option<String>,
    /// No Email in the Thread has this keyword.
    #[serde(default)]
    pub none_in_thread_have_keyword: Option<String>,
    /// Every Email in the Thread has this keyword.
    #[serde(default)]
    pub all_in_thread_have_keyword: Option<String>,
    /// A header name and, optionally, text in its value.
    #[serde(default)]
    pub header: Option<Vec<String>>,
    /// Whether the message has an attachment.
    #[serde(default)]
    pub has_attachment: Option<bool>,
    /// Subject contains this text.
    #[serde(default)]
    pub subject: Option<String>,
}

/// The Mailbox filter conditions (RFC 8621 section 2.3).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MailboxCondition {
    /// The parent's ID; `null` matches top-level Mailboxes.
    #[serde(default, deserialize_with = "present")]
    pub parent_id: Option<Option<String>>,
    /// Name contains this text.
    #[serde(default)]
    pub name: Option<String>,
    /// The role; `null` matches Mailboxes without one.
    #[serde(default, deserialize_with = "present")]
    pub role: Option<Option<String>>,
    /// Whether the Mailbox has any role.
    #[serde(default)]
    pub has_any_role: Option<bool>,
    /// Whether the Mailbox is subscribed.
    #[serde(default)]
    pub is_subscribed: Option<bool>,
}

/// Tells a property set to `null` apart from one left out.
#[expect(
    clippy::option_option,
    reason = "JMAP filters tell a property set to null apart from one left out"
)]
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Parses a `/query` filter into the type's conditions.
///
/// # Errors
///
/// Returns `unsupportedFilter` for any filter the type's conditions cannot hold.
pub fn parse_filter<C: DeserializeOwned>(filter: Value) -> Result<Filter<C>, MethodError> {
    serde_json::from_value(filter).map_err(|_unsupported| {
        MethodError::described(
            MethodErrorKind::UnsupportedFilter,
            "the filter uses a condition this server does not support",
        )
    })
}

/// Parses a `UTCDate` (RFC 8620 section 1.4) into seconds since the Unix epoch.
///
/// # Errors
///
/// Returns `invalidArguments` for text that is not a `UTCDate`.
pub fn parse_utc_date(text: &str) -> Result<i64, MethodError> {
    text.ends_with('Z')
        .then(|| mail_parser::DateTime::parse_rfc3339(text))
        .flatten()
        .filter(mail_parser::DateTime::is_valid)
        .map(|date| date.to_timestamp())
        .ok_or_else(|| MethodError::invalid_arguments(format!("{text} is not a UTCDate")))
}

/// Formats seconds since the Unix epoch as a `UTCDate`.
#[must_use]
pub fn utc_date(timestamp: i64) -> String {
    mail_parser::DateTime::from_timestamp(timestamp).to_rfc3339()
}

/// The slice of the sorted results a `/query` call returns.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryWindow {
    /// The zero-based index of the first returned ID.
    pub position: u64,
    /// The IDs in the window.
    pub ids: Vec<String>,
    /// How many results the whole query has.
    pub total: u64,
}

impl QueryArguments {
    /// Cuts the window the arguments ask for out of the full, sorted results.
    ///
    /// # Errors
    ///
    /// Returns `anchorNotFound` if the anchor is not among the results.
    pub fn window(&self, results: Vec<String>) -> Result<QueryWindow, MethodError> {
        let total = results.len();
        let start = match &self.anchor {
            Some(anchor) => {
                let index = results
                    .iter()
                    .position(|id| id == anchor)
                    .ok_or_else(|| MethodError::new(MethodErrorKind::AnchorNotFound))?;
                offset(index, self.anchor_offset)
            }
            None if self.position < 0 => offset(total, self.position),
            None => usize::try_from(self.position).unwrap_or(usize::MAX),
        }
        .min(total);
        let limit = self.limit.map_or(usize::MAX, |limit| {
            usize::try_from(limit).unwrap_or(usize::MAX)
        });
        let ids = results.into_iter().skip(start).take(limit).collect();
        Ok(QueryWindow {
            position: u64::try_from(start).unwrap_or(u64::MAX),
            ids,
            total: u64::try_from(total).unwrap_or(u64::MAX),
        })
    }
}

/// Moves an index by a signed offset, stopping at zero.
fn offset(index: usize, by: i64) -> usize {
    let distance = usize::try_from(by.unsigned_abs()).unwrap_or(usize::MAX);
    if by < 0 {
        index.saturating_sub(distance)
    } else {
        index.saturating_add(distance)
    }
}

impl QueryWindow {
    /// The response arguments; `total` is included when the client asked for it.
    #[must_use]
    pub fn into_arguments(
        self,
        account_id: &str,
        state: State,
        calculate_total: bool,
    ) -> Arguments {
        let mut arguments = Map::new();
        arguments.insert("accountId".into(), account_id.into());
        arguments.insert("queryState".into(), state.to_string().into());
        arguments.insert("canCalculateChanges".into(), false.into());
        arguments.insert("position".into(), self.position.into());
        arguments.insert("ids".into(), self.ids.into());
        if calculate_total {
            arguments.insert("total".into(), self.total.into());
        }
        arguments
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        EmailCondition, Filter, MailboxCondition, MethodErrorKind, Operator, QueryArguments,
        parse_filter, parse_utc_date, utc_date,
    };

    fn arguments(value: serde_json::Value) -> Result<QueryArguments, serde_json::Error> {
        serde_json::from_value(value)
    }

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn window_follows_position_anchor_and_limit() -> Result<(), Box<dyn std::error::Error>> {
        let all = ids(&["a", "b", "c", "d"]);
        let window =
            arguments(json!({"accountId": "x", "position": 1, "limit": 2}))?.window(all.clone())?;
        assert_eq!((window.position, window.ids), (1, ids(&["b", "c"])));
        let from_end = arguments(json!({"accountId": "x", "position": -1}))?.window(all.clone())?;
        assert_eq!((from_end.position, from_end.ids), (3, ids(&["d"])));
        let anchored =
            arguments(json!({"accountId": "x", "anchor": "c", "anchorOffset": -1, "limit": 1}))?
                .window(all.clone())?;
        assert_eq!((anchored.position, anchored.ids), (1, ids(&["b"])));
        let past_end = arguments(json!({"accountId": "x", "position": 10}))?.window(all.clone())?;
        assert_eq!(
            (past_end.position, past_end.ids.len(), past_end.total),
            (4, 0, 4)
        );
        let missing = arguments(json!({"accountId": "x", "anchor": "z"}))?.window(all);
        assert_eq!(
            missing.map_err(|error| error.kind()),
            Err(MethodErrorKind::AnchorNotFound)
        );
        Ok(())
    }

    #[test]
    fn filters_nest_and_reject_unknown_conditions() -> Result<(), Box<dyn std::error::Error>> {
        let filter: Filter<EmailCondition> = parse_filter(json!({
            "operator": "NOT",
            "conditions": [{"inMailbox": "m1"}]
        }))?;
        let Filter::Operator(operator) = filter else {
            return Err("expected an operator".into());
        };
        assert_eq!(operator.operator, Operator::Not);
        assert_eq!(
            operator.conditions,
            [Filter::Condition(EmailCondition {
                in_mailbox: Some("m1".into()),
                ..EmailCondition::default()
            })]
        );
        let unsupported = parse_filter::<EmailCondition>(json!({"unknownCondition": "$seen"}));
        assert_eq!(
            unsupported.map_err(|error| error.kind()),
            Err(MethodErrorKind::UnsupportedFilter)
        );
        Ok(())
    }

    #[test]
    fn mailbox_condition_tells_null_from_absent() -> Result<(), Box<dyn std::error::Error>> {
        let top_level: Filter<MailboxCondition> = parse_filter(json!({"parentId": null}))?;
        assert_eq!(
            top_level,
            Filter::Condition(MailboxCondition {
                parent_id: Some(None),
                ..MailboxCondition::default()
            })
        );
        let any: Filter<MailboxCondition> = parse_filter(json!({}))?;
        assert_eq!(any, Filter::Condition(MailboxCondition::default()));
        Ok(())
    }

    #[test]
    fn utc_dates_round_trip_and_need_utc() {
        let date = utc_date(1_700_000_000);
        assert_eq!(date, "2023-11-14T22:13:20Z");
        assert_eq!(parse_utc_date(&date).ok(), Some(1_700_000_000));
        assert!(parse_utc_date("2023-11-14T22:13:20+01:00").is_err());
        assert!(parse_utc_date("yesterday").is_err());
    }
}
