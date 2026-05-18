# Manufacturing Resource Planning & Operations Control System

**Project Type: backend**

A production-grade backend for mid-to-large discrete and process manufacturers
operating multiple facilities. Built as a single-process Actix-web service in
Rust against PostgreSQL via Diesel, packaged as a self-contained Docker image
with zero external network dependencies at runtime.

## Scope

The service covers the full operational backbone:

* **Identity & RBAC** — bcrypt(12) password hashing, JWT access (8 hour) +
  refresh (30 day) with single-use rotation and family revocation on reuse
  detection. Seven shipped roles with a permission grid; AES-256-GCM
  envelope encryption for sensitive columns.
* **Org master data** — plants (cap 50), warehouses (cap 20 per plant),
  bin locations, production lines (cap 100 per plant), work centers, shifts
  (cap 3 per day per work center), capacity calculation with `>90%`
  overallocation warning.
* **Item master, vendors, BOM, routing** — items with valuation method
  (FIFO/LIFO/WAVG/STD), lot sizing (FOQ/LFL/EOQ), ABC class, lot/serial
  flags. BOM lifecycle FSM `Draft → PendingApproval → Active → Obsolete`
  with GIST exclusion preventing overlapping `Active` versions and a
  15-level depth check at approval. Vendor CSV import with line-level
  error capture, capped at 5000 rows per batch.
* **Inventory & costing** — lot/serial/bin balances, immutable transaction
  ledger, FIFO/LIFO cost layers, weighted-average running cost, standard
  cost, ABC-driven cycle counting.
* **MRP engine** — synchronous, planner-triggered runs. Net requirements
  against on-hand + safety stock, BOM explosion to 15 levels, lot sizing,
  exception classification (`PastDue`, `OrderTooSoon`, `OrderTooLate`,
  `InsufficientLeadTime`, `BomMissing`, `RoutingMissing`,
  `SafetyStockBreach`). Planned orders remain `Planned` until explicit
  release.
* **Procurement** — purchase orders, partial receipts (drives inventory
  receive + cost layers), vendor invoices, three-way matching with
  per-vendor tolerance overrides yielding `Matched` /
  `MatchedWithinTolerance` / `Exception`.
* **Production & quality** — production order lifecycle `Planned →
  Released → InProgress → Completed`, material issue, completion (adds
  finished goods to inventory at standard cost). AQL inspections using
  ANSI Z1.4 single-sampling (general inspection levels I/II/III, AQLs
  0.65/1.0/2.5/4.0). NCR auto-generated when an item's rolling 30-day
  rejection rate exceeds 2% with `(plant, vendor, production_order)`
  context.
* **Finance** — baseline chart of accounts (only the accounts the posting
  engine references), balanced journal vouchers with `source_doc_type` +
  `source_doc_id` for full traceability, BOM/routing-driven cost rollup,
  variance recording per production order, AP/AR scaffolding.
* **Reporting & notifications** — configurable dataset registry with CSV
  export streaming. Default datasets: inventory turnover, near-expiry
  lots, MRP exception summary, vendor OTD, AQL pass rate, production
  variance summary, capacity utilization, **sales conversion**,
  **return rate**, and **gross merchandise value (GMV)**. In-app
  notification queue per user.
* **Sales source data (Phase 13)** — sales leads, sales orders + order
  lines, and returns/RMAs back the three commerce reports. All amounts
  are USD; rows carry `plant_id` so plant-scoped principals only see
  their own facilities.
* **System parameters & audit** — typed system-wide parameters
  (integer/decimal/string/boolean/json) seeded with the defaults the
  engine references (auto-cancel timeout, NCR threshold, cycle-count
  intervals, etc.). Immutable `audit_log` table with BRIN-indexed
  timestamps.

## Prerequisites

* Docker Engine 24+ with the `docker compose` plugin

That is the complete list. No Rust toolchain, no `psql`, no Diesel CLI, no
`make` is required on the host. Everything builds and runs inside containers.

## Run the service

```sh
docker-compose up
```

The legacy `docker-compose` (hyphenated) binary and the newer plugin form
both work — pick whichever Docker exposes on the host:

```sh
docker compose up
```

