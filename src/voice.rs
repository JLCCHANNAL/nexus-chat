//! Voice channels: who is in which room, and relaying WebRTC signaling between them.
//!
//! Audio/video flows peer-to-peer between browsers (a small mesh per room); the server
//! only tracks membership and forwards offers/answers/ICE candidates over the gateway.
//! Clients send gateway frames:
//!   {"op":"voice_join","channel_id":..}  {"op":"voice_leave"}
//!   {"op":"voice_state","muted":..,"deafened":..,"video":"camera"|"screen"|null}
//!   {"op":"voice_signal","to_conn":..,"data":{..}}
//! and receive VOICE_READY (to the joiner), VOICE_STATE_UPDATE (to the server) and
//! VOICE_SIGNAL (to the target user, tagged with the target connection).

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{json, Value};

use crate::{
    api::now_ms,
    auth::AuthUser,
    perms::{self, member_perms},
    state::{AppState, Audience},
};

/// Max people in one voice room. Every member sends media to every other member,
/// so bigger rooms would need an SFU media server instead.
pub const MAX_ROOM: usize = 8;

#[derive(Clone, Debug, Serialize)]
pub struct VoiceMember {
    pub user_id: String,
    pub conn_id: String,
    pub muted: bool,
    pub deafened: bool,
    /// "camera" | "screen" when sending video
    pub video: Option<String>,
    pub joined_at: i64,
}

#[derive(Clone, Debug)]
pub struct VoiceRoom {
    pub server_id: String,
    pub members: Vec<VoiceMember>,
}

#[derive(Serialize)]
pub struct RoomOut<'a> {
    pub server_id: &'a str,
    pub channel_id: &'a str,
    pub members: &'a [VoiceMember],
}

/// Voice rooms of the given servers (for READY).
pub fn rooms_for(st: &AppState, servers: &HashSet<String>) -> Value {
    let rooms = st.voice.lock().unwrap();
    let out: Vec<Value> = rooms
        .iter()
        .filter(|(_, r)| servers.contains(&r.server_id) && !r.members.is_empty())
        .map(|(cid, r)| json!(RoomOut { server_id: &r.server_id, channel_id: cid, members: &r.members }))
        .collect();
    json!(out)
}

fn emit_state(st: &AppState, server_id: &str, channel_id: &str, user_id: &str, conn_id: &str, state: Option<&VoiceMember>) {
    st.emit(
        "VOICE_STATE_UPDATE",
        Audience::Server(server_id.to_string()),
        json!({ "server_id": server_id, "channel_id": channel_id, "user_id": user_id, "conn_id": conn_id, "state": state }),
    );
}

/// Removes every voice session matching `pred`, announcing each removal.
fn remove_where(st: &AppState, pred: impl Fn(&VoiceMember) -> bool) {
    let removed: Vec<(String, String, VoiceMember)> = {
        let mut rooms = st.voice.lock().unwrap();
        let mut removed = vec![];
        for (cid, room) in rooms.iter_mut() {
            room.members.retain(|m| {
                if pred(m) {
                    removed.push((room.server_id.clone(), cid.clone(), m.clone()));
                    false
                } else {
                    true
                }
            });
        }
        rooms.retain(|_, r| !r.members.is_empty());
        removed
    };
    for (sid, cid, m) in removed {
        emit_state(st, &sid, &cid, &m.user_id, &m.conn_id, None);
    }
}

/// Called when a gateway connection closes.
pub fn disconnect(st: &AppState, conn_id: &str) {
    remove_where(st, |m| m.conn_id == conn_id);
}

