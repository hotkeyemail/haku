-- Recognise a message a sender delivers again after a partial failure.
ALTER TABLE messages ADD COLUMN delivery_fingerprint TEXT;
CREATE INDEX messages_by_delivery_fingerprint
    ON messages (mail_account_id, delivery_fingerprint, received_at);
