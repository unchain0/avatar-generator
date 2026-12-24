//! SeaORM entity for avatar PNG bytes.

use sea_orm::entity::prelude::*;

/// PNG bytes belonging to an avatar row.
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "avatar_images")]
pub struct Model {
    /// Avatar id; the foreign key cascades on delete.
    #[sea_orm(primary_key, auto_increment = false)]
    pub avatar_id: Uuid,
    /// Encoded PNG body.
    pub png: Vec<u8>,
}

/// No relations are declared; images are read and written by avatar id.
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
#[allow(clippy::empty_enums)] // SeaORM requires the empty enum when there are no relations.
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
