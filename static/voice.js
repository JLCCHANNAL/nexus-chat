// JLC Nexus Cord — voice & video rooms (WebRTC mesh, signaling over the gateway).
// Loaded after app.js and uses its globals (S, P, $, el, api, avatar, dn, toast, can, handlers ...).
"use strict";

const V = {
  connId: null, // this tab's gateway connection id
  channelId: null, // voice room we're in
  serverId: null,
  joining: null,
  local: null, // MediaStream with the mic track
  videoTrack: null, // camera or screen track we're sending
  videoKind: null, // "camera" | "screen"
  localPreview: null, // MediaStream wrapping videoTrack, for our own tile
  muted: false,
  deafened: false,
  ice: [],
  peers: new Map(), // conn_id -> peer
  rooms: new Map(), // channel_id -> Map(conn_id -> member state)
  volumes: JSON.parse(localStorage.getItem("nexus_volumes") || "{}"), // user_id -> 0..1
  ctx: null, // AudioContext
  meters: new Map(), // conn_id (or "me") -> { analyser, data, level, until }
  focus: null, // conn id shown large in the grid
  videoEls: new Map(), // conn id -> <video>, reused across renders
};

// ---------- helpers ----------
const wsSend = (obj) => S.ws?.readyState === 1 && S.ws.send(JSON.stringify(obj));
const roomOf = (channelId) => V.rooms.get(channelId) || new Map();
const memberUser = (userId) =>
  S.members.find((m) => m.id === userId) ||
  (S.me?.id === userId ? S.me : null) ||
  { id: userId, username: "user", display_name: "สมาชิก" };
const voiceChannel = () => S.channels.find((c) => c.id === V.channelId) || { name: "ห้องเสียง" };

function audioCtx() {
  if (!V.ctx) V.ctx = new (window.AudioContext || window.webkitAudioContext)();
  if (V.ctx.state === "suspended") V.ctx.resume();
  return V.ctx;
}

/** Short join/leave/mute chimes, generated so no sound files are needed. */
function chime(kind) {
  try {
    const ctx = audioCtx();
    const notes = { join: [523, 784], leave: [659, 440], mute: [440], unmute: [660], other_join: [587, 880], other_leave: [587, 392] }[kind] || [600];
    notes.forEach((f, i) => {
      const o = ctx.createOscillator(), g = ctx.createGain();
      o.type = "sine";
      o.frequency.value = f;
      const t = ctx.currentTime + i * 0.09;
      g.gain.setValueAtTime(0.0001, t);
      g.gain.exponentialRampToValueAtTime(0.12, t + 0.02);
      g.gain.exponentialRampToValueAtTime(0.0001, t + 0.16);
      o.connect(g).connect(ctx.destination);
      o.start(t);
      o.stop(t + 0.18);
    });
  } catch { /* audio not available */ }
}

function meter(key, stream) {
  try {
    if (!stream.getAudioTracks().length) return;
    const ctx = audioCtx();
    const src = ctx.createMediaStreamSource(stream);
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 512;
    src.connect(analyser);
    V.meters.set(key, { analyser, data: new Uint8Array(analyser.fftSize), until: 0, src });
  } catch { /* ignore */ }
}

// Speaking detection: ~10 times a second, light up whoever is above the threshold.
setInterval(() => {
  if (!V.channelId) return;
  const now = performance.now();
  for (const [key, m] of V.meters) {
    m.analyser.getByteTimeDomainData(m.data);
    let sum = 0;
    for (const v of m.data) sum += (v - 128) * (v - 128);
    const rms = Math.sqrt(sum / m.data.length) / 128;
    const muted = key === "me" ? V.muted || V.deafened : roomOf(V.channelId).get(key)?.muted;
    if (rms > 0.035 && !muted) m.until = now + 350;
    const speaking = m.until > now;
    const conn = key === "me" ? V.connId : key;
    document.querySelectorAll(`[data-voice-conn="${conn}"]`).forEach((e) => e.classList.toggle("speaking", speaking));
  }
}, 100);

// Keep the connection (and free hosting) awake.
setInterval(() => wsSend({ op: "ping" }), 4 * 60 * 1000);

