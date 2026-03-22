//! Repo for the `personnel_secrets` envelope-encryption side table.
//!
//! All callers are expected to construct the sealed payload with
//! `mrp_crypto::seal` before inserting; this layer never touches plaintext.

use chrono::Utc;
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::personnel_secrets::*;
use crate::schema::personnel_secrets;

pub async fn upsert(
    conn: &mut AsyncPgConnection,
    secret: NewPersonnelSecret<'_>,
) -> QueryResult<PersonnelSecret> {
    let now = Utc::now();
    let user_id = secret.user_id;
    let inserted = diesel::insert_into(personnel_secrets::table)
        .values(&secret)
        .on_conflict(personnel_secrets::user_id)
        .do_update()
        .set((
            personnel_secrets::key_version.eq(secret.key_version),
            personnel_secrets::wrap_nonce.eq(secret.wrap_nonce),
            personnel_secrets::wrapped_dek.eq(secret.wrapped_dek),
            personnel_secrets::payload_nonce.eq(secret.payload_nonce),
            personnel_secrets::ciphertext.eq(secret.ciphertext),
            personnel_secrets::updated_at.eq(now),
        ))
        .returning(PersonnelSecret::as_returning())
        .get_result(conn)
        .await
        .optional()?;
    if let Some(row) = inserted {
        return Ok(row);
    }
    personnel_secrets::table
        .filter(personnel_secrets::user_id.eq(user_id))
        .select(PersonnelSecret::as_select())
        .first(conn)
        .await
}

pub async fn find_for_user(
    conn: &mut AsyncPgConnection,
    user_id: i64,
) -> QueryResult<Option<PersonnelSecret>> {
    personnel_secrets::table
        .filter(personnel_secrets::user_id.eq(user_id))
        .select(PersonnelSecret::as_select())
        .first(conn)
        .await
        .optional()
}
