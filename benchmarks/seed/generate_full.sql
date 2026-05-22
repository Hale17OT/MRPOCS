-- Full-tier benchmark seed.
--
-- Generates the documented capacity envelope:
--   50 plants, 20 warehouses/plant, 100 production lines/plant,
--   50,000 items, 20,000 sales orders, 5,000 returns.
--
-- Heavy: expects ~minutes on a development laptop.

\set tag :tag
\set tag_text :'tag'

BEGIN;

DELETE FROM sales_returns        WHERE rma_number LIKE :tag_text || '%';
DELETE FROM sales_order_lines    WHERE sales_order_id IN (
    SELECT id FROM sales_orders WHERE order_number LIKE :tag_text || '%');
DELETE FROM sales_orders         WHERE order_number LIKE :tag_text || '%';
DELETE FROM sales_leads          WHERE source       = :tag_text || '_LEAD';
DELETE FROM items                WHERE sku          LIKE :tag_text || '%';
DELETE FROM warehouses           WHERE code         LIKE :tag_text || '%';
DELETE FROM production_lines     WHERE code         LIKE :tag_text || '%';
DELETE FROM plants               WHERE code         LIKE :tag_text || '%';

INSERT INTO plants (code, name, description, timezone)
SELECT :tag_text || '_PLANT' || lpad(g::text, 2, '0'),
       'Benchmark Plant ' || g, 'auto-seeded', 'America/Chicago'
  FROM generate_series(1, 50) g;

UPDATE plants SET code = :tag_text || '_PLANT'
 WHERE code = :tag_text || '_PLANT01';

INSERT INTO warehouses (plant_id, code, name, description)
SELECT p.id,
       :tag_text || '_WH' || lpad(p.id::text, 3, '0') || '_' || lpad(w::text, 2, '0'),
       'Warehouse ' || w, 'auto-seeded'
  FROM plants p, generate_series(1, 20) w
 WHERE p.code LIKE :tag_text || '%';

INSERT INTO production_lines (plant_id, code, name, description)
SELECT p.id,
       :tag_text || '_LINE' || lpad(p.id::text, 3, '0') || '_' || lpad(l::text, 3, '0'),
       'Line ' || l, 'auto-seeded'
  FROM plants p, generate_series(1, 100) l
 WHERE p.code LIKE :tag_text || '%';

INSERT INTO items (sku, name, kind, unit_of_measure, lead_time_days)
SELECT :tag_text || '_ITEM' || lpad(g::text, 7, '0'),
       'Bench Item ' || g, 'FinishedGood', 'EA', 7
  FROM generate_series(1, 50000) g;

WITH plant AS (SELECT id FROM plants WHERE code = :tag_text || '_PLANT' LIMIT 1)
INSERT INTO sales_leads (plant_id, captured_at, source, customer_label)
SELECT (SELECT id FROM plant),
       NOW() - (g || ' minutes')::interval,
       :tag_text || '_LEAD',
       'Lead ' || g
  FROM generate_series(1, 40000) g;

WITH plant AS (SELECT id FROM plants WHERE code = :tag_text || '_PLANT' LIMIT 1)
INSERT INTO sales_orders (
    order_number, plant_id, customer_label,
    ordered_at, currency, total_amount, status
)
SELECT :tag_text || 'ORD' || lpad(g::text, 7, '0'),
       (SELECT id FROM plant),
       'Customer ' || g,
       NOW() - (g || ' minutes')::interval,
       'USD', 100 + (g % 1000), 'Confirmed'
  FROM generate_series(1, 20000) g;

INSERT INTO sales_order_lines (
    sales_order_id, line_number, item_id, quantity, unit_price, line_total
)
SELECT so.id, 1,
       (SELECT id FROM items WHERE sku LIKE :tag_text || '%' ORDER BY id LIMIT 1),
       1, so.total_amount, so.total_amount
  FROM sales_orders so
 WHERE so.order_number LIKE :tag_text || 'ORD%';

WITH plant AS (SELECT id FROM plants WHERE code = :tag_text || '_PLANT' LIMIT 1),
     target_item AS (
        SELECT id FROM items WHERE sku LIKE :tag_text || '%' ORDER BY id LIMIT 1
     )
INSERT INTO sales_returns (
    rma_number, sales_order_id, plant_id, item_id,
    returned_at, quantity, refund_amount, reason_code, status
)
SELECT :tag_text || 'RMA' || lpad(g::text, 7, '0'),
       so.id, (SELECT id FROM plant), (SELECT id FROM target_item),
       NOW() - ((g * 5) || ' minutes')::interval,
       1, 50, 'defect', 'Approved'
  FROM (
        SELECT id, row_number() OVER (ORDER BY id) rn
          FROM sales_orders
         WHERE order_number LIKE :tag_text || 'ORD%'
       ) so,
       generate_series(1, 5000) g
 WHERE so.rn = g;

COMMIT;
