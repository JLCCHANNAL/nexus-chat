//! Servers, channels, categories, roles, members and bans.

use std::collections::HashMap;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, patch, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::{
    api::{is_member, new_id, now_ms, public_user, PublicUser, USER_COLS},
    auth::AuthUser,
    error::{ApiResult, AppError},
    perms::{self, member_perms, member_top, MemberPerms},
    state::{AppState, Audience},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/servers", get(list_servers).post(create_server))
        .route("/servers/join", post(join_server))
        .route("/servers/{id}", patch(update_server).delete(delete_server))
        .route("/servers/{id}/invite", post(reset_invite))
        .route("/servers/{id}/channels", get(list_channels).post(create_channel))
        .route("/servers/{id}/categories", get(list_categories).post(create_category))
        .route("/channels/{id}", patch(update_channel).delete(delete_channel))
        .route("/categories/{id}", patch(update_category).delete(delete_category))
        .route("/servers/{id}/members", get(list_members))
        .route("/servers/{id}/members/{user_id}", axum::routing::delete(remove_member))
        .route("/servers/{id}/members/{user_id}/roles/{role_id}", put(add_member_role).delete(remove_member_role))
        .route("/servers/{id}/roles", get(list_roles).post(create_role))
        .route("/roles/{id}", patch(update_role).delete(delete_role))
        .route("/roles/{id}/move", post(move_role))
        .route("/servers/{id}/bans", get(list_bans))
        .route("/servers/{id}/bans/{user_id}", put(ban_member).delete(unban_member))
}

// ---------- models ----------

const SERVER_COLS: &str = "s.id, s.name, s.owner_id, s.invite_code,
    CASE WHEN s.icon_id IS NULL THEN NULL ELSE '/files/' || s.icon_id END AS icon_url, s.created_at";

#[derive(Serialize, sqlx::FromRow)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub owner_id: String,
    pub invite_code: String,
    pub icon_url: Option<String>,
    pub created_at: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Channel {
    pub id: String,
    pub server_id: String,
    pub name: String,
    pub topic: Option<String>,
    pub category_id: Option<String>,
    pub position: i64,
    pub created_at: i64,
    /// "text" | "voice"
    pub kind: String,
}
const CHANNEL_COLS: &str = "id, server_id, name, topic, category_id, position, created_at, kind";

#[derive(Serialize, sqlx::FromRow)]
pub struct Category {
    pub id: String,
    pub server_id: String,
    pub name: String,
    pub position: i64,
    pub created_at: i64,
}

#[derive(Serialize, sqlx::FromRow, Clone)]
pub struct Role {
    pub id: String,
    pub server_id: String,
    pub name: String,
    pub color: Option<String>,
    pub position: i64,
    pub permissions: i64,
    pub is_default: bool,
    pub created_at: i64,
}

#[derive(Serialize)]
pub struct Member {
    #[serde(flatten)]
    pub user: PublicUser,
    pub role_ids: Vec<String>,
    pub joined_at: i64,
}

// ---------- helpers ----------

async fn get_server(db: &PgPool, id: &str) -> Result<Server, AppError> {
    sqlx::query_as(&format!("SELECT {SERVER_COLS} FROM servers s WHERE s.id = $1"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("ไม่พบเซิร์ฟเวอร์นี้"))
}

async fn get_channel(db: &PgPool, id: &str) -> Result<Channel, AppError> {
    sqlx::query_as(&format!("SELECT {CHANNEL_COLS} FROM channels WHERE id = $1 AND server_id IS NOT NULL"))
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("ไม่พบห้องนี้"))
}

async fn get_role(db: &PgPool, id: &str) -> Result<Role, AppError> {
    sqlx::query_as("SELECT * FROM roles WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("ไม่พบยศนี้"))
}

async fn roles_of(db: &PgPool, server_id: &str) -> Result<Vec<Role>, AppError> {
    Ok(sqlx::query_as("SELECT * FROM roles WHERE server_id = $1 ORDER BY position DESC, created_at")
        .bind(server_id)
        .fetch_all(db)
        .await?)
}

async fn member_role_ids(db: &PgPool, server_id: &str, user_id: &str) -> Result<Vec<String>, AppError> {
    Ok(sqlx::query_as::<_, (String,)>("SELECT role_id FROM member_roles WHERE server_id = $1 AND user_id = $2")
        .bind(server_id)
        .bind(user_id)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|r| r.0)
        .collect())
}

