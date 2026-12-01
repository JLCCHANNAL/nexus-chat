use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{extract::FromRequestParts, http::request::Parts};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

use crate::{error::AppError, state::AppState};

/// Sessions last 7 days from the last activity: the client refreshes its token while in use.
const TOKEN_DAYS: u64 = 7;

#[derive(Serialize, Deserialize)]
struct Claims {
    sub: String,
    name: String,
    exp: usize,
}

/// The logged-in user, extracted from `Authorization: Bearer <token>`.
#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
}

pub fn hash_password(password: &str) -> Result<String, AppError> {
    let salt = SaltString::encode_b64(uuid::Uuid::new_v4().as_bytes())
        .map_err(|_| AppError::internal("salt failed"))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| AppError::internal("hash failed"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|h| Argon2::default().verify_password(password.as_bytes(), &h).is_ok())
        .unwrap_or(false)
}

pub fn make_token(state: &AppState, id: &str, username: &str) -> Result<String, AppError> {
    let exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + TOKEN_DAYS * 24 * 3600;
    let claims = Claims { sub: id.to_string(), name: username.to_string(), exp: exp as usize };
    encode(&Header::default(), &claims, &EncodingKey::from_secret(&state.jwt_secret))
        .map_err(|_| AppError::internal("token failed"))
}

pub fn verify_token(state: &AppState, token: &str) -> Result<AuthUser, AppError> {
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(&state.jwt_secret),
        &Validation::default(),
    )
    .map_err(|_| AppError::unauthorized("กรุณาเข้าสู่ระบบใหม่"))?;
    Ok(AuthUser { id: data.claims.sub, username: data.claims.name })
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let token = parts
            .headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(|| AppError::unauthorized("ยังไม่ได้เข้าสู่ระบบ"))?;
        verify_token(state, token)
    }
}