// ---------- joining & leaving ----------
async function joinVoice(channelId) {
  if (V.channelId === channelId) return showVoiceView();
  if (!can(P.CONNECT_VOICE)) return toast("คุณไม่มีสิทธิ์เข้าห้องเสียงในเซิร์ฟเวอร์นี้");
  if (V.channelId) leaveVoice(true);
  audioCtx();
  try {
    V.local = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 },
    });
    V.muted = false;
  } catch {
    toast("ใช้ไมโครโฟนไม่ได้ เข้าห้องแบบฟังอย่างเดียว (อนุญาตไมค์ในเบราว์เซอร์แล้วเข้าใหม่ได้)");
    V.local = new MediaStream();
    V.muted = true;
  }
  meter("me", V.local);
  V.joining = channelId;
  wsSend({ op: "voice_join", channel_id: channelId });
}

/** Leave the room. `quiet` skips the server message (used when switching rooms or already removed). */
function leaveVoice(switching = false, notifyServer = true) {
  if (notifyServer) wsSend({ op: "voice_leave" });
  for (const conn of [...V.peers.keys()]) closePeer(conn);
  V.local?.getTracks().forEach((t) => t.stop());
  V.videoTrack?.stop();
  for (const m of V.meters.values()) try { m.src.disconnect(); } catch { /* ignore */ }
  V.meters.clear();
  V.videoEls.clear();
  Object.assign(V, { channelId: null, serverId: null, joining: null, local: null, videoTrack: null, localPreview: null, videoKind: null, focus: null, deafened: false });
  if (!switching) {
    chime("leave");
    S.voiceView = false;
    renderVoicePanel();
    renderChannels();
    renderChatChrome();
  }
}

function sendState() {
  wsSend({ op: "voice_state", muted: V.muted || V.deafened, deafened: V.deafened, video: V.videoKind });
  renderVoicePanel();
  renderChannels();
  renderVoiceView();
}

function toggleMute() {
  if (!V.local?.getAudioTracks().length) return toast("ไม่มีไมโครโฟน");
  if (V.deafened) { V.deafened = false; applyDeafen(); }
  V.muted = !V.muted;
  V.local.getAudioTracks().forEach((t) => (t.enabled = !V.muted));
  chime(V.muted ? "mute" : "unmute");
  sendState();
}

function toggleDeafen() {
  V.deafened = !V.deafened;
  applyDeafen();
  chime(V.deafened ? "mute" : "unmute");
  sendState();
}
function applyDeafen() {
  V.local?.getAudioTracks().forEach((t) => (t.enabled = !V.muted && !V.deafened));
  for (const p of V.peers.values()) if (p.audioEl) p.audioEl.muted = V.deafened;
}

async function toggleVideo(kind) {
  if (V.videoKind === kind) return stopVideo();
  let track;
  try {
    if (kind === "camera") {
      const s = await navigator.mediaDevices.getUserMedia({ video: { width: { ideal: 1280 }, height: { ideal: 720 }, frameRate: { ideal: 30 } } });
      track = s.getVideoTracks()[0];
      track.contentHint = "motion";
    } else {
      const s = await navigator.mediaDevices.getDisplayMedia({ video: { frameRate: { ideal: 30 } }, audio: false });
      track = s.getVideoTracks()[0];
      track.contentHint = "detail";
    }
  } catch {
    return toast(kind === "camera" ? "เปิดกล้องไม่ได้ (ตรวจสิทธิ์กล้องในเบราว์เซอร์)" : "ยกเลิกการแชร์หน้าจอ");
  }
  V.videoTrack?.stop();
  V.videoTrack = track;
  V.localPreview = new MediaStream([track]);
  V.videoKind = kind;
  track.onended = () => { if (V.videoTrack === track) stopVideo(); };
  for (const p of V.peers.values()) setPeerVideo(p, track);
  V.videoEls.delete(V.connId);
  showVoiceView();
  sendState();
}

function stopVideo() {
  V.videoTrack?.stop();
  V.videoTrack = null;
  V.localPreview = null;
  V.videoKind = null;
  for (const p of V.peers.values()) setPeerVideo(p, null);
  V.videoEls.delete(V.connId);
  sendState();
}

