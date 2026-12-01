//! Realtime gateway: one WebSocket per client at `/ws?token=...`.
//!
//! Server -> client frames: `{"t": "EVENT_NAME", "d": {...}}`
//! Client -> server frames: `{"op": "typing", "channel_id": "..."}`

use std::collections::{HashMap, HashSet};

use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    response::Response,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast::error::RecvError;

use crate::{
    api,
    auth::{self, AuthUser},
    error::AppError,
    state::{visible_status, AppState, Audience, Presence},
};

#[derive(Deserialize)]
pub struct WsQuery {
    token: String,
}

#[derive(Deserialize)]
struct ClientFrame {
    op: String,
    channel_id: Option<String>,
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<AppState>,
    Query(q): Query<WsQuery>,
) -> Result<Response, AppError> {
    let user = auth::verify_token(&state, &q.token)?;
    Ok(ws.on_upgrade(move |socket| handle_socket(socket, state, user)))
}

async fn handle_socket(socket: WebSocket, state: AppState, user: AuthUser) {
    let (mut sink, mut stream) = socket.split();
    // Subscribe before anything else so no event is missed.
    let mut events = state.events.subscribe();

    let mut servers: HashSet<String> =
        sqlx::query_as::<_, (String,)>("SELECT server_id FROM members WHERE user_id = $1")
            .bind(&user.id)
            .fetch_all(&state.db)
            .await
            .map(|rows| rows.into_iter().map(|r| r.0).collect())
            .unwrap_or_default();

    let chosen: String = sqlx::query_as::<_, (String,)>("SELECT status FROM users WHERE id = $1")
        .bind(&user.id)
        .fetch_one(&state.db)
        .await
        .map(|r| r.0)
        .unwrap_or_else(|_| "online".into());

    // Presence: count this connection; announce if we just came online (and aren't invisible).
    let (announce, presences) = {
        let mut map = state.presence.lock().unwrap();
        let entry = map.entry(user.id.clone()).or_insert(Presence { conns: 0, status: chosen.clone() });
        entry.conns += 1;
        let first = entry.conns == 1;
        let status = visible_status(&entry.status).to_string();
        let presences: HashMap<String, String> = map
            .iter()
            .filter(|(_, p)| visible_status(&p.status) != "offline")
            .map(|(id, p)| (id.clone(), visible_status(&p.status).to_string()))
            .collect();
        ((first && status != "offline").then_some(status), presences)
    };
    if let Some(status) = announce {
        state.emit("PRESENCE_UPDATE", Audience::All, json!({ "user_id": user.id, "status": status }));
    }

    let ready = json!({
        "t": "READY",
        "d": { "user_id": user.id, "status": chosen, "presences": presences }
    });
    if sink.send(Message::Text(ready.to_string().into())).await.is_err() {
        mark_offline(&state, &user);
        return;
    }
    tracing::info!("gateway: {} connected", user.username);

    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Ok(ev) => {
                    // Learn about servers this user just joined/created.
                    if ev.t == "MEMBER_JOIN" && ev.d["member"]["id"] == user.id.as_str() {
                        if let Audience::Server(sid) = &ev.audience {
                            servers.insert(sid.clone());
                        }
                    }
                    let visible = match &ev.audience {
                        Audience::All => true,
                        Audience::Server(s) => servers.contains(s),
                        Audience::Users(u) => u.contains(&user.id),
                    };
                    if visible {
                        let text = serde_json::to_string(&ev).unwrap_or_default();
                        if sink.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    // Stop receiving a server's events after leaving/being removed or it's deleted.
                    let gone = (ev.t == "MEMBER_REMOVE" && ev.d["user_id"] == user.id.as_str())
                        || ev.t == "SERVER_DELETE";
                    if gone {
                        if let Audience::Server(sid) = &ev.audience {
                            servers.remove(sid);
                        }
                    }
                }
                Err(RecvError::Lagged(n)) => tracing::warn!("gateway: {} lagged {n} events", user.username),
                Err(RecvError::Closed) => break,
            },
            msg = stream.next() => match msg {
                Some(Ok(Message::Text(text))) => {
                    if let Ok(frame) = serde_json::from_str::<ClientFrame>(&text) {
                        handle_client_frame(&state, &user, frame).await;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(_)) => {} // ping/pong/binary
            },
        }
    }

    mark_offline(&state, &user);
    tracing::info!("gateway: {} disconnected", user.username);
}

async fn handle_client_frame(state: &AppState, user: &AuthUser, frame: ClientFrame) {
    if frame.op == "typing" {
        let Some(channel_id) = frame.channel_id else { return };
        let Ok(scope) = api::channel_access(&state.db, &channel_id, &user.id).await else { return };
        state.emit(
            "TYPING_START",
            scope.audience(),
            json!({ "channel_id": channel_id, "user_id": user.id, "username": user.username }),
        );
    }
}

fn mark_offline(state: &AppState, user: &AuthUser) {
    let announce = {
        let mut map = state.presence.lock().unwrap();
        match map.get_mut(&user.id) {
            Some(p) if p.conns > 1 => {
                p.conns -= 1;
                false
            }
            Some(p) => {
                let was_visible = visible_status(&p.status) != "offline";
                map.remove(&user.id);
                was_visible
            }
            None => false,
        }
    };
    if announce {
        state.emit("PRESENCE_UPDATE", Audience::All, json!({ "user_id": user.id, "status": "offline" }));
    }
}
