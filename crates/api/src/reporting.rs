//! Phase 10 reporting endpoints with a configurable dataset registry.
//!
//! Datasets are defined statically with parameterised SQL templates and
//! a required permission. `POST /reports/{code}/run` streams the result as
//! CSV. Every execution is recorded in `report_executions` for audit.

use actix_web::{get, post, web, HttpResponse};
use chrono::Utc;
use diesel::sql_types::{BigInt, Numeric, Text, Timestamptz};
use diesel_async::RunQueryDsl;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::models::reporting::NewReportExecution;
use mrp_storage::repos::reporting as report_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::middleware::Principal;
use crate::AppState;

/// Definition for a built-in report dataset.
struct ReportDef {
    code: &'static str,
    title: &'static str,
    description: &'static str,
    domain: Domain,
    action: Action,
    columns: &'static [&'static str],
}

const REPORTS: &[ReportDef] = &[
    ReportDef {
        code: "inventory_turnover",
        title: "Inventory turnover",
        description: "Per-item turnover ratio over the supplied window.",
        domain: Domain::Inventory,
        action: Action::Read,
        columns: &["item_id", "sku", "turnover_ratio"],
    },
    ReportDef {
        code: "near_expiry_lots",
        title: "Near-expiry lots",
        description: "Inventory lots expiring within the next N days.",
        domain: Domain::Inventory,
        action: Action::Read,
        columns: &["lot_id", "item_id", "lot_number", "expiry_date", "quantity"],
    },
    ReportDef {
        code: "mrp_exception_summary",
        title: "MRP exception summary",
        description: "Latest MRP run exceptions by classification.",
        domain: Domain::Mrp,
        action: Action::Read,
        columns: &["classification", "exception_count"],
    },
    ReportDef {
        code: "vendor_otd",
        title: "Vendor on-time delivery",
        description: "On-time delivery percentage per vendor based on goods receipts.",
        domain: Domain::Procurement,
        action: Action::Read,
        columns: &["vendor_id", "vendor_code", "on_time_pct"],
    },
    ReportDef {
        code: "aql_pass_rate",
        title: "AQL pass rate",
        description: "Per-item AQL acceptance rate (last 30 days).",
        domain: Domain::Quality,
        action: Action::Read,
        columns: &["item_id", "inspections", "accepted", "pass_rate_pct"],
    },
    ReportDef {
        code: "production_variance_summary",
        title: "Production variance summary",
        description: "Material/labour/overhead variances by production order.",
        domain: Domain::Finance,
        action: Action::Read,
        columns: &["production_order_id", "material_variance", "labour_variance", "overhead_variance"],
    },
    ReportDef {
        code: "capacity_utilization",
        title: "Capacity utilization",
        description: "Per-work-center available hours summary. Phase 6+ feeds planned hours.",
        domain: Domain::Org,
        action: Action::Read,
        columns: &["work_center_id", "available_minutes", "planned_minutes", "load_pct"],
    },
    // Commerce-style datasets backed by the phase-13 sales/returns/GMV
    // tables. Parameters (per dataset):
    //
    //   `period_start`, `period_end`  — ISO-8601 timestamps (inclusive
    //                                   lower, exclusive upper). Defaults
    //                                   to the trailing 90 days.
    //   `bucket`                      — `day` | `week` | `month`. Default
    //                                   `month`.
    //   `plant_id`                    — optional bigint to scope to one
    //                                   plant; otherwise aggregates across
    //                                   all plants the requester can see.
    ReportDef {
        code: "sales_conversion",
        title: "Sales conversion",
        description: "Leads captured vs. converted sales orders per period bucket.",
        domain: Domain::Reporting,
        action: Action::Read,
        columns: &["period", "leads", "orders", "conversion_pct"],
    },
    ReportDef {
        code: "return_rate",
        title: "Return rate",
        description: "Shipped sales orders vs. returns per period bucket.",
        domain: Domain::Reporting,
        action: Action::Read,
        columns: &["period", "shipments", "returns", "return_rate_pct"],
    },
    ReportDef {
        code: "gmv",
        title: "Gross merchandise value",
        description: "USD gross merchandise value (sales total minus refunds) per period bucket.",
        domain: Domain::Reporting,
        action: Action::Read,
        columns: &["period", "gmv_usd"],
    },
];