function setPeerVideo(p, track) {
  if (p.videoSender) {
    if (track) p.videoSender.replaceTrack(track);
    else { try { p.pc.removeTrack(p.videoSender); } catch { /* ignore */ } p.videoSender = null; }
  } else if (track) {
    p.videoSender = p.pc.addTrack(track, V.local);
  }
}

// ---------- peers (perfect negotiation, see MDN "Perfect negotiation") ----------
function signal(toConn, data) {
  wsSend({ op: "voice_signal", to_conn: toConn, data });
}

function createPeer(conn, userId) {
  if (V.peers.has(conn)) return V.peers.get(conn);
  const pc = new RTCPeerConnection({ iceServers: V.ice });
  const peer = { conn, userId, pc, polite: V.connId > conn, makingOffer: false, ignoreOffer: false, audioEl: null, videoStream: null, videoSender: null };
  V.peers.set(conn, peer);

  for (const t of V.local.getAudioTracks()) pc.addTrack(t, V.local);
  if (V.videoTrack) peer.videoSender = pc.addTrack(V.videoTrack, V.local);

  pc.onnegotiationneeded = async () => {
    try {
      peer.makingOffer = true;
      await pc.setLocalDescription();
      signal(conn, { description: pc.localDescription });
    } catch (e) { console.warn("negotiation", e); }
    finally { peer.makingOffer = false; }
  };
  pc.onicecandidate = ({ candidate }) => candidate && signal(conn, { candidate });
  pc.ontrack = ({ track }) => {
    if (track.kind === "audio") {
      const audio = document.createElement("audio");
      audio.autoplay = true;
      audio.srcObject = new MediaStream([track]);
      audio.volume = V.volumes[userId] ?? 1;
      audio.muted = V.deafened;
      $("#voice-audio").append(audio);
      peer.audioEl?.remove();
      peer.audioEl = audio;
      meter(conn, audio.srcObject);
    } else {
      peer.videoStream = new MediaStream([track]);
      V.videoEls.delete(conn);
      track.onunmute = () => renderVoiceView();
      renderVoiceView();
    }
  };
  pc.onconnectionstatechange = () => {
    if (pc.connectionState === "failed") pc.restartIce();
    if (pc.connectionState === "connected") {
      // Better voice quality than the default (~32 kbps) and smoother screen sharing.
      for (const s of pc.getSenders()) {
        if (!s.track) continue;
        const params = s.getParameters();
        params.encodings = params.encodings?.length ? params.encodings : [{}];
        params.encodings[0].maxBitrate = s.track.kind === "audio" ? 96000 : 2500000;
        s.setParameters(params).catch(() => {});
      }
    }
    renderVoicePanel();
    renderVoiceView();
  };
  return peer;
}

async function onSignal(peer, { description, candidate }) {
  const pc = peer.pc;
  try {
    if (description) {
      const collision = description.type === "offer" && (peer.makingOffer || pc.signalingState !== "stable");
      peer.ignoreOffer = !peer.polite && collision;
      if (peer.ignoreOffer) return;
      await pc.setRemoteDescription(description);
      if (description.type === "offer") {
        await pc.setLocalDescription();
        signal(peer.conn, { description: pc.localDescription });
      }
    } else if (candidate) {
      try { await pc.addIceCandidate(candidate); }
      catch (e) { if (!peer.ignoreOffer) console.warn("ice", e); }
    }
  } catch (e) { console.warn("signal", e); }
}

function closePeer(conn) {
  const p = V.peers.get(conn);
  if (!p) return;
  try { p.pc.close(); } catch { /* ignore */ }
  p.audioEl?.remove();
  V.peers.delete(conn);
  const m = V.meters.get(conn);
  if (m) { try { m.src.disconnect(); } catch { /* ignore */ } V.meters.delete(conn); }
  V.videoEls.delete(conn);
  if (V.focus === conn) V.focus = null;
}

