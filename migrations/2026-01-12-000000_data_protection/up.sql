-- Phase 12: encryption-at-rest enforcement for sensitive personnel and cost
-- fields, plus AR auto-posting traceability.
--
-- Design notes
-- ------------
-- The Phase 2 user schema reserved `encrypted_payload`, `encrypted_nonce`,
-- and `key_version` columns but never populated them. Envelope encryption
-- per `mrp_crypto::SealedPayload` carries FOUR pieces of state per record:
-- the wrap nonce, the wrapped DEK, the payload nonce, and the payload
-- ciphertext. The original two-column layout was therefore incomplete.
--
-- Rather than rewrite the existing `users` row, this migration adds a
-- side-table `personnel_secrets` that stores the full sealed envelope for
-- each user. Every authenticated PII read goes through the application
-- decrypt path; persisted rows are unreadable without the KEK.
--
-- Backwards compatibility
-- -----------------------
-- The legacy columns on `users` stay in place and the existing CHECK
-- constraint continues to hold (NULL on those columns is acceptable for
-- users created before the new code path landed). Cold restore from a
-- pre-Phase-12 dump leaves `personnel_secrets` empty; the application
-- falls back to the plaintext `full_name` for compatibility, while every
-- newly created/updated user gets a sealed row written.

CREATE TABLE personnel_secrets (
    id              BIGSERIAL PRIMARY KEY,
    user_id         BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    key_version     INTEGER NOT NULL,
    wrap_nonce      BYTEA NOT NULL,
    wrapped_dek     BYTEA NOT NULL,
    payload_nonce   BYTEA NOT NULL,
    ciphertext      BYTEA NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT personnel_secrets_user_unique UNIQUE (user_id),
    CONSTRAINT personnel_secrets_nonce_length CHECK (
        octet_length(wrap_nonce) = 12 AND octet_length(payload_nonce) = 12
    ),
    CONSTRAINT personnel_secrets_dek_length CHECK (
        octet_length(wrapped_dek) >= 16
    ),
    CONSTRAINT personnel_secrets_key_version_positive CHECK (key_version > 0)
);

CREATE INDEX personnel_secrets_user_idx ON personnel_secrets (user_id);

-- AR invoice traceability: source document linkage like AP. The Phase 9
-- ar_invoices table did not carry source_doc_type / source_doc_id, so
-- automation could not record the originating business event. Add them
-- nullable for backwards compatibility, plus an idempotency key so
-- repeated trigger events do not double-post.
ALTER TABLE ar_invoices
    ADD COLUMN source_doc_type TEXT NULL,
    ADD COLUMN source_doc_id   BIGINT NULL,
    ADD COLUMN cancelled_at    TIMESTAMPTZ NULL,
    ADD COLUMN cancel_reason   TEXT NULL;

CREATE UNIQUE INDEX ar_invoices_source_doc_unique
    ON ar_invoices (source_doc_type, source_doc_id)
    WHERE source_doc_type IS NOT NULL AND source_doc_id IS NOT NULL;

-- Auto-cancellation audit fields on production_orders. Reason is captured
-- inline so audit_log + a record-level reason can both be reviewed.
ALTER TABLE production_orders
    ADD COLUMN cancelled_at    TIMESTAMPTZ NULL,
    ADD COLUMN cancel_reason   TEXT NULL;

-- ---------------------------------------------------------------------------
-- Inline tamper-evidence envelopes on every finance row.
-- ---------------------------------------------------------------------------
-- The plaintext NUMERIC amount columns on `journal_voucher_lines`,
-- `ap_invoices`, `ar_invoices`, `variance_records`, and `cost_rollups`
-- cannot themselves be encrypted: the costing, variance, and reporting
-- engines rely on Postgres SUM/avg over those columns. The row instead
-- carries its own envelope: five `seal_*` columns hold an AES-256-GCM
-- ciphertext of the JSON-encoded amount payload under a per-record DEK,
-- with the DEK wrapped by the master KEK.
--
-- Application writers populate the envelope IN THE SAME INSERT as the
-- plaintext column. A CHECK constraint enforces that the envelope is
-- either fully populated or fully NULL (the latter only for rows
-- written by pre-Phase-12 code paths and migrated forward separately).
-- A read-side verifier (`mrp_api::finance::verify_amount_seal`)
-- re-seals the plaintext and compares against the envelope: any
-- mismatch is treated as tampering and the read is refused.

DO $body$
DECLARE
    t TEXT;
BEGIN
    FOR t IN SELECT unnest(ARRAY[
        'journal_voucher_lines',
        'ap_invoices',
        'ar_invoices',
        'cost_rollups',
        'variance_records'
    ])
    LOOP
        EXECUTE format(
            'ALTER TABLE %I '
            'ADD COLUMN seal_key_version    INTEGER NULL, '
            'ADD COLUMN seal_wrap_nonce     BYTEA NULL, '
            'ADD COLUMN seal_wrapped_dek    BYTEA NULL, '
            'ADD COLUMN seal_payload_nonce  BYTEA NULL, '
            'ADD COLUMN seal_ciphertext     BYTEA NULL, '
            'ADD CONSTRAINT %I CHECK ('
                '(seal_key_version IS NULL '
                  'AND seal_wrap_nonce IS NULL '
                  'AND seal_wrapped_dek IS NULL '
                  'AND seal_payload_nonce IS NULL '
                  'AND seal_ciphertext IS NULL) '
              'OR '
                '(seal_key_version IS NOT NULL '
                  'AND octet_length(seal_wrap_nonce) = 12 '
                  'AND octet_length(seal_payload_nonce) = 12 '
                  'AND octet_length(seal_wrapped_dek) >= 16 '
                  'AND octet_length(seal_ciphertext) >= 16 '
                  'AND seal_key_version > 0)'
            ')',
            t,
            format('%s_seal_envelope_consistent', t)
        );
    END LOOP;