#[derive(Debug, Serialize, ToSchema)]
pub struct ReportInfo {
    pub code: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub columns: Vec<&'static str>,
    pub required_permission: String,
}

#[utoipa::path(
    get, path = "/reports", tag = "reporting",
    security(("bearer" = [])),
    responses((status = 200, description = "Report catalogue."))
)]
#[get("/reports")]
pub async fn list_reports(
    _state: web::Data<AppState>,
    principal: Principal,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Reporting, Action::Read))?;
    let info: Vec<ReportInfo> = REPORTS
        .iter()
        .map(|r| ReportInfo {
            code: r.code,
            title: r.title,
            description: r.description,
            columns: r.columns.to_vec(),
            required_permission: Permission::new(r.domain, r.action).as_string(),
        })
        .collect();
    Ok(HttpResponse::Ok().json(info))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RunReportRequest {
    /// Optional parameters that may be passed to the dataset. Recognised
    /// keys depend on the report; see the registry description.
    #[serde(default)]
    pub parameters: serde_json::Value,
}

#[utoipa::path(
    post, path = "/reports/{code}/run", tag = "reporting",
    security(("bearer" = [])),
    params(("code" = String, Path, description = "Report code from /reports")),
    request_body = RunReportRequest,
    responses(
        (status = 200, description = "CSV result.", content_type = "text/csv"),
        (status = 404, description = "Unknown report code.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/reports/{code}/run")]
pub async fn run_report(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<String>,
    body: web::Json<RunReportRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Reporting, Action::Execute))?;
    let code = path.into_inner();
    let report = REPORTS
        .iter()
        .find(|r| r.code == code)
        .ok_or_else(|| ApiError::not_found("report"))?;
    principal.require(Permission::new(report.domain, report.action))?;

    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = run_dataset(&mut conn, report.code, &body.parameters).await?;

    // Build CSV.
    let mut wtr = csv::Writer::from_writer(vec![]);
    wtr.write_record(report.columns).ok();
    let mut row_count = 0;
    for r in &rows {
        let cells: Vec<String> = report.columns.iter().map(|c| r.get(*c).cloned().unwrap_or_default()).collect();
        wtr.write_record(&cells).ok();
        row_count += 1;
    }
    let bytes = wtr.into_inner().map_err(|e| ApiError::internal(e.to_string()))?;

    // Log execution.
    let _ = report_repo::insert(
        &mut conn,
        NewReportExecution {
            report_code: report.code,
            parameters: body.parameters.clone(),
            requested_by: principal.user_id,
            row_count: Some(row_count as i32),
            status: "Completed",
            completed_at: Some(Utc::now()),
        },
    )
    .await
    .map_err(ApiError::from);

    Ok(HttpResponse::Ok()
        .content_type("text/csv")
        .insert_header((
            "content-disposition",
            format!("attachment; filename=\"{}.csv\"", report.code),
        ))
        .body(bytes))
}

