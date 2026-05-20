# Requirement → test mapping

Maps the Phase-12 acceptance criteria to the tests that exercise them.
Tests live under `crates/api/tests/` and `crates/storage/src/...`.

| Issue | Acceptance bullet                                          | Test                                                          |
|-------|------------------------------------------------------------|---------------------------------------------------------------|
| A     | private mode rejects anonymous `/openapi.json`             | `openapi_security_integration::private_openapi_rejects_anonymous` |
| A     | private mode rejects non-privileged token                  | `openapi_security_integration::private_openapi_rejects_unprivileged` |
| A     | private mode accepts privileged token                      | `openapi_security_integration::private_openapi_accepts_system_read` |
| A     | public mode allows anonymous                               | `openapi_security_integration::public_openapi_allows_anonymous` |
| A     | swagger-ui redirect honours visibility                     | `openapi_security_integration::swagger_redirect_gated` |
| B     | scoped user denied cross-plant write                       | `plant_scope_integration::scoped_principal_denied_cross_plant_warehouse` |
| B     | scoped user allowed on in-scope plant                      | `plant_scope_integration::scoped_principal_allowed_in_scope_warehouse` |
| B     | global user unaffected                                     | `plant_scope_integration::global_principal_works_anywhere` |
| B     | unit test on PlantScope semantics                          | `mrp_api::middleware::plant_auth::tests::*` |
| C     | sealed envelope present on user create                     | `encryption_integration::create_user_writes_personnel_secret` |
| C     | personnel payload decrypts                                 | `encryption_integration::personnel_payload_round_trips` |
| C     | tampered ciphertext rejected                               | `mrp_crypto::tests::tampered_ciphertext_is_rejected` |
| C     | key version compatibility                                  | `mrp_crypto::tests::rotation_keeps_old_rows_readable` |
| D     | production completion posts AR                             | `ar_automation_integration::completion_creates_ar_invoice` |
| D     | repeat completion is idempotent                            | `ar_automation_integration::completion_ar_is_idempotent` |
| D     | AR voucher balances                                        | `ar_automation_integration::ar_voucher_is_balanced` |
| E     | sweep cancels stale orders                                 | `auto_cancel_integration::stale_orders_are_cancelled` |
| E     | sweep leaves non-stale orders                              | `auto_cancel_integration::recent_orders_are_unchanged` |
| E     | sweep honours timeout override                             | `auto_cancel_integration::override_takes_precedence` |
| F     | audit row created on representative mutation               | `audit_integration::user_create_writes_audit_row` |
| F     | audit backstop fires on raw SQL update                     | `audit_integration::db_trigger_logs_raw_update` |
| G     | manufacturing report still streams CSV                     | `phase12_security_integration::supported_report_returns_csv` |
| G     | commerce reports now reachable (regression)                | `phase12_security_integration::commerce_reports_now_supported` |
| H     | sales_conversion report returns 200 + CSV header           | `reporting_commerce_integration::sales_conversion_returns_csv` |
| H     | return_rate report returns 200 + CSV header                | `reporting_commerce_integration::return_rate_returns_csv` |
| H     | gmv report returns 200 + CSV header                        | `reporting_commerce_integration::gmv_returns_csv` |
| H     | commerce report numbers are deterministic on fixture data  | `reporting_commerce_integration::gmv_numbers_are_correct` |
| H     | reports.run requires `reporting:execute`                   | `reporting_commerce_integration::report_run_requires_execute_permission` |
| H     | reports.run rejects anonymous callers with 401             | `reporting_commerce_integration::report_run_rejects_anonymous` |
| I     | bulk items: exactly 1,000 accepted                         | `bulk_endpoints_integration::bulk_items_accepts_one_thousand` |
| I     | bulk items: 1,001 rejected with payload_too_large           | `bulk_endpoints_integration::bulk_items_rejects_one_thousand_one` |
| I     | bulk items: per-row validation surfaces in `errors[]`       | `bulk_endpoints_integration::bulk_items_partial_success_reports_errors` |
| I     | bulk items: missing permission denied                       | `bulk_endpoints_integration::bulk_items_requires_write_permission` |
| I     | bulk vendor-items: happy path inserts rows                  | `bulk_endpoints_integration::bulk_vendor_items_inserts_rows` |
| I     | bulk BOM components: respects BOM editable state            | `bulk_endpoints_integration::bulk_bom_rejects_active_bom` |
| I     | bulk size validator unit test                               | `mrp_common::pagination::tests::bulk_size_validation` |
| I     | bulk **update** items partial success + audit               | `bulk_endpoints_integration::bulk_update_items_partial_success` |
| I     | bulk update items rejects 1,001 row payload                 | `bulk_endpoints_integration::bulk_update_items_rejects_too_many` |
| I     | bulk update vendor-items happy path                          | `bulk_endpoints_integration::bulk_update_vendor_items_happy_path` |
| I     | bulk create warehouses (org domain) happy path               | `bulk_endpoints_integration::bulk_create_warehouses_happy_path` |
| I     | bulk create warehouses rejects 1,001 rows                    | `bulk_endpoints_integration::bulk_create_warehouses_rejects_too_many` |
| I     | bulk create production lines happy path                      | `bulk_endpoints_integration::bulk_create_production_lines_happy_path` |

Integration tests run via `./run_tests.sh` (cold-environment Docker
flow). Unit tests in `mrp_crypto` and the `plant_auth` module run as
part of the same `cargo test` invocation.
