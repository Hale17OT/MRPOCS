//! Phase 9 finance endpoints.
//!
//! * Cost rollup: BOM-driven material + routing-driven labour + overhead.
//! * Variance recording per production order.
//! * Journal voucher posting from approved operational events. Every voucher
//!   line carries `source_doc_type` + `source_doc_id` for traceability.
//!
//! Per resolution §9 the engine only posts from completed/approved events;
//! planning data never posts.

use actix_web::{get, post, web, HttpResponse};
use chrono::{NaiveDate, Utc};
use diesel_async::scoped_futures::ScopedFutureExt;
use diesel_async::AsyncConnection;
use mrp_auth::{Action, Domain, Permission};
use mrp_common::error::{ApiError, ErrorCode};
use mrp_storage::models::finance::*;
use mrp_storage::repos::finance as fin_repo;
use mrp_storage::repos::items as items_repo;
use mrp_storage::repos::production as prod_repo;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use utoipa::ToSchema;
use validator::Validate;

use crate::middleware::Principal;
use crate::AppState;

const MAX_ROLLUP_DEPTH: u8 = 15;

// --------------------------------------------------------------------------
// Cost rollup
// --------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct RollupRequest {
    pub item_id: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RollupView {
    pub rollup: CostRollup,
    pub breakdown: serde_json::Value,
}

#[utoipa::path(
    post, path = "/finance/cost-rollup", tag = "finance",
    security(("bearer" = [])),
    request_body = RollupRequest,
    responses(
        (status = 201, description = "Cost rollup snapshot stored.", body = RollupView),
        (status = 404, description = "Item not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/finance/cost-rollup")]
pub async fn post_rollup(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<RollupRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Finance, Action::Write))?;
    body.validate()?;
    let item_id = body.into_inner().item_id;
    let mut conn = state.pool.get().await.map_err(pool_err)?;

    let (material, labour, overhead, detail, bom_id, routing_id) =
        compute_rollup(&mut conn, item_id, 0).await?;
    let total = material + labour + overhead;
    let material = material.round_dp(4);
    let labour = labour.round_dp(4);
    let overhead = overhead.round_dp(4);
    let total = total.round_dp(4);
    // Seal the cost-rollup amounts before insert.
    let sealed = seal_amount(
        state.keyring.as_ref(),
        &json!({
            "item_id": item_id,
            "material_cost": material,
            "labour_cost": labour,
            "overhead_cost": overhead,
            "total_cost": total,
        }),
    )?;
    let row = fin_repo::insert_cost_rollup(
        &mut conn,
        NewCostRollup {
            item_id,
            material_cost: material,
            labour_cost: labour,
            overhead_cost: overhead,
            total_cost: total,
            bom_id,
            routing_id,
            detail: detail.clone(),
            seal_key_version: Some(sealed.key_version),
            seal_wrap_nonce: Some(sealed.wrap_nonce.as_slice()),
            seal_wrapped_dek: Some(sealed.wrapped_dek.as_slice()),
            seal_payload_nonce: Some(sealed.payload_nonce.as_slice()),
            seal_ciphertext: Some(sealed.ciphertext.as_slice()),
        },
    )
    .await
    .map_err(ApiError::from)?;
    Ok(HttpResponse::Created().json(RollupView { rollup: row, breakdown: detail }))
}

/// Recursive cost rollup. Material = standard_cost for purchased items, or
/// sum over BOM components for produced items. Labour and overhead are
/// summed from active routing operations multiplied by work-center rates.
fn compute_rollup<'a>(
    tx: &'a mut diesel_async::AsyncPgConnection,
    item_id: i64,
    depth: u8,
) -> std::pin::Pin<Box<dyn std::future::Future<
    Output = Result<(Decimal, Decimal, Decimal, serde_json::Value, Option<i64>, Option<i64>), ApiError>,
