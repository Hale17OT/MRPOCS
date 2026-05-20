# Commerce reports — sales conversion, return rate, GMV

The reporting registry ships three first-class commerce datasets backed
by the phase-13 sales/returns schema. They live in the same dataset
registry as the manufacturing reports and respect the same CSV streaming
contract.

## Source tables

| Table              | Columns of interest                                                |
|--------------------|--------------------------------------------------------------------|
| `sales_leads`      | `plant_id`, `captured_at`, `source`, `converted_order_id`.         |
| `sales_orders`     | `plant_id`, `ordered_at`, `total_amount`, `status`.                |
| `sales_order_lines`| `sales_order_id`, `item_id`, `quantity`, `unit_price`, `line_total`.|
| `sales_returns`    | `plant_id`, `returned_at`, `refund_amount`, `reason_code`, `status`.|

Every monetary column is `NUMERIC(18,4)` and constrained to USD by the
`sales_orders.currency = 'USD'` table CHECK.

## Parameters

All three reports accept the same parameter envelope:

| Parameter      | Type             | Default              | Notes                                          |
|----------------|------------------|----------------------|------------------------------------------------|
| `period_start` | ISO-8601 string  | `now() - 90 days`    | Inclusive lower bound.                         |
| `period_end`   | ISO-8601 string  | `now()`              | Exclusive upper bound; must be `> start`.      |
| `bucket`       | `day|week|month` | `month`              | Passed to Postgres `date_trunc`.               |
| `plant_id`     | optional int     | none (all plants)    | Plant-scoped principals still see only their facilities downstream. |

Validation errors return HTTP `400` with stable `validation` /
`invalid_enum` codes.

## Formulas

### `sales_conversion`

```
leads(period)    = COUNT(sales_leads bucketed into period)
orders(period)   = COUNT(sales_leads where converted_order_id IS NOT NULL, bucketed)
conversion_pct   = ROUND(orders * 100 / leads, 4)   -- 0 when leads = 0
```

CSV columns: `period, leads, orders, conversion_pct`.

### `return_rate`

```
shipments(period) = COUNT(sales_orders bucketed where status <> 'Cancelled')
returns(period)   = COUNT(sales_returns bucketed by returned_at)
return_rate_pct   = ROUND(returns * 100 / shipments, 4)   -- 0 when shipments = 0
```

CSV columns: `period, shipments, returns, return_rate_pct`.

### `gmv`

```
gmv_usd(period) = GREATEST(
    ROUND(SUM(sales_orders.total_amount where ordered_at in period and status <> 'Cancelled')
        - SUM(sales_returns.refund_amount where returned_at in period), 4),
    0
)
```

CSV columns: `period, gmv_usd`. The `GREATEST(..., 0)` floor prevents
spurious negative GMV in buckets where refunds for orders placed in an
earlier period happen to land.

## CSV behaviour

* Empty buckets are **omitted** rather than emitted as zero rows so
  dashboards can distinguish "no data" from "zero activity".
* The header is always emitted, even when there are no data rows.
* `period` is rendered as `MM/DD/YYYY` (the bucket start), matching the
  project-wide date format documented in OpenAPI.
* Every successful execution writes a row to `report_executions` for
  audit, exactly like the manufacturing reports.

## Permissions

`reporting:read` to discover; `reporting:execute` plus the report's own
`reporting:read` to run. The default permission grid grants both to
Plant Manager, Production Planner, Procurement Officer, Inventory
Controller, Quality Inspector, Finance Analyst, and (transitively)
System Administrator.
