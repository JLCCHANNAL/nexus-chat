//! Messages: history, send, edit, delete, replies, reactions and file attachments.

use std::collections::HashMap;

use axum::{
    extract::{DefaultBodyLimit, Multipart, Path, Query, State},
    http::header,
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::SqlitePool;

use crate::{
    api::{blocked_either, channel_access, like_escape, new_id, now_ms, Scope},
    perms::{self, member_perms},
    auth::AuthUser,
    error::{ApiResult, AppError},
    state::AppState,
};

pub const MAX_UPLOAD: usize = 10 * 1024 * 1024;
const MAX_ATTACHMENTS: usize = 10;
const MAX_DISTINCT_REACTIONS: i64 = 20;

const MSG_SELECT: &str = "SELECT m.id, m.channel_id, m.author_id,
    COALESCE(u.display_name, u.username) AS author_name, u.username AS author_username,
    CASE WHEN u.avatar_id IS NULL THEN NULL ELSE '/files/' || u.avatar_id END AS author_avatar,
    m.content, m.created_at, m.edited_at, m.reply_to, m.pinned_at
    FROM messages m JOIN users u ON u.id = m.author_id";

// ---------- models ----------

#[derive(sqlx::FromRow)]
struct MessageRow {
    id: String,
    channel_id: String,
    author_id: String,
    author_name: String,
    author_username: String,
    author_avatar: Option<String>,
    content: String,
    created_at: i64,
    edited_at: Option<i64>,
    reply_to: Option<String>,
    pinned_at: Option<i64>,
}

#[derive(Serialize, Clone)]
pub struct Attachment {
    id: String,
    filename: String,
    content_type: String,
    size: i64,
    url: String,
}

impl Attachment {
    fn new(id: String, filename: String, content_type: String, size: i64) -> Self {
        let url = format!("/files/{id}");
        Self { id, filename, content_type, size, url }
    }
}

#[derive(Serialize)]
struct Reaction {
    emoji: String,
    count: usize,
    users: Vec<String>,
}

#[derive(Serialize, Clone)]
struct ReplyPreview {
    id: String,
    author_id: String,
    author_name: String,
    content: String,
}

#[derive(Serialize)]
pub struct MessageOut {
    id: String,
    channel_id: String,
    /// `null` for direct messages.
    server_id: Option<String>,
    author_id: String,
    /// Display name (falls back to username).
    author_name: String,
    author_username: String,
    author_avatar: Option<String>,
    content: String,
    created_at: i64,
    edited_at: Option<i64>,
    reply_to: Option<String>,
    pinned_at: Option<i64>,
    /// Preview of the replied-to message; `null` with `reply_to` set means it was deleted.
    reply: Option<ReplyPreview>,
    reactions: Vec<Reaction>,
    attachments: Vec<Attachment>,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/channels/{id}/messages", get(list_messages).post(send_message))
        .route("/messages/{id}", patch(edit_message).delete(delete_message))
        .route("/messages/{id}/reactions/{emoji}", put(add_reaction).delete(remove_reaction))
        .route("/messages/{id}/pin", put(pin_message).delete(unpin_message))
        .route("/channels/{id}/pins", get(list_pins))
        .route("/search", get(search))
        .route(
            "/uploads",
            post(upload).layer(DefaultBodyLimit::max(MAX_UPLOAD + 64 * 1024)),
        )
}

// ---------- helpers ----------

fn placeholders(n: usize) -> String {
    vec!["?"; n].join(",")
}

async fn fetch_row(db: &SqlitePool, id: &str) -> Result<MessageRow, AppError> {
    let sql = format!("{MSG_SELECT} WHERE m.id = ?");
    sqlx::query_as::<_, MessageRow>(&sql)
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| AppError::not_found("ไม่พบข้อความนี้"))
}

/// Loads a message and checks that `user_id` can see it.
async fn message_ctx(db: &SqlitePool, id: &str, user_id: &str) -> Result<(MessageRow, Scope), AppError> {
    let row = fetch_row(db, id).await?;
    let scope = channel_access(db, &row.channel_id, user_id).await?;
    Ok((row, scope))
}