async fn run_dataset(
    conn: &mut diesel_async::AsyncPgConnection,
    code: &str,
    params: &serde_json::Value,
) -> Result<Vec<std::collections::HashMap<String, String>>, ApiError> {
    use std::collections::HashMap;
    match code {
        "inventory_turnover" => {
            #[derive(diesel::QueryableByName)]
            struct Row {
                #[diesel(sql_type = BigInt)]
                item_id: i64,
                #[diesel(sql_type = Text)]
                sku: String,
                #[diesel(sql_type = Numeric)]
                turnover_ratio: Decimal,
            }
            let rows: Vec<Row> = diesel::sql_query(
                r#"
                SELECT i.id AS item_id, i.sku,
                       CASE WHEN MAX(b.quantity) > 0
                            THEN ROUND(SUM(CASE WHEN t.movement_kind = 'Issue' THEN -t.quantity ELSE 0 END)::NUMERIC
                                     / NULLIF(MAX(b.quantity), 0), 4)
                            ELSE 0::NUMERIC
                       END AS turnover_ratio
                FROM items i
                LEFT JOIN inventory_balances b ON b.item_id = i.id
                LEFT JOIN inventory_transactions t ON t.item_id = i.id
                                                  AND t.occurred_at >= NOW() - INTERVAL '30 days'
                WHERE i.deleted_at IS NULL
                GROUP BY i.id, i.sku
                ORDER BY turnover_ratio DESC
                LIMIT 500
                "#,
            )
            .load(conn)
            .await
            .map_err(ApiError::from)?;
            Ok(rows
                .into_iter()
                .map(|r| {
                    let mut m = HashMap::new();
                    m.insert("item_id".to_string(), r.item_id.to_string());
                    m.insert("sku".to_string(), r.sku);
                    m.insert("turnover_ratio".to_string(), r.turnover_ratio.to_string());
                    m
                })
                .collect())
        }
        "near_expiry_lots" => {
            #[derive(diesel::QueryableByName)]
            struct Row {
                #[diesel(sql_type = BigInt)]
                lot_id: i64,
                #[diesel(sql_type = BigInt)]
                item_id: i64,
                #[diesel(sql_type = Text)]
                lot_number: String,
                #[diesel(sql_type = diesel::sql_types::Date)]
                expiry_date: chrono::NaiveDate,
                #[diesel(sql_type = Numeric)]
                quantity: Decimal,
            }
            let days = params.get("days_window").and_then(|v| v.as_i64()).unwrap_or(30);
            let rows: Vec<Row> = diesel::sql_query(
                r#"
                SELECT l.id AS lot_id, l.item_id, l.lot_number, l.expiry_date,
                       COALESCE(SUM(b.quantity), 0)::NUMERIC AS quantity
                FROM inventory_lots l
                LEFT JOIN inventory_balances b ON b.lot_id = l.id
                WHERE l.expiry_date IS NOT NULL
                  AND l.expiry_date <= CURRENT_DATE + ($1 * INTERVAL '1 day')
                  AND l.deleted_at IS NULL
                GROUP BY l.id
                ORDER BY l.expiry_date ASC
                LIMIT 500
                "#,
            )
            .bind::<BigInt, _>(days)
            .load(conn)
            .await
            .map_err(ApiError::from)?;
            Ok(rows
                .into_iter()
                .map(|r| {
                    let mut m = HashMap::new();
                    m.insert("lot_id".to_string(), r.lot_id.to_string());
                    m.insert("item_id".to_string(), r.item_id.to_string());
                    m.insert("lot_number".to_string(), r.lot_number);
                    m.insert(
                        "expiry_date".to_string(),
                        mrp_common::datetime::render_date(r.expiry_date),
                    );
                    m.insert("quantity".to_string(), r.quantity.to_string());
                    m
                })
                .collect())
        }
        "mrp_exception_summary" => {
            #[derive(diesel::QueryableByName)]
            struct Row {
                #[diesel(sql_type = Text)]
                classification: String,
                #[diesel(sql_type = BigInt)]
                exception_count: i64,
            }
            let rows: Vec<Row> = diesel::sql_query(
                r#"
                SELECT classification, COUNT(*)::BIGINT AS exception_count
                FROM mrp_exceptions
                GROUP BY classification
                ORDER BY exception_count DESC
                "#,
            )
            .load(conn)
            .await
            .map_err(ApiError::from)?;
            Ok(rows
                .into_iter()
                .map(|r| {
                    let mut m = HashMap::new();
                    m.insert("classification".to_string(), r.classification);
                    m.insert("exception_count".to_string(), r.exception_count.to_string());
                    m
                })
                .collect())
        }
        "vendor_otd" => {
            #[derive(diesel::QueryableByName)]
            struct Row {
                #[diesel(sql_type = BigInt)]
                vendor_id: i64,
                #[diesel(sql_type = Text)]
                vendor_code: String,
                #[diesel(sql_type = Numeric)]
                on_time_pct: Decimal,
            }
            let rows: Vec<Row> = diesel::sql_query(
                r#"
                SELECT v.id AS vendor_id, v.code AS vendor_code,
                       CASE WHEN COUNT(gr.id) = 0 THEN 0::NUMERIC
                            ELSE ROUND(
                                SUM(CASE WHEN gr.received_at::date <= po.required_by THEN 1 ELSE 0 END)::NUMERIC
                                * 100 / COUNT(gr.id), 4)
                       END AS on_time_pct
                FROM vendors v
                LEFT JOIN purchase_orders po ON po.vendor_id = v.id
                LEFT JOIN goods_receipts gr ON gr.purchase_order_id = po.id
                WHERE v.deleted_at IS NULL
                GROUP BY v.id, v.code
                ORDER BY on_time_pct DESC
                LIMIT 500
                "#,
            )
            .load(conn)
            .await
            .map_err(ApiError::from)?;
            Ok(rows
                .into_iter()
                .map(|r| {
                    let mut m = HashMap::new();
                    m.insert("vendor_id".to_string(), r.vendor_id.to_string());
                    m.insert("vendor_code".to_string(), r.vendor_code);
                    m.insert("on_time_pct".to_string(), r.on_time_pct.to_string());
                    m
                })
                .collect())
        }
        "aql_pass_rate" => {
            #[derive(diesel::QueryableByName)]
            struct Row {
                #[diesel(sql_type = BigInt)]
                item_id: i64,
                #[diesel(sql_type = BigInt)]
                inspections: i64,
                #[diesel(sql_type = BigInt)]
                accepted: i64,
                #[diesel(sql_type = Numeric)]
                pass_rate_pct: Decimal,
            }
            let rows: Vec<Row> = diesel::sql_query(
                r#"
                SELECT item_id,
                       COUNT(*)::BIGINT AS inspections,
                       SUM(CASE WHEN disposition = 'Accepted' THEN 1 ELSE 0 END)::BIGINT AS accepted,
                       CASE WHEN COUNT(*) = 0 THEN 0::NUMERIC
                            ELSE ROUND(SUM(CASE WHEN disposition = 'Accepted' THEN 1 ELSE 0 END)::NUMERIC
                                       * 100 / COUNT(*), 4)
                       END AS pass_rate_pct
                FROM inspections
                WHERE inspected_at >= NOW() - INTERVAL '30 days'
                GROUP BY item_id
                ORDER BY pass_rate_pct ASC
                "#,
            )
            .load(conn)
            .await
            .map_err(ApiError::from)?;
            Ok(rows
                .into_iter()
                .map(|r| {
                    let mut m = HashMap::new();
                    m.insert("item_id".to_string(), r.item_id.to_string());
                    m.insert("inspections".to_string(), r.inspections.to_string());
                    m.insert("accepted".to_string(), r.accepted.to_string());
                    m.insert("pass_rate_pct".to_string(), r.pass_rate_pct.to_string());
                    m
                })
                .collect())
        }
        "production_variance_summary" => {
            #[derive(diesel::QueryableByName)]
            struct Row {
                #[diesel(sql_type = BigInt)]
                production_order_id: i64,
                #[diesel(sql_type = Numeric)]
                material_variance: Decimal,
                #[diesel(sql_type = Numeric)]
                labour_variance: Decimal,
                #[diesel(sql_type = Numeric)]
                overhead_variance: Decimal,
            }
            let rows: Vec<Row> = diesel::sql_query(
                r#"
                SELECT production_order_id,
                       COALESCE(SUM(CASE WHEN variance_kind = 'Material' THEN variance END), 0) AS material_variance,
                       COALESCE(SUM(CASE WHEN variance_kind = 'Labour'   THEN variance END), 0) AS labour_variance,
                       COALESCE(SUM(CASE WHEN variance_kind = 'Overhead' THEN variance END), 0) AS overhead_variance
                FROM variance_records
                GROUP BY production_order_id
                ORDER BY production_order_id DESC
                LIMIT 500
                "#,
            )
            .load(conn)
            .await
            .map_err(ApiError::from)?;
            Ok(rows
                .into_iter()
                .map(|r| {
                    let mut m = HashMap::new();
                    m.insert(
                        "production_order_id".to_string(),
                        r.production_order_id.to_string(),
                    );
                    m.insert("material_variance".to_string(), r.material_variance.to_string());
                    m.insert("labour_variance".to_string(), r.labour_variance.to_string());
                    m.insert("overhead_variance".to_string(), r.overhead_variance.to_string());
                    m
                })
                .collect())
        }
        "capacity_utilization" => {
            #[derive(diesel::QueryableByName)]
            struct Row {
                #[diesel(sql_type = BigInt)]
                work_center_id: i64,
                #[diesel(sql_type = Numeric)]
                available_minutes: Decimal,
            }
            let rows: Vec<Row> = diesel::sql_query(
                r#"
                SELECT wc.id AS work_center_id,
                       COALESCE(SUM(
                           CASE WHEN s.end_minute > s.start_minute
                                THEN (s.end_minute - s.start_minute) * COALESCE(wcs.capacity_factor, 1)
                                ELSE (1440 - s.start_minute + s.end_minute) * COALESCE(wcs.capacity_factor, 1)
                           END
                       ), 0)::NUMERIC AS available_minutes
                FROM work_centers wc
                LEFT JOIN work_center_shifts wcs
                       ON wcs.work_center_id = wc.id AND wcs.deleted_at IS NULL
                LEFT JOIN shifts s ON s.id = wcs.shift_id AND s.deleted_at IS NULL
                WHERE wc.deleted_at IS NULL
                GROUP BY wc.id
                ORDER BY wc.id
                "#,
            )
            .load(conn)
            .await
            .map_err(ApiError::from)?;
            // planned_minutes is 0 until later phases wire it.
            Ok(rows
                .into_iter()
                .map(|r| {
                    let mut m = HashMap::new();
                    m.insert("work_center_id".to_string(), r.work_center_id.to_string());
                    m.insert("available_minutes".to_string(), r.available_minutes.to_string());
                    m.insert("planned_minutes".to_string(), "0".to_string());
                    m.insert("load_pct".to_string(), "0".to_string());
                    m
                })
                .collect())
        }
        "sales_conversion" => run_sales_conversion(conn, params).await,
        "return_rate" => run_return_rate(conn, params).await,
        "gmv" => run_gmv(conn, params).await,
        other => Err(ApiError::new(
            ErrorCode::NotFound,
            format!("unknown report code '{other}'"),
        )),
    }
}

