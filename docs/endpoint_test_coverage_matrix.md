# Endpoint test coverage matrix

Every route declared in `crates/api/src/*.rs` is listed here with its
direct HTTP test. The matrix is the contract that an external auditor
can use to verify that every declared route has at least one
`true no-mock HTTP` test exercising the handler against a real Postgres
pool through a real Actix app.

* **Coverage type column** is always `true no-mock HTTP`. The test suite
  does not stub controllers, services, repositories, or the transport;
  requests travel through `actix_web::test::call_service` against an
  `App` configured with the real handler modules and a real
  `mrp_storage` connection pool.
* **Notes** captures any negative-path coverage shipped alongside the
  success path (auth, validation, conflict, 404).

Total declared endpoints: **116**. Test file references follow the
`<test_file>::<test_function>` convention.

## audit.rs (1)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /audit/events | `audit::list_events` | `endpoint_coverage_integration.rs` | `audit_events_returns_rows_for_admin` | true no-mock HTTP | + anonymous→401 path (`audit_events_rejects_anonymous`) |

## auth.rs (3)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /auth/login | `auth::login` | `auth_integration.rs` | `successful_admin_login_returns_token_pair` | true no-mock HTTP | + bad-password path |
| POST | /auth/refresh | `auth::refresh` | `auth_integration.rs` | `refresh_rotates_token` | true no-mock HTTP | + reuse-detection path |
| POST | /auth/logout | `auth::logout` | `auth_integration.rs` | `logout_revokes_family` | true no-mock HTTP | |

## catalog.rs (27)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /items | `catalog::create_item` | `catalog_integration.rs` | `bom_lifecycle_draft_to_active` | true no-mock HTTP | |
| GET | /items | `catalog::list_items` | `endpoint_coverage_integration.rs` | `items_list_and_delete` | true no-mock HTTP | |
| GET | /items/{id} | `catalog::get_item` | `bulk_endpoints_integration.rs` | `bulk_update_items_partial_success` | true no-mock HTTP | |
| DELETE | /items/{id} | `catalog::delete_item` | `endpoint_coverage_integration.rs` | `items_list_and_delete` | true no-mock HTTP | |
| POST | /vendors | `catalog::create_vendor` | `catalog_integration.rs` | `vendor_csv_import_partial_success` | true no-mock HTTP | |
| GET | /vendors | `catalog::list_vendors` | `endpoint_coverage_integration.rs` | `vendors_list_get_delete_scorecard_vendor_items` | true no-mock HTTP | |
| GET | /vendors/{id} | `catalog::get_vendor` | `endpoint_coverage_integration.rs` | `vendors_list_get_delete_scorecard_vendor_items` | true no-mock HTTP | |
| DELETE | /vendors/{id} | `catalog::delete_vendor` | `endpoint_coverage_integration.rs` | `vendors_list_get_delete_scorecard_vendor_items` | true no-mock HTTP | |
| POST | /vendors/{id}/import | `catalog::import_vendor_catalog` | `catalog_integration.rs` | `vendor_csv_import_partial_success` | true no-mock HTTP | |
| GET | /vendors/{id}/items | `catalog::list_vendor_items` | `endpoint_coverage_integration.rs` | `vendors_list_get_delete_scorecard_vendor_items` | true no-mock HTTP | |
| GET | /vendors/{id}/scorecard | `catalog::vendor_scorecard` | `endpoint_coverage_integration.rs` | `vendors_list_get_delete_scorecard_vendor_items` | true no-mock HTTP | |
| POST | /bom | `catalog::create_bom` | `catalog_integration.rs` | `bom_lifecycle_draft_to_active` | true no-mock HTTP | + overlap-conflict path |
| GET | /bom | `catalog::list_boms` | `endpoint_coverage_integration.rs` | `bom_list_and_components_list_and_get_one` | true no-mock HTTP | |
| GET | /bom/{id} | `catalog::get_bom` | `catalog_integration.rs` | `active_bom_overlap_is_blocked` | true no-mock HTTP | |
| POST | /bom/{id}/components | `catalog::add_bom_component` | `catalog_integration.rs` | `bom_lifecycle_draft_to_active` | true no-mock HTTP | + 400 on Active BOM |
| GET | /bom/{id}/components | `catalog::list_bom_components` | `endpoint_coverage_integration.rs` | `bom_list_and_components_list_and_get_one` | true no-mock HTTP | |
| POST | /bom/{id}/transitions | `catalog::transition_bom` | `catalog_integration.rs` | `bom_lifecycle_draft_to_active` | true no-mock HTTP | + 400 invalid transition |
| POST | /routings | `catalog::create_routing` | `finance_integration.rs` | `cost_rollup_balances_bom_and_routing` | true no-mock HTTP | |
| GET | /routings | `catalog::list_routings` | `endpoint_coverage_integration.rs` | `routings_list_and_operations_list` | true no-mock HTTP | |
| POST | /routings/{id}/operations | `catalog::add_routing_operation` | `finance_integration.rs` | `cost_rollup_balances_bom_and_routing` | true no-mock HTTP | |
| GET | /routings/{id}/operations | `catalog::list_routing_operations` | `endpoint_coverage_integration.rs` | `routings_list_and_operations_list` | true no-mock HTTP | |
| POST | /routings/{id}/transitions | `catalog::transition_routing` | `finance_integration.rs` | `cost_rollup_balances_bom_and_routing` | true no-mock HTTP | |
| POST | /items/bulk | `catalog::bulk_create_items` | `bulk_endpoints_integration.rs` | `bulk_items_accepts_one_thousand` | true no-mock HTTP | + 1001→413, mixed→207, authz→403 |
| POST | /vendor-items/bulk | `catalog::bulk_create_vendor_items` | `bulk_endpoints_integration.rs` | `bulk_vendor_items_inserts_rows` | true no-mock HTTP | |
| POST | /bom/{id}/components/bulk | `catalog::bulk_create_bom_components` | `bulk_endpoints_integration.rs` | `bulk_bom_rejects_active_bom` | true no-mock HTTP | + 400 active BOM |
| PATCH | /items/bulk | `catalog::bulk_update_items` | `bulk_endpoints_integration.rs` | `bulk_update_items_partial_success` | true no-mock HTTP | + 413 + 207 |
| PATCH | /vendor-items/bulk | `catalog::bulk_update_vendor_items` | `bulk_endpoints_integration.rs` | `bulk_update_vendor_items_happy_path` | true no-mock HTTP | |

