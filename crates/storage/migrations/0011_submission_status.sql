-- What Worker reports about delivery, applied by version.
ALTER TABLE submissions ADD COLUMN status_version INTEGER NOT NULL DEFAULT 0 CHECK (status_version >= 0);
ALTER TABLE submissions ADD COLUMN delivery_ended_at INTEGER;
-- Identify the Message in a failure notice, and are cleared once delivery has ended.
ALTER TABLE submissions ADD COLUMN original_message_id TEXT;
ALTER TABLE submissions ADD COLUMN original_subject TEXT;
ALTER TABLE submission_recipients ADD COLUMN delivery TEXT;
-- Set with the notice and kept when the notice is deleted, so it is never written again.
ALTER TABLE submission_recipients ADD COLUMN notice_email_id TEXT;
