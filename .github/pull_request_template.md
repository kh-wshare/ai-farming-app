## What and why

<!-- One or two sentences. Link the Trello card and the requirement IDs (FR-xx / NFR-xx / UC-x). -->

Trello:
Requirements:

## How it was tested

- [ ] Unit tests added or updated
- [ ] Ran locally against `docker compose` (ScyllaDB, MQTT, NATS)
- [ ] Screenshots attached for UI changes (mobile and/or web)

## Checklist (Definition of Done, docs/definition-of-done.md)

- [ ] CI is green (fmt, clippy, tests, lint, type check, build)
- [ ] Hot-path queries are single-partition and prepared; no `ALLOW FILTERING`
- [ ] New schema change has its own `schema/V0xx__*.cql` migration, additive only
- [ ] No secrets in code, config or logs; new env vars added to `.env.example` and `docs/config-and-secrets.md`
- [ ] Docs updated if behaviour or an API changed