> + Send + 'a>> {
    Box::pin(async move {
        if depth > MAX_ROLLUP_DEPTH {
            return Err(ApiError::new(
                ErrorCode::Conflict,
                format!("rollup depth exceeded {MAX_ROLLUP_DEPTH} levels"),
            ));
        }
        let item = items_repo::find_item(tx, item_id)
            .await
            .map_err(ApiError::from)?
            .ok_or_else(|| ApiError::not_found("item"))?;
        // Find active BOM (if any) for material rollup.
        use diesel::prelude::*;
        use diesel_async::RunQueryDsl;
        use mrp_storage::schema::{bom_components, boms, routing_operations, routings, work_centers};
        let bom = boms::table
            .filter(boms::deleted_at.is_null())
            .filter(boms::parent_item_id.eq(item_id))
            .filter(boms::status.eq("Active"))
            .select(mrp_storage::models::items::Bom::as_select())
            .first(tx)
            .await
            .optional()
            .map_err(ApiError::from)?;

        let mut material = Decimal::ZERO;
        let mut labour = Decimal::ZERO;
        let mut overhead = Decimal::ZERO;
        let mut breakdown_components = Vec::new();

        if let Some(b) = &bom {
            let comps = bom_components::table
                .filter(bom_components::deleted_at.is_null())
                .filter(bom_components::bom_id.eq(b.id))
                .order(bom_components::sequence.asc())
                .select(mrp_storage::models::items::BomComponent::as_select())
                .load(tx)
                .await
                .map_err(ApiError::from)?;
            for c in &comps {
                let (m, l, o, _, _, _) = compute_rollup(tx, c.child_item_id, depth + 1).await?;
                let child_unit = m + l + o;
                let scrap_factor = Decimal::ONE + (c.scrap_pct / Decimal::from(100));
                let qty_per_with_scrap = c.quantity_per * scrap_factor;
                let line_cost = (child_unit * qty_per_with_scrap).round_dp(4);
                material += line_cost;
                breakdown_components.push(json!({
                    "child_item_id": c.child_item_id,
                    "quantity_per": c.quantity_per,
                    "scrap_pct": c.scrap_pct,
                    "child_unit_cost": child_unit.round_dp(4),
                    "line_cost": line_cost,
                }));
            }
        } else {
            // Leaf item — use standard cost as material cost.
            material = item.standard_cost;
        }

        // Active routing for labour + overhead.
        let routing = routings::table
            .filter(routings::deleted_at.is_null())
            .filter(routings::item_id.eq(item_id))
            .filter(routings::status.eq("Active"))
            .select(mrp_storage::models::items::Routing::as_select())
            .first(tx)
            .await
            .optional()
            .map_err(ApiError::from)?;
        let mut breakdown_ops = Vec::new();
        if let Some(r) = &routing {
            let ops = routing_operations::table
                .inner_join(work_centers::table.on(routing_operations::work_center_id.eq(work_centers::id)))
                .filter(routing_operations::deleted_at.is_null())
                .filter(routing_operations::routing_id.eq(r.id))
                .order(routing_operations::sequence.asc())
                .select((
                    mrp_storage::models::items::RoutingOperation::as_select(),
                    mrp_storage::models::org::WorkCenter::as_select(),
                ))
                .load::<(
                    mrp_storage::models::items::RoutingOperation,
                    mrp_storage::models::org::WorkCenter,
                )>(tx)
                .await
                .map_err(ApiError::from)?;
            for (op, wc) in &ops {
                // Convert minutes to hours.
                let setup_hr = (op.setup_minutes / Decimal::from(60)).round_dp(4);
                let run_hr = (op.run_minutes_per_unit / Decimal::from(60)).round_dp(4);
                let labour_line = ((setup_hr + run_hr) * wc.labour_rate_per_hour).round_dp(4);
                let overhead_line = ((setup_hr + run_hr) * wc.overhead_rate_per_hour).round_dp(4);
                labour += labour_line;
                overhead += overhead_line;
                breakdown_ops.push(json!({
                    "operation_id": op.id,
                    "work_center_id": wc.id,
                    "labour_rate": wc.labour_rate_per_hour,
                    "overhead_rate": wc.overhead_rate_per_hour,
                    "labour_cost": labour_line,
                    "overhead_cost": overhead_line,
                }));
            }
        }

        let detail = json!({
            "item_id": item_id,
            "bom_id": bom.as_ref().map(|b| b.id),
            "routing_id": routing.as_ref().map(|r| r.id),
            "depth": depth,
            "material_components": breakdown_components,
            "routing_operations": breakdown_ops,
        });
        Ok((
            material,
            labour,
            overhead,
            detail,
            bom.map(|b| b.id),
            routing.map(|r| r.id),
        ))
    })
}