/// Attaches reactions, attachments and reply previews to raw message rows.
async fn hydrate(
    db: &SqlitePool,
    scope: &Scope,
    rows: Vec<MessageRow>,
) -> Result<Vec<MessageOut>, AppError> {
    if rows.is_empty() {
        return Ok(vec![]);
    }
    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let ph = placeholders(ids.len());

    let sql = format!(
        "SELECT message_id, emoji, user_id FROM reactions WHERE message_id IN ({ph}) ORDER BY created_at"
    );
    let mut q = sqlx::query_as::<_, (String, String, String)>(&sql);
    for id in &ids {
        q = q.bind(id);
    }
    let mut reactions: HashMap<String, Vec<Reaction>> = HashMap::new();
    for (mid, emoji, uid) in q.fetch_all(db).await? {
        let list = reactions.entry(mid).or_default();
        match list.iter_mut().find(|r| r.emoji == emoji) {
            Some(r) => {
                r.count += 1;
                r.users.push(uid);
            }
            None => list.push(Reaction { emoji, count: 1, users: vec![uid] }),
        }
    }

    let sql = format!(
        "SELECT id, message_id, filename, content_type, size FROM attachments
         WHERE message_id IN ({ph}) ORDER BY created_at"
    );
    let mut q = sqlx::query_as::<_, (String, String, String, String, i64)>(&sql);
    for id in &ids {
        q = q.bind(id);
    }
    let mut attachments: HashMap<String, Vec<Attachment>> = HashMap::new();
    for (id, mid, filename, content_type, size) in q.fetch_all(db).await? {
        attachments.entry(mid).or_default().push(Attachment::new(id, filename, content_type, size));
    }

    let reply_ids: Vec<String> = rows.iter().filter_map(|r| r.reply_to.clone()).collect();
    let mut replies: HashMap<String, ReplyPreview> = HashMap::new();
    if !reply_ids.is_empty() {
        let sql = format!(
            "SELECT m.id, m.author_id, COALESCE(u.display_name, u.username), m.content FROM messages m
             JOIN users u ON u.id = m.author_id WHERE m.id IN ({})",
            placeholders(reply_ids.len())
        );
        let mut q = sqlx::query_as::<_, (String, String, String, String)>(&sql);
        for id in &reply_ids {
            q = q.bind(id);
        }
        for (id, author_id, author_name, content) in q.fetch_all(db).await? {
            let content: String = content.chars().take(120).collect();
            replies.insert(id.clone(), ReplyPreview { id, author_id, author_name, content });
        }
    }

    Ok(rows
        .into_iter()
        .map(|r| {
            let reply = r.reply_to.as_ref().and_then(|id| replies.get(id).cloned());
            let reactions = reactions.remove(&r.id).unwrap_or_default();
            let attachments = attachments.remove(&r.id).unwrap_or_default();
            MessageOut {
                id: r.id,
                channel_id: r.channel_id,
                server_id: scope.server_id(),
                author_id: r.author_id,
                author_name: r.author_name,
                author_username: r.author_username,
                author_avatar: r.author_avatar,
                content: r.content,
                created_at: r.created_at,
                edited_at: r.edited_at,
                reply_to: r.reply_to,
                pinned_at: r.pinned_at,
                reply,
                reactions,
                attachments,
            }
        })
        .collect())
}

async fn hydrate_one(db: &SqlitePool, scope: &Scope, id: &str) -> Result<MessageOut, AppError> {
    let row = fetch_row(db, id).await?;
    hydrate(db, scope, vec![row])
        .await?
        .pop()
        .ok_or_else(|| AppError::not_found("ไม่พบข้อความนี้"))
}

// ---------- list / send ----------

#[derive(Deserialize)]
struct ListQuery {
    before: Option<i64>,
    limit: Option<i64>,
}

