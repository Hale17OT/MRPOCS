# Benchmarks

Reproducible scale/SLA evidence for the MRP backend. The runner here
verifies the operational claims made in the top-level README:

* MRP runs scale to **50,000 SKUs** within the documented headroom.
* Master data cardinality assumptions (**50 plants × 20 warehouses per
  plant × 100 production lines per plant**) load cleanly.
* The hottest reporting endpoints stay inside their service-level
  budget on the seeded dataset.

## Tiers

| Tier   | Cardinality                                                                            | Wall-clock budget |
|--------|----------------------------------------------------------------------------------------|-------------------|
| smoke  | 5 plants × 4 warehouses, 1,000 items, 200 sales orders, 50 returns, 1,000-SKU MRP run | < 60 s            |
| full   | 50 plants × 20 warehouses × 100 production lines, 50,000 items, 20,000 sales orders, 5,000 returns, 50,000-SKU MRP run | < 30 min          |

The smoke tier is what CI and pre-merge checks should run; the full tier
is for capacity validation before releases and SLA review.

## Running

```sh
./benchmarks/run.sh smoke
./benchmarks/run.sh full
```

The runner expects a reachable Postgres reachable via `MRP_DATABASE_URL`
(the same env var consumed by the API and the test stack). When invoked
from `docker compose` it uses the bundled `postgres` service.

Each invocation:

1. Wipes the benchmark-owned tables (everything is keyed by an
   `MRP_BENCH_TAG` prefix so production-style fixtures are not touched).
2. Seeds the target cardinality via `seed/generate.sql` (smoke) or
   `seed/generate_full.sql` (full).
3. Issues representative reads against the API binary using
   `runner/bench.sh` (a thin wrapper around `curl` + `jq`).
4. Writes `results/<timestamp>/report.json` and `report.md` capturing
   each measurement.
5. Compares every metric against `baselines.json` and exits non-zero if
   any metric is **more than 25 % slower** than its baseline.

## Baselines

`baselines.json` records the expected upper bound (in milliseconds) for
each measured operation on a reference dev box (8 vCPU / 16 GB RAM, NVMe
storage, Postgres 16 with `shared_buffers = 2 GB`). Update the file when
the schema or query plan changes legitimately; treat unexplained
regressions as bugs.

| Key                      | Operation                                              |
|--------------------------|--------------------------------------------------------|
| `mrp.run.50k`            | One full MRP run across 50,000 SKUs.                   |
| `mrp.run.1k`             | Smoke MRP run across 1,000 SKUs.                       |
| `reports.gmv.month.year` | GMV report bucketed monthly over a 12-month window.    |
| `reports.return_rate`    | Return-rate report over the trailing 90 days.          |
| `reports.sales_conv`     | Sales-conversion report over the trailing 90 days.     |
| `reports.inventory_turn` | Inventory-turnover report.                             |
| `catalog.items.list`     | `/items?size=500` paginated read.                      |

## Result format

Each result file is JSON-shaped as:

```json
{
  "tier": "smoke",
  "started_at": "2026-05-20T10:42:13Z",
  "finished_at": "2026-05-20T10:42:34Z",
  "metrics": [
    { "key": "mrp.run.1k", "ms": 1834, "baseline_ms": 2400, "pass": true },
    ...
  ],
  "pass": true
}
```

The same data is rendered as a Markdown table in `report.md` so reviewers
can skim a benchmark run without `jq`.

## Adding a metric

1. Add a `curl` (or `psql`) invocation to `runner/bench.sh`.
2. Wrap it with the `measure` helper so wall-clock timing lands in the
   result file.
3. Add a corresponding baseline entry to `baselines.json`.
4. Update the table above so reviewers see what changed.
