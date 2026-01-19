-- Phase 4: item master, vendors, BOM, routing, CSV import batches.

-- ---------------------------------------------------------------------------
-- Item master
-- ---------------------------------------------------------------------------
CREATE TABLE items (
    id              BIGSERIAL PRIMARY KEY,
    sku             TEXT NOT NULL,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    -- Item kind drives where it can be used: RawMaterial, Component (sub-asm),
    -- FinishedGood, Consumable, NonStock.
    kind            TEXT NOT NULL,
    -- Default unit of measure (e.g. EA, KG, LBS, M).
    unit_of_measure TEXT NOT NULL,
    -- Inventory valuation method: FIFO, LIFO, WAVG, STD.
    valuation_method TEXT NOT NULL DEFAULT 'STD',
    -- Standard cost (cents per unit at 4-decimal precision). Used by the
    -- Phase 9 rollup if `valuation_method = 'STD'`.
    standard_cost   NUMERIC(18,4) NOT NULL DEFAULT 0,
    -- Lead time in days from order to receipt; used by MRP.
    lead_time_days  INTEGER NOT NULL DEFAULT 0,
    -- Reorder policy lot-sizing (FOQ | LFL | EOQ) and parameters.
    lot_sizing      TEXT NOT NULL DEFAULT 'LFL',
    fixed_order_qty NUMERIC(18,4) NULL,
    eoq_ordering_cost NUMERIC(18,4) NULL,
    eoq_holding_cost  NUMERIC(18,4) NULL,
    -- Safety stock and ABC class.
    safety_stock    NUMERIC(18,4) NOT NULL DEFAULT 0,
    abc_class       TEXT NULL,
    -- Lot/serial tracking flags.
    lot_tracked     BOOLEAN NOT NULL DEFAULT FALSE,
    serial_tracked  BOOLEAN NOT NULL DEFAULT FALSE,
    -- Optional shelf-life days (for near-expiry alerting).
    shelf_life_days INTEGER NULL,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT items_sku_format CHECK (sku ~ '^[A-Z0-9][A-Z0-9._-]{1,63}$'),
    CONSTRAINT items_kind_valid CHECK (
        kind IN ('RawMaterial', 'Component', 'FinishedGood', 'Consumable', 'NonStock')
    ),
    CONSTRAINT items_valuation_valid CHECK (
        valuation_method IN ('FIFO', 'LIFO', 'WAVG', 'STD')
    ),
    CONSTRAINT items_lot_sizing_valid CHECK (lot_sizing IN ('FOQ', 'LFL', 'EOQ')),
    CONSTRAINT items_abc_valid CHECK (abc_class IS NULL OR abc_class IN ('A', 'B', 'C')),
    CONSTRAINT items_costs_nonnegative CHECK (
        standard_cost >= 0
    AND safety_stock >= 0
    AND (fixed_order_qty IS NULL OR fixed_order_qty >= 0)
    AND (eoq_ordering_cost IS NULL OR eoq_ordering_cost >= 0)
    AND (eoq_holding_cost IS NULL OR eoq_holding_cost >= 0)
    ),
    CONSTRAINT items_lead_time_nonnegative CHECK (lead_time_days >= 0),
    CONSTRAINT items_shelf_life_valid CHECK (shelf_life_days IS NULL OR shelf_life_days > 0)
);
CREATE UNIQUE INDEX items_sku_unique ON items (sku) WHERE deleted_at IS NULL;
CREATE INDEX items_kind_idx ON items (kind) WHERE deleted_at IS NULL;
CREATE INDEX items_abc_idx ON items (abc_class) WHERE deleted_at IS NULL;