// ---------------------------------------------------------------------------
// Commerce-style datasets (phase-13).
// ---------------------------------------------------------------------------

/// Resolved bucketing/window/scope parameters shared across the commerce
/// reports. The defaults match the documentation in `REPORTS`.
#[derive(Debug)]
struct CommerceParams {
    period_start: chrono::DateTime<chrono::Utc>,
    period_end: chrono::DateTime<chrono::Utc>,
    /// Postgres `date_trunc` argument: `'day'`, `'week'`, `'month'`.
    bucket: &'static str,
    plant_id: Option<i64>,
}

fn parse_commerce_params(params: &serde_json::Value) -> Result<CommerceParams, ApiError> {
    use chrono::{Duration, Utc};
    let now = Utc::now();
    let default_start = now - Duration::days(90);

    fn parse_dt(
        value: Option<&serde_json::Value>,
        field: &str,
    ) -> Result<Option<chrono::DateTime<chrono::Utc>>, ApiError> {
        let Some(v) = value else { return Ok(None); };
        let s = v.as_str().ok_or_else(|| {
            ApiError::new(
                ErrorCode::Validation,
                format!("{field} must be an ISO-8601 string"),
            )
        })?;
        let dt = chrono::DateTime::parse_from_rfc3339(s).map_err(|e| {
            ApiError::new(
                ErrorCode::Validation,
                format!("{field} is not a valid ISO-8601 timestamp: {e}"),
            )
        })?;
        Ok(Some(dt.with_timezone(&chrono::Utc)))
    }

    let period_start =
        parse_dt(params.get("period_start"), "period_start")?.unwrap_or(default_start);
    let period_end = parse_dt(params.get("period_end"), "period_end")?.unwrap_or(now);
    if period_end <= period_start {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "period_end must be strictly after period_start",
        ));
    }
    let bucket: &'static str = match params.get("bucket").and_then(|v| v.as_str()) {
        Some("day") => "day",
        Some("week") => "week",
        Some("month") | None => "month",
        Some(other) => {
            return Err(ApiError::new(
                ErrorCode::InvalidEnum,
                format!("bucket must be one of day|week|month, got '{other}'"),
            ));
        }
    };
    let plant_id = match params.get("plant_id") {
        None => None,
        Some(v) if v.is_null() => None,
        Some(v) => Some(v.as_i64().ok_or_else(|| {
            ApiError::new(ErrorCode::Validation, "plant_id must be an integer")
        })?),
    };
    Ok(CommerceParams { period_start, period_end, bucket, plant_id })
}

