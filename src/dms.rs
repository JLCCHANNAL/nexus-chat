//! Direct messages: a DM is a channel with no server and exactly two users (dm_a < dm_b).
//! Messages, reactions, attachments, pins and typing all reuse the normal channel code.

use axum::{extract::State, routing::get, Json, Router};
use serde::{Deserialize, Serialize};

use crate::{
    api::{blocked_either, new_id, now_ms, public_user, relationship, PublicUser},
    auth::AuthUser,
    error::{ApiResult, AppError},
    state::AppState,
};

#[derive(Serialize)]
struct Dm {
    id: String,
    user: PublicUser,
    last_message_at: Option<i64>,
}

pub fn router() -> Router<AppState> {
    Router::new().route("/dms", get(list_dms).post(open_dm))
}

/// DMs that have at least one message, most recent first.
async fn list_dms(State(st): State<AppState>, user: AuthUser) -> ApiResult<Vec<Dm>> {
    let rows: Vec<(String, String, Option<i64>)> = sqlx::query_as(
        "SELECT c.id, CASE WHEN c.dm_a = $1 THEN c.dm_b ELSE c.dm_a END, c.last_message_at FROM channels c
         WHERE (c.dm_a = $1 OR c.dm_b = $1) AND c.last_message_at IS NOT NULL
         ORDER BY c.last_message_at DESC",
    )
    .bind(&user.id)
    .fetch_all(&st.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (id, other, last_message_at) in rows {
        if let Ok(u) = public_user(&st.db, &other).await {
            out.push(Dm { id, user: u, last_message_at });
        }
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct OpenDm {
    user_id: Option<String>,
    username: Option<String>,
}

/// Gets or creates the DM with another user.
/// Allowed for friends, or people who share a server — and never if either blocked the other.
async fn open_dm(State(st): State<AppState>, user: AuthUser, Json(b): Json<OpenDm>) -> ApiResult<Dm> {
    let target: Option<(String,)> = match (&b.user_id, &b.username) {
        (Some(id), _) => sqlx::query_as("SELECT id FROM users WHERE id = $1").bind(id).fetch_optional(&st.db).await?,
        (None, Some(name)) => {
            sqlx::query_as("SELECT id FROM users WHERE lower(username) = lower($1)")
                .bind(name.trim().trim_start_matches('@'))
                .fetch_optional(&st.db)
                .await?
        }
        (None, None) => return Err(AppError::bad_request("ต้องระบุผู้ใช้")),
    };
    let (target_id,) = target.ok_or_else(|| AppError::not_found("ไม่พบผู้ใช้นี้"))?;
    if target_id == user.id {
        return Err(AppError::bad_request("ส่งข้อความหาตัวเองไม่ได้"));
    }
    if blocked_either(&st.db, &user.id, &target_id).await? {
        return Err(AppError::forbidden("ส่งข้อความถึงผู้ใช้นี้ไม่ได้"));
    }
    let friends = relationship(&st.db, &user.id, &target_id).await?.as_deref() == Some("friend");
    if !friends {
        let shared: Option<(i64,)> = sqlx::query_as(
            "SELECT 1::BIGINT FROM members a JOIN members b ON a.server_id = b.server_id
             WHERE a.user_id = $1 AND b.user_id = $2 LIMIT 1",
        )
        .bind(&user.id)
        .bind(&target_id)
        .fetch_optional(&st.db)
        .await?;
        if shared.is_none() {
            return Err(AppError::forbidden("ส่งข้อความส่วนตัวได้เฉพาะเพื่อน หรือคนที่อยู่เซิร์ฟเวอร์เดียวกัน"));
        }
    }

    let (a, b_) = if user.id < target_id { (&user.id, &target_id) } else { (&target_id, &user.id) };
    sqlx::query(
        "INSERT INTO channels (id, server_id, name, created_at, dm_a, dm_b)
         VALUES ($1, NULL, '', $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(new_id())
    .bind(now_ms())
    .bind(a)
    .bind(b_)
    .execute(&st.db)
    .await?;
    let (id, last_message_at): (String, Option<i64>) =
        sqlx::query_as("SELECT id, last_message_at FROM channels WHERE dm_a = $1 AND dm_b = $2")
            .bind(a)
            .bind(b_)
            .fetch_one(&st.db)
            .await?;
    Ok(Json(Dm { id, user: public_user(&st.db, &target_id).await?, last_message_at }))
}
