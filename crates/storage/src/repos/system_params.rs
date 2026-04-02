use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::system_params::*;
use crate::schema::system_parameters;

pub async fn upsert(
    conn: &mut AsyncPgConnection,
    p: NewSystemParameter<'_>,
) -> QueryResult<SystemParameter> {
    let code = p.code.to_string();
    let inserted = diesel::insert_into(system_parameters::table)
        .values(&p)
        .on_conflict(system_parameters::code)
        .do_update()
        .set((
            system_parameters::description.eq(p.description.to_string()),
            system_parameters::value_type.eq(p.value_type.to_string()),
            system_parameters::value.eq(p.value.clone()),
            system_parameters::updated_at.eq(Utc::now()),
            system_parameters::updated_by.eq(p.updated_by),
        ))
        .returning(SystemParameter::as_returning())
        .get_result(conn)
        .await
        .optional()?;
    if let Some(row) = inserted {
        return Ok(row);
    }
    system_parameters::table
        .filter(system_parameters::code.eq(code))
        .select(SystemParameter::as_select())
        .first(conn)
        .await
}

pub async fn list(conn: &mut AsyncPgConnection) -> QueryResult<Vec<SystemParameter>> {
    system_parameters::table
        .order(system_parameters::code.asc())
        .select(SystemParameter::as_select())
        .load(conn)
        .await
}

pub async fn find_by_code(
    conn: &mut AsyncPgConnection,
    code: &str,
) -> QueryResult<Option<SystemParameter>> {
    system_parameters::table
        .filter(system_parameters::code.eq(code))
        .select(SystemParameter::as_select())
        .first(conn)
        .await
        .optional()
}

pub async fn set_value(
    conn: &mut AsyncPgConnection,
    code: &str,
    new_value: serde_json::Value,
    by: Option<i64>,
    at: DateTime<Utc>,
) -> QueryResult<Option<SystemParameter>> {
    diesel::update(system_parameters::table.filter(system_parameters::code.eq(code)))
        .set((
            system_parameters::value.eq(new_value),
            system_parameters::updated_at.eq(at),
            system_parameters::updated_by.eq(by),
            system_parameters::version.eq(system_parameters::version + 1),
        ))
        .returning(SystemParameter::as_returning())
        .get_result(conn)
        .await
        .optional()
}