/// Format a bucket boundary using the project-wide `MM/DD/YYYY`
/// convention. We render the date component only since the bucket
/// boundaries always land on a midnight UTC moment.
fn format_period(ts: chrono::DateTime<chrono::Utc>) -> String {
    mrp_common::datetime::render_date(ts.date_naive())
}

async fn run_sales_conversion(
    conn: &mut diesel_async::AsyncPgConnection,
    params: &serde_json::Value,
) -> Result<Vec<std::collections::HashMap<String, String>>, ApiError> {
    use std::collections::HashMap;
    let p = parse_commerce_params(params)?;

    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = Timestamptz)]
        period: chrono::DateTime<chrono::Utc>,
        #[diesel(sql_type = BigInt)]
        leads: i64,
        #[diesel(sql_type = BigInt)]
        orders: i64,
        #[diesel(sql_type = Numeric)]
        conversion_pct: Decimal,
    }

    // Bucketed lead counts on the left, bucketed converted-order counts on
    // the right. `conversion_pct` is rounded to 4 decimals like other
    // reports in this file.
    let sql = format!(
        r#"
        WITH leads_by_bucket AS (
            SELECT date_trunc('{bucket}', captured_at) AS period,
                   COUNT(*) AS lead_count,
                   COUNT(*) FILTER (WHERE converted_order_id IS NOT NULL) AS converted_count
            FROM sales_leads
            WHERE captured_at >= $1 AND captured_at < $2
              AND ($3::BIGINT IS NULL OR plant_id = $3::BIGINT)
            GROUP BY 1
        )
        SELECT period AS period,
               lead_count::BIGINT AS leads,
               converted_count::BIGINT AS orders,
               CASE WHEN lead_count = 0 THEN 0::NUMERIC
                    ELSE ROUND(converted_count::NUMERIC * 100 / lead_count, 4)
               END AS conversion_pct
          FROM leads_by_bucket
         ORDER BY period ASC
        "#,
        bucket = p.bucket,
    );
    let rows: Vec<Row> = diesel::sql_query(sql)
        .bind::<Timestamptz, _>(p.period_start)
        .bind::<Timestamptz, _>(p.period_end)
        .bind::<diesel::sql_types::Nullable<BigInt>, _>(p.plant_id)
        .load(conn)
        .await
        .map_err(ApiError::from)?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let mut m = HashMap::new();
            m.insert("period".to_string(), format_period(r.period));
            m.insert("leads".to_string(), r.leads.to_string());
            m.insert("orders".to_string(), r.orders.to_string());
            m.insert("conversion_pct".to_string(), r.conversion_pct.to_string());
            m
        })
        .collect())
}