// --------------------------------------------------------------------------
// Journal vouchers
// --------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct PostVoucherRequest {
    #[serde(with = "mrp_common::datetime::date")]
    pub voucher_date: NaiveDate,
    #[validate(length(min = 1, max = 500))]
    pub description: String,
    #[validate(length(min = 1, max = 64))]
    pub source_doc_type: String,
    pub source_doc_id: i64,
    pub lines: Vec<VoucherLineRequest>,
}

#[derive(Debug, Deserialize, Validate, ToSchema, Clone)]
pub struct VoucherLineRequest {
    pub account_code: String,
    pub debit: Option<Decimal>,
    pub credit: Option<Decimal>,
    #[validate(length(max = 500))]
    pub memo: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VoucherView {
    pub voucher: JournalVoucher,
    pub lines: Vec<JournalVoucherLine>,
}

#[utoipa::path(
    post, path = "/finance/journal-vouchers", tag = "finance",
    security(("bearer" = [])),
    request_body = PostVoucherRequest,
    responses(
        (status = 201, description = "Voucher posted.", body = VoucherView),
        (status = 400, description = "Debits do not balance credits.", body = mrp_common::error::ProblemDetails),
    )
)]
#[post("/finance/journal-vouchers")]
pub async fn post_voucher(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<PostVoucherRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Finance, Action::Post))?;
    body.validate()?;
    let req = body.into_inner();
    if req.lines.len() < 2 {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "voucher must have at least two lines",
        ));
    }
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let user_id = principal.user_id;
    let keyring_arc = state.keyring.clone();

    let result = (&mut *conn)
        .transaction::<_, ApiError, _>(|tx| {
            let req = req.clone_for_tx();
            let keyring = keyring_arc.clone();
            async move {
                let keyring = keyring.as_ref();
                // Validate lines and resolve account codes.
                let mut resolved_lines: Vec<(i32, i64, Decimal, Decimal, String)> = Vec::new();
                let mut total_debit = Decimal::ZERO;
                let mut total_credit = Decimal::ZERO;
                for (idx, l) in req.lines.iter().enumerate() {
                    let line_no = (idx + 1) as i32;
                    let debit = l.debit.unwrap_or(Decimal::ZERO);
                    let credit = l.credit.unwrap_or(Decimal::ZERO);
                    if debit < Decimal::ZERO || credit < Decimal::ZERO {
                        return Err(ApiError::new(
                            ErrorCode::Validation,
                            "debit and credit must be >= 0",
                        ));
                    }
                    if (debit > Decimal::ZERO) == (credit > Decimal::ZERO) {
                        return Err(ApiError::new(
                            ErrorCode::Validation,
                            "each line must have exactly one of debit or credit set",
                        ));
                    }
                    total_debit += debit;
                    total_credit += credit;
                    let account = fin_repo::find_account_by_code(tx, &l.account_code)
                        .await
                        .map_err(ApiError::from)?
                        .ok_or_else(|| {
                            ApiError::new(
                                ErrorCode::Validation,
                                format!("GL account code '{}' not found", l.account_code),
                            )
                        })?;
                    resolved_lines.push((
                        line_no,
                        account.id,
                        debit,
                        credit,
                        l.memo.clone().unwrap_or_default(),
                    ));
                }
                if total_debit != total_credit {
                    return Err(ApiError::new(
                        ErrorCode::Validation,
                        format!(
                            "debits {total_debit} do not balance credits {total_credit}"
                        ),
                    ));
                }
                let seq = fin_repo::next_voucher_number(tx).await.map_err(ApiError::from)? + 1;
                let voucher_number = format!("JV-{:08}", seq);
                let voucher = fin_repo::insert_voucher(
                    tx,
                    NewJournalVoucher {
                        voucher_number: &voucher_number,
                        voucher_date: req.voucher_date,
                        description: &req.description,
                        source_doc_type: &req.source_doc_type,
                        source_doc_id: req.source_doc_id,
                        status: "Posted",
                        posted_by: Some(user_id),
                    },
                )
                .await
                .map_err(ApiError::from)?;
                let mut line_rows = Vec::new();
                for (line_no, account_id, debit, credit, memo) in &resolved_lines {
                    // Build the inline envelope before the insert so
                    // the row carries its own tamper evidence on disk
                    // from the moment it is written.
                    let payload = json!({
                        "voucher_id": voucher.id,
                        "line_number": *line_no,
                        "debit": *debit,
                        "credit": *credit,
                    });
                    let sealed = seal_amount(keyring, &payload)?;
                    let row = fin_repo::insert_voucher_line(
                        tx,
                        NewJournalVoucherLine {
                            voucher_id: voucher.id,
                            line_number: *line_no,
                            account_id: *account_id,
                            debit: *debit,
                            credit: *credit,
                            memo,
                            seal_key_version: Some(sealed.key_version),
                            seal_wrap_nonce: Some(sealed.wrap_nonce.as_slice()),
                            seal_wrapped_dek: Some(sealed.wrapped_dek.as_slice()),
                            seal_payload_nonce: Some(sealed.payload_nonce.as_slice()),
                            seal_ciphertext: Some(sealed.ciphertext.as_slice()),
                        },
                    )
                    .await
                    .map_err(ApiError::from)?;
                    line_rows.push(row);
                }
                Ok(VoucherView {
                    voucher,
                    lines: line_rows,
                })
            }
            .scope_boxed()
        })
        .await?;
    Ok(HttpResponse::Created().json(result))
}