async fn load_member(db: &PgPool, server_id: &str, user_id: &str) -> Result<Member, AppError> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT joined_at FROM members WHERE server_id = $1 AND user_id = $2")
        .bind(server_id)
        .bind(user_id)
        .fetch_optional(db)
        .await?;
    let (joined_at,) = row.ok_or_else(|| AppError::not_found("ผู้ใช้นี้ไม่ได้อยู่ในเซิร์ฟเวอร์"))?;
    Ok(Member {
        user: public_user(db, user_id).await?,
        role_ids: member_role_ids(db, server_id, user_id).await?,
        joined_at,
    })
}

/// Renumbers non-default roles 1..n keeping their order, so positions stay unique.
async fn normalize_roles(db: &PgPool, server_id: &str) -> Result<(), AppError> {
    let ids: Vec<(String,)> = sqlx::query_as(
        "SELECT id FROM roles WHERE server_id = $1 AND is_default = FALSE ORDER BY position, created_at",
    )
    .bind(server_id)
    .fetch_all(db)
    .await?;
    for (i, (id,)) in ids.iter().enumerate() {
        sqlx::query("UPDATE roles SET position = $1 WHERE id = $2").bind(i as i64 + 1).bind(id).execute(db).await?;
    }
    Ok(())
}

async fn emit_roles(st: &AppState, server_id: &str) -> Result<(), AppError> {
    let roles = roles_of(&st.db, server_id).await?;
    st.emit("ROLES_UPDATE", Audience::Server(server_id.into()), json!({ "server_id": server_id, "roles": roles }));
    Ok(())
}

async fn emit_member_update(st: &AppState, server_id: &str, user_id: &str) -> Result<(), AppError> {
    let role_ids = member_role_ids(&st.db, server_id, user_id).await?;
    st.emit(
        "MEMBER_UPDATE",
        Audience::Server(server_id.into()),
        json!({ "server_id": server_id, "user_id": user_id, "role_ids": role_ids }),
    );
    Ok(())
}

fn channel_name(raw: &str) -> Result<String, AppError> {
    let name = raw.trim().to_lowercase().split_whitespace().collect::<Vec<_>>().join("-");
    if !(1..=32).contains(&name.chars().count()) {
        return Err(AppError::bad_request("ชื่อห้องต้องยาว 1-32 ตัว"));
    }
    Ok(name)
}

fn plain_name(raw: &str, max: usize, what: &str) -> Result<String, AppError> {
    let name = raw.trim();
    if !(1..=max).contains(&name.chars().count()) {
        return Err(AppError::bad_request(format!("{what}ต้องยาว 1-{max} ตัว")));
    }
    Ok(name.to_string())
}

fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

async fn check_image_upload(db: &PgPool, id: &str, user_id: &str) -> Result<(), AppError> {
    let row: Option<(String,)> = sqlx::query_as("SELECT content_type FROM attachments WHERE id = $1 AND uploader_id = $2")
        .bind(id)
        .bind(user_id)
        .fetch_optional(db)
        .await?;
    match row {
        Some((ct,)) if matches!(ct.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp") => Ok(()),
        _ => Err(AppError::bad_request("ไอคอนต้องเป็นไฟล์ PNG, JPG, GIF หรือ WEBP")),
    }
}

/// Checks that `me` may moderate `target` (kick/ban): not themselves, not the owner, and ranked lower.
async fn check_can_moderate(db: &PgPool, server: &Server, me: &MemberPerms, me_id: &str, target: &str) -> Result<(), AppError> {
    if target == me_id {
        return Err(AppError::bad_request("ทำกับตัวเองไม่ได้"));
    }
    if target == server.owner_id {
        return Err(AppError::forbidden("ทำกับเจ้าของเซิร์ฟเวอร์ไม่ได้"));
    }
    if is_member(db, &server.id, target).await? {
        let their_top = member_top(db, &server.id, target).await?;
        if !me.outranks(their_top) {
            return Err(AppError::forbidden("ยศของคุณต้องสูงกว่าผู้ใช้นี้"));
        }
    }
    Ok(())
}

// ---------- servers ----------

async fn list_servers(State(st): State<AppState>, user: AuthUser) -> ApiResult<Vec<Server>> {
    let servers = sqlx::query_as(&format!(
        "SELECT {SERVER_COLS} FROM servers s JOIN members m ON m.server_id = s.id
         WHERE m.user_id = $1 ORDER BY m.joined_at"
    ))
    .bind(&user.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(servers))
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

async fn create_server(State(st): State<AppState>, user: AuthUser, Json(b): Json<NameBody>) -> ApiResult<Server> {
    let name = plain_name(&b.name, 50, "ชื่อเซิร์ฟเวอร์")?;
    let now = now_ms();
    let id = new_id();
    let category = new_id();
    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO servers (id, name, owner_id, invite_code, created_at) VALUES ($1, $2, $3, $4, $5)")
        .bind(&id)
        .bind(&name)
        .bind(&user.id)
        .bind(&new_id()[..8])
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO members (server_id, user_id, joined_at) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(&user.id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO roles (id, server_id, name, position, permissions, is_default, created_at)
         VALUES ($1, $2, '@everyone', 0, $3, TRUE, $4)",
    )
    .bind(new_id())
    .bind(&id)
    .bind(perms::DEFAULT_EVERYONE)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO categories (id, server_id, name, position, created_at) VALUES ($1, $2, $3, 0, $4)")
        .bind(&category)
        .bind(&id)
        .bind("ห้องข้อความ")
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO channels (id, server_id, name, created_at, category_id, position, topic)
         VALUES ($1, $2, 'ทั่วไป', $3, $4, 0, 'คุยเรื่องทั่วไป')",
    )
    .bind(new_id())
    .bind(&id)
    .bind(now)
    .bind(&category)
    .execute(&mut *tx)
    .await?;
    let voice_category = new_id();
    sqlx::query("INSERT INTO categories (id, server_id, name, position, created_at) VALUES ($1, $2, $3, 1, $4)")
        .bind(&voice_category)
        .bind(&id)
        .bind("ห้องเสียง")
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO channels (id, server_id, name, created_at, category_id, position, kind)
         VALUES ($1, $2, 'ห้องนั่งเล่น', $3, $4, 1, 'voice')",
    )
    .bind(new_id())
    .bind(&id)
    .bind(now)
    .bind(&voice_category)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let member = load_member(&st.db, &id, &user.id).await?;
    st.emit("MEMBER_JOIN", Audience::Server(id.clone()), json!({ "server_id": id, "member": member }));
    Ok(Json(get_server(&st.db, &id).await?))
}