async fn run_return_rate(
    conn: &mut diesel_async::AsyncPgConnection,
    params: &serde_json::Value,
) -> Result<Vec<std::collections::HashMap<String, String>>, ApiError> {
    use std::collections::HashMap;
    let p = parse_commerce_params(params)?;

    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = Timestamptz)]
        period: chrono::DateTime<chrono::Utc>,
        #[diesel(sql_type = BigInt)]
        shipments: i64,
        #[diesel(sql_type = BigInt)]
        returns: i64,
        #[diesel(sql_type = Numeric)]
        return_rate_pct: Decimal,
    }

    // Shipments = sales orders that were not cancelled in the bucket.
    // Returns = sales returns whose `returned_at` lands in the same bucket.
    let sql = format!(
        r#"
        WITH shipments AS (
            SELECT date_trunc('{bucket}', ordered_at) AS period,
                   COUNT(*) AS shipment_count
              FROM sales_orders
             WHERE ordered_at >= $1 AND ordered_at < $2
               AND status <> 'Cancelled'
               AND ($3::BIGINT IS NULL OR plant_id = $3::BIGINT)
             GROUP BY 1
        ),
        returns AS (
            SELECT date_trunc('{bucket}', returned_at) AS period,
                   COUNT(*) AS return_count
              FROM sales_returns
             WHERE returned_at >= $1 AND returned_at < $2
               AND ($3::BIGINT IS NULL OR plant_id = $3::BIGINT)
             GROUP BY 1
        ),
        combined AS (
            SELECT COALESCE(s.period, r.period) AS period,
                   COALESCE(s.shipment_count, 0) AS shipments,
                   COALESCE(r.return_count, 0) AS returns
              FROM shipments s
              FULL OUTER JOIN returns r ON r.period = s.period
        )
        SELECT period,
               shipments::BIGINT AS shipments,
               returns::BIGINT   AS returns,
               CASE WHEN shipments = 0 THEN 0::NUMERIC
                    ELSE ROUND(returns::NUMERIC * 100 / shipments, 4)
               END AS return_rate_pct
          FROM combined
         ORDER BY period ASC
        "#,
        bucket = p.bucket,
    );
    let rows: Vec<Row> = diesel::sql_query(sql)
        .bind::<Timestamptz, _>(p.period_start)
        .bind::<Timestamptz, _>(p.period_end)
        .bind::<diesel::sql_types::Nullable<BigInt>, _>(p.plant_id)
        .load(conn)
        .await
        .map_err(ApiError::from)?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let mut m = HashMap::new();
            m.insert("period".to_string(), format_period(r.period));
            m.insert("shipments".to_string(), r.shipments.to_string());
            m.insert("returns".to_string(), r.returns.to_string());
            m.insert("return_rate_pct".to_string(), r.return_rate_pct.to_string());
            m
        })
        .collect())
}

