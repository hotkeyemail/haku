CREATE TABLE mail_accounts (
    address TEXT PRIMARY KEY NOT NULL,
    password_hash TEXT NOT NULL,
    change_counter INTEGER NOT NULL DEFAULT 0 CHECK (change_counter >= 0)
);
