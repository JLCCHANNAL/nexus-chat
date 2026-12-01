//! Shared helpers and models used by the route modules.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sqlx::SqlitePool;

use crate::{error::AppError, state::Audience};

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Columns for [`PublicUser`]; the users table must be aliased as `u`.
pub const USER_COLS: &str = "u.id, u.username, u.display_name,
    CASE WHEN u.avatar_id IS NULL THEN NULL ELSE '/files/' || u.avatar_id END AS avatar_url,
    u.bio, u.custom_status, u.is_guest, u.created_at";

/// What anyone may see about a user.
#[derive(Serialize, sqlx::FromRow, Clone, Debug)]
pub struct PublicUser {
    pub id: String,
    pub username: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub bio: Option<String>,
    pub custom_status: Option<String>,
    pub is_guest: bool,
    pub created_at: i64,
}

pub async fn public_user(db: &SqlitePool, id: &str) -> Result<PublicUser, AppError> {
    sqlx::query_as(&format!("SELECT {USER_COLS} FROM users u WHERE u.id = ?"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("ไม่พบผู้ใช้นี้"))
}

pub async fn is_member(db: &SqlitePool, server_id: &str, user_id: &str) -> Result<bool, AppError> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT 1 FROM members WHERE server_id = ? AND user_id = ?")
            .bind(server_id)
            .bind(user_id)
            .fetch_optional(db)
            .await?;
    Ok(row.is_some())
}

/// Relationship type `a` has towards `b`: friend | incoming | outgoing | blocked.
pub async fn relationship(db: &SqlitePool, a: &str, b: &str) -> Result<Option<String>, AppError> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT type FROM relationships WHERE user_id = ? AND other_id = ?")
            .bind(a)
            .bind(b)
            .fetch_optional(db)
            .await?;
    Ok(row.map(|r| r.0))
}

/// True if either user has blocked the other.
pub async fn blocked_either(db: &SqlitePool, a: &str, b: &str) -> Result<bool, AppError> {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT 1 FROM relationships WHERE type = 'blocked'
         AND ((user_id = ?1 AND other_id = ?2) OR (user_id = ?2 AND other_id = ?1))",
    )
    .bind(a)
    .bind(b)
    .fetch_optional(db)
    .await?;
    Ok(row.is_some())
}

/// Where a channel lives: a server text channel, or a DM between two users.
#[derive(Clone, Debug)]
pub enum Scope {
    Server(String),
    Dm(Vec<String>),
}

impl Scope {
    pub fn audience(&self) -> Audience {
        match self {
            Scope::Server(id) => Audience::Server(id.clone()),
            Scope::Dm(users) => Audience::Users(users.clone()),
        }
    }
    pub fn server_id(&self) -> Option<String> {
        match self {
            Scope::Server(id) => Some(id.clone()),
            Scope::Dm(_) => None,
        }
    }
    /// The other participant of a DM.
    pub fn dm_other(&self, me: &str) -> Option<String> {
        match self {
            Scope::Dm(users) => users.iter().find(|u| *u != me).cloned(),
            Scope::Server(_) => None,
        }
    }
}

/// Looks up a channel and checks that `user_id` may use it
/// (server member, or one of the two DM participants).
pub async fn channel_access(db: &SqlitePool, channel_id: &str, user_id: &str) -> Result<Scope, AppError> {
    let row: Option<(Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT server_id, dm_a, dm_b FROM channels WHERE id = ?")
            .bind(channel_id)
            .fetch_optional(db)
            .await?;
    match row {
        Some((Some(server_id), _, _)) => {
            if is_member(db, &server_id, user_id).await? {
                Ok(Scope::Server(server_id))
            } else {
                Err(AppError::forbidden("คุณไม่ได้เป็นสมาชิกของเซิร์ฟเวอร์นี้"))
            }
        }
        Some((None, Some(a), Some(b))) => {
            if a == user_id || b == user_id {
                Ok(Scope::Dm(vec![a, b]))
            } else {
                Err(AppError::forbidden("นี่ไม่ใช่แชทส่วนตัวของคุณ"))
            }
        }
        _ => Err(AppError::not_found("ไม่พบห้องนี้")),
    }
}

/// Escapes `%`, `_` and `\` for a LIKE pattern used with `ESCAPE '\'`.
pub fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}
