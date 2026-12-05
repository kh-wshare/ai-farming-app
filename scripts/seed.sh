#!/usr/bin/env bash
# Loads sample data (scripts/seed.cql). If sim-devices.csv from farm-loadsim exists,
# also registers those devices and fields so the engine can run their loops.
set -euo pipefail

cd "$(dirname "$0")/.."
CQLSH="${CQLSH:-docker compose exec -T scylla cqlsh}"

echo "→ sample farm"
$CQLSH < scripts/seed.cql

# OTP_TEST_PHONE (local .env, comma-separated) signs in with the fixed OTP_TEST_CODE. Each phone
# signs in as the demo farmer, except the demo agronomist's, which seed.cql already links.
if [[ -n "${OTP_TEST_PHONE:-}" ]]; then
  IFS=',' read -ra phones <<<"$OTP_TEST_PHONE"
  for raw in "${phones[@]}"; do
    phone=$(tr -d ' ().-' <<<"$raw")
    if [[ "$phone" == "+15555550101" ]]; then
      echo "→ test phone $phone signs in as the demo agronomist"
    elif [[ "$phone" =~ ^\+[1-9][0-9]{7,14}$ ]]; then
      echo "→ test phone $phone signs in as the demo farmer"
      echo "INSERT INTO farm.users_by_phone (phone, user_id) VALUES ('$phone', 11111111-1111-1111-1111-111111111111);" | $CQLSH
    else
      echo "! OTP_TEST_PHONE: $raw is not in international format (e.g. +85512345678); skipped"
    fi
  done
fi

# Two outbreaks this week in the demo region (11:104) for the agronomist's map: one on North
# paddy, one on a farm the demo agronomist does not advise. Both on rice, so the region's rice
# farmers are warned (card #30). Once per ISO week.
week=$(date -u +%G-W%V)
have=$($CQLSH -e "SELECT count(*) FROM farm.outbreaks_by_region WHERE region_id = '11:104' AND week = '$week';" | awk '/^ *[0-9]+ *$/ {print $1; exit}')
if [[ "${have:-0}" == "0" ]]; then
  echo "→ demo outbreaks for $week"
  $CQLSH <<CQL
INSERT INTO farm.outbreaks_by_region (region_id, week, reported_at, field_id, pest, crop, confidence, grid_cell, source, reported_by, note)
VALUES ('11:104', '$week', now(), 33333333-3333-3333-3333-333333333301, 'Brown planthopper', 'rice', 1.0, '115:1049', 'agronomist',
  44444444-4444-4444-4444-444444444444, 'On about a third of the hills near the inlet.');
INSERT INTO farm.outbreaks_by_region (region_id, week, reported_at, field_id, pest, crop, confidence, grid_cell, source, reported_by)
VALUES ('11:104', '$week', now(), 55555555-5555-5555-5555-555555555501, 'Rice blast', 'rice', 1.0, '116:1049', 'agronomist',
  66666666-6666-6666-6666-666666666666);
CQL
fi

CSV="${SIM_DEVICES_FILE:-backend/sim-devices.csv}"
if [[ -f "$CSV" ]]; then
  echo "→ simulated devices from $CSV"
  # Columns: farm_id,field_id,device_id[,kind]. A field's valve comes after its sensors, so the
  # UPDATE that turns automation on lands after the field_state INSERT. Simulated readings all fall
  # in one 15-minute bucket during a short run and the sim cell has no forecast, so the rules give
  # them low confidence (about 0.6); fields with a valve get a 0.5 opt-in threshold, and no daily
  # water cap (0), to exercise the command path. Each field is its own farmer (farmer_id =
  # field_id), so decisions fill many feeds for the load test's feed check.
  awk -F, '{
    kind = ($4 == "" ? "soil" : $4);
    printf "INSERT INTO farm.devices (device_id, field_id, kind) VALUES (%s, %s, '"'"'%s'"'"');\n", $3, $2, kind;
    printf "INSERT INTO farm.devices_by_field (field_id, device_id, kind) VALUES (%s, %s, '"'"'%s'"'"');\n", $2, $3, kind;
    if (kind == "soil") {
      printf "INSERT INTO farm.field_state (field_id, farm_id, farmer_id, crop, stage, grid_cell, automation_enabled, auto_threshold, max_litres_day) VALUES (%s, %s, %s, '"'"'rice'"'"', '"'"'tillering'"'"', '"'"'cell-sim'"'"', false, 0.85, 0);\n", $2, $1, $2;
    } else if (kind == "valve") {
      printf "UPDATE farm.field_state SET automation_enabled = true, auto_threshold = 0.5 WHERE field_id = %s;\n", $2;
    }
  }' "$CSV" | $CQLSH
fi
echo "✓ seed done"