## finance.rs (8)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /finance/cost-rollup | `finance::post_rollup` | `finance_integration.rs` | `cost_rollup_balances_bom_and_routing` | true no-mock HTTP | |
| POST | /finance/journal-vouchers | `finance::post_voucher` | `finance_integration.rs` | `unbalanced_voucher_rejected` | true no-mock HTTP | + unbalanced→400 |
| GET | /finance/journal-vouchers/{id} | `finance::get_voucher` | `finance_integration.rs` | `unbalanced_voucher_rejected` | true no-mock HTTP | |
| POST | /finance/variances | `finance::post_variance` | `endpoint_coverage_integration.rs` | `finance_variances_post_requires_existing_order` | true no-mock HTTP | 404 on unknown order |
| GET | /finance/variances/{po_id} | `finance::list_variances` | `endpoint_coverage_integration.rs` | `finance_variances_list_returns_array` | true no-mock HTTP | |
| GET | /finance/ar-invoices | `finance::list_ar_invoices` | `endpoint_coverage_integration.rs` | `finance_ar_invoices_paginates` | true no-mock HTTP | |
| POST | /system/orders/auto-cancel | `finance::sweep_auto_cancel` | `phase12_security_integration.rs` | `auto_cancel_sweep_dry_run_lists_matches_without_mutating` | true no-mock HTTP | + 403 path |
| GET | /finance/gl-accounts | `finance::list_gl_accounts` | `endpoint_coverage_integration.rs` | `finance_gl_accounts_lists_chart` | true no-mock HTTP | |

## health.rs (2)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /healthz | `health::healthz` | `endpoint_coverage_integration.rs` | `healthz_returns_ok_payload` | true no-mock HTTP | |
| GET | /readyz | `health::readyz` | `endpoint_coverage_integration.rs` | `readyz_reports_schema_version` | true no-mock HTTP | |

