#!/usr/bin/env bash
# Loads sample data (scripts/seed.cql). If sim-devices.csv from farm-loadsim exists,
# also registers those devices and fields so the engine can run their loops.
set -euo pipefail

cd "$(dirname "$0")/.."
CQLSH="${CQLSH:-docker compose exec -T scylla cqlsh}"

echo "→ sample farm"
$CQLSH < scripts/seed.cql

CSV="${SIM_DEVICES_FILE:-backend/sim-devices.csv}"
if [[ -f "$CSV" ]]; then
  echo "→ simulated devices from $CSV"
  awk -F, '{
    printf "INSERT INTO farm.devices (device_id, field_id, kind) VALUES (%s, %s, '"'"'soil'"'"');\n", $3, $2;
    printf "INSERT INTO farm.devices_by_field (field_id, device_id, kind) VALUES (%s, %s, '"'"'soil'"'"');\n", $2, $3;
    printf "INSERT INTO farm.field_state (field_id, farm_id, crop, stage, grid_cell, automation_enabled, auto_threshold, max_litres_day) VALUES (%s, %s, '"'"'rice'"'"', '"'"'tillering'"'"', '"'"'cell-sim'"'"', false, 0.85, 4000);\n", $2, $1;
  }' "$CSV" | $CQLSH
fi
echo "✓ seed done"
