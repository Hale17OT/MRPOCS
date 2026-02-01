-- Phase 10: reporting + notifications.

CREATE TABLE notifications (
    id              BIGSERIAL PRIMARY KEY,
    user_id         BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind            TEXT NOT NULL,
    subject         TEXT NOT NULL,
    body            TEXT NOT NULL DEFAULT '',
    data            JSONB NOT NULL DEFAULT '{}'::jsonb,
    severity        TEXT NOT NULL DEFAULT 'info',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    read_at         TIMESTAMPTZ NULL,
    CONSTRAINT notifications_severity_valid CHECK (severity IN ('info','warning','error')),
    CONSTRAINT notifications_kind_valid CHECK (
        kind IN ('approval_pending','stockout_warning','mrp_exception','quality_hold','generic')
    )
);
CREATE INDEX notifications_user_unread_idx
    ON notifications (user_id, created_at DESC)
    WHERE read_at IS NULL;

CREATE TABLE notification_templates (
    id              BIGSERIAL PRIMARY KEY,
    code            TEXT NOT NULL,
    subject_template TEXT NOT NULL,
    body_template   TEXT NOT NULL,
    severity        TEXT NOT NULL DEFAULT 'info',
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT notification_templates_severity_valid CHECK (severity IN ('info','warning','error'))
);
CREATE UNIQUE INDEX notification_templates_code_unique ON notification_templates (code);

CREATE TABLE report_executions (
    id              BIGSERIAL PRIMARY KEY,
    report_code     TEXT NOT NULL,
    parameters      JSONB NOT NULL DEFAULT '{}'::jsonb,
    requested_by    BIGINT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    requested_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    completed_at    TIMESTAMPTZ NULL,
    row_count       INTEGER NULL,
    status          TEXT NOT NULL DEFAULT 'Completed',
    CONSTRAINT report_executions_status_valid CHECK (status IN ('Completed','Failed'))
);
CREATE INDEX report_executions_report_idx ON report_executions (report_code, requested_at DESC);

UPDATE schema_version
   SET description = 'phase-10 reporting + notifications', applied_at = NOW()
 WHERE id = 1;
