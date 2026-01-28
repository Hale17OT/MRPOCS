-- Phase 8: production execution + quality management.

-- ---------------------------------------------------------------------------
-- Production orders
-- ---------------------------------------------------------------------------
CREATE TABLE production_orders (
    id              BIGSERIAL PRIMARY KEY,
    order_number    TEXT NOT NULL,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    quantity_completed NUMERIC(18,4) NOT NULL DEFAULT 0,
    status          TEXT NOT NULL DEFAULT 'Planned',
    required_by     DATE NOT NULL,
    start_by        DATE NOT NULL,
    planned_order_id BIGINT NULL REFERENCES planned_production_orders(id) ON DELETE SET NULL,
    bom_id          BIGINT NULL REFERENCES boms(id) ON DELETE SET NULL,
    routing_id      BIGINT NULL REFERENCES routings(id) ON DELETE SET NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    released_by     BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    released_at     TIMESTAMPTZ NULL,
    completed_at    TIMESTAMPTZ NULL,
    closed_at       TIMESTAMPTZ NULL,
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT production_orders_status_valid CHECK (
        status IN ('Planned','Released','InProgress','Completed','Closed','Cancelled')
    ),
    CONSTRAINT production_orders_qty_positive CHECK (quantity > 0),
    CONSTRAINT production_orders_completed_nonneg CHECK (quantity_completed >= 0)
);
CREATE UNIQUE INDEX production_orders_number_unique ON production_orders (order_number);
CREATE INDEX production_orders_item_idx ON production_orders (item_id);

CREATE TABLE production_order_operations (
    id              BIGSERIAL PRIMARY KEY,
    production_order_id BIGINT NOT NULL REFERENCES production_orders(id) ON DELETE CASCADE,
    sequence        INTEGER NOT NULL,
    work_center_id  BIGINT NOT NULL REFERENCES work_centers(id) ON DELETE RESTRICT,
    setup_minutes   NUMERIC(18,4) NOT NULL,
    run_minutes_per_unit NUMERIC(18,4) NOT NULL,
    actual_setup_minutes NUMERIC(18,4) NOT NULL DEFAULT 0,
    actual_run_minutes NUMERIC(18,4) NOT NULL DEFAULT 0,
    status          TEXT NOT NULL DEFAULT 'Pending',
    CONSTRAINT poo_status_valid CHECK (status IN ('Pending','InProgress','Completed'))
);
CREATE UNIQUE INDEX poo_seq_unique ON production_order_operations (production_order_id, sequence);

CREATE TABLE material_issues (
    id              BIGSERIAL PRIMARY KEY,
    production_order_id BIGINT NOT NULL REFERENCES production_orders(id) ON DELETE RESTRICT,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    issued_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    issued_by       BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    inventory_tx_id BIGINT NULL REFERENCES inventory_transactions(id) ON DELETE SET NULL,
    CONSTRAINT material_issues_qty_positive CHECK (quantity > 0)
);

CREATE TABLE production_completions (
    id              BIGSERIAL PRIMARY KEY,
    production_order_id BIGINT NOT NULL REFERENCES production_orders(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    completed_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_by    BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    inventory_tx_id BIGINT NULL REFERENCES inventory_transactions(id) ON DELETE SET NULL,
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT production_completions_qty_positive CHECK (quantity > 0)
);

-- ---------------------------------------------------------------------------
-- Quality: AQL inspection plans, inspections, defects, NCRs.
-- ---------------------------------------------------------------------------
CREATE TABLE defect_codes (
    id              BIGSERIAL PRIMARY KEY,
    code            TEXT NOT NULL,
    description     TEXT NOT NULL,
    severity        TEXT NOT NULL DEFAULT 'Minor',
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    CONSTRAINT defect_codes_severity_valid CHECK (severity IN ('Critical','Major','Minor'))
);
CREATE UNIQUE INDEX defect_codes_code_unique ON defect_codes (code);

CREATE TABLE inspection_plans (
    id              BIGSERIAL PRIMARY KEY,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    item_id         BIGINT NULL REFERENCES items(id) ON DELETE SET NULL,
    -- ANSI Z1.4 general inspection level: I, II, III.
    inspection_level TEXT NOT NULL DEFAULT 'II',
    -- Acceptable Quality Level — typical values 0.65, 1.0, 2.5, 4.0.
    aql             NUMERIC(8,4) NOT NULL,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT inspection_plans_level_valid CHECK (inspection_level IN ('I','II','III')),
    CONSTRAINT inspection_plans_aql_valid CHECK (aql IN (0.65, 1.0, 2.5, 4.0))
);
CREATE UNIQUE INDEX inspection_plans_code_unique ON inspection_plans (code);

CREATE TABLE inspections (
    id              BIGSERIAL PRIMARY KEY,
    plan_id         BIGINT NOT NULL REFERENCES inspection_plans(id) ON DELETE RESTRICT,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    plant_id        BIGINT NULL REFERENCES plants(id) ON DELETE SET NULL,
    lot_id          BIGINT NULL REFERENCES inventory_lots(id) ON DELETE SET NULL,
    vendor_id       BIGINT NULL REFERENCES vendors(id) ON DELETE SET NULL,
    production_order_id BIGINT NULL REFERENCES production_orders(id) ON DELETE SET NULL,
    lot_size        INTEGER NOT NULL,
    sample_size     INTEGER NOT NULL,
    accept_max      INTEGER NOT NULL,
    rejected_count  INTEGER NOT NULL DEFAULT 0,
    disposition     TEXT NOT NULL DEFAULT 'Pending',
    inspected_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    inspected_by    BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT inspections_disposition_valid CHECK (
        disposition IN ('Pending','Accepted','Rejected','Rework','Scrap')
    ),
    CONSTRAINT inspections_counts_nonneg CHECK (
        lot_size >= 0 AND sample_size >= 0 AND accept_max >= 0 AND rejected_count >= 0
    )
);
CREATE INDEX inspections_item_inspected_idx ON inspections (item_id, inspected_at DESC);

CREATE TABLE inspection_defects (
    id              BIGSERIAL PRIMARY KEY,
    inspection_id   BIGINT NOT NULL REFERENCES inspections(id) ON DELETE CASCADE,
    defect_code_id  BIGINT NOT NULL REFERENCES defect_codes(id) ON DELETE RESTRICT,
    count           INTEGER NOT NULL,
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT inspection_defects_count_pos CHECK (count > 0)
);

CREATE TABLE non_conformance_reports (
    id              BIGSERIAL PRIMARY KEY,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    plant_id        BIGINT NULL REFERENCES plants(id) ON DELETE SET NULL,
    vendor_id       BIGINT NULL REFERENCES vendors(id) ON DELETE SET NULL,
    production_order_id BIGINT NULL REFERENCES production_orders(id) ON DELETE SET NULL,
    window_start    DATE NOT NULL,
    window_end      DATE NOT NULL,
    rejection_rate_pct NUMERIC(8,4) NOT NULL,
    detail          JSONB NOT NULL DEFAULT '{}'::jsonb,
    status          TEXT NOT NULL DEFAULT 'Open',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    closed_at       TIMESTAMPTZ NULL,
    closed_by       BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT ncr_status_valid CHECK (status IN ('Open','InReview','Closed','Cancelled'))
);
CREATE INDEX ncr_item_idx ON non_conformance_reports (item_id);
CREATE INDEX ncr_status_idx ON non_conformance_reports (status);

UPDATE schema_version
   SET description = 'phase-8 production + quality', applied_at = NOW()
 WHERE id = 1;
