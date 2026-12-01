//! Sign in with Google / GitHub (OAuth 2.0 authorization-code flow).
//!
//! GET /auth/{provider}/start[?link=<ticket>]  -> redirect to the provider
//! GET /auth/{provider}/callback               -> back here; we sign the user in and
//!                                                redirect to `/#token=...`
//!
//! `state` is a short-lived signed token holding a random nonce that must match a
//! cookie set on /start, so a callback can't be replayed from another browser.
//! A `link` ticket (from POST /api/auth/link-ticket) attaches the provider to the
//! signed-in account instead of creating/using a separate one.

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap},
    response::{AppendHeaders, IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    api::{new_id, now_ms, public_user},
    auth::{self, AuthUser},
    error::{ApiResult, AppError},
    state::{AppState, Audience, OAuthProvider},
    users::{create_user, unique_username, NewUser},
};

const COOKIE: &str = "nexus_oauth";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/{provider}/start", get(start))
        .route("/auth/{provider}/callback", get(callback))
        .route("/api/auth/link-ticket", post(link_ticket))
}

#[derive(Serialize, Deserialize)]
struct StateClaims {
    nonce: String,
    provider: String,
    link: Option<String>,
    exp: usize,
}

#[derive(Serialize, Deserialize)]
struct LinkClaims {
    sub: String,
    purpose: String,
    exp: usize,
}

fn exp_in(secs: u64) -> usize {
    (now_ms() as u64 / 1000 + secs) as usize
}

fn sign<T: Serialize>(st: &AppState, claims: &T) -> Result<String, AppError> {
    encode(&Header::default(), claims, &EncodingKey::from_secret(&st.jwt_secret))
        .map_err(|_| AppError::internal("sign failed"))
}

fn verify<T: for<'de> Deserialize<'de>>(st: &AppState, token: &str) -> Option<T> {
    decode::<T>(token, &DecodingKey::from_secret(&st.jwt_secret), &Validation::default())
        .ok()
        .map(|d| d.claims)
}

fn provider_config<'a>(st: &'a AppState, provider: &str) -> Option<&'a OAuthProvider> {
    match provider {
        "google" => st.config.google.as_ref(),
        "github" => st.config.github.as_ref(),
        _ => None,
    }
}

/// The site's own base URL as the browser sees it.
fn base_url(st: &AppState, headers: &HeaderMap) -> String {
    if let Some(url) = &st.config.public_url {
        return url.clone();
    }
    let get = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(|v| v.split(',').next().unwrap_or("").trim().to_string());
    let host = get("x-forwarded-host").or_else(|| get("host")).unwrap_or_else(|| "localhost:3000".into());
    let local = host.starts_with("localhost") || host.starts_with("127.0.0.1");
    let proto = get("x-forwarded-proto").unwrap_or_else(|| if local { "http".into() } else { "https".into() });
    format!("{proto}://{host}")
}

fn redirect_uri(base: &str, provider: &str) -> String {
    format!("{base}/auth/{provider}/callback")
}

fn fail(msg: &str) -> Response {
    let url = reqwest::Url::parse_with_params("http://x/", &[("oauth_error", msg)]).unwrap();
    // Put the message in the fragment so it never reaches server logs.
    Redirect::to(&format!("/#{}", url.query().unwrap_or(""))).into_response()
}

/// A 5-minute ticket that lets the browser start a "link this provider to my account" flow
/// without putting the long-lived session token in a URL.
async fn link_ticket(State(st): State<AppState>, user: AuthUser) -> ApiResult<Value> {
    let ticket = sign(&st, &LinkClaims { sub: user.id, purpose: "link".into(), exp: exp_in(300) })?;
    Ok(Json(json!({ "ticket": ticket })))
}

#[derive(Deserialize)]
struct StartQuery {
    link: Option<String>,
}

