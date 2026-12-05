# Seed a mail account

Run `bun install` from the repository root. Start a PostgreSQL database and set
`HAKU_REGISTRY_URL` to its URL with a role that can create tables and views.
Apply the registry migrations from the repository root.

```sh
bun run --filter @haku/api db:migrate
```

Start Compute in another terminal. Its PostgreSQL role needs `SELECT` on
`domain_routes` and access to the PostgreSQL database and schema.

| Compute setting | Value |
| --- | --- |
| `HAKU_REGISTRY_URL` | PostgreSQL URL for Compute's read-only role |
| `HAKU_COMPUTE_BIND` | Private listener address, for example `127.0.0.1:8081` |
| `HAKU_INSTANCE_DIRECTORY` | Path to a private, persistent data directory writable by Compute |
| `HAKU_CONTROL_PLANE_SECRET` | Shared random token, generated with `openssl rand -hex 32` |

```sh
cargo run --bin haku-compute
```

In the seed terminal, keep the same PostgreSQL database in `HAKU_REGISTRY_URL`,
with a role that can select and insert instances and domains. Set these
additional variables before running the seed.

| Seed setting | Value |
| --- | --- |
| `HAKU_COMPUTE_URL` | Private HTTP origin or HTTPS origin terminating TLS for Compute |
| `HAKU_CONTROL_PLANE_SECRET` | Same token as Compute |
| `HAKU_SEED_INSTANCE_ID` | UUID for the instance, reused on retries |
| `HAKU_SEED_MAIL_ADDRESS` | Mail account address on a domain the operator controls |
| `HAKU_SEED_MAIL_PASSWORD` | Initial mail password, up to 1024 UTF-8 bytes |

```sh
bun run --filter @haku/api seed
```

The operator admits the seed domain to routing. Compute creates the local
instance database on first use. If Compute is unavailable after the registry
write, rerun with the same instance and address once it is available. The seed
keeps the original password on retries and rejects domains owned by another
instance.