Either invocation pulls the Postgres image on first run, compiles the
Rust workspace, applies migrations, runs the idempotent bootstrap seed,
and starts the API on `http://localhost:3000`. Subsequent runs reuse the
image and the named `mrp_pgdata` volume; data persists across
`docker-compose down` (omit `-v` to keep it).

Everything — Postgres, Rust toolchain, Diesel migrations, the API
binary, and the test runner — lives inside containers. **No local
runtime dependencies are installed** on the host beyond Docker itself.

Key endpoints once `/readyz` reports ready:

| Path             | Purpose                                                       |
|------------------|---------------------------------------------------------------|
| `/healthz`       | Liveness probe (no downstream dependencies).                  |
| `/readyz`        | Readiness probe; pings Postgres and returns the schema version. |
| `/metrics`       | Prometheus text exposition.                                   |
| `/openapi.json`  | Live OpenAPI 3.1 document generated from the running binary.  |
| `/swagger-ui/`   | Interactive Swagger UI rendering the live spec.               |

### API schema enrichment

The OpenAPI document at `/openapi.json` is generated from utoipa
annotations on every handler. The schema is enriched globally — not
just per-handler — so the Swagger UI shows complete request/response
contracts for every one of the 116 declared endpoints:

* **Universal error envelope**: every secured operation lists the
  canonical `401 unauthorized`, `403 forbidden`, and `500 internal`
  responses with the `ProblemDetails` schema, injected by the
  `ResponseEnrichmentAddon` modifier (`crates/api/src/openapi.rs`).
* **Bearer scheme**: a single `bearer` security scheme is registered;
  Swagger UI's *Authorize* button accepts the JWT from
  `POST /auth/login` and reuses it across every secured operation.
* **Component coverage**: every request/response struct (auth, users,
  org, catalog, inventory, mrp, procurement, production, quality,
  finance, reporting, sales, system params, bulk envelopes, problem
  details) is registered under `components.schemas` so the UI renders
  fully-typed bodies and the spec is round-trip-safe for code
  generators.
* **Tagged operations**: every endpoint is grouped under one of the 15
  documented tags (`system`, `auth`, `users`, `org`, `items`,
  `inventory`, `mrp`, `procurement`, `production`, `quality`,
  `finance`, `reporting`, `notifications`, `sales`, `system-params`).
* **Convention banner**: the `info.description` field embeds the
  project-wide conventions (auth, error shape, pagination, bulk
  semantics, plant scope) so consumers do not have to leave the UI to
  understand the cross-cutting rules.

## Verification

Run these checks in order against `http://localhost:3000` after
`docker-compose up` reports the API is listening. Each check is a
curl/Postman-ready request with the expected status code and the
distinguishing field(s) you should see in the response.

### 1. Liveness — `GET /healthz`

```sh
curl -i http://localhost:3000/healthz
```

* **Expected status**: `200 OK`
* **Expected body**: `{"status":"ok"}`

### 2. Readiness — `GET /readyz`

```sh
curl -i http://localhost:3000/readyz
```

* **Expected status**: `200 OK` once migrations and seed are done
  (`503 Service Unavailable` until then).
* **Expected body**: JSON object with `"ready": true`, `"database": "ok"`
  and `"schema_version"` set to the current migration description.

### 3. OpenAPI spec discovery — `GET /openapi.json`

```sh
curl -i http://localhost:3000/openapi.json
```

* **Expected status**: `200 OK` in `public_openapi` mode (default in
  `docker-compose.yml`); `401 Unauthorized` when running with
  `MRP_PUBLIC_OPENAPI=false` and no bearer token.
* **Expected body**: a JSON document whose `paths` map includes
  `"/healthz"`, `"/auth/login"`, and the rest of the 116 declared routes.

### 4. Authenticate — `POST /auth/login`

```sh
curl -i -X POST http://localhost:3000/auth/login \
  -H 'Content-Type: application/json' \
  -d '{"username":"admin","password":"ChangeMe!Now42"}'
```

* **Expected status**: `200 OK`.
* **Expected body**: `{"access_token":"…","refresh_token":"…","expires_in":…}`.
  Copy the `access_token` value — every subsequent verification step
  uses it as a bearer token.

A wrong password returns `401 Unauthorized` with
`"code": "invalid_credentials"`.

### 5. Self-introspection — `GET /users/me`

```sh
curl -i http://localhost:3000/users/me \
  -H "Authorization: Bearer $TOKEN"
```