-- ---------------------------------------------------------------------------
-- Vendors
-- ---------------------------------------------------------------------------
CREATE TABLE vendors (
    id              BIGSERIAL PRIMARY KEY,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    contact_email   TEXT NULL,
    contact_phone   TEXT NULL,
    address_line1   TEXT NOT NULL DEFAULT '',
    address_line2   TEXT NOT NULL DEFAULT '',
    city            TEXT NOT NULL DEFAULT '',
    region          TEXT NOT NULL DEFAULT '',
    postal_code     TEXT NOT NULL DEFAULT '',
    country         TEXT NOT NULL DEFAULT '',
    payment_terms_days INTEGER NOT NULL DEFAULT 30,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    -- Tolerance overrides for three-way matching. Resolved by procurement
    -- service in Phase 7; default-NULL means inherit from system params.
    qty_tolerance_pct   NUMERIC(8,4) NULL,
    price_tolerance_pct NUMERIC(8,4) NULL,
    recv_tolerance_days INTEGER NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT vendors_code_format CHECK (code ~ '^[A-Z][A-Z0-9_-]{1,31}$'),
    CONSTRAINT vendors_payment_terms_nonnegative CHECK (payment_terms_days >= 0),
    CONSTRAINT vendors_tolerances_nonnegative CHECK (
        (qty_tolerance_pct IS NULL OR qty_tolerance_pct >= 0)
    AND (price_tolerance_pct IS NULL OR price_tolerance_pct >= 0)
    AND (recv_tolerance_days IS NULL OR recv_tolerance_days >= 0)
    )
);
CREATE UNIQUE INDEX vendors_code_unique ON vendors (code) WHERE deleted_at IS NULL;

CREATE TABLE vendor_items (
    id              BIGSERIAL PRIMARY KEY,
    vendor_id       BIGINT NOT NULL REFERENCES vendors(id) ON DELETE CASCADE,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    vendor_sku      TEXT NOT NULL,
    unit_price      NUMERIC(18,4) NOT NULL,
    lead_time_days  INTEGER NOT NULL DEFAULT 0,
    min_order_qty   NUMERIC(18,4) NOT NULL DEFAULT 0,
    currency        TEXT NOT NULL DEFAULT 'USD',
    is_preferred    BOOLEAN NOT NULL DEFAULT FALSE,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT vendor_items_price_nonneg CHECK (unit_price >= 0),
    CONSTRAINT vendor_items_moq_nonneg CHECK (min_order_qty >= 0),
    CONSTRAINT vendor_items_lead_time_nonneg CHECK (lead_time_days >= 0),
    CONSTRAINT vendor_items_currency_iso CHECK (currency ~ '^[A-Z]{3}$')
);
CREATE UNIQUE INDEX vendor_items_unique
    ON vendor_items (vendor_id, item_id)
    WHERE deleted_at IS NULL;
CREATE INDEX vendor_items_item_idx ON vendor_items (item_id) WHERE deleted_at IS NULL;

-- ---------------------------------------------------------------------------
-- Vendor CSV import batches
-- ---------------------------------------------------------------------------
CREATE TABLE vendor_import_batches (
    id              BIGSERIAL PRIMARY KEY,
    vendor_id       BIGINT NOT NULL REFERENCES vendors(id) ON DELETE CASCADE,
    submitted_by    BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    submitted_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at    TIMESTAMPTZ NULL,
    rows_total      INTEGER NOT NULL DEFAULT 0,
    rows_accepted   INTEGER NOT NULL DEFAULT 0,
    rows_rejected   INTEGER NOT NULL DEFAULT 0,
    status          TEXT NOT NULL DEFAULT 'pending',
    errors          JSONB NOT NULL DEFAULT '[]'::jsonb,
    CONSTRAINT vendor_import_batches_status_valid
        CHECK (status IN ('pending', 'completed', 'failed'))
);
CREATE INDEX vendor_import_batches_vendor_idx ON vendor_import_batches (vendor_id);

-- ---------------------------------------------------------------------------
-- Bills of materials
-- ---------------------------------------------------------------------------
CREATE TABLE boms (
    id              BIGSERIAL PRIMARY KEY,
    parent_item_id  BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    version         TEXT NOT NULL,
    -- Lifecycle FSM: Draft → PendingApproval → Active → Obsolete.
    status          TEXT NOT NULL DEFAULT 'Draft',
    effective_from  DATE NOT NULL,
    effective_to    DATE NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    approved_by     BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    approved_at     TIMESTAMPTZ NULL,
    deleted_at      TIMESTAMPTZ NULL,
    record_version  BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT boms_status_valid
        CHECK (status IN ('Draft', 'PendingApproval', 'Active', 'Obsolete')),
    CONSTRAINT boms_version_format CHECK (char_length(version) BETWEEN 1 AND 32),
    CONSTRAINT boms_effective_range CHECK (effective_to >= effective_from)
);
CREATE UNIQUE INDEX boms_parent_version_unique
    ON boms (parent_item_id, version)
    WHERE deleted_at IS NULL;
CREATE INDEX boms_status_idx ON boms (status) WHERE deleted_at IS NULL;

