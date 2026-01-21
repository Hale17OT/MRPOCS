-- Phase 5: inventory ledger + cost layers + cycle counting.

-- ---------------------------------------------------------------------------
-- Lots (whole-lot traceability)
-- ---------------------------------------------------------------------------
CREATE TABLE inventory_lots (
    id              BIGSERIAL PRIMARY KEY,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    lot_number      TEXT NOT NULL,
    vendor_id       BIGINT NULL REFERENCES vendors(id) ON DELETE SET NULL,
    received_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expiry_date     DATE NULL,
    notes           TEXT NOT NULL DEFAULT '',
    deleted_at      TIMESTAMPTZ NULL,
    CONSTRAINT inventory_lots_lot_format CHECK (char_length(lot_number) BETWEEN 1 AND 64)
);
CREATE UNIQUE INDEX inventory_lots_unique
    ON inventory_lots (item_id, lot_number)
    WHERE deleted_at IS NULL;
CREATE INDEX inventory_lots_expiry_idx
    ON inventory_lots (expiry_date)
    WHERE deleted_at IS NULL AND expiry_date IS NOT NULL;

-- ---------------------------------------------------------------------------
-- Serials (per-unit traceability)
-- ---------------------------------------------------------------------------
CREATE TABLE inventory_serials (
    id              BIGSERIAL PRIMARY KEY,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    serial_number   TEXT NOT NULL,
    lot_id          BIGINT NULL REFERENCES inventory_lots(id) ON DELETE SET NULL,
    status          TEXT NOT NULL DEFAULT 'Available',
    received_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    notes           TEXT NOT NULL DEFAULT '',
    deleted_at      TIMESTAMPTZ NULL,
    CONSTRAINT inventory_serials_status_valid
        CHECK (status IN ('Available', 'Quarantine', 'Reserved', 'InTransit', 'Consumed', 'Scrapped'))
);
CREATE UNIQUE INDEX inventory_serials_unique
    ON inventory_serials (item_id, serial_number)
    WHERE deleted_at IS NULL;

-- ---------------------------------------------------------------------------
-- Balances (running quantity per intersection)
-- ---------------------------------------------------------------------------
CREATE TABLE inventory_balances (
    id              BIGSERIAL PRIMARY KEY,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    bin_location_id BIGINT NULL REFERENCES bin_locations(id) ON DELETE SET NULL,
    lot_id          BIGINT NULL REFERENCES inventory_lots(id) ON DELETE SET NULL,
    serial_id       BIGINT NULL REFERENCES inventory_serials(id) ON DELETE SET NULL,
    status          TEXT NOT NULL DEFAULT 'Available',
    quantity        NUMERIC(18,4) NOT NULL DEFAULT 0,
    -- Average unit cost — relevant for WAVG-valued items.
    avg_unit_cost   NUMERIC(18,4) NOT NULL DEFAULT 0,
    last_movement_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT inventory_balances_status_valid
        CHECK (status IN ('Available', 'Quarantine', 'Reserved', 'InTransit')),
    CONSTRAINT inventory_balances_qty_nonneg CHECK (quantity >= 0),
    CONSTRAINT inventory_balances_avg_cost_nonneg CHECK (avg_unit_cost >= 0)
);
-- Uniqueness: each (item, warehouse, bin, lot, serial, status) has one row.
-- NULL values are treated as distinct, so we use a coalesce-based functional
-- unique index.
CREATE UNIQUE INDEX inventory_balances_intersection_unique
    ON inventory_balances (
        item_id,
        warehouse_id,
        COALESCE(bin_location_id, -1),
        COALESCE(lot_id, -1),
        COALESCE(serial_id, -1),
        status
    );
CREATE INDEX inventory_balances_item_idx ON inventory_balances (item_id);
CREATE INDEX inventory_balances_warehouse_idx ON inventory_balances (warehouse_id);

