#!/usr/bin/env sh
# Run the full workspace test suite inside Docker against the same Postgres
# service used by the production-style boot. Cold-environment ready: assumes
# only Docker + the `docker compose` plugin on the host.
#
#   ./run_tests.sh                  # full run
#   ./run_tests.sh --filter <pat>   # forward pattern to cargo test inside the
#                                   # container (matches the `cargo test`
#                                   # filter syntax)
#   ./run_tests.sh --clean          # also remove the named volumes on exit
#
# Exit code is the test-suite exit code.

set -eu

COMPOSE_FILE="docker-compose.yml"
FILTER=""
CLEAN=0

usage() {
    cat <<'EOF'
Usage: ./run_tests.sh [--filter <pattern>] [--clean]

  --filter <pattern>   Forward a filter pattern to cargo test inside the
                       container. Only tests whose name contains <pattern>
                       are executed.
  --clean              Remove the postgres and KEK volumes when finished.
                       Useful when you want a guaranteed-fresh database on
                       the next run; pay the migration cost again.
  -h, --help           Show this message.
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --filter)
            shift
            [ "$#" -gt 0 ] || { echo "--filter requires an argument" >&2; exit 2; }
            FILTER="$1"
            ;;
        --clean)
            CLEAN=1
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
    shift
done

cd "$(dirname "$0")"

if ! command -v docker >/dev/null 2>&1; then
    echo "docker is required but was not found on PATH" >&2
    exit 127
fi
if ! docker compose version >/dev/null 2>&1; then
    echo "the 'docker compose' plugin is required" >&2
    exit 127
fi

cleanup() {
    rc=$?
    echo "[run_tests] tearing down compose stack (exit=$rc)"
    if [ "$CLEAN" -eq 1 ]; then
        docker compose -f "$COMPOSE_FILE" down --volumes --remove-orphans >/dev/null 2>&1 || true
    else
        docker compose -f "$COMPOSE_FILE" down --remove-orphans >/dev/null 2>&1 || true
    fi
    exit "$rc"
}
trap cleanup EXIT INT TERM

echo "[run_tests] building image"
docker compose -f "$COMPOSE_FILE" build api

echo "[run_tests] starting postgres"
docker compose -f "$COMPOSE_FILE" up -d --wait postgres

echo "[run_tests] executing test suite"
if [ -n "$FILTER" ]; then
    docker compose -f "$COMPOSE_FILE" --profile tests run --rm tests "$FILTER"
else
    docker compose -f "$COMPOSE_FILE" --profile tests run --rm tests
fi
