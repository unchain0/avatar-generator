//! PostgreSQL test helpers shared by unit tests.

use crate::store::{Limits, Store};
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection};
use std::sync::Arc;

fn database_url() -> String {
    std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must point to a PostgreSQL database for tests")
}

fn schema_name() -> String {
    format!("test_{}", uuid::Uuid::now_v7().simple())
}

async fn admin() -> DatabaseConnection {
    Database::connect(database_url().as_str())
        .await
        .expect("connect to the PostgreSQL test database")
}

async fn create_schema(schema: &str) {
    let admin = admin().await;
    admin
        .execute_unprepared(&format!("CREATE SCHEMA \"{schema}\""))
        .await
        .expect("create test schema");
    admin.close().await.ok();
}

fn options(schema: &str) -> ConnectOptions {
    let mut options = ConnectOptions::new(database_url());
    options
        .set_schema_search_path(schema.to_string())
        .max_connections(2)
        .min_connections(1)
        .sqlx_logging(false);
    options
}

/// One migrated PostgreSQL schema per test.
pub struct TestDb {
    pub store: Arc<Store>,
}

impl TestDb {
    pub fn store(&self) -> Arc<Store> {
        self.store.clone()
    }

    pub async fn new(limits: Limits) -> Self {
        let schema = schema_name();
        create_schema(&schema).await;
        let store = Store::connect_with_options(options(&schema), limits)
            .await
            .expect("connect test store");
        Self {
            store: Arc::new(store),
        }
    }
}

/// One connection migrated from scratch in a unique schema.
pub async fn fresh_schema_db() -> DatabaseConnection {
    let schema = schema_name();
    create_schema(&schema).await;
    Database::connect(options(&schema))
        .await
        .expect("connect fresh schema")
}
