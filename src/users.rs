//! Accounts (username, email, guest), profiles, presence status and friends.

use axum::{
    extract::{Path, State},
    routing::{get, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::{
    api::{new_id, now_ms, public_user, relationship, PublicUser, USER_COLS},
    auth::{self, AuthUser},
    error::{ApiResult, AppError},
    state::{visible_status, AppState, Audience},
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/providers", get(providers))
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/auth/guest", post(guest))
        .route("/auth/refresh", post(refresh))
        .route("/me", get(me).patch(update_me))
        .route("/me/claim", post(claim_guest))
        .route("/users/{id}", get(get_user))
        .route("/relationships", get(list_relationships).post(add_friend_by_name))
        .route("/relationships/{id}", put(add_friend_by_id).delete(remove_relationship))
        .route("/relationships/{id}/block", post(block_user))
}

// ---------- shared ----------

/// The logged-in user's own view of their account.
#[derive(Serialize, sqlx::FromRow)]
pub struct Me {
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub user: PublicUser,
    pub email: Option<String>,
    pub status: String,
    pub has_password: bool,
    #[sqlx(skip)]
    pub providers: Vec<String>,
}

pub async fn load_me(db: &PgPool, id: &str) -> Result<Me, AppError> {
    let mut me: Me = sqlx::query_as(&format!(
        "SELECT {USER_COLS}, u.email, u.status, (u.password_hash <> '') AS has_password
         FROM users u WHERE u.id = $1"
    ))
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or_else(|| AppError::unauthorized("ไม่พบบัญชีนี้ กรุณาเข้าสู่ระบบใหม่"))?;
    me.providers = sqlx::query_as::<_, (String,)>("SELECT provider FROM identities WHERE user_id = $1")
        .bind(id)
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|r| r.0)
        .collect();
    Ok(me)
}

pub async fn auth_response(st: &AppState, id: &str) -> Result<Value, AppError> {
    let me = load_me(&st.db, id).await?;
    let token = auth::make_token(st, &me.user.id, &me.user.username)?;
    Ok(json!({ "token": token, "user": me }))
}

pub fn validate_username(name: &str) -> Result<(), AppError> {
    let ok_chars = name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.');
    if !(2..=32).contains(&name.chars().count()) || !ok_chars {
        return Err(AppError::bad_request("ชื่อผู้ใช้ต้องยาว 2-32 ตัว ใช้ได้เฉพาะตัวอักษร ตัวเลข _ และ ."));
    }
    Ok(())
}

fn validate_email(email: &str) -> Result<(), AppError> {
    let parts: Vec<&str> = email.split('@').collect();
    let ok = parts.len() == 2
        && !parts[0].is_empty()
        && parts[1].contains('.')
        && !parts[1].starts_with('.')
        && !parts[1].ends_with('.')
        && email.len() <= 254
        && !email.chars().any(char::is_whitespace);
    if ok { Ok(()) } else { Err(AppError::bad_request("รูปแบบอีเมลไม่ถูกต้อง")) }
}

fn validate_password(pw: &str) -> Result<(), AppError> {
    if pw.chars().count() < 8 {
        return Err(AppError::bad_request("รหัสผ่านต้องยาวอย่างน้อย 8 ตัว"));
    }
    Ok(())
}

async fn username_taken(db: &PgPool, name: &str) -> Result<bool, AppError> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT 1::BIGINT FROM users WHERE lower(username) = lower($1)")
        .bind(name)
        .fetch_optional(db)
        .await?;
    Ok(row.is_some())
}

async fn email_taken(db: &PgPool, email: &str) -> Result<bool, AppError> {
    let row: Option<(i64,)> = sqlx::query_as("SELECT 1::BIGINT FROM users WHERE email = $1")
        .bind(email)
        .fetch_optional(db)
        .await?;
    Ok(row.is_some())
}

