#!/usr/bin/env bash
# Applies schema/V*.cql in order, once each, recording them in farm.schema_migrations.
# Usage: scripts/migrate.sh [local|prod]   (default: local)
# Runs cqlsh inside the compose "scylla" container; set CQLSH to override (e.g. "cqlsh my-host").
set -euo pipefail

cd "$(dirname "$0")/.."
ENV="${1:-local}"
CQLSH="${CQLSH:-docker compose exec -T scylla cqlsh}"

echo "→ keyspace ($ENV)"
$CQLSH < "schema/keyspace.$ENV.cql"

# The bookkeeping table is created by V001 itself, so the first run cannot query it yet.
applied=$($CQLSH -e "SELECT version FROM farm.schema_migrations" 2>/dev/null | grep -oE 'V[0-9]+' || true)

for f in schema/V*.cql; do
  v=$(basename "$f" | grep -oE '^V[0-9]+')
  if grep -qx "$v" <<<"$applied"; then
    echo "  $v already applied"
    continue
  fi
  echo "→ applying $f"
  $CQLSH < "$f"
  $CQLSH -e "INSERT INTO farm.schema_migrations (version, applied_at) VALUES ('$v', toTimestamp(now()))"
done
echo "✓ schema up to date"
