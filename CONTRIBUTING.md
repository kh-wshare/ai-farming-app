# Contributing

## Branches

- `main` is always releasable and protected: changes land only through pull requests with green CI.
- Branch names: `<type>/<trello-card-number>-<short-name>`, e.g. `feat/16-decision-loop-runtime`.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/):

```
<type>(<scope>): <summary in imperative mood>

feat(engine): coalesce wake events per field
fix(ingest): reject readings more than 10 minutes in the future
docs(spec): add sensor_hourly rollup table
```

Types: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `build`, `ci`, `chore`.
Scopes: `common`, `ingest`, `engine`, `models`, `api`, `notify`, `loadsim`, `migrate`, `schema`, `web`, `mobile`, `deploy`, `spec`.

## Pull requests

Use the template. Keep PRs small (under ~400 changed lines where possible). Link the Trello card and move it to **In progress** when you open the PR, **Done** when it merges and meets `docs/definition-of-done.md`.

## Config and secrets

New settings are environment variables parsed in `farm_common::Config`, and secrets are typed `Secret`. Never commit a real value: see [docs/config-and-secrets.md](docs/config-and-secrets.md).

## Code style

- Rust: `cargo fmt`, `cargo clippy -- -D warnings`. No `unwrap()` outside tests. Errors with `anyhow` in binaries, `thiserror` in libraries.
- TypeScript: the project's ESLint / oxlint config, strict mode, no `any`.
- UI: HeroUI components and theme tokens only. The design source is the canvas linked in the README.
