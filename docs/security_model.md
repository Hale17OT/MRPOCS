# Security model and trade-offs

This document supplements the README "Security invariants" section with
the rationale behind each Phase-12 fix.

## A. OpenAPI exposure control

* **Decision:** route-level guards rather than middleware, so the JSON
  document and the Swagger UI shell share an identical access check.
* **Trade-off:** in private mode the bundled Swagger UI static assets
  are not exposed. We ship a minimal HTML shell that points authorised
  operators at the `/openapi.json` endpoint. Eliminating the static
  asset surface is the simplest defence against unauthenticated spec
  enumeration.
* **Backwards compatibility:** `openapi::configure(cfg)` retains the
  public-mode behaviour so tests and downstream embedders are unaffected.
  Production uses `openapi::configure_with_visibility(cfg, false)` driven
  by `AppConfig::public_openapi`.

## B. Plant-scoped authorisation

* **Semantics:** the principal's effective scope is the **union** of
  `user_roles.plant_scope` per role row. A single unscoped grant
  promotes the principal to global. Empty scope (no role rows) denies
  every plant.
* **Enforcement layer:** service layer, before any state mutation.
  Repo-layer filters are added where list endpoints could leak rows
  (see `PlantScope::allow_list`).
* **Trade-off:** scope checks add one round-trip to the database per
  protected handler. Caching the scope on the `Principal` would speed
  this up but moves authorisation state outside the strict RBAC
  contract (and stales on role changes). We chose simplicity +
  correctness; the extra query is bounded by the connection pool and
  the user_roles index already covers `user_id`.

## C. Encryption at rest

* **Personnel PII:** sealed in `personnel_secrets`. The legacy
  `users.full_name` column is overwritten with the sentinel
  `[encrypted:personnel_secrets]` on every new write so no plaintext
  PII lives in `users` going forward. Email stays plaintext because it
  is also the login identifier and is referenced by the unique index.
* **Vendor confidential price:** sealed via envelope columns on
  `vendor_items` (separate from the costing-engine plaintext price).
* **Finance amounts:** inline tamper-evidence envelope columns on every
  amount-bearing row (`journal_voucher_lines`, `ap_invoices`,
  `ar_invoices`, `cost_rollups`, `variance_records`). Five `seal_*`
  columns are populated atomically with the plaintext on insert; a
  table-level CHECK forbids partial state. The plaintext NUMERIC
  columns stay because costing math needs them; the inline envelope
  makes any later tampering detectable. See
  `mrp_api::finance::verify_amount_seal` for the verification
  primitive auditors call, and `insert_sealed_voucher_line` for the
  canonical seal-then-insert writer used across all voucher posters.
* **Envelope:** AES-256-GCM seal/open through `mrp_crypto`. Every
  sealed row carries its own (`key_version`, `wrap_nonce`,
  `wrapped_dek`, `payload_nonce`, `ciphertext`) so KEK rotation is
  per-row, not per-table.
* **Trade-off:** the existing `users.encrypted_payload` +
  `users.encrypted_nonce` columns were structurally incomplete for the
  envelope scheme. Rather than break the existing schema, the new
  `personnel_secrets` table holds the full envelope; legacy columns
  remain in place but are no longer the primary store. Plaintext rows
  written by the API before Phase 12 stay readable; new rows enforce
  the sealed payload.

## D. AR automation parity

* **Trigger event:** production completion. The system does not model
  external sales orders, so the natural revenue event is the
  fulfilment of a production order to an internal customer
  (`INTERNAL/PROD/{order_id}`).
* **Voucher:** `Dr Accounts Receivable / Cr Sales Revenue` at standard
  cost. Material/labour/overhead variance posting continues unchanged.
* **Idempotency:** `(source_doc_type, source_doc_id) =
  ("ProductionCompletion", completion.id)` is unique. The partial
  unique index `ar_invoices_source_doc_unique` enforces the rule at
  the DB level; the application path skips early when a row already
  exists.
* **Trade-off:** in deployments where the company actually fulfils an
  external customer, the `customer_label` text field needs to be
  upgraded to a real `customers` foreign key. The change is scoped to
  the model; the AR posting path is event-driven and already
  reusable.

## E. Auto-cancel enforcement

* **Mechanism:** dual-path. The API container spawns an in-process
  `tokio` ticker (`crates/api/src/scheduler.rs`) that performs the
  sweep every `MRP_AUTO_CANCEL_INTERVAL_SECONDS` (default 300).
  Operators can still invoke `POST /system/orders/auto-cancel` for
  ad-hoc runs (different `actor_label`, same effect).
* **Audit:** scheduler runs carry
  `actor_label = "system.scheduler.auto_cancel"`; manual runs carry
  `actor_label = "system.auto_cancel"`. Both paths write the timeout
  and reason into `audit_log` and into the order row's
  `cancelled_at` / `cancel_reason` columns.
* **Disable:** set `MRP_AUTO_CANCEL_INTERVAL_SECONDS=0` (still allows
  the manual endpoint). The scheduler also skips itself in
  `mode == "tests"` so integration tests never race the ticker.
* **Trade-off:** an in-process scheduler couples maintenance to the
  API binary. Production scale-out would require leader election or
  externalising the sweep to a sidecar — neither is needed for the
  single-process deployment model this service targets.

## F. Audit completeness

* **Application path:** every mutating handler already calls
  `mrp_storage::repos::audit::record` with rich actor / before / after
  context. We keep this as the primary path because it carries
  full semantics.
* **DB backstop (universal):** an `AFTER INSERT/UPDATE/DELETE` trigger
  is applied to **every base table in the `public` schema** that has
  an `id` column. The list is derived from `information_schema` so
  future migrations inherit the trigger without manual maintenance.
  Excluded: `audit_log` (write-loop), `schema_version`, `seed_state`,
  and `__diesel_schema_migrations`.
* **Failure mode:** audit writes are best-effort (`fail-open`) for the
  business-event path because losing an audit row must not roll back
  the business event. Strict / fail-closed audit is available via
  `audit::record_strict` for paths whose audit obligation is
  regulatory (user provisioning, role grants).

## G. Reporting placeholders

* **Decision:** explicit contract narrowing (Option 2). The
  manufacturing schema lacks customer/order/return entities, so a
  silent empty CSV would imply real zero metrics.
* **Implementation:** `UNSUPPORTED_REPORT_CODES` filter returns
  `422 Unprocessable Entity` with a stable description naming the
  missing module. The `/reports` listing still exposes the row so
  dashboards do not break on the discovery call.
* **Trade-off:** future deployments that *do* have sales data can
  remove the entry from `UNSUPPORTED_REPORT_CODES` and add a real
  query branch without changing the public route surface.
