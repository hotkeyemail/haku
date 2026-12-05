-- Give mail accounts a stable ID that messages and mailboxes refer to.
CREATE TABLE mail_accounts_with_id (
    id TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    address TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    change_counter INTEGER NOT NULL DEFAULT 0 CHECK (change_counter >= 0)
);
INSERT INTO mail_accounts_with_id (address, password_hash, change_counter)
SELECT address, password_hash, change_counter FROM mail_accounts;
DROP TABLE mail_accounts;
ALTER TABLE mail_accounts_with_id RENAME TO mail_accounts;

CREATE TABLE mailboxes (
    id TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    name TEXT NOT NULL,
    role TEXT,
    uid_validity INTEGER NOT NULL DEFAULT (unixepoch()) CHECK (uid_validity > 0),
    uid_next INTEGER NOT NULL DEFAULT 1 CHECK (uid_next > 0),
    UNIQUE (mail_account_id, name),
    UNIQUE (mail_account_id, role)
);
INSERT INTO mailboxes (mail_account_id, name, role)
SELECT id, 'INBOX', 'inbox' FROM mail_accounts;

CREATE TABLE messages (
    id TEXT PRIMARY KEY NOT NULL,
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    thread_id TEXT NOT NULL,
    message_object TEXT NOT NULL,
    size INTEGER NOT NULL CHECK (size >= 0),
    received_at INTEGER NOT NULL,
    subject TEXT,
    base_subject TEXT NOT NULL,
    header_message_id TEXT
);
CREATE INDEX messages_by_thread ON messages (mail_account_id, thread_id);

-- Every Message-ID a message carries: its own, In-Reply-To and References.
CREATE TABLE message_thread_keys (
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    header_message_id TEXT NOT NULL,
    message_id TEXT NOT NULL REFERENCES messages (id),
    PRIMARY KEY (mail_account_id, header_message_id, message_id)
);

CREATE TABLE mailbox_messages (
    mailbox_id TEXT NOT NULL REFERENCES mailboxes (id),
    message_id TEXT NOT NULL REFERENCES messages (id),
    uid INTEGER NOT NULL CHECK (uid > 0),
    modseq INTEGER NOT NULL CHECK (modseq > 0),
    PRIMARY KEY (mailbox_id, uid),
    UNIQUE (mailbox_id, message_id)
);

CREATE TABLE changes (
    mail_account_id TEXT NOT NULL REFERENCES mail_accounts (id),
    change INTEGER NOT NULL CHECK (change > 0),
    data_type TEXT NOT NULL,
    entity_id TEXT NOT NULL,
    PRIMARY KEY (mail_account_id, change, data_type, entity_id)
);
