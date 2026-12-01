//! Simple in-memory rate limiting per client IP (fixed one-minute windows).
//! Enough to stop password guessing, account spam and flooding on a single server.

use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

const WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
pub struct RateLimiter {
    hits: Arc<Mutex<HashMap<(String, &'static str), (Instant, u32)>>>,
}

/// Which bucket a request falls in, and how many requests per minute it allows.
fn rule(method: &Method, path: &str) -> Option<(&'static str, u32)> {
    let write = *method != Method::GET && *method != Method::HEAD;
    if path == "/api/auth/guest" {
        Some(("guest", 5))
    } else if path.starts_with("/api/auth/") && write {
        Some(("auth", 10))
    } else if path.starts_with("/auth/") {
        Some(("oauth", 20))
    } else if path == "/api/uploads" {
        Some(("upload", 30))
    } else if path == "/ws" {
        Some(("ws", 30))
    } else if path.starts_with("/api/") && write {
        Some(("write", 120))
    } else if path.starts_with("/api/") {
        Some(("read", 600))
    } else {
        None
    }
}

/// Real client IP: Cloudflare / reverse-proxy headers first, then the socket address.
fn client_ip(headers: &HeaderMap, peer: Option<SocketAddr>) -> String {
    let from = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(|v| v.split(',').next().unwrap_or("").trim().to_string());
    from("cf-connecting-ip")
        .or_else(|| from("x-forwarded-for"))
        .filter(|s| !s.is_empty())
        .or_else(|| peer.map(|p| p.ip().to_string()))
        .unwrap_or_else(|| "unknown".into())
}

impl RateLimiter {
    /// Returns seconds to wait if the limit is exceeded.
    fn check(&self, ip: String, bucket: &'static str, limit: u32) -> Option<u64> {
        let now = Instant::now();
        let mut map = self.hits.lock().unwrap();
        if map.len() > 50_000 {
            map.retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
        }
        let entry = map.entry((ip, bucket)).or_insert((now, 0));
        if now.duration_since(entry.0) >= WINDOW {
            *entry = (now, 0);
        }
        entry.1 += 1;
        (entry.1 > limit).then(|| (WINDOW - now.duration_since(entry.0)).as_secs().max(1))
    }
}

pub async fn middleware(State(limiter): State<RateLimiter>, req: Request<Body>, next: Next) -> Response {
    if let Some((bucket, limit)) = rule(req.method(), req.uri().path()) {
        let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
        let ip = client_ip(req.headers(), peer);
        if let Some(wait) = limiter.check(ip, bucket, limit) {
            let mut res = (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "error": format!("ส่งคำขอถี่เกินไป ลองใหม่ในอีก {wait} วินาที") })),
            )
                .into_response();
            res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(wait));
            return res;
        }
    }
    next.run(req).await
}