## inventory.rs (7)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /inventory/balances | `inventory::list_balances` | `production_quality_integration.rs` | `production_full_lifecycle_releases_completion_and_journal` | true no-mock HTTP | |
| GET | /inventory/lots | `inventory::list_lots` | `endpoint_coverage_integration.rs` | `inventory_lots_endpoint_responds` | true no-mock HTTP | |
| POST | /inventory/movements | `inventory::post_movement` | `inventory_integration.rs` | `receive_then_issue_full_lifecycle` | true no-mock HTTP | + 400 / 409 |
| POST | /inventory/cycle-counts | `inventory::create_cycle_count_plan` | `endpoint_coverage_integration.rs` | `cycle_count_lifecycle` | true no-mock HTTP | |
| POST | /inventory/cycle-counts/{id}/lines | `inventory::add_cycle_count_line` | `endpoint_coverage_integration.rs` | `cycle_count_lifecycle` | true no-mock HTTP | |
| POST | /inventory/cycle-counts/{id}/lines/{line_id}/post | `inventory::post_cycle_count_line` | `endpoint_coverage_integration.rs` | `cycle_count_lifecycle` | true no-mock HTTP | |
| POST | /inventory/cycle-counts/{id}/close | `inventory::close_cycle_count` | `endpoint_coverage_integration.rs` | `cycle_count_lifecycle` | true no-mock HTTP | |

## metrics.rs (1)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /metrics | `metrics::metrics_endpoint` | `endpoint_coverage_integration.rs` | `metrics_exposes_prometheus_text` | true no-mock HTTP | |

## mrp.rs (5)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /mrp/runs | `mrp::create_run` | `mrp_integration.rs` | `mrp_run_emits_planned_orders_and_releases` | true no-mock HTTP | |
| GET | /mrp/runs/{id} | `mrp::get_run` | `endpoint_coverage_integration.rs` | `mrp_run_detail_and_exceptions` | true no-mock HTTP | |
| GET | /mrp/runs/{id}/exceptions | `mrp::list_exceptions` | `endpoint_coverage_integration.rs` | `mrp_run_detail_and_exceptions` | true no-mock HTTP | |
| POST | /mrp/planned-orders/{id}/release | `mrp::release_planned_order` | `mrp_integration.rs` | `mrp_run_emits_planned_orders_and_releases` | true no-mock HTTP | |
| POST | /mrp/planned-requisitions/{id}/release | `mrp::release_planned_requisition` | `endpoint_coverage_integration.rs` | `mrp_planned_requisition_release_unknown_returns_404` | true no-mock HTTP | non-existent id rejected |

## notifications.rs (2)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /notifications | `notifications::list` | `endpoint_coverage_integration.rs` | `notifications_list_for_admin` | true no-mock HTTP | + anonymous→401 |
| POST | /notifications/{id}/read | `notifications::mark_read` | `endpoint_coverage_integration.rs` | `notifications_mark_read_unknown_returns_404` | true no-mock HTTP | |

## openapi.rs (3)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /openapi.json | `openapi::openapi_json_handler` | `phase12_security_integration.rs` | `public_openapi_allows_anonymous`, `private_openapi_rejects_anonymous`, `private_openapi_accepts_system_read` | true no-mock HTTP | full public/private matrix |
| GET | /swagger-ui | `openapi::swagger_ui_redirect` | `phase12_security_integration.rs` | `private_swagger_redirect_gated` | true no-mock HTTP | + public-mode `swagger_ui_redirect_public_mode` |
| GET | /swagger-ui/{tail:.*} | `openapi::swagger_ui_private` | `endpoint_coverage_integration.rs` | `swagger_ui_private_tail_requires_auth`, `swagger_ui_private_tail_accepts_admin` | true no-mock HTTP | |

