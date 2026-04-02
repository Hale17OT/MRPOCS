use chrono::{DateTime, Utc};
use diesel::prelude::*;
use diesel_async::{AsyncPgConnection, RunQueryDsl};

use crate::models::notifications::*;
use crate::schema::notifications;

pub async fn insert(
    conn: &mut AsyncPgConnection,
    n: NewNotification<'_>,
) -> QueryResult<Notification> {
    diesel::insert_into(notifications::table)
        .values(&n)
        .returning(Notification::as_returning())
        .get_result(conn)
        .await
}

pub async fn list_for_user(
    conn: &mut AsyncPgConnection,
    user_id: i64,
    unread_only: bool,
    limit: i64,
) -> QueryResult<Vec<Notification>> {
    let mut q = notifications::table
        .filter(notifications::user_id.eq(user_id))
        .into_boxed();
    if unread_only {
        q = q.filter(notifications::read_at.is_null());
    }
    q.order(notifications::created_at.desc())
        .limit(limit)
        .select(Notification::as_select())
        .load(conn)
        .await
}

pub async fn mark_read(
    conn: &mut AsyncPgConnection,
    id: i64,
    user_id: i64,
    at: DateTime<Utc>,
) -> QueryResult<usize> {
    diesel::update(
        notifications::table
            .filter(notifications::id.eq(id))
            .filter(notifications::user_id.eq(user_id))
            .filter(notifications::read_at.is_null()),
    )
    .set(notifications::read_at.eq(at))
    .execute(conn)
    .await
}
