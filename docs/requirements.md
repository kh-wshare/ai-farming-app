# AI Farming App — Requirements Document

Version 1.0 · 2026-12-02

## 1. Overview

The app runs one AI decision loop per field, all at once, and gives each farmer a recommendation (irrigate, spray, fertilize, harvest) within seconds of new sensor or weather data. A Rust backend runs those loops; ScyllaDB is the shared, persistent memory every loop reads and writes.

**Problem.** Farmers decide on water, inputs and timing from experience and late information. Losses come from irrigating too late, spraying after an outbreak has spread, and missing weather windows.

**Vision.** Every field has an always-on agent that watches its data, remembers its history and acts or advises at the right moment.

**In scope (v1)**

- Field and farm registration, sensor and weather ingestion
- Concurrent AI decision loops per field
- Recommendations, alerts and an action log in a mobile app
- Automated irrigation control where hardware supports it
- Operations dashboard for latency and load

**Out of scope (v1)**

- Drone or satellite image processing (planned for v2)
- Marketplace, payments and crop insurance
- Training new models in-app; models are trained offline and deployed

## 2. Users and stakeholders

| Role | Needs | Main surface |
| --- | --- | --- |
| Smallholder farmer | Clear, timely actions in plain language; works on a cheap phone and weak signal | Mobile app, SMS fallback |
| Commercial farm manager | Many fields at once, automation, reports | Mobile + web dashboard |
| Agronomist / extension officer | Review AI advice, override it, advise many farms | Web dashboard |
| Cooperative admin | Onboard members, see regional trends | Web dashboard |
| Platform operator (SRE) | Keep latency low as load grows | Monitoring dashboards |

## 3. Core use cases

Each use case is one kind of decision loop: observe new data, recall the field's memory, decide, act or advise, then write the outcome back.

| ID | Decision loop | Trigger | Output | Target response |
| --- | --- | --- | --- | --- |
| UC-1 | Smart irrigation | Soil moisture below threshold, or forecast change | Irrigate now / wait, with litres; valve command if automated | < 2 s from reading |
| UC-2 | Pest and disease alert | Farmer photo, humidity/temperature pattern, nearby outbreak reports | Risk level, likely cause, treatment advice | < 5 s for photo result |
| UC-3 | Fertilizer planning | Crop stage change, soil test upload | Type, amount and timing per field | < 10 s |
| UC-4 | Weather response | Severe weather alert for the field's area | Protective actions, pushed to all affected farmers | Fan-out to 100% of affected farms < 60 s |
| UC-5 | Yield and harvest timing | Daily batch + crop stage | Expected yield range, best harvest window | Daily, by 06:00 local |
| UC-6 | Farmer Q&A assistant | Farmer asks a question in the app | Answer grounded in that field's history | First token < 1.5 s |

**Example flow (UC-1).** A soil sensor reports 18% moisture. The ingest service writes it to ScyllaDB and wakes field F-102's loop. The loop reads the field's state row, the last 24 h of readings and the forecast. The model recommends 1,200 L now because no rain is expected for 3 days. The loop sends the valve command, logs the decision, and the farmer gets a push notification.

## 4. Functional requirements

Priority uses MoSCoW: M = must for v1, S = should, C = could.

| ID | Module | Requirement | Priority |
| --- | --- | --- | --- |
| FR-01 | Accounts | Farmers sign up with phone number + OTP; roles: farmer, manager, agronomist, admin | M |
| FR-02 | Farms & fields | Create farms and fields with boundary (GPS polygon), crop, variety, planting date, soil type | M |
| FR-03 | Devices | Register sensors and valves to a field; show last-seen time and battery | M |
| FR-04 | Ingestion | Accept sensor readings over MQTT and HTTPS; de-duplicate by device ID + timestamp | M |
| FR-05 | Ingestion | Pull weather forecasts per field location every hour | M |
| FR-06 | Decision loops | Run one long-lived loop per active field; wake it on new data or on a schedule | M |
| FR-07 | Decision loops | Each loop reads field state and recent history from ScyllaDB before deciding | M |
| FR-08 | Decision loops | Every decision is written to an append-only decision log with inputs, model version and confidence | M |
| FR-09 | Recommendations | Show each recommendation with a plain-language reason and confidence level | M |
| FR-10 | Recommendations | Farmer can accept, reject or snooze; feedback is stored for model improvement | M |
| FR-11 | Automation | Auto-run irrigation only when the farmer opted in and confidence ≥ a configurable threshold | S |
| FR-12 | Alerts | Push notifications; SMS fallback when the app has been offline for > 6 h | M |
| FR-13 | Pest detection | Farmer uploads a leaf photo; model returns likely pest/disease and treatment | S |
| FR-14 | Assistant | Chat assistant answers questions using the field's own history | S |
| FR-15 | Agronomist tools | Agronomist can review, override and annotate any AI decision for farms they advise | S |
| FR-16 | Reporting | Weekly report per farm: water used, alerts, actions taken | C |
| FR-17 | Offline | App caches last recommendations and queues farmer actions while offline | M |
| FR-18 | Admin | Feature flags and model version rollout per region | S |

