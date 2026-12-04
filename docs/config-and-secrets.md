# Configuration and secrets

How the services are configured in each environment, and how staging and production get their secrets.

## How configuration works

- Every value is an environment variable, read once at startup by `farm_common::Config` (`backend/crates/farm-common/src/config.rs`).
- If anything is missing or malformed, the service exits before connecting to anything, with **one error listing every problem**:

  ```
  Error: invalid configuration (APP_ENV=staging):
    - SCYLLA_NODES is required when APP_ENV=staging
    - ScyllaDB credentials are required when APP_ENV=staging: set SCYLLA_USERNAME and SCYLLA_PASSWORD_FILE
  ```

- `APP_ENV` sets the rules:

  | `APP_ENV` | Addresses | Credentials |
  | --- | --- | --- |
  | `local` (default) | Default to the docker-compose services on `127.0.0.1` | Optional (local containers run without auth) |
  | `staging`, `production` | Must be set; no defaults | Required for ScyllaDB and for each broker the service uses |

- A service is only asked for the brokers it uses. `farm-api` needs ScyllaDB and NATS (it wakes a field's loop when a farmer enters a reading by hand), plus its own `JWT_SECRET`. `farm-engine` needs ScyllaDB, MQTT (valve commands) and NATS. `farm-ingest` needs ScyllaDB, MQTT and NATS; its `weather` binary needs ScyllaDB and NATS.
- Secrets are held in a `Secret` type whose debug output is `[redacted]`. Logging a `Config` or an error never prints one.

Locally: `cp .env.example .env`. The `make` targets load `.env` automatically.

## Variables

| Variable | Used by | Local default | Staging / production |
| --- | --- | --- | --- |
| `APP_ENV` | all | `local` | `staging` or `production` |
| `SCYLLA_NODES` | all | `127.0.0.1:9042` | Required. Comma-separated contact points |
| `SCYLLA_KEYSPACE` | all | `farm` | `farm` |
| `SCYLLA_REPLICATION` | migrate | `datacenter1:1` | Required. `dc:factor[,dc:factor]`, e.g. `dc1:3`. Used only to create a new keyspace |
| `SCYLLA_USERNAME` | all | none | Required. One role per service; farm-migrate's role may change the schema, the services' roles may not |
| `SCYLLA_PASSWORD_FILE` 🔒 | all | none | Required |
| `DB_TIMEOUT_MS`, `DB_MAX_IN_FLIGHT` | all | `200`, `256` | Tune per load test |
| `MQTT_HOST`, `MQTT_PORT` | ingest, engine, loadsim | `127.0.0.1`, `1883` | Host required |
| `MQTT_USERNAME` | ingest, engine, loadsim | none | Required for ingest and engine |
| `MQTT_PASSWORD_FILE` 🔒 | ingest, engine | none | Required for ingest and engine |
| `NATS_URL` | ingest, engine, api | `nats://127.0.0.1:4222` | Required |
| `NATS_CREDS_FILE` 🔒 | ingest, engine, api | none | Required. NATS `.creds` file (user JWT + NKey seed) |
| `HTTP_ADDR` | api | `0.0.0.0:8080` | Same |
| `JWT_SECRET_FILE` 🔒 | api | none: a random key per start | Required. At least 32 bytes (`openssl rand -base64 48`). Signs access tokens and keys sign-in code hashes; rotating it signs everyone out at their next request |
| `OTP_DELIVERY` | api | `log` | `log` in staging (codes in the API log); `sms` (or `disabled`) in production, where `log` is refused. `sms` sends through the gateway below |
| `OTP_TEST_PHONE`, `OTP_TEST_CODE` | api | none | Local only: those phones (E.164, comma-separated) always get that 6-digit code. Refused unless `APP_ENV=local`. `make seed` links each to the demo farmer, except the demo agronomist's +15555550101 |
| `METRICS_ADDR` | all | `0.0.0.0:9100` | Same |
| `WEATHER_API_KEY_FILE` 🔒 | weather | none: Open-Meteo's free API | Required in production (the free API is non-commercial only). Switches the default URL to the paid API |
| `WEATHER_API_URL` | weather | free or paid Open-Meteo URL, by key | Same |
| `WEATHER_INTERVAL_SECS` | weather | `3600` | `3600`; at least 60 |
| `WORKER_ID` | engine | `engine-0` | Required. Use the pod name |
| `WORKERS` | engine | `WORKER_ID` | Required. Must include `WORKER_ID` |
| `PUSH_DELIVERY` | engine | `fcm` when `FCM_CREDENTIALS_FILE` is set, else `log` | `fcm` (`log` is refused in production) |
| `FCM_CREDENTIALS_FILE` 🔒 | engine | none | Required in production. The Firebase service account's JSON key, with permission to send FCM messages only |
| `FCM_API_URL` | engine | `https://fcm.googleapis.com` | Same |
| `SMS_DELIVERY` | engine, api | `twilio` when `TWILIO_ACCOUNT_SID` is set, else `log` | `twilio` (`log` is refused in production). farm-api reads it only with `OTP_DELIVERY=sms` |
| `TWILIO_ACCOUNT_SID` | engine, api | none | Required for `twilio` |
| `TWILIO_AUTH_TOKEN_FILE` 🔒 | engine, api | none | Required for `twilio`. Prefer an API key's secret over the account's main token |
| `TWILIO_FROM` | engine, api | none | Required for `twilio`: sender number in E.164, or a Messaging Service SID (`MG…`) |
| `TWILIO_API_URL` | engine, api | `https://api.twilio.com` | Same |
| `NOTIFY_MAX_PER_HOUR` | engine | `6` | Normal notifications per farmer per hour; severe alerts are always sent |
| `NOTIFY_SMS_AFTER_SECS` | engine | `21600` (6 h) | Also send by SMS when the farmer's app has not synced for this long |
| `RUST_LOG` | all | `info` | `info` |

🔒 = secret. Each `*_PASSWORD_FILE` also accepts a plain `*_PASSWORD`, for local testing only. Setting both is an error. File values have a trailing newline trimmed.

`farm-loadsim` reads `MQTT_USERNAME` / `MQTT_PASSWORD` directly when load-testing staging. Web (`VITE_API_URL`) and mobile (`EXPO_PUBLIC_API_URL`) values are compiled into public bundles, so **they must never hold a secret**.

## Secret manager (staging and production)

**Rule:** secrets live only in the secret manager. They are never in the repository, container images, Helm values in Git, CI logs or chat.

### Recommended setup

Where we host is still an open question (tech spec §11). Both supported targets use the same contract: **the secret manager writes each secret to a file, and the service is pointed at it with `*_FILE` / `NATS_CREDS_FILE`.** Files are preferred over plain environment variables because they don't show up in `kubectl describe`, `/proc/<pid>/environ` or crash reports.

| Hosting | Store | Delivery to the service |
| --- | --- | --- |
| Kubernetes (default plan) | Our cloud's managed store (AWS Secrets Manager, GCP Secret Manager or Azure Key Vault), or Vault if we self-host | [External Secrets Operator](https://external-secrets.io) syncs into a Kubernetes Secret, mounted read-only at `/run/secrets/farm/` |
| VMs with systemd | Same store, fetched by the deploy job | `LoadCredential=` in the unit; set `SCYLLA_PASSWORD_FILE=%d/scylla-password` |

Choose the store when hosting is decided, and record the choice here.

### Naming and access

- Path: `farm/<env>/<service>/<name>`, e.g. `farm/production/ingest/scylla-password`.
- Staging and production are **separate** stores or projects, and never share a credential.
- One credential per service: each service has its own ScyllaDB role, MQTT account and NATS user, with only the permissions it needs.
  On the broker, `farm-ingest` may only subscribe to `farm/+/device/+/reading`; `farm-engine` may only publish to `farm/+/device/+/command` and subscribe to `farm/+/device/+/ack`. On NATS, `farm-api` may only publish to `wake.>`.
- Access: developers can read staging. Production can be read only by the deploy pipeline's workload identity and two named admins. Access is reviewed each quarter.

### Rotation

- Rotate every 90 days, when someone with access leaves, and immediately on any suspected leak.
- Services read secrets at startup, so rotating means a rolling restart. To avoid downtime: create the new credential, update the secret, do a rolling restart, then revoke the old one.

### Kubernetes example

```yaml
apiVersion: external-secrets.io/v1
kind: ExternalSecret
metadata:
  name: farm-ingest
spec:
  refreshInterval: 1h
  secretStoreRef: { kind: ClusterSecretStore, name: farm-production }
  target: { name: farm-ingest-secrets }
  data:
    - { secretKey: scylla-password, remoteRef: { key: farm/production/ingest/scylla-password } }
    - { secretKey: mqtt-password,   remoteRef: { key: farm/production/ingest/mqtt-password } }
    - { secretKey: nats.creds,      remoteRef: { key: farm/production/ingest/nats-creds } }
---
# In the farm-ingest Deployment
env:
  - { name: APP_ENV, value: production }
  - { name: SCYLLA_USERNAME, value: farm_ingest }
  - { name: SCYLLA_PASSWORD_FILE, value: /run/secrets/farm/scylla-password }
  - { name: MQTT_USERNAME, value: farm-ingest }
  - { name: MQTT_PASSWORD_FILE, value: /run/secrets/farm/mqtt-password }
  - { name: NATS_CREDS_FILE, value: /run/secrets/farm/nats.creds }
volumeMounts:
  - { name: secrets, mountPath: /run/secrets/farm, readOnly: true }
volumes:
  - { name: secrets, secret: { secretName: farm-ingest-secrets } }
```

## Adding a value or a secret

1. Add the field to `Config` (or a service-specific struct) and parse it with the `Reader` helpers. A secret goes through `Reader::secret` and is typed `Secret`.
2. Add a test for the missing and malformed cases.
3. Add it to `.env.example` (secrets commented out, with no real value) and to the table above.
4. For a secret, create it in the staging and production stores, and add it to the service's `ExternalSecret`.

## Not covered yet

- TLS from the services to ScyllaDB, the MQTT broker and NATS (NFR-10). This is needed before production, and its CA and client certificates will be delivered the same way.
- Secret scanning in CI (for example gitleaks) to catch a secret committed by mistake.
