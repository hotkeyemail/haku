-- Support Mailbox hierarchy, ordering, subscription, Email keywords,
-- destroyed change-log entries, and 24-hour unreferenced JMAP blob uploads.

CREATE TABLE mailboxes_v2 (
    id TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    name TEXT NOT NULL,
    parent_id TEXT REFERENCES mailboxes_v2 (id),
    role TEXT,
    sort_order INTEGER NOT NULL DEFAULT 0 CHECK (sort_order >= 0),
    is_subscribed INTEGER NOT NULL DEFAULT 1 CHECK (is_subscribed IN (0, 1)),
    uid_validity INTEGER NOT NULL DEFAULT (unixepoch()) CHECK (uid_validity > 0),
    uid_next INTEGER NOT NULL DEFAULT 1 CHECK (uid_next > 0),
    UNIQUE (mail_account_id, role)
);
INSERT INTO mailboxes_v2 (id, mail_account_id, name, role, uid_validity, uid_next)
SELECT id, mail_account_id, name, role, uid_validity, uid_next FROM mailboxes;
DROP TABLE mailboxes;
ALTER TABLE mailboxes_v2 RENAME TO mailboxes;
CREATE UNIQUE INDEX mailboxes_by_parent_and_name
    ON mailboxes (mail_account_id, coalesce(parent_id, ''), name);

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

CREATE TABLE message_keywords (
    message_id TEXT NOT NULL REFERENCES messages (id),
    keyword TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (message_id, keyword)
);

CREATE TABLE uploads (
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    blob_id TEXT NOT NULL,
    size INTEGER NOT NULL CHECK (size >= 0),
    media_type TEXT NOT NULL,
    uploaded_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (mail_account_id, blob_id)
);
CREATE INDEX uploads_by_expiry ON uploads (expires_at);