/// Turns any text into a free, valid username: keeps letters/digits/_/., then adds a number if taken.
pub async fn unique_username(db: &PgPool, hint: &str) -> Result<String, AppError> {
    let mut base: String = hint
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '_' || c == '.' { c } else { '_' })
        .take(24)
        .collect();
    base = base.trim_matches('_').to_string();
    if base.chars().count() < 2 {
        base = "user".into();
    }
    if !username_taken(db, &base).await? {
        return Ok(base);
    }
    for _ in 0..50 {
        let n = &new_id()[..4];
        let candidate = format!("{base}_{n}");
        if !username_taken(db, &candidate).await? {
            return Ok(candidate);
        }
    }
    Err(AppError::internal("สร้างชื่อผู้ใช้ไม่สำเร็จ"))
}

pub struct NewUser<'a> {
    pub username: &'a str,
    pub email: Option<&'a str>,
    pub password_hash: &'a str,
    pub display_name: Option<&'a str>,
    pub is_guest: bool,
}

pub async fn create_user(db: &PgPool, u: NewUser<'_>) -> Result<String, AppError> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, created_at, email, display_name, is_guest)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&id)
    .bind(u.username)
    .bind(u.password_hash)
    .bind(now_ms())
    .bind(u.email)
    .bind(u.display_name)
    .bind(u.is_guest)
    .execute(db)
    .await?;
    Ok(id)
}

fn opt_text(s: Option<String>, max: usize, what: &str) -> Result<Option<Option<String>>, AppError> {
    match s {
        None => Ok(None),
        Some(s) => {
            let s = s.trim().to_string();
            if s.chars().count() > max {
                return Err(AppError::bad_request(format!("{what}ยาวได้ไม่เกิน {max} ตัว")));
            }
            Ok(Some(if s.is_empty() { None } else { Some(s) }))
        }
    }
}

// ---------- sign up / sign in ----------

async fn providers(State(st): State<AppState>) -> Json<Value> {
    Json(json!({
        "google": st.config.google.is_some(),
        "github": st.config.github.is_some(),
    }))
}

#[derive(Deserialize)]
struct RegisterBody {
    username: String,
    #[serde(default)]
    email: String,
    password: String,
}

async fn register(State(st): State<AppState>, Json(b): Json<RegisterBody>) -> ApiResult<Value> {
    let username = b.username.trim();
    validate_username(username)?;
    let email = b.email.trim().to_lowercase();
    let email = if email.is_empty() { None } else { Some(email.as_str()) };
    if let Some(e) = email {
        validate_email(e)?;
        if email_taken(&st.db, e).await? {
            return Err(AppError::new(axum::http::StatusCode::CONFLICT, "อีเมลนี้ถูกใช้แล้ว"));
        }
    }
    validate_password(&b.password)?;
    if username_taken(&st.db, username).await? {
        return Err(AppError::new(axum::http::StatusCode::CONFLICT, "ชื่อผู้ใช้นี้ถูกใช้แล้ว"));
    }
    let hash = auth::hash_password(&b.password)?;
    let id = create_user(
        &st.db,
        NewUser { username, email, password_hash: &hash, display_name: None, is_guest: false },
    )
    .await?;
    Ok(Json(auth_response(&st, &id).await?))
}

#[derive(Deserialize)]
struct LoginBody {
    /// Username or email.
    #[serde(alias = "username")]
    login: String,
    password: String,
}

async fn login(State(st): State<AppState>, Json(b): Json<LoginBody>) -> ApiResult<Value> {
    let login = b.login.trim().to_lowercase();
    let column = if login.contains('@') { "email" } else { "username" };
    let row: Option<(String, String)> =
        sqlx::query_as(&format!("SELECT id, password_hash FROM users WHERE lower({column}) = lower($1)"))
            .bind(login)
            .fetch_optional(&st.db)
            .await?;
    let bad = || AppError::unauthorized("ชื่อผู้ใช้/อีเมล หรือรหัสผ่านไม่ถูกต้อง");
    let (id, hash) = row.ok_or_else(bad)?;
    if hash.is_empty() || !auth::verify_password(&b.password, &hash) {
        return Err(bad());
    }
    Ok(Json(auth_response(&st, &id).await?))
}

