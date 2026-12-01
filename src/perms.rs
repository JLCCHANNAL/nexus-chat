//! Server permissions. Each role carries a bit set; a member's permissions are the
//! union of the server's default role (@everyone) and every role they hold.
//! The owner and anyone with ADMINISTRATOR get everything.

use sqlx::PgPool;

use crate::error::AppError;

pub const ADMINISTRATOR: i64 = 1 << 0;
pub const MANAGE_SERVER: i64 = 1 << 1;
pub const MANAGE_CHANNELS: i64 = 1 << 2;
pub const MANAGE_ROLES: i64 = 1 << 3;
pub const MANAGE_MESSAGES: i64 = 1 << 4;
pub const KICK_MEMBERS: i64 = 1 << 5;
pub const BAN_MEMBERS: i64 = 1 << 6;
pub const SEND_MESSAGES: i64 = 1 << 7;
pub const ATTACH_FILES: i64 = 1 << 8;
pub const ADD_REACTIONS: i64 = 1 << 9;
pub const CONNECT_VOICE: i64 = 1 << 10;

pub const ALL: i64 = (1 << 11) - 1;
pub const DEFAULT_EVERYONE: i64 = SEND_MESSAGES | ATTACH_FILES | ADD_REACTIONS | CONNECT_VOICE;

#[derive(Debug, Clone)]
pub struct MemberPerms {
    pub perms: i64,
    pub is_owner: bool,
    /// Position of the member's highest role (0 = only @everyone). Owner = i64::MAX.
    pub top: i64,
}

impl MemberPerms {
    pub fn has(&self, p: i64) -> bool {
        self.perms & p == p
    }

    pub fn require(&self, p: i64) -> Result<(), AppError> {
        if self.has(p) {
            Ok(())
        } else {
            Err(AppError::forbidden("คุณไม่มีสิทธิ์ทำสิ่งนี้"))
        }
    }

    /// May act on something ranked at `position` (a role, or a member's top role).
    pub fn outranks(&self, position: i64) -> bool {
        self.is_owner || self.top > position
    }
}

/// Computes a member's permissions. Errors if they aren't a member.
pub async fn member_perms(db: &PgPool, server_id: &str, user_id: &str) -> Result<MemberPerms, AppError> {
    let owner: Option<(String,)> = sqlx::query_as("SELECT owner_id FROM servers WHERE id = $1")
        .bind(server_id)
        .fetch_optional(db)
        .await?;
    let (owner_id,) = owner.ok_or_else(|| AppError::not_found("ไม่พบเซิร์ฟเวอร์นี้"))?;
    if !crate::api::is_member(db, server_id, user_id).await? {
        return Err(AppError::forbidden("คุณไม่ได้เป็นสมาชิกของเซิร์ฟเวอร์นี้"));
    }
    if owner_id == user_id {
        return Ok(MemberPerms { perms: ALL, is_owner: true, top: i64::MAX });
    }
    let roles: Vec<(i64, i64, bool)> = sqlx::query_as(
        "SELECT r.permissions, r.position, r.is_default FROM roles r
         WHERE r.server_id = $1 AND (r.is_default = TRUE OR r.id IN
            (SELECT role_id FROM member_roles WHERE server_id = $1 AND user_id = $2))",
    )
    .bind(server_id)
    .bind(user_id)
    .fetch_all(db)
    .await?;
    let mut perms = 0;
    let mut top = 0;
    for (p, pos, is_default) in roles {
        perms |= p;
        if !is_default {
            top = top.max(pos);
        }
    }
    if perms & ADMINISTRATOR != 0 {
        perms = ALL;
    }
    Ok(MemberPerms { perms, is_owner: false, top })
}

/// Position of a member's highest role (owner = i64::MAX).
pub async fn member_top(db: &PgPool, server_id: &str, user_id: &str) -> Result<i64, AppError> {
    Ok(member_perms(db, server_id, user_id).await?.top)
}