// ---------- gateway events ----------
const baseReady = handlers.READY;
Object.assign(handlers, {
  READY(d) {
    baseReady(d);
    V.connId = d.conn_id;
    V.rooms.clear();
    for (const r of d.voice || []) V.rooms.set(r.channel_id, new Map(r.members.map((m) => [m.conn_id, m])));
    // Reconnected while in a call: the old connection is gone, so rejoin cleanly.
    if (V.channelId) {
      const ch = V.channelId;
      for (const conn of [...V.peers.keys()]) closePeer(conn);
      V.joining = ch;
      V.channelId = null;
      wsSend({ op: "voice_join", channel_id: ch });
    }
    renderChannels();
  },
  VOICE_READY(d) {
    if (d.channel_id !== V.joining) return;
    V.joining = null;
    V.channelId = d.channel_id;
    V.serverId = d.server_id;
    V.connId = d.conn_id;
    V.ice = d.ice_servers || [];
    const room = new Map(d.members.map((m) => [m.conn_id, m]));
    room.set(V.connId, { user_id: S.me.id, conn_id: V.connId, muted: V.muted, deafened: false, video: null });
    V.rooms.set(d.channel_id, room);
    for (const m of d.members) createPeer(m.conn_id, m.user_id);
    if (V.muted) sendState();
    chime("join");
    showVoiceView();
    renderVoicePanel();
    renderChannels();
  },
  VOICE_ERROR(d) {
    toast(d.error);
    if (V.joining === d.channel_id) leaveVoice(true, false);
  },
  VOICE_STATE_UPDATE(d) {
    const room = V.rooms.get(d.channel_id) || new Map();
    const had = room.has(d.conn_id);
    if (d.state) room.set(d.conn_id, d.state); else room.delete(d.conn_id);
    if (room.size) V.rooms.set(d.channel_id, room); else V.rooms.delete(d.channel_id);

    if (d.channel_id === V.channelId) {
      if (d.conn_id === V.connId) {
        // We were removed (e.g. joined from another tab).
        if (!d.state) { toast("ย้ายเสียงไปที่อุปกรณ์/แท็บอื่นแล้ว"); leaveVoice(false, false); return; }
      } else if (d.state && !had) {
        createPeer(d.conn_id, d.user_id);
        chime("other_join");
      } else if (!d.state) {
        closePeer(d.conn_id);
        chime("other_leave");
      }
      renderVoiceView();
    }
    renderChannels();
  },
  VOICE_SIGNAL(d) {
    if (d.to_conn !== V.connId || d.channel_id !== V.channelId) return;
    const peer = V.peers.get(d.from_conn) || createPeer(d.from_conn, d.from_user);
    onSignal(peer, d.data);
  },
  PONG() {},
});

// Leave the call when its server/room disappears or we're removed.
for (const [name, test] of [
  ["SERVER_DELETE", (d) => d.id === V.serverId],
  ["CHANNEL_DELETE", (d) => d.id === V.channelId],
  ["MEMBER_REMOVE", (d) => d.user_id === S.me?.id && d.server_id === V.serverId],
]) {
  const base = handlers[name];
  handlers[name] = (d) => {
    if (V.channelId && test(d)) leaveVoice(false, false);
    if (name === "CHANNEL_DELETE") V.rooms.delete(d.id);
    return base(d);
  };
}
window.addEventListener("beforeunload", () => V.channelId && wsSend({ op: "voice_leave" }));

// ---------- rendering: channel list ----------
function voiceChannelItem(c, manage) {
  const frag = document.createDocumentFragment();
  const li = el("li", "chan voice" + (V.channelId === c.id ? " connected" : "") + (S.voiceView && V.channelId === c.id ? " active" : ""));
  li.append(el("span", "chan-hash", "🔊"), el("span", "chan-name", c.name));
  if (manage) {
    const gear = el("button", "icon-btn chan-gear", "⚙");
    gear.title = "แก้ไขห้อง";
    gear.onclick = (e) => { e.stopPropagation(); openChannelSettings(c); };
    li.append(gear);
  }
  li.title = V.channelId === c.id ? "เปิดหน้าห้องเสียง" : "เข้าห้องเสียง";
  li.onclick = () => joinVoice(c.id);
  frag.append(li);

  const members = [...roomOf(c.id).values()].sort((a, b) => a.joined_at - b.joined_at);
  for (const m of members) {
    const u = memberUser(m.user_id);
    const row = el("li", "voice-member");
    row.dataset.voiceConn = m.conn_id;
    row.append(avatar(u, { size: 22 }), el("span", "vm-name", dn(u)));
    const icons = el("span", "vm-icons");
    if (m.video === "screen") icons.append(el("span", "live", "LIVE"));
    if (m.video === "camera") icons.append(el("span", null, "📷"));
    if (m.deafened) icons.append(el("span", "off", "🎧"));
    else if (m.muted) icons.append(el("span", "off", "🔇"));
    row.append(icons);
    row.onclick = (e) => { e.stopPropagation(); openProfile(m.user_id, row); };
    frag.append(row);
  }
  return frag;
}