/// Instant account with no password. It can be claimed later via /me/claim or a linked provider.
async fn guest(State(st): State<AppState>) -> ApiResult<Value> {
    let tag = &new_id()[..6];
    let username = unique_username(&st.db, &format!("guest_{tag}")).await?;
    let display = format!("ผู้เยี่ยมชม {}", &tag[..4].to_uppercase());
    let id = create_user(
        &st.db,
        NewUser { username: &username, email: None, password_hash: "", display_name: Some(&display), is_guest: true },
    )
    .await?;
    Ok(Json(auth_response(&st, &id).await?))
}

#[derive(Deserialize)]
struct ClaimBody {
    username: Option<String>,
    #[serde(default)]
    email: String,
    password: String,
}

/// Turns a guest account into a normal one (keeps servers, messages and friends).
async fn claim_guest(State(st): State<AppState>, user: AuthUser, Json(b): Json<ClaimBody>) -> ApiResult<Value> {
    let me = load_me(&st.db, &user.id).await?;
    if !me.user.is_guest {
        return Err(AppError::bad_request("บัญชีนี้ไม่ใช่บัญชีผู้เยี่ยมชม"));
    }
    validate_password(&b.password)?;
    let username = match b.username.as_deref().map(str::trim) {
        Some(u) if !u.is_empty() && !u.eq_ignore_ascii_case(&me.user.username) => {
            validate_username(u)?;
            if username_taken(&st.db, u).await? {
                return Err(AppError::new(axum::http::StatusCode::CONFLICT, "ชื่อผู้ใช้นี้ถูกใช้แล้ว"));
            }
            u.to_string()
        }
        _ => me.user.username.clone(),
    };
    let email = b.email.trim().to_lowercase();
    let email = if email.is_empty() { None } else { Some(email.as_str()) };
    if let Some(e) = email {
        validate_email(e)?;
        if email_taken(&st.db, e).await? {
            return Err(AppError::new(axum::http::StatusCode::CONFLICT, "อีเมลนี้ถูกใช้แล้ว"));
        }
    }
    let hash = auth::hash_password(&b.password)?;
    sqlx::query("UPDATE users SET username = $1, email = COALESCE($2, email), password_hash = $3, is_guest = FALSE WHERE id = $4")
        .bind(&username)
        .bind(email)
        .bind(&hash)
        .bind(&user.id)
        .execute(&st.db)
        .await?;
    let pu = public_user(&st.db, &user.id).await?;
    st.emit("USER_UPDATE", Audience::All, &pu);
    // New token: the username inside it changed.
    Ok(Json(auth_response(&st, &user.id).await?))
}

/// Issues a fresh 7-day token. Called by the client on every visit and periodically while open,
/// so the session only ends after 7 days without any activity.
async fn refresh(State(st): State<AppState>, user: AuthUser) -> ApiResult<Value> {
    Ok(Json(auth_response(&st, &user.id).await?))
}

// ---------- profile ----------

async fn me(State(st): State<AppState>, user: AuthUser) -> ApiResult<Me> {
    Ok(Json(load_me(&st.db, &user.id).await?))
}

#[derive(Deserialize)]
struct ProfilePatch {
    display_name: Option<String>,
    bio: Option<String>,
    custom_status: Option<String>,
    status: Option<String>,
    /// An image uploaded via /api/uploads; "" removes the avatar.
    avatar_id: Option<String>,
}

