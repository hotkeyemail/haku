-- Mark change log entries that changed only an object's counts, so
-- Mailbox/changes can return updatedProperties (RFC 8621 section 2.2).
ALTER TABLE changes ADD COLUMN counts_only INTEGER NOT NULL DEFAULT 0 CHECK (counts_only IN (0, 1));
UPDATE changes SET counts_only = 1 WHERE data_type = 'Mailbox';