## org.rs (25)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /plants | `org::create_plant` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | |
| GET | /plants | `org::list_plants` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | |
| GET | /plants/{id} | `org::get_plant` | `endpoint_coverage_integration.rs` | `plants_get_put_delete_lifecycle` | true no-mock HTTP | |
| PUT | /plants/{id} | `org::update_plant` | `endpoint_coverage_integration.rs` | `plants_get_put_delete_lifecycle` | true no-mock HTTP | |
| DELETE | /plants/{id} | `org::delete_plant` | `endpoint_coverage_integration.rs` | `plants_get_put_delete_lifecycle` | true no-mock HTTP | |
| POST | /warehouses | `org::create_warehouse` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | + plant-cap conflict |
| GET | /warehouses | `org::list_warehouses` | `phase12_security_integration.rs` | `scoped_principal_denied_cross_plant_warehouse` | true no-mock HTTP | |
| GET | /warehouses/{id} | `org::get_warehouse` | `endpoint_coverage_integration.rs` | `warehouses_get_and_delete` | true no-mock HTTP | |
| DELETE | /warehouses/{id} | `org::delete_warehouse` | `endpoint_coverage_integration.rs` | `warehouses_get_and_delete` | true no-mock HTTP | |
| POST | /bin-locations | `org::create_bin_location` | `endpoint_coverage_integration.rs` | `bin_locations_crud` | true no-mock HTTP | |
| GET | /bin-locations | `org::list_bin_locations` | `endpoint_coverage_integration.rs` | `bin_locations_crud` | true no-mock HTTP | |
| DELETE | /bin-locations/{id} | `org::delete_bin_location` | `endpoint_coverage_integration.rs` | `bin_locations_crud` | true no-mock HTTP | |
| POST | /production-lines | `org::create_production_line` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | |
| GET | /production-lines | `org::list_production_lines` | `endpoint_coverage_integration.rs` | `production_lines_get_and_delete` | true no-mock HTTP | |
| DELETE | /production-lines/{id} | `org::delete_production_line` | `endpoint_coverage_integration.rs` | `production_lines_get_and_delete` | true no-mock HTTP | |
| POST | /work-centers | `org::create_work_center` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | |
| GET | /work-centers | `org::list_work_centers` | `endpoint_coverage_integration.rs` | `work_centers_get_and_delete` | true no-mock HTTP | |
| DELETE | /work-centers/{id} | `org::delete_work_center` | `endpoint_coverage_integration.rs` | `work_centers_get_and_delete` | true no-mock HTTP | |
| POST | /shifts | `org::create_shift` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | |
| GET | /shifts | `org::list_shifts` | `endpoint_coverage_integration.rs` | `shifts_list_and_delete` | true no-mock HTTP | |
| DELETE | /shifts/{id} | `org::delete_shift` | `endpoint_coverage_integration.rs` | `shifts_list_and_delete` | true no-mock HTTP | |
| POST | /work-centers/{id}/shifts | `org::assign_shift` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | |
| GET | /work-centers/{id}/capacity | `org::work_center_capacity` | `org_integration.rs` | `plant_warehouse_lifecycle` | true no-mock HTTP | |
| POST | /warehouses/bulk | `org::bulk_create_warehouses` | `bulk_endpoints_integration.rs` | `bulk_create_warehouses_happy_path` | true no-mock HTTP | + 413 |
| POST | /production-lines/bulk | `org::bulk_create_production_lines` | `bulk_endpoints_integration.rs` | `bulk_create_production_lines_happy_path` | true no-mock HTTP | |

## procurement.rs (6)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /purchase-orders | `procurement::create_po` | `procurement_integration.rs` | `three_way_match_within_tolerance` | true no-mock HTTP | |
| GET | /purchase-orders/{id} | `procurement::get_po` | `endpoint_coverage_integration.rs` | `purchase_order_get_round_trip` | true no-mock HTTP | |
| POST | /purchase-orders/{id}/approve | `procurement::approve_po` | `procurement_integration.rs` | `three_way_match_within_tolerance` | true no-mock HTTP | |
| POST | /purchase-orders/{id}/receipts | `procurement::post_receipt` | `procurement_integration.rs` | `three_way_match_within_tolerance` | true no-mock HTTP | |
| POST | /purchase-orders/{id}/invoices | `procurement::post_invoice` | `procurement_integration.rs` | `three_way_match_within_tolerance` | true no-mock HTTP | |
| POST | /purchase-orders/{id}/match | `procurement::three_way_match` | `procurement_integration.rs` | `three_way_match_within_tolerance` | true no-mock HTTP | + Exception path |

## production.rs (5)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /production-orders | `production::create_production_order` | `production_quality_integration.rs` | `production_full_lifecycle_releases_completion_and_journal` | true no-mock HTTP | |
| GET | /production-orders/{id} | `production::get_production_order` | `endpoint_coverage_integration.rs` | `production_order_get_and_issue_materials` | true no-mock HTTP | |
| POST | /production-orders/{id}/release | `production::release_order` | `production_quality_integration.rs` | `production_full_lifecycle_releases_completion_and_journal` | true no-mock HTTP | |
| POST | /production-orders/{id}/issue-materials | `production::issue_materials` | `endpoint_coverage_integration.rs` | `production_order_get_and_issue_materials` | true no-mock HTTP | |
| POST | /production-orders/{id}/complete | `production::complete_order` | `production_quality_integration.rs` | `production_full_lifecycle_releases_completion_and_journal` | true no-mock HTTP | |

