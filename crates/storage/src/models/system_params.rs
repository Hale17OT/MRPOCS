//! Phase 11 system parameter model.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = system_parameters)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct SystemParameter {
    pub id: i64,
    pub code: String,
    pub description: String,
    pub value_type: String,
    pub value: serde_json::Value,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub updated_at: DateTime<Utc>,
    pub updated_by: Option<i64>,
    pub version: i64,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = system_parameters)]
pub struct NewSystemParameter<'a> {
    pub code: &'a str,
    pub description: &'a str,
    pub value_type: &'a str,
    pub value: serde_json::Value,
    pub updated_by: Option<i64>,
}