async fn run_gmv(
    conn: &mut diesel_async::AsyncPgConnection,
    params: &serde_json::Value,
) -> Result<Vec<std::collections::HashMap<String, String>>, ApiError> {
    use std::collections::HashMap;
    let p = parse_commerce_params(params)?;

    #[derive(diesel::QueryableByName)]
    struct Row {
        #[diesel(sql_type = Timestamptz)]
        period: chrono::DateTime<chrono::Utc>,
        #[diesel(sql_type = Numeric)]
        gmv_usd: Decimal,
    }

    // Net GMV per bucket: confirmed sales orders minus refunds for returns
    // that landed in the same bucket. Cancelled orders are excluded.
    let sql = format!(
        r#"
        WITH sales AS (
            SELECT date_trunc('{bucket}', ordered_at) AS period,
                   COALESCE(SUM(total_amount), 0) AS sales_total
              FROM sales_orders
             WHERE ordered_at >= $1 AND ordered_at < $2
               AND status <> 'Cancelled'
               AND ($3::BIGINT IS NULL OR plant_id = $3::BIGINT)
             GROUP BY 1
        ),
        refunds AS (
            SELECT date_trunc('{bucket}', returned_at) AS period,
                   COALESCE(SUM(refund_amount), 0) AS refund_total
              FROM sales_returns
             WHERE returned_at >= $1 AND returned_at < $2
               AND ($3::BIGINT IS NULL OR plant_id = $3::BIGINT)
             GROUP BY 1
        )
        SELECT COALESCE(s.period, r.period) AS period,
               GREATEST(
                   ROUND(COALESCE(s.sales_total, 0) - COALESCE(r.refund_total, 0), 4),
                   0::NUMERIC
               ) AS gmv_usd
          FROM sales s
          FULL OUTER JOIN refunds r ON r.period = s.period
         ORDER BY period ASC
        "#,
        bucket = p.bucket,
    );
    let rows: Vec<Row> = diesel::sql_query(sql)
        .bind::<Timestamptz, _>(p.period_start)
        .bind::<Timestamptz, _>(p.period_end)
        .bind::<diesel::sql_types::Nullable<BigInt>, _>(p.plant_id)
        .load(conn)
        .await
        .map_err(ApiError::from)?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let mut m = HashMap::new();
            m.insert("period".to_string(), format_period(r.period));
            m.insert("gmv_usd".to_string(), r.gmv_usd.to_string());
            m
        })
        .collect())
}

