//! Evaluates filters that need message content or other Emails in the Thread.

use haku_protocol::jmap::{
    query::{EmailCondition, Filter, Operator, parse_utc_date},
    request::MethodError,
    set::resolve_creation_id,
};
use haku_storage::EmailRow;
use serde_json::{Map, Value};

pub(super) fn needs_content(filter: &Filter<EmailCondition>) -> bool {
    match filter {
        Filter::Operator(op) => op.conditions.iter().any(needs_content),
        Filter::Condition(c) => {
            c.text.is_some()
                || c.from.is_some()
                || c.to.is_some()
                || c.cc.is_some()
                || c.bcc.is_some()
                || c.body.is_some()
                || c.header.is_some()
                || c.has_attachment.is_some()
                || c.some_in_thread_have_keyword.is_some()
                || c.none_in_thread_have_keyword.is_some()
                || c.all_in_thread_have_keyword.is_some()
        }
    }
}

fn condition_needs_message(c: &EmailCondition) -> bool {
    c.subject.is_some()
        || c.text.is_some()
        || c.from.is_some()
        || c.to.is_some()
        || c.cc.is_some()
        || c.bcc.is_some()
        || c.body.is_some()
        || c.header.is_some()
        || c.has_attachment.is_some()
}

pub(super) fn needs_message(filter: &Filter<EmailCondition>) -> bool {
    match filter {
        Filter::Operator(op) => op.conditions.iter().any(needs_message),
        Filter::Condition(c) => condition_needs_message(c),
    }
}

pub(super) fn has_thread_keyword(filter: &Filter<EmailCondition>) -> bool {
    match filter {
        Filter::Operator(op) => op.conditions.iter().any(has_thread_keyword),
        Filter::Condition(c) => {
            c.some_in_thread_have_keyword.is_some()
                || c.none_in_thread_have_keyword.is_some()
                || c.all_in_thread_have_keyword.is_some()
        }
    }
}

pub(super) fn validate(filter: &Filter<EmailCondition>) -> Result<(), MethodError> {
    match filter {
        Filter::Operator(op) => {
            for child in &op.conditions {
                validate(child)?;
            }
        }
        Filter::Condition(c) => {
            if c.header.as_ref().is_some_and(|header| {
                header.is_empty()
                    || header.len() > 2
                    || header[0].is_empty()
                    || !header[0]
                        .bytes()
                        .all(|b| (33..=126).contains(&b) && b != b':')
            }) {
                return Err(MethodError::invalid_arguments(
                    "header must contain a header name and an optional value",
                ));
            }
            if let Some(date) = &c.before {
                parse_utc_date(date)?;
            }
            if let Some(date) = &c.after {
                parse_utc_date(date)?;
            }
        }
    }
    Ok(())
}

pub(super) fn matches(
    filter: &Filter<EmailCondition>,
    row: &EmailRow,
    rows: &[EmailRow],
    bytes: &[u8],
    created_ids: &Map<String, Value>,
) -> bool {
    match filter {
        Filter::Operator(op) => {
            let mut children = op
                .conditions
                .iter()
                .map(|child| matches(child, row, rows, bytes, created_ids));
            match op.operator {
                Operator::And => children.all(|b| b),
                Operator::Or => children.any(|b| b),
                Operator::Not => !children.any(|b| b),
            }
        }
        Filter::Condition(c) => condition(c, row, rows, bytes, created_ids),
    }
}

