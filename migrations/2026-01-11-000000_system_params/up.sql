-- Phase 11: system parameters with typed values.
--
-- Values are stored as JSONB to support int/decimal/string/bool/json without
-- separate columns. The `value_type` column lets the API enforce typing on
-- read/write.

CREATE TABLE system_parameters (
    id              BIGSERIAL PRIMARY KEY,
    code            TEXT NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    value_type      TEXT NOT NULL,
    value           JSONB NOT NULL,
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_by      BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    version         BIGINT NOT NULL DEFAULT 1,
    CONSTRAINT system_parameters_type_valid CHECK (
        value_type IN ('integer','decimal','string','boolean','json')
    )
);
CREATE UNIQUE INDEX system_parameters_code_unique ON system_parameters (code);

UPDATE schema_version
   SET description = 'phase-11 system parameters', applied_at = NOW()
 WHERE id = 1;