-- Enforce: at most one Active BOM per parent item × effective-date range.
-- The btree_gist extension provides the operator class for the BIGINT
-- equality combined with the daterange overlap check.
ALTER TABLE boms
    ADD CONSTRAINT boms_active_no_overlap
        EXCLUDE USING gist (
            parent_item_id WITH =,
            daterange(effective_from, effective_to, '[]') WITH &&
        )
        WHERE (status = 'Active' AND deleted_at IS NULL);

CREATE TABLE bom_components (
    id              BIGSERIAL PRIMARY KEY,
    bom_id          BIGINT NOT NULL REFERENCES boms(id) ON DELETE CASCADE,
    child_item_id   BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    sequence        INTEGER NOT NULL,
    quantity_per    NUMERIC(18,4) NOT NULL,
    scrap_pct       NUMERIC(8,4) NOT NULL DEFAULT 0,
    unit_of_measure TEXT NOT NULL,
    effective_from  DATE NOT NULL,
    effective_to    DATE NOT NULL,
    notes           TEXT NOT NULL DEFAULT '',
    deleted_at      TIMESTAMPTZ NULL,
    CONSTRAINT bom_components_qty_positive CHECK (quantity_per > 0),
    CONSTRAINT bom_components_scrap_range CHECK (scrap_pct >= 0 AND scrap_pct <= 100),
    CONSTRAINT bom_components_effective_range CHECK (effective_to >= effective_from)
);
CREATE INDEX bom_components_bom_idx ON bom_components (bom_id) WHERE deleted_at IS NULL;
CREATE INDEX bom_components_child_idx ON bom_components (child_item_id) WHERE deleted_at IS NULL;
CREATE UNIQUE INDEX bom_components_unique_seq
    ON bom_components (bom_id, sequence)
    WHERE deleted_at IS NULL;

-- ---------------------------------------------------------------------------
-- Routings
-- ---------------------------------------------------------------------------
CREATE TABLE routings (
    id              BIGSERIAL PRIMARY KEY,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    version         TEXT NOT NULL,
    status          TEXT NOT NULL DEFAULT 'Draft',
    effective_from  DATE NOT NULL,
    effective_to    DATE NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    approved_by     BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    approved_at     TIMESTAMPTZ NULL,
    deleted_at      TIMESTAMPTZ NULL,
    record_version  BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT routings_status_valid
        CHECK (status IN ('Draft', 'PendingApproval', 'Active', 'Obsolete')),
    CONSTRAINT routings_effective_range CHECK (effective_to >= effective_from)
);
CREATE UNIQUE INDEX routings_item_version_unique
    ON routings (item_id, version)
    WHERE deleted_at IS NULL;
ALTER TABLE routings
    ADD CONSTRAINT routings_active_no_overlap
        EXCLUDE USING gist (
            item_id WITH =,
            daterange(effective_from, effective_to, '[]') WITH &&
        )
        WHERE (status = 'Active' AND deleted_at IS NULL);

CREATE TABLE routing_operations (
    id                  BIGSERIAL PRIMARY KEY,
    routing_id          BIGINT NOT NULL REFERENCES routings(id) ON DELETE CASCADE,
    sequence            INTEGER NOT NULL,
    work_center_id      BIGINT NOT NULL REFERENCES work_centers(id) ON DELETE RESTRICT,
    description         TEXT NOT NULL DEFAULT '',
    -- Time inputs in minutes for precision; Phase 6 multiplies to hours.
    setup_minutes       NUMERIC(18,4) NOT NULL DEFAULT 0,
    run_minutes_per_unit NUMERIC(18,4) NOT NULL DEFAULT 0,
    deleted_at          TIMESTAMPTZ NULL,
    CONSTRAINT routing_ops_times_nonneg
        CHECK (setup_minutes >= 0 AND run_minutes_per_unit >= 0)
);
CREATE UNIQUE INDEX routing_operations_unique_seq
    ON routing_operations (routing_id, sequence)
    WHERE deleted_at IS NULL;
CREATE INDEX routing_operations_wc_idx ON routing_operations (work_center_id) WHERE deleted_at IS NULL;

-- ---------------------------------------------------------------------------
-- Done.
-- ---------------------------------------------------------------------------
UPDATE schema_version
   SET description = 'phase-4 items, vendors, bom, routing', applied_at = NOW()
 WHERE id = 1;
