-- Phase 13: commerce-side data backing the sales_conversion, return_rate,
-- and gmv reports.
--
-- Design notes
-- ------------
-- The manufacturing backbone now also tracks finished-goods sell-through so
-- the three commerce reports can produce non-placeholder output. Tables are
-- intentionally minimal: each row carries a `plant_id` (lets reports honour
-- plant-scoped principals), a monetary `amount_usd` column (USD-only, in
-- line with the rest of the codebase), and an `occurred_at` timestamp used
-- by every time-window filter.
--
-- All financial columns are NUMERIC(18,4); date/time columns are TIMESTAMPTZ.
-- All tables get audit triggers automatically via the universal backstop
-- defined in phase-12.

CREATE TABLE sales_leads (
    id              BIGSERIAL PRIMARY KEY,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    captured_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    source          TEXT NOT NULL DEFAULT 'unknown',
    customer_label  TEXT NOT NULL DEFAULT '',
    converted_order_id BIGINT NULL,
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT sales_leads_source_format CHECK (char_length(source) BETWEEN 1 AND 64)
);
CREATE INDEX sales_leads_captured_idx ON sales_leads (captured_at);
CREATE INDEX sales_leads_plant_idx ON sales_leads (plant_id);

CREATE TABLE sales_orders (
    id              BIGSERIAL PRIMARY KEY,
    order_number    TEXT NOT NULL,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    customer_label  TEXT NOT NULL DEFAULT '',
    ordered_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    currency        TEXT NOT NULL DEFAULT 'USD',
    total_amount    NUMERIC(18,4) NOT NULL DEFAULT 0,
    status          TEXT NOT NULL DEFAULT 'Confirmed',
    lead_id         BIGINT NULL REFERENCES sales_leads(id) ON DELETE SET NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    cancelled_at    TIMESTAMPTZ NULL,
    CONSTRAINT sales_orders_currency_usd CHECK (currency = 'USD'),
    CONSTRAINT sales_orders_status_valid CHECK (
        status IN ('Pending','Confirmed','Shipped','Delivered','Cancelled')
    ),
    CONSTRAINT sales_orders_total_nonneg CHECK (total_amount >= 0)
);
CREATE UNIQUE INDEX sales_orders_number_unique ON sales_orders (order_number);
CREATE INDEX sales_orders_plant_idx ON sales_orders (plant_id);
CREATE INDEX sales_orders_ordered_idx ON sales_orders (ordered_at);

ALTER TABLE sales_leads
    ADD CONSTRAINT sales_leads_converted_fk
    FOREIGN KEY (converted_order_id) REFERENCES sales_orders(id) ON DELETE SET NULL;

CREATE TABLE sales_order_lines (
    id              BIGSERIAL PRIMARY KEY,
    sales_order_id  BIGINT NOT NULL REFERENCES sales_orders(id) ON DELETE CASCADE,
    line_number     INTEGER NOT NULL,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    unit_price      NUMERIC(18,4) NOT NULL,
    line_total      NUMERIC(18,4) NOT NULL,
    CONSTRAINT sales_order_lines_qty_pos CHECK (quantity > 0),
    CONSTRAINT sales_order_lines_price_nonneg CHECK (unit_price >= 0),
    CONSTRAINT sales_order_lines_total_nonneg CHECK (line_total >= 0)
);
CREATE UNIQUE INDEX sales_order_lines_unique
    ON sales_order_lines (sales_order_id, line_number);
CREATE INDEX sales_order_lines_item_idx ON sales_order_lines (item_id);

-- Returns / RMA events. Each return references the originating sales order,
-- carries a reason code and the refunded amount that backs out of GMV when
-- the return_rate report is consulted.
CREATE TABLE sales_returns (
    id              BIGSERIAL PRIMARY KEY,
    rma_number      TEXT NOT NULL,
    sales_order_id  BIGINT NOT NULL REFERENCES sales_orders(id) ON DELETE RESTRICT,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    returned_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    quantity        NUMERIC(18,4) NOT NULL,
    refund_amount   NUMERIC(18,4) NOT NULL DEFAULT 0,
    reason_code     TEXT NOT NULL DEFAULT 'unspecified',
    status          TEXT NOT NULL DEFAULT 'Pending',
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT sales_returns_qty_pos CHECK (quantity > 0),
    CONSTRAINT sales_returns_refund_nonneg CHECK (refund_amount >= 0),
    CONSTRAINT sales_returns_status_valid CHECK (
        status IN ('Pending','Approved','Received','Rejected')
    )
);
CREATE UNIQUE INDEX sales_returns_rma_unique ON sales_returns (rma_number);
CREATE INDEX sales_returns_returned_idx ON sales_returns (returned_at);
CREATE INDEX sales_returns_order_idx ON sales_returns (sales_order_id);
CREATE INDEX sales_returns_plant_idx ON sales_returns (plant_id);

-- Re-apply the audit backstop trigger to the four new tables so they
-- inherit the universal trigger from phase-12 without manual maintenance.
DO $$
DECLARE
    t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY[
        'sales_leads',
        'sales_orders',
        'sales_order_lines',
        'sales_returns'
    ] LOOP
        EXECUTE format(
            'DROP TRIGGER IF EXISTS audit_backstop_%I ON %I; '
            'CREATE TRIGGER audit_backstop_%I '
            'AFTER INSERT OR UPDATE OR DELETE ON %I '
            'FOR EACH ROW EXECUTE FUNCTION audit_log_backstop();',
            t, t, t, t
        );
    END LOOP;
END $$;

UPDATE schema_version
   SET description = 'phase-13 sales + returns + gmv source data',
       applied_at  = NOW()
 WHERE id = 1;