#[utoipa::path(
    get, path = "/finance/journal-vouchers/{id}", tag = "finance",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "Voucher id")),
    responses(
        (status = 200, description = "Voucher with lines.", body = VoucherView),
        (status = 404, description = "Not found.", body = mrp_common::error::ProblemDetails),
    )
)]
#[get("/finance/journal-vouchers/{id}")]
pub async fn get_voucher(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Finance, Action::Read))?;
    let id = path.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let voucher = fin_repo::find_voucher(&mut conn, id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("journal voucher"))?;
    let lines = fin_repo::list_voucher_lines(&mut conn, id)
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(VoucherView { voucher, lines }))
}

// --------------------------------------------------------------------------
// Variances
// --------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate, ToSchema)]
pub struct PostVarianceRequest {
    pub production_order_id: i64,
    pub material_actual: Option<Decimal>,
    pub labour_actual: Option<Decimal>,
    pub overhead_actual: Option<Decimal>,
}

#[utoipa::path(
    post, path = "/finance/variances", tag = "finance",
    security(("bearer" = [])),
    request_body = PostVarianceRequest,
    responses((status = 201, description = "Variance records posted."))
)]
#[post("/finance/variances")]
pub async fn post_variance(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<PostVarianceRequest>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Finance, Action::Post))?;
    body.validate()?;
    let req = body.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let order = prod_repo::find_order(&mut conn, req.production_order_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| ApiError::not_found("production order"))?;
    let rollup = fin_repo::latest_cost_rollup(&mut conn, order.item_id)
        .await
        .map_err(ApiError::from)?
        .ok_or_else(|| {
            ApiError::new(
                ErrorCode::Conflict,
                "no cost rollup exists for the production order's item; run /finance/cost-rollup first",
            )
        })?;
    let std_material = (rollup.material_cost * order.quantity_completed).round_dp(2);
    let std_labour = (rollup.labour_cost * order.quantity_completed).round_dp(2);
    let std_overhead = (rollup.overhead_cost * order.quantity_completed).round_dp(2);
    let mut posted: HashMap<String, VarianceRecord> = HashMap::new();
    for (kind, std_amount, actual_opt) in [
        ("Material", std_material, req.material_actual),
        ("Labour", std_labour, req.labour_actual),
        ("Overhead", std_overhead, req.overhead_actual),
    ] {
        let actual = actual_opt.unwrap_or(std_amount);
        let variance = (actual - std_amount).round_dp(2);
        let sealed = seal_amount(
            state.keyring.as_ref(),
            &json!({
                "production_order_id": req.production_order_id,
                "variance_kind": kind,
                "standard_amount": std_amount,
                "actual_amount": actual,
                "variance": variance,
            }),
        )?;
        let row = fin_repo::insert_variance(
            &mut conn,
            NewVarianceRecord {
                production_order_id: req.production_order_id,
                variance_kind: kind,
                standard_amount: std_amount,
                actual_amount: actual,
                variance,
                voucher_id: None,
                seal_key_version: Some(sealed.key_version),
                seal_wrap_nonce: Some(sealed.wrap_nonce.as_slice()),
                seal_wrapped_dek: Some(sealed.wrapped_dek.as_slice()),
                seal_payload_nonce: Some(sealed.payload_nonce.as_slice()),
                seal_ciphertext: Some(sealed.ciphertext.as_slice()),
            },
        )
        .await
        .map_err(ApiError::from)?;
        posted.insert(kind.into(), row);
    }
    Ok(HttpResponse::Created().json(posted))
}

