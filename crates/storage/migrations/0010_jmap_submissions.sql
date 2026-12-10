-- Keep JMAP's source IDs even when the client deletes the Email or Thread.
CREATE TABLE jmap_submissions (
    submission_id TEXT PRIMARY KEY NOT NULL REFERENCES submissions (id) ON DELETE CASCADE,
    email_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    created_change INTEGER NOT NULL CHECK (created_change > 0)
);

CREATE INDEX submissions_by_account ON submissions (mail_account_id, accepted_at, id);
