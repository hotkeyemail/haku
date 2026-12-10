-- Delivery and the Instance quota outlive a removed Mail Account.
CREATE TABLE submissions (
    id TEXT PRIMARY KEY NOT NULL,
    mail_account_id TEXT NOT NULL,
    envelope_sender TEXT NOT NULL,
    message_object TEXT NOT NULL,
    message_size INTEGER NOT NULL CHECK (message_size > 0),
    has_8bit_body INTEGER NOT NULL CHECK (has_8bit_body IN (0, 1)),
    accepted_at INTEGER NOT NULL,
    recipient_count INTEGER NOT NULL CHECK (recipient_count BETWEEN 1 AND 100)
);
CREATE INDEX submissions_by_time ON submissions (accepted_at);

CREATE TABLE submission_recipients (
    submission_id TEXT NOT NULL REFERENCES submissions (id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    address TEXT NOT NULL,
    PRIMARY KEY (submission_id, position),
    UNIQUE (submission_id, address)
);

CREATE TABLE outbox (
    job_id TEXT PRIMARY KEY NOT NULL,
    submission_id TEXT NOT NULL UNIQUE REFERENCES submissions (id),
    flag_version INTEGER NOT NULL CHECK (flag_version > 0)
);
CREATE INDEX outbox_by_flag_version ON outbox (flag_version, job_id);

CREATE TABLE outbox_state (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    closed_through INTEGER NOT NULL CHECK (closed_through >= 0)
);
INSERT INTO outbox_state VALUES (1, 0);