async fn list_messages(
    State(st): State<AppState>,
    user: AuthUser,
    Path(channel_id): Path<String>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Vec<MessageOut>> {
    let scope = channel_access(&st.db, &channel_id, &user.id).await?;
    let limit = q.limit.unwrap_or(50).clamp(1, 100);
    let before = q.before.unwrap_or(i64::MAX);
    let sql = format!(
        "{MSG_SELECT} WHERE m.channel_id = ? AND m.created_at < ? ORDER BY m.created_at DESC LIMIT ?"
    );
    let mut rows: Vec<MessageRow> = sqlx::query_as(&sql)
        .bind(&channel_id)
        .bind(before)
        .bind(limit)
        .fetch_all(&st.db)
        .await?;
    rows.reverse();
    Ok(Json(hydrate(&st.db, &scope, rows).await?))
}

#[derive(Deserialize)]
struct SendBody {
    #[serde(default)]
    content: String,
    reply_to: Option<String>,
    #[serde(default)]
    attachment_ids: Vec<String>,
}

async fn send_message(
    State(st): State<AppState>,
    user: AuthUser,
    Path(channel_id): Path<String>,
    Json(b): Json<SendBody>,
) -> ApiResult<MessageOut> {
    let scope = channel_access(&st.db, &channel_id, &user.id).await?;
    match &scope {
        Scope::Server(server_id) => {
            let p = member_perms(&st.db, server_id, &user.id).await?;
            if !p.has(perms::SEND_MESSAGES) {
                return Err(AppError::forbidden("คุณไม่มีสิทธิ์ส่งข้อความในเซิร์ฟเวอร์นี้"));
            }
            if !b.attachment_ids.is_empty() && !p.has(perms::ATTACH_FILES) {
                return Err(AppError::forbidden("คุณไม่มีสิทธิ์แนบไฟล์ในเซิร์ฟเวอร์นี้"));
            }
        }
        Scope::Dm(_) => {
            let other = scope.dm_other(&user.id).unwrap_or_default();
            if blocked_either(&st.db, &user.id, &other).await? {
                return Err(AppError::forbidden("ส่งข้อความถึงผู้ใช้นี้ไม่ได้"));
            }
        }
    }
    let content = b.content.trim();
    if content.chars().count() > 2000 {
        return Err(AppError::bad_request("ข้อความยาวเกิน 2000 ตัว"));
    }
    if content.is_empty() && b.attachment_ids.is_empty() {
        return Err(AppError::bad_request("พิมพ์ข้อความหรือแนบไฟล์ก่อนส่ง"));
    }
    if b.attachment_ids.len() > MAX_ATTACHMENTS {
        return Err(AppError::bad_request("แนบไฟล์ได้สูงสุด 10 ไฟล์ต่อข้อความ"));
    }
    if let Some(reply_id) = &b.reply_to {
        let target = fetch_row(&st.db, reply_id).await;
        if !matches!(target, Ok(ref r) if r.channel_id == channel_id) {
            return Err(AppError::bad_request("ไม่พบข้อความที่ต้องการตอบกลับ"));
        }
    }

    let id = new_id();
    let now = now_ms();
    let mut tx = st.db.begin().await?;
    sqlx::query(
        "INSERT INTO messages (id, channel_id, author_id, content, created_at, reply_to)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&channel_id)
    .bind(&user.id)
    .bind(content)
    .bind(now)
    .bind(&b.reply_to)
    .execute(&mut *tx)
    .await?;
    for att in &b.attachment_ids {
        let res = sqlx::query(
            "UPDATE attachments SET message_id = ?
             WHERE id = ? AND uploader_id = ? AND message_id IS NULL",
        )
        .bind(&id)
        .bind(att)
        .bind(&user.id)
        .execute(&mut *tx)
        .await?;
        if res.rows_affected() != 1 {
            return Err(AppError::bad_request("ไฟล์แนบไม่ถูกต้อง ลองอัปโหลดใหม่"));
        }
    }
    sqlx::query("UPDATE channels SET last_message_at = ? WHERE id = ?")
        .bind(now)
        .bind(&channel_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    let msg = hydrate_one(&st.db, &scope, &id).await?;
    st.emit("MESSAGE_CREATE", scope.audience(), &msg);
    Ok(Json(msg))
}

// ---------- edit / delete ----------

#[derive(Deserialize)]
struct EditBody {
    content: String,
}

async fn edit_message(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    Json(b): Json<EditBody>,
) -> ApiResult<MessageOut> {
    let (row, scope) = message_ctx(&st.db, &id, &user.id).await?;
    if row.author_id != user.id {
        return Err(AppError::forbidden("แก้ไขได้เฉพาะข้อความของตัวเอง"));
    }
    let content = b.content.trim();
    if content.chars().count() > 2000 {
        return Err(AppError::bad_request("ข้อความยาวเกิน 2000 ตัว"));
    }
    if content.is_empty() {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM attachments WHERE message_id = ?")
            .bind(&id)
            .fetch_one(&st.db)
            .await?;
        if n == 0 {
            return Err(AppError::bad_request("ข้อความว่างไม่ได้ ถ้าจะลบให้ใช้ปุ่มลบ"));
        }
    }
    sqlx::query("UPDATE messages SET content = ?, edited_at = ? WHERE id = ?")
        .bind(content)
        .bind(now_ms())
        .bind(&id)
        .execute(&st.db)
        .await?;
    let msg = hydrate_one(&st.db, &scope, &id).await?;
    st.emit("MESSAGE_UPDATE", scope.audience(), &msg);
    Ok(Json(msg))
}

async fn delete_message(
    State(st): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let (row, scope) = message_ctx(&st.db, &id, &user.id).await?;
    if row.author_id != user.id {
        // In a server the owner may moderate; in a DM only the author can delete.
        let can_moderate = match &scope {
            Scope::Server(server_id) => member_perms(&st.db, server_id, &user.id).await?.has(perms::MANAGE_MESSAGES),
            Scope::Dm(_) => false,
        };
        if !can_moderate {
            return Err(AppError::forbidden("ลบได้เฉพาะข้อความของตัวเอง"));
        }
    }
    let files: Vec<(String,)> = sqlx::query_as("SELECT id FROM attachments WHERE message_id = ?")
        .bind(&id)
        .fetch_all(&st.db)
        .await?;
    // reactions and attachment rows go with it (ON DELETE CASCADE)
    sqlx::query("DELETE FROM messages WHERE id = ?").bind(&id).execute(&st.db).await?;
    for (fid,) in files {
        let _ = tokio::fs::remove_file(st.upload_dir.join(fid)).await;
    }
    st.emit(
        "MESSAGE_DELETE",
        scope.audience(),
        json!({ "id": id, "channel_id": row.channel_id, "server_id": scope.server_id() }),
    );
    Ok(Json(json!({ "ok": true })))
}

// ---------- reactions ----------

fn valid_emoji(e: &str) -> bool {
    let n = e.chars().count();
    (1..=16).contains(&n) && !e.chars().any(|c| c.is_whitespace() || c.is_ascii_alphabetic())
}

async fn add_reaction(
    State(st): State<AppState>,
    user: AuthUser,
    Path((id, emoji)): Path<(String, String)>,
) -> ApiResult<Value> {
    if !valid_emoji(&emoji) {
        return Err(AppError::bad_request("อีโมจิไม่ถูกต้อง"));
    }
    let (row, scope) = message_ctx(&st.db, &id, &user.id).await?;
    if let Scope::Server(server_id) = &scope {
        if !member_perms(&st.db, server_id, &user.id).await?.has(perms::ADD_REACTIONS) {
            return Err(AppError::forbidden("คุณไม่มีสิทธิ์เพิ่มรีแอคชันในเซิร์ฟเวอร์นี้"));
        }
    }
    let (distinct, has_this): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(DISTINCT emoji), COALESCE(SUM(emoji = ?), 0) FROM reactions WHERE message_id = ?",
    )
    .bind(&emoji)
    .bind(&id)
    .fetch_one(&st.db)
    .await?;
    if has_this == 0 && distinct >= MAX_DISTINCT_REACTIONS {
        return Err(AppError::bad_request("ข้อความนี้มีรีแอคชันครบ 20 แบบแล้ว"));
    }
    let res = sqlx::query(
        "INSERT OR IGNORE INTO reactions (message_id, user_id, emoji, created_at) VALUES (?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&user.id)
    .bind(&emoji)
    .bind(now_ms())
    .execute(&st.db)
    .await?;
    if res.rows_affected() == 1 {
        st.emit(
            "REACTION_ADD",
            scope.audience(),
            json!({ "message_id": id, "channel_id": row.channel_id, "emoji": emoji, "user_id": user.id }),
        );
    }
    Ok(Json(json!({ "ok": true })))
}

async fn remove_reaction(
    State(st): State<AppState>,
    user: AuthUser,
    Path((id, emoji)): Path<(String, String)>,
) -> ApiResult<Value> {
    let (row, scope) = message_ctx(&st.db, &id, &user.id).await?;
    let res = sqlx::query("DELETE FROM reactions WHERE message_id = ? AND user_id = ? AND emoji = ?")
        .bind(&id)
        .bind(&user.id)
        .bind(&emoji)
        .execute(&st.db)
        .await?;
    if res.rows_affected() == 1 {
        st.emit(
            "REACTION_REMOVE",
            scope.audience(),
            json!({ "message_id": id, "channel_id": row.channel_id, "emoji": emoji, "user_id": user.id }),
        );
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------- pins ----------

async fn set_pin(st: &AppState, user: &AuthUser, id: &str, pin: bool) -> Result<MessageOut, AppError> {
    let (_, scope) = message_ctx(&st.db, id, &user.id).await?;
    if let Scope::Server(server_id) = &scope {
        member_perms(&st.db, server_id, &user.id).await?.require(perms::MANAGE_MESSAGES)?;
    }
    if pin {
        sqlx::query("UPDATE messages SET pinned_at = ?, pinned_by = ? WHERE id = ?")
            .bind(now_ms())
            .bind(&user.id)
            .bind(id)
            .execute(&st.db)
            .await?;
    } else {
        sqlx::query("UPDATE messages SET pinned_at = NULL, pinned_by = NULL WHERE id = ?")
            .bind(id)
            .execute(&st.db)
            .await?;
    }
    let msg = hydrate_one(&st.db, &scope, id).await?;
    st.emit("MESSAGE_UPDATE", scope.audience(), &msg);
    Ok(msg)
}

async fn pin_message(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<MessageOut> {
    Ok(Json(set_pin(&st, &user, &id, true).await?))
}

async fn unpin_message(State(st): State<AppState>, user: AuthUser, Path(id): Path<String>) -> ApiResult<MessageOut> {
    Ok(Json(set_pin(&st, &user, &id, false).await?))
}

async fn list_pins(State(st): State<AppState>, user: AuthUser, Path(channel_id): Path<String>) -> ApiResult<Vec<MessageOut>> {
    let scope = channel_access(&st.db, &channel_id, &user.id).await?;
    let sql = format!("{MSG_SELECT} WHERE m.channel_id = ? AND m.pinned_at IS NOT NULL ORDER BY m.pinned_at DESC LIMIT 50");
    let rows: Vec<MessageRow> = sqlx::query_as(&sql).bind(&channel_id).fetch_all(&st.db).await?;
    Ok(Json(hydrate(&st.db, &scope, rows).await?))
}

// ---------- search ----------

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    server_id: Option<String>,
    channel_id: Option<String>,
}

/// Searches message text in one server (all its channels) or one channel/DM.
async fn search(State(st): State<AppState>, user: AuthUser, Query(q): Query<SearchQuery>) -> ApiResult<Vec<MessageOut>> {
    let text = q.q.trim();
    if text.chars().count() < 2 {
        return Err(AppError::bad_request("พิมพ์คำค้นหาอย่างน้อย 2 ตัว"));
    }
    let pattern = format!("%{}%", like_escape(text));
    let (scope, sql, bind_id) = match (q.server_id, q.channel_id) {
        (_, Some(channel_id)) => (
            channel_access(&st.db, &channel_id, &user.id).await?,
            format!("{MSG_SELECT} WHERE m.channel_id = ? AND m.content LIKE ? ESCAPE '\\' ORDER BY m.created_at DESC LIMIT 25"),
            channel_id,
        ),
        (Some(server_id), None) => {
            member_perms(&st.db, &server_id, &user.id).await?;
            (
                Scope::Server(server_id.clone()),
                format!("{MSG_SELECT} WHERE m.channel_id IN (SELECT id FROM channels WHERE server_id = ?)
                         AND m.content LIKE ? ESCAPE '\\' ORDER BY m.created_at DESC LIMIT 25"),
                server_id,
            )
        }
        (None, None) => return Err(AppError::bad_request("ต้องระบุ server_id หรือ channel_id")),
    };
    let rows: Vec<MessageRow> = sqlx::query_as(&sql).bind(&bind_id).bind(&pattern).fetch_all(&st.db).await?;
    Ok(Json(hydrate(&st.db, &scope, rows).await?))
}

// ---------- uploads ----------

fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("file");
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '<' | '>' | ':' | '|' | '?' | '*'))
        .take(100)
        .collect();
    if clean.trim().is_empty() { "file".into() } else { clean }
}

fn is_inline_image(content_type: &str) -> bool {
    matches!(content_type, "image/png" | "image/jpeg" | "image/gif" | "image/webp")
}

async fn upload(
    State(st): State<AppState>,
    user: AuthUser,
    mut mp: Multipart,
) -> ApiResult<Attachment> {
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(|_| AppError::bad_request("อัปโหลดไม่สำเร็จ (ไฟล์อาจใหญ่เกิน 10 MB)"))?
    {
        if field.name() != Some("file") {
            continue;
        }
        let filename = sanitize_filename(field.file_name().unwrap_or("file"));
        let content_type = field.content_type().unwrap_or("application/octet-stream").to_string();
        let data = field
            .bytes()
            .await
            .map_err(|_| AppError::bad_request("อัปโหลดไม่สำเร็จ (ไฟล์อาจใหญ่เกิน 10 MB)"))?;
        if data.is_empty() {
            return Err(AppError::bad_request("ไฟล์ว่างเปล่า"));
        }
        if data.len() > MAX_UPLOAD {
            return Err(AppError::bad_request("ไฟล์ใหญ่เกิน 10 MB"));
        }
        let id = new_id();
        tokio::fs::write(st.upload_dir.join(&id), &data).await.map_err(|e| {
            tracing::error!("upload write failed: {e}");
            AppError::internal("บันทึกไฟล์ไม่สำเร็จ")
        })?;
        sqlx::query(
            "INSERT INTO attachments (id, message_id, uploader_id, filename, content_type, size, created_at)
             VALUES (?, NULL, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&user.id)
        .bind(&filename)
        .bind(&content_type)
        .bind(data.len() as i64)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
        return Ok(Json(Attachment::new(id, filename, content_type, data.len() as i64)));
    }
    Err(AppError::bad_request("ไม่พบไฟล์ที่อัปโหลด"))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// GET /files/{id} — serves an uploaded file. Only safe image types render inline;
/// everything else is forced to download so it can't run as a page on this origin.
pub async fn serve_file(State(st): State<AppState>, Path(id): Path<String>) -> Result<Response, AppError> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::not_found("ไม่พบไฟล์"));
    }
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT filename, content_type FROM attachments WHERE id = ?")
            .bind(&id)
            .fetch_optional(&st.db)
            .await?;
    let (filename, content_type) = row.ok_or_else(|| AppError::not_found("ไม่พบไฟล์"))?;
    let bytes = tokio::fs::read(st.upload_dir.join(&id))
        .await
        .map_err(|_| AppError::not_found("ไม่พบไฟล์"))?;

    let inline = is_inline_image(&content_type);
    let ctype = if inline { content_type } else { "application/octet-stream".to_string() };
    let disposition = format!(
        "{}; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        percent_encode(&filename)
    );
    Ok((
        [
            (header::CONTENT_TYPE, ctype),
            (header::CONTENT_DISPOSITION, disposition),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (header::CACHE_CONTROL, "private, max-age=31536000, immutable".to_string()),
        ],
        bytes,
    )
        .into_response())
}