* **Expected status**: `200 OK`.
* **Expected body**: a `UserView` with `"username": "admin"` and a
  non-empty `"permissions"` array (the SystemAdmin grid).

### 6. Read a domain resource — `GET /reports`

```sh
curl -i http://localhost:3000/reports \
  -H "Authorization: Bearer $TOKEN"
```

* **Expected status**: `200 OK`.
* **Expected body**: a JSON array that includes the codes
  `inventory_turnover`, `sales_conversion`, `return_rate`, `gmv`, etc.

### 7. Write a domain resource — `POST /plants`

```sh
curl -i -X POST http://localhost:3000/plants \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"code":"PLANT01","name":"Demo Plant","timezone":"America/Chicago"}'
```

* **Expected status**: `201 Created`.
* **Expected body**: a `PlantView` whose `id` is non-zero.

Omitting the bearer token returns `401 Unauthorized`; logging in as a
non-privileged user returns `403 Forbidden` with `"code": "forbidden"`.

If every step above behaves as listed, the deployment is healthy and the
authentication / RBAC pipeline is wired correctly.

## Demo credentials

All credentials listed here work **out of the box** — they are the
exact values shipped in `.env.example`, which the Dockerfile copies to
`/opt/mrp/.env` inside the runtime image. A cold `docker-compose up`
produces a container whose seeded admin matches the table below
without any host-side setup.

### Seeded account

| Field        | Value                       | Source key in `.env.example` |
|--------------|-----------------------------|------------------------------|
| Username     | `admin`                     | `MRP_ADMIN_USERNAME`         |
| Email        | `admin@mrp.local`           | derived as `{username}@mrp.local` by `seed.rs` |
| Password     | `ChangeMe!Now42`            | `MRP_ADMIN_PASSWORD`         |
| Role         | `SystemAdmin`               | (assigned by seed)           |
| API URL      | `http://localhost:3000`     | `MRP_API_PORT` = `3000`      |

This is the only durable account created on first boot. All other
roles are provisioned by the admin via `POST /users` followed by
`POST /users/{id}/roles` — see "Provisioning role-specific demo users"
below.

To rotate any credential before the first boot, edit `.env.example` (or
copy it to a host-level `.env` and edit there); both the container's
in-image `/opt/mrp/.env` and the compose-level `env_file:` reference
pick up the new values.

### Role map (complete) — every role pre-provisioned at startup

**Every shipped role gets a dedicated account seeded on first boot** so
the role matrix is exercisable without any extra provisioning step. The
table is exhaustive; every code accepted by `POST /users/{id}/roles`
appears here, alongside its seeded demo account.

All non-admin demo accounts share the same password
(`MRP_DEMO_PASSWORD`, default `Demo!Password123`) and their usernames
can be overridden via the `MRP_DEMO_*_USERNAME` keys in `.env.example`.
The seed is idempotent, so re-running `docker-compose up` against an
existing volume leaves the accounts intact.

| Role code             | Display name           | Seeded username           | Seeded password   | Headline permissions                                                                                       |
|-----------------------|------------------------|---------------------------|-------------------|-------------------------------------------------------------------------------------------------------------|
| `SystemAdmin`         | System Administrator   | `admin`                   | `ChangeMe!Now42`  | Full grid (every permission from every other role) + `users:*`, `audit:read`, `system:configure`.           |
| `PlantManager`        | Plant Manager          | `plant_manager`           | `Demo!Password123`| `org:*`, plant-scoped reads everywhere, production write/release/approve, reporting read/execute.           |
| `ProductionPlanner`   | Production Planner     | `production_planner`      | `Demo!Password123`| `items:write`, `bom:*`, `routing:write`, `mrp:*`, production write/release, reporting read/execute.        |
| `ProcurementOfficer`  | Procurement Officer    | `procurement_officer`     | `Demo!Password123`| `vendors:*`, `procurement:*` (write/approve/post/delete), reporting read/execute.                            |
| `InventoryController` | Inventory Controller   | `inventory_controller`    | `Demo!Password123`| `inventory:*` (write/approve/post/delete), cycle-count workflow, reporting read/execute.                    |
| `QualityInspector`    | Quality Inspector      | `quality_inspector`       | `Demo!Password123`| `quality:*` (write/approve/post/delete), inventory write (for hold/release), reporting read/execute.        |
| `FinanceAnalyst`      | Finance Analyst        | `finance_analyst`         | `Demo!Password123`| `finance:*` (write/post/approve/delete), reporting read/execute.                                            |

