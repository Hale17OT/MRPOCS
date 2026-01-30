-- Phase 9: finance — GL accounts, journal vouchers, AR/AP, cost rollups, variances.

CREATE TABLE gl_accounts (
    id              BIGSERIAL PRIMARY KEY,
    code            TEXT NOT NULL,
    name            TEXT NOT NULL,
    account_type    TEXT NOT NULL,
    normal_balance  TEXT NOT NULL,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    is_system_managed BOOLEAN NOT NULL DEFAULT TRUE,
    description     TEXT NOT NULL DEFAULT '',
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CONSTRAINT gl_accounts_type_valid CHECK (
        account_type IN ('Asset','Liability','Equity','Revenue','Expense','COGS','Clearing')
    ),
    CONSTRAINT gl_accounts_normal_valid CHECK (normal_balance IN ('Debit','Credit'))
);
CREATE UNIQUE INDEX gl_accounts_code_unique ON gl_accounts (code);

CREATE TABLE journal_vouchers (
    id              BIGSERIAL PRIMARY KEY,
    voucher_number  TEXT NOT NULL,
    voucher_date    DATE NOT NULL,
    description     TEXT NOT NULL DEFAULT '',
    source_doc_type TEXT NOT NULL,
    source_doc_id   BIGINT NOT NULL,
    status          TEXT NOT NULL DEFAULT 'Posted',
    posted_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    posted_by       BIGINT NULL REFERENCES users(id) ON DELETE SET NULL,
    reversed_at     TIMESTAMPTZ NULL,
    CONSTRAINT journal_vouchers_status_valid CHECK (status IN ('Posted','Reversed'))
);
CREATE UNIQUE INDEX journal_vouchers_number_unique ON journal_vouchers (voucher_number);
CREATE INDEX journal_vouchers_source_idx
    ON journal_vouchers (source_doc_type, source_doc_id);

CREATE TABLE journal_voucher_lines (
    id              BIGSERIAL PRIMARY KEY,
    voucher_id      BIGINT NOT NULL REFERENCES journal_vouchers(id) ON DELETE CASCADE,
    line_number     INTEGER NOT NULL,
    account_id      BIGINT NOT NULL REFERENCES gl_accounts(id) ON DELETE RESTRICT,
    debit           NUMERIC(18,2) NOT NULL DEFAULT 0,
    credit          NUMERIC(18,2) NOT NULL DEFAULT 0,
    memo            TEXT NOT NULL DEFAULT '',
    CONSTRAINT jvl_debit_credit_nonneg CHECK (debit >= 0 AND credit >= 0),
    CONSTRAINT jvl_debit_xor_credit
        CHECK ((debit > 0 AND credit = 0) OR (credit > 0 AND debit = 0))
);
CREATE INDEX jvl_voucher_idx ON journal_voucher_lines (voucher_id);
CREATE INDEX jvl_account_idx ON journal_voucher_lines (account_id);

CREATE TABLE ap_invoices (
    id              BIGSERIAL PRIMARY KEY,
    invoice_id      BIGINT NOT NULL REFERENCES vendor_invoices(id) ON DELETE RESTRICT,
    vendor_id       BIGINT NOT NULL REFERENCES vendors(id) ON DELETE RESTRICT,
    amount          NUMERIC(18,2) NOT NULL,
    due_date        DATE NOT NULL,
    posted_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    voucher_id      BIGINT NULL REFERENCES journal_vouchers(id) ON DELETE SET NULL,
    status          TEXT NOT NULL DEFAULT 'Open',
    CONSTRAINT ap_invoices_status_valid CHECK (status IN ('Open','Paid','Cancelled'))
);
CREATE INDEX ap_invoices_vendor_idx ON ap_invoices (vendor_id);

CREATE TABLE ar_invoices (
    id              BIGSERIAL PRIMARY KEY,
    customer_label  TEXT NOT NULL,
    amount          NUMERIC(18,2) NOT NULL,
    due_date        DATE NOT NULL,
    posted_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    voucher_id      BIGINT NULL REFERENCES journal_vouchers(id) ON DELETE SET NULL,
    status          TEXT NOT NULL DEFAULT 'Open',
    notes           TEXT NOT NULL DEFAULT '',
    CONSTRAINT ar_invoices_status_valid CHECK (status IN ('Open','Paid','Cancelled'))
);

CREATE TABLE cost_rollups (
    id              BIGSERIAL PRIMARY KEY,
    item_id         BIGINT NOT NULL REFERENCES items(id) ON DELETE RESTRICT,
    rollup_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    material_cost   NUMERIC(18,4) NOT NULL,
    labour_cost     NUMERIC(18,4) NOT NULL,
    overhead_cost   NUMERIC(18,4) NOT NULL,
    total_cost      NUMERIC(18,4) NOT NULL,
    bom_id          BIGINT NULL REFERENCES boms(id) ON DELETE SET NULL,
    routing_id      BIGINT NULL REFERENCES routings(id) ON DELETE SET NULL,
    detail          JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX cost_rollups_item_idx ON cost_rollups (item_id, rollup_at DESC);

CREATE TABLE variance_records (
    id              BIGSERIAL PRIMARY KEY,
    production_order_id BIGINT NOT NULL REFERENCES production_orders(id) ON DELETE RESTRICT,
    variance_kind   TEXT NOT NULL,
    standard_amount NUMERIC(18,2) NOT NULL,
    actual_amount   NUMERIC(18,2) NOT NULL,
    variance        NUMERIC(18,2) NOT NULL,
    posted_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    voucher_id      BIGINT NULL REFERENCES journal_vouchers(id) ON DELETE SET NULL,
    CONSTRAINT variance_records_kind_valid CHECK (variance_kind IN ('Material','Labour','Overhead'))
);
CREATE INDEX variance_records_po_idx ON variance_records (production_order_id);

UPDATE schema_version
   SET description = 'phase-9 finance', applied_at = NOW()
 WHERE id = 1;
