mod api;
mod auth;
mod db;
mod dms;
mod error;
mod gateway;
mod messages;
mod oauth;
mod perms;
mod ratelimit;
mod servers;
mod state;
mod users;
mod voice;

use std::{collections::HashMap, net::SocketAddr, path::PathBuf, str::FromStr, sync::Arc};

use axum::{
    http::{header, HeaderValue},
    routing::get,
    Router,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tokio::sync::broadcast;
use tower_http::{services::ServeDir, set_header::SetResponseHeaderLayer, trace::TraceLayer};

use crate::state::{AppState, Config, OAuthProvider};

/// Where data lives: DATA_DIR (e.g. /data in Docker) or the current folder.
fn data_path(name: &str) -> PathBuf {
    std::env::var("DATA_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(".")).join(name)
}

/// Reads the JWT signing secret from NEXUS_SECRET, or a local file, creating it on first run.
fn load_secret() -> anyhow::Result<Vec<u8>> {
    if let Ok(s) = std::env::var("NEXUS_SECRET").map(|s| s.trim().to_string()) {
        if !s.is_empty() {
            return Ok(s.into_bytes());
        }
    }
    let path = data_path("nexus_secret.key");
    if let Ok(s) = std::fs::read_to_string(&path) {
        return Ok(s.trim().as_bytes().to_vec());
    }
    let secret = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    std::fs::write(&path, &secret)?;
    Ok(secret.into_bytes())
}

/// Drops connection-string options sqlx doesn't understand (Neon adds `channel_binding`).
fn strip_unsupported_params(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else { return url.to_string() };
    let kept: Vec<&str> = query.split('&').filter(|kv| !kv.starts_with("channel_binding=")).collect();
    if kept.is_empty() { base.to_string() } else { format!("{base}?{}", kept.join("&")) }
}

fn provider(prefix: &str) -> Option<OAuthProvider> {
    let client_id = std::env::var(format!("{prefix}_CLIENT_ID")).ok().filter(|s| !s.is_empty())?;
    let client_secret = std::env::var(format!("{prefix}_CLIENT_SECRET")).ok().filter(|s| !s.is_empty())?;
    Some(OAuthProvider { client_id, client_secret })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Settings can live in a .env file next to Cargo.toml (see .env.example).
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "nexus=info,tower_http=warn".into()),
        )
        .init();

    if let Ok(dir) = std::env::var("DATA_DIR") {
        std::fs::create_dir_all(dir)?;
    }
    // Postgres connection string, e.g. from Neon (free): postgresql://user:pass@host/db?sslmode=require
    let db_url = std::env::var("DATABASE_URL")
        .map_err(|_| anyhow::anyhow!("DATABASE_URL is not set. Put your Postgres connection string in .env (see .env.example)"))?;
    let options = PgConnectOptions::from_str(&strip_unsupported_params(&db_url))?;
    let db = PgPoolOptions::new()
        .max_connections(5)
        .acquire_timeout(std::time::Duration::from_secs(30)) // free databases may need a moment to wake up
        .connect_with(options)
        .await?;
    db::migrate(&db).await?;

    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(3000);
    let config = Config {
        public_url: std::env::var("PUBLIC_URL")
            .ok()
            .map(|u| u.trim().trim_end_matches('/').to_string())
            .filter(|u| !u.is_empty()),
        google: provider("GOOGLE"),
        github: provider("GITHUB"),
    };
    tracing::info!(
        "sign-in providers: google={} github={}",
        config.google.is_some(),
        config.github.is_some()
    );

    let (events, _) = broadcast::channel(1024);
    let state = AppState {
        db,
        events,
        jwt_secret: Arc::new(load_secret()?),
        presence: Arc::new(std::sync::Mutex::new(HashMap::new())),
        config: Arc::new(config),
        voice: Arc::new(std::sync::Mutex::new(HashMap::new())),
        ice_servers: Arc::new(voice::ice_servers_from_env()),
        http: reqwest::Client::builder().user_agent("nexus-chat").build()?,
    };

    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/static").into());
    let limiter = ratelimit::RateLimiter::default();
    let api = users::router()
        .merge(servers::router())
        .merge(messages::router())
        .merge(dms::router());
    let app = Router::new()
        .nest("/api", api)
        .merge(oauth::router())
        .route("/ws", get(gateway::ws_handler))
        .route("/files/{id}", get(messages::serve_file))
        .fallback_service(ServeDir::new(static_dir))
        // Always revalidate the web app files so updates show up on refresh.
        // (/files sets its own long cache header, which this leaves alone.)
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("strict-origin-when-cross-origin"),
        ))
        .layer(axum::middleware::from_fn_with_state(limiter, ratelimit::middleware))
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    // HOST=0.0.0.0 to accept connections from other machines (Docker / a VPS).
    let host: std::net::IpAddr = std::env::var("HOST").ok().and_then(|h| h.parse().ok()).unwrap_or([127, 0, 0, 1].into());
    let addr = SocketAddr::new(host, port);
    tracing::info!("JLC Nexus Cord is running at http://{addr}");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
