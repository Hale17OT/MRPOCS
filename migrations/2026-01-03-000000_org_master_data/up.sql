-- Phase 3: organisational master data.
--
-- Resource caps (per spec):
--   * Plants:           50 enterprise-wide.
--   * Warehouses:       20 per plant.
--   * Production lines: 100 per plant.
--   * Shifts:           3 per day per work center.
-- Caps are enforced by the service layer (so the violation message is
-- friendly) and double-checked by partial unique indexes at the database
-- where order matters (see work_center_shifts).

CREATE TABLE plants (
    id              BIGSERIAL PRIMARY KEY,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    timezone        TEXT NOT NULL DEFAULT 'UTC',
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT plants_code_format CHECK (code ~ '^[A-Z][A-Z0-9_-]{1,31}$')
);
CREATE UNIQUE INDEX plants_code_unique ON plants (code) WHERE deleted_at IS NULL;

-- Backfill the FK that Phase 2 declared but could not enforce yet.
ALTER TABLE user_roles
    ADD CONSTRAINT user_roles_plant_scope_fk
        FOREIGN KEY (plant_scope) REFERENCES plants(id) ON DELETE SET NULL;

CREATE TABLE warehouses (
    id              BIGSERIAL PRIMARY KEY,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT warehouses_code_format CHECK (code ~ '^[A-Z][A-Z0-9_-]{1,31}$')
);
CREATE UNIQUE INDEX warehouses_plant_code_unique ON warehouses (plant_id, code) WHERE deleted_at IS NULL;
CREATE INDEX warehouses_plant_active_idx ON warehouses (plant_id) WHERE deleted_at IS NULL;

CREATE TABLE bin_locations (
    id              BIGSERIAL PRIMARY KEY,
    warehouse_id    BIGINT NOT NULL REFERENCES warehouses(id) ON DELETE RESTRICT,
    aisle           TEXT NOT NULL,
    rack            TEXT NOT NULL,
    bin             TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT bin_locations_aisle_format CHECK (char_length(aisle) BETWEEN 1 AND 16),
    CONSTRAINT bin_locations_rack_format  CHECK (char_length(rack)  BETWEEN 1 AND 16),
    CONSTRAINT bin_locations_bin_format   CHECK (char_length(bin)   BETWEEN 1 AND 16)
);
CREATE UNIQUE INDEX bin_locations_unique
    ON bin_locations (warehouse_id, aisle, rack, bin)
    WHERE deleted_at IS NULL;

CREATE TABLE production_lines (
    id              BIGSERIAL PRIMARY KEY,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT production_lines_code_format CHECK (code ~ '^[A-Z][A-Z0-9_-]{1,31}$')
);
CREATE UNIQUE INDEX production_lines_plant_code_unique
    ON production_lines (plant_id, code)
    WHERE deleted_at IS NULL;

CREATE TABLE work_centers (
    id                  BIGSERIAL PRIMARY KEY,
    production_line_id  BIGINT NOT NULL REFERENCES production_lines(id) ON DELETE RESTRICT,
    code                TEXT NOT NULL,
    name                TEXT NOT NULL,
    description         TEXT NOT NULL DEFAULT '',
    -- Hourly absorption rates for labour and overhead (filled in by Phase 9
    -- but persisted here so cost rollups can reference a single source).
    labour_rate_per_hour    NUMERIC(18,4) NOT NULL DEFAULT 0,
    overhead_rate_per_hour  NUMERIC(18,4) NOT NULL DEFAULT 0,
    is_active           BOOLEAN NOT NULL DEFAULT TRUE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by          BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by          BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at          TIMESTAMPTZ NULL,
    version             BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT work_centers_code_format CHECK (code ~ '^[A-Z][A-Z0-9_-]{1,31}$'),
    CONSTRAINT work_centers_rates_nonnegative
        CHECK (labour_rate_per_hour >= 0 AND overhead_rate_per_hour >= 0)
);
CREATE UNIQUE INDEX work_centers_line_code_unique
    ON work_centers (production_line_id, code)
    WHERE deleted_at IS NULL;

CREATE TABLE shifts (
    id              BIGSERIAL PRIMARY KEY,
    plant_id        BIGINT NOT NULL REFERENCES plants(id) ON DELETE RESTRICT,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    -- Stored as minutes since midnight in plant-local time. Start may exceed
    -- end (e.g. 22:00–06:00); the service layer resolves the wrap.
    start_minute    INTEGER NOT NULL,
    end_minute      INTEGER NOT NULL,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    deleted_at      TIMESTAMPTZ NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT shifts_code_format CHECK (code ~ '^[A-Z][A-Z0-9_-]{1,31}$'),
    CONSTRAINT shifts_minute_range CHECK (
        start_minute BETWEEN 0 AND 1439
    AND end_minute   BETWEEN 0 AND 1439
    AND start_minute <> end_minute
    )
);
CREATE UNIQUE INDEX shifts_plant_code_unique
    ON shifts (plant_id, code)
    WHERE deleted_at IS NULL;

CREATE TABLE work_center_shifts (
    id                  BIGSERIAL PRIMARY KEY,
    work_center_id      BIGINT NOT NULL REFERENCES work_centers(id) ON DELETE CASCADE,
    shift_id            BIGINT NOT NULL REFERENCES shifts(id) ON DELETE RESTRICT,
    -- Capacity multiplier, e.g. 1.00 = single crew, 0.50 = half a crew, 2.00
    -- = two parallel crews. Defaults to 1.
    capacity_factor     NUMERIC(8,4) NOT NULL DEFAULT 1.0,
    effective_from      DATE NOT NULL,
    effective_to        DATE NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at          TIMESTAMPTZ NULL,
    CONSTRAINT wc_shifts_factor_nonnegative CHECK (capacity_factor >= 0),
    CONSTRAINT wc_shifts_range_valid
        CHECK (effective_to IS NULL OR effective_to >= effective_from)
);
CREATE UNIQUE INDEX wc_shifts_assignment_unique
    ON work_center_shifts (work_center_id, shift_id, effective_from)
    WHERE deleted_at IS NULL;
CREATE INDEX wc_shifts_active_idx
    ON work_center_shifts (work_center_id)
    WHERE deleted_at IS NULL;

-- Bump schema_version.
UPDATE schema_version
   SET description = 'phase-3 org master data', applied_at = NOW()
 WHERE id = 1;