Every seeded account uses the email pattern `{username}@mrp.local` (e.g.
`finance_analyst@mrp.local`). The full per-permission grid is
enumerated in `crates/auth/src/permissions.rs` and asserted by
`crates/auth/src/permissions.rs::tests::*`.

#### Quick sanity check per role

```sh
curl -fsS -X POST http://localhost:3000/auth/login \
  -H 'Content-Type: application/json' \
  -d '{"username":"plant_manager","password":"Demo!Password123"}' | jq .
```

Repeat for any of the six demo usernames (or `admin` with its admin
password) — `200 OK` with an `access_token` confirms the role is wired
in and ready to use.

#### Adding extra users beyond the seeded set

`POST /users` + `POST /users/{id}/roles` is still the public path for
provisioning further accounts. Example for an additional Plant Manager
named `pm.demo`:

```sh
# 1. Create the user (admin token from the verification section).
curl -i -X POST http://localhost:3000/users \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{
    "username":"pm.demo",
    "email":"pm.demo@example.local",
    "password":"Demo!Password123",
    "full_name":"Plant Manager Demo",
    "roles":[]
  }'
# → 201 Created with the new user id in `id`.

# 2. Grant the role. plant_scope: null = global, integer = scope to plant id.
curl -i -X POST http://localhost:3000/users/<id>/roles \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"role":"PlantManager","plant_scope":null}'
```

Rotate or delete every demo account before exposing the deployment
beyond local development.

## Run the tests

```sh
./run_tests.sh
```

The script builds the same image used by the API, starts a sibling Postgres
container, runs the full workspace test suite (unit + integration) inside the
`tests` compose service, and tears the stack down. The script's exit code is
the test-suite exit code.

Useful flags:

* `./run_tests.sh --filter <pattern>` — forward a filter to `cargo test`
  inside the container; only tests whose name contains `<pattern>` run.
* `./run_tests.sh --clean` — additionally remove the named volumes
  (`mrp_pgdata`, `mrp_kek`) on exit.

`run_tests.sh` is cold-environment ready in the same way `docker compose up`
is: a freshly cloned repo on a host that has only Docker installed runs the
suite without any other setup step.

## Environment variables

Every variable is optional. The defaults live in **`.env.example`** at
the repo root — that file is the single source of truth.
`docker-compose.yml` deliberately contains **no inline credential
defaults** (Aquila credential-handling rule); both the Postgres and API
services pull their values from `.env.example` via the `env_file:`
directive. The Dockerfile additionally copies `.env.example` to
`/opt/mrp/.env` inside the runtime image, and `entrypoint.sh` sources
that file before launching the API, so the container always boots with
safe defaults even when the host supplies nothing.

| Variable                              | Default (from `.env.example`)                              | Purpose                                                              |
|---------------------------------------|------------------------------------------------------------|----------------------------------------------------------------------|
| `MRP_API_PORT`                        | `3000`                                                     | Host port the API container exposes. Fixed to `3000`.                |
| `MRP_BIND`                            | `0.0.0.0:3000`                                             | In-container bind address. Fixed to port `3000`.                     |
| `POSTGRES_USER` / `MRP_DB_USER`       | `mrp`                                                      | Postgres role used by the API.                                       |
| `POSTGRES_PASSWORD` / `MRP_DB_PASSWORD` | `mrp`                                                    | Postgres password.                                                   |
| `POSTGRES_DB` / `MRP_DB_NAME`         | `mrp`                                                      | Postgres database name.                                              |
| `MRP_DATABASE_URL`                    | `postgres://mrp:mrp@postgres:5432/mrp`                     | Full DSN built from the values above.                                |
| `MRP_POOL_MAX_SIZE`                   | `16`                                                       | Connection-pool ceiling.                                             |
| `MRP_LOG_LEVEL`                       | `info`                                                     | `tracing` EnvFilter expression.                                      |
| `MRP_JWT_SECRET`                      | `change-me-please-this-is-not-a-production-secret`         | HMAC secret for JWT signing. **Replace** in production.              |
| `MRP_ADMIN_USERNAME`                  | `admin`                                                    | Initial SystemAdmin username inserted on first seed.                 |
| `MRP_ADMIN_PASSWORD`                  | `ChangeMe!Now42`                                           | Initial SystemAdmin password. Rotate after first login.              |
| `MRP_PUBLIC_OPENAPI`                  | `true` (dev), recommended `false` (prod)                   | Whether the OpenAPI document is anonymously readable.                |
| `MRP_AUTO_CANCEL_INTERVAL_SECONDS`    | `300`                                                      | In-process auto-cancel sweep cadence. `0` disables the scheduler.    |
| `MRP_KEK_PATH`                        | `/var/lib/mrp/kek.bin`                                     | File holding the AES-256 KEK.                                        |