#[utoipa::path(
    get, path = "/finance/variances/{po_id}", tag = "finance",
    security(("bearer" = [])),
    params(("po_id" = i64, Path, description = "Production order id")),
    responses((status = 200, description = "Variances for the production order."))
)]
#[get("/finance/variances/{po_id}")]
pub async fn list_variances(
    state: web::Data<AppState>,
    principal: Principal,
    path: web::Path<i64>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Finance, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = fin_repo::list_variances_for_order(&mut conn, path.into_inner())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

#[utoipa::path(
    get, path = "/finance/ar-invoices", tag = "finance",
    security(("bearer" = [])),
    params(mrp_common::pagination::PageParams),
    responses((status = 200, description = "Paginated AR invoices."))
)]
#[get("/finance/ar-invoices")]
pub async fn list_ar_invoices(
    state: web::Data<AppState>,
    principal: Principal,
    page: web::Query<mrp_common::pagination::PageParams>,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Finance, Action::Read))?;
    let page = page
        .into_inner()
        .resolve(mrp_common::pagination::PaginationLimits::default())?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let (rows, total) = fin_repo::list_ar_invoices(&mut conn, page.offset(), page.limit())
        .await
        .map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(mrp_common::pagination::PageResponse::new(rows, &page, total)))
}

// --------------------------------------------------------------------------
// Order auto-cancel sweep (Phase 12).
// --------------------------------------------------------------------------

#[derive(Debug, Deserialize, Validate, ToSchema, Default)]
pub struct SweepAutoCancelRequest {
    /// Optional override for the timeout (minutes). When absent, the
    /// `order.auto_cancel_timeout_minutes` system parameter is used.
    #[validate(range(min = 1, max = 525_600))]
    pub timeout_minutes_override: Option<i64>,
    /// Dry-run: report the matching orders without cancelling them.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SweepAutoCancelResult {
    pub timeout_minutes: i64,
    pub matched: Vec<i64>,
    pub cancelled: Vec<i64>,
    pub dry_run: bool,
}

