-- Smoke-tier benchmark seed.
--
-- Every row inserted here is tagged with the prefix supplied via the
-- :tag psql variable (default 'BENCH'), so the runner can wipe and
-- re-seed without touching production-style fixtures.
--
-- Cardinality
--   5 plants, 4 warehouses/plant, 10 production lines/plant,
--   1,000 items, 200 sales orders, 50 returns, 1,000 MRP demand rows.

\set tag :tag
\set tag_text :'tag'

-- ---------------------------------------------------------------------------
-- Cleanup (idempotent re-seed).
-- ---------------------------------------------------------------------------
BEGIN;

DELETE FROM sales_returns        WHERE rma_number LIKE :tag_text || '%';
DELETE FROM sales_order_lines    WHERE sales_order_id IN (
    SELECT id FROM sales_orders WHERE order_number LIKE :tag_text || '%');
DELETE FROM sales_orders         WHERE order_number LIKE :tag_text || '%';
DELETE FROM sales_leads          WHERE source       = :tag_text || '_LEAD';
DELETE FROM mrp_demand_inputs    WHERE source       = :tag_text || '_DEMAND';
DELETE FROM items                WHERE sku          LIKE :tag_text || '%';
DELETE FROM warehouses           WHERE code         LIKE :tag_text || '%';
DELETE FROM production_lines     WHERE code         LIKE :tag_text || '%';
DELETE FROM plants               WHERE code         LIKE :tag_text || '%';

-- ---------------------------------------------------------------------------
-- Plants, warehouses, production lines.
-- ---------------------------------------------------------------------------
INSERT INTO plants (code, name, description, timezone)
SELECT :tag_text || '_PLANT'   || lpad(g::text, 2, '0'),
       'Benchmark Plant ' || g,
       'auto-seeded',
       'America/Chicago'
  FROM generate_series(1, 5) g;

-- The MRP runner looks up the plant by exact code :tag_text || '_PLANT'.
UPDATE plants SET code = :tag_text || '_PLANT'
 WHERE code = :tag_text || '_PLANT01';

INSERT INTO warehouses (plant_id, code, name, description)
SELECT p.id,
       :tag_text || '_WH' || lpad(p.id::text, 2, '0') || '_' || w::text,
       'Warehouse ' || w,
       'auto-seeded'
  FROM plants p,
       generate_series(1, 4) w
 WHERE p.code LIKE :tag_text || '%';

INSERT INTO production_lines (plant_id, code, name, description)
SELECT p.id,
       :tag_text || '_LINE' || lpad(p.id::text, 2, '0') || '_' || l::text,
       'Line ' || l,
       'auto-seeded'
  FROM plants p,
       generate_series(1, 10) l
 WHERE p.code LIKE :tag_text || '%';

-- ---------------------------------------------------------------------------
-- Items.
-- ---------------------------------------------------------------------------
INSERT INTO items (sku, name, kind, unit_of_measure, lead_time_days)
SELECT :tag_text || '_ITEM' || lpad(g::text, 6, '0'),
       'Bench Item ' || g,
       'FinishedGood',
       'EA',
       7
  FROM generate_series(1, 1000) g;

-- ---------------------------------------------------------------------------
-- Sales leads, orders, returns. Spread evenly across the trailing year so
-- monthly buckets light up.
-- ---------------------------------------------------------------------------
WITH plant AS (
    SELECT id FROM plants WHERE code = :tag_text || '_PLANT' LIMIT 1
)
INSERT INTO sales_leads (plant_id, captured_at, source, customer_label, created_by)
SELECT (SELECT id FROM plant),
       NOW() - (g || ' days')::interval,
       :tag_text || '_LEAD',
       'Lead ' || g,
       NULL
  FROM generate_series(1, 400) g;

WITH plant AS (
    SELECT id FROM plants WHERE code = :tag_text || '_PLANT' LIMIT 1
)
INSERT INTO sales_orders (
    order_number, plant_id, customer_label,
    ordered_at, currency, total_amount, status
)
SELECT :tag_text || 'ORD' || lpad(g::text, 6, '0'),
       (SELECT id FROM plant),
       'Customer ' || g,
       NOW() - (g || ' days')::interval,
       'USD',
       100 + g,
       'Confirmed'
  FROM generate_series(1, 200) g;

INSERT INTO sales_order_lines (
    sales_order_id, line_number, item_id, quantity, unit_price, line_total
)
SELECT so.id, 1,
       (SELECT id FROM items WHERE sku LIKE :tag_text || '%' ORDER BY id LIMIT 1),
       1, so.total_amount, so.total_amount
  FROM sales_orders so
 WHERE so.order_number LIKE :tag_text || 'ORD%';

WITH plant AS (
    SELECT id FROM plants WHERE code = :tag_text || '_PLANT' LIMIT 1
),
target_item AS (
    SELECT id FROM items WHERE sku LIKE :tag_text || '%' ORDER BY id LIMIT 1
)
INSERT INTO sales_returns (
    rma_number, sales_order_id, plant_id, item_id,
    returned_at, quantity, refund_amount, reason_code, status
)
SELECT :tag_text || 'RMA' || lpad(g::text, 6, '0'),
       so.id, (SELECT id FROM plant),
       (SELECT id FROM target_item),
       NOW() - ((g * 2) || ' days')::interval,
       1, 50, 'defect', 'Approved'
  FROM (
        SELECT id, row_number() OVER (ORDER BY id) rn
          FROM sales_orders
         WHERE order_number LIKE :tag_text || 'ORD%'
       ) so,
       generate_series(1, 50) g
 WHERE so.rn = g;

COMMIT;
