-- The DKIM mode each domain signs with. Provider-managed is the default, so a
-- domain without a row is provider-managed.
CREATE TABLE dkim_domains (
    domain TEXT PRIMARY KEY NOT NULL CHECK (domain <> ''),
    mode TEXT NOT NULL DEFAULT 'provider_managed'
        CHECK (mode IN ('provider_managed', 'haku_managed'))
);

-- A selector is never deleted, so its name stays reserved for its domain.
-- Private keys are kept only while the selector is pending or active, sealed
-- with the key-encryption key named by kek_id.
CREATE TABLE dkim_selectors (
    id INTEGER PRIMARY KEY,
    domain TEXT NOT NULL REFERENCES dkim_domains (domain),
    name TEXT NOT NULL CHECK (name <> ''),
    algorithm TEXT NOT NULL DEFAULT 'rsa_2048' CHECK (algorithm IN ('rsa_2048')),
    state TEXT NOT NULL CHECK (state IN ('pending', 'active', 'retiring', 'revoked', 'removed')),
    public_key_spki_der BLOB NOT NULL,
    private_key_nonce BLOB,
    private_key_ciphertext BLOB,
    kek_id TEXT,
    created_at INTEGER NOT NULL,
    activated_at INTEGER,
    retired_at INTEGER,
    revoked_at INTEGER,
    removed_at INTEGER,
    remove_dns_after INTEGER,
    UNIQUE (domain, name),
    CHECK ((private_key_nonce IS NULL) = (private_key_ciphertext IS NULL)),
    CHECK ((private_key_ciphertext IS NULL) = (kek_id IS NULL)),
    CHECK ((state IN ('pending', 'active')) = (private_key_ciphertext IS NOT NULL)),
    CHECK (state NOT IN ('retiring', 'revoked', 'removed') OR remove_dns_after IS NOT NULL)
);

-- At most one pending and one active selector per domain.
CREATE UNIQUE INDEX dkim_selectors_one_pending ON dkim_selectors (domain) WHERE state = 'pending';
CREATE UNIQUE INDEX dkim_selectors_one_active ON dkim_selectors (domain) WHERE state = 'active';
