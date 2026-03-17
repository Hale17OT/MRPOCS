//! Phase 10 report execution log.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = report_executions)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct ReportExecution {
    pub id: i64,
    pub report_code: String,
    pub parameters: serde_json::Value,
    pub requested_by: i64,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub requested_at: DateTime<Utc>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub completed_at: Option<DateTime<Utc>>,
    pub row_count: Option<i32>,
    pub status: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = report_executions)]
pub struct NewReportExecution<'a> {
    pub report_code: &'a str,
    pub parameters: serde_json::Value,
    pub requested_by: i64,
    pub row_count: Option<i32>,
    pub status: &'a str,
    pub completed_at: Option<DateTime<Utc>>,
}
