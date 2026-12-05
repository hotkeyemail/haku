-- Record what each change log entry did, so /changes can tell created
-- objects from updated ones and Mailbox/changes can return updatedProperties
-- when only counts changed (RFC 8621 section 2.2).
ALTER TABLE changes ADD COLUMN kind TEXT NOT NULL DEFAULT 'updated'
    CHECK (kind IN ('created', 'updated', 'counts'));
UPDATE changes SET kind = 'created' WHERE data_type = 'Email';
UPDATE changes SET kind = 'counts' WHERE data_type = 'Mailbox';
UPDATE changes SET kind = 'created'
WHERE data_type = 'Thread' AND change = (
    SELECT min(f.change) FROM changes f
    WHERE f.mail_account_id = changes.mail_account_id
      AND f.data_type = 'Thread' AND f.entity_id = changes.entity_id
);
