# Bulk-write endpoints

The service exposes bulk-write endpoints across two resource domains
(item catalogue and org master data), covering both **create** (POST)
and **update** (PATCH) operations. They share a single contract — body
shape, size cap, partial-success semantics, audit behaviour — so callers
can implement one client integration and reuse it everywhere.

## Endpoints

### Catalog domain

| Method | Path                            | Authz                                                           | Operation          |
|--------|---------------------------------|-----------------------------------------------------------------|--------------------|
| POST   | `/items/bulk`                   | `items:write`                                                   | Bulk create items. |
| PATCH  | `/items/bulk`                   | `items:write`                                                   | Bulk update items. |
| POST   | `/vendor-items/bulk`            | `vendors:write` + referenced vendor must exist                  | Bulk create vendor-item rows. |
| PATCH  | `/vendor-items/bulk`            | `vendors:write`                                                 | Bulk update vendor-item rows. |
| POST   | `/bom/{id}/components/bulk`     | `bom:write` + BOM must be `Draft` or `PendingApproval`          | Bulk append BOM components. |

### Org domain

| Method | Path                              | Authz                                                          | Operation          |
|--------|-----------------------------------|----------------------------------------------------------------|--------------------|
| POST   | `/warehouses/bulk`                | `org:write` + per-row plant-scope + 20-per-plant cap            | Bulk create warehouses. |
| POST   | `/production-lines/bulk`          | `org:write` + per-row plant-scope + 100-per-plant cap           | Bulk create production lines. |

All three endpoints honour the same JWT-bearer authentication used by
the rest of the service, and rows whose payload includes a `plant_id`
field are subject to the existing plant-scope rules.

## Request shape

Each request body wraps a typed array under a single key:

```json
POST /items/bulk
{ "items": [ { "sku": "A-1", ... }, { "sku": "A-2", ... } ] }
```

```json
PATCH /items/bulk
{ "items": [ { "id": 101, "is_active": false }, { "id": 102, "lead_time_days": 14, "abc_class": "A" } ] }
```

```json
POST /vendor-items/bulk
{ "vendor_id": 42, "items": [ { "item_id": 1, "vendor_sku": "...", ... } ] }
```

```json
PATCH /vendor-items/bulk
{ "items": [ { "id": 88, "unit_price": "12.5000", "is_preferred": true } ] }
```

```json
POST /bom/123/components/bulk
{ "bom_id": 123, "components": [ { "child_item_id": 1, ... } ] }
```

```json
POST /warehouses/bulk
{ "warehouses": [ { "plant_id": 5, "code": "WH01", "name": "Main" } ] }
```

```json
POST /production-lines/bulk
{ "production_lines": [ { "plant_id": 5, "code": "LINE_A", "name": "Line A" } ] }
```

The element schemas are identical to their non-bulk counterparts; see
the OpenAPI document for the field-level contract. PATCH bodies use
optional fields with **omit-to-leave-unchanged** semantics; pass an
explicit empty string to `abc_class` to clear it.

## Size cap

The maximum number of rows per request is **1,000**, enforced centrally
via `mrp_common::pagination::validate_bulk_size`. Requests exceeding the
cap are rejected with HTTP `413 payload_too_large` before any row is
processed; empty bulk requests are rejected with `400 validation` for
the same reason.

```text
413 payload_too_large
{
  "code": "payload_too_large",
  "detail": "bulk items request exceeds the 1000-record cap (received 1001)"
}
```

## Transactional semantics — partial success

Each row is validated and persisted **individually**. Bulk handlers do
not run the request inside one outer transaction. The response body
records the outcome of every row, and the HTTP status reflects the
aggregate:

| Outcome                                    | HTTP status         |
|--------------------------------------------|---------------------|
| Every row succeeded                         | `201 Created`       |
| Some rows succeeded, some failed            | `207 Multi-Status`  |
| Every row failed (no rows persisted)        | `400 Bad Request`   |
| Request payload exceeded the size cap       | `413 Payload Too Large` |

Why partial success: bulk catalog ingest is driven by external systems
(ERP exports, vendor CSV handoffs). An all-or-nothing contract would
force callers to find a single bad row in 1,000 and retry the entire
batch. Per-row reporting keeps every good record without losing fault
visibility.

## Response body

```json
{
  "requested": 1000,
  "succeeded": 998,
  "failed": 2,
  "created_ids": [101, 102, ...],
  "errors": [
    { "index": 5, "code": "unique_violation", "message": "duplicate key value violates unique constraint \"items_sku_unique\"" },
    { "index": 612, "code": "validation", "message": "sku must match ^[A-Z0-9][A-Z0-9._-]{1,63}$" }
  ]
}
```

`index` is the zero-based position in the request array. `code` matches
the stable `ApiError` codes documented under `mrp_common::error`.

## Auditing

Every successfully inserted **or updated** row writes an `audit_log`
entry. The application-supplied `actor_label` is `"api.bulk"` so audit
consumers can separate bulk-driven changes from interactive ones; the
trigger backstop still fires identically.

For PATCH endpoints the audit row's `action` is `"update"` and its
`after_data` summary includes the columns that were actually changed.

## Plant-scope on org bulk

The two org bulk endpoints (`/warehouses/bulk`, `/production-lines/bulk`)
honour `user_roles.plant_scope` **per row**. A request that mixes
in-scope and out-of-scope `plant_id` values returns a `207 Multi-Status`
in which the out-of-scope rows appear in `errors[]` with
`code = "forbidden"`. This intentionally avoids rejecting the whole
batch when a single foreign-plant row sneaks in.