async fn update_me(State(st): State<AppState>, user: AuthUser, Json(b): Json<ProfilePatch>) -> ApiResult<Me> {
    let display_name = opt_text(b.display_name, 32, "ชื่อที่แสดง")?;
    let bio = opt_text(b.bio, 190, "คำอธิบายตัวเอง")?;
    let custom_status = opt_text(b.custom_status, 128, "สถานะ")?;
    if let Some(s) = &b.status {
        if !matches!(s.as_str(), "online" | "idle" | "dnd" | "invisible") {
            return Err(AppError::bad_request("สถานะไม่ถูกต้อง"));
        }
    }
    let avatar = match b.avatar_id.as_deref() {
        None => None,
        Some("") => Some(None),
        Some(id) => {
            let row: Option<(String,)> =
                sqlx::query_as("SELECT content_type FROM attachments WHERE id = $1 AND uploader_id = $2")
                    .bind(id)
                    .bind(&user.id)
                    .fetch_optional(&st.db)
                    .await?;
            match row {
                Some((ct,)) if matches!(ct.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp") => {
                    Some(Some(id.to_string()))
                }
                _ => return Err(AppError::bad_request("รูปโปรไฟล์ต้องเป็นไฟล์ PNG, JPG, GIF หรือ WEBP")),
            }
        }
    };

    let mut tx = st.db.begin().await?;
    if let Some(v) = display_name {
        sqlx::query("UPDATE users SET display_name = $1 WHERE id = $2").bind(v).bind(&user.id).execute(&mut *tx).await?;
    }
    if let Some(v) = bio {
        sqlx::query("UPDATE users SET bio = $1 WHERE id = $2").bind(v).bind(&user.id).execute(&mut *tx).await?;
    }
    if let Some(v) = custom_status {
        sqlx::query("UPDATE users SET custom_status = $1 WHERE id = $2").bind(v).bind(&user.id).execute(&mut *tx).await?;
    }
    if let Some(v) = avatar {
        sqlx::query("UPDATE users SET avatar_id = $1 WHERE id = $2").bind(v).bind(&user.id).execute(&mut *tx).await?;
    }
    if let Some(s) = &b.status {
        sqlx::query("UPDATE users SET status = $1 WHERE id = $2").bind(s).bind(&user.id).execute(&mut *tx).await?;
    }
    tx.commit().await?;

    if let Some(s) = &b.status {
        let change = {
            let mut map = st.presence.lock().unwrap();
            map.get_mut(&user.id).and_then(|p| {
                let before = visible_status(&p.status).to_string();
                p.status = s.clone();
                let after = visible_status(&p.status).to_string();
                (before != after).then_some(after)
            })
        };
        if let Some(status) = change {
            st.emit("PRESENCE_UPDATE", Audience::All, json!({ "user_id": user.id, "status": status }));
        }
    }
    let pu = public_user(&st.db, &user.id).await?;
    st.emit("USER_UPDATE", Audience::All, &pu);
    Ok(Json(load_me(&st.db, &user.id).await?))
}

async fn get_user(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    let pu = public_user(&st.db, &id).await?;
    let rel = relationship(&st.db, &user.id, &id).await?;
    let mutual: Vec<(String, String)> = sqlx::query_as(
        "SELECT s.id, s.name FROM servers s
         JOIN members a ON a.server_id = s.id AND a.user_id = $1
         JOIN members b ON b.server_id = s.id AND b.user_id = $2",
    )
    .bind(&user.id)
    .bind(&id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!({
        "user": pu,
        "status": st.status_of(&id),
        "relationship": rel,
        "mutual_servers": mutual.into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
    })))
}

// ---------- friends ----------

#[derive(Serialize)]
struct RelationshipOut {
    #[serde(rename = "type")]
    kind: String,
    user: PublicUser,
    status: String,
}

async fn list_relationships(State(st): State<AppState>, user: AuthUser) -> ApiResult<Vec<RelationshipOut>> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT other_id, type FROM relationships WHERE user_id = $1 ORDER BY created_at DESC")
            .bind(&user.id)
            .fetch_all(&st.db)
            .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (other, kind) in rows {
        if let Ok(pu) = public_user(&st.db, &other).await {
            out.push(RelationshipOut { kind, status: st.status_of(&other), user: pu });
        }
    }
    Ok(Json(out))
}

async fn set_rel(db: &PgPool, a: &str, b: &str, kind: &str) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO relationships (user_id, other_id, type, created_at) VALUES ($1, $2, $3, $4)
         ON CONFLICT(user_id, other_id) DO UPDATE SET type = excluded.type, created_at = excluded.created_at",
    )
    .bind(a)
    .bind(b)
    .bind(kind)
    .bind(now_ms())
    .execute(db)
    .await?;
    Ok(())
}

