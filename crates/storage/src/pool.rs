//! bb8-managed pool of async Postgres connections.

use diesel_async::pooled_connection::bb8::{Pool, PooledConnection};
use diesel_async::pooled_connection::AsyncDieselConnectionManager;
use diesel_async::AsyncPgConnection;
use thiserror::Error;

pub type DbPool = Pool<AsyncPgConnection>;
pub type DbConn<'a> = PooledConnection<'a, AsyncPgConnection>;

#[derive(Debug, Error)]
pub enum PoolError {
    #[error("failed to build pool: {0}")]
    Build(String),
}

pub async fn build_pool(database_url: &str, max_size: u32) -> Result<DbPool, PoolError> {
    let manager = AsyncDieselConnectionManager::<AsyncPgConnection>::new(database_url);
    Pool::builder()
        .max_size(max_size)
        .build(manager)
        .await
        .map_err(|e| PoolError::Build(e.to_string()))
}
