use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::broadcast;

/// Who receives an event.
#[derive(Clone, Debug)]
pub enum Audience {
    /// Every connected client.
    All,
    /// Members of one server.
    Server(String),
    /// Specific users (e.g. the two people in a DM).
    Users(Vec<String>),
}

/// A realtime event pushed to connected clients over the gateway.
#[derive(Clone, Debug, Serialize)]
pub struct Event {
    /// Event type, e.g. `MESSAGE_CREATE`.
    pub t: &'static str,
    #[serde(skip)]
    pub audience: Audience,
    /// Event payload.
    pub d: serde_json::Value,
}

/// A connected user: how many gateway connections they have and the status they chose.
#[derive(Clone, Debug)]
pub struct Presence {
    pub conns: usize,
    pub status: String,
}

/// What other people see: "invisible" shows as "offline".
pub fn visible_status(status: &str) -> &str {
    match status {
        "invisible" => "offline",
        s => s,
    }
}

#[derive(Clone)]
pub struct OAuthProvider {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Clone)]
pub struct Config {
    /// Fixed base URL for OAuth redirects (PUBLIC_URL). When unset, it is taken from
    /// each request's Host / X-Forwarded-* headers, so the same server works on
    /// localhost, a tunnel or a real domain without changes.
    pub public_url: Option<String>,
    pub google: Option<OAuthProvider>,
    pub github: Option<OAuthProvider>,
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub events: broadcast::Sender<Event>,
    pub jwt_secret: Arc<Vec<u8>>,
    /// user id -> presence, for users with at least one open gateway connection
    pub presence: Arc<Mutex<HashMap<String, Presence>>>,
    pub config: Arc<Config>,
    /// channel id -> people in that voice room
    pub voice: Arc<Mutex<HashMap<String, crate::voice::VoiceRoom>>>,
    /// WebRTC ICE servers handed to clients joining voice
    pub ice_servers: Arc<serde_json::Value>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn emit(&self, t: &'static str, audience: Audience, d: impl Serialize) {
        let d = serde_json::to_value(d).unwrap_or_default();
        // Err only means nobody is connected right now; that's fine.
        let _ = self.events.send(Event { t, audience, d });
    }

    pub fn to_user(&self, t: &'static str, user_id: &str, d: impl Serialize) {
        self.emit(t, Audience::Users(vec![user_id.to_string()]), d);
    }

    /// Status other users currently see for `user_id`.
    pub fn status_of(&self, user_id: &str) -> String {
        self.presence
            .lock()
            .unwrap()
            .get(user_id)
            .map(|p| visible_status(&p.status).to_string())
            .unwrap_or_else(|| "offline".into())
    }
}
