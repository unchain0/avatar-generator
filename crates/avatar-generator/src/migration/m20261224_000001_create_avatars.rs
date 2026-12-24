//! Creates the avatar metadata and PNG tables.

use sea_orm_migration::{
    prelude::*,
    schema::{big_integer, binary, integer, pk_uuid, string, text, timestamp_with_time_zone},
};

/// Creates `avatars` and `avatar_images`.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Avatars::Table)
                    .col(pk_uuid(Avatars::Id))
                    .col(string(Avatars::SessionId))
                    .col(text(Avatars::Seed))
                    .col(string(Avatars::SetCode))
                    .col(string(Avatars::BackgroundCode))
                    .col(integer(Avatars::Size))
                    .col(big_integer(Avatars::Bytes))
                    .col(timestamp_with_time_zone(Avatars::CreatedAt))
                    .col(timestamp_with_time_zone(Avatars::ExpiresAt))
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_avatars_session")
                    .table(Avatars::Table)
                    .col(Avatars::SessionId)
                    .col(Avatars::CreatedAt)
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_avatars_expires")
                    .table(Avatars::Table)
                    .col(Avatars::ExpiresAt)
                    .to_owned(),
            )
            .await?;
        manager
            .create_table(
                Table::create()
                    .table(AvatarImages::Table)
                    .col(pk_uuid(AvatarImages::AvatarId))
                    .col(binary(AvatarImages::Png))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_avatar_images_avatar")
                            .from(AvatarImages::Table, AvatarImages::AvatarId)
                            .to(Avatars::Table, Avatars::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(AvatarImages::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Avatars::Table).to_owned())
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Avatars {
    Table,
    Id,
    SessionId,
    Seed,
    SetCode,
    BackgroundCode,
    Size,
    Bytes,
    CreatedAt,
    ExpiresAt,
}

#[derive(DeriveIden)]
enum AvatarImages {
    Table,
    AvatarId,
    Png,
}
