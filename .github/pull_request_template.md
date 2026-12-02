## What and why

<!-- One or two sentences. Link the Trello card and the requirement IDs (FR-xx / NFR-xx / UC-x). -->

Trello:
Requirements:

## How it was tested

- [ ] Unit tests added or updated (`make test` passes)
- [ ] New queries or routes have integration tests; `make up schema it` passes
- [ ] Ingest, engine or data-model change: `make loadtest` passes
- [ ] Screenshots attached for UI changes (mobile and/or web)

## Checklist (Definition of Done, docs/definition-of-done.md)

- [ ] CI is green: fmt, clippy, unit tests, audit, integration tests, load test, web and mobile checks
- [ ] Hot-path queries name a full partition key, are prepared at startup and use the consistency level in tech spec §5; no `ALLOW FILTERING`
- [ ] Schema change: a new `schema/V0xx__name.cql`, additive only, applied with `make schema`. Merged migrations are never edited
- [ ] No secrets in code, config or logs; new env vars added to `.env.example` and `docs/config-and-secrets.md`
- [ ] Docs updated if behaviour or an API changed
