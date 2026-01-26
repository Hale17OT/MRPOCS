-- Phase 7: procurement (POs, receipts, vendor invoices, three-way match).

CREATE TABLE purchase_orders (
    id              BIGSERIAL PRIMARY KEY,
    po_number       TEXT NOT NULL,
    vendor_id       BIGINT NOT NULL REFERENCES vendors(id) ON DELETE RESTRICT,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    -- Lifecycle: Draft → Approved → Receiving → Closed | Cancelled.
    status          TEXT NOT NULL DEFAULT 'Draft',
    order_date      DATE NOT NULL,
    required_by     DATE NOT NULL,
    currency        TEXT NOT NULL DEFAULT 'USD',
    notes           TEXT NOT NULL DEFAULT '',
    -- Aggregates maintained by the service layer for fast queries.
    total_amount    NUMERIC(18,2) NOT NULL DEFAULT 0,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    approved_by     BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    approved_at     TIMESTAMPTZ NULL,
    closed_at       TIMESTAMPTZ NULL,
    record_version  BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT po_status_valid CHECK (status IN ('Draft','Approved','Receiving','Closed','Cancelled')),
    CONSTRAINT po_currency_iso CHECK (currency ~ '^[A-Z]{3}$'),
    CONSTRAINT po_required_after_order CHECK (required_by >= order_date)
);
CREATE UNIQUE INDEX po_number_unique ON purchase_orders (po_number);
CREATE INDEX po_vendor_idx ON purchase_orders (vendor_id);
CREATE INDEX po_status_idx ON purchase_orders (status);

CREATE TABLE purchase_order_lines (
    id              BIGSERIAL PRIMARY KEY,
    purchase_order_id BIGINT NOT NULL REFERENCES purchase_orders(id) ON DELETE CASCADE,
    line_number     INTEGER NOT NULL,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    quantity_ordered NUMERIC(18,4) NOT NULL,
    quantity_received NUMERIC(18,4) NOT NULL DEFAULT 0,
    quantity_invoiced NUMERIC(18,4) NOT NULL DEFAULT 0,
    unit_price      NUMERIC(18,4) NOT NULL,
    line_total      NUMERIC(18,2) NOT NULL,
    expected_warehouse_id BIGINT NULL REFERENCES warehouses(id) ON DELETE SET NULL,
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT po_lines_qty_positive CHECK (quantity_ordered > 0),
    CONSTRAINT po_lines_qty_nonneg CHECK (quantity_received >= 0 AND quantity_invoiced >= 0),
    CONSTRAINT po_lines_price_nonneg CHECK (unit_price >= 0)
);
CREATE UNIQUE INDEX po_lines_seq_unique ON purchase_order_lines (purchase_order_id, line_number);

CREATE TABLE goods_receipts (
    id              BIGSERIAL PRIMARY KEY,
    receipt_number  TEXT NOT NULL,
    purchase_order_id BIGINT NOT NULL REFERENCES purchase_orders(id) ON DELETE RESTRICT,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    received_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    received_by     BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    status          TEXT NOT NULL DEFAULT 'Posted',
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT goods_receipts_status_valid CHECK (status IN ('Posted','Reversed'))
);
CREATE UNIQUE INDEX goods_receipts_number_unique ON goods_receipts (receipt_number);

CREATE TABLE goods_receipt_lines (
    id              BIGSERIAL PRIMARY KEY,
    receipt_id      BIGINT NOT NULL REFERENCES goods_receipts(id) ON DELETE CASCADE,
    po_line_id      BIGINT NOT NULL REFERENCES purchase_order_lines(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    lot_id          BIGINT NULL REFERENCES inventory_lots(id) ON DELETE SET NULL,
    unit_cost       NUMERIC(18,4) NOT NULL,
    bin_location_id BIGINT NULL REFERENCES bin_locations(id) ON DELETE SET NULL,
    inventory_tx_id BIGINT NULL REFERENCES inventory_transactions(id) ON DELETE SET NULL,
    CONSTRAINT grl_qty_positive CHECK (quantity > 0),
    CONSTRAINT grl_cost_nonneg CHECK (unit_cost >= 0)
);
CREATE INDEX grl_po_line_idx ON goods_receipt_lines (po_line_id);

CREATE TABLE vendor_invoices (
    id              BIGSERIAL PRIMARY KEY,
    invoice_number  TEXT NOT NULL,
    vendor_id       BIGINT NOT NULL REFERENCES vendors(id) ON DELETE RESTRICT,
    purchase_order_id BIGINT NOT NULL REFERENCES purchase_orders(id) ON DELETE RESTRICT,
    invoice_date    DATE NOT NULL,
    received_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    total_amount    NUMERIC(18,2) NOT NULL,
    currency        TEXT NOT NULL DEFAULT 'USD',
    status          TEXT NOT NULL DEFAULT 'PendingMatch',
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT vendor_invoices_status_valid CHECK (
        status IN ('PendingMatch','Matched','OnHold','Posted','Cancelled')
    ),
    CONSTRAINT vendor_invoices_currency_iso CHECK (currency ~ '^[A-Z]{3}$'),
    CONSTRAINT vendor_invoices_amount_nonneg CHECK (total_amount >= 0)
);
CREATE UNIQUE INDEX vendor_invoices_number_unique
    ON vendor_invoices (vendor_id, invoice_number);

CREATE TABLE vendor_invoice_lines (
    id              BIGSERIAL PRIMARY KEY,
    invoice_id      BIGINT NOT NULL REFERENCES vendor_invoices(id) ON DELETE CASCADE,
    po_line_id      BIGINT NOT NULL REFERENCES purchase_order_lines(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    unit_price      NUMERIC(18,4) NOT NULL,
    line_total      NUMERIC(18,2) NOT NULL,
    CONSTRAINT vil_qty_positive CHECK (quantity > 0),
    CONSTRAINT vil_price_nonneg CHECK (unit_price >= 0)
);
CREATE INDEX vil_invoice_idx ON vendor_invoice_lines (invoice_id);

CREATE TABLE three_way_match_results (
    id              BIGSERIAL PRIMARY KEY,
    invoice_id      BIGINT NOT NULL REFERENCES vendor_invoices(id) ON DELETE CASCADE,
    purchase_order_id BIGINT NOT NULL REFERENCES purchase_orders(id) ON DELETE RESTRICT,
    matched_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    outcome         TEXT NOT NULL,
    detail          JSONB NOT NULL DEFAULT '{}'::jsonb,
    CONSTRAINT three_way_match_outcome_valid CHECK (
        outcome IN ('Matched','MatchedWithinTolerance','Exception')
    )
);
CREATE INDEX three_way_match_invoice_idx ON three_way_match_results (invoice_id);

UPDATE schema_version
   SET description = 'phase-7 procurement', applied_at = NOW()
 WHERE id = 1;