### Credential handling

* **No defaults in `docker-compose.yml`.** Every value comes from
  `.env.example` through `env_file:`.
* **Image bakes safe defaults.** `Dockerfile` runs
  `COPY .env.example /opt/mrp/.env`, so the container has a usable
  `.env` regardless of what the host provides.
* **Entrypoint sources `.env`.** `entrypoint.sh` reads
  `/opt/mrp/.env` and exports any key that is not already set, so every
  `MRP_*` knob is in the process environment before the binary starts.
* **To override** a value, copy `.env.example` to `.env` on the host
  and edit the entry — Docker Compose's automatic `.env` loader picks
  it up and overrides the corresponding key for both services.

Per-tenant operational tuning lives in the `system_parameters` table and is
managed via `GET/PUT /system-params`. Notable shipped parameters:

* `order.auto_cancel_timeout_minutes` (default 30)
* `quality.ncr.rejection_threshold_pct` (default 2)
* `capacity.overallocation_threshold_pct` (default 90)
* `inventory.cycle_count.cap_a_days` / `cap_b_days` / `cap_c_days`
  (defaults 30 / 90 / 365)

## Key-encryption key (KEK)

Sensitive columns are encrypted at rest with AES-256-GCM using per-record
data-encryption keys wrapped by a master KEK loaded from
`MRP_KEK_PATH` (default `/var/lib/mrp/kek.bin`, mounted from the named
`mrp_kek` volume).

If the file is absent on first boot, the entrypoint generates a fresh 32-byte
random key and logs a warning. **For production**, mount your real key into
the container before first boot. Rotate by writing a new key with the next
`key_version` and re-encrypting affected rows; the application reads the
`key_version` column on every decrypt so old rows continue to work during the
rotation window.

## Auditing & compliance

* Every state-changing endpoint accepts a bearer token; the access-token
  claim set includes role codes and `permission` strings so RBAC decisions
  can be made without an extra database hit.
* The `audit_log` table records every state transition with actor, request
  ID, IP address (when available), and a JSON diff of before/after data.
  The table is append-only — even SystemAdmin does not hold `audit:write`
  in the shipped permission grid.
* GL journal vouchers carry `source_doc_type` + `source_doc_id` on every
  line, so any voucher line resolves back to its originating business
  document.
* Refresh tokens are stored hashed (SHA-256 base64-url-no-pad) and rotate
  on every `/auth/refresh`. Reuse of a revoked refresh token revokes the
  whole token family.

## Security invariants

This service ships four security invariants that the test suite asserts
against. Together they bound the trust surface end-to-end.

### 1. Route authentication

`/openapi.json` and `/swagger-ui/*` honour `MRP_PUBLIC_OPENAPI`:

| Mode    | `MRP_PUBLIC_OPENAPI` | Anonymous access | Required permission       |
|---------|----------------------|------------------|---------------------------|
| public  | `true`               | yes              | n/a                       |
| private | `false`              | no               | `system:read` via bearer  |

Private mode returns `401 unauthorized` for missing/invalid tokens and
`403 forbidden` for tokens lacking `system:read`. There is no anonymous
SwaggerUi static-asset route in private mode.

### 2. Object-level (plant-scoped) authorisation

`user_roles.plant_scope` is enforced at the service layer for every
plant-bound mutation: plants, warehouses, bin locations, production
lines, work centers, shifts, production orders, and purchase orders.

* `plant_scope = NULL` — global. Every plant in scope.
* `plant_scope = X`    — scoped. Only plant `X` in scope.
* Effective scope = **union** of the principal's role-row scopes.