async fn start(
    State(st): State<AppState>,
    Path(provider): Path<String>,
    Query(q): Query<StartQuery>,
    headers: HeaderMap,
) -> Response {
    let Some(cfg) = provider_config(&st, &provider) else {
        return fail("ยังไม่ได้ตั้งค่าการเข้าสู่ระบบด้วยบริการนี้ (ดูวิธีตั้งค่าใน README)");
    };
    let link = match q.link.as_deref() {
        None => None,
        Some(t) => match verify::<LinkClaims>(&st, t) {
            Some(c) if c.purpose == "link" => Some(c.sub),
            _ => return fail("ลิงก์หมดอายุ ลองใหม่อีกครั้ง"),
        },
    };
    let nonce = new_id();
    let Ok(state) = sign(&st, &StateClaims { nonce: nonce.clone(), provider: provider.clone(), link, exp: exp_in(600) }) else {
        return fail("เริ่มการเข้าสู่ระบบไม่สำเร็จ");
    };
    let base = base_url(&st, &headers);
    let redirect = redirect_uri(&base, &provider);
    let url = match provider.as_str() {
        "google" => reqwest::Url::parse_with_params(
            "https://accounts.google.com/o/oauth2/v2/auth",
            &[
                ("client_id", cfg.client_id.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("response_type", "code"),
                ("scope", "openid email profile"),
                ("state", state.as_str()),
                ("prompt", "select_account"),
            ],
        ),
        _ => reqwest::Url::parse_with_params(
            "https://github.com/login/oauth/authorize",
            &[
                ("client_id", cfg.client_id.as_str()),
                ("redirect_uri", redirect.as_str()),
                ("scope", "read:user user:email"),
                ("state", state.as_str()),
            ],
        ),
    };
    let url = url.expect("valid provider url");
    let secure = if base.starts_with("https://") { "; Secure" } else { "" };
    let cookie = format!("{COOKIE}={nonce}; HttpOnly; SameSite=Lax; Path=/auth; Max-Age=600{secure}");
    (AppendHeaders([(header::SET_COOKIE, cookie)]), Redirect::to(url.as_str())).into_response()
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// What we learn about the person from the provider.
struct ProviderProfile {
    id: String,
    email: Option<String>,
    name: Option<String>,
    username_hint: String,
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_string())
}

async fn callback(
    State(st): State<AppState>,
    Path(provider): Path<String>,
    Query(q): Query<CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    let clear = AppendHeaders([(header::SET_COOKIE, format!("{COOKIE}=; Path=/auth; Max-Age=0"))]);
    if q.error.is_some() {
        return (clear, fail("ยกเลิกการเข้าสู่ระบบแล้ว")).into_response();
    }
    let (Some(code), Some(state)) = (q.code, q.state) else {
        return (clear, fail("ข้อมูลจากผู้ให้บริการไม่ครบ")).into_response();
    };
    let claims = match verify::<StateClaims>(&st, &state) {
        Some(c) if c.provider == provider => c,
        _ => return (clear, fail("การเข้าสู่ระบบหมดเวลา ลองใหม่อีกครั้ง")).into_response(),
    };
    if cookie_value(&headers, COOKIE).as_deref() != Some(claims.nonce.as_str()) {
        return (clear, fail("เซสชันไม่ตรงกัน ลองใหม่จากหน้าเดิมอีกครั้ง")).into_response();
    }
    let Some(cfg) = provider_config(&st, &provider).cloned() else {
        return (clear, fail("ยังไม่ได้ตั้งค่าการเข้าสู่ระบบด้วยบริการนี้")).into_response();
    };

    let redirect = redirect_uri(&base_url(&st, &headers), &provider);
    let profile = match provider.as_str() {
        "google" => google_profile(&st, &cfg, &code, &redirect).await,
        _ => github_profile(&st, &cfg, &code, &redirect).await,
    };
    let profile = match profile {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("oauth {provider} failed: {e}");
            return (clear, fail("ติดต่อผู้ให้บริการไม่สำเร็จ ลองใหม่อีกครั้ง")).into_response();
        }
    };

    match sign_in_with(&st, &provider, profile, claims.link).await {
        Ok(user_id) => match auth::make_token(&st, &user_id, &public_user(&st.db, &user_id).await.map(|u| u.username).unwrap_or_default()) {
            Ok(token) => (clear, Redirect::to(&format!("/#token={token}"))).into_response(),
            Err(_) => (clear, fail("เข้าสู่ระบบไม่สำเร็จ")).into_response(),
        },
        Err(e) => (clear, fail(&e.message)).into_response(),
    }
}

