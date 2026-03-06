// Hand-maintained Diesel schema. We intentionally do not run `diesel
// print-schema` because the diesel CLI is not present in the build image;
// any column change is a deliberate edit that travels with its migration.

diesel::table! {
    audit_log (id) {
        id -> Int8,
        occurred_at -> Timestamptz,
        actor_user_id -> Nullable<Int8>,
        actor_label -> Nullable<Text>,
        table_name -> Text,
        record_pk -> Text,
        action -> Text,
        before_data -> Nullable<Jsonb>,
        after_data -> Nullable<Jsonb>,
        request_id -> Nullable<Text>,
        ip_address -> Nullable<Text>,
    }
}

diesel::table! {
    schema_version (id) {
        id -> Int2,
        applied_at -> Timestamptz,
        description -> Text,
    }
}

diesel::table! {
    seed_state (id) {
        id -> Int2,
        seeded_at -> Timestamptz,
        seed_version -> Int4,
    }
}

diesel::table! {
    users (id) {
        id -> Int8,
        username -> Text,
        email -> Text,
        password_hash -> Text,
        full_name -> Text,
        encrypted_payload -> Nullable<Bytea>,
        encrypted_nonce -> Nullable<Bytea>,
        key_version -> Nullable<Int4>,
        is_active -> Bool,
        last_login_at -> Nullable<Timestamptz>,
        failed_attempts -> Int4,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    roles (id) {
        id -> Int8,
        code -> Text,
        name -> Text,
        description -> Text,
        is_system_managed -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    role_permissions (role_id, permission) {
        role_id -> Int8,
        permission -> Text,
        granted_at -> Timestamptz,
    }
}

diesel::table! {
    user_roles (id) {
        id -> Int8,
        user_id -> Int8,
        role_id -> Int8,
        plant_scope -> Nullable<Int8>,
        assigned_at -> Timestamptz,
        assigned_by -> Nullable<Int8>,
    }
}

diesel::table! {
    refresh_tokens (id) {
        id -> Int8,
        family_id -> Uuid,
        user_id -> Int8,
        token_hash -> Text,
        issued_at -> Timestamptz,
        expires_at -> Timestamptz,
        revoked_at -> Nullable<Timestamptz>,
        revoke_reason -> Nullable<Text>,
        replaced_by_id -> Nullable<Int8>,
        user_agent -> Nullable<Text>,
        ip_address -> Nullable<Text>,
    }
}

diesel::table! {
    login_attempts (id) {
        id -> Int8,
        username_attempted -> Text,
        user_id -> Nullable<Int8>,
        attempted_at -> Timestamptz,
        succeeded -> Bool,
        ip_address -> Nullable<Text>,
        user_agent -> Nullable<Text>,
        failure_reason -> Nullable<Text>,
    }
}

diesel::table! {
    account_lockouts (id) {
        id -> Int8,
        user_id -> Int8,
        locked_at -> Timestamptz,
        unlocks_at -> Timestamptz,
        released_at -> Nullable<Timestamptz>,
        released_by -> Nullable<Int8>,
        reason -> Text,
    }
}

diesel::table! {
    plants (id) {
        id -> Int8,
        code -> Text,
        name -> Text,
        description -> Text,
        timezone -> Text,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    warehouses (id) {
        id -> Int8,
        plant_id -> Int8,
        code -> Text,
        name -> Text,
        description -> Text,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    bin_locations (id) {
        id -> Int8,
        warehouse_id -> Int8,
        aisle -> Text,
        rack -> Text,
        bin -> Text,
        description -> Text,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    production_lines (id) {
        id -> Int8,
        plant_id -> Int8,
        code -> Text,
        name -> Text,
        description -> Text,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    work_centers (id) {
        id -> Int8,
        production_line_id -> Int8,
        code -> Text,
        name -> Text,
        description -> Text,
        labour_rate_per_hour -> Numeric,
        overhead_rate_per_hour -> Numeric,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    shifts (id) {
        id -> Int8,
        plant_id -> Int8,
        code -> Text,
        name -> Text,
        start_minute -> Int4,
        end_minute -> Int4,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    work_center_shifts (id) {
        id -> Int8,
        work_center_id -> Int8,
        shift_id -> Int8,
        capacity_factor -> Numeric,
        effective_from -> Date,
        effective_to -> Nullable<Date>,
        created_at -> Timestamptz,
        deleted_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    items (id) {
        id -> Int8,
        sku -> Text,
        name -> Text,
        description -> Text,
        kind -> Text,
        unit_of_measure -> Text,
        valuation_method -> Text,
        standard_cost -> Numeric,
        lead_time_days -> Int4,
        lot_sizing -> Text,
        fixed_order_qty -> Nullable<Numeric>,
        eoq_ordering_cost -> Nullable<Numeric>,
        eoq_holding_cost -> Nullable<Numeric>,
        safety_stock -> Numeric,
        abc_class -> Nullable<Text>,
        lot_tracked -> Bool,
        serial_tracked -> Bool,
        shelf_life_days -> Nullable<Int4>,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    vendors (id) {
        id -> Int8,
        code -> Text,
        name -> Text,
        contact_email -> Nullable<Text>,
        contact_phone -> Nullable<Text>,
        address_line1 -> Text,
        address_line2 -> Text,
        city -> Text,
        region -> Text,
        postal_code -> Text,
        country -> Text,
        payment_terms_days -> Int4,
        is_active -> Bool,
        qty_tolerance_pct -> Nullable<Numeric>,
        price_tolerance_pct -> Nullable<Numeric>,
        recv_tolerance_days -> Nullable<Int4>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
    }
}

diesel::table! {
    vendor_items (id) {
        id -> Int8,
        vendor_id -> Int8,
        item_id -> Int8,
        vendor_sku -> Text,
        unit_price -> Numeric,
        lead_time_days -> Int4,
        min_order_qty -> Numeric,
        currency -> Text,
        is_preferred -> Bool,
        is_active -> Bool,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        deleted_at -> Nullable<Timestamptz>,
        version -> Int8,
        negotiated_price_key_version -> Nullable<Int4>,
        negotiated_price_wrap_nonce -> Nullable<Bytea>,
        negotiated_price_wrapped_dek -> Nullable<Bytea>,
        negotiated_price_payload_nonce -> Nullable<Bytea>,
        negotiated_price_ciphertext -> Nullable<Bytea>,
    }
}

diesel::table! {
    vendor_import_batches (id) {
        id -> Int8,
        vendor_id -> Int8,
        submitted_by -> Nullable<Int8>,
        submitted_at -> Timestamptz,
        completed_at -> Nullable<Timestamptz>,
        rows_total -> Int4,
        rows_accepted -> Int4,
        rows_rejected -> Int4,
        status -> Text,
        errors -> Jsonb,
    }
}

diesel::table! {
    boms (id) {
        id -> Int8,
        parent_item_id -> Int8,
        version -> Text,
        status -> Text,
        effective_from -> Date,
        effective_to -> Date,
        description -> Text,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        approved_by -> Nullable<Int8>,
        approved_at -> Nullable<Timestamptz>,
        deleted_at -> Nullable<Timestamptz>,
        record_version -> Int8,
    }
}

diesel::table! {
    bom_components (id) {
        id -> Int8,
        bom_id -> Int8,
        child_item_id -> Int8,
        sequence -> Int4,
        quantity_per -> Numeric,
        scrap_pct -> Numeric,
        unit_of_measure -> Text,
        effective_from -> Date,
        effective_to -> Date,
        notes -> Text,
        deleted_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    routings (id) {
        id -> Int8,
        item_id -> Int8,
        version -> Text,
        status -> Text,
        effective_from -> Date,
        effective_to -> Date,
        description -> Text,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        approved_by -> Nullable<Int8>,
        approved_at -> Nullable<Timestamptz>,
        deleted_at -> Nullable<Timestamptz>,
        record_version -> Int8,
    }
}

diesel::table! {
    routing_operations (id) {
        id -> Int8,
        routing_id -> Int8,
        sequence -> Int4,
        work_center_id -> Int8,
        description -> Text,
        setup_minutes -> Numeric,
        run_minutes_per_unit -> Numeric,
        deleted_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    inventory_lots (id) {
        id -> Int8,
        item_id -> Int8,
        lot_number -> Text,
        vendor_id -> Nullable<Int8>,
        received_at -> Timestamptz,
        expiry_date -> Nullable<Date>,
        notes -> Text,
        deleted_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    inventory_serials (id) {
        id -> Int8,
        item_id -> Int8,
        serial_number -> Text,
        lot_id -> Nullable<Int8>,
        status -> Text,
        received_at -> Timestamptz,
        notes -> Text,
        deleted_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    inventory_balances (id) {
        id -> Int8,
        item_id -> Int8,
        warehouse_id -> Int8,
        bin_location_id -> Nullable<Int8>,
        lot_id -> Nullable<Int8>,
        serial_id -> Nullable<Int8>,
        status -> Text,
        quantity -> Numeric,
        avg_unit_cost -> Numeric,
        last_movement_at -> Timestamptz,
        version -> Int8,
    }
}

diesel::table! {
    inventory_transactions (id) {
        id -> Int8,
        occurred_at -> Timestamptz,
        movement_kind -> Text,
        item_id -> Int8,
        warehouse_id -> Int8,
        bin_location_id -> Nullable<Int8>,
        lot_id -> Nullable<Int8>,
        serial_id -> Nullable<Int8>,
        status_before -> Nullable<Text>,
        status_after -> Text,
        quantity -> Numeric,
        unit_cost -> Numeric,
        source_doc_type -> Nullable<Text>,
        source_doc_id -> Nullable<Int8>,
        performed_by -> Nullable<Int8>,
        notes -> Text,
    }
}

diesel::table! {
    cost_layers (id) {
        id -> Int8,
        item_id -> Int8,
        warehouse_id -> Int8,
        layer_seq -> Int8,
        qty_received -> Numeric,
        qty_remaining -> Numeric,
        unit_cost -> Numeric,
        received_at -> Timestamptz,
        source_tx_id -> Nullable<Int8>,
    }
}

diesel::table! {
    cycle_count_plans (id) {
        id -> Int8,
        warehouse_id -> Int8,
        abc_class -> Text,
        scheduled_date -> Date,
        status -> Text,
        created_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        completed_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    cycle_count_lines (id) {
        id -> Int8,
        plan_id -> Int8,
        item_id -> Int8,
        warehouse_id -> Int8,
        expected_qty -> Numeric,
        counted_qty -> Nullable<Numeric>,
        variance -> Nullable<Numeric>,
        counted_at -> Nullable<Timestamptz>,
        counted_by -> Nullable<Int8>,
        posted_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    mrp_runs (id) {
        id -> Int8,
        plant_id -> Int8,
        horizon_days -> Int4,
        initiated_by -> Int8,
        initiated_at -> Timestamptz,
        completed_at -> Nullable<Timestamptz>,
        status -> Text,
        sku_count -> Int4,
        exception_count -> Int4,
        planned_order_count -> Int4,
        notes -> Text,
    }
}

diesel::table! {
    mrp_demand_inputs (id) {
        id -> Int8,
        run_id -> Int8,
        item_id -> Int8,
        quantity -> Numeric,
        due_date -> Date,
        source -> Text,
        parent_demand_id -> Nullable<Int8>,
    }
}

diesel::table! {
    mrp_results (id) {
        id -> Int8,
        run_id -> Int8,
        item_id -> Int8,
        gross_requirement -> Numeric,
        on_hand -> Numeric,
        safety_stock -> Numeric,
        net_requirement -> Numeric,
        planned_qty -> Numeric,
        required_by -> Date,
        lot_sizing -> Text,
        explosion_depth -> Int4,
    }
}

diesel::table! {
    mrp_exceptions (id) {
        id -> Int8,
        run_id -> Int8,
        item_id -> Nullable<Int8>,
        classification -> Text,
        detail -> Text,
    }
}

diesel::table! {
    planned_production_orders (id) {
        id -> Int8,
        run_id -> Int8,
        item_id -> Int8,
        quantity -> Numeric,
        required_by -> Date,
        start_by -> Date,
        status -> Text,
        released_at -> Nullable<Timestamptz>,
        released_by -> Nullable<Int8>,
    }
}

diesel::table! {
    planned_purchase_requisitions (id) {
        id -> Int8,
        run_id -> Int8,
        item_id -> Int8,
        quantity -> Numeric,
        required_by -> Date,
        order_by -> Date,
        preferred_vendor_id -> Nullable<Int8>,
        status -> Text,
        released_at -> Nullable<Timestamptz>,
        released_by -> Nullable<Int8>,
    }
}

diesel::table! {
    purchase_orders (id) {
        id -> Int8,
        po_number -> Text,
        vendor_id -> Int8,
        plant_id -> Int8,
        status -> Text,
        order_date -> Date,
        required_by -> Date,
        currency -> Text,
        notes -> Text,
        total_amount -> Numeric,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        updated_by -> Nullable<Int8>,
        approved_by -> Nullable<Int8>,
        approved_at -> Nullable<Timestamptz>,
        closed_at -> Nullable<Timestamptz>,
        record_version -> Int8,
    }
}

diesel::table! {
    purchase_order_lines (id) {
        id -> Int8,
        purchase_order_id -> Int8,
        line_number -> Int4,
        item_id -> Int8,
        quantity_ordered -> Numeric,
        quantity_received -> Numeric,
        quantity_invoiced -> Numeric,
        unit_price -> Numeric,
        line_total -> Numeric,
        expected_warehouse_id -> Nullable<Int8>,
        notes -> Text,
    }
}

diesel::table! {
    goods_receipts (id) {
        id -> Int8,
        receipt_number -> Text,
        purchase_order_id -> Int8,
        warehouse_id -> Int8,
        received_at -> Timestamptz,
        received_by -> Nullable<Int8>,
        status -> Text,
        notes -> Text,
    }
}

diesel::table! {
    goods_receipt_lines (id) {
        id -> Int8,
        receipt_id -> Int8,
        po_line_id -> Int8,
        quantity -> Numeric,
        lot_id -> Nullable<Int8>,
        unit_cost -> Numeric,
        bin_location_id -> Nullable<Int8>,
        inventory_tx_id -> Nullable<Int8>,
    }
}

diesel::table! {
    vendor_invoices (id) {
        id -> Int8,
        invoice_number -> Text,
        vendor_id -> Int8,
        purchase_order_id -> Int8,
        invoice_date -> Date,
        received_at -> Timestamptz,
        total_amount -> Numeric,
        currency -> Text,
        status -> Text,
        notes -> Text,
    }
}

diesel::table! {
    vendor_invoice_lines (id) {
        id -> Int8,
        invoice_id -> Int8,
        po_line_id -> Int8,
        quantity -> Numeric,
        unit_price -> Numeric,
        line_total -> Numeric,
    }
}

diesel::table! {
    three_way_match_results (id) {
        id -> Int8,
        invoice_id -> Int8,
        purchase_order_id -> Int8,
        matched_at -> Timestamptz,
        outcome -> Text,
        detail -> Jsonb,
    }
}

diesel::table! {
    production_orders (id) {
        id -> Int8,
        order_number -> Text,
        item_id -> Int8,
        plant_id -> Int8,
        warehouse_id -> Int8,
        quantity -> Numeric,
        quantity_completed -> Numeric,
        status -> Text,
        required_by -> Date,
        start_by -> Date,
        planned_order_id -> Nullable<Int8>,
        bom_id -> Nullable<Int8>,
        routing_id -> Nullable<Int8>,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        released_by -> Nullable<Int8>,
        released_at -> Nullable<Timestamptz>,
        completed_at -> Nullable<Timestamptz>,
        closed_at -> Nullable<Timestamptz>,
        notes -> Text,
        cancelled_at -> Nullable<Timestamptz>,
        cancel_reason -> Nullable<Text>,
    }
}

diesel::table! {
    production_order_operations (id) {
        id -> Int8,
        production_order_id -> Int8,
        sequence -> Int4,
        work_center_id -> Int8,
        setup_minutes -> Numeric,
        run_minutes_per_unit -> Numeric,
        actual_setup_minutes -> Numeric,
        actual_run_minutes -> Numeric,
        status -> Text,
    }
}

diesel::table! {
    material_issues (id) {
        id -> Int8,
        production_order_id -> Int8,
        item_id -> Int8,
        warehouse_id -> Int8,
        quantity -> Numeric,
        issued_at -> Timestamptz,
        issued_by -> Nullable<Int8>,
        inventory_tx_id -> Nullable<Int8>,
    }
}

diesel::table! {
    production_completions (id) {
        id -> Int8,
        production_order_id -> Int8,
        quantity -> Numeric,
        completed_at -> Timestamptz,
        completed_by -> Nullable<Int8>,
        inventory_tx_id -> Nullable<Int8>,
        notes -> Text,
    }
}

diesel::table! {
    defect_codes (id) {
        id -> Int8,
        code -> Text,
        description -> Text,
        severity -> Text,
        is_active -> Bool,
    }
}

diesel::table! {
    inspection_plans (id) {
        id -> Int8,
        code -> Text,
        name -> Text,
        item_id -> Nullable<Int8>,
        inspection_level -> Text,
        aql -> Numeric,
        is_active -> Bool,
        created_at -> Timestamptz,
        created_by -> Nullable<Int8>,
    }
}

diesel::table! {
    inspections (id) {
        id -> Int8,
        plan_id -> Int8,
        item_id -> Int8,
        plant_id -> Nullable<Int8>,
        lot_id -> Nullable<Int8>,
        vendor_id -> Nullable<Int8>,
        production_order_id -> Nullable<Int8>,
        lot_size -> Int4,
        sample_size -> Int4,
        accept_max -> Int4,
        rejected_count -> Int4,
        disposition -> Text,
        inspected_at -> Timestamptz,
        inspected_by -> Nullable<Int8>,
        notes -> Text,
    }
}

diesel::table! {
    inspection_defects (id) {
        id -> Int8,
        inspection_id -> Int8,
        defect_code_id -> Int8,
        count -> Int4,
        notes -> Text,
    }
}

diesel::table! {
    non_conformance_reports (id) {
        id -> Int8,
        item_id -> Int8,
        plant_id -> Nullable<Int8>,
        vendor_id -> Nullable<Int8>,
        production_order_id -> Nullable<Int8>,
        window_start -> Date,
        window_end -> Date,
        rejection_rate_pct -> Numeric,
        detail -> Jsonb,
        status -> Text,
        created_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        closed_at -> Nullable<Timestamptz>,
        closed_by -> Nullable<Int8>,
    }
}

diesel::table! {
    gl_accounts (id) {
        id -> Int8,
        code -> Text,
        name -> Text,
        account_type -> Text,
        normal_balance -> Text,
        is_active -> Bool,
        is_system_managed -> Bool,
        description -> Text,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    journal_vouchers (id) {
        id -> Int8,
        voucher_number -> Text,
        voucher_date -> Date,
        description -> Text,
        source_doc_type -> Text,
        source_doc_id -> Int8,
        status -> Text,
        posted_at -> Timestamptz,
        posted_by -> Nullable<Int8>,
        reversed_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    journal_voucher_lines (id) {
        id -> Int8,
        voucher_id -> Int8,
        line_number -> Int4,
        account_id -> Int8,
        debit -> Numeric,
        credit -> Numeric,
        memo -> Text,
        seal_key_version -> Nullable<Int4>,
        seal_wrap_nonce -> Nullable<Bytea>,
        seal_wrapped_dek -> Nullable<Bytea>,
        seal_payload_nonce -> Nullable<Bytea>,
        seal_ciphertext -> Nullable<Bytea>,
    }
}

diesel::table! {
    ap_invoices (id) {
        id -> Int8,
        invoice_id -> Int8,
        vendor_id -> Int8,
        amount -> Numeric,
        due_date -> Date,
        posted_at -> Timestamptz,
        voucher_id -> Nullable<Int8>,
        status -> Text,
        seal_key_version -> Nullable<Int4>,
        seal_wrap_nonce -> Nullable<Bytea>,
        seal_wrapped_dek -> Nullable<Bytea>,
        seal_payload_nonce -> Nullable<Bytea>,
        seal_ciphertext -> Nullable<Bytea>,
    }
}

diesel::table! {
    ar_invoices (id) {
        id -> Int8,
        customer_label -> Text,
        amount -> Numeric,
        due_date -> Date,
        posted_at -> Timestamptz,
        voucher_id -> Nullable<Int8>,
        status -> Text,
        notes -> Text,
        source_doc_type -> Nullable<Text>,
        source_doc_id -> Nullable<Int8>,
        cancelled_at -> Nullable<Timestamptz>,
        cancel_reason -> Nullable<Text>,
        seal_key_version -> Nullable<Int4>,
        seal_wrap_nonce -> Nullable<Bytea>,
        seal_wrapped_dek -> Nullable<Bytea>,
        seal_payload_nonce -> Nullable<Bytea>,
        seal_ciphertext -> Nullable<Bytea>,
    }
}

diesel::table! {
    cost_rollups (id) {
        id -> Int8,
        item_id -> Int8,
        rollup_at -> Timestamptz,
        material_cost -> Numeric,
        labour_cost -> Numeric,
        overhead_cost -> Numeric,
        total_cost -> Numeric,
        bom_id -> Nullable<Int8>,
        routing_id -> Nullable<Int8>,
        detail -> Jsonb,
        seal_key_version -> Nullable<Int4>,
        seal_wrap_nonce -> Nullable<Bytea>,
        seal_wrapped_dek -> Nullable<Bytea>,
        seal_payload_nonce -> Nullable<Bytea>,
        seal_ciphertext -> Nullable<Bytea>,
    }
}

diesel::table! {
    variance_records (id) {
        id -> Int8,
        production_order_id -> Int8,
        variance_kind -> Text,
        standard_amount -> Numeric,
        actual_amount -> Numeric,
        variance -> Numeric,
        posted_at -> Timestamptz,
        voucher_id -> Nullable<Int8>,
        seal_key_version -> Nullable<Int4>,
        seal_wrap_nonce -> Nullable<Bytea>,
        seal_wrapped_dek -> Nullable<Bytea>,
        seal_payload_nonce -> Nullable<Bytea>,
        seal_ciphertext -> Nullable<Bytea>,
    }
}

diesel::table! {
    notifications (id) {
        id -> Int8,
        user_id -> Int8,
        kind -> Text,
        subject -> Text,
        body -> Text,
        data -> Jsonb,
        severity -> Text,
        created_at -> Timestamptz,
        read_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    notification_templates (id) {
        id -> Int8,
        code -> Text,
        subject_template -> Text,
        body_template -> Text,
        severity -> Text,
        is_active -> Bool,
        created_at -> Timestamptz,
    }
}

diesel::table! {
    report_executions (id) {
        id -> Int8,
        report_code -> Text,
        parameters -> Jsonb,
        requested_by -> Int8,
        requested_at -> Timestamptz,
        completed_at -> Nullable<Timestamptz>,
        row_count -> Nullable<Int4>,
        status -> Text,
    }
}

diesel::table! {
    personnel_secrets (id) {
        id -> Int8,
        user_id -> Int8,
        key_version -> Int4,
        wrap_nonce -> Bytea,
        wrapped_dek -> Bytea,
        payload_nonce -> Bytea,
        ciphertext -> Bytea,
        created_at -> Timestamptz,
        updated_at -> Timestamptz,
    }
}

diesel::table! {
    system_parameters (id) {
        id -> Int8,
        code -> Text,
        description -> Text,
        value_type -> Text,
        value -> Jsonb,
        updated_at -> Timestamptz,
        updated_by -> Nullable<Int8>,
        version -> Int8,
    }
}

diesel::table! {
    sales_leads (id) {
        id -> Int8,
        plant_id -> Int8,
        captured_at -> Timestamptz,
        source -> Text,
        customer_label -> Text,
        converted_order_id -> Nullable<Int8>,
        created_by -> Nullable<Int8>,
    }
}

diesel::table! {
    sales_orders (id) {
        id -> Int8,
        order_number -> Text,
        plant_id -> Int8,
        customer_label -> Text,
        ordered_at -> Timestamptz,
        currency -> Text,
        total_amount -> Numeric,
        status -> Text,
        lead_id -> Nullable<Int8>,
        created_at -> Timestamptz,
        created_by -> Nullable<Int8>,
        cancelled_at -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    sales_order_lines (id) {
        id -> Int8,
        sales_order_id -> Int8,
        line_number -> Int4,
        item_id -> Int8,
        quantity -> Numeric,
        unit_price -> Numeric,
        line_total -> Numeric,
    }
}

diesel::table! {
    sales_returns (id) {
        id -> Int8,
        rma_number -> Text,
        sales_order_id -> Int8,
        plant_id -> Int8,
        item_id -> Int8,
        returned_at -> Timestamptz,
        quantity -> Numeric,
        refund_amount -> Numeric,
        reason_code -> Text,
        status -> Text,
        created_by -> Nullable<Int8>,
    }
}

diesel::joinable!(role_permissions -> roles (role_id));
diesel::joinable!(user_roles -> roles (role_id));
diesel::joinable!(user_roles -> users (user_id));
diesel::joinable!(user_roles -> plants (plant_scope));
diesel::joinable!(refresh_tokens -> users (user_id));
diesel::joinable!(account_lockouts -> users (user_id));
diesel::joinable!(warehouses -> plants (plant_id));
diesel::joinable!(bin_locations -> warehouses (warehouse_id));
diesel::joinable!(production_lines -> plants (plant_id));
diesel::joinable!(work_centers -> production_lines (production_line_id));
diesel::joinable!(shifts -> plants (plant_id));
diesel::joinable!(work_center_shifts -> work_centers (work_center_id));
diesel::joinable!(work_center_shifts -> shifts (shift_id));
diesel::joinable!(vendor_items -> vendors (vendor_id));
diesel::joinable!(vendor_items -> items (item_id));
diesel::joinable!(vendor_import_batches -> vendors (vendor_id));
diesel::joinable!(bom_components -> boms (bom_id));
diesel::joinable!(bom_components -> items (child_item_id));
diesel::joinable!(boms -> items (parent_item_id));
diesel::joinable!(routings -> items (item_id));
diesel::joinable!(routing_operations -> routings (routing_id));
diesel::joinable!(routing_operations -> work_centers (work_center_id));
diesel::joinable!(inventory_lots -> items (item_id));
diesel::joinable!(inventory_serials -> items (item_id));
diesel::joinable!(inventory_serials -> inventory_lots (lot_id));
diesel::joinable!(inventory_balances -> items (item_id));
diesel::joinable!(inventory_balances -> warehouses (warehouse_id));
diesel::joinable!(inventory_balances -> bin_locations (bin_location_id));
diesel::joinable!(inventory_balances -> inventory_lots (lot_id));
diesel::joinable!(inventory_balances -> inventory_serials (serial_id));
diesel::joinable!(inventory_transactions -> items (item_id));
diesel::joinable!(inventory_transactions -> warehouses (warehouse_id));
diesel::joinable!(inventory_transactions -> inventory_lots (lot_id));
diesel::joinable!(inventory_transactions -> inventory_serials (serial_id));
diesel::joinable!(cost_layers -> items (item_id));
diesel::joinable!(cost_layers -> warehouses (warehouse_id));
diesel::joinable!(cost_layers -> inventory_transactions (source_tx_id));
diesel::joinable!(cycle_count_plans -> warehouses (warehouse_id));
diesel::joinable!(cycle_count_lines -> cycle_count_plans (plan_id));
diesel::joinable!(cycle_count_lines -> items (item_id));
diesel::joinable!(cycle_count_lines -> warehouses (warehouse_id));
diesel::joinable!(mrp_runs -> plants (plant_id));
diesel::joinable!(mrp_demand_inputs -> mrp_runs (run_id));
diesel::joinable!(mrp_demand_inputs -> items (item_id));
diesel::joinable!(mrp_results -> mrp_runs (run_id));
diesel::joinable!(mrp_results -> items (item_id));
diesel::joinable!(mrp_exceptions -> mrp_runs (run_id));
diesel::joinable!(planned_production_orders -> mrp_runs (run_id));
diesel::joinable!(planned_production_orders -> items (item_id));
diesel::joinable!(planned_purchase_requisitions -> mrp_runs (run_id));
diesel::joinable!(planned_purchase_requisitions -> items (item_id));
diesel::joinable!(planned_purchase_requisitions -> vendors (preferred_vendor_id));
diesel::joinable!(purchase_orders -> vendors (vendor_id));
diesel::joinable!(purchase_orders -> plants (plant_id));
diesel::joinable!(purchase_order_lines -> purchase_orders (purchase_order_id));
diesel::joinable!(purchase_order_lines -> items (item_id));
diesel::joinable!(goods_receipts -> purchase_orders (purchase_order_id));
diesel::joinable!(goods_receipts -> warehouses (warehouse_id));
diesel::joinable!(goods_receipt_lines -> goods_receipts (receipt_id));
diesel::joinable!(goods_receipt_lines -> purchase_order_lines (po_line_id));
diesel::joinable!(vendor_invoices -> vendors (vendor_id));
diesel::joinable!(vendor_invoices -> purchase_orders (purchase_order_id));
diesel::joinable!(vendor_invoice_lines -> vendor_invoices (invoice_id));
diesel::joinable!(vendor_invoice_lines -> purchase_order_lines (po_line_id));
diesel::joinable!(three_way_match_results -> vendor_invoices (invoice_id));
diesel::joinable!(three_way_match_results -> purchase_orders (purchase_order_id));
diesel::joinable!(production_orders -> items (item_id));
diesel::joinable!(production_orders -> plants (plant_id));
diesel::joinable!(production_orders -> warehouses (warehouse_id));
diesel::joinable!(production_order_operations -> production_orders (production_order_id));
diesel::joinable!(production_order_operations -> work_centers (work_center_id));
diesel::joinable!(material_issues -> production_orders (production_order_id));
diesel::joinable!(material_issues -> items (item_id));
diesel::joinable!(material_issues -> warehouses (warehouse_id));
diesel::joinable!(production_completions -> production_orders (production_order_id));
diesel::joinable!(inspection_plans -> items (item_id));
diesel::joinable!(inspections -> inspection_plans (plan_id));
diesel::joinable!(inspections -> items (item_id));
diesel::joinable!(inspections -> plants (plant_id));
diesel::joinable!(inspections -> vendors (vendor_id));
diesel::joinable!(inspections -> production_orders (production_order_id));
diesel::joinable!(inspection_defects -> inspections (inspection_id));
diesel::joinable!(inspection_defects -> defect_codes (defect_code_id));
diesel::joinable!(non_conformance_reports -> items (item_id));
diesel::joinable!(non_conformance_reports -> plants (plant_id));
diesel::joinable!(non_conformance_reports -> vendors (vendor_id));
diesel::joinable!(non_conformance_reports -> production_orders (production_order_id));
diesel::joinable!(journal_voucher_lines -> journal_vouchers (voucher_id));
diesel::joinable!(journal_voucher_lines -> gl_accounts (account_id));
diesel::joinable!(ap_invoices -> vendor_invoices (invoice_id));
diesel::joinable!(ap_invoices -> vendors (vendor_id));
diesel::joinable!(ap_invoices -> journal_vouchers (voucher_id));
diesel::joinable!(ar_invoices -> journal_vouchers (voucher_id));
diesel::joinable!(cost_rollups -> items (item_id));
diesel::joinable!(cost_rollups -> boms (bom_id));
diesel::joinable!(cost_rollups -> routings (routing_id));
diesel::joinable!(variance_records -> production_orders (production_order_id));
diesel::joinable!(variance_records -> journal_vouchers (voucher_id));
diesel::joinable!(notifications -> users (user_id));
diesel::joinable!(personnel_secrets -> users (user_id));
diesel::joinable!(report_executions -> users (requested_by));
diesel::joinable!(system_parameters -> users (updated_by));
diesel::joinable!(sales_leads -> plants (plant_id));
// NB: sales_leads <-> sales_orders is a bidirectional FK relationship
// (a lead points at the order it converted into, and an order points at
// the originating lead). Diesel does not allow `JoinTo` impls in both
// directions because that would produce ambiguous join semantics, so we
// keep the `sales_orders -> sales_leads` direction (which is the one
// the reporting queries traverse from `sales_orders.lead_id` upward
// when computing conversion rates) and join from a lead to its
// converted order via an explicit `.on(...)` clause when needed.
diesel::joinable!(sales_orders -> plants (plant_id));
diesel::joinable!(sales_orders -> sales_leads (lead_id));
diesel::joinable!(sales_order_lines -> sales_orders (sales_order_id));
diesel::joinable!(sales_order_lines -> items (item_id));
diesel::joinable!(sales_returns -> sales_orders (sales_order_id));
diesel::joinable!(sales_returns -> plants (plant_id));
diesel::joinable!(sales_returns -> items (item_id));

diesel::allow_tables_to_appear_in_same_query!(
    audit_log,
    schema_version,
    seed_state,
    users,
    roles,
    role_permissions,
    user_roles,
    refresh_tokens,
    login_attempts,
    account_lockouts,
    plants,
    warehouses,
    bin_locations,
    production_lines,
    work_centers,
    shifts,
    work_center_shifts,
    items,
    vendors,
    vendor_items,
    vendor_import_batches,
    boms,
    bom_components,
    routings,
    routing_operations,
    inventory_lots,
    inventory_serials,
    inventory_balances,
    inventory_transactions,
    cost_layers,
    cycle_count_plans,
    cycle_count_lines,
    mrp_runs,
    mrp_demand_inputs,
    mrp_results,
    mrp_exceptions,
    planned_production_orders,
    planned_purchase_requisitions,
    purchase_orders,
    purchase_order_lines,
    goods_receipts,
    goods_receipt_lines,
    vendor_invoices,
    vendor_invoice_lines,
    three_way_match_results,
    production_orders,
    production_order_operations,
    material_issues,
    production_completions,
    defect_codes,
    inspection_plans,
    inspections,
    inspection_defects,
    non_conformance_reports,
    gl_accounts,
    journal_vouchers,
    journal_voucher_lines,
    ap_invoices,
    ar_invoices,
    cost_rollups,
    variance_records,
    notifications,
    notification_templates,
    report_executions,
    system_parameters,
    personnel_secrets,
    sales_leads,
    sales_orders,
    sales_order_lines,
    sales_returns,
);
