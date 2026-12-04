#!/usr/bin/env bash
# Load test with pass/fail gates: farm-loadsim → MQTT → farm-ingest → ScyllaDB + NATS → farm-engine.
# CI runs it on every PR (a smoke-scale check that catches regressions); the release gate at 2×
# production loop count runs on staging (tech spec §12).
#
# Needs ScyllaDB, MQTT and NATS running with the schema applied: `make up schema`.
# Usage: scripts/loadtest.sh   (tune with the LOAD_* variables below)
set -euo pipefail

cd "$(dirname "$0")/.."
FIELDS="${LOAD_FIELDS:-200}"
PER_FIELD="${LOAD_DEVICES_PER_FIELD:-2}"
INTERVAL="${LOAD_INTERVAL_SECS:-1}"
DURATION="${LOAD_DURATION_SECS:-60}"
MIN_STORED="${LOAD_MIN_STORED:-0.99}"          # share of acknowledged readings ingest must store
MAX_LOOP_P99="${LOAD_MAX_LOOP_P99_SECS:-2}"    # loop p99 limit from the release gate
MAX_R2D_P99="${LOAD_MAX_R2D_P99_SECS:-2}"      # reading → decision p99 limit (NFR-02)
VALVES="${LOAD_VALVES:-1}"                      # 1: every field gets a valve, answered by valve-sim
MAX_DB_READ_P99_MS="${LOAD_MAX_DB_READ_P99_MS:-}"   # DB p99 limits; empty = report only (staging
MAX_DB_WRITE_P99_MS="${LOAD_MAX_DB_WRITE_P99_MS:-}" # release gate: 5 ms read, 3 ms write)
FEED_REQUESTS="${LOAD_FEED_REQUESTS:-2000}"      # GET /v1/feed calls after the readings
FEED_CONCURRENCY="${LOAD_FEED_CONCURRENCY:-20}"
MAX_FEED_P95_MS="${LOAD_MAX_FEED_P95_MS:-300}"   # NFR-03
OUT="${LOAD_OUT_DIR:-backend/target/loadtest-report}"
INGEST_METRICS=127.0.0.1:9111
ENGINE_METRICS=127.0.0.1:9112
API_METRICS=127.0.0.1:9113
API_ADDR=127.0.0.1:8098 # not 8080, so a dev API can keep running

