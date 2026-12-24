//! PostgreSQL-backed persistence through `SeaORM`.

use crate::entity::{avatar, avatar_image};
use crate::migration::Migrator;
use crate::models::{AvatarOptions, AvatarRecord, Background, RoboSet};
use chrono::{DateTime, Utc};
use sea_orm::{
    ColumnTrait, ConnectOptions, ConnectionTrait, Database, DatabaseBackend, DatabaseConnection,
    DatabaseTransaction, DbErr, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QueryResult,
    Set, Statement, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;
use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use uuid::Uuid;

/// Global ceilings enforced by the store.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Maximum live avatar rows.
    pub avatars: usize,
    /// Maximum total PNG bytes across live avatars.
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            avatars: crate::models::MAX_TOTAL_AVATARS,
            bytes: crate::models::MAX_TOTAL_BYTES,
        }
    }
}

/// `SeaORM` store for avatar metadata and PNG bytes.
pub struct Store {
    db: DatabaseConnection,
    limits: Limits,
    pending: Mutex<HashMap<String, usize>>,
}

fn storage_full(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::StorageFull, message.to_string())
}

fn db_error(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn invalid_data(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn record_from_model(model: avatar::Model) -> io::Result<AvatarRecord> {
    let set = RoboSet::parse(&model.set_code).map_err(invalid_data)?;
    let background = Background::parse(&model.background_code).map_err(invalid_data)?;
    let size = u32::try_from(model.size).unwrap_or_default();
    let bytes = u64::try_from(model.bytes).unwrap_or_default();
    Ok(AvatarRecord {
        id: model.id.to_string(),
        seed: model.seed,
        options: AvatarOptions {
            set,
            background,
            size,
        },
        created_at: model.created_at,
        expires_at: model.expires_at,
        bytes,
        session_id: model.session_id,
    })
}

async fn live_totals<C: ConnectionTrait>(
    connection: &C,
    now: DateTime<Utc>,
) -> io::Result<(u64, u64)> {
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT COUNT(*) AS count, COALESCE(SUM(bytes), 0)::BIGINT AS total \
         FROM avatars WHERE expires_at > $1",
        [now.into()],
    );
    let row = connection
        .query_one_raw(statement)
        .await
        .map_err(db_error)?;
    live_totals_from_row(row)
}

fn live_totals_from_row(row: Option<QueryResult>) -> io::Result<(u64, u64)> {
    let row = row.ok_or_else(|| io::Error::other("aggregate query returned no row"))?;
    let count: i64 = row.try_get("", "count").map_err(db_error)?;
    let total: i64 = row.try_get("", "total").map_err(db_error)?;
    Ok((
        u64::try_from(count).unwrap_or_default(),
        u64::try_from(total).unwrap_or_default(),
    ))
}

async fn insert_both<C: ConnectionTrait>(
    connection: &C,
    id: Uuid,
    record: &AvatarRecord,
    bytes: &[u8],
) -> io::Result<()> {
    let size = i32::try_from(record.options.size).unwrap_or_default();
    let stored_bytes = i64::try_from(bytes.len()).unwrap_or_default();
    let avatar = avatar::ActiveModel {
        id: Set(id),
        session_id: Set(record.session_id.clone()),
        seed: Set(record.seed.clone()),
        set_code: Set(record.options.set.as_str().to_string()),
        background_code: Set(record.options.background.as_str().to_string()),
        size: Set(size),
        bytes: Set(stored_bytes),
        created_at: Set(record.created_at),
        expires_at: Set(record.expires_at),
    };
    avatar::Entity::insert(avatar)
        .exec(connection)
        .await
        .map_err(db_error)?;
    let image = avatar_image::ActiveModel {
        avatar_id: Set(id),
        png: Set(bytes.to_vec()),
    };
    avatar_image::Entity::insert(image)
        .exec(connection)
        .await
        .map_err(db_error)?;
    Ok(())
}

impl Store {
    /// Connects to PostgreSQL and applies pending migrations.
    ///
    /// # Errors
    ///
    /// Returns a database error when the connection or migration fails.
    pub async fn connect(database_url: &str, limits: Limits) -> Result<Self, DbErr> {
        let mut options = ConnectOptions::new(database_url.to_string());
        options
            .max_connections(10)
            .min_connections(1)
            .connect_timeout(Duration::from_secs(8))
            .idle_timeout(Duration::from_secs(300))
            .sqlx_logging(true);
        Self::connect_with_options(options, limits).await
    }

    /// Connects with explicit `SeaORM` options and applies pending migrations.
    ///
    /// # Errors
    ///
    /// Returns a database error when the connection or migration fails.
    pub async fn connect_with_options(
        options: ConnectOptions,
        limits: Limits,
    ) -> Result<Self, DbErr> {
        crate::tls::install();
        let db = Database::connect(options).await?;
        Migrator::up(&db, None).await?;
        Ok(Self::with_connection(db, limits))
    }

    /// Wraps an existing `SeaORM` connection and enforces `limits`.
    #[must_use]
    pub fn with_connection(db: DatabaseConnection, limits: Limits) -> Self {
        Self {
            db,
            limits,
            pending: Mutex::new(HashMap::new()),
        }
    }

    /// The underlying `SeaORM` connection.
    #[must_use]
    pub const fn connection(&self) -> &DatabaseConnection {
        &self.db
    }

    /// Persists an avatar's metadata and PNG bytes in one transaction.
    ///
    /// # Errors
    ///
    /// Returns `InvalidInput` for an unusable id, `StorageFull` when a global
    /// ceiling would be crossed, `Other` when the session cap is exceeded, and
    /// a database error when the transaction fails.
    pub async fn save(&self, record: AvatarRecord, bytes: &[u8]) -> io::Result<()> {
        let id = Uuid::parse_str(&record.id)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error.to_string()))?;
        let now = Utc::now();
        let txn = self.db.begin().await.map_err(db_error)?;
        txn.execute_unprepared("SELECT pg_advisory_xact_lock(4242)")
            .await
            .map_err(db_error)?;
        self.check_session_cap(&txn, &record.session_id, now)
            .await?;
        self.check_global_quota(&txn, bytes, now).await?;
        insert_both(&txn, id, &record, bytes).await?;
        txn.commit().await.map_err(db_error)
    }

    async fn check_session_cap(
        &self,
        txn: &DatabaseTransaction,
        session_id: &str,
        now: DateTime<Utc>,
    ) -> io::Result<()> {
        let session_count = avatar::Entity::find()
            .filter(avatar::Column::SessionId.eq(session_id))
            .filter(avatar::Column::ExpiresAt.gt(now))
            .count(txn)
            .await
            .map_err(db_error)?;
        if usize::try_from(session_count).unwrap_or(usize::MAX)
            >= crate::models::MAX_SESSION_AVATARS
        {
            return Err(io::Error::other("session avatar cap exceeded"));
        }
        Ok(())
    }

    async fn check_global_quota(
        &self,
        txn: &DatabaseTransaction,
        bytes: &[u8],
        now: DateTime<Utc>,
    ) -> io::Result<()> {
        let (live_avatars, live_bytes) = live_totals(txn, now).await?;
        let max_avatars = u64::try_from(self.limits.avatars).unwrap_or(u64::MAX);
        if live_avatars.saturating_add(1) > max_avatars {
            return Err(storage_full("avatar count quota reached"));
        }
        let new_bytes = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if live_bytes.saturating_add(new_bytes) > self.limits.bytes {
            return Err(storage_full("avatar byte quota reached"));
        }
        Ok(())
    }

    /// Refuse a batch before its render when the global avatar ceiling is
    /// already reached. Expired rows do not count.
    ///
    /// # Errors
    ///
    /// Returns `StorageFull` when `additional` live avatars would exceed the
    /// global avatar ceiling, or a database error.
    pub async fn can_admit(&self, additional: usize) -> io::Result<()> {
        let (live, _) = live_totals(&self.db, Utc::now()).await?;
        let max_avatars = u64::try_from(self.limits.avatars).unwrap_or(u64::MAX);
        let requested = u64::try_from(additional).unwrap_or(u64::MAX);
        if live.saturating_add(requested) > max_avatars {
            return Err(storage_full("avatar count quota reached"));
        }
        Ok(())
    }

    /// Loads one live avatar by id.
    ///
    /// # Errors
    ///
    /// Returns a database error or a malformed stored value error.
    pub async fn get(&self, id: &str) -> io::Result<Option<AvatarRecord>> {
        let Ok(uuid) = Uuid::parse_str(id) else {
            return Ok(None);
        };
        let model = avatar::Entity::find_by_id(uuid)
            .filter(avatar::Column::ExpiresAt.gt(Utc::now()))
            .one(&self.db)
            .await
            .map_err(db_error)?;
        model.map(record_from_model).transpose()
    }

    /// Reads the PNG of a live avatar owned by `session_id`.
    ///
    /// # Errors
    ///
    /// Returns a database error when the avatar or image query fails.
    pub async fn read_owned_image(
        &self,
        id: &str,
        session_id: &str,
    ) -> io::Result<Option<Vec<u8>>> {
        let Ok(uuid) = Uuid::parse_str(id) else {
            return Ok(None);
        };
        let owned = avatar::Entity::find_by_id(uuid)
            .filter(avatar::Column::SessionId.eq(session_id))
            .filter(avatar::Column::ExpiresAt.gt(Utc::now()))
            .one(&self.db)
            .await
            .map_err(db_error)?;
        if owned.is_none() {
            return Ok(None);
        }
        let image = avatar_image::Entity::find_by_id(uuid)
            .one(&self.db)
            .await
            .map_err(db_error)?;
        Ok(image.map(|image| image.png))
    }

    /// Lists a session's live avatars, newest first.
    ///
    /// # Errors
    ///
    /// Returns a database error or a malformed stored value error.
    pub async fn list_session(&self, session_id: &str) -> io::Result<Vec<AvatarRecord>> {
        let models = avatar::Entity::find()
            .filter(avatar::Column::SessionId.eq(session_id))
            .filter(avatar::Column::ExpiresAt.gt(Utc::now()))
            .order_by_desc(avatar::Column::CreatedAt)
            .all(&self.db)
            .await
            .map_err(db_error)?;
        models.into_iter().map(record_from_model).collect()
    }

    /// Counts a session's live avatars.
    ///
    /// # Errors
    ///
    /// Returns a database error when the count query fails.
    pub async fn count_session(&self, session_id: &str) -> io::Result<usize> {
        let count = avatar::Entity::find()
            .filter(avatar::Column::SessionId.eq(session_id))
            .filter(avatar::Column::ExpiresAt.gt(Utc::now()))
            .count(&self.db)
            .await
            .map_err(db_error)?;
        Ok(usize::try_from(count).unwrap_or(usize::MAX))
    }

    /// Reads the PNG bytes for the given session records, preserving order.
    ///
    /// # Errors
    ///
    /// Returns an error when an image row is missing or the database fails.
    pub async fn read_session_images(
        &self,
        records: &[AvatarRecord],
    ) -> io::Result<Vec<(String, Vec<u8>)>> {
        let ids: Vec<Uuid> = records
            .iter()
            .filter_map(|record| Uuid::parse_str(&record.id).ok())
            .collect();
        if ids.len() != records.len() {
            return Err(invalid_data("stored avatar id is not a UUID"));
        }
        let images = avatar_image::Entity::find()
            .filter(avatar_image::Column::AvatarId.is_in(ids))
            .all(&self.db)
            .await
            .map_err(db_error)?;
        let mut by_id: HashMap<Uuid, Vec<u8>> = images
            .into_iter()
            .map(|image| (image.avatar_id, image.png))
            .collect();
        records
            .iter()
            .map(|record| {
                let id = Uuid::parse_str(&record.id).map_err(invalid_data)?;
                let png = by_id
                    .remove(&id)
                    .ok_or_else(|| io::Error::other("avatar image missing"))?;
                Ok((record.id.clone(), png))
            })
            .collect()
    }

    /// Deletes an avatar only when the session owns it.
    ///
    /// # Errors
    ///
    /// Returns a database error when the delete fails.
    pub async fn delete_owned(&self, id: &str, session_id: &str) -> io::Result<bool> {
        let Ok(uuid) = Uuid::parse_str(id) else {
            return Ok(false);
        };
        let result = avatar::Entity::delete_many()
            .filter(avatar::Column::Id.eq(uuid))
            .filter(avatar::Column::SessionId.eq(session_id))
            .filter(avatar::Column::ExpiresAt.gt(Utc::now()))
            .exec(&self.db)
            .await
            .map_err(db_error)?;
        Ok(result.rows_affected > 0)
    }

    /// Reserves session capacity for a pending generation batch.
    ///
    /// # Errors
    ///
    /// Returns `Other` when the session count, pending reservations and
    /// `additional` would exceed `MAX_SESSION_AVATARS`, or a database error.
    pub async fn reserve_capacity(&self, session_id: &str, additional: usize) -> io::Result<()> {
        let count = self.count_session(session_id).await?;
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        let reserved = pending.get(session_id).copied().unwrap_or(0);
        if count.saturating_add(reserved).saturating_add(additional)
            > crate::models::MAX_SESSION_AVATARS
        {
            return Err(io::Error::other(
                "session would exceed the maximum avatar cap",
            ));
        }
        *pending.entry(session_id.to_string()).or_insert(0) += additional;
        drop(pending);
        Ok(())
    }

    /// Releases a pending reservation after a save or a failed generation.
    pub fn release_reservation(&self, session_id: &str, count: usize) {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(value) = pending.get_mut(session_id) {
            *value = value.saturating_sub(count);
            if *value == 0 {
                pending.remove(session_id);
            }
        }
    }

    /// Deletes every avatar of a session.
    ///
    /// # Errors
    ///
    /// Returns a database error when the delete fails.
    pub async fn clear_session(&self, session_id: &str) -> io::Result<usize> {
        let result = avatar::Entity::delete_many()
            .filter(avatar::Column::SessionId.eq(session_id))
            .exec(&self.db)
            .await
            .map_err(db_error)?;
        Ok(usize::try_from(result.rows_affected).unwrap_or(usize::MAX))
    }

    /// Deletes avatars expired at or before `now`.
    ///
    /// # Errors
    ///
    /// Returns a database error when the delete fails.
    pub async fn cleanup_expired(&self, now: DateTime<Utc>) -> io::Result<usize> {
        let result = avatar::Entity::delete_many()
            .filter(avatar::Column::ExpiresAt.lte(now))
            .exec(&self.db)
            .await
            .map_err(db_error)?;
        Ok(usize::try_from(result.rows_affected).unwrap_or(usize::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AvatarOptions, Background, RoboSet};
    use crate::test_support::TestDb;
    use chrono::Duration;
    use std::io::ErrorKind;

    const ID_A: &str = "11111111-1111-1111-1111-111111111111";
    const ID_B: &str = "22222222-2222-2222-2222-222222222222";
    const ID_C: &str = "33333333-3333-3333-3333-333333333333";

    fn future() -> DateTime<Utc> {
        Utc::now() + Duration::days(1)
    }

    fn record(id: &str, session: &str, expires_at: DateTime<Utc>) -> AvatarRecord {
        AvatarRecord {
            id: id.to_string(),
            seed: format!("seed-{id}"),
            options: AvatarOptions {
                set: RoboSet::Set1,
                background: Background::Bg1,
                size: 200,
            },
            created_at: Utc::now(),
            expires_at,
            session_id: session.to_string(),
            bytes: 0,
        }
    }

    #[test]
    fn live_totals_rejects_a_missing_row() {
        let error = live_totals_from_row(None).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("aggregate query returned no row")
        );
    }

    #[tokio::test]
    async fn connect_rejects_an_invalid_database_url() {
        assert!(
            Store::connect("not a url", Limits::default())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn save_and_read_roundtrip() {
        let db = TestDb::new(Limits::default()).await;
        db.store()
            .save(record(ID_A, "s1", future()), b"png-bytes")
            .await
            .unwrap();

        assert_eq!(
            db.store().read_owned_image(ID_A, "s1").await.unwrap(),
            Some(b"png-bytes".to_vec())
        );
        assert_eq!(db.store().count_session("s1").await.unwrap(), 1);
        let record = db.store().get(ID_A).await.unwrap().unwrap();
        assert_eq!(record.bytes, 9);
        let listed = db.store().list_session("s1").await.unwrap();
        assert_eq!(listed.len(), 1);
        let images = db.store().read_session_images(&listed).await.unwrap();
        assert_eq!(images, vec![(ID_A.to_string(), b"png-bytes".to_vec())]);
    }

    #[tokio::test]
    async fn invalid_ids_are_rejected_or_treated_as_missing() {
        let db = TestDb::new(Limits::default()).await;
        let bad = record("not-a-uuid", "s", future());
        assert_eq!(
            db.store().save(bad, b"x").await.unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert!(db.store().get("not-a-uuid").await.unwrap().is_none());
        assert!(
            db.store()
                .read_owned_image("not-a-uuid", "s")
                .await
                .unwrap()
                .is_none()
        );
        assert!(!db.store().delete_owned("not-a-uuid", "s").await.unwrap());
        assert!(db.store().get(ID_A).await.unwrap().is_none());
        assert!(
            db.store()
                .read_owned_image(ID_A, "s")
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            db.store().read_session_images(&[]).await.unwrap(),
            [] as [(String, Vec<u8>); 0]
        );
        let invalid = record("not-a-uuid", "s", future());
        assert_eq!(
            db.store()
                .read_session_images(&[invalid])
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
    }

    #[tokio::test]
    async fn expired_rows_are_hidden_and_cleaned() {
        let db = TestDb::new(Limits::default()).await;
        let now = Utc::now();
        db.store()
            .save(record(ID_A, "s1", now - Duration::hours(1)), b"old")
            .await
            .unwrap();
        db.store()
            .save(record(ID_B, "s1", now + Duration::hours(1)), b"fresh")
            .await
            .unwrap();

        assert!(db.store().get(ID_A).await.unwrap().is_none());
        assert!(
            db.store()
                .read_owned_image(ID_A, "s1")
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(db.store().list_session("s1").await.unwrap().len(), 1);
        assert_eq!(db.store().count_session("s1").await.unwrap(), 1);
        assert_eq!(db.store().cleanup_expired(now).await.unwrap(), 1);
        assert_eq!(db.store().cleanup_expired(now).await.unwrap(), 0);
        assert!(db.store().get(ID_A).await.unwrap().is_none());
        assert!(db.store().get(ID_B).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn list_session_orders_newest_first() {
        let db = TestDb::new(Limits::default()).await;
        let mut older = record(ID_A, "s", future());
        older.created_at = Utc::now() - Duration::minutes(5);
        let newer = record(ID_B, "s", future());
        db.store().save(older, b"a").await.unwrap();
        db.store().save(newer, b"b").await.unwrap();

        let listed = db.store().list_session("s").await.unwrap();
        assert_eq!(listed[0].id, ID_B);
        assert_eq!(listed[1].id, ID_A);
    }

    #[tokio::test]
    async fn clear_session_leaves_other_sessions() {
        let db = TestDb::new(Limits::default()).await;
        db.store()
            .save(record(ID_A, "session-a", future()), b"a1")
            .await
            .unwrap();
        db.store()
            .save(record(ID_B, "session-a", future()), b"a2")
            .await
            .unwrap();
        db.store()
            .save(record(ID_C, "session-b", future()), b"b1")
            .await
            .unwrap();

        assert_eq!(db.store().clear_session("session-a").await.unwrap(), 2);
        assert!(
            db.store()
                .list_session("session-a")
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(db.store().list_session("session-b").await.unwrap().len(), 1);
        assert_eq!(db.store().clear_session("session-a").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn delete_owned_enforces_session_ownership() {
        let db = TestDb::new(Limits::default()).await;
        db.store()
            .save(record(ID_A, "owner", future()), b"a")
            .await
            .unwrap();

        assert!(!db.store().delete_owned(ID_A, "other").await.unwrap());
        assert!(db.store().get(ID_A).await.unwrap().is_some());
        assert!(db.store().delete_owned(ID_A, "owner").await.unwrap());
        assert!(!db.store().delete_owned(ID_A, "owner").await.unwrap());
        assert!(db.store().get(ID_A).await.unwrap().is_none());
        assert!(
            db.store()
                .read_owned_image(ID_A, "owner")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn save_enforces_the_session_cap() {
        let db = TestDb::new(Limits::default()).await;
        for _ in 0..crate::models::MAX_SESSION_AVATARS {
            let id = Uuid::now_v7().to_string();
            db.store()
                .save(record(&id, "cap", future()), b"x")
                .await
                .unwrap();
        }
        let extra = Uuid::now_v7().to_string();
        let error = db
            .store()
            .save(record(&extra, "cap", future()), b"x")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("session avatar cap"));
    }

    #[tokio::test]
    async fn global_avatar_quota_refuses_new_avatars() {
        let db = TestDb::new(Limits {
            avatars: 1,
            bytes: 1000,
        })
        .await;
        db.store().can_admit(1).await.unwrap();
        db.store()
            .save(record(ID_A, "s", future()), b"a")
            .await
            .unwrap();
        db.store().can_admit(0).await.unwrap();
        let error = db.store().can_admit(1).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull);
        assert!(error.to_string().contains("count quota"));
        let error = db
            .store()
            .save(record(ID_B, "s", future()), b"b")
            .await
            .unwrap_err();
        assert!(error.to_string().contains("count quota"));
    }

    #[tokio::test]
    async fn global_byte_quota_refuses_oversized_rows() {
        let db = TestDb::new(Limits {
            avatars: 10,
            bytes: 4,
        })
        .await;
        db.store()
            .save(record(ID_A, "s", future()), b"abcd")
            .await
            .unwrap();
        let error = db
            .store()
            .save(record(ID_B, "s", future()), b"x")
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::StorageFull);
        assert!(error.to_string().contains("byte quota"));
    }

    #[tokio::test]
    async fn reserve_capacity_tracks_pending_requests() {
        let db = TestDb::new(Limits::default()).await;
        db.store()
            .save(record(ID_A, "s", future()), b"a")
            .await
            .unwrap();

        db.store().reserve_capacity("s", 2).await.unwrap();
        db.store().reserve_capacity("s", 1).await.unwrap();
        let error = db.store().reserve_capacity("s", 100).await.unwrap_err();
        assert!(error.to_string().contains("maximum avatar cap"));
        db.store().release_reservation("s", 2);
        db.store().release_reservation("s", 1);
        db.store().release_reservation("s", 1);
        db.store().reserve_capacity("s", 99).await.unwrap();
        db.store().release_reservation("s", 99);
    }

    #[tokio::test]
    async fn corrupt_rows_and_missing_images_are_errors() {
        let db = TestDb::new(Limits::default()).await;
        db.store()
            .connection()
            .execute_unprepared(
                "INSERT INTO avatars (id, session_id, seed, set_code, background_code, size, bytes, created_at, expires_at) VALUES \
                 ('aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa', 'bad', 's', 'set9', 'bg1', 100, 0, now(), now() + interval '1 day'), \
                 ('bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb', 'bad', 's', 'set1', 'bg9', 100, 0, now(), now() + interval '1 day')",
            )
            .await
            .unwrap();
        assert_eq!(
            db.store()
                .get("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa")
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(
            db.store()
                .get("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb")
                .await
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData
        );

        db.store().clear_session("bad").await.unwrap();
        db.store()
            .save(record(ID_A, "s", future()), b"a")
            .await
            .unwrap();
        db.store()
            .connection()
            .execute_unprepared("DELETE FROM avatar_images")
            .await
            .unwrap();
        let listed = db.store().list_session("s").await.unwrap();
        let error = db.store().read_session_images(&listed).await.unwrap_err();
        assert!(error.to_string().contains("avatar image missing"));
    }

    #[tokio::test]
    async fn database_errors_map_to_io_errors() {
        let db = TestDb::new(Limits::default()).await;
        let store = db.store();
        store.connection().close_by_ref().await.unwrap();

        assert!(store.save(record(ID_A, "s", future()), b"a").await.is_err());
        assert!(store.can_admit(1).await.is_err());
        assert!(store.get(ID_A).await.is_err());
        assert!(store.read_owned_image(ID_A, "s").await.is_err());
        assert!(store.list_session("s").await.is_err());
        assert!(store.count_session("s").await.is_err());
        let invalid = record("not-a-uuid", "s", future());
        assert!(store.read_session_images(&[invalid]).await.is_err());
        assert!(store.delete_owned(ID_A, "s").await.is_err());
        assert!(store.reserve_capacity("s", 1).await.is_err());
        assert!(store.clear_session("s").await.is_err());
        assert!(store.cleanup_expired(Utc::now()).await.is_err());
    }
}