fn contains(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

fn condition(
    c: &EmailCondition,
    row: &EmailRow,
    rows: &[EmailRow],
    bytes: &[u8],
    created_ids: &Map<String, Value>,
) -> bool {
    if !metadata_matches(c, row, rows, created_ids) {
        return false;
    }
    if !condition_needs_message(c) {
        return true;
    }
    let Some(message) = mail_parser::MessageParser::new().parse(bytes) else {
        return false;
    };
    if c.has_attachment
        .is_some_and(|expected| message.has_attachments() != expected)
    {
        return false;
    }
    let header_matches = |name: &str, text: &str| {
        message
            .headers()
            .iter()
            .filter(|header| header.name().as_str().eq_ignore_ascii_case(name))
            .any(|header| {
                let parsed = header.parse_as(mail_parser::HeaderForm::Text);
                parsed
                    .value()
                    .as_text()
                    .is_some_and(|value| contains(value, text))
                    || contains(&String::from_utf8_lossy(header.raw_value()), text)
            })
    };
    if c.subject
        .as_ref()
        .is_some_and(|text| !header_matches("subject", text))
        || c.from
            .as_ref()
            .is_some_and(|text| !header_matches("from", text))
        || c.to
            .as_ref()
            .is_some_and(|text| !header_matches("to", text))
        || c.cc
            .as_ref()
            .is_some_and(|text| !header_matches("cc", text))
        || c.bcc
            .as_ref()
            .is_some_and(|text| !header_matches("bcc", text))
    {
        return false;
    }
    if let Some(header) = &c.header {
        let exists = message
            .headers()
            .iter()
            .any(|field| field.name().as_str().eq_ignore_ascii_case(&header[0]));
        if !exists || (header.len() == 2 && !header_matches(&header[0], &header[1])) {
            return false;
        }
    }
    let body_matches = |text: &str| {
        message
            .text_body()
            .chain(message.html_body())
            .any(|part| part.text().is_some_and(|body| contains(&body, text)))
    };
    if c.body.as_ref().is_some_and(|text| !body_matches(text)) {
        return false;
    }
    if let Some(text) = &c.text {
        let headers = message.headers().iter().any(|header| {
            let parsed = header.parse_as(mail_parser::HeaderForm::Text);
            parsed
                .value()
                .as_text()
                .is_some_and(|value| contains(value, text))
                || contains(&String::from_utf8_lossy(header.raw_value()), text)
        });
        if !headers && !body_matches(text) {
            return false;
        }
    }
    true
}

fn metadata_matches(
    c: &EmailCondition,
    row: &EmailRow,
    rows: &[EmailRow],
    created_ids: &Map<String, Value>,
) -> bool {
    let in_thread = || rows.iter().filter(|other| other.thread_id == row.thread_id);
    !(c.in_mailbox.as_ref().is_some_and(|id| {
        !row.mailbox_ids
            .contains(&resolve_creation_id(id, created_ids))
    }) || c.in_mailbox_other_than.as_ref().is_some_and(|ids| {
        !row.mailbox_ids.iter().any(|id| {
            !ids.iter()
                .any(|excluded| resolve_creation_id(excluded, created_ids) == *id)
        })
    }) || c
        .before
        .as_ref()
        .is_some_and(|date| parse_utc_date(date).is_ok_and(|time| row.received_at >= time))
        || c.after
            .as_ref()
            .is_some_and(|date| parse_utc_date(date).is_ok_and(|time| row.received_at < time))
        || c.min_size.is_some_and(|size| row.size < size)
        || c.max_size.is_some_and(|size| row.size >= size)
        || c.has_keyword
            .as_ref()
            .is_some_and(|keyword| !has_keyword(row, keyword))
        || c.not_keyword
            .as_ref()
            .is_some_and(|keyword| has_keyword(row, keyword))
        || c.some_in_thread_have_keyword
            .as_ref()
            .is_some_and(|keyword| !in_thread().any(|email| has_keyword(email, keyword)))
        || c.none_in_thread_have_keyword
            .as_ref()
            .is_some_and(|keyword| in_thread().any(|email| has_keyword(email, keyword)))
        || c.all_in_thread_have_keyword
            .as_ref()
            .is_some_and(|keyword| !in_thread().all(|email| has_keyword(email, keyword))))
}

fn has_keyword(row: &EmailRow, keyword: &str) -> bool {
    row.keywords
        .iter()
        .any(|stored| stored.eq_ignore_ascii_case(keyword))
}