#[utoipa::path(
    post, path = "/system/orders/auto-cancel", tag = "system",
    security(("bearer" = [])),
    request_body = SweepAutoCancelRequest,
    responses(
        (status = 200, description = "Sweep result.", body = SweepAutoCancelResult),
    )
)]
#[post("/system/orders/auto-cancel")]
pub async fn sweep_auto_cancel(
    state: web::Data<AppState>,
    principal: Principal,
    body: web::Json<SweepAutoCancelRequest>,
) -> Result<HttpResponse, ApiError> {
    // Production-grade configure-style operation: requires elevated
    // privileges, not generic write. The sweep mutates many orders so
    // it is gated behind `system:configure` (held by SystemAdmin).
    principal.require(Permission::new(Domain::System, Action::Configure))?;
    body.validate()?;
    let req = body.into_inner();
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    // Resolve timeout: explicit override > system parameter > 30.
    let timeout_minutes = if let Some(m) = req.timeout_minutes_override {
        m
    } else {
        let row = mrp_storage::repos::system_params::find_by_code(
            &mut conn,
            "order.auto_cancel_timeout_minutes",
        )
        .await
        .map_err(ApiError::from)?;
        row.and_then(|p| p.value.as_i64()).unwrap_or(30)
    };
    if timeout_minutes <= 0 {
        return Err(ApiError::new(
            ErrorCode::Validation,
            "timeout_minutes must be > 0",
        ));
    }
    let cutoff = Utc::now() - chrono::Duration::minutes(timeout_minutes);

    // Find stale Planned / PendingApproval production orders.
    use diesel::prelude::*;
    use diesel_async::RunQueryDsl;
    use mrp_storage::schema::production_orders;
    let stale_ids: Vec<i64> = production_orders::table
        .filter(production_orders::status.eq_any(["Planned", "PendingApproval"]))
        .filter(production_orders::cancelled_at.is_null())
        .filter(production_orders::created_at.lt(cutoff))
        .select(production_orders::id)
        .load::<i64>(&mut conn)
        .await
        .map_err(ApiError::from)?;

    if req.dry_run {
        return Ok(HttpResponse::Ok().json(SweepAutoCancelResult {
            timeout_minutes,
            matched: stale_ids.clone(),
            cancelled: Vec::new(),
            dry_run: true,
        }));
    }

    let now = Utc::now();
    let reason = format!(
        "auto-cancelled after {timeout_minutes} minutes idle in non-final status"
    );
    let mut cancelled = Vec::with_capacity(stale_ids.len());
    for id in &stale_ids {
        let affected = diesel::update(
            production_orders::table
                .filter(production_orders::id.eq(*id))
                .filter(production_orders::cancelled_at.is_null())
                .filter(production_orders::status.eq_any(["Planned", "PendingApproval"])),
        )
        .set((
            production_orders::status.eq("Cancelled"),
            production_orders::cancelled_at.eq(now),
            production_orders::cancel_reason.eq(reason.clone()),
            production_orders::updated_at.eq(now),
            production_orders::closed_at.eq(now),
        ))
        .execute(&mut conn)
        .await
        .map_err(ApiError::from)?;
        if affected > 0 {
            cancelled.push(*id);
            mrp_storage::repos::audit::record(
                &mut conn,
                mrp_storage::repos::audit::NewAuditEvent {
                    actor_user_id: Some(principal.user_id),
                    actor_label: Some("system.auto_cancel"),
                    table_name: "production_orders",
                    record_pk: &id.to_string(),
                    action: "cancel",
                    before_data: None,
                    after_data: Some(serde_json::json!({
                        "reason": reason,
                        "timeout_minutes": timeout_minutes,
                    })),
                    request_id: None,
                    ip_address: None,
                },
            )
            .await;
        }
    }
    Ok(HttpResponse::Ok().json(SweepAutoCancelResult {
        timeout_minutes,
        matched: stale_ids,
        cancelled,
        dry_run: false,
    }))
}

#[utoipa::path(
    get, path = "/finance/gl-accounts", tag = "finance",
    security(("bearer" = [])),
    responses((status = 200, description = "Baseline chart of accounts."))
)]
#[get("/finance/gl-accounts")]
pub async fn list_gl_accounts(
    state: web::Data<AppState>,
    principal: Principal,
) -> Result<HttpResponse, ApiError> {
    principal.require(Permission::new(Domain::Finance, Action::Read))?;
    let mut conn = state.pool.get().await.map_err(pool_err)?;
    let rows = fin_repo::list_accounts(&mut conn).await.map_err(ApiError::from)?;
    Ok(HttpResponse::Ok().json(rows))
}

impl PostVoucherRequest {
    fn clone_for_tx(&self) -> Self {
        Self {
            voucher_date: self.voucher_date,
            description: self.description.clone(),
            source_doc_type: self.source_doc_type.clone(),
            source_doc_id: self.source_doc_id,
            lines: self.lines.clone(),
        }
    }
}

