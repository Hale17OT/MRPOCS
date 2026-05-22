#!/usr/bin/env bash
# Reproducible benchmark runner. Usage: ./benchmarks/run.sh {smoke|full}
#
# Drives a running mrp-api container (or local binary) against a Postgres
# reachable via MRP_DATABASE_URL. Writes results under benchmarks/results/.
# Exits non-zero if any measured metric exceeds its baseline by more than
# the tolerance (default 25 %).
#
# The runner is intentionally small (no extra dependencies beyond bash +
# curl + jq + psql) so it can run inside the same container the API is
# built in.

set -euo pipefail

TIER="${1:-smoke}"
case "$TIER" in
    smoke|full) ;;
    *)
        echo "usage: $0 {smoke|full}" >&2
        exit 2
        ;;
esac

HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(dirname "$HERE")"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
OUT_DIR="$HERE/results/$STAMP"
mkdir -p "$OUT_DIR"

API_URL="${MRP_API_URL:-http://localhost:3000}"
DB_URL="${MRP_DATABASE_URL:-postgres://mrp:mrp@localhost:5432/mrp}"
TAG="${MRP_BENCH_TAG:-BENCH}"

echo "[bench] tier=$TIER tag=$TAG api=$API_URL"
echo "[bench] output dir: $OUT_DIR"

# --------------------------------------------------------------------------
# Seed
# --------------------------------------------------------------------------
echo "[bench] seeding ($TIER) ..."
if [[ "$TIER" == "smoke" ]]; then
    psql "$DB_URL" -v ON_ERROR_STOP=1 -v tag="'$TAG'" \
        -f "$HERE/seed/generate.sql" > "$OUT_DIR/seed.log" 2>&1
else
    psql "$DB_URL" -v ON_ERROR_STOP=1 -v tag="'$TAG'" \
        -f "$HERE/seed/generate_full.sql" > "$OUT_DIR/seed.log" 2>&1
fi

# --------------------------------------------------------------------------
# Measure helpers
# --------------------------------------------------------------------------
metrics_json="["
first=1

measure_curl() {
    local key="$1"; shift
    local start end ms
    start=$(date +%s%3N)
    "$@" > /dev/null
    end=$(date +%s%3N)
    ms=$((end - start))
    record_metric "$key" "$ms"
}

measure_psql() {
    local key="$1"; shift
    local sql="$1"; shift
    local start end ms
    start=$(date +%s%3N)
    psql "$DB_URL" -q -t -c "$sql" > /dev/null
    end=$(date +%s%3N)
    ms=$((end - start))
    record_metric "$key" "$ms"
}

record_metric() {
    local key="$1" ms="$2"
    local baseline
    baseline=$(jq -r ".metrics[\"$key\"] // \"null\"" "$HERE/baselines.json")
    local tolerance
    tolerance=$(jq -r ".tolerance_pct" "$HERE/baselines.json")
    local pass=true
    if [[ "$baseline" != "null" ]]; then
        local limit
        limit=$(( baseline * (100 + tolerance) / 100 ))
        if (( ms > limit )); then pass=false; fi
    fi
    if [[ $first -eq 0 ]]; then metrics_json+=","; fi
    first=0
    metrics_json+=$(printf '{"key":"%s","ms":%d,"baseline_ms":%s,"pass":%s}' \
        "$key" "$ms" "$baseline" "$pass")
    printf '  %-30s %8d ms  baseline=%s  pass=%s\n' "$key" "$ms" "$baseline" "$pass"
}

# --------------------------------------------------------------------------
# Workloads
# --------------------------------------------------------------------------
TOKEN="${MRP_BENCH_TOKEN:-}"
if [[ -z "$TOKEN" ]]; then
    echo "[bench] obtaining bearer token ..."
    TOKEN=$(curl -fsS -X POST "$API_URL/auth/login" \
        -H 'content-type: application/json' \
        -d "{\"username\":\"${MRP_ADMIN_USERNAME:-admin}\",\"password\":\"${MRP_ADMIN_PASSWORD:-ChangeMe!Now42}\"}" \
        | jq -r '.access_token')
fi
AUTH=( -H "authorization: Bearer $TOKEN" )

echo "[bench] measuring ..."

# Reads
measure_curl "catalog.items.list" \
    curl -fsS "$API_URL/items?size=500" "${AUTH[@]}"

# Reports
measure_curl "reports.inventory_turn" \
    curl -fsS -X POST "$API_URL/reports/inventory_turnover/run" \
        "${AUTH[@]}" -H 'content-type: application/json' -d '{"parameters":{}}'

measure_curl "reports.gmv.month.year" \
    curl -fsS -X POST "$API_URL/reports/gmv/run" \
        "${AUTH[@]}" -H 'content-type: application/json' \
        -d '{"parameters":{"bucket":"month","period_start":"2025-05-01T00:00:00Z","period_end":"2026-05-01T00:00:00Z"}}'

measure_curl "reports.return_rate" \
    curl -fsS -X POST "$API_URL/reports/return_rate/run" \
        "${AUTH[@]}" -H 'content-type: application/json' -d '{"parameters":{}}'

measure_curl "reports.sales_conv" \
    curl -fsS -X POST "$API_URL/reports/sales_conversion/run" \
        "${AUTH[@]}" -H 'content-type: application/json' -d '{"parameters":{}}'

# MRP run — relies on prior seed creating a benchmark plant with N demand rows.
PLANT_ID=$(psql "$DB_URL" -t -A -c \
    "SELECT id FROM plants WHERE code = '${TAG}_PLANT' LIMIT 1")
if [[ -n "$PLANT_ID" ]]; then
    case "$TIER" in
        smoke) MRP_KEY=mrp.run.1k ;;
        full)  MRP_KEY=mrp.run.50k ;;
    esac
    measure_curl "$MRP_KEY" \
        curl -fsS -X POST "$API_URL/mrp/runs" \
            "${AUTH[@]}" -H 'content-type: application/json' \
            -d "{\"plant_id\":$PLANT_ID,\"horizon_days\":60}"
fi

metrics_json+="]"

# --------------------------------------------------------------------------
# Report
# --------------------------------------------------------------------------
PASS=$(echo "$metrics_json" | jq 'all(.pass)')

cat > "$OUT_DIR/report.json" <<EOF
{
  "tier": "$TIER",
  "started_at": "$(date -u -d @$(($(date +%s) - SECONDS)) +%FT%TZ)",
  "finished_at": "$(date -u +%FT%TZ)",
  "metrics": $metrics_json,
  "pass": $PASS
}
EOF

{
    echo "# Benchmark report ($TIER, $STAMP)"
    echo
    echo "| Metric | Wall-clock (ms) | Baseline (ms) | Pass |"
    echo "|---|---:|---:|:---:|"
    echo "$metrics_json" | jq -r '.[] | "| \(.key) | \(.ms) | \(.baseline_ms) | \(.pass) |"'
} > "$OUT_DIR/report.md"

echo "[bench] result: $OUT_DIR/report.json (pass=$PASS)"
if [[ "$PASS" != "true" ]]; then
    exit 1
fi
