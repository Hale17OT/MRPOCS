-- Phase 1 foundation: extensions, audit log, schema version marker, seed gate.
-- Every later phase appends its own migration; this one is the root of all of them.

CREATE EXTENSION IF NOT EXISTS pgcrypto;
CREATE EXTENSION IF NOT EXISTS btree_gist;

-- Schema version marker. Inserted once during this migration; not modified
-- afterwards. Used by /readyz to advertise the deployed schema baseline.
CREATE TABLE schema_version (
    id              SMALLINT PRIMARY KEY DEFAULT 1,
    applied_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    description     TEXT NOT NULL,
    CONSTRAINT schema_version_singleton CHECK (id = 1)
);

INSERT INTO schema_version (id, description)
VALUES (1, 'phase-1 foundation: extensions, audit log, seed gate');

-- Idempotency gate for the entrypoint seeder. The seed routine writes one
-- row here when it finishes; subsequent boots see the row and skip.
CREATE TABLE seed_state (
    id              SMALLINT PRIMARY KEY DEFAULT 1,
    seeded_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    seed_version    INTEGER NOT NULL,
    CONSTRAINT seed_state_singleton CHECK (id = 1)
);

-- Generic audit log. Every domain table gets a service-emitted audit row
-- on insert/update/delete. The structure is intentionally generic so that
-- the same writer serves all tables.
CREATE TABLE audit_log (
    id              BIGSERIAL PRIMARY KEY,
    occurred_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    actor_user_id   BIGINT NULL,
    actor_label     TEXT NULL,
    table_name      TEXT NOT NULL,
    record_pk       TEXT NOT NULL,
    action          TEXT NOT NULL CHECK (action IN ('insert','update','delete','restore','login','logout','failed_login','lockout','release','approve','reject','post','reverse')),
    before_data     JSONB NULL,
    after_data      JSONB NULL,
    request_id      TEXT NULL,
    ip_address      TEXT NULL
);

CREATE INDEX audit_log_occurred_at_brin ON audit_log USING BRIN (occurred_at);
CREATE INDEX audit_log_table_record_idx ON audit_log (table_name, record_pk);
CREATE INDEX audit_log_actor_idx ON audit_log (actor_user_id) WHERE actor_user_id IS NOT NULL;
