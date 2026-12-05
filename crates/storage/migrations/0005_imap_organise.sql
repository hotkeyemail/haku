-- Support IMAP organisation: flags and keywords, per-mailbox \Deleted,
-- subscriptions, monotonically increasing UIDVALIDITY, indexed headers for
-- plain-SQL SEARCH, and 'destroyed' entries in the change log.

ALTER TABLE mail_accounts ADD COLUMN last_uid_validity INTEGER NOT NULL DEFAULT 0;
UPDATE mail_accounts
SET last_uid_validity = COALESCE(
    (SELECT max(b.uid_validity) FROM mailboxes b WHERE b.mail_account_id = mail_accounts.id),
    0
);

ALTER TABLE mailbox_messages ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1));

CREATE TABLE message_keywords (
    message_id TEXT NOT NULL REFERENCES messages (id),
    keyword TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (message_id, keyword)
);

CREATE TABLE message_headers (
    message_id TEXT NOT NULL REFERENCES messages (id),
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (message_id, position)
);
CREATE INDEX message_headers_by_name ON message_headers (name, message_id);

CREATE TABLE message_sent_dates (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES messages (id),
    sent_date TEXT NOT NULL
);

CREATE TABLE subscriptions (
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    name TEXT NOT NULL,
    PRIMARY KEY (mail_account_id, name)
);
INSERT OR IGNORE INTO subscriptions (mail_account_id, name)
SELECT mail_account_id, name FROM mailboxes;

-- Allow 'destroyed' in the change log for deleted mailboxes and expunged messages.
CREATE TABLE changes_v2 (
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    change INTEGER NOT NULL CHECK (change > 0),
    data_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'updated'
        CHECK (kind IN ('created', 'updated', 'counts', 'destroyed')),
    PRIMARY KEY (mail_account_id, change, data_type, entity_id)
);
INSERT INTO changes_v2 (mail_account_id, change, data_type, entity_id, kind)
SELECT mail_account_id, change, data_type, entity_id, kind FROM changes;
DROP TABLE changes;
ALTER TABLE changes_v2 RENAME TO changes;