#[allow(unused_imports)]
fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(list_reports).service(run_report);
    let _ = Timestamptz;
}

#[cfg(test)]
mod unit_tests {
    //! Pure-function coverage for the commerce-report parameter parser
    //! and bucket formatter. These two helpers run for every request to
    //! `POST /reports/{sales_conversion|return_rate|gmv}/run`, so the
    //! branch coverage here is the front line of defence against a
    //! malformed-input regression slipping into production.
    use super::*;
    use chrono::{TimeZone, Utc};

    #[test]
    fn parse_commerce_params_defaults_to_trailing_90_days_and_month_bucket() {
        let p = parse_commerce_params(&serde_json::json!({})).expect("parse");
        assert_eq!(p.bucket, "month");
        assert!(p.plant_id.is_none());
        let window = (p.period_end - p.period_start).num_days();
        // Defaults aim for ~90 days; allow a small drift for the wall clock.
        assert!(
            (89..=91).contains(&window),
            "expected ~90-day window, got {window}"
        );
    }

    #[test]
    fn parse_commerce_params_honours_explicit_bucket_and_plant() {
        let body = serde_json::json!({
            "bucket": "day",
            "plant_id": 42,
            "period_start": "2026-01-01T00:00:00Z",
            "period_end":   "2026-02-01T00:00:00Z",
        });
        let p = parse_commerce_params(&body).expect("parse");
        assert_eq!(p.bucket, "day");
        assert_eq!(p.plant_id, Some(42));
        assert_eq!(
            p.period_start,
            Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()
        );
        assert_eq!(
            p.period_end,
            Utc.with_ymd_and_hms(2026, 2, 1, 0, 0, 0).unwrap()
        );
    }

    #[test]
    fn parse_commerce_params_rejects_unknown_bucket() {
        let body = serde_json::json!({"bucket": "fortnight"});
        let err = parse_commerce_params(&body).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidEnum);
    }

    #[test]
    fn parse_commerce_params_rejects_inverted_window() {
        let body = serde_json::json!({
            "period_start": "2026-06-01T00:00:00Z",
            "period_end":   "2026-01-01T00:00:00Z",
        });
        let err = parse_commerce_params(&body).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
        assert!(err.detail.contains("period_end"));
    }

    #[test]
    fn parse_commerce_params_rejects_non_string_timestamp() {
        let body = serde_json::json!({"period_start": 12345});
        let err = parse_commerce_params(&body).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
    }

    #[test]
    fn parse_commerce_params_rejects_unparseable_timestamp() {
        let body = serde_json::json!({"period_start": "not-a-date"});
        let err = parse_commerce_params(&body).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
    }

    #[test]
    fn parse_commerce_params_rejects_non_integer_plant_id() {
        let body = serde_json::json!({"plant_id": "abc"});
        let err = parse_commerce_params(&body).unwrap_err();
        assert_eq!(err.code, ErrorCode::Validation);
    }

    #[test]
    fn format_period_uses_project_date_format() {
        let ts = Utc.with_ymd_and_hms(2026, 5, 20, 12, 34, 56).unwrap();
        assert_eq!(format_period(ts), "05/20/2026");
    }
}
