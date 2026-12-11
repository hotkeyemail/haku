-- Only an outbound copy signed by Compute is eligible for the Haku relay.
ALTER TABLE submissions ADD COLUMN haku_dkim_signed INTEGER NOT NULL DEFAULT 0
    CHECK (haku_dkim_signed IN (0, 1));
