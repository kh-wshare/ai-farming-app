#!/usr/bin/env bash
# Scale sweep (NFR-04, NFR-06): runs scripts/loadtest.sh at several loop counts with the same
# per-field traffic, then plots p99 loop lag and p99 DB latency against loop count.
#
# Pass: every run passes its own gates, and from LOAD_RISE_FROM to LOAD_RISE_TO loops each p99
# (reading → decision, DB read, DB write) rises by less than LOAD_MAX_RISE. A rise smaller than
# the noise floor (50 ms for loop lag, 0.5 ms for the DB) is not counted: at a few milliseconds,
# 20% is run-to-run noise.
#
# Needs ScyllaDB, MQTT and NATS running with the schema applied: `make up schema`.
# Usage: scripts/loadtest-sweep.sh   (or `make loadtest-sweep`)
set -euo pipefail

cd "$(dirname "$0")/.."
SIZES="${LOAD_SWEEP:-50 1000 10000}"
FROM="${LOAD_RISE_FROM:-1000}"
TO="${LOAD_RISE_TO:-10000}"
MAX_RISE="${LOAD_MAX_RISE:-0.20}"
OUT="${LOAD_SWEEP_OUT:-backend/target/loadtest-sweep}"
# Launch traffic per field (tech spec §8.1): 3 sensors, a reading a minute. 3 minutes per run so
# the 60 s metric windows measure steady state, not start-up.
export LOAD_DEVICES_PER_FIELD="${LOAD_DEVICES_PER_FIELD:-3}"
export LOAD_INTERVAL_SECS="${LOAD_INTERVAL_SECS:-60}"
export LOAD_DURATION_SECS="${LOAD_DURATION_SECS:-180}"

rm -rf "$OUT" && mkdir -p "$OUT"
CSV="$OUT/results.csv"
echo "fields,loops,readings_per_sec,loop_p99,r2d_p99,db_read_p99_ms,db_write_p99_ms,commands,passed" >"$CSV"
failed=()
for n in $SIZES; do
  echo "━━ $n loops ━━"
  passed=1
  LOAD_FIELDS="$n" LOAD_OUT_DIR="$OUT/$n" scripts/loadtest.sh | tail -4 || { passed=0; failed+=("$n loops: run gates"); }
  [[ -f "$OUT/$n/results.env" ]] || { echo "✗ no results for $n loops"; exit 1; }
  # shellcheck disable=SC1091
  (source "$OUT/$n/results.env"
   echo "$fields,$loops,$readings_per_sec,$loop_p99,$r2d_p99,$db_read_p99_ms,$db_write_p99_ms,$commands,$passed") >>"$CSV"
done

python3 scripts/plot_sweep.py "$CSV" >"$OUT/sweep.svg"

col() { awk -F, -v n="$1" -v c="$2" 'NR == 1 { for (i = 1; i <= NF; i++) k[$i] = i; next } $1 == n { print $k[c] }' "$CSV"; }
rise_check() { # column label scale floor unit
  local a b
  a=$(col "$FROM" "$1"); b=$(col "$TO" "$1")
  [[ -n "$a" && -n "$b" ]] || { echo "| ❔ | $2: needs runs at $FROM and $TO loops |"; return; }
  awk -v a="$a" -v b="$b" -v s="$3" -v floor="$4" -v max="$MAX_RISE" -v l="$2" -v u="$5" -v f="$FROM" -v t="$TO" 'BEGIN {
    a *= s; b *= s; rise = (a > 0 ? (b - a) / a : 0)
    ok = (rise < max || b - a < floor)
    printf "| %s | %s p99 %s → %s loops: %.2f → %.2f %s (%+.0f%%) |\n", (ok ? "✅" : "❌"), l, f, t, a, b, u, rise * 100
    exit !ok }' || failed+=("$2 rise")
}

{
  echo "### Scale sweep: ${SIZES// / → } loops"
  echo
  echo "Per field: $LOAD_DEVICES_PER_FIELD sensors and a valve, a reading every ${LOAD_INTERVAL_SECS}s, ${LOAD_DURATION_SECS}s per run."
  echo
  echo "| Loops | Readings/s | Reading → decision p99 | Loop p99 | DB read p99 | DB write p99 | Valve commands | Run gates |"
  echo "|---:|---:|---:|---:|---:|---:|---:|---|"
  awk -F, 'NR > 1 { printf "| %d | %d | %.0f ms | %.0f ms | %.2f ms | %.2f ms | %d | %s |\n", $1, $3, $5 * 1000, $4 * 1000, $6, $7, $8, ($9 == 1 ? "✅" : "❌") }' "$CSV"
  echo
  echo "| | Gate: p99 rises < $(awk -v m="$MAX_RISE" 'BEGIN { print m * 100 }')% from $FROM to $TO loops |"
  echo "|---|---|"
  rise_check r2d_p99 "reading → decision" 1000 50 ms
  rise_check db_read_p99_ms "DB read" 1 0.5 ms
  rise_check db_write_p99_ms "DB write" 1 0.5 ms
  echo
  echo "Chart: \`$OUT/sweep.svg\`"
} >"$OUT/summary.md"
cat "$OUT/summary.md"
[[ -n "${GITHUB_STEP_SUMMARY:-}" ]] && cat "$OUT/summary.md" >>"$GITHUB_STEP_SUMMARY"

if ((${#failed[@]})); then
  echo "✗ sweep failed: ${failed[*]}; reports in $OUT"
  exit 1
fi
echo "✓ sweep passed; report in $OUT"
