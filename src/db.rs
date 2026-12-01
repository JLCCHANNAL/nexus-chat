//! Database schema and migrations. Every step is idempotent, so it runs on each start
//! and brings older databases up to date.

use sqlx::SqlitePool;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id            TEXT PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT NOT NULL,
    created_at    INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS servers (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    owner_id    TEXT NOT NULL REFERENCES users(id),
    invite_code TEXT NOT NULL UNIQUE,
    created_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS members (
    server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    user_id   TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    joined_at INTEGER NOT NULL,
    PRIMARY KEY (server_id, user_id)
);
CREATE TABLE IF NOT EXISTS messages (
    id         TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    author_id  TEXT NOT NULL REFERENCES users(id),
    content    TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_messages_channel ON messages(channel_id, created_at);
CREATE INDEX IF NOT EXISTS idx_members_user ON members(user_id);
CREATE TABLE IF NOT EXISTS reactions (
    message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    emoji      TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (message_id, user_id, emoji)
);
CREATE TABLE IF NOT EXISTS attachments (
    id           TEXT PRIMARY KEY,
    message_id   TEXT REFERENCES messages(id) ON DELETE CASCADE,
    uploader_id  TEXT NOT NULL REFERENCES users(id),
    filename     TEXT NOT NULL,
    content_type TEXT NOT NULL,
    size         INTEGER NOT NULL,
    created_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_attachments_message ON attachments(message_id);
"#;

/// Tables added in v0.2 (profiles, sign-in providers, roles, categories, friends).
const SCHEMA_V2: &str = r#"
CREATE UNIQUE INDEX IF NOT EXISTS idx_users_email ON users(email COLLATE NOCASE);
CREATE TABLE IF NOT EXISTS identities (
    provider         TEXT NOT NULL,
    provider_user_id TEXT NOT NULL,
    user_id          TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    email            TEXT,
    created_at       INTEGER NOT NULL,
    PRIMARY KEY (provider, provider_user_id)
);
CREATE TABLE IF NOT EXISTS categories (
    id         TEXT PRIMARY KEY,
    server_id  TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    position   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS roles (
    id          TEXT PRIMARY KEY,
    server_id   TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    color       TEXT,
    position    INTEGER NOT NULL DEFAULT 0,
    permissions INTEGER NOT NULL DEFAULT 0,
    is_default  INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_roles_server ON roles(server_id);
CREATE TABLE IF NOT EXISTS member_roles (
    server_id TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    user_id   TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    role_id   TEXT NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, role_id)
);
CREATE INDEX IF NOT EXISTS idx_member_roles_server ON member_roles(server_id, user_id);
CREATE TABLE IF NOT EXISTS bans (
    server_id  TEXT NOT NULL REFERENCES servers(id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    banned_by  TEXT NOT NULL,
    reason     TEXT,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (server_id, user_id)
);
-- One row per direction: friend | incoming | outgoing | blocked
CREATE TABLE IF NOT EXISTS relationships (
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    other_id   TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    type       TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, other_id)
);
"#;

/// Columns added after the first version: (table, column, DDL).
const ADDED_COLUMNS: &[(&str, &str, &str)] = &[
    ("messages", "edited_at", "ALTER TABLE messages ADD COLUMN edited_at INTEGER"),
    ("messages", "reply_to", "ALTER TABLE messages ADD COLUMN reply_to TEXT"),
    ("messages", "pinned_at", "ALTER TABLE messages ADD COLUMN pinned_at INTEGER"),
    ("messages", "pinned_by", "ALTER TABLE messages ADD COLUMN pinned_by TEXT"),
    ("users", "email", "ALTER TABLE users ADD COLUMN email TEXT"),
    ("users", "display_name", "ALTER TABLE users ADD COLUMN display_name TEXT"),
    ("users", "avatar_id", "ALTER TABLE users ADD COLUMN avatar_id TEXT"),
    ("users", "bio", "ALTER TABLE users ADD COLUMN bio TEXT"),
    ("users", "status", "ALTER TABLE users ADD COLUMN status TEXT NOT NULL DEFAULT 'online'"),
    ("users", "custom_status", "ALTER TABLE users ADD COLUMN custom_status TEXT"),
    ("users", "is_guest", "ALTER TABLE users ADD COLUMN is_guest INTEGER NOT NULL DEFAULT 0"),
    ("servers", "icon_id", "ALTER TABLE servers ADD COLUMN icon_id TEXT"),
    ("channels", "category_id", "ALTER TABLE channels ADD COLUMN category_id TEXT"),
    ("channels", "topic", "ALTER TABLE channels ADD COLUMN topic TEXT"),
    ("channels", "position", "ALTER TABLE channels ADD COLUMN position INTEGER NOT NULL DEFAULT 0"),
];

/// A channel is either a server text channel (server_id set) or a DM between
/// two users (dm_a < dm_b set). `{table}` is replaced with the table name.
const CHANNELS_DDL: &str = r#"
CREATE TABLE IF NOT EXISTS {table} (
    id              TEXT PRIMARY KEY,
    server_id       TEXT REFERENCES servers(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    dm_a            TEXT REFERENCES users(id),
    dm_b            TEXT REFERENCES users(id),
    last_message_at INTEGER,
    UNIQUE (dm_a, dm_b),
    CHECK ((server_id IS NULL) <> (dm_a IS NULL))
);
"#;

pub async fn migrate(db: &SqlitePool) -> anyhow::Result<()> {
    sqlx::raw_sql(&CHANNELS_DDL.replace("{table}", "channels")).execute(db).await?;
    sqlx::raw_sql(SCHEMA).execute(db).await?;

    // v0.1 databases have server-only channels: rebuild the table to allow DMs.
    let cols: Vec<(String,)> = sqlx::query_as("SELECT name FROM pragma_table_info('channels')")
        .fetch_all(db)
        .await?;
    if !cols.iter().any(|c| c.0 == "dm_a") {
        let mut conn = db.acquire().await?;
        sqlx::query("PRAGMA foreign_keys = OFF").execute(&mut *conn).await?;
        let rebuild = format!(
            "BEGIN;
             {}
             INSERT INTO channels_new (id, server_id, name, created_at, last_message_at)
                 SELECT c.id, c.server_id, c.name, c.created_at,
                        (SELECT MAX(created_at) FROM messages m WHERE m.channel_id = c.id)
                 FROM channels c;
             DROP TABLE channels;
             ALTER TABLE channels_new RENAME TO channels;
             COMMIT;",
            CHANNELS_DDL.replace("{table}", "channels_new")
        );
        let result = sqlx::raw_sql(&rebuild).execute(&mut *conn).await;
        if result.is_err() {
            let _ = sqlx::query("ROLLBACK").execute(&mut *conn).await;
        }
        sqlx::query("PRAGMA foreign_keys = ON").execute(&mut *conn).await?;
        result?;
        tracing::info!("migrated: channels table now supports direct messages");
    }
    sqlx::raw_sql(
        "CREATE INDEX IF NOT EXISTS idx_channels_server ON channels(server_id);
         CREATE INDEX IF NOT EXISTS idx_channels_dm_b ON channels(dm_b);",
    )
    .execute(db)
    .await?;

    for (table, column, ddl) in ADDED_COLUMNS {
        let cols: Vec<(String,)> =
            sqlx::query_as(&format!("SELECT name FROM pragma_table_info('{table}')"))
                .fetch_all(db)
                .await?;
        if !cols.iter().any(|c| c.0 == *column) {
            sqlx::query(ddl).execute(db).await?;
            tracing::info!("migrated: added {table}.{column}");
        }
    }

    sqlx::raw_sql(SCHEMA_V2).execute(db).await?;

    // Every server needs an @everyone role.
    let added = sqlx::query(
        "INSERT INTO roles (id, server_id, name, color, position, permissions, is_default, created_at)
         SELECT lower(hex(randomblob(16))), s.id, '@everyone', NULL, 0, ?, 1, s.created_at
         FROM servers s
         WHERE NOT EXISTS (SELECT 1 FROM roles r WHERE r.server_id = s.id AND r.is_default = 1)",
    )
    .bind(crate::perms::DEFAULT_EVERYONE)
    .execute(db)
    .await?
    .rows_affected();
    if added > 0 {
        tracing::info!("migrated: added @everyone role to {added} server(s)");
    }
    Ok(())
}