## 5. Non-functional requirements

The hard requirement is that p99 latency stays flat as the number of concurrent loops grows 10×. Targets below are starting points to confirm in load tests.

| ID | Area | Requirement | Target |
| --- | --- | --- | --- |
| NFR-01 | DB latency | ScyllaDB single-partition read / write | p99 < 5 ms / < 3 ms |
| NFR-02 | Loop latency | Sensor reading → decision written | p99 < 2 s (rule/ML), < 5 s (LLM step) |
| NFR-03 | API latency | Mobile API responses | p95 < 300 ms |
| NFR-04 | Concurrency | Active decision loops per cluster | 10,000 at launch, 100,000 within 12 months |
| NFR-05 | Throughput | Sensor ingestion | 20,000 writes/s sustained, 3× burst |
| NFR-06 | Scale behaviour | Adding loops does not raise p99 by > 20% | Verified each release by load test |
| NFR-07 | Availability | Backend and database | 99.9% monthly; DB replication factor 3 |
| NFR-08 | Durability | No acknowledged write lost on a single node failure | Writes at LOCAL_QUORUM |
| NFR-09 | Offline | App usable on 2G / intermittent networks | Payloads < 50 KB; cached last state |
| NFR-10 | Security | TLS everywhere; device keys per sensor; role-based access | OWASP ASVS L2 |
| NFR-11 | Privacy | Farm data owned by the farmer; export and delete on request | Delete within 30 days |
| NFR-12 | Explainability | Every AI decision traceable to inputs and model version | 100% of decisions logged |
| NFR-13 | Safety | Automated actions have hard limits (max litres/day, no spraying in rain) | Enforced outside the model |
| NFR-14 | Usability | Recommendations readable by low-literacy users | Icons + voice; local languages |

## 6. System architecture

The system is a few Rust services around one ScyllaDB cluster. Decision loops are lightweight async tasks, so one worker node can run thousands of them.

```mermaid
flowchart TD
    S[Sensors and valves<br/>readings over MQTT] --> I[Ingest service - Rust]
    W[Weather service<br/>hourly forecasts] --> I
    A[Mobile and web app] <--> API[API service - Rust]
    I -- wakes the field loop --> E
    subgraph E[Decision engine - Rust, tokio]
        SC[Scheduler<br/>consistent hashing] --> L[Field decision loops<br/>one async task per field]
        L --> G[Safety guard<br/>hard limits]
    end
    L <--> M[Model server<br/>ML models + LLM]
    G --> N[Notifications<br/>push and SMS]
    E <-- read state, write decisions --> DB[(ScyllaDB cluster<br/>shared, persistent memory)]
    I --> DB
    API <--> DB
```

Data flows down: sensor and weather data enter through the ingest service, which wakes the field's loop. Every loop reads and writes ScyllaDB, and its decisions pass the safety guard before any valve moves or message goes out.

**Technology choices**

| Layer | Choice | Reason |
| --- | --- | --- |
| Language | Rust | No garbage-collector pauses, so tail latency stays predictable |
| Async runtime | tokio | Runs thousands of loops as cheap tasks on a few threads |
| HTTP API | axum | Built on tokio, low overhead |
| Database driver | scylla (scylla-rust-driver) | Async, prepared statements, shard-aware routing |
| Messaging | MQTT broker + rumqttc client | Standard for farm IoT, tolerant of weak links |
| Model serving | ONNX Runtime (ort crate) in-process; separate service for the LLM | Fast models skip a network hop; heavy ones scale on their own |
| Observability | tracing + Prometheus exporter, Grafana | Per-loop latency and backlog metrics |
| Hosting | Kubernetes or VMs; ScyllaDB Cloud or self-hosted | See open questions |

## 7. Data model (ScyllaDB)

Tables are designed query-first: each loop step is one single-partition read or write, so latency does not depend on how much data the cluster holds.