// ---------- rendering: sidebar call panel ----------
function renderVoicePanel() {
  const panel = $("#voice-panel");
  panel.classList.toggle("hidden", !V.channelId);
  if (!V.channelId) return panel.replaceChildren();
  const states = [...V.peers.values()].map((p) => p.pc.connectionState);
  const bad = states.filter((s) => s === "failed" || s === "disconnected").length;
  const connecting = states.filter((s) => s === "new" || s === "connecting").length;
  const status = bad ? ["เชื่อมต่อบางคนไม่ได้", "warn"] : connecting ? ["กำลังเชื่อมต่อ…", "wait"] : ["เชื่อมต่อเสียงแล้ว", "ok"];
  const server = S.servers.find((s) => s.id === V.serverId);

  const info = el("div", "vp-info");
  const title = el("div", "vp-status " + status[1], "● " + status[0]);
  const where = el("div", "vp-where", `${voiceChannel().name} / ${server?.name || ""}`);
  info.append(title, where);
  info.onclick = () => showVoiceView();
  info.title = "เปิดหน้าห้องเสียง";

  const btn = (label, title, on, fn, cls = "") => {
    const b = el("button", "vp-btn " + cls + (on ? " on" : ""), label);
    b.title = title;
    b.onclick = fn;
    return b;
  };
  const row = el("div", "vp-buttons");
  row.append(
    btn(V.muted ? "🔇" : "🎤", V.muted ? "เปิดไมค์" : "ปิดไมค์", V.muted, toggleMute),
    btn("🎧", V.deafened ? "เปิดเสียง" : "ปิดเสียงทั้งหมด", V.deafened, toggleDeafen),
    btn("📷", V.videoKind === "camera" ? "ปิดกล้อง" : "เปิดกล้อง", V.videoKind === "camera", () => toggleVideo("camera"), "video"),
    btn("🖥", V.videoKind === "screen" ? "หยุดแชร์หน้าจอ" : "แชร์หน้าจอ", V.videoKind === "screen", () => toggleVideo("screen"), "video"),
    btn("📞", "ออกจากห้องเสียง", false, () => leaveVoice(), "leave"),
  );
  panel.replaceChildren(info, row);
}

// ---------- rendering: main call view ----------
function showVoiceView() {
  if (!V.channelId && !V.joining) return;
  S.voiceView = true;
  renderChannels();
  renderChatChrome();
}

/** Called from app.js renderChatChrome(): takes over the main area while the call view is open. */
function voiceChrome() {
  const on = !!(S.voiceView && V.channelId);
  $("#voice-view").classList.toggle("hidden", !on);
  if (!on) return;
  for (const id of ["#messages", "#friends-page", "#composer-wrap", "#btn-pins", "#search-input"]) $(id).classList.add("hidden");
  $("#chat-hash").textContent = "🔊";
  $("#channel-name").textContent = voiceChannel().name;
  $("#channel-topic").textContent = `${roomOf(V.channelId).size} คนในห้อง`;
  $("#typing").textContent = "";
  renderVoiceView();
}

function tileVideo(conn, stream, mirror) {
  let v = V.videoEls.get(conn);
  if (!v || v.srcObject !== stream) {
    v = document.createElement("video");
    v.autoplay = true;
    v.playsInline = true;
    v.muted = true; // audio comes from the separate <audio> element
    v.srcObject = stream;
    V.videoEls.set(conn, v);
  }
  v.classList.toggle("mirror", !!mirror);
  return v;
}

