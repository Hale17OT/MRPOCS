-- Phase 6: MRP runs, results, exceptions, planned orders.

CREATE TABLE mrp_runs (
    id              BIGSERIAL PRIMARY KEY,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    horizon_days    INTEGER NOT NULL,
    initiated_by    BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    initiated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at    TIMESTAMPTZ NULL,
    status          TEXT NOT NULL DEFAULT 'Running',
    sku_count       INTEGER NOT NULL DEFAULT 0,
    exception_count INTEGER NOT NULL DEFAULT 0,
    planned_order_count INTEGER NOT NULL DEFAULT 0,
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT mrp_runs_status_valid CHECK (status IN ('Running', 'Completed', 'Failed'))
);
CREATE INDEX mrp_runs_plant_idx ON mrp_runs (plant_id);

CREATE TABLE mrp_demand_inputs (
    id              BIGSERIAL PRIMARY KEY,
    run_id          BIGINT NOT NULL REFERENCES mrp_runs(id) ON DELETE CASCADE,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    due_date        DATE NOT NULL,
    source          TEXT NOT NULL DEFAULT 'manual',
    parent_demand_id BIGINT NULL REFERENCES mrp_demand_inputs(id) ON DELETE CASCADE,
    CONSTRAINT mrp_demand_inputs_qty_pos CHECK (quantity > 0)
);
CREATE INDEX mrp_demand_inputs_run_idx ON mrp_demand_inputs (run_id);

CREATE TABLE mrp_results (
    id              BIGSERIAL PRIMARY KEY,
    run_id          BIGINT NOT NULL REFERENCES mrp_runs(id) ON DELETE CASCADE,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    gross_requirement NUMERIC(18,4) NOT NULL,
    on_hand         NUMERIC(18,4) NOT NULL,
    safety_stock    NUMERIC(18,4) NOT NULL,
    net_requirement NUMERIC(18,4) NOT NULL,
    planned_qty     NUMERIC(18,4) NOT NULL,
    required_by     DATE NOT NULL,
    lot_sizing      TEXT NOT NULL,
    explosion_depth INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX mrp_results_run_idx ON mrp_results (run_id);
CREATE INDEX mrp_results_item_idx ON mrp_results (item_id);

CREATE TABLE mrp_exceptions (
    id              BIGSERIAL PRIMARY KEY,
    run_id          BIGINT NOT NULL REFERENCES mrp_runs(id) ON DELETE CASCADE,
    item_id         BIGINT NULL REFERENCES items(id) ON DELETE SET NULL,
    classification  TEXT NOT NULL,
    detail          TEXT NOT NULL,
    CONSTRAINT mrp_exceptions_class_valid CHECK (
        classification IN ('PastDue','OrderTooSoon','OrderTooLate','InsufficientLeadTime','BomMissing','RoutingMissing','SafetyStockBreach')
    )
);
CREATE INDEX mrp_exceptions_run_idx ON mrp_exceptions (run_id);

CREATE TABLE planned_production_orders (
    id              BIGSERIAL PRIMARY KEY,
    run_id          BIGINT NOT NULL REFERENCES mrp_runs(id) ON DELETE CASCADE,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    required_by     DATE NOT NULL,
    start_by        DATE NOT NULL,
    status          TEXT NOT NULL DEFAULT 'Planned',
    released_at     TIMESTAMPTZ NULL,
    released_by     BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT ppo_status_valid CHECK (status IN ('Planned','Released','Cancelled'))
);
CREATE INDEX planned_production_orders_run_idx ON planned_production_orders (run_id);

CREATE TABLE planned_purchase_requisitions (
    id              BIGSERIAL PRIMARY KEY,
    run_id          BIGINT NOT NULL REFERENCES mrp_runs(id) ON DELETE CASCADE,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    quantity        NUMERIC(18,4) NOT NULL,
    required_by     DATE NOT NULL,
    order_by        DATE NOT NULL,
    preferred_vendor_id BIGINT NULL REFERENCES vendors(id) ON DELETE SET NULL,
    status          TEXT NOT NULL DEFAULT 'Planned',
    released_at     TIMESTAMPTZ NULL,
    released_by     BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT ppr_status_valid CHECK (status IN ('Planned','Released','Cancelled'))
);
CREATE INDEX planned_purchase_requisitions_run_idx ON planned_purchase_requisitions (run_id);

UPDATE schema_version
   SET description = 'phase-6 mrp engine', applied_at = NOW()
 WHERE id = 1;