# Fail before the build if the containers are down (seed.sh reaches ScyllaDB through compose).
# Skipped when CQLSH points seed.sh at a database outside docker compose.
if [[ -z "${CQLSH:-}" ]]; then
  running=$(docker compose ps --status running --services 2>/dev/null || true)
  missing=()
  for svc in scylla mqtt nats; do grep -qx "$svc" <<<"$running" || missing+=("$svc"); done
  if ((${#missing[@]})); then
    echo "✗ not running: ${missing[*]}. Start them and apply the schema first: make up schema loadtest"
    exit 1
  fi
fi

# Another ingest joins the same shared MQTT subscription and takes a share of the readings;
# another engine runs loops and answers acks. Either skews the numbers, so refuse to start.
others=$(pgrep -fl 'farm-(ingest|engine)( |$)' || true)
if [[ -n "$others" ]]; then
  echo "✗ another farm-ingest or farm-engine is running; stop it first (e.g. Ctrl-C on make ingest):"
  echo "$others"
  exit 1
fi

BIN=backend/target/loadtest
echo "→ building (profile loadtest)"
cargo build --quiet --manifest-path backend/Cargo.toml --profile loadtest \
  -p farm-ingest -p farm-engine -p farm-loadsim -p farm-api

rm -rf "$OUT" && mkdir -p "$OUT"
CSV="$OUT/devices.csv"
echo "→ $FIELDS fields × $PER_FIELD devices"
SIM_FIELDS="$FIELDS" SIM_DEVICES_PER_FIELD="$PER_FIELD" SIM_VALVES="$VALVES" SIM_DEVICES_FILE="$CSV" \
  SIM_DURATION_SECS=0 "$BIN/farm-loadsim" >/dev/null
SIM_DEVICES_FILE="$CSV" scripts/seed.sh >/dev/null

pids=()
cleanup() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done; }
trap cleanup EXIT

METRICS_ADDR="$ENGINE_METRICS" RUST_LOG=warn "$BIN/farm-engine" >"$OUT/engine.log" 2>&1 &
pids+=($!)
METRICS_ADDR="$INGEST_METRICS" RUST_LOG=info "$BIN/farm-ingest" >"$OUT/ingest.log" 2>&1 &
pids+=($!)
if [[ "$VALVES" == 1 ]]; then
  "$BIN/valve-sim" >"$OUT/valve-sim.log" 2>&1 &
  pids+=($!)
fi
# farm-api for the feed check, with a key of its own that feed-load signs tokens with.
head -c 48 /dev/urandom | base64 >"$OUT/jwt.secret"
HTTP_ADDR="$API_ADDR" METRICS_ADDR="$API_METRICS" JWT_SECRET_FILE="$OUT/jwt.secret" RUST_LOG=warn \
  "$BIN/farm-api" >"$OUT/api.log" 2>&1 &
pids+=($!)

for _ in $(seq 60); do
  grep -q '"subscribed"' "$OUT/ingest.log" && curl -sf "http://$ENGINE_METRICS/metrics" >/dev/null &&
    curl -sf "http://$API_ADDR/health" >/dev/null &&
    { [[ "$VALVES" != 1 ]] || grep -q 'valve-sim ready' "$OUT/valve-sim.log"; } && break
  for p in "${pids[@]}"; do kill -0 "$p" 2>/dev/null || { echo "✗ a service exited:"; tail -20 "$OUT"/*.log; exit 1; }; done
  sleep 0.5
done
sleep 2 # let the MQTT subscription settle

echo "→ publishing for ${DURATION}s, every ${INTERVAL}s"
SIM_REUSE_DEVICES=1 SIM_DEVICES_FILE="$CSV" SIM_INTERVAL_SECS="$INTERVAL" SIM_DURATION_SECS="$DURATION" \
  "$BIN/farm-loadsim" 2>&1 | tee "$OUT/loadsim.log" | grep -E 'publishing|done|ERROR|Error' || true
summary=$(grep -E 'published=[0-9]+' "$OUT/loadsim.log" | tail -1 || true)
published=$(grep -oE 'published=[0-9]+' <<<"$summary" | cut -d= -f2 || true)
acked=$(grep -oE 'acked=[0-9]+' <<<"$summary" | cut -d= -f2 || true)
[[ -n "$published" && -n "$acked" ]] || { echo "✗ farm-loadsim did not finish"; tail -20 "$OUT/loadsim.log"; exit 1; }

# Value of a metric in Prometheus text format, 0 when absent (counters appear on first use).
metric() { # file name [label-filters, separated by ;]
  awk -v n="$2" -v f="${3:-}" '
    $1 ~ "^"n"({|$)" { ok = 1; k = split(f, fs, ";"); for (i = 1; i <= k; i++) if (!index($1, fs[i])) ok = 0; if (ok) v = $2 }
    END { print v+0 }' "$1"
}
scrape() {
  curl -sf "http://$INGEST_METRICS/metrics" >"$OUT/ingest.prom"
  curl -sf "http://$ENGINE_METRICS/metrics" >"$OUT/engine.prom"
}

# Wait until ingest has drained the broker's queue: its count stops moving.
scrape; last=-1
for _ in $(seq 30); do
  stored=$(metric "$OUT/ingest.prom" readings_accepted_total)
  [[ "$stored" == "$last" ]] && break
  last=$stored; sleep 1; scrape
done

# Wait until every valve command has an answer (valve-sim answers in ~100 ms).
if [[ "$VALVES" == 1 ]]; then
  for _ in $(seq 20); do
    sent=$(metric "$OUT/engine.prom" valve_commands_sent_total)
    answered=$(awk '$1 ~ /^valve_acks_total[{]/ { s += $2 } END { print s+0 }' "$OUT/engine.prom")
    [[ "$answered" -ge "$sent" ]] && break
    sleep 1; scrape
  done
fi

# NFR-03: the feed under load, now that the farmers' feeds have items.
echo "→ GET /v1/feed × $FEED_REQUESTS, $FEED_CONCURRENCY at a time"
FEED_API_URL="http://$API_ADDR" FEED_JWT_SECRET_FILE="$OUT/jwt.secret" SIM_DEVICES_FILE="$CSV" \
  FEED_REQUESTS="$FEED_REQUESTS" FEED_CONCURRENCY="$FEED_CONCURRENCY" \
  "$BIN/feed-load" >"$OUT/feed-load.log" 2>&1 || true
feed=$(grep -E '^feed requests=' "$OUT/feed-load.log" | tail -1 || true)
[[ -n "$feed" ]] || { echo "✗ feed-load did not finish"; tail -20 "$OUT/feed-load.log" "$OUT/api.log"; exit 1; }
field() { grep -oE "$1=[0-9.]+" <<<"$feed" | cut -d= -f2; }
feed_errors=$(field errors)
feed_p50=$(field p50_ms)
feed_p95=$(field p95_ms)
curl -sf "http://$API_METRICS/metrics" >"$OUT/api.prom" || true
# Server side, from the API's own histogram (seconds → ms).
feed_server_p95=$(awk -v s="$(metric "$OUT/api.prom" http_request_duration_seconds 'route="/v1/feed";status="200";quantile="0.95"')" \
  'BEGIN { printf "%.1f", s * 1000 }')

stored=$(metric "$OUT/ingest.prom" readings_accepted_total)
rejected=$(metric "$OUT/ingest.prom" readings_rejected_total)
loops=$(metric "$OUT/engine.prom" loops_owned)
iterations=$(metric "$OUT/engine.prom" loop_iterations_total)
loop_errors=$(metric "$OUT/engine.prom" loop_errors_total)
loop_p99=$(metric "$OUT/engine.prom" loop_iteration_seconds 'quantile="0.99"')
loop_p50=$(metric "$OUT/engine.prom" loop_iteration_seconds 'quantile="0.5"')
r2d_p99=$(metric "$OUT/engine.prom" reading_to_decision_seconds 'quantile="0.99"')
r2d_count=$(metric "$OUT/engine.prom" reading_to_decision_seconds_count)
commands=$(metric "$OUT/engine.prom" valve_commands_sent_total)
watered=$(metric "$OUT/engine.prom" valve_acks_total 'status="done"')
no_ack=$(metric "$OUT/engine.prom" valve_no_ack_total)
# DB p99 in ms: reads are the engine's; writes are the slower of ingest and engine.
ms() { awk -v s="$1" 'BEGIN { printf "%.2f", s * 1000 }'; }
db_read_p99=$(ms "$(metric "$OUT/engine.prom" db_query_seconds 'op="read";quantile="0.99"')")
db_write_p99=$(ms "$(awk -v a="$(metric "$OUT/ingest.prom" db_query_seconds 'op="write";quantile="0.99"')" \
  -v b="$(metric "$OUT/engine.prom" db_query_seconds 'op="write";quantile="0.99"')" 'BEGIN { print (a > b ? a : b) }')")
rate=$(awk -v s="$stored" -v d="$DURATION" 'BEGIN { printf "%.0f", s / d }')

# For scripts/loadtest-sweep.sh.
cat >"$OUT/results.env" <<RESULTS
fields=$FIELDS
loops=$loops
readings_per_sec=$rate
loop_p99=$loop_p99
r2d_p99=$r2d_p99
db_read_p99_ms=$db_read_p99
db_write_p99_ms=$db_write_p99
feed_p95_ms=$feed_p95
commands=$commands
RESULTS

failures=()
check() { # ok? description
  if [[ "$1" == 1 ]]; then printf '| ✅ | %s |\n' "$2"; else printf '| ❌ | %s |\n' "$2"; failures+=("$2"); fi
}
pass() { awk "BEGIN { exit !($1) }" && echo 1 || echo 0; }

{
  echo "### Load test: $FIELDS fields, $((FIELDS * PER_FIELD)) devices, ${DURATION}s"
  echo
  echo "Published $published readings ($acked acknowledged by the broker); ingest stored $stored (~$rate/s)."
  echo "Engine: $iterations loop iterations, p50 ${loop_p50}s, p99 ${loop_p99}s;"
  echo "reading → decision p99 ${r2d_p99}s over $r2d_count iterations."
  echo "DB p99: read ${db_read_p99} ms, write ${db_write_p99} ms."
  echo "Feed: $FEED_REQUESTS requests, $FEED_CONCURRENCY at a time: p50 ${feed_p50} ms, p95 ${feed_p95} ms (server side ${feed_server_p95} ms)."
  if [[ "$VALVES" == 1 ]]; then echo "Valves: $commands commands sent, $watered watered, $no_ack unanswered."; fi
  echo
  echo "| | Gate |"
  echo "|---|---|"
  check "$(pass "$acked == $published")" "broker acknowledged every reading ($acked / $published)"
  check "$(pass "$stored >= $MIN_STORED * $acked")" "ingest stored ≥ $MIN_STORED of them ($stored)"
  check "$(pass "$rejected == 0")" "no readings rejected ($rejected)"
  check "$(pass "$loops == $FIELDS")" "a decision loop for every field ($loops / $FIELDS)"
  check "$(pass "$loop_errors == 0")" "no loop errors ($loop_errors)"
  check "$(pass "$loop_p99 <= $MAX_LOOP_P99")" "loop p99 ≤ ${MAX_LOOP_P99}s (${loop_p99}s)"
  check "$(pass "$r2d_count > 0 && $r2d_p99 <= $MAX_R2D_P99")" "reading → decision p99 ≤ ${MAX_R2D_P99}s (${r2d_p99}s)"
  check "$(pass "$feed_errors == 0 && $feed_p95 <= $MAX_FEED_P95_MS")" "feed p95 ≤ ${MAX_FEED_P95_MS} ms, no errors (${feed_p95} ms, $feed_errors errors)"
  if [[ "$VALVES" == 1 ]]; then
    check "$(pass "$commands > 0 && $watered == $commands && $no_ack == 0")" "every valve command watered ($watered / $commands)"
  fi
  if [[ -n "$MAX_DB_READ_P99_MS" ]]; then
    check "$(pass "$db_read_p99 <= $MAX_DB_READ_P99_MS")" "DB read p99 ≤ ${MAX_DB_READ_P99_MS} ms (${db_read_p99} ms)"
  fi
  if [[ -n "$MAX_DB_WRITE_P99_MS" ]]; then
    check "$(pass "$db_write_p99 <= $MAX_DB_WRITE_P99_MS")" "DB write p99 ≤ ${MAX_DB_WRITE_P99_MS} ms (${db_write_p99} ms)"
  fi
} >"$OUT/summary.md" # not a pipe: check() must run in this shell to record failures
cat "$OUT/summary.md"
[[ -n "${GITHUB_STEP_SUMMARY:-}" ]] && cat "$OUT/summary.md" >>"$GITHUB_STEP_SUMMARY"

if ((${#failures[@]})); then
  echo "✗ load test failed; logs and metrics in $OUT"
  exit 1
fi
echo "✓ load test passed; report in $OUT"