function renderVoiceView() {
  const view = $("#voice-view");
  if (view.classList.contains("hidden") || !V.channelId) return;
  $("#channel-topic").textContent = `${roomOf(V.channelId).size} คนในห้อง`;
  const members = [...roomOf(V.channelId).values()].sort((a, b) => a.joined_at - b.joined_at);
  const grid = el("div", "vv-grid" + (V.focus ? " has-focus" : ""));
  grid.dataset.count = String(Math.min(members.length, 9));
  for (const m of members) {
    const me = m.conn_id === V.connId;
    const u = memberUser(m.user_id);
    const tile = el("div", "vv-tile" + (V.focus === m.conn_id ? " focus" : ""));
    tile.dataset.voiceConn = m.conn_id;
    const peer = V.peers.get(m.conn_id);
    const stream = me ? V.localPreview : m.video ? peer?.videoStream : null;
    if (stream) {
      tile.append(tileVideo(m.conn_id, stream, me && V.videoKind === "camera"));
      tile.classList.add("has-video");
    } else {
      const av = avatar(u, { size: 96 });
      av.classList.add("vv-avatar");
      tile.append(av);
    }
    const label = el("div", "vv-label");
    label.append(el("span", null, dn(u) + (me ? " (คุณ)" : "")));
    if (m.video === "screen") label.append(el("span", "live", "LIVE"));
    if (m.deafened) label.append(el("span", null, "🎧"));
    else if (m.muted) label.append(el("span", null, "🔇"));
    if (!me && peer && peer.pc.connectionState !== "connected") label.append(el("span", "vv-conn", peer.pc.connectionState === "failed" ? "เชื่อมต่อไม่ได้" : "กำลังเชื่อมต่อ…"));
    tile.append(label);
    tile.onclick = () => { V.focus = V.focus === m.conn_id ? null : m.conn_id; renderVoiceView(); };
    if (!me) tile.oncontextmenu = (e) => { e.preventDefault(); openVolume(tile, m.user_id, peer); };
    grid.append(tile);
  }
  const bar = el("div", "vv-bar");
  const btn = (label, title, on, fn, cls = "") => {
    const b = el("button", "vv-btn " + cls + (on ? " on" : ""), label);
    b.title = title;
    b.onclick = fn;
    return b;
  };
  bar.append(
    btn(V.muted ? "🔇" : "🎤", V.muted ? "เปิดไมค์" : "ปิดไมค์", V.muted, toggleMute),
    btn("🎧", V.deafened ? "เปิดเสียง" : "ปิดเสียงทั้งหมด", V.deafened, toggleDeafen),
    btn("📷", V.videoKind === "camera" ? "ปิดกล้อง" : "เปิดกล้อง", V.videoKind === "camera", () => toggleVideo("camera")),
    btn("🖥", V.videoKind === "screen" ? "หยุดแชร์หน้าจอ" : "แชร์หน้าจอ", V.videoKind === "screen", () => toggleVideo("screen")),
    btn("📞", "ออกจากห้องเสียง", false, () => leaveVoice(), "leave"),
  );
  const hint = el("div", "vv-hint", "คลิกที่ช่องเพื่อขยาย • คลิกขวาที่เพื่อนเพื่อปรับระดับเสียง");
  view.replaceChildren(grid, bar, hint);
}

function openVolume(anchor, userId, peer) {
  const menu = $("#popup-menu");
  menu.replaceChildren();
  menu.className = "popup-menu volume-menu";
  const u = memberUser(userId);
  menu.append(el("div", "vol-title", `ระดับเสียงของ ${dn(u)}`));
  const range = Object.assign(el("input"), { type: "range", min: 0, max: 100, value: Math.round((V.volumes[userId] ?? 1) * 100) });
  const val = el("span", "vol-val", range.value + "%");
  range.oninput = () => {
    const v = range.value / 100;
    V.volumes[userId] = v;
    localStorage.setItem("nexus_volumes", JSON.stringify(V.volumes));
    if (peer?.audioEl) peer.audioEl.volume = v;
    val.textContent = range.value + "%";
  };
  const row = el("div", "vol-row");
  row.append(range, val);
  menu.append(row);
  menu.onclick = (e) => e.stopPropagation();
  menu.classList.remove("hidden");
  place(menu, anchor, { below: true });
}
