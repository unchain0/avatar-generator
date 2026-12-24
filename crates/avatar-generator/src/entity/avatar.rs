//! SeaORM entity for avatar metadata.

use sea_orm::entity::prelude::*;

/// One avatar's metadata. The PNG bytes live in `avatar_images`.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "avatars")]
pub struct Model {
    /// `UUIDv7` avatar id.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    /// Session cookie value that owns the avatar.
    pub session_id: String,
    /// Full derived seed rendered upstream.
    pub seed: String,
    /// `RoboHash` set code (`set1`..`set5`).
    pub set_code: String,
    /// Background code (`bg1`, `bg2`, `none`).
    pub background_code: String,
    /// Requested avatar size in pixels.
    pub size: i32,
    /// PNG byte length, stored for quota and archive-size queries.
    pub bytes: i64,
    /// Creation time.
    pub created_at: DateTimeUtc,
    /// Expiry time.
    pub expires_at: DateTimeUtc,
}

/// No relations are declared on the metadata entity; the image table is
/// queried by primary key and removed by the database cascade.
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
#[allow(clippy::empty_enums)] // SeaORM requires the empty enum when there are no relations.
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
