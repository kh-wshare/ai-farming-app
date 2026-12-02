# Schema migrations

`V###__name.cql` files, applied in order by `farm-migrate` (`backend/crates/farm-migrate`).
The full data model and its rules are in [technical spec §4](../docs/technical-spec.md#4-data-model-cql).

```bash
make schema          # create the keyspace if needed, apply pending migrations
make schema-status   # what is applied, pending, failed half-way or changed
```

## Adding a migration

1. Add the next number: `V002__add_alert_log.cql`. Lower-case snake name, no gaps.
2. Write table names without a keyspace (`CREATE TABLE IF NOT EXISTS alert_log …`).
   farm-migrate applies the file inside `SCYLLA_KEYSPACE`.
3. Every `CREATE` has `IF NOT EXISTS`.
4. `cargo test` checks every file against these rules, and against ScyllaDB's limits:
   - a `TimeWindowCompactionStrategy` table needs a `default_time_to_live`;
   - TTL ÷ window size must be at most 50 windows.
   Then run `make schema` and `make it` locally.
5. Never edit a migration that has been merged. farm-migrate stores each file's SHA-256 and
   refuses to run if an applied file has changed. Fix it with a new migration.

## How farm-migrate applies them

- **Keyspace.** Created on the first run from `SCYLLA_REPLICATION` (`dc1:3`; local
  `datacenter1:1`). Tablets are off, because counter tables need vnodes on ScyllaDB 2025.1.
  An existing keyspace is never altered.
- **Bookkeeping.** `schema_migrations` records the version, checksum, statement count and
  time applied. `schema_lock` stops two runners at once. Its lock expires 15 minutes after a
  crash.
- **Partial failures.** CQL schema changes are not transactional. Progress is saved after
  each statement, and a migration that failed half-way resumes at the statement that failed.
- **Order.** A migration numbered below one already applied is refused. Renumber it.
- **Startup check.** Every service checks at startup that all migrations are applied, and
  refuses to start otherwise.

## Staging and production

Run `farm-migrate` once before deploying services that need the new schema: a CI/CD step or a
Kubernetes Job. Give it a ScyllaDB role that may change the schema. The services' roles get
data permissions only. Environment: `APP_ENV`, `SCYLLA_NODES`, `SCYLLA_KEYSPACE`,
`SCYLLA_REPLICATION`, `SCYLLA_USERNAME`, `SCYLLA_PASSWORD_FILE`
(see [config and secrets](../docs/config-and-secrets.md)).