-- ---------------------------------------------------------------------------
-- Immutable ledger of every quantity-affecting movement.
-- ---------------------------------------------------------------------------
CREATE TABLE inventory_transactions (
    id              BIGSERIAL PRIMARY KEY,
    occurred_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- Movement kind:
    --   Receive       — inbound from PO (qty positive)
    --   Issue         — outbound to production / sales (qty negative)
    --   TransferOut   — leaving warehouse/bin (negative on source)
    --   TransferIn    — arriving at warehouse/bin (positive on destination)
    --   Adjust        — cycle-count adjustment (signed)
    --   Quarantine    — status change Available→Quarantine
    --   Release       — status change Quarantine→Available
    --   ProductionIn  — production completion (positive)
    --   Scrap         — scrap removal (negative)
    movement_kind   TEXT NOT NULL,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    bin_location_id BIGINT NULL REFERENCES bin_locations(id) ON DELETE SET NULL,
    lot_id          BIGINT NULL REFERENCES inventory_lots(id) ON DELETE SET NULL,
    serial_id       BIGINT NULL REFERENCES inventory_serials(id) ON DELETE SET NULL,
    status_before   TEXT NULL,
    status_after    TEXT NOT NULL,
    quantity        NUMERIC(18,4) NOT NULL,
    unit_cost       NUMERIC(18,4) NOT NULL,
    -- Source document reference for full traceability.
    source_doc_type TEXT NULL,
    source_doc_id   BIGINT NULL,
    performed_by    BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT inventory_tx_kind_valid CHECK (
        movement_kind IN ('Receive','Issue','TransferOut','TransferIn','Adjust','Quarantine','Release','ProductionIn','Scrap')
    ),
    CONSTRAINT inventory_tx_status_after_valid CHECK (
        status_after IN ('Available','Quarantine','Reserved','InTransit')
    ),
    CONSTRAINT inventory_tx_unit_cost_nonneg CHECK (unit_cost >= 0)
);
CREATE INDEX inventory_tx_item_idx ON inventory_transactions (item_id);
CREATE INDEX inventory_tx_warehouse_idx ON inventory_transactions (warehouse_id);
CREATE INDEX inventory_tx_occurred_brin ON inventory_transactions USING BRIN (occurred_at);
CREATE INDEX inventory_tx_source_idx ON inventory_transactions (source_doc_type, source_doc_id)
    WHERE source_doc_type IS NOT NULL;

-- ---------------------------------------------------------------------------
-- Cost layers (FIFO/LIFO queue).
-- Each Receive creates a layer; each Issue consumes from layers in the order
-- determined by the item's valuation_method.
-- ---------------------------------------------------------------------------
CREATE TABLE cost_layers (
    id              BIGSERIAL PRIMARY KEY,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    layer_seq       BIGSERIAL NOT NULL,
    qty_received    NUMERIC(18,4) NOT NULL,
    qty_remaining   NUMERIC(18,4) NOT NULL,
    unit_cost       NUMERIC(18,4) NOT NULL,
    received_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    source_tx_id    BIGINT NULL REFERENCES inventory_transactions(id) ON DELETE SET NULL,
    CONSTRAINT cost_layers_qty_received_pos CHECK (qty_received > 0),
    CONSTRAINT cost_layers_qty_remaining_range CHECK (qty_remaining >= 0 AND qty_remaining <= qty_received),
    CONSTRAINT cost_layers_unit_cost_nonneg CHECK (unit_cost >= 0)
);
CREATE INDEX cost_layers_item_wh_remaining_idx
    ON cost_layers (item_id, warehouse_id, received_at)
    WHERE qty_remaining > 0;

-- ---------------------------------------------------------------------------
-- Cycle counting
-- ---------------------------------------------------------------------------
CREATE TABLE cycle_count_plans (
    id              BIGSERIAL PRIMARY KEY,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    abc_class       TEXT NOT NULL,
    scheduled_date  DATE NOT NULL,
    status          TEXT NOT NULL DEFAULT 'Open',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    completed_at    TIMESTAMPTZ NULL,
    CONSTRAINT cycle_count_plans_class_valid CHECK (abc_class IN ('A','B','C')),
    CONSTRAINT cycle_count_plans_status_valid CHECK (status IN ('Open','Closed','Cancelled'))
);
CREATE INDEX cycle_count_plans_scheduled_idx ON cycle_count_plans (scheduled_date);

CREATE TABLE cycle_count_lines (
    id              BIGSERIAL PRIMARY KEY,
    plan_id         BIGINT NOT NULL REFERENCES cycle_count_plans(id) ON DELETE CASCADE,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    expected_qty    NUMERIC(18,4) NOT NULL DEFAULT 0,
    counted_qty     NUMERIC(18,4) NULL,
    variance        NUMERIC(18,4) NULL,
    counted_at      TIMESTAMPTZ NULL,
    counted_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    posted_at       TIMESTAMPTZ NULL
);
CREATE INDEX cycle_count_lines_plan_idx ON cycle_count_lines (plan_id);

UPDATE schema_version
   SET description = 'phase-5 inventory + costing', applied_at = NOW()
 WHERE id = 1;
