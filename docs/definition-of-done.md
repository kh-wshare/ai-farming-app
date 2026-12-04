# Definition of Done

A Trello card moves to **Done** only when all of these are true.

## Every change

1. Code is merged to `main` through a reviewed pull request (one approval minimum).
2. CI is green: Rust fmt + clippy + unit tests + audit, integration tests against ScyllaDB, the CI load test, web lint + build, mobile lint + type check + bundle.
3. Acceptance criteria on the Trello card are met ("Done when…").
4. Requirement IDs (FR / NFR / UC) the card covers are named in the PR.
5. No secrets in the repository, config files or logs. New config values are in `.env.example` and `docs/config-and-secrets.md`; new secrets are typed `Secret` and exist in the staging and production secret stores.

## Backend

6. Hot-path queries name a full partition key, are prepared at startup, and use the consistency level in tech spec §5.
7. Schema changes ship as a new `schema/V0xx__name.cql` file (see `schema/README.md`); only additive changes in one release. A merged migration is never edited: farm-migrate refuses a changed file.
8. New metrics are exposed on `/metrics` and, when user-facing, have a Grafana panel.
9. Anything that can act on a device passes through the safety guard (NFR-13) and has a test for the block case.

## Mobile and web

10. Built with HeroUI components (`heroui-native`, `@heroui/react`) and theme tokens, no hard-coded colours.
11. Text contrast ≥ 4.5:1 (`make contrast` checks the theme tokens), touch targets ≥ 44 px, works at phone width.
12. Works offline where the design says so (cached data, queued actions).
13. Screenshots in the PR; the design canvas is updated if the screen changed.

## Performance-sensitive work

14. For changes to ingest, the engine or the data model: load test at 2× current loop count passes the release gate (tech spec §12).