async fn del_rel(db: &PgPool, a: &str, b: &str) -> Result<bool, AppError> {
    let res = sqlx::query("DELETE FROM relationships WHERE user_id = $1 AND other_id = $2")
        .bind(a)
        .bind(b)
        .execute(db)
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Tells `viewer` how they now relate to `other`.
async fn notify_rel(st: &AppState, viewer: &str, other: &str) -> Result<(), AppError> {
    match relationship(&st.db, viewer, other).await? {
        Some(kind) => {
            let pu = public_user(&st.db, other).await?;
            st.to_user(
                "RELATIONSHIP_UPDATE",
                viewer,
                json!({ "type": kind, "user": pu, "status": st.status_of(other) }),
            );
        }
        None => st.to_user("RELATIONSHIP_REMOVE", viewer, json!({ "user_id": other })),
    }
    Ok(())
}

async fn send_friend_request(st: &AppState, me: &str, target: &str) -> Result<Value, AppError> {
    if me == target {
        return Err(AppError::bad_request("เพิ่มตัวเองเป็นเพื่อนไม่ได้"));
    }
    public_user(&st.db, target).await?;
    let mine = relationship(&st.db, me, target).await?;
    let theirs = relationship(&st.db, target, me).await?;
    if theirs.as_deref() == Some("blocked") {
        return Err(AppError::forbidden("ส่งคำขอเป็นเพื่อนถึงผู้ใช้นี้ไม่ได้"));
    }
    match mine.as_deref() {
        Some("blocked") => return Err(AppError::bad_request("คุณบล็อกผู้ใช้นี้อยู่ ปลดบล็อกก่อนนะ")),
        Some("friend") => return Err(AppError::bad_request("เป็นเพื่อนกันอยู่แล้ว")),
        Some("outgoing") => return Err(AppError::bad_request("ส่งคำขอไปแล้ว รอเขาตอบรับ")),
        Some("incoming") => {
            set_rel(&st.db, me, target, "friend").await?;
            set_rel(&st.db, target, me, "friend").await?;
        }
        _ => {
            set_rel(&st.db, me, target, "outgoing").await?;
            set_rel(&st.db, target, me, "incoming").await?;
        }
    }
    notify_rel(st, me, target).await?;
    notify_rel(st, target, me).await?;
    let kind = relationship(&st.db, me, target).await?;
    Ok(json!({ "type": kind }))
}

#[derive(Deserialize)]
struct FriendByName {
    username: String,
}

async fn add_friend_by_name(State(st): State<AppState>, user: AuthUser, Json(b): Json<FriendByName>) -> ApiResult<Value> {
    let name = b.username.trim().trim_start_matches('@');
    let row: Option<(String,)> = sqlx::query_as("SELECT id FROM users WHERE lower(username) = lower($1)")
        .bind(name)
        .fetch_optional(&st.db)
        .await?;
    let (target,) = row.ok_or_else(|| AppError::not_found("ไม่พบผู้ใช้ชื่อนี้ ลองเช็คตัวสะกดอีกครั้ง"))?;
    Ok(Json(send_friend_request(&st, &user.id, &target).await?))
}

async fn add_friend_by_id(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(send_friend_request(&st, &user.id, &id).await?))
}

/// Removes a friend, cancels/declines a request, or unblocks.
async fn remove_relationship(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    let mine = relationship(&st.db, &user.id, &id).await?;
    if mine.is_none() {
        return Err(AppError::not_found("ไม่มีความสัมพันธ์กับผู้ใช้นี้"));
    }
    del_rel(&st.db, &user.id, &id).await?;
    if mine.as_deref() != Some("blocked") {
        let theirs = relationship(&st.db, &id, &user.id).await?;
        if theirs.as_deref() != Some("blocked") && del_rel(&st.db, &id, &user.id).await? {
            notify_rel(&st, &id, &user.id).await?;
        }
    }
    notify_rel(&st, &user.id, &id).await?;
    Ok(Json(json!({ "ok": true })))
}

async fn block_user(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<Value> {
    if id == user.id {
        return Err(AppError::bad_request("บล็อกตัวเองไม่ได้"));
    }
    public_user(&st.db, &id).await?;
    set_rel(&st.db, &user.id, &id, "blocked").await?;
    let theirs = relationship(&st.db, &id, &user.id).await?;
    if theirs.is_some() && theirs.as_deref() != Some("blocked") {
        del_rel(&st.db, &id, &user.id).await?;
        notify_rel(&st, &id, &user.id).await?;
    }
    notify_rel(&st, &user.id, &id).await?;
    Ok(Json(json!({ "ok": true })))
}