fn pool_err(e: bb8::RunError<diesel_async::pooled_connection::PoolError>) -> ApiError {
    ApiError::new(ErrorCode::DependencyUnavailable, format!("pool: {e}"))
}

pub fn configure(cfg: &mut web::ServiceConfig) {
    cfg.service(post_rollup)
        .service(post_voucher)
        .service(get_voucher)
        .service(post_variance)
        .service(list_variances)
        .service(list_gl_accounts)
        .service(list_ar_invoices)
        .service(sweep_auto_cancel);
}

/// Seal a JSON-encoded amount payload under the master KEK and return
/// the raw [`mrp_crypto::SealedPayload`] so the caller can copy the
/// envelope bytes into the row's `seal_*` columns on the same INSERT.
///
/// This is the canonical entry point for finance writes. Pair it with
/// [`fill_amount_seal`] inside an `Insertable` builder to keep every
/// monetary row self-contained (envelope + plaintext) and avoid a
/// two-step insert + update.
pub(crate) fn seal_amount(
    keyring: &mrp_crypto::KeyRing,
    payload: &serde_json::Value,
) -> Result<mrp_crypto::SealedPayload, ApiError> {
    mrp_crypto::seal_string(keyring, &payload.to_string())
        .map_err(|e| ApiError::new(ErrorCode::CryptoError, format!("seal: {e}")))
}

/// Seal-and-insert helper for journal voucher lines. Every monetary
/// row in `journal_voucher_lines` MUST be written through this
/// function (or directly with seal_amount + NewJournalVoucherLine), so
/// the inline `seal_*` columns are never NULL on new writes.
pub(crate) async fn insert_sealed_voucher_line(
    keyring: &mrp_crypto::KeyRing,
    conn: &mut diesel_async::AsyncPgConnection,
    voucher_id: i64,
    line_number: i32,
    account_id: i64,
    debit: rust_decimal::Decimal,
    credit: rust_decimal::Decimal,
    memo: &str,
) -> Result<mrp_storage::models::finance::JournalVoucherLine, ApiError> {
    let payload = json!({
        "voucher_id": voucher_id,
        "line_number": line_number,
        "debit": debit,
        "credit": credit,
    });
    let sealed = seal_amount(keyring, &payload)?;
    fin_repo::insert_voucher_line(
        conn,
        mrp_storage::models::finance::NewJournalVoucherLine {
            voucher_id,
            line_number,
            account_id,
            debit,
            credit,
            memo,
            seal_key_version: Some(sealed.key_version),
            seal_wrap_nonce: Some(sealed.wrap_nonce.as_slice()),
            seal_wrapped_dek: Some(sealed.wrapped_dek.as_slice()),
            seal_payload_nonce: Some(sealed.payload_nonce.as_slice()),
            seal_ciphertext: Some(sealed.ciphertext.as_slice()),
        },
    )
    .await
    .map_err(ApiError::from)
}

/// Re-seal a supplied plaintext payload and compare against the row's
/// envelope columns. Used by auditors to detect tampering of any of
/// the plaintext amount columns. Returns `Err(Conflict)` on mismatch
/// (treat as tampered: refuse to act on the row).
#[allow(dead_code)]
pub(crate) fn verify_amount_seal(
    keyring: &mrp_crypto::KeyRing,
    sealed: &mrp_crypto::SealedPayload,
    expected: &serde_json::Value,
) -> Result<(), ApiError> {
    let plaintext = mrp_crypto::open_string(keyring, sealed)
        .map_err(|e| ApiError::new(ErrorCode::CryptoError, format!("open: {e}")))?;
    let sealed_value: serde_json::Value = serde_json::from_str(&plaintext)
        .map_err(|e| ApiError::new(ErrorCode::CryptoError, format!("decode: {e}")))?;
    if &sealed_value != expected {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            "amount envelope mismatch — plaintext tampered".to_string(),
        ));
    }
    Ok(())
}