| Table | Partition key | Clustering | Holds | Why this shape |
| --- | --- | --- | --- | --- |
| field_state | field_id | — | Current crop stage, moisture, last decision, thresholds | Single-row partition: the loop's "working memory", read every iteration in one lookup |
| sensor_readings | (device_id, day) | ts DESC | Raw readings, TTL 90 days | Day bucket keeps partitions small; newest-first matches "last 24 h" reads |
| decision_log | (field_id, month) | decided_at DESC | Inputs, model version, output, confidence | Append-only audit trail (NFR-12); month bucket bounds partition size |
| field_counters | (field_id, day) | — | Water litres, alerts sent, actions taken | Counter columns: increment without read-before-write |
| feed_by_farmer | farmer_id | created_at DESC | Recommendations shown in the app | Denormalized copy for one fast app query |
| outbreaks_by_region | (region_id, week) | reported_at DESC | Pest/disease reports | Shared memory across loops: neighbouring fields learn from each other |

**Tradeoffs to accept or revisit**

- **Single-row partitions** give the fastest reads but no history; history lives in the bucketed time-series tables.
- **Counters** avoid read-modify-write races between loops, but a retried increment can double count, counters cannot carry a TTL, and they cannot share a table with normal columns. Use them for dashboards, not billing.
- **Denormalization** (feed_by_farmer) doubles some writes but keeps every app query to one partition.
- **No lightweight transactions on the hot path.** Fields are assigned to workers by consistent hashing instead of LWT locks, which add several round trips.
- **No ALLOW FILTERING or secondary indexes on hot paths.** A new query pattern gets a new table.
- **Consistency:** LOCAL_QUORUM for writes and decision reads; LOCAL_ONE for dashboard reads where slight staleness is fine.

Full CQL schema: see the Technical Specification.

## 8. Operations and monitoring

Latency is managed as a product feature: every release must pass a load test at 2× the current loop count without breaking the NFR-01/02 targets.

| Signal | Source | Alert when |
| --- | --- | --- |
| DB read/write latency p99 per shard | Scylla Monitoring Stack (Prometheus + Grafana) | p99 > 5 ms for 5 min |
| Hot partitions / large partitions | Scylla Monitoring, nodetool toppartitions | Any partition > 100 MB or one shard > 2× the average load |
| Loop lag (data arrival → decision) | Rust service metrics (tokio + Prometheus exporter) | p99 > 2 s |
| Loop backlog per worker | Rust service metrics | Queue depth growing for 10 min |
| Driver errors, timeouts, retries | scylla-rust-driver metrics | Timeout rate > 0.1% |
| Ingestion rate vs capacity | MQTT broker + ingest service | > 70% of tested capacity |
| Model latency and confidence drift | Model server | p95 latency up 30% or confidence distribution shifts |

**Practices**

- Use prepared statements and token-aware, shard-aware routing in the Rust driver so each query goes straight to the right CPU core.
- Cap in-flight queries per worker; apply back-pressure instead of queueing without limit.
- Run maintenance (repair, compaction tuning, scale-out) with Scylla Manager; add nodes before reaching 60% CPU.
- Load test with a loop simulator that replays real sensor traffic at 1×, 2× and 10× concurrency and plots p99 against loop count.
- Keep a runbook for node loss, hot partition, and ingestion spike.

## 9. Milestones, risks and open questions

**Milestones (proposed, about 7 months to v1)**

1. **Foundation (weeks 1–4):** Rust workspace, ScyllaDB cluster (3 nodes), schema v1, ingestion service, CI with a load-test stage.
2. **First decision loop (weeks 5–10):** UC-1 irrigation loop end to end on 50 simulated fields, then 10,000.
3. **Pilot app (weeks 11–18):** Mobile app with recommendations, alerts, offline mode; pilot with 20–50 real farms.
4. **More loops (weeks 19–24):** UC-2 pest alerts, UC-4 weather fan-out, agronomist dashboard.
5. **Hardening and launch (weeks 25–30):** 10× load test, security review, runbooks, v1 release.

**Risks**

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Poor rural connectivity | Late data, missed alerts | Edge buffering on gateways, SMS fallback, offline app |
| Wrong AI advice harms a crop | Lost trust, liability | Confidence thresholds, hard safety limits, agronomist override, clear "advice" wording |
| Hot partitions from busy devices | Latency spikes | Time-bucketed keys, monitoring of partition size |
| Sensor cost too high for smallholders | Low adoption | Manual input + weather-only mode; co-op shared sensors |
| LLM step too slow or costly at scale | Misses latency targets | Use LLM only for explanations and Q&A; keep core decisions on fast models |

**Open questions**

- [ ] Which crops and regions are in the pilot?
- [ ] Which languages must the app support at launch?
- [ ] Which sensor and valve hardware will we support first?
- [ ] Self-hosted ScyllaDB or ScyllaDB Cloud?
- [ ] Which models: in-house trained, open-source, or a hosted LLM API for the assistant?
- [ ] Business model: free for farmers via co-ops, subscription, or B2B?
