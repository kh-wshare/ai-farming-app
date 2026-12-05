# AI Farming App

One AI decision loop per field, running concurrently in Rust, with ScyllaDB as shared, persistent memory. Farmers get timely advice (irrigate, spray, fertilize, harvest) on a React Native app; agronomists review uncertain advice on a web dashboard.

| | |
| --- | --- |
| Requirements | [docs/requirements.md](docs/requirements.md) · [live doc](https://claude.ai/artifact/JtY3f8WYQnAfqgiQFHhozt) |
| Technical spec | [docs/technical-spec.md](docs/technical-spec.md) |
| UX/UI design (HeroUI v3) | [design canvas](https://claude.ai/artifact/S2kJD9tKVxsqwvqhmQ3uqU) |
| Tasks | [Trello board](https://trello.com/b/cudDOvH6/ai-farming-app) |
| Definition of Done | [docs/definition-of-done.md](docs/definition-of-done.md) · [CONTRIBUTING.md](CONTRIBUTING.md) |
| Config and secrets | [docs/config-and-secrets.md](docs/config-and-secrets.md) |

## Repository layout

```text
backend/                 Rust workspace (tokio, axum, scylla driver)
  crates/farm-common     config, domain types, ScyllaDB store, telemetry
  crates/farm-models     decision models (rule-based irrigation baseline)
  crates/farm-engine     scheduler + one async loop per field + safety guard
  crates/farm-ingest     MQTT readings → ScyllaDB → NATS wake events
  crates/farm-api        REST API for app and dashboard
  crates/farm-notify     push / SMS behind one trait
  crates/farm-loadsim    synthetic sensor traffic for load tests
web/                     Agronomist dashboard: React 19, Vite, Tailwind v4, HeroUI v3
mobile/                  Farmer app: React Native (Expo), HeroUI Native, Uniwind
schema/                  versioned CQL migrations (V###__name.cql), applied by farm-migrate
scripts/                 seed.sh, seed.cql, loadtest.sh
deploy/                  Prometheus, Grafana, Mosquitto config
docs/                    requirements, technical spec, Definition of Done
```

## Prerequisites

Rust (stable, 1.88+), Node 22, Docker with Compose. For the mobile app: the Expo Go app on a phone, or Android Studio / Xcode simulators.

## Run it locally

```bash
cp .env.example .env   # make loads it; see docs/config-and-secrets.md
make install   # web and mobile npm dependencies
make up        # ScyllaDB, MQTT, NATS, Prometheus, Grafana
make schema    # keyspace + tables (farm-migrate; `make schema-status` to inspect)
make seed      # demo farmer, farm, 3 fields, 1 sensor

# each in its own terminal
make api       # http://localhost:8080/health
make ingest
make engine
make web       # http://localhost:5173
make mobile    # scan the QR code with Expo Go
```

Sign in as the demo farmer with `+1 555 555 0100`; farm-api logs the code. To skip the log, set `OTP_TEST_PHONE` and `OTP_TEST_CODE` in your `.env` (local only) and run `make seed` again: that phone always gets that code.

Send a test reading for the demo sensor (any MQTT client):

```bash
mosquitto_pub -h localhost -t "farm/22222222-2222-2222-2222-222222222222/device/44444444-4444-4444-4444-444444444401/reading" \
  -m "{\"ts\": $(date +%s), \"m\": {\"soil_moisture\": 18.2}, \"bat\": 3.7}"
```

The engine logs a decision, and `GET /v1/feed?farmer_id=11111111-1111-1111-1111-111111111111` returns it.

Load test: `SIM_FIELDS=1000 make loadsim`, then `make seed` again to register the simulated devices. To restart the simulator on the same devices without seeding again, set `SIM_REUSE_DEVICES=1`. With `SIM_VALVES=1` each field also gets a valve and automation turned on; run `cargo run -p farm-loadsim --bin valve-sim` to answer the engine's commands. Metrics are in Grafana at http://localhost:3000.

## Checks

CI (`.github/workflows/ci.yml`) runs these jobs in parallel on every PR and every push to main. Each job must finish within 15 minutes.

| Job | What | Locally |
| --- | --- | --- |
| Backend · fmt, clippy, unit tests | `cargo fmt --check`, clippy with warnings denied, `cargo test` | `make test` |
| Backend · security audit | `cargo audit` | `cargo audit` in `backend/` |
| Backend · integration tests | farm-migrate applies `schema/`; store, API and migration-runner tests against ScyllaDB | `make up schema it` |
| Backend · load test | loadsim → ingest → engine → valve-sim for 60 s with pass/fail gates | `make up schema loadtest` |
| Web, Mobile | lint, type check, build or bundle | `make test` |

Integration tests are marked `#[ignore]`, so a plain `cargo test` needs no database. They use fresh random ids, so they can run against your dev database.

The CI load test is small: 200 fields, 400 devices, 400 readings/s. It fails if any reading is lost or rejected, if a field has no loop, if a loop errors, if loop p99 or reading → decision p99 (NFR-02) is over 2 s, if a valve command goes unanswered, or if `GET /v1/feed` p95 is over 300 ms (NFR-03; `LOAD_MAX_FEED_P95_MS`, with `LOAD_FEED_REQUESTS` calls, `LOAD_FEED_CONCURRENCY` at a time). It reports DB p99 read and write latency; set `LOAD_MAX_DB_READ_P99_MS` / `LOAD_MAX_DB_WRITE_P99_MS` to gate on them (staging uses 5 and 3). Its report, logs and metrics are uploaded as the `loadtest-report` artifact. The release gate at 2× the production loop count runs on staging (tech spec §12).

To try the launch load locally (10,000 loops, 3 devices each, a reading a minute; tech spec §8.1): `LOAD_FIELDS=10000 LOAD_DEVICES_PER_FIELD=3 LOAD_INTERVAL_SECS=60 LOAD_DURATION_SECS=180 make loadtest`.

`make loadtest-sweep` (about 20 minutes) runs that traffic at 50, 1,000 and 10,000 loops and writes `backend/target/loadtest-sweep/summary.md` and `sweep.svg`, a chart of p99 loop lag and p99 DB latency against loop count (NFR-04, NFR-06). It fails if a run fails its gates or if a p99 rises 20% or more from 1,000 to 10,000 loops. Rises under 50 ms of loop lag or 0.5 ms of DB latency are treated as noise. Tune it with `LOAD_SWEEP`, `LOAD_RISE_FROM`, `LOAD_RISE_TO` and `LOAD_MAX_RISE`.

## Status

This is the Phase 1 scaffold. What works and what's next:

| Area | Now | Next (Trello) |
| --- | --- | --- |
| Ingest | MQTT intake, validation, de-dup by key, readings stored, wake events; hourly Open-Meteo forecasts per grid cell (`make weather`) that wake loops when rain or temperature changes | HTTPS intake, gateway replay, per-device auth, a standby weather puller |
| Engine | Rendezvous scheduler, per-field loops with coalescing and back-pressure; each loop recalls its 24 h of soil moisture (incremental reads), the forecast, field area and today's water use, and writes the newest reading back; baseline irrigation model, safety guard, decision log + counters + feed; opt-in valve commands with ack, retry and a farmer alert when the valve does not answer; severe weather alerts (storm, heavy rain, extreme heat) with protective actions for the crop, sent to every farmer in the area as soon as the forecast shows them; pest warnings to farmers growing the same crop in the region when an outbreak is reported nearby; notifications by FCM push with SMS fallback (Twilio) and a per-farmer rate limit | Start loops for fields that get no wake, NATS KV heartbeats |
| API | `/health`; phone sign-in (SMS code, 15-min JWT, rotating refresh tokens, roles); farms, fields (boundary, area, weather cell), device pairing and soil readings entered by hand; field state and farmer feed scoped to the signed-in user, each item with its action (water now, watering automatically, no watering needed); a decision's reasons, safety checks and 24 h of soil moisture, and a field's decision history; response time per route; accept / reject / snooze on advice, which holds rejected or snoozed advice back; sign-in codes by SMS (Twilio); push-token registration; agronomist review queue and overrides; outbreak reports by region | Unpairing devices, photos, assistant |
| Web | Agronomist dashboard (HeroUI v3): phone sign-in; the farms they advise; a review queue of unsure or farmer-reported advice to approve or change; a map and list of pest and disease outbreaks around their farms, and reporting one (demo agronomist: `+15555550101`) | Device health, outbreaks from leaf photos |
| Mobile | Expo + HeroUI Native, 5 tabs. Sign in (phone + SMS code, language picker: English, Khmer draft; the 15-minute token is renewed in the background, so the farmer stays signed in until 30 days unused) and Home (weather, today's advice, fields) built from the design; advice with an icon per action and its reasons, chart and safety checks from farm-api; field list from farm-api with a farm picker for farmers with several farms, adding a field by walking its corners with GPS, pairing a sensor or valve by its QR code, and entering soil moisture by hand; works offline with the last feed and field state saved on the phone and answers queued until it reconnects; optional demo sign-in for running without farm-api | Weather API, a map view of the boundary, remaining screens |

Unit tests cover the safety guard, scheduler, baseline model, payload parsing, helpers and a lint of every `schema/` migration. Integration tests run the store's queries and the API routes against ScyllaDB with the real schema, and the CI load test runs ingest and the engine end to end.
