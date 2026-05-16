#!/usr/bin/env bash
# Container entrypoint. Dispatched by docker-compose for both `api` and
# `tests` services.
#
#   MRP_MODE=server  — wait for Postgres, run migrations, run seed, exec API.
#   MRP_MODE=tests   — wait for Postgres, run migrations, run seed, then
#                       execute every pre-built test binary in /opt/mrp/tests.
#
# Cold-environment ready: no host-side bootstrap is assumed; this script
# performs every prerequisite on first boot.

set -euo pipefail

log()  { printf '[entrypoint] %s\n' "$*" >&2; }
fail() { log "FATAL: $*"; exit 1; }

# Source the baked-in defaults so the container always has credentials,
# even when the host did not pass any. The Dockerfile copies
# `.env.example` to `/opt/mrp/.env` during the build (Aquila credential-
# handling rule). Anything already set in the process environment wins.
load_env_defaults() {
    local env_file="${MRP_ENV_FILE:-/opt/mrp/.env}"
    [[ -f "$env_file" ]] || return 0
    log "loading defaults from $env_file"
    # Read line by line; only export keys that are not already in the env.
    while IFS='=' read -r key value; do
        # Strip trailing CR (Windows line endings) and leading/trailing
        # whitespace defensively.
        key="${key%$'\r'}"
        value="${value%$'\r'}"
        key="${key#"${key%%[![:space:]]*}"}"; key="${key%"${key##*[![:space:]]}"}"
        case "$key" in
            ''|\#*) continue ;;
        esac
        # Strip optional surrounding quotes.
        value="${value%\"}"; value="${value#\"}"
        value="${value%\'}"; value="${value#\'}"
        if [[ -z "${!key+x}" ]]; then
            export "$key=$value"
        fi
    done < "$env_file"
}

load_env_defaults

: "${MRP_MODE:=server}"
: "${MRP_DATABASE_URL:=postgres://mrp:mrp@postgres:5432/mrp}"
: "${MRP_KEK_PATH:=/var/lib/mrp/kek.bin}"

# ---------- 1. Wait for Postgres ----------------------------------------------
wait_for_postgres() {
    local db_url="$1"
    local hostport host port

    hostport=$(printf '%s' "$db_url" \
        | sed -E 's|^[a-zA-Z]+://[^@]+@([^/]+).*$|\1|' \
        | tr -d '[:space:]')
    host=${hostport%%:*}
    port=${hostport##*:}
    [[ -n "$host" ]] || host="postgres"
    [[ "$port" =~ ^[0-9]+$ ]] || port=5432

    log "waiting for postgres at $host:$port ..."
    local attempt=0
    while (( attempt < 120 )); do
        if (echo > /dev/tcp/"$host"/"$port") >/dev/null 2>&1; then
            log "postgres reachable"
            return 0
        fi
        attempt=$((attempt + 1))
        sleep 1
    done
    fail "postgres did not become reachable within 120s"
}

# ---------- 2. Ensure KEK material --------------------------------------------
ensure_kek() {
    if [[ -f "$MRP_KEK_PATH" ]]; then
        return 0
    fi
    log "no KEK at $MRP_KEK_PATH; generating a 32-byte development key"
    log "WARNING: replace this with a secret-managed key before production use"
    mkdir -p "$(dirname "$MRP_KEK_PATH")"
    head -c 32 /dev/urandom > "$MRP_KEK_PATH"
    chmod 0600 "$MRP_KEK_PATH"
}

# ---------- 3. Run migrations -------------------------------------------------
run_migrations() {
    log "applying pending migrations"
    mrp-api --migrate-only
}

# ---------- 4. Run idempotent seed --------------------------------------------
run_seed() {
    log "running idempotent seed"
    mrp-api --seed-only
}

# ---------- 5. Dispatch -------------------------------------------------------
wait_for_postgres "$MRP_DATABASE_URL"
ensure_kek
run_migrations
run_seed

case "$MRP_MODE" in
    server)
        log "starting mrp-api server"
        exec mrp-api
        ;;
    tests)
        log "running test binaries"
        rc=0
        shopt -s nullglob
        for bin in /opt/mrp/tests/*; do
            [[ -x "$bin" ]] || continue
            log "==> $(basename "$bin")"
            if ! "$bin" --include-ignored --test-threads=1 "$@"; then
                rc=1
            fi
        done
        exit "$rc"
        ;;
    *)
        fail "unknown MRP_MODE: $MRP_MODE (expected 'server' or 'tests')"
        ;;
esac