END
$body$;

-- ---------------------------------------------------------------------------
-- Encrypted cost-sensitive negotiated price column on vendor_items.
-- ---------------------------------------------------------------------------
-- The plaintext `unit_price` column is still used by costing math so it
-- cannot itself be encrypted without breaking aggregations. The
-- `negotiated_price_*` columns hold an additional sealed price string for
-- contractually private vendor terms (e.g. tiered pricing not exposed in
-- list endpoints). Application code reads/writes them only with explicit
-- finance authorisation.
ALTER TABLE vendor_items
    ADD COLUMN negotiated_price_key_version INTEGER NULL,
    ADD COLUMN negotiated_price_wrap_nonce  BYTEA NULL,
    ADD COLUMN negotiated_price_wrapped_dek BYTEA NULL,
    ADD COLUMN negotiated_price_payload_nonce BYTEA NULL,
    ADD COLUMN negotiated_price_ciphertext BYTEA NULL,
    ADD CONSTRAINT vendor_items_negotiated_envelope_consistent CHECK (
        (negotiated_price_key_version IS NULL
            AND negotiated_price_wrap_nonce IS NULL
            AND negotiated_price_wrapped_dek IS NULL
            AND negotiated_price_payload_nonce IS NULL
            AND negotiated_price_ciphertext IS NULL)
     OR (negotiated_price_key_version IS NOT NULL
            AND negotiated_price_wrap_nonce IS NOT NULL
            AND negotiated_price_wrapped_dek IS NOT NULL
            AND negotiated_price_payload_nonce IS NOT NULL
            AND negotiated_price_ciphertext IS NOT NULL)
    );

-- ---------------------------------------------------------------------------
-- DB-level audit backstop.
-- ---------------------------------------------------------------------------
-- Application code is expected to call `mrp_storage::repos::audit::record`
-- for every mutating operation. That covers the vast majority of paths;
-- the trigger below is a defense-in-depth backstop so even ad-hoc SQL
-- (operator queries, future workflows, etc.) leaves an audit trail for
-- the most security-relevant tables. The trigger never blocks the
-- mutation: it writes a best-effort row with `actor_user_id = NULL` and
-- `actor_label = 'db.trigger'` when no application-supplied context
-- exists.
--
-- The application is still responsible for filling in actor + before/
-- after payloads in the rich form. This trigger only guarantees that
-- *some* row exists.

CREATE OR REPLACE FUNCTION audit_log_backstop() RETURNS TRIGGER AS $$
DECLARE
    action_label TEXT;
    pk_value TEXT;
BEGIN
    IF TG_OP = 'INSERT' THEN
        action_label := 'insert';
        pk_value := COALESCE((row_to_json(NEW)->>'id'), '');
    ELSIF TG_OP = 'UPDATE' THEN
        action_label := 'update';
        pk_value := COALESCE((row_to_json(NEW)->>'id'), '');
    ELSIF TG_OP = 'DELETE' THEN
        action_label := 'delete';
        pk_value := COALESCE((row_to_json(OLD)->>'id'), '');
    ELSE
        RETURN COALESCE(NEW, OLD);
    END IF;

    -- Bail out for empty pk values (defensive — every monitored table
    -- exposes an `id` column) to avoid spurious rows.
    IF pk_value <> '' THEN
        BEGIN
            INSERT INTO audit_log (
                actor_user_id, actor_label, table_name, record_pk, action,
                before_data, after_data, request_id, ip_address
            ) VALUES (
                NULL, 'db.trigger', TG_TABLE_NAME, pk_value, action_label,
                CASE WHEN TG_OP IN ('UPDATE','DELETE') THEN to_jsonb(OLD) ELSE NULL END,
                CASE WHEN TG_OP IN ('INSERT','UPDATE') THEN to_jsonb(NEW) ELSE NULL END,
                NULL, NULL
            );
        EXCEPTION WHEN OTHERS THEN
            -- Audit must not block business operations. Log via NOTICE
            -- and continue.
            RAISE NOTICE 'audit_log_backstop failed: %', SQLERRM;
        END;
    END IF;
    RETURN COALESCE(NEW, OLD);
END;
$$ LANGUAGE plpgsql;

-- Apply the backstop universally: every user table in `public` (except
-- the audit log itself, schema-version markers, and seed-state) gets a
-- trigger. The list is data-driven from information_schema rather than
-- hard-coded so future tables introduced by later migrations inherit the
-- backstop automatically. Tables WITHOUT an `id` column are skipped
-- because the trigger function reads `id` via `row_to_json`; manually
-- adding such a table would need a bespoke trigger.
DO $$
DECLARE
    t TEXT;
BEGIN
    FOR t IN
        SELECT c.table_name
          FROM information_schema.tables c
         WHERE c.table_schema = 'public'
           AND c.table_type   = 'BASE TABLE'
           AND c.table_name NOT IN (
               'audit_log',
               'schema_version',
               'seed_state',
               '__diesel_schema_migrations'
           )
           AND EXISTS (
               SELECT 1
                 FROM information_schema.columns col
                WHERE col.table_schema = c.table_schema
                  AND col.table_name   = c.table_name
                  AND col.column_name  = 'id'
           )
    LOOP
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
   SET description = 'phase-12 data-protection: personnel envelope encryption + AR traceability + auto-cancel audit + audit-backstop triggers',
       applied_at = NOW()
 WHERE id = 1;
