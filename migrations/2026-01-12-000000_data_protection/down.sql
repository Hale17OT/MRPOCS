-- Reverse Phase 12: drop the personnel_secrets table and the columns added
-- to ar_invoices / production_orders / vendor_items, plus the audit
-- backstop trigger.

DO $$
DECLARE
    t TEXT;
BEGIN
    FOR t IN
        SELECT c.table_name
          FROM information_schema.tables c
         WHERE c.table_schema = 'public'
           AND c.table_type   = 'BASE TABLE'
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS audit_backstop_%I ON %I', t, t);
    END LOOP;
END $$;
DROP FUNCTION IF EXISTS audit_log_backstop();

ALTER TABLE vendor_items
    DROP CONSTRAINT IF EXISTS vendor_items_negotiated_envelope_consistent;
ALTER TABLE vendor_items
    DROP COLUMN IF EXISTS negotiated_price_key_version,
    DROP COLUMN IF EXISTS negotiated_price_wrap_nonce,
    DROP COLUMN IF EXISTS negotiated_price_wrapped_dek,
    DROP COLUMN IF EXISTS negotiated_price_payload_nonce,
    DROP COLUMN IF EXISTS negotiated_price_ciphertext;

ALTER TABLE production_orders
    DROP COLUMN IF EXISTS cancelled_at,
    DROP COLUMN IF EXISTS cancel_reason;

DROP INDEX IF EXISTS ar_invoices_source_doc_unique;
ALTER TABLE ar_invoices
    DROP COLUMN IF EXISTS source_doc_type,
    DROP COLUMN IF EXISTS source_doc_id,
    DROP COLUMN IF EXISTS cancelled_at,
    DROP COLUMN IF EXISTS cancel_reason;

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
            'DROP CONSTRAINT IF EXISTS %I, '
            'DROP COLUMN IF EXISTS seal_key_version, '
            'DROP COLUMN IF EXISTS seal_wrap_nonce, '
            'DROP COLUMN IF EXISTS seal_wrapped_dek, '
            'DROP COLUMN IF EXISTS seal_payload_nonce, '
            'DROP COLUMN IF EXISTS seal_ciphertext',
            t,
            format('%s_seal_envelope_consistent', t)
        );
    END LOOP;
END
$body$;

DROP INDEX IF EXISTS personnel_secrets_user_idx;
DROP TABLE IF EXISTS personnel_secrets;
