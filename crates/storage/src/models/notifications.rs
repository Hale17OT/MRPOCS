//! Phase 10 notification models.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;
use utoipa::ToSchema;

use crate::schema::*;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize, ToSchema)]
#[diesel(table_name = notifications)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Notification {
    pub id: i64,
    pub user_id: i64,
    pub kind: String,
    pub subject: String,
    pub body: String,
    pub data: serde_json::Value,
    pub severity: String,
    #[serde(with = "mrp_common::datetime::datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "mrp_common::datetime::datetime_opt", default)]
    pub read_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = notifications)]
pub struct NewNotification<'a> {
    pub user_id: i64,
    pub kind: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
    pub data: serde_json::Value,
    pub severity: &'a str,
}