#[derive(Deserialize)]
struct JoinBody {
    invite_code: String,
}

async fn join_server(State(st): State<AppState>, user: AuthUser, Json(b): Json<JoinBody>) -> ApiResult<Server> {
    let server: Option<Server> = sqlx::query_as(&format!("SELECT {SERVER_COLS} FROM servers s WHERE s.invite_code = $1"))
        .bind(b.invite_code.trim())
        .fetch_optional(&st.db)
        .await?;
    let server = server.ok_or_else(|| AppError::not_found("ไม่พบโค้ดเชิญนี้ หรือโค้ดถูกเปลี่ยนแล้ว"))?;
    let banned: Option<(i64,)> = sqlx::query_as("SELECT 1::BIGINT FROM bans WHERE server_id = $1 AND user_id = $2")
        .bind(&server.id)
        .bind(&user.id)
        .fetch_optional(&st.db)
        .await?;
    if banned.is_some() {
        return Err(AppError::forbidden("คุณถูกแบนจากเซิร์ฟเวอร์นี้"));
    }
    let res = sqlx::query("INSERT INTO members (server_id, user_id, joined_at) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(&server.id)
        .bind(&user.id)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    if res.rows_affected() == 1 {
        let member = load_member(&st.db, &server.id, &user.id).await?;
        st.emit("MEMBER_JOIN", Audience::Server(server.id.clone()), json!({ "server_id": server.id, "member": member }));
    }
    Ok(Json(server))
}

#[derive(Deserialize)]
struct ServerPatch {
    name: Option<String>,
    /// Uploaded image id; "" removes the icon.
    icon_id: Option<String>,
}

async fn update_server(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(b): Json<ServerPatch>,
) -> ApiResult<Server> {
    member_perms(&st.db, &id, &user.id).await?.require(perms::MANAGE_SERVER)?;
    if let Some(name) = &b.name {
        let name = plain_name(name, 50, "ชื่อเซิร์ฟเวอร์")?;
        sqlx::query("UPDATE servers SET name = $1 WHERE id = $2").bind(name).bind(&id).execute(&st.db).await?;
    }
    match b.icon_id.as_deref() {
        Some("") => {
            sqlx::query("UPDATE servers SET icon_id = NULL WHERE id = $1").bind(&id).execute(&st.db).await?;
        }
        Some(icon) => {
            check_image_upload(&st.db, icon, &user.id).await?;
            sqlx::query("UPDATE servers SET icon_id = $1 WHERE id = $2").bind(icon).bind(&id).execute(&st.db).await?;
        }
        None => {}
    }
    let server = get_server(&st.db, &id).await?;
    st.emit("SERVER_UPDATE", Audience::Server(id), &server);
    Ok(Json(server))
}

async fn delete_server(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    let server = get_server(&st.db, &id).await?;
    if server.owner_id != user.id {
        return Err(AppError::forbidden("เฉพาะเจ้าของเท่านั้นที่ลบเซิร์ฟเวอร์ได้"));
    }
    sqlx::query("DELETE FROM servers WHERE id = $1").bind(&id).execute(&st.db).await?;
    st.emit("SERVER_DELETE", Audience::Server(id.clone()), json!({ "id": id }));
    Ok(Json(json!({ "ok": true })))
}

async fn reset_invite(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Server> {
    member_perms(&st.db, &id, &user.id).await?.require(perms::MANAGE_SERVER)?;
    sqlx::query("UPDATE servers SET invite_code = $1 WHERE id = $2")
        .bind(&new_id()[..8])
        .bind(&id)
        .execute(&st.db)
        .await?;
    let server = get_server(&st.db, &id).await?;
    st.emit("SERVER_UPDATE", Audience::Server(id), &server);
    Ok(Json(server))
}

// ---------- channels & categories ----------

async fn list_channels(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Vec<Channel>> {
    member_perms(&st.db, &id, &user.id).await?;
    Ok(Json(
        sqlx::query_as(&format!(
            "SELECT {CHANNEL_COLS} FROM channels WHERE server_id = $1 ORDER BY position, created_at"
        ))
        .bind(&id)
        .fetch_all(&st.db)
        .await?,
    ))
}

async fn list_categories(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Vec<Category>> {
    member_perms(&st.db, &id, &user.id).await?;
    Ok(Json(
        sqlx::query_as("SELECT * FROM categories WHERE server_id = $1 ORDER BY position, created_at")
            .bind(&id)
            .fetch_all(&st.db)
            .await?,
    ))
}

async fn check_category(db: &PgPool, server_id: &str, category_id: &str) -> Result<(), AppError> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT 1::BIGINT FROM categories WHERE id = $1 AND server_id = $2")
        .bind(category_id)
        .bind(server_id)
        .fetch_optional(db)
        .await?;
    row.map(|_| ()).ok_or_else(|| AppError::bad_request("ไม่พบหมวดหมู่นี้"))
}

#[derive(Deserialize)]
struct ChannelBody {
    name: Option<String>,
    topic: Option<String>,
    /// "" = no category
    category_id: Option<String>,
    /// "text" (default) or "voice"; only used when creating
    kind: Option<String>,
}

async fn create_channel(
    State(st): State<AppState>,
    user: AuthUser,
    Path(server_id): Path<String>,
    Json(b): Json<ChannelBody>,
) -> ApiResult<Channel> {
    member_perms(&st.db, &server_id, &user.id).await?.require(perms::MANAGE_CHANNELS)?;
    let kind = match b.kind.as_deref() {
        None | Some("text") => "text",
        Some("voice") => "voice",
        _ => return Err(AppError::bad_request("ชนิดห้องต้องเป็น text หรือ voice")),
    };
    // Voice rooms keep their name as typed (spaces allowed); text channels use-dashes.
    let name = if kind == "voice" {
        plain_name(b.name.as_deref().unwrap_or(""), 32, "ชื่อห้อง")?
    } else {
        channel_name(b.name.as_deref().unwrap_or(""))?
    };
    let category = b.category_id.filter(|c| !c.is_empty());
    if let Some(c) = &category {
        check_category(&st.db, &server_id, c).await?;
    }
    let topic = b.topic.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if topic.as_ref().is_some_and(|t| t.chars().count() > 300) {
        return Err(AppError::bad_request("หัวข้อห้องยาวได้ไม่เกิน 300 ตัว"));
    }
    let (pos,): (i64,) = sqlx::query_as("SELECT (COALESCE(MAX(position), -1) + 1)::BIGINT FROM channels WHERE server_id = $1")
        .bind(&server_id)
        .fetch_one(&st.db)
        .await?;
    let id = new_id();
    sqlx::query(
        "INSERT INTO channels (id, server_id, name, created_at, category_id, position, topic, kind) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(&id)
    .bind(&server_id)
    .bind(&name)
    .bind(now_ms())
    .bind(&category)
    .bind(pos)
    .bind(&topic)
    .bind(kind)
    .execute(&st.db)
    .await?;
    let channel = get_channel(&st.db, &id).await?;
    st.emit("CHANNEL_CREATE", Audience::Server(server_id), &channel);
    Ok(Json(channel))
}

async fn update_channel(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(b): Json<ChannelBody>,
) -> ApiResult<Channel> {
    let ch = get_channel(&st.db, &id).await?;
    member_perms(&st.db, &ch.server_id, &user.id).await?.require(perms::MANAGE_CHANNELS)?;
    if let Some(name) = &b.name {
        let name = if ch.kind == "voice" { plain_name(name, 32, "ชื่อห้อง")? } else { channel_name(name)? };
        sqlx::query("UPDATE channels SET name = $1 WHERE id = $2").bind(name).bind(&id).execute(&st.db).await?;
    }
    if let Some(topic) = &b.topic {
        let topic = topic.trim();
        if topic.chars().count() > 300 {
            return Err(AppError::bad_request("หัวข้อห้องยาวได้ไม่เกิน 300 ตัว"));
        }
        sqlx::query("UPDATE channels SET topic = $1 WHERE id = $2")
            .bind(if topic.is_empty() { None } else { Some(topic) })
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    if let Some(cat) = &b.category_id {
        if !cat.is_empty() {
            check_category(&st.db, &ch.server_id, cat).await?;
        }
        sqlx::query("UPDATE channels SET category_id = $1 WHERE id = $2")
            .bind(if cat.is_empty() { None } else { Some(cat) })
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    let channel = get_channel(&st.db, &id).await?;
    st.emit("CHANNEL_UPDATE", Audience::Server(ch.server_id), &channel);
    Ok(Json(channel))
}

async fn delete_channel(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    let ch = get_channel(&st.db, &id).await?;
    member_perms(&st.db, &ch.server_id, &user.id).await?.require(perms::MANAGE_CHANNELS)?;
    sqlx::query("DELETE FROM channels WHERE id = $1").bind(&id).execute(&st.db).await?;
    st.emit("CHANNEL_DELETE", Audience::Server(ch.server_id.clone()), json!({ "id": id, "server_id": ch.server_id }));
    Ok(Json(json!({ "ok": true })))
}

async fn create_category(
    State(st): State<AppState>,
    user: AuthUser,
    Path(server_id): Path<String>,
    Json(b): Json<NameBody>,
) -> ApiResult<Category> {
    member_perms(&st.db, &server_id, &user.id).await?.require(perms::MANAGE_CHANNELS)?;
    let name = plain_name(&b.name, 40, "ชื่อหมวดหมู่")?;
    let (pos,): (i64,) = sqlx::query_as("SELECT (COALESCE(MAX(position), -1) + 1)::BIGINT FROM categories WHERE server_id = $1")
        .bind(&server_id)
        .fetch_one(&st.db)
        .await?;
    let id = new_id();
    sqlx::query("INSERT INTO categories (id, server_id, name, position, created_at) VALUES ($1, $2, $3, $4, $5)")
        .bind(&id)
        .bind(&server_id)
        .bind(&name)
        .bind(pos)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    let cat: Category = sqlx::query_as("SELECT * FROM categories WHERE id = $1").bind(&id).fetch_one(&st.db).await?;
    st.emit("CATEGORY_CREATE", Audience::Server(server_id), &cat);
    Ok(Json(cat))
}

async fn category_server(db: &PgPool, id: &str) -> Result<String, AppError> {
    let row: Option<(String,)> = sqlx::query_as("SELECT server_id FROM categories WHERE id = $1")
        .bind(id)
        .fetch_optional(db)
        .await?;
    row.map(|r| r.0).ok_or_else(|| AppError::not_found("ไม่พบหมวดหมู่นี้"))
}

async fn update_category(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(b): Json<NameBody>,
) -> ApiResult<Category> {
    let server_id = category_server(&st.db, &id).await?;
    member_perms(&st.db, &server_id, &user.id).await?.require(perms::MANAGE_CHANNELS)?;
    let name = plain_name(&b.name, 40, "ชื่อหมวดหมู่")?;
    sqlx::query("UPDATE categories SET name = $1 WHERE id = $2").bind(name).bind(&id).execute(&st.db).await?;
    let cat: Category = sqlx::query_as("SELECT * FROM categories WHERE id = $1").bind(&id).fetch_one(&st.db).await?;
    st.emit("CATEGORY_UPDATE", Audience::Server(server_id), &cat);
    Ok(Json(cat))
}

/// Deletes a category; its channels stay, just without a category.
async fn delete_category(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    let server_id = category_server(&st.db, &id).await?;
    member_perms(&st.db, &server_id, &user.id).await?.require(perms::MANAGE_CHANNELS)?;
    sqlx::query("UPDATE channels SET category_id = NULL WHERE category_id = $1").bind(&id).execute(&st.db).await?;
    sqlx::query("DELETE FROM categories WHERE id = $1").bind(&id).execute(&st.db).await?;
    st.emit("CATEGORY_DELETE", Audience::Server(server_id.clone()), json!({ "id": id, "server_id": server_id }));
    Ok(Json(json!({ "ok": true })))
}

// ---------- members ----------

async fn list_members(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Vec<Member>> {
    member_perms(&st.db, &id, &user.id).await?;
    let users: Vec<PublicUser> = sqlx::query_as(&format!(
        "SELECT {USER_COLS} FROM users u JOIN members m ON m.user_id = u.id
         WHERE m.server_id = $1 ORDER BY COALESCE(u.display_name, u.username)"
    ))
    .bind(&id)
    .fetch_all(&st.db)
    .await?;
    let joined: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>("SELECT user_id, joined_at FROM members WHERE server_id = $1")
        .bind(&id)
        .fetch_all(&st.db)
        .await?
        .into_iter()
        .collect();
    let mut roles: HashMap<String, Vec<String>> = HashMap::new();
    for (uid, rid) in sqlx::query_as::<_, (String, String)>("SELECT user_id, role_id FROM member_roles WHERE server_id = $1")
        .bind(&id)
        .fetch_all(&st.db)
        .await?
    {
        roles.entry(uid).or_default().push(rid);
    }
    Ok(Json(
        users
            .into_iter()
            .map(|u| Member {
                role_ids: roles.remove(&u.id).unwrap_or_default(),
                joined_at: joined.get(&u.id).copied().unwrap_or(0),
                user: u,
            })
            .collect(),
    ))
}

async fn drop_member(st: &AppState, server_id: &str, user_id: &str, reason: &str) -> Result<(), AppError> {
    sqlx::query("DELETE FROM member_roles WHERE server_id = $1 AND user_id = $2")
        .bind(server_id)
        .bind(user_id)
        .execute(&st.db)
        .await?;
    let res = sqlx::query("DELETE FROM members WHERE server_id = $1 AND user_id = $2")
        .bind(server_id)
        .bind(user_id)
        .execute(&st.db)
        .await?;
    if res.rows_affected() > 0 {
        st.emit(
            "MEMBER_REMOVE",
            Audience::Server(server_id.into()),
            json!({ "server_id": server_id, "user_id": user_id, "reason": reason }),
        );
    }
    Ok(())
}

/// DELETE /servers/{id}/members/@me leaves; any other id kicks.
async fn remove_member(
    State(st): State<AppState>,
    user: AuthUser,
    Path((server_id, target)): Path<(String, String)>,
) -> ApiResult<Value> {
    let server = get_server(&st.db, &server_id).await?;
    if target == "@me" || target == user.id {
        if server.owner_id == user.id {
            return Err(AppError::bad_request("เจ้าของออกจากเซิร์ฟเวอร์ไม่ได้ ต้องลบเซิร์ฟเวอร์แทน"));
        }
        drop_member(&st, &server_id, &user.id, "leave").await?;
        return Ok(Json(json!({ "ok": true })));
    }
    let me = member_perms(&st.db, &server_id, &user.id).await?;
    me.require(perms::KICK_MEMBERS)?;
    check_can_moderate(&st.db, &server, &me, &user.id, &target).await?;
    drop_member(&st, &server_id, &target, "kick").await?;
    Ok(Json(json!({ "ok": true })))
}

async fn role_for_assignment(st: &AppState, server_id: &str, user_id: &str, role_id: &str) -> Result<(), AppError> {
    let me = member_perms(&st.db, server_id, user_id).await?;
    me.require(perms::MANAGE_ROLES)?;
    let role = get_role(&st.db, role_id).await?;
    if role.server_id != server_id || role.is_default {
        return Err(AppError::bad_request("ให้ยศนี้ไม่ได้"));
    }
    if !me.outranks(role.position) {
        return Err(AppError::forbidden("จัดการได้เฉพาะยศที่ต่ำกว่ายศของคุณ"));
    }
    Ok(())
}

async fn add_member_role(
    State(st): State<AppState>,
    user: AuthUser,
    Path((server_id, target, role_id)): Path<(String, String, String)>,
) -> ApiResult<Value> {
    role_for_assignment(&st, &server_id, &user.id, &role_id).await?;
    if !is_member(&st.db, &server_id, &target).await? {
        return Err(AppError::not_found("ผู้ใช้นี้ไม่ได้อยู่ในเซิร์ฟเวอร์"));
    }
    sqlx::query("INSERT INTO member_roles (server_id, user_id, role_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING")
        .bind(&server_id)
        .bind(&target)
        .bind(&role_id)
        .execute(&st.db)
        .await?;
    emit_member_update(&st, &server_id, &target).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn remove_member_role(
    State(st): State<AppState>,
    user: AuthUser,
    Path((server_id, target, role_id)): Path<(String, String, String)>,
) -> ApiResult<Value> {
    role_for_assignment(&st, &server_id, &user.id, &role_id).await?;
    sqlx::query("DELETE FROM member_roles WHERE server_id = $1 AND user_id = $2 AND role_id = $3")
        .bind(&server_id)
        .bind(&target)
        .bind(&role_id)
        .execute(&st.db)
        .await?;
    emit_member_update(&st, &server_id, &target).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------- roles ----------

async fn list_roles(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Vec<Role>> {
    member_perms(&st.db, &id, &user.id).await?;
    Ok(Json(roles_of(&st.db, &id).await?))
}

#[derive(Deserialize)]
struct RoleBody {
    name: Option<String>,
    /// "#rrggbb" or "" for no color
    color: Option<String>,
    permissions: Option<i64>,
}

fn check_grant(me: &MemberPerms, permissions: i64) -> Result<i64, AppError> {
    let permissions = permissions & perms::ALL;
    if !me.is_owner && permissions & !me.perms != 0 {
        return Err(AppError::forbidden("ให้สิทธิ์ที่คุณไม่มีไม่ได้"));
    }
    Ok(permissions)
}

async fn create_role(
    State(st): State<AppState>,
    user: AuthUser,
    Path(server_id): Path<String>,
    Json(b): Json<RoleBody>,
) -> ApiResult<Role> {
    let me = member_perms(&st.db, &server_id, &user.id).await?;
    me.require(perms::MANAGE_ROLES)?;
    let name = plain_name(b.name.as_deref().unwrap_or("ยศใหม่"), 32, "ชื่อยศ")?;
    let color = b.color.filter(|c| !c.is_empty());
    if color.as_deref().is_some_and(|c| !valid_color(c)) {
        return Err(AppError::bad_request("สีต้องเป็นรูปแบบ #rrggbb"));
    }
    let permissions = check_grant(&me, b.permissions.unwrap_or(0))?;
    // New roles start at the bottom (just above @everyone).
    sqlx::query("UPDATE roles SET position = position + 1 WHERE server_id = $1 AND is_default = FALSE")
        .bind(&server_id)
        .execute(&st.db)
        .await?;
    let id = new_id();
    sqlx::query(
        "INSERT INTO roles (id, server_id, name, color, position, permissions, is_default, created_at)
         VALUES ($1, $2, $3, $4, 1, $5, FALSE, $6)",
    )
    .bind(&id)
    .bind(&server_id)
    .bind(&name)
    .bind(&color)
    .bind(permissions)
    .bind(now_ms())
    .execute(&st.db)
    .await?;
    emit_roles(&st, &server_id).await?;
    Ok(Json(get_role(&st.db, &id).await?))
}

async fn update_role(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(b): Json<RoleBody>,
) -> ApiResult<Role> {
    let role = get_role(&st.db, &id).await?;
    let me = member_perms(&st.db, &role.server_id, &user.id).await?;
    me.require(perms::MANAGE_ROLES)?;
    if !role.is_default && !me.outranks(role.position) {
        return Err(AppError::forbidden("จัดการได้เฉพาะยศที่ต่ำกว่ายศของคุณ"));
    }
    if let Some(name) = &b.name {
        if role.is_default {
            return Err(AppError::bad_request("เปลี่ยนชื่อ @everyone ไม่ได้"));
        }
        let name = plain_name(name, 32, "ชื่อยศ")?;
        sqlx::query("UPDATE roles SET name = $1 WHERE id = $2").bind(name).bind(&id).execute(&st.db).await?;
    }
    if let Some(color) = &b.color {
        if !color.is_empty() && !valid_color(color) {
            return Err(AppError::bad_request("สีต้องเป็นรูปแบบ #rrggbb"));
        }
        sqlx::query("UPDATE roles SET color = $1 WHERE id = $2")
            .bind(if color.is_empty() { None } else { Some(color) })
            .bind(&id)
            .execute(&st.db)
            .await?;
    }
    if let Some(p) = b.permissions {
        let p = check_grant(&me, p)?;
        sqlx::query("UPDATE roles SET permissions = $1 WHERE id = $2").bind(p).bind(&id).execute(&st.db).await?;
    }
    emit_roles(&st, &role.server_id).await?;
    Ok(Json(get_role(&st.db, &id).await?))
}

async fn delete_role(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    let role = get_role(&st.db, &id).await?;
    let me = member_perms(&st.db, &role.server_id, &user.id).await?;
    me.require(perms::MANAGE_ROLES)?;
    if role.is_default {
        return Err(AppError::bad_request("ลบ @everyone ไม่ได้"));
    }
    if !me.outranks(role.position) {
        return Err(AppError::forbidden("จัดการได้เฉพาะยศที่ต่ำกว่ายศของคุณ"));
    }
    let holders: Vec<(String,)> = sqlx::query_as("SELECT user_id FROM member_roles WHERE role_id = $1")
        .bind(&id)
        .fetch_all(&st.db)
        .await?;
    sqlx::query("DELETE FROM roles WHERE id = $1").bind(&id).execute(&st.db).await?;
    normalize_roles(&st.db, &role.server_id).await?;
    emit_roles(&st, &role.server_id).await?;
    for (uid,) in holders {
        emit_member_update(&st, &role.server_id, &uid).await?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct MoveBody {
    /// "up" or "down"
    direction: String,
}

async fn move_role(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(b): Json<MoveBody>,
) -> ApiResult<Value> {
    let role = get_role(&st.db, &id).await?;
    let me = member_perms(&st.db, &role.server_id, &user.id).await?;
    me.require(perms::MANAGE_ROLES)?;
    if role.is_default {
        return Err(AppError::bad_request("ย้าย @everyone ไม่ได้"));
    }
    normalize_roles(&st.db, &role.server_id).await?;
    let role = get_role(&st.db, &id).await?;
    let target_pos = match b.direction.as_str() {
        "up" => role.position + 1,
        "down" => role.position - 1,
        _ => return Err(AppError::bad_request("direction ต้องเป็น up หรือ down")),
    };
    let neighbor: Option<(String,)> =
        sqlx::query_as("SELECT id FROM roles WHERE server_id = $1 AND is_default = FALSE AND position = $2")
            .bind(&role.server_id)
            .bind(target_pos)
            .fetch_optional(&st.db)
            .await?;
    let Some((neighbor,)) = neighbor else {
        return Ok(Json(json!({ "ok": true }))); // already at the edge
    };
    if !me.outranks(role.position.max(target_pos)) {
        return Err(AppError::forbidden("จัดการได้เฉพาะยศที่ต่ำกว่ายศของคุณ"));
    }
    sqlx::query("UPDATE roles SET position = $1 WHERE id = $2").bind(role.position).bind(&neighbor).execute(&st.db).await?;
    sqlx::query("UPDATE roles SET position = $1 WHERE id = $2").bind(target_pos).bind(&id).execute(&st.db).await?;
    emit_roles(&st, &role.server_id).await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------- bans ----------

#[derive(Serialize)]
struct BanOut {
    user: PublicUser,
    reason: Option<String>,
    created_at: i64,
}

async fn list_bans(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Vec<BanOut>> {
    member_perms(&st.db, &id, &user.id).await?.require(perms::BAN_MEMBERS)?;
    let rows: Vec<(String, Option<String>, i64)> =
        sqlx::query_as("SELECT user_id, reason, created_at FROM bans WHERE server_id = $1 ORDER BY created_at DESC")
            .bind(&id)
            .fetch_all(&st.db)
            .await?;
    let mut out = vec![];
    for (uid, reason, created_at) in rows {
        if let Ok(user) = public_user(&st.db, &uid).await {
            out.push(BanOut { user, reason, created_at });
        }
    }
    Ok(Json(out))
}

#[derive(Deserialize, Default)]
struct BanBody {
    reason: Option<String>,
}

async fn ban_member(
    State(st): State<AppState>,
    user: AuthUser,
    Path((server_id, target)): Path<(String, String)>,
    body: Option<Json<BanBody>>,
) -> ApiResult<Value> {
    let server = get_server(&st.db, &server_id).await?;
    let me = member_perms(&st.db, &server_id, &user.id).await?;
    me.require(perms::BAN_MEMBERS)?;
    public_user(&st.db, &target).await?;
    check_can_moderate(&st.db, &server, &me, &user.id, &target).await?;
    let reason = body
        .and_then(|Json(b)| b.reason)
        .map(|r| r.trim().chars().take(200).collect::<String>())
        .filter(|r| !r.is_empty());
    sqlx::query(
        "INSERT INTO bans (server_id, user_id, banned_by, reason, created_at) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT(server_id, user_id) DO UPDATE SET reason = excluded.reason",
    )
    .bind(&server_id)
    .bind(&target)
    .bind(&user.id)
    .bind(&reason)
    .bind(now_ms())
    .execute(&st.db)
    .await?;
    drop_member(&st, &server_id, &target, "ban").await?;
    Ok(Json(json!({ "ok": true })))
}

async fn unban_member(
    State(st): State<AppState>,
    user: AuthUser,
    Path((server_id, target)): Path<(String, String)>,
) -> ApiResult<Value> {
    member_perms(&st.db, &server_id, &user.id).await?.require(perms::BAN_MEMBERS)?;
    let res = sqlx::query("DELETE FROM bans WHERE server_id = $1 AND user_id = $2")
        .bind(&server_id)
        .bind(&target)
        .execute(&st.db)
        .await?;
    if res.rows_affected() == 0 {
        return Err(AppError::new(StatusCode::NOT_FOUND, "ผู้ใช้นี้ไม่ได้ถูกแบน"));
    }
    Ok(Json(json!({ "ok": true })))
}