Cross-plant access by a scoped principal returns
`403 forbidden { code: "forbidden" }` with an explanatory `detail`.

### 3. Data at rest

| Field class                                          | Storage                                                              |
|------------------------------------------------------|----------------------------------------------------------------------|
| Personnel PII                                        | sealed JSON in `personnel_secrets` table; `users.full_name` redacted |
| Negotiated vendor unit price                         | sealed envelope on `vendor_items` columns                            |
| Finance amounts (voucher lines, AP, AR, variance, rollup) | **inline** `seal_*` envelope columns on each finance row        |
| Cost-calculation `unit_price` / `standard_cost`      | plaintext (required for SQL aggregates)                              |

`users.full_name` is overwritten with the sentinel
`[encrypted:personnel_secrets]` after a sealed row is written, so the
legacy plaintext column never contains real PII. Email stays plaintext
because it is also the login identifier.

Envelope: AES-256-GCM payload sealed under a per-record DEK; the DEK is
wrapped under the master KEK. Every row carries its own
`(key_version, wrap_nonce, wrapped_dek, payload_nonce, ciphertext)`
quintuple, so KEK rotation is incremental. DB rows never contain
plaintext PII; only authorised handlers go through `mrp_crypto::open`.

Finance amounts that participate in SQL aggregation cannot themselves
be encrypted without breaking costing math. Each financial row therefore
**carries its own envelope inline**: five `seal_*` columns hold the
AES-256-GCM ciphertext of the JSON-encoded amount payload, populated
atomically in the same INSERT as the plaintext NUMERIC column. A
table-level CHECK constraint forbids partial state (all five envelope
columns are either NULL together or populated together). The covered
tables are `journal_voucher_lines`, `ap_invoices`, `ar_invoices`,
`cost_rollups`, and `variance_records`. Auditors call
`mrp_api::finance::verify_amount_seal` to re-seal the plaintext and
compare against the inline envelope; any mismatch is treated as
tampering and the read is refused.

### 4. Audit completeness

Application-layer: every mutating handler calls
`mrp_storage::repos::audit::record`. Defense-in-depth: the
`audit_log_backstop()` trigger is applied to **every base table in the
`public` schema** that exposes an `id` column. The list is
information-schema-driven so new tables in future migrations inherit
the backstop automatically — no per-table maintenance.

Excluded tables (would create a write loop or carry no state):
`audit_log`, `schema_version`, `seed_state`, and the diesel migration
metadata table.

The trigger never blocks a business mutation — it logs to NOTICE when
the audit insert itself fails. Application-supplied actor/before/after
context still wins; the trigger only fires when no application row
exists.

## Reporting — commerce datasets

The `sales_conversion`, `return_rate`, and `gmv` reports are first-class
datasets backed by the phase-13 sales/returns schema. They share a
parameter contract:

| Parameter      | Type             | Default                 | Notes                                       |
|----------------|------------------|-------------------------|---------------------------------------------|
| `period_start` | ISO-8601 string  | `now() - 90 days`       | Inclusive lower bound.                      |
| `period_end`   | ISO-8601 string  | `now()`                 | Exclusive upper bound; must be `> start`.   |
| `bucket`       | `day|week|month` | `month`                 | Postgres `date_trunc` argument.             |
| `plant_id`     | optional int     | none (all plants)       | Honours plant-scoped principals.            |

Formulas:

* `sales_conversion`: per bucket, `conversion_pct = round(converted_orders * 100 / leads, 4)`.
* `return_rate`: per bucket, `return_rate_pct = round(returns * 100 / shipments, 4)` where
  shipments = sales orders whose status is not `Cancelled`.
* `gmv`: per bucket, `gmv_usd = round(sum(sales_orders.total_amount) - sum(sales_returns.refund_amount), 4)`,
  floored at zero. Cancelled orders are excluded.

CSV columns match the dataset definition in `/reports`. Empty buckets are
omitted; missing data therefore appears as a shorter result set rather
than a row of placeholder zeros.

## AR automation

AR invoice generation mirrors AP automation:

