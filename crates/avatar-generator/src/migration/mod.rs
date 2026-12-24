//! PostgreSQL migrations for the avatar store.

mod m20261224_000001_create_avatars;

use sea_orm_migration::prelude::*;

/// Migrator applied when the store connects.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(m20261224_000001_create_avatars::Migration)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_apply_roll_back_and_reapply() {
        let db = crate::test_support::fresh_schema_db().await;
        Migrator::up(&db, None).await.expect("apply migrations");
        Migrator::down(&db, None)
            .await
            .expect("roll back migrations");
        Migrator::up(&db, None).await.expect("reapply migrations");
    }
}
