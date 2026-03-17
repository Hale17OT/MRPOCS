//! Encrypted personnel-PII envelope. One row per user.
//!
//! Mirrors the field layout of [`mrp_crypto::SealedPayload`] so the
//! application can call `seal`/`open` without copying out fields one by
//! one. The columns are aligned with the layout described in
//! `migrations/2026-01-12-000000_data_protection/up.sql`.

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use serde::Serialize;

use crate::schema::personnel_secrets;

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = personnel_secrets)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct PersonnelSecret {
    pub id: i64,
    pub user_id: i64,
    pub key_version: i32,
    #[serde(skip)]
    pub wrap_nonce: Vec<u8>,
    #[serde(skip)]
    pub wrapped_dek: Vec<u8>,
    #[serde(skip)]
    pub payload_nonce: Vec<u8>,
    #[serde(skip)]
    pub ciphertext: Vec<u8>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = personnel_secrets)]
pub struct NewPersonnelSecret<'a> {
    pub user_id: i64,
    pub key_version: i32,
    pub wrap_nonce: &'a [u8],
    pub wrapped_dek: &'a [u8],
    pub payload_nonce: &'a [u8],
    pub ciphertext: &'a [u8],
}