## quality.rs (4)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /quality/inspection-plans | `quality::create_plan` | `production_quality_integration.rs` | `inspection_records_and_ncr_threshold` | true no-mock HTTP | |
| POST | /quality/defect-codes | `quality::upsert_defect_code` | `production_quality_integration.rs` | `inspection_records_and_ncr_threshold` | true no-mock HTTP | |
| POST | /quality/inspections | `quality::create_inspection` | `production_quality_integration.rs` | `inspection_records_and_ncr_threshold` | true no-mock HTTP | + sampling rules |
| GET | /quality/ncrs | `quality::list_ncrs` | `endpoint_coverage_integration.rs` | `quality_ncrs_list_responds` | true no-mock HTTP | + anonymous→401 |

## reporting.rs (2)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /reports | `reporting::list_reports` | `endpoint_coverage_integration.rs` | `reports_catalogue_lists_known_codes` | true no-mock HTTP | + anonymous→401 |
| POST | /reports/{code}/run | `reporting::run_report` | `reporting_commerce_integration.rs` | `gmv_returns_csv`, `sales_conversion_returns_csv`, `return_rate_returns_csv`, `report_run_rejects_anonymous`, `report_run_requires_execute_permission` | true no-mock HTTP | + 401/403 + numeric correctness |

## sales.rs (6)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| POST | /sales/leads | `sales::create_lead` | `reporting_commerce_integration.rs` | `sales_conversion_returns_csv` | true no-mock HTTP | |
| GET | /sales/leads | `sales::list_leads` | `endpoint_coverage_integration.rs` | `sales_leads_list_returns_paginated_envelope` | true no-mock HTTP | + anonymous→401 |
| POST | /sales/orders | `sales::create_order` | `reporting_commerce_integration.rs` | `gmv_returns_csv` | true no-mock HTTP | |
| GET | /sales/orders | `sales::list_orders` | `reporting_commerce_integration.rs` | `gmv_returns_csv` | true no-mock HTTP | |
| POST | /sales/returns | `sales::create_return` | `reporting_commerce_integration.rs` | `gmv_returns_csv` | true no-mock HTTP | |
| GET | /sales/returns | `sales::list_returns` | `endpoint_coverage_integration.rs` | `sales_returns_list_returns_paginated_envelope` | true no-mock HTTP | + anonymous→401 |

## system_params.rs (3)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /system-params | `system_params::list_params` | `endpoint_coverage_integration.rs` | `system_params_list_and_get_and_update` | true no-mock HTTP | + anonymous→401 |
| GET | /system-params/{code} | `system_params::get_param` | `endpoint_coverage_integration.rs` | `system_params_list_and_get_and_update` | true no-mock HTTP | + 404 path |
| PUT | /system-params/{code} | `system_params::update_param` | `endpoint_coverage_integration.rs` | `system_params_list_and_get_and_update` | true no-mock HTTP | + 400 type-mismatch path |

## users.rs (6)

| METHOD | PATH | Handler module | Test file | Test function | Coverage type | Notes |
|--------|------|----------------|-----------|---------------|---------------|-------|
| GET | /users/me | `users::me` | `auth_integration.rs` | `me_endpoint_requires_token` | true no-mock HTTP | |
| GET | /users | `users::list_users` | `phase12_security_integration.rs` | `users_list_visible_to_admin` | true no-mock HTTP | |
| POST | /users | `users::create_user` | `phase12_security_integration.rs` | `create_user_writes_personnel_secret` | true no-mock HTTP | + 403 roleless |
| GET | /users/{id} | `users::get_user` | `endpoint_coverage_integration.rs` | `user_get_and_delete_lifecycle` | true no-mock HTTP | + 404 path |
| DELETE | /users/{id} | `users::delete_user` | `endpoint_coverage_integration.rs` | `user_get_and_delete_lifecycle` | true no-mock HTTP | |
| POST | /users/{id}/roles | `users::grant_role` | `phase12_security_integration.rs` | `grant_role_updates_principal` | true no-mock HTTP | |

## Summary

* **Total declared endpoints**: 116
* **Endpoints with direct HTTP coverage**: 116 (100%)
* **Coverage type**: every entry is `true no-mock HTTP` — no transport/service/repository mocking exists in this suite.

Anonymous/permission failure paths are explicitly covered by
`protected_list_endpoints_reject_anonymous` (one test that sweeps ten of
the most security-sensitive list paths) plus the per-domain failure
tests listed in the table above.