/// Finds or creates the user for this provider identity (or links it to `link_user`).
async fn sign_in_with(
    st: &AppState,
    provider: &str,
    p: ProviderProfile,
    link_user: Option<String>,
) -> Result<String, AppError> {
    let existing: Option<(String,)> =
        sqlx::query_as("SELECT user_id FROM identities WHERE provider = $1 AND provider_user_id = $2")
            .bind(provider)
            .bind(&p.id)
            .fetch_optional(&st.db)
            .await?;

    if let Some(link_to) = link_user {
        if let Some((owner,)) = &existing {
            if *owner != link_to {
                return Err(AppError::bad_request("บัญชีนี้ผูกกับผู้ใช้อื่นใน JLC Nexus Cord แล้ว"));
            }
            return Ok(link_to);
        }
        insert_identity(st, provider, &p, &link_to).await?;
        // A guest that links a provider becomes a normal account.
        sqlx::query("UPDATE users SET is_guest = FALSE WHERE id = $1").bind(&link_to).execute(&st.db).await?;
        if let Some(email) = &p.email {
            let _ = sqlx::query("UPDATE users SET email = $1 WHERE id = $2 AND email IS NULL")
                .bind(email)
                .bind(&link_to)
                .execute(&st.db)
                .await;
        }
        if let Ok(pu) = public_user(&st.db, &link_to).await {
            st.emit("USER_UPDATE", Audience::All, &pu);
        }
        return Ok(link_to);
    }

    if let Some((user_id,)) = existing {
        return Ok(user_id);
    }

    // New person. We deliberately don't merge into an existing account by email:
    // email sign-ups here aren't verified, so that could hand over someone's account.
    let username = unique_username(&st.db, &p.username_hint).await?;
    let email_free = match &p.email {
        Some(e) => sqlx::query_as::<_, (i64,)>("SELECT 1::BIGINT FROM users WHERE email = $1")
            .bind(e)
            .fetch_optional(&st.db)
            .await?
            .is_none(),
        None => false,
    };
    let user_id = create_user(
        &st.db,
        NewUser {
            username: &username,
            email: if email_free { p.email.as_deref() } else { None },
            password_hash: "",
            display_name: p.name.as_deref().map(|n| n.trim()).filter(|n| !n.is_empty()),
            is_guest: false,
        },
    )
    .await?;
    insert_identity(st, provider, &p, &user_id).await?;
    Ok(user_id)
}

async fn insert_identity(st: &AppState, provider: &str, p: &ProviderProfile, user_id: &str) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO identities (provider, provider_user_id, user_id, email, created_at) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(provider)
    .bind(&p.id)
    .bind(user_id)
    .bind(&p.email)
    .bind(now_ms())
    .execute(&st.db)
    .await?;
    Ok(())
}

async fn google_profile(st: &AppState, cfg: &OAuthProvider, code: &str, redirect: &str) -> anyhow::Result<ProviderProfile> {
    let token: Value = st
        .http
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("code", code),
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("redirect_uri", redirect),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let access = token["access_token"].as_str().ok_or_else(|| anyhow::anyhow!("no access_token"))?;
    let info: Value = st
        .http
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(access)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let id = info["sub"].as_str().ok_or_else(|| anyhow::anyhow!("no sub"))?.to_string();
    let email = if info["email_verified"].as_bool() == Some(true) {
        info["email"].as_str().map(str::to_lowercase)
    } else {
        None
    };
    let hint = email
        .as_deref()
        .and_then(|e| e.split('@').next())
        .or(info["given_name"].as_str())
        .unwrap_or("user")
        .to_string();
    Ok(ProviderProfile { id, email, name: info["name"].as_str().map(str::to_string), username_hint: hint })
}

async fn github_profile(st: &AppState, cfg: &OAuthProvider, code: &str, redirect: &str) -> anyhow::Result<ProviderProfile> {
    let token: Value = st
        .http
        .post("https://github.com/login/oauth/access_token")
        .header(header::ACCEPT, "application/json")
        .form(&[
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("code", code),
            ("redirect_uri", redirect),
        ])
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    let access = token["access_token"].as_str().ok_or_else(|| anyhow::anyhow!("no access_token"))?;
    let gh = |url: &'static str| {
        st.http
            .get(url)
            .bearer_auth(access)
            .header(header::ACCEPT, "application/vnd.github+json")
    };
    let user: Value = gh("https://api.github.com/user").send().await?.error_for_status()?.json().await?;
    let id = user["id"].as_i64().ok_or_else(|| anyhow::anyhow!("no id"))?.to_string();
    let emails: Value = gh("https://api.github.com/user/emails")
        .send()
        .await?
        .json()
        .await
        .unwrap_or(Value::Null);
    let email = emails
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|e| e["primary"].as_bool() == Some(true) && e["verified"].as_bool() == Some(true))
        })
        .and_then(|e| e["email"].as_str())
        .map(str::to_lowercase);
    let login = user["login"].as_str().unwrap_or("user").to_string();
    Ok(ProviderProfile { id, email, name: user["name"].as_str().map(str::to_string), username_hint: login })
}