| Event                | Trigger                          | Voucher (debit / credit)                         | AR row?                |
|----------------------|----------------------------------|--------------------------------------------------|------------------------|
| Goods receipt        | `POST /purchase-orders/{id}/receipts` | 1100 Inventory / 1200 GR-IR Clearing            | —                      |
| Three-way match OK   | `POST /purchase-orders/{id}/match`    | 1200 GR-IR Clearing / 2100 Accounts Payable     | yes (AP, vendor)       |
| Production completion| `POST /production-orders/{id}/complete` | 1100 Inventory / 1110 WIP, then 1300 AR / 4100 Sales Revenue | yes (AR, internal cust.) |

Each AR row carries `source_doc_type = "ProductionCompletion"` and
`source_doc_id = completion.id`; a partial unique index makes the
trigger idempotent for repeated completion events.

## Order auto-cancel sweep

`order.auto_cancel_timeout_minutes` (system parameter; default 30) is
honoured by two complementary mechanisms:

1. **In-process scheduler.** The API container spawns a tokio task that
   sweeps every `MRP_AUTO_CANCEL_INTERVAL_SECONDS` (default 300) and
   cancels stale orders. Audit rows carry
   `actor_label = "system.scheduler.auto_cancel"`. Disable by setting
   the env var to `0`.
2. **Manual endpoint.** Operators (and external schedulers) can trigger
   the same logic on demand:
   ```
   POST /system/orders/auto-cancel
   { "timeout_minutes_override": null, "dry_run": false }
   ```
   Requires `system:configure`; audit rows carry
   `actor_label = "system.auto_cancel"`.

Production orders still in `Planned` or `PendingApproval` whose
`created_at` is older than the configured timeout transition to
`Cancelled` with a populated `cancel_reason` and `cancelled_at`. Both
mechanisms write to the same audit trail.

## Project layout

```
.
├── Cargo.toml              Rust workspace manifest
├── Dockerfile              Single multi-stage image (api + test binaries)
├── docker-compose.yml      The only compose file (postgres, api, tests)
├── entrypoint.sh           Container boot: wait → migrate → seed → dispatch
├── run_tests.sh            Cold-environment test runner
├── .env.example            Documented env-var defaults
├── diesel.toml             Diesel CLI configuration
├── migrations/             Embedded migrations, applied at boot
├── db/init/                One-shot Postgres extension setup
└── crates/                 Workspace crates: api, common, auth, crypto,
                            storage, domain, mrp (engine), costing,
                            reporting, notifications.
```

## Documentation index

Companion documents live under [`docs/`](docs/) and complement this
README:

| Path                                                   | Purpose                                                                                                                |
|--------------------------------------------------------|------------------------------------------------------------------------------------------------------------------------|
| [`docs/security_model.md`](docs/security_model.md)     | Detailed authentication/authorisation model: token lifecycle, plant-scope rules, envelope encryption, audit invariants.|
| [`docs/requirement_test_mapping.md`](docs/requirement_test_mapping.md) | Traceability matrix mapping every formal requirement to the test(s) that prove it.                                       |
| [`docs/bulk_endpoints.md`](docs/bulk_endpoints.md)     | Bulk-write contract: request shape, 1,000-record cap, partial-success semantics, audit behaviour.                       |
| [`docs/reporting_commerce.md`](docs/reporting_commerce.md) | Commerce reports (sales conversion, return rate, GMV): schema, parameters, formulas, CSV layout.                        |
| [`benchmarks/README.md`](benchmarks/README.md)         | Reproducible scale/SLA benchmarks: seed generators, runner commands, baseline thresholds.                              |

## Benchmarks

Reproducible benchmark scripts and baselines live under
[`benchmarks/`](benchmarks/). Two tiers are provided:

* **Smoke** — a few seconds; intended for CI and local regression
  checks. Generates ~1,000 SKUs and ~5 plants and asserts the per-query
  baselines listed in `benchmarks/baselines.json`.
* **Full**  — minutes; loads 50,000 SKUs and the documented operational
  cardinality (50 plants × 20 warehouses × 100 production lines) and
  runs the MRP and reporting workloads end-to-end.

Run with:

```sh
./benchmarks/run.sh smoke   # quick regression
./benchmarks/run.sh full    # full SLA verification
```

Results are written to `benchmarks/results/<timestamp>/report.json`
alongside a human-readable Markdown summary. Baselines live in
`benchmarks/baselines.json`; the runner exits non-zero if any measured
metric is more than 25 % slower than its baseline.