/// Handles a voice_* gateway op. Returns a frame to send back to this connection, if any.
pub async fn handle(st: &AppState, user: &AuthUser, conn_id: &str, frame: &Value) -> Option<Value> {
    let op = frame["op"].as_str().unwrap_or("");
    match op {
        "voice_join" => {
            let channel_id = frame["channel_id"].as_str()?.to_string();
            match join(st, user, conn_id, &channel_id).await {
                Ok(v) => Some(v),
                Err(msg) => Some(json!({ "t": "VOICE_ERROR", "d": { "channel_id": channel_id, "error": msg } })),
            }
        }
        "voice_leave" => {
            disconnect(st, conn_id);
            None
        }
        "voice_state" => {
            let updated = {
                let mut rooms = st.voice.lock().unwrap();
                rooms.iter_mut().find_map(|(cid, room)| {
                    let sid = room.server_id.clone();
                    room.members.iter_mut().find(|m| m.conn_id == conn_id).map(|m| {
                        m.muted = frame["muted"].as_bool().unwrap_or(m.muted);
                        m.deafened = frame["deafened"].as_bool().unwrap_or(m.deafened);
                        if let Some(v) = frame.get("video") {
                            m.video = v.as_str().filter(|s| matches!(*s, "camera" | "screen")).map(str::to_string);
                        }
                        (sid, cid.clone(), m.clone())
                    })
                })
            };
            if let Some((sid, cid, m)) = updated {
                emit_state(st, &sid, &cid, &m.user_id, &m.conn_id, Some(&m));
            }
            None
        }
        "voice_signal" => {
            let to_conn = frame["to_conn"].as_str()?;
            let data = frame.get("data")?.clone();
            // Only relay between two connections in the same room.
            let target = {
                let rooms = st.voice.lock().unwrap();
                rooms.iter().find_map(|(cid, room)| {
                    let me = room.members.iter().any(|m| m.conn_id == conn_id);
                    let them = room.members.iter().find(|m| m.conn_id == to_conn);
                    match (me, them) {
                        (true, Some(t)) => Some((cid.clone(), t.user_id.clone())),
                        _ => None,
                    }
                })
            };
            if let Some((cid, target_user)) = target {
                st.emit(
                    "VOICE_SIGNAL",
                    Audience::Users(vec![target_user]),
                    json!({ "channel_id": cid, "from_conn": conn_id, "from_user": user.id, "to_conn": to_conn, "data": data }),
                );
            }
            None
        }
        _ => None,
    }
}

async fn join(st: &AppState, user: &AuthUser, conn_id: &str, channel_id: &str) -> Result<Value, String> {
    let row: Option<(Option<String>, String)> = sqlx::query_as("SELECT server_id, kind FROM channels WHERE id = $1")
        .bind(channel_id)
        .fetch_optional(&st.db)
        .await
        .map_err(|_| "เกิดข้อผิดพลาด".to_string())?;
    let Some((Some(server_id), kind)) = row else { return Err("ไม่พบห้องเสียงนี้".into()) };
    if kind != "voice" {
        return Err("ห้องนี้ไม่ใช่ห้องเสียง".into());
    }
    let p = member_perms(&st.db, &server_id, &user.id).await.map_err(|e| e.message)?;
    if !p.has(perms::CONNECT_VOICE) {
        return Err("คุณไม่มีสิทธิ์เข้าห้องเสียงนี้".into());
    }

    // One voice session per user: leaving any other room (or another tab) first.
    remove_where(st, |m| m.user_id == user.id || m.conn_id == conn_id);

    let me = VoiceMember {
        user_id: user.id.clone(),
        conn_id: conn_id.to_string(),
        muted: false,
        deafened: false,
        video: None,
        joined_at: now_ms(),
    };
    let others = {
        let mut rooms = st.voice.lock().unwrap();
        let room = rooms
            .entry(channel_id.to_string())
            .or_insert_with(|| VoiceRoom { server_id: server_id.clone(), members: vec![] });
        if room.members.len() >= MAX_ROOM {
            return Err(format!("ห้องเสียงเต็มแล้ว (สูงสุด {MAX_ROOM} คน)"));
        }
        let others = room.members.clone();
        room.members.push(me.clone());
        others
    };
    emit_state(st, &server_id, channel_id, &user.id, conn_id, Some(&me));
    Ok(json!({
        "t": "VOICE_READY",
        "d": {
            "server_id": server_id,
            "channel_id": channel_id,
            "conn_id": conn_id,
            "members": others,
            "ice_servers": &*st.ice_servers,
        }
    }))
}

/// ICE servers for WebRTC: free public STUN by default, plus an optional TURN relay
/// (TURN_URLS comma separated, TURN_USERNAME, TURN_CREDENTIAL) for strict networks.
/// ICE_SERVERS (a JSON array) overrides everything.
pub fn ice_servers_from_env() -> Value {
    if let Ok(raw) = std::env::var("ICE_SERVERS") {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if v.is_array() {
                return v;
            }
        }
    }
    let mut list = vec![json!({ "urls": ["stun:stun.cloudflare.com:3478", "stun:stun.l.google.com:19302"] })];
    if let Ok(urls) = std::env::var("TURN_URLS") {
        let urls: Vec<&str> = urls.split(',').map(str::trim).filter(|u| !u.is_empty()).collect();
        if !urls.is_empty() {
            list.push(json!({
                "urls": urls,
                "username": std::env::var("TURN_USERNAME").unwrap_or_default(),
                "credential": std::env::var("TURN_CREDENTIAL").unwrap_or_default(),
            }));
        }
    }
    json!(list)
}

#[allow(dead_code)]
pub type Rooms = HashMap<String, VoiceRoom>;
