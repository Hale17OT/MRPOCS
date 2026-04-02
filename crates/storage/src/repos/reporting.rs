use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::reporting::*;
use crate::schema::report_executions;

pub async fn insert(
    conn: &mut AsyncPgConnection,
    r: NewReportExecution<'_>,
) -> QueryResult<ReportExecution> {
    diesel::insert_into(report_executions::table)
        .values(&r)
        .returning(ReportExecution::as_returning())
        .get_result(conn)
        .await
}
