// JLC Nexus Cord web client — plain JS, talks to the Rust server via REST + WebSocket.
"use strict";

const $ = (s) => document.querySelector(s);
const el = (tag, cls, text) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
};

const QUICK_EMOJI = ["👍", "❤️", "😂", "😮", "😢", "🔥", "🎉", "👀"];
const MAX_FILE = 10 * 1024 * 1024;

// Permission bits — must match src/perms.rs
const P = {
  ADMINISTRATOR: 1 << 0,
  MANAGE_SERVER: 1 << 1,
  MANAGE_CHANNELS: 1 << 2,
  MANAGE_ROLES: 1 << 3,
  MANAGE_MESSAGES: 1 << 4,
  KICK_MEMBERS: 1 << 5,
  BAN_MEMBERS: 1 << 6,
  SEND_MESSAGES: 1 << 7,
  ATTACH_FILES: 1 << 8,
  ADD_REACTIONS: 1 << 9,
  CONNECT_VOICE: 1 << 10,
};
const P_ALL = (1 << 11) - 1;
const PERM_LABELS = [
  ["ADMINISTRATOR", "ผู้ดูแลระบบ", "ทำได้ทุกอย่าง (อันตราย ให้เฉพาะคนที่ไว้ใจ)"],
  ["MANAGE_SERVER", "จัดการเซิร์ฟเวอร์", "เปลี่ยนชื่อ ไอคอน และโค้ดเชิญ"],
  ["MANAGE_CHANNELS", "จัดการห้อง", "สร้าง แก้ไข ลบห้องและหมวดหมู่"],
  ["MANAGE_ROLES", "จัดการยศ", "สร้าง/แก้ยศที่ต่ำกว่าตัวเอง และให้ยศสมาชิก"],
  ["MANAGE_MESSAGES", "จัดการข้อความ", "ลบข้อความของคนอื่น และปักหมุด"],
  ["KICK_MEMBERS", "เตะสมาชิก", "นำสมาชิกออกจากเซิร์ฟเวอร์"],
  ["BAN_MEMBERS", "แบนสมาชิก", "แบนไม่ให้กลับเข้ามาอีก"],
  ["SEND_MESSAGES", "ส่งข้อความ", ""],
  ["ATTACH_FILES", "แนบไฟล์", ""],
  ["ADD_REACTIONS", "เพิ่มรีแอคชัน", ""],
  ["CONNECT_VOICE", "เข้าห้องเสียง", "เข้าร่วม พูด เปิดกล้อง และแชร์หน้าจอในห้องเสียง"],
];
const STATUS = {
  online: ["ออนไลน์", "var(--ok)"],
  idle: ["ไม่อยู่", "#f0b232"],
  dnd: ["ห้ามรบกวน", "#f23f43"],
  invisible: ["ซ่อนตัว", "#80848e"],
  offline: ["ออฟไลน์", "#80848e"],
};

const S = {
  token: localStorage.getItem("haven_token"),
  me: null,
  myStatus: "online",
  view: "server", // "server" | "home"
  homePage: "friends", // in home view when no DM is open
  friendsTab: "online",
  servers: [],
  server: null,
  channels: [],
  categories: [],
  roles: [],
  members: [],
  channel: null,
  messages: [],
  dms: [],
  relationships: [],
  presence: new Map(), // user_id -> online | idle | dnd
  unreadChannels: new Set(),
  unreadServers: new Set(),
  mentionChannels: new Map(),
  dmUnread: new Map(),
  typing: new Map(),
  ws: null,
  loadingOlder: false,
  noMoreOlder: false,
  replyTo: null,
  editing: null,
  pending: [],
  showMembers: localStorage.getItem("nexus_members") !== "0",
  collapsed: new Set(JSON.parse(localStorage.getItem("nexus_collapsed") || "[]")),
  providers: { google: false, github: false },
};

// ---------- utils ----------
async function api(path, { method = "GET", body } = {}) {
  const headers = { "Content-Type": "application/json" };
  if (S.token) headers.Authorization = "Bearer " + S.token;
  const res = await fetch("/api" + path, { method, headers, body: body ? JSON.stringify(body) : undefined });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    if (res.status === 401 && S.token && !path.startsWith("/auth/") && path !== "/me") logout();
    throw new Error(data.error || "เกิดข้อผิดพลาด (" + res.status + ")");
  }
  return data;
}

async function uploadBlob(file) {
  if (file.size > MAX_FILE) throw new Error(`${file.name} ใหญ่เกิน 10 MB`);
  const fd = new FormData();
  fd.append("file", file);
  const res = await fetch("/api/uploads", { method: "POST", headers: { Authorization: "Bearer " + S.token }, body: fd });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || (res.status === 413 ? "ไฟล์ใหญ่เกิน 10 MB" : "อัปโหลดไม่สำเร็จ"));
  return data;
}

const dn = (u) => (u ? u.display_name || u.username : "?");
function colorFor(name) {
  let h = 0;
  for (const c of name) h = (h * 31 + c.codePointAt(0)) % 360;
  return `hsl(${h} 45% 42%)`;
}
/** Avatar for a user ({username, display_name, avatar_url}), optional status dot. */
function avatar(u, { status, size } = {}) {
  const name = dn(u);
  const a = el("span", "avatar");
  if (size) Object.assign(a.style, { width: size + "px", height: size + "px", fontSize: size * 0.4 + "px" });
  if (u?.avatar_url) {
    const img = el("img");
    img.src = u.avatar_url;
    img.alt = "";
    a.append(img);
  } else {
    a.textContent = [...name][0]?.toUpperCase() || "?";
    a.style.background = colorFor(u?.username || name);
  }
  if (status) {
    const dot = el("span", "status-dot");
    dot.style.background = STATUS[status]?.[1] || STATUS.offline[1];
    dot.title = STATUS[status]?.[0] || "";
    a.append(dot);
  }
  return a;
}
const statusOf = (id) => (id === S.me?.id ? (S.myStatus === "invisible" ? "offline" : S.myStatus) : S.presence.get(id) || "offline");

const fmtTime = (ms) => new Date(ms).toLocaleTimeString("th-TH", { hour: "2-digit", minute: "2-digit" });
const fmtDate = (ms) => {
  const d = new Date(ms), today = new Date();
  return d.toDateString() === today.toDateString()
    ? "วันนี้ " + fmtTime(ms)
    : d.toLocaleDateString("th-TH", { day: "numeric", month: "short" }) + " " + fmtTime(ms);
};
const fmtSize = (n) =>
  n < 1024 ? n + " B" : n < 1048576 ? (n / 1024).toFixed(1) + " KB" : (n / 1048576).toFixed(1) + " MB";
const escapeHtml = (s) =>
  s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const escapeRe = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

let toastTimer;
function toast(msg) {
  const t = $("#toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove("show"), 2600);
}

function ask(title, placeholder = "", value = "") {
  const dlg = $("#dialog"), input = $("#dialog-input");
  $("#dialog-title").textContent = title;
  input.value = value;
  input.placeholder = placeholder;
  $("#dialog-error").textContent = "";
  dlg.showModal();
  return new Promise((resolve) => {
    dlg.addEventListener("close", () => resolve(dlg.returnValue === "ok" ? input.value.trim() : null), { once: true });
  });
}

// ---------- permissions (mirror of the server rules, for showing/hiding UI) ----------
function memberById(id) { return S.members.find((m) => m.id === id); }
function permsOf(userId) {
  if (!S.server) return 0;
  if (S.server.owner_id === userId) return P_ALL;
  const m = memberById(userId);
  let p = 0;
  for (const r of S.roles) if (r.is_default || m?.role_ids.includes(r.id)) p |= r.permissions;
  return p & P.ADMINISTRATOR ? P_ALL : p;
}
const can = (perm) => (permsOf(S.me?.id) & perm) === perm;
function topPosition(userId) {
  if (S.server?.owner_id === userId) return Infinity;
  const m = memberById(userId);
  return Math.max(0, ...S.roles.filter((r) => !r.is_default && m?.role_ids.includes(r.id)).map((r) => r.position));
}
function topRoleColor(userId) {
  const m = memberById(userId);
  if (!m) return null;
  const roles = S.roles.filter((r) => !r.is_default && r.color && m.role_ids.includes(r.id));
  roles.sort((a, b) => b.position - a.position);
  return roles[0]?.color || null;
}

// ---------- text formatting ----------
function format(text) {
  const slots = [];
  const keep = (html) => `\u0000${slots.push(html) - 1}\u0000`;
  let s = escapeHtml(text);
  s = s.replace(/```(?:[a-zA-Z0-9]*\n)?([\s\S]*?)```/g, (_, c) => keep(`<pre><code>${c.replace(/^\n+|\n+$/g, "")}</code></pre>`));
  s = s.replace(/`([^`\n]+)`/g, (_, c) => keep(`<code>${c}</code>`));
  s = s.replace(/https?:\/\/[^\s<]+[^\s<.,:;!?)\]]/g, (url) =>
    keep(`<a href="${url}" target="_blank" rel="noopener noreferrer">${url}</a>`)
  );
  s = s
    .replace(/\*\*(.+?)\*\*/g, "<strong>$1</strong>")
    .replace(/__(.+?)__/g, "<u>$1</u>")
    .replace(/(^|[^*])\*([^*\n]+)\*/g, "$1<em>$2</em>")
    .replace(/~~(.+?)~~/g, "<del>$1</del>");
  const names = new Set(S.members.map((m) => m.username.toLowerCase()));
  s = s.replace(/(^|[^\p{L}\p{N}_])@([\p{L}\p{N}_.]{2,32})/gu, (all, pre, name) => {
    if (!names.has(name.toLowerCase())) return all;
    const self = name.toLowerCase() === S.me.username.toLowerCase();
    return `${pre}<span class="mention${self ? " self" : ""}">@${name}</span>`;
  });
  return s.replace(/\u0000(\d+)\u0000/g, (_, i) => slots[i]);
}
function mentionsMe(m) {
  if (!S.me || m.author_id === S.me.id) return false;
  if (m.reply?.author_id === S.me.id) return true;
  return new RegExp(`(^|[^\\p{L}\\p{N}_])@${escapeRe(S.me.username)}(?![\\p{L}\\p{N}_.])`, "iu").test(m.content);
}

// =====================================================================
// Auth screen
// =====================================================================
document.querySelectorAll("#auth-tabs .tab").forEach((t) =>
  t.addEventListener("click", () => {
    document.querySelectorAll("#auth-tabs .tab").forEach((x) => x.classList.toggle("active", x === t));
    $("#login-form").classList.toggle("hidden", t.dataset.tab !== "login");
    $("#register-form").classList.toggle("hidden", t.dataset.tab !== "register");
    $("#auth-error").textContent = "";
  })
);

async function finishAuth(data) {
  S.token = data.token;
  localStorage.setItem("haven_token", S.token);
  await start();
}
$("#login-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("#auth-error").textContent = "";
  try {
    await finishAuth(await api("/auth/login", { method: "POST", body: { login: $("#login-name").value, password: $("#login-password").value } }));
  } catch (err) { $("#auth-error").textContent = err.message; }
});
$("#register-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("#auth-error").textContent = "";
  try {
    await finishAuth(await api("/auth/register", {
      method: "POST",
      body: { username: $("#reg-username").value, email: $("#reg-email").value, password: $("#reg-password").value },
    }));
  } catch (err) { $("#auth-error").textContent = err.message; }
});
$("#btn-guest").onclick = async () => {
  try { await finishAuth(await api("/auth/guest", { method: "POST" })); }
  catch (err) { $("#auth-error").textContent = err.message; }
};
document.querySelectorAll(".oauth-btn").forEach((b) =>
  b.addEventListener("click", () => {
    if (!S.providers[b.dataset.provider]) {
      $("#auth-error").textContent = "ผู้ดูแลยังไม่ได้ตั้งค่าการเข้าสู่ระบบด้วย " +
        (b.dataset.provider === "google" ? "Google" : "GitHub") + " (ดูวิธีตั้งค่าใน README)";
      return;
    }
    location.href = `/auth/${b.dataset.provider}/start`;
  })
);

/** Starts a "link this provider to my account" flow (used by guests and in settings). */
async function linkProvider(provider) {
  if (!S.providers[provider]) return toast("ยังไม่ได้ตั้งค่าการเข้าสู่ระบบด้วยบริการนี้ (ดู README)");
  try {
    const { ticket } = await api("/auth/link-ticket", { method: "POST" });
    location.href = `/auth/${provider}/start?link=${encodeURIComponent(ticket)}`;
  } catch (e) { toast(e.message); }
}

function logout() {
  S.token = null;
  localStorage.removeItem("haven_token");
  if (S.ws) { S.ws.onclose = null; S.ws.close(); S.ws = null; }
  location.reload();
}
$("#btn-logout").onclick = () => {
  if (S.me?.is_guest && !confirm("นี่เป็นบัญชีผู้เยี่ยมชม ถ้าออกจากระบบจะกลับเข้าบัญชีนี้ไม่ได้อีก ออกเลยไหม?")) return;
  logout();
};

// =====================================================================
// Boot
// =====================================================================
async function start() {
  // OAuth sends us back with #token=... or #oauth_error=...
  const hash = new URLSearchParams(location.hash.slice(1));
  if (hash.has("token") || hash.has("oauth_error")) {
    history.replaceState(null, "", location.pathname);
    if (hash.get("token")) {
      S.token = hash.get("token");
      localStorage.setItem("haven_token", S.token);
    }
    if (hash.get("oauth_error")) setTimeout(() => {
      $("#auth-error").textContent = hash.get("oauth_error");
      toast(hash.get("oauth_error"));
    }, 50);
  }
  S.providers = await api("/auth/providers").catch(() => S.providers);
  document.querySelectorAll(".oauth-btn").forEach((b) => b.classList.toggle("off", !S.providers[b.dataset.provider]));

  try {
    if (!S.token) throw new Error("no token");
    S.me = await api("/me");
  } catch {
    S.token = null;
    localStorage.removeItem("haven_token");
    $("#auth").classList.remove("hidden");
    return;
  }
  S.myStatus = S.me.status;
  refreshSession();
  $("#auth").classList.add("hidden");
  $("#app").classList.remove("hidden");
  renderMe();
  connect();
  await Promise.all([loadServers(), loadRelationships()]);
  const last = localStorage.getItem("haven_last_server");
  const pick = S.servers.find((s) => s.id === last);
  if (pick) await selectServer(pick.id);
  else await openHome();
}

// ---------- staying signed in ----------
// The token is valid for 7 days. Each visit (and every few hours while the page is open)
// swaps it for a fresh one, so you're only signed out after 7 days of not using the site.
let lastRefresh = 0;
async function refreshSession() {
  if (!S.token) return;
  lastRefresh = Date.now();
  try {
    const data = await api("/auth/refresh", { method: "POST" });
    S.token = data.token;
    localStorage.setItem("haven_token", S.token);
  } catch { /* offline: try again later */ }
}
setInterval(() => S.me && refreshSession(), 6 * 3600 * 1000);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden && S.me && Date.now() - lastRefresh > 3600 * 1000) refreshSession();
});

function renderMe() {
  $("#me-status-btn").replaceChildren(avatar(S.me, { status: S.myStatus === "invisible" ? "invisible" : S.myStatus, size: 34 }));
  $("#me-name").textContent = dn(S.me);
  $("#me-sub").textContent = S.me.custom_status || STATUS[S.myStatus]?.[0] || "";
  $("#guest-banner").classList.toggle("hidden", !S.me.is_guest);
}

// =====================================================================
// Rail & servers
// =====================================================================
async function loadServers() {
  S.servers = await api("/servers");
  renderServers();
}
function serverIcon(s) {
  const b = el("button", "server-icon");
  if (s.icon_url) {
    const img = el("img");
    img.src = s.icon_url;
    b.append(img);
  } else b.textContent = [...s.name][0].toUpperCase();
  return b;
}
function renderServers() {
  $("#btn-home").classList.toggle("active", S.view === "home");
  let badge = S.relationships.filter((r) => r.type === "incoming").length;
  for (const n of S.dmUnread.values()) badge += n;
  const hb = $("#home-badge");
  hb.textContent = badge > 99 ? "99+" : String(badge);
  hb.classList.toggle("hidden", !badge);

  const list = $("#server-list");
  list.replaceChildren();
  for (const s of S.servers) {
    const b = serverIcon(s);
    b.title = s.name;
    if (S.view === "server" && S.server?.id === s.id) b.classList.add("active");
    if (S.unreadServers.has(s.id)) b.classList.add("unread");
    b.onclick = () => selectServer(s.id);
    list.append(b);
  }
}

async function selectServer(id) {
  const server = S.servers.find((s) => s.id === id);
  if (!server) return;
  S.view = "server";
  S.server = server;
  localStorage.setItem("haven_last_server", id);
  S.unreadServers.delete(id);
  closeSidePanel();
  renderServers();
  renderServerHeader();
  const [channels, categories, roles, members] = await Promise.all([
    api(`/servers/${id}/channels`),
    api(`/servers/${id}/categories`),
    api(`/servers/${id}/roles`),
    api(`/servers/${id}/members`),
  ]);
  if (S.server?.id !== id) return;
  Object.assign(S, { channels, categories, roles, members });
  renderMembers();
  const last = localStorage.getItem("nexus_last_channel_" + id);
  const textChannels = S.channels.filter((c) => c.kind !== "voice").sort((a, b) => a.position - b.position);
  await selectChannel((textChannels.find((c) => c.id === last) || textChannels[0])?.id);
}

function renderServerHeader() {
  const home = S.view === "home";
  $("#server-name").textContent = home ? "หน้าหลัก" : S.server?.name || "";
  $("#server-menu-caret").classList.toggle("hidden", home);
  $("#sidebar-head").classList.toggle("clickable", !home);
  const inv = $("#btn-invite");
  inv.classList.toggle("hidden", home || !S.server);
  if (S.server) inv.textContent = "โค้ดเชิญ: " + S.server.invite_code;
}

$("#btn-add-server").onclick = async () => {
  const name = await ask("สร้างเซิร์ฟเวอร์ใหม่", "เช่น แก๊งเพื่อนมัธยม");
  if (!name) return;
  try {
    const s = await api("/servers", { method: "POST", body: { name } });
    if (!S.servers.some((x) => x.id === s.id)) S.servers.push(s);
    await selectServer(s.id);
    toast("สร้างเซิร์ฟเวอร์แล้ว ส่งโค้ดเชิญ " + s.invite_code + " ให้เพื่อนได้เลย");
  } catch (e) { toast(e.message); }
};
$("#btn-join-server").onclick = async () => {
  const code = await ask("เข้าร่วมเซิร์ฟเวอร์", "ใส่โค้ดเชิญ 8 ตัว");
  if (!code) return;
  try {
    const s = await api("/servers/join", { method: "POST", body: { invite_code: code } });
    if (!S.servers.some((x) => x.id === s.id)) S.servers.push(s);
    await selectServer(s.id);
    toast("เข้าร่วม " + s.name + " แล้ว");
  } catch (e) { toast(e.message); }
};
$("#btn-invite").onclick = async (e) => {
  e.stopPropagation();
  try {
    await navigator.clipboard.writeText(S.server.invite_code);
    toast("คัดลอกโค้ดเชิญแล้ว");
  } catch { toast("โค้ดเชิญ: " + S.server.invite_code); }
};
$("#btn-home").onclick = () => openHome();

// Server dropdown menu
$("#sidebar-head").addEventListener("click", (e) => {
  if (S.view !== "server" || !S.server) return;
  e.stopPropagation();
  const items = [];
  if (can(P.MANAGE_SERVER) || can(P.MANAGE_ROLES) || can(P.BAN_MEMBERS))
    items.push(["⚙ ตั้งค่าเซิร์ฟเวอร์", () => openServerSettings()]);
  if (can(P.MANAGE_CHANNELS)) {
    items.push(["＃ สร้างห้องแชท", () => createChannel(null)]);
    items.push(["🔊 สร้างห้องเสียง", () => createChannel(null, "voice")]);
    items.push(["📁 สร้างหมวดหมู่", () => createCategory()]);
  }
  items.push(["🔗 คัดลอกโค้ดเชิญ", () => $("#btn-invite").click()]);
  if (S.server.owner_id !== S.me.id) items.push(["🚪 ออกจากเซิร์ฟเวอร์", () => leaveServer(), "danger"]);
  openMenu($("#sidebar-head"), items, { below: true });
});

async function leaveServer() {
  if (!confirm(`ออกจาก ${S.server.name} ใช่ไหม?`)) return;
  try { await api(`/servers/${S.server.id}/members/@me`, { method: "DELETE" }); }
  catch (e) { toast(e.message); }
}

function forgetServer(id) {
  S.servers = S.servers.filter((s) => s.id !== id);
  if (S.server?.id === id) {
    if (S.servers[0]) selectServer(S.servers[0].id);
    else openHome();
  } else renderServers();
}

// =====================================================================
// Home: friends + DMs
// =====================================================================
const dmToChannel = (d) => ({ id: d.id, name: dn(d.user), dm: true, user: d.user, last_message_at: d.last_message_at });

async function openHome(open) {
  S.view = "home";
  S.server = null;
  S.roles = [];
  localStorage.setItem("haven_last_server", "home");
  closeSidePanel();
  renderServers();
  renderServerHeader();
  S.dms = await api("/dms");
  if (open && typeof open === "object" && !S.dms.some((d) => d.id === open.id)) S.dms.unshift(open);
  S.channels = S.dms.map(dmToChannel);
  S.categories = [];
  const target = open && typeof open === "object" ? open.id : open;
  if (target) await selectChannel(target);
  else showFriends();
}

async function startDm(body) {
  try {
    const dm = await api("/dms", { method: "POST", body });
    await openHome(dm);
  } catch (e) { toast(e.message); }
}

function showFriends(tab) {
  if (tab) S.friendsTab = tab;
  S.homePage = "friends";
  S.channel = null;
  cancelReply();
  renderChannels();
  renderChatChrome();
  renderFriends();
  S.members = [];
  renderMembers();
}

async function loadRelationships() {
  S.relationships = await api("/relationships").catch(() => []);
  for (const r of S.relationships) if (r.status && r.status !== "offline") S.presence.set(r.user.id, r.status);
  renderServers();
}

function renderFriends() {
  const page = $("#friends-page");
  page.replaceChildren();
  const tabs = el("div", "friends-tabs");
  const pending = S.relationships.filter((r) => r.type === "incoming").length;
  for (const [key, label] of [["online", "ออนไลน์"], ["all", "ทั้งหมด"], ["pending", "รอตอบรับ"], ["blocked", "บล็อก"], ["add", "เพิ่มเพื่อน"]]) {
    const b = el("button", "ftab" + (S.friendsTab === key ? " active" : "") + (key === "add" ? " add" : ""), label);
    if (key === "pending" && pending) b.append(el("span", "badge", String(pending)));
    b.onclick = () => { S.friendsTab = key; renderFriends(); };
    tabs.append(b);
  }
  page.append(tabs);

  if (S.friendsTab === "add") {
    const box = el("form", "add-friend");
    box.append(el("h3", null, "เพิ่มเพื่อน"), el("p", "muted", "พิมพ์ชื่อผู้ใช้ของเพื่อน (ไม่ใช่ชื่อที่แสดง)"));
    const row = el("div", "row");
    const input = el("input");
    input.placeholder = "ชื่อผู้ใช้ เช่น bob";
    const btn = el("button", "btn primary", "ส่งคำขอเป็นเพื่อน");
    row.append(input, btn);
    const msg = el("p", "muted");
    box.append(row, msg);
    box.onsubmit = async (e) => {
      e.preventDefault();
      if (!input.value.trim()) return;
      try {
        const r = await api("/relationships", { method: "POST", body: { username: input.value } });
        msg.textContent = r.type === "friend" ? "เป็นเพื่อนกันแล้ว! 🎉" : "ส่งคำขอแล้ว รอเพื่อนตอบรับนะ";
        msg.className = "ok-text";
        input.value = "";
      } catch (err) { msg.textContent = err.message; msg.className = "error"; }
    };
    page.append(box);
    setTimeout(() => input.focus());
    return;
  }

  const list = S.relationships.filter((r) => {
    if (S.friendsTab === "online") return r.type === "friend" && statusOf(r.user.id) !== "offline";
    if (S.friendsTab === "all") return r.type === "friend";
    if (S.friendsTab === "pending") return r.type === "incoming" || r.type === "outgoing";
    return r.type === "blocked";
  });
  const titles = { online: "ออนไลน์", all: "เพื่อนทั้งหมด", pending: "รอตอบรับ", blocked: "บล็อกไว้" };
  page.append(el("div", "section-title", `${titles[S.friendsTab]} — ${list.length}`));
  if (!list.length) {
    const empty = {
      online: "ยังไม่มีเพื่อนออนไลน์ตอนนี้",
      all: "ยังไม่มีเพื่อน กดแท็บ 'เพิ่มเพื่อน' เพื่อเริ่มเลย",
      pending: "ไม่มีคำขอที่รออยู่",
      blocked: "ยังไม่ได้บล็อกใคร",
    }[S.friendsTab];
    page.append(el("p", "list-empty", empty));
  }
  for (const r of list) {
    const row = el("div", "friend-row");
    const st = statusOf(r.user.id);
    row.append(avatar(r.user, { status: r.type === "friend" ? st : null, size: 36 }));
    const info = el("div", "friend-info");
    info.append(el("div", "fname", dn(r.user)));
    const sub = r.type === "incoming" ? "ส่งคำขอเป็นเพื่อนถึงคุณ" : r.type === "outgoing" ? "รอเขาตอบรับ"
      : r.type === "blocked" ? "บล็อกอยู่" : r.user.custom_status || STATUS[st][0];
    info.append(el("div", "fsub", `@${r.user.username} · ${sub}`));
    row.append(info);
    const acts = el("div", "friend-acts");
    const act = (label, title, fn, cls = "") => {
      const b = el("button", "round " + cls, label);
      b.title = title;
      b.onclick = (e) => { e.stopPropagation(); fn(); };
      acts.append(b);
    };
    const relCall = (method, path = "") => api(`/relationships/${r.user.id}${path}`, { method }).catch((e) => toast(e.message));
    if (r.type === "friend") {
      act("💬", "ส่งข้อความ", () => startDm({ user_id: r.user.id }));
      act("✕", "ลบเพื่อน", () => confirm(`ลบ ${dn(r.user)} ออกจากเพื่อน?`) && relCall("DELETE"), "danger");
    } else if (r.type === "incoming") {
      act("✓", "ยอมรับ", () => relCall("PUT"), "ok");
      act("✕", "ปฏิเสธ", () => relCall("DELETE"), "danger");
    } else if (r.type === "outgoing") {
      act("✕", "ยกเลิกคำขอ", () => relCall("DELETE"), "danger");
    } else {
      act("↺", "ปลดบล็อก", () => relCall("DELETE"));
    }
    row.append(acts);
    row.onclick = () => openProfile(r.user.id, row);
    page.append(row);
  }
}

// =====================================================================
// Channel list (categories, DMs)
// =====================================================================
function renderChannels() {
  const list = $("#channel-list");
  list.replaceChildren();

  if (S.view === "home") {
    const f = el("li", "nav-item" + (!S.channel ? " active" : ""));
    f.append(el("span", "nav-icon", "👥"), el("span", null, "เพื่อน"));
    const pending = S.relationships.filter((r) => r.type === "incoming").length;
    if (pending) f.append(el("span", "badge", String(pending)));
    f.onclick = () => showFriends();
    list.append(f);
    const head = el("li", "cat-head");
    head.append(el("span", null, "ข้อความส่วนตัว"));
    const plus = el("button", "icon-btn", "+");
    plus.title = "เริ่มแชทส่วนตัวใหม่";
    plus.onclick = async (e) => {
      e.stopPropagation();
      const name = await ask("เริ่มแชทส่วนตัว", "ชื่อผู้ใช้ของเพื่อน");
      if (name) await startDm({ username: name });
    };
    head.append(plus);
    list.append(head);
    if (!S.channels.length) list.append(el("li", "list-empty", "ยังไม่มีแชทส่วนตัว"));
    for (const c of S.channels) list.append(channelItem(c));
    return;
  }

  const manage = can(P.MANAGE_CHANNELS);
  const groups = [{ id: null, name: null }, ...[...S.categories].sort((a, b) => a.position - b.position)];
  for (const g of groups) {
    const chans = S.channels.filter((c) => (c.category_id || null) === g.id).sort((a, b) => a.position - b.position);
    if (g.id) {
      const head = el("li", "cat-head");
      const collapsed = S.collapsed.has(g.id);
      head.append(el("span", "cat-caret", collapsed ? "▸" : "▾"), el("span", "cat-name", g.name));
      if (manage) {
        const plus = el("button", "icon-btn", "+");
        plus.title = "สร้างห้องในหมวดนี้";
        plus.onclick = (e) => { e.stopPropagation(); createChannel(g.id); };
        const gear = el("button", "icon-btn", "⚙");
        gear.title = "แก้ไขหมวดหมู่";
        gear.onclick = (e) => { e.stopPropagation(); editCategory(g, gear); };
        head.append(plus, gear);
      }
      head.onclick = () => {
        collapsed ? S.collapsed.delete(g.id) : S.collapsed.add(g.id);
        localStorage.setItem("nexus_collapsed", JSON.stringify([...S.collapsed]));
        renderChannels();
      };
      list.append(head);
      if (collapsed) {
        // keep the open/unread channels visible even when collapsed
        for (const c of chans) if (c.id === S.channel?.id || S.unreadChannels.has(c.id)) list.append(channelItem(c, manage));
        continue;
      }
    }
    for (const c of chans) list.append(channelItem(c, manage));
  }
  if (!S.channels.length) list.append(el("li", "list-empty", manage ? "ยังไม่มีห้อง กดชื่อเซิร์ฟเวอร์ด้านบนเพื่อสร้าง" : "ยังไม่มีห้อง"));
}

function channelItem(c, manage) {
  if (c.kind === "voice") return voiceChannelItem(c, manage);
  let li;
  if (c.dm) {
    li = el("li", "dm");
    li.append(avatar(c.user, { status: statusOf(c.user.id), size: 30 }), el("span", "dm-name", c.name));
  } else {
    li = el("li", "chan");
    li.append(el("span", "chan-hash", "#"), el("span", "chan-name", c.name));
    if (manage) {
      const gear = el("button", "icon-btn chan-gear", "⚙");
      gear.title = "แก้ไขห้อง";
      gear.onclick = (e) => { e.stopPropagation(); openChannelSettings(c); };
      li.append(gear);
    }
  }
  if (S.channel?.id === c.id) li.classList.add("active");
  if (S.unreadChannels.has(c.id)) li.classList.add("unread");
  const n = (S.mentionChannels.get(c.id) || 0) + (S.dmUnread.get(c.id) || 0);
  if (n) li.append(el("span", "badge", String(n)));
  li.onclick = () => selectChannel(c.id);
  return li;
}

async function createChannel(categoryId, kind = "text") {
  const voice = kind === "voice";
  const name = await ask(voice ? "สร้างห้องเสียงใหม่" : "สร้างห้องแชทใหม่", voice ? "เช่น ห้องเล่นเกม, คุยเล่น" : "เช่น เกม, ดนตรี");
  if (!name) return;
  try {
    const c = await api(`/servers/${S.server.id}/channels`, { method: "POST", body: { name, kind, category_id: categoryId || "" } });
    if (!S.channels.some((x) => x.id === c.id)) S.channels.push(c);
    if (voice) renderChannels();
    else await selectChannel(c.id);
  } catch (e) { toast(e.message); }
}
async function createCategory() {
  const name = await ask("สร้างหมวดหมู่ใหม่", "เช่น เกม, เรียน, ห้องเสียง");
  if (!name) return;
  try { await api(`/servers/${S.server.id}/categories`, { method: "POST", body: { name } }); }
  catch (e) { toast(e.message); }
}
function editCategory(cat, anchor) {
  openMenu(anchor, [
    ["🔊 สร้างห้องเสียงในหมวดนี้", () => createChannel(cat.id, "voice")],
    ["✎ เปลี่ยนชื่อ", async () => {
      const name = await ask("เปลี่ยนชื่อหมวดหมู่", "", cat.name);
      if (name) api(`/categories/${cat.id}`, { method: "PATCH", body: { name } }).catch((e) => toast(e.message));
    }],
    ["🗑 ลบหมวดหมู่ (ห้องยังอยู่)", () => {
      if (confirm(`ลบหมวดหมู่ "${cat.name}"? ห้องข้างในจะย้ายออกมาไว้นอกหมวด`))
        api(`/categories/${cat.id}`, { method: "DELETE" }).catch((e) => toast(e.message));
    }, "danger"],
  ]);
}

// =====================================================================
// Opening a channel
// =====================================================================
async function selectChannel(id) {
  S.voiceView = false;
  if (!id) {
    S.channel = null;
    if (S.view === "home") return showFriends();
    renderChannels();
    renderChatChrome();
    S.messages = [];
    return renderMessages();
  }
  if (S.channel?.id !== id) { cancelReply(); S.editing = null; }
  S.channel = S.channels.find((c) => c.id === id) || null;
  S.homePage = "dm";
  S.unreadChannels.delete(id);
  S.mentionChannels.delete(id);
  S.dmUnread.delete(id);
  if (S.server) localStorage.setItem("nexus_last_channel_" + S.server.id, id);
  updateTitle();
  renderServers();
  renderChannels();
  renderTyping();
  if (S.view === "home" && S.channel) {
    S.members = [{ ...S.me, role_ids: [] }, { ...S.channel.user, role_ids: [] }];
    renderMembers();
  }
  renderChatChrome();
  S.messages = [];
  S.noMoreOlder = false;
  renderMessages();
  if (!S.channel) return;
  const msgs = await api(`/channels/${id}/messages?limit=50`);
  if (S.channel?.id !== id) return;
  S.messages = msgs;
  S.noMoreOlder = msgs.length < 50;
  renderMessages({ keepBottom: true });
  if (!$("#composer-input").disabled) $("#composer-input").focus();
}

/** Header, composer and panels for the current view. */
function renderChatChrome() {
  const friends = S.view === "home" && !S.channel;
  $("#friends-page").classList.toggle("hidden", !friends);
  $("#messages").classList.toggle("hidden", friends);
  $("#composer-wrap").classList.toggle("hidden", !S.channel);
  $("#btn-pins").classList.toggle("hidden", !S.channel);
  $("#search-input").classList.toggle("hidden", !S.channel && S.view !== "server");
  $("#btn-members").classList.toggle("hidden", friends);
  $("#members").classList.toggle("hidden", friends || !S.showMembers || !$("#side-panel").classList.contains("hidden"));
  $("#chat-hash").textContent = friends ? "👥" : S.channel?.dm ? "@" : "#";
  $("#channel-name").textContent = friends ? "เพื่อน" : S.channel?.name || "";
  $("#channel-topic").textContent = S.channel?.topic || (S.channel?.dm ? S.channel.user.custom_status || "" : "");
  $("#search-input").placeholder = S.view === "server" ? `ค้นหาใน ${S.server?.name || ""}` : "ค้นหาในแชทนี้";

  const input = $("#composer-input");
  if (S.channel) {
    const blocked = S.view === "server" && !can(P.SEND_MESSAGES);
    input.disabled = blocked;
    input.placeholder = blocked ? "คุณไม่มีสิทธิ์ส่งข้อความในเซิร์ฟเวอร์นี้"
      : S.channel.dm ? "ส่งข้อความถึง @" + S.channel.name : "ส่งข้อความไปที่ #" + S.channel.name;
    $("#btn-attach").classList.toggle("hidden", blocked || (S.view === "server" && !can(P.ATTACH_FILES)));
  }
  if (typeof voiceChrome === "function") voiceChrome();
}

function updateTitle() {
  let n = 0;
  for (const v of S.mentionChannels.values()) n += v;
  for (const v of S.dmUnread.values()) n += v;
  document.title = n ? `(${n}) JLC Nexus Cord` : "JLC Nexus Cord";
}

// =====================================================================
// Messages
// =====================================================================
function renderMessages({ keepBottom } = {}) {
  const box = $("#messages");
  const stick = keepBottom ?? nearBottom();
  const prevTop = box.scrollTop;
  box.replaceChildren();
  if (!S.channel) {
    const e = el("div", "empty");
    if (S.view === "server" && S.server) {
      e.append(el("h2", null, "ยังไม่มีห้องแชท"), el("p", "muted", can(P.MANAGE_CHANNELS) ? "กดชื่อเซิร์ฟเวอร์ด้านซ้ายบนเพื่อสร้างห้องแรก" : "รอผู้ดูแลสร้างห้องนะ"));
    } else {
      e.append(el("h2", null, "ยินดีต้อนรับสู่ JLC Nexus Cord"), el("p", "muted", "สร้างเซิร์ฟเวอร์ด้วยปุ่ม + หรือเข้าร่วมด้วยปุ่ม ↪ ทางซ้าย"));
    }
    box.append(e);
    return;
  }
  if (S.messages.length === 0) {
    const e = el("div", "empty");
    e.append(
      el("h2", null, (S.channel.dm ? "@" : "#") + S.channel.name),
      el("p", "muted", S.channel.dm ? `นี่คือจุดเริ่มต้นของแชทส่วนตัวกับ ${S.channel.name}` : "ยังไม่มีข้อความ เริ่มคุยกันเลย!")
    );
    box.append(e);
    return;
  }
  let prev = null;
  for (const m of S.messages) {
    box.append(messageEl(m, prev));
    prev = m;
  }
  if (stick) scrollToBottom();
  else box.scrollTop = prevTop;
}

const isGrouped = (m, prev) =>
  prev && !m.reply_to && prev.author_id === m.author_id && m.created_at - prev.created_at < 5 * 60 * 1000;

function authorUser(m) {
  return { id: m.author_id, username: m.author_username, display_name: m.author_name, avatar_url: m.author_avatar };
}

function messageEl(m, prev, { compact } = {}) {
  const grouped = !compact && isGrouped(m, prev);
  const row = el("div", "msg" + (grouped ? "" : " first") + (mentionsMe(m) ? " mentioned" : ""));
  row.dataset.id = m.id;

  if (m.reply_to) {
    const r = el("div", "reply-line");
    if (m.reply) {
      r.append(el("span", "reply-author", "@" + m.reply.author_name), el("span", "reply-content", m.reply.content || "📎 ไฟล์แนบ"));
      r.onclick = () => jumpTo(m.reply.id);
    } else r.append(el("span", "reply-content", "ข้อความต้นฉบับถูกลบแล้ว"));
    row.append(r);
  }

  const main = el("div", "msg-main");
  const gutter = el("div", "gutter");
  if (grouped) gutter.append(el("span", "time-mini", fmtTime(m.created_at)));
  else {
    const av = avatar(authorUser(m), { size: 38 });
    av.classList.add("clickable");
    av.onclick = (e) => { e.stopPropagation(); openProfile(m.author_id, av); };
    gutter.append(av);
  }
  const body = el("div", "body");
  if (!grouped) {
    const meta = el("div", "meta");
    const author = el("span", "author", m.author_name);
    author.style.color = topRoleColor(m.author_id) || colorFor(m.author_username || m.author_name).replace("42%)", "72%)");
    author.onclick = (e) => { e.stopPropagation(); openProfile(m.author_id, author); };
    meta.append(author, el("span", "time", fmtDate(m.created_at)));
    if (m.pinned_at) meta.append(el("span", "pin-tag", "📌 ปักหมุด"));
    body.append(meta);
  }
  if (S.editing === m.id) body.append(editBox(m));
  else if (m.content) {
    const c = el("div", "content");
    c.innerHTML = format(m.content);
    if (m.edited_at) {
      const tag = el("span", "edited", "(แก้ไขแล้ว)");
      tag.title = fmtDate(m.edited_at);
      c.append(tag);
    }
    body.append(c);
  }
  if (m.attachments?.length) body.append(attachmentsEl(m));
  if (m.reactions?.length) body.append(reactionsEl(m));
  main.append(gutter, body);
  row.append(main);
  if (!compact) row.append(actionsEl(m));
  return row;
}

function canModerateMessages() {
  return S.view === "home" ? false : can(P.MANAGE_MESSAGES);
}
function canPin() {
  return S.view === "home" || can(P.MANAGE_MESSAGES);
}

function actionsEl(m) {
  const bar = el("div", "actions");
  const add = (label, title, fn, cls) => {
    const b = el("button", cls, label);
    b.title = title;
    b.onclick = (e) => { e.stopPropagation(); fn(e.currentTarget); };
    bar.append(b);
  };
  if (S.view === "home" || can(P.ADD_REACTIONS)) add("😊", "เพิ่มรีแอคชัน", (btn) => openPicker(btn, m));
  add("↩", "ตอบกลับ", () => startReply(m));
  if (canPin()) add("📌", m.pinned_at ? "เลิกปักหมุด" : "ปักหมุด", () => togglePin(m));
  if (m.author_id === S.me.id) add("✎", "แก้ไข", () => startEdit(m.id));
  if (m.author_id === S.me.id || canModerateMessages()) add("🗑", "ลบ", () => deleteMessage(m), "danger");
  return bar;
}

function attachmentsEl(m) {
  const wrap = el("div", "attachments");
  for (const a of m.attachments) {
    if (/^image\/(png|jpeg|gif|webp)$/.test(a.content_type)) {
      const link = el("a");
      link.href = a.url;
      link.target = "_blank";
      link.rel = "noopener";
      const img = el("img");
      img.src = a.url;
      img.alt = a.filename;
      img.loading = "lazy";
      img.addEventListener("load", () => {
        const box = $("#messages");
        if (box.scrollHeight - box.scrollTop - box.clientHeight < img.height + 160) scrollToBottom();
      });
      link.append(img);
      wrap.append(link);
    } else {
      const card = el("a", "file-card");
      card.href = a.url;
      card.download = a.filename;
      const info = el("div");
      info.style.minWidth = "0";
      info.append(el("div", "name", a.filename), el("div", "size", fmtSize(a.size)));
      card.append(el("span", "icon", "📄"), info);
      wrap.append(card);
    }
  }
  return wrap;
}

function reactionsEl(m) {
  const wrap = el("div", "reactions");
  for (const r of m.reactions) {
    const mine = r.users.includes(S.me.id);
    const b = el("button", "reaction" + (mine ? " mine" : ""));
    b.append(el("span", null, r.emoji), el("span", "n", String(r.count)));
    b.title = r.users.map((u) => dn(memberById(u)) || "?").join(", ");
    b.onclick = () => toggleReaction(m, r.emoji);
    wrap.append(b);
  }
  return wrap;
}

function scrollToBottom() { const box = $("#messages"); box.scrollTop = box.scrollHeight; }
function nearBottom() { const box = $("#messages"); return box.scrollHeight - box.scrollTop - box.clientHeight < 120; }
function jumpTo(id) {
  const target = document.querySelector(`#messages .msg[data-id="${CSS.escape(id)}"]`);
  if (!target) return toast("ข้อความนี้เก่าเกินไป เลื่อนขึ้นไปโหลดก่อนนะ");
  target.scrollIntoView({ block: "center", behavior: "smooth" });
  target.classList.remove("flash");
  void target.offsetWidth;
  target.classList.add("flash");
}

$("#messages").addEventListener("scroll", async () => {
  const box = $("#messages");
  if (box.scrollTop > 40 || S.loadingOlder || S.noMoreOlder || !S.channel || !S.messages.length) return;
  S.loadingOlder = true;
  const id = S.channel.id;
  try {
    const older = await api(`/channels/${id}/messages?limit=50&before=${S.messages[0].created_at}`);
    if (S.channel?.id !== id) return;
    S.noMoreOlder = older.length < 50;
    if (older.length) {
      const prevHeight = box.scrollHeight;
      S.messages = older.concat(S.messages);
      renderMessages({ keepBottom: false });
      box.scrollTop = box.scrollHeight - prevHeight;
    }
  } finally { S.loadingOlder = false; }
});

function replaceMessage(m) {
  const i = S.messages.findIndex((x) => x.id === m.id);
  if (i === -1) return false;
  S.messages[i] = m;
  return true;
}
function startEdit(id) { S.editing = id; renderMessages(); }
function editBox(m) {
  const wrap = el("div", "edit-box");
  const ta = el("textarea");
  ta.value = m.content;
  ta.rows = Math.min(8, m.content.split("\n").length);
  const done = () => { S.editing = null; renderMessages(); $("#composer-input").focus(); };
  ta.onkeydown = async (e) => {
    if (e.key === "Escape") return done();
    if (e.key !== "Enter" || e.shiftKey) return;
    e.preventDefault();
    const content = ta.value.trim();
    if (content === m.content) return done();
    try {
      replaceMessage(await api(`/messages/${m.id}`, { method: "PATCH", body: { content } }));
      done();
    } catch (err) { toast(err.message); }
  };
  setTimeout(() => { ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); });
  wrap.append(ta, el("div", "edit-hint", "Enter บันทึก • Esc ยกเลิก"));
  return wrap;
}
async function deleteMessage(m) {
  const preview = m.content ? `"${m.content.slice(0, 60)}"` : "ข้อความนี้";
  if (!confirm(`ลบ ${preview} ใช่ไหม? ลบแล้วกู้คืนไม่ได้`)) return;
  try { await api(`/messages/${m.id}`, { method: "DELETE" }); } catch (e) { toast(e.message); }
}
async function togglePin(m) {
  try {
    await api(`/messages/${m.id}/pin`, { method: m.pinned_at ? "DELETE" : "PUT" });
    toast(m.pinned_at ? "เลิกปักหมุดแล้ว" : "ปักหมุดแล้ว 📌");
  } catch (e) { toast(e.message); }
}
function startReply(m) { S.replyTo = m; renderReplyBar(); $("#composer-input").focus(); }
function cancelReply() { S.replyTo = null; renderReplyBar(); }
function renderReplyBar() {
  const bar = $("#reply-bar");
  bar.classList.toggle("hidden", !S.replyTo);
  if (S.replyTo) $("#reply-text").replaceChildren("กำลังตอบกลับ ", el("b", null, S.replyTo.author_name));
}
$("#reply-cancel").onclick = cancelReply;

async function toggleReaction(m, emoji) {
  const mine = m.reactions.find((r) => r.emoji === emoji)?.users.includes(S.me.id);
  try { await api(`/messages/${m.id}/reactions/${encodeURIComponent(emoji)}`, { method: mine ? "DELETE" : "PUT" }); }
  catch (e) { toast(e.message); }
}
function openPicker(anchor, m) {
  const p = $("#emoji-picker");
  p.replaceChildren();
  for (const e of QUICK_EMOJI) {
    const b = el("button", null, e);
    b.onclick = (ev) => { ev.stopPropagation(); closePopups(); toggleReaction(m, e); };
    p.append(b);
  }
  p.classList.remove("hidden");
  place(p, anchor, { above: true });
}

// ---------- composer ----------
const input = $("#composer-input");
function autoGrow() { input.style.height = "auto"; input.style.height = Math.min(input.scrollHeight, 200) + "px"; }

async function sendMessage() {
  const content = input.value.trim();
  if (!S.channel || input.disabled) return;
  if (S.pending.some((p) => p.uploading)) return toast("รอให้อัปโหลดไฟล์เสร็จก่อนนะ");
  if (!content && !S.pending.length) return;
  const body = { content, reply_to: S.replyTo?.id ?? null, attachment_ids: S.pending.map((p) => p.id) };
  const saved = { pending: S.pending, replyTo: S.replyTo };
  input.value = "";
  autoGrow();
  S.pending = [];
  renderPending();
  cancelReply();
  askNotifyPermission();
  try {
    await api(`/channels/${S.channel.id}/messages`, { method: "POST", body });
  } catch (err) {
    input.value = content;
    autoGrow();
    S.pending = saved.pending;
    S.replyTo = saved.replyTo;
    renderPending();
    renderReplyBar();
    toast(err.message);
  }
}
$("#composer").addEventListener("submit", (e) => { e.preventDefault(); sendMessage(); });
input.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); sendMessage(); }
  else if (e.key === "ArrowUp" && !input.value) {
    const mine = [...S.messages].reverse().find((m) => m.author_id === S.me.id && m.content);
    if (mine) { e.preventDefault(); startEdit(mine.id); }
  } else if (e.key === "Escape" && S.replyTo) cancelReply();
});
let lastTypingSent = 0;
input.addEventListener("input", () => {
  autoGrow();
  const now = Date.now();
  if (!input.value || now - lastTypingSent < 3000 || !S.channel || S.ws?.readyState !== 1) return;
  lastTypingSent = now;
  S.ws.send(JSON.stringify({ op: "typing", channel_id: S.channel.id }));
});

// attachments
$("#btn-attach").onclick = () => $("#file-input").click();
$("#file-input").onchange = (e) => { [...e.target.files].forEach(uploadFile); e.target.value = ""; };
input.addEventListener("paste", (e) => {
  const files = [...(e.clipboardData?.files || [])];
  if (files.length) { e.preventDefault(); files.forEach(uploadFile); }
});
const chat = $(".chat");
let dragDepth = 0;
const canAttach = () => S.channel && !$("#btn-attach").classList.contains("hidden");
chat.addEventListener("dragenter", (e) => {
  if (!canAttach() || !e.dataTransfer?.types.includes("Files")) return;
  dragDepth++;
  $("#drop-hint").classList.remove("hidden");
});
chat.addEventListener("dragleave", () => { if (--dragDepth <= 0) { dragDepth = 0; $("#drop-hint").classList.add("hidden"); } });
chat.addEventListener("dragover", (e) => { if (canAttach()) e.preventDefault(); });
chat.addEventListener("drop", (e) => {
  e.preventDefault();
  dragDepth = 0;
  $("#drop-hint").classList.add("hidden");
  if (canAttach()) [...e.dataTransfer.files].forEach(uploadFile);
});

async function uploadFile(file) {
  if (S.pending.length >= 10) return toast("แนบได้สูงสุด 10 ไฟล์ต่อข้อความ");
  const item = { filename: file.name, uploading: true, preview: file.type.startsWith("image/") ? URL.createObjectURL(file) : null };
  S.pending.push(item);
  renderPending();
  try { Object.assign(item, await uploadBlob(file), { uploading: false }); }
  catch (e) { S.pending = S.pending.filter((p) => p !== item); toast(e.message); }
  renderPending();
}
function renderPending() {
  const box = $("#pending");
  box.classList.toggle("hidden", !S.pending.length);
  box.replaceChildren();
  for (const p of S.pending) {
    const item = el("div", "pending-item" + (p.uploading ? " uploading" : ""));
    if (p.preview) { const img = el("img"); img.src = p.preview; item.append(img); }
    else item.append(el("div", "ph", "📄"));
    item.append(el("div", "fname", p.uploading ? "กำลังอัปโหลด..." : p.filename));
    const rm = el("button", "rm", "✕");
    rm.onclick = () => { S.pending = S.pending.filter((x) => x !== p); renderPending(); };
    item.append(rm);
    box.append(item);
  }
}

// ---------- notifications ----------
function askNotifyPermission() {
  if ("Notification" in window && Notification.permission === "default") Notification.requestPermission();
}
function notifyMention(m) {
  if (S.myStatus === "dnd") return; // do not disturb
  if (!("Notification" in window) || Notification.permission !== "granted") return;
  const title = m.server_id ? `${m.author_name} กล่าวถึงคุณ` : `${m.author_name} ส่งข้อความถึงคุณ`;
  const n = new Notification(title, { body: m.content.slice(0, 140) || "📎 ไฟล์แนบ", tag: m.id });
  n.onclick = async () => {
    window.focus();
    if (!m.server_id) { if (S.view !== "home") await openHome(m.channel_id); }
    else if (S.view !== "server" || S.server?.id !== m.server_id) await selectServer(m.server_id);
    if (S.channel?.id !== m.channel_id) await selectChannel(m.channel_id);
    jumpTo(m.id);
    n.close();
  };
}

// =====================================================================
// Members panel & profile cards
// =====================================================================
$("#btn-members").onclick = () => {
  S.showMembers = !S.showMembers;
  localStorage.setItem("nexus_members", S.showMembers ? "1" : "0");
  closeSidePanel();
  renderChatChrome();
};

function renderMembers() {
  const list = $("#member-list");
  list.replaceChildren();
  if (!S.members.length) return;
  const online = [], offline = [];
  for (const m of S.members) (statusOf(m.id) === "offline" ? offline : online).push(m);
  const byName = (a, b) => dn(a).localeCompare(dn(b), "th");
  for (const [label, group] of [["ออนไลน์", online.sort(byName)], ["ออฟไลน์", offline.sort(byName)]]) {
    if (!group.length) continue;
    list.append(el("div", "section-title", `${label} — ${group.length}`));
    for (const m of group) {
      const st = statusOf(m.id);
      const row = el("div", "member" + (st === "offline" ? " offline" : ""));
      row.append(avatar(m, { status: st, size: 32 }));
      const info = el("div", "member-info");
      const name = el("div", "member-name", dn(m));
      const color = topRoleColor(m.id);
      if (color) name.style.color = color;
      if (S.server?.owner_id === m.id) name.append(el("span", "crown", " 👑"));
      info.append(name);
      if (m.custom_status) info.append(el("div", "member-sub", m.custom_status));
      row.append(info);
      row.onclick = (e) => { e.stopPropagation(); openProfile(m.id, row); };
      list.append(row);
    }
  }
}

async function openProfile(userId, anchor) {
  let data;
  try { data = await api(`/users/${userId}`); } catch (e) { return toast(e.message); }
  const u = data.user;
  const member = memberById(userId);
  const menu = $("#popup-menu");
  menu.replaceChildren();
  menu.className = "popup-menu profile-card";
  const banner = el("div", "pc-banner");
  banner.style.background = `linear-gradient(135deg, ${colorFor(u.username)}, #1b1e24)`;
  menu.append(banner);
  const head = el("div", "pc-head");
  head.append(avatar(u, { status: userId === S.me.id ? statusOf(S.me.id) : data.status, size: 72 }));
  menu.append(head);
  const body = el("div", "pc-body");
  body.append(el("div", "pc-name", dn(u)), el("div", "pc-user", "@" + u.username + (u.is_guest ? " · ผู้เยี่ยมชม" : "")));
  if (u.custom_status) body.append(el("div", "pc-status", u.custom_status));
  if (u.bio) { body.append(el("div", "pc-label", "เกี่ยวกับฉัน")); body.append(el("div", "pc-bio", u.bio)); }
  body.append(el("div", "pc-label", "เป็นสมาชิก JLC Nexus Cord ตั้งแต่"));
  body.append(el("div", "pc-bio", new Date(u.created_at).toLocaleDateString("th-TH", { day: "numeric", month: "long", year: "numeric" })));

  // roles (in a server)
  if (S.view === "server" && member) {
    body.append(el("div", "pc-label", "ยศ"));
    const roles = el("div", "pc-roles");
    const manageable = (r) => can(P.MANAGE_ROLES) && topPosition(S.me.id) > r.position;
    for (const r of S.roles.filter((r) => !r.is_default && member.role_ids.includes(r.id)).sort((a, b) => b.position - a.position)) {
      const chip = el("span", "role-chip");
      const dot = el("span", "role-dot");
      dot.style.background = r.color || "#99aab5";
      chip.append(dot, el("span", null, r.name));
      if (manageable(r)) {
        const x = el("button", "role-x", "✕");
        x.title = "เอายศออก";
        x.onclick = (e) => { e.stopPropagation(); api(`/servers/${S.server.id}/members/${userId}/roles/${r.id}`, { method: "DELETE" }).then(() => openProfile(userId, anchor)).catch((er) => toast(er.message)); };
        chip.append(x);
      }
      roles.append(chip);
    }
    const addable = S.roles.filter((r) => !r.is_default && !member.role_ids.includes(r.id) && manageable(r));
    if (addable.length) {
      const sel = el("select", "role-add");
      sel.append(new Option("+ ให้ยศ", ""));
      for (const r of addable) sel.append(new Option(r.name, r.id));
      sel.onclick = (e) => e.stopPropagation();
      sel.onchange = () => sel.value && api(`/servers/${S.server.id}/members/${userId}/roles/${sel.value}`, { method: "PUT" }).then(() => openProfile(userId, anchor)).catch((er) => toast(er.message));
      roles.append(sel);
    }
    if (!roles.children.length) roles.append(el("span", "muted", "ยังไม่มียศ"));
    body.append(roles);
  }
  if (data.mutual_servers?.length && userId !== S.me.id) {
    body.append(el("div", "pc-label", "เซิร์ฟเวอร์ที่อยู่ด้วยกัน"));
    body.append(el("div", "pc-bio", data.mutual_servers.map((s) => s.name).join(", ")));
  }
  menu.append(body);

  const actions = el("div", "pc-actions");
  const act = (label, fn, cls = "") => {
    const b = el("button", "btn small " + cls, label);
    b.onclick = (e) => { e.stopPropagation(); closePopups(); fn(); };
    actions.append(b);
  };
  if (userId === S.me.id) act("✎ แก้ไขโปรไฟล์", () => openProfileSettings(), "primary");
  else {
    const rel = data.relationship;
    if (rel !== "blocked") act("💬 ส่งข้อความ", () => startDm({ user_id: userId }), "primary");
    if (!rel) act("➕ เพิ่มเพื่อน", () => api(`/relationships/${userId}`, { method: "PUT" }).then(() => toast("ส่งคำขอเป็นเพื่อนแล้ว")).catch((e) => toast(e.message)));
    if (rel === "incoming") act("✓ ตอบรับเพื่อน", () => api(`/relationships/${userId}`, { method: "PUT" }).catch((e) => toast(e.message)));
    if (rel === "outgoing") act("ยกเลิกคำขอ", () => api(`/relationships/${userId}`, { method: "DELETE" }).catch((e) => toast(e.message)));
    if (rel === "friend") act("ลบเพื่อน", () => confirm(`ลบ ${dn(u)} ออกจากเพื่อน?`) && api(`/relationships/${userId}`, { method: "DELETE" }).catch((e) => toast(e.message)));
    if (S.channel) act("@ แท็ก", () => mentionUser(u));
    if (rel === "blocked") act("ปลดบล็อก", () => api(`/relationships/${userId}`, { method: "DELETE" }).catch((e) => toast(e.message)));
    else act("🚫 บล็อก", () => confirm(`บล็อก ${dn(u)}? เขาจะส่งข้อความส่วนตัวหรือขอเป็นเพื่อนคุณไม่ได้`) && api(`/relationships/${userId}/block`, { method: "POST" }).catch((e) => toast(e.message)), "danger");
    if (S.view === "server" && member && S.server.owner_id !== userId && topPosition(S.me.id) > topPosition(userId)) {
      if (can(P.KICK_MEMBERS)) act("เตะออก", () => confirm(`เตะ ${dn(u)} ออกจากเซิร์ฟเวอร์?`) && api(`/servers/${S.server.id}/members/${userId}`, { method: "DELETE" }).catch((e) => toast(e.message)), "danger");
      if (can(P.BAN_MEMBERS)) act("แบน", async () => {
        const reason = await ask(`แบน ${dn(u)}`, "เหตุผล (ไม่บังคับ)");
        if (reason === null) return;
        api(`/servers/${S.server.id}/bans/${userId}`, { method: "PUT", body: { reason } }).then(() => toast("แบนแล้ว")).catch((e) => toast(e.message));
      }, "danger");
    }
  }
  menu.append(actions);
  menu.onclick = (e) => e.stopPropagation();
  menu.classList.remove("hidden");
  place(menu, anchor, { side: true });
}

function mentionUser(u) {
  if (!S.channel) return;
  const sep = input.value && !input.value.endsWith(" ") ? " " : "";
  input.value += `${sep}@${u.username} `;
  autoGrow();
  input.focus();
}

// ---------- popups ----------
function place(pop, anchor, { above, below, side } = {}) {
  const r = anchor.getBoundingClientRect();
  const w = pop.offsetWidth, h = pop.offsetHeight;
  let left, top;
  if (side) {
    left = r.left - w - 10;
    if (left < 8) left = r.right + 10;
    top = r.top;
  } else if (below) {
    left = r.left;
    top = r.bottom + 6;
  } else {
    left = r.right - w;
    top = above ? r.top - h - 6 : r.bottom + 6;
    if (top < 8) top = r.bottom + 6;
  }
  pop.style.left = Math.max(8, Math.min(left, innerWidth - w - 8)) + "px";
  pop.style.top = Math.max(8, Math.min(top, innerHeight - h - 8)) + "px";
}
function openMenu(anchor, items, opts = {}) {
  const menu = $("#popup-menu");
  menu.replaceChildren();
  menu.className = "popup-menu";
  for (const [label, fn, cls] of items) {
    const b = el("button", cls || "", label);
    b.onclick = (e) => { e.stopPropagation(); closePopups(); fn(); };
    menu.append(b);
  }
  menu.classList.remove("hidden");
  place(menu, anchor, opts);
}
function closePopups() {
  $("#popup-menu").classList.add("hidden");
  $("#emoji-picker").classList.add("hidden");
}
document.addEventListener("click", (e) => {
  if (!$("#popup-menu").contains(e.target) && !$("#emoji-picker").contains(e.target)) closePopups();
});
document.addEventListener("keydown", (e) => { if (e.key === "Escape") closePopups(); });

// ---------- status menu ----------
$("#me-status-btn").onclick = (e) => {
  e.stopPropagation();
  const items = ["online", "idle", "dnd", "invisible"].map((s) => [
    (s === S.myStatus ? "● " : "○ ") + STATUS[s][0] + (s === "dnd" ? " (ปิดแจ้งเตือน)" : s === "invisible" ? " (คนอื่นเห็นว่าออฟไลน์)" : ""),
    () => setStatus(s),
  ]);
  items.push(["✎ ตั้งสถานะข้อความ", async () => {
    const text = await ask("สถานะของคุณ", "เช่น กำลังเล่นเกม 🎮", S.me.custom_status || "");
    if (text !== null) saveProfile({ custom_status: text });
  }]);
  openMenu($("#me-status-btn"), items, { above: true });
};
async function setStatus(status) {
  S.myStatus = status;
  renderMe();
  await saveProfile({ status });
}
async function saveProfile(patch) {
  try {
    S.me = await api("/me", { method: "PATCH", body: patch });
    S.myStatus = S.me.status;
    renderMe();
    return true;
  } catch (e) { toast(e.message); return false; }
}

// =====================================================================
// Side panel: pins & search
// =====================================================================
function openSidePanel(title) {
  $("#side-title").textContent = title;
  $("#side-body").replaceChildren(el("p", "muted pad", "กำลังโหลด…"));
  $("#side-panel").classList.remove("hidden");
  $("#members").classList.add("hidden");
}
function closeSidePanel() {
  $("#side-panel").classList.add("hidden");
  renderChatChrome();
}
$("#side-close").onclick = closeSidePanel;

function resultList(msgs, emptyText, showChannel) {
  const body = $("#side-body");
  body.replaceChildren();
  if (!msgs.length) return body.append(el("p", "muted pad", emptyText));
  for (const m of msgs) {
    const card = el("div", "result");
    if (showChannel) {
      const ch = S.channels.find((c) => c.id === m.channel_id);
      card.append(el("div", "result-chan", ch ? (ch.dm ? "@" : "#") + ch.name : ""));
    }
    card.append(messageEl(m, null, { compact: true }));
    card.onclick = async () => {
      if (S.channel?.id !== m.channel_id) await selectChannel(m.channel_id);
      jumpTo(m.id);
    };
    body.append(card);
  }
}

$("#btn-pins").onclick = async () => {
  if (!S.channel) return;
  openSidePanel("📌 ข้อความที่ปักหมุด");
  try { resultList(await api(`/channels/${S.channel.id}/pins`), "ยังไม่มีข้อความที่ปักหมุดในห้องนี้", false); }
  catch (e) { toast(e.message); }
};
$("#search-input").addEventListener("keydown", async (e) => {
  if (e.key !== "Enter") return;
  const q = e.target.value.trim();
  if (q.length < 2) return toast("พิมพ์คำค้นหาอย่างน้อย 2 ตัว");
  openSidePanel(`🔍 ผลการค้นหา "${q}"`);
  const params = new URLSearchParams({ q });
  if (S.view === "server") params.set("server_id", S.server.id);
  else params.set("channel_id", S.channel.id);
  try { resultList(await api(`/search?${params}`), "ไม่พบข้อความที่ตรงกับคำค้นหา", S.view === "server"); }
  catch (err) { toast(err.message); }
});

// =====================================================================
// Settings modals
// =====================================================================
function openModal(title, buildTabs) {
  const modal = $("#modal");
  modal.replaceChildren();
  const head = el("header", "modal-head");
  head.append(el("h2", null, title));
  const close = el("button", "icon-btn", "✕");
  close.onclick = () => modal.close();
  head.append(close);
  modal.append(head);
  const wrap = el("div", "modal-wrap");
  const nav = el("nav", "modal-nav");
  const content = el("div", "modal-content");
  wrap.append(nav, content);
  modal.append(wrap);
  const tabs = buildTabs.filter(Boolean);
  const show = (i) => {
    [...nav.children].forEach((b, j) => b.classList.toggle("active", i === j));
    content.replaceChildren();
    tabs[i][1](content, () => show(i));
  };
  tabs.forEach(([label], i) => {
    const b = el("button", null, label);
    b.onclick = () => show(i);
    nav.append(b);
  });
  nav.classList.toggle("hidden", tabs.length < 2);
  if (!modal.open) modal.showModal();
  show(0);
}
const field = (label, input, hint) => {
  const f = el("label", "field");
  f.append(el("span", "field-label", label), input);
  if (hint) f.append(el("span", "field-hint", hint));
  return f;
};
const inputEl = (value = "", attrs = {}) => Object.assign(el("input"), { value: value ?? "" }, attrs);

// ---------- profile settings ----------
$("#btn-settings").onclick = () => openProfileSettings();
$("#btn-claim").onclick = () => openProfileSettings(1);

function openProfileSettings(startTab = 0) {
  const tabs = [
    ["โปรไฟล์", (c) => profileTab(c)],
    ["บัญชี", (c, redraw) => accountTab(c, redraw)],
  ];
  openModal("ตั้งค่าผู้ใช้", tabs);
  if (startTab) $("#modal .modal-nav").children[startTab]?.click();
}

function profileTab(c) {
  let avatarId;
  const preview = el("div", "avatar-edit");
  const drawAv = (url) => preview.replaceChildren(avatar({ ...S.me, avatar_url: url === undefined ? S.me.avatar_url : url }, { size: 88 }));
  drawAv();
  const file = Object.assign(el("input"), { type: "file", accept: "image/png,image/jpeg,image/gif,image/webp", hidden: true });
  const up = el("button", "btn small", "เปลี่ยนรูป");
  up.type = "button";
  up.onclick = () => file.click();
  const rm = el("button", "btn small ghost", "ลบรูป");
  rm.type = "button";
  rm.onclick = () => { avatarId = ""; drawAv(null); };
  file.onchange = async () => {
    const f = file.files[0];
    if (!f) return;
    try { const a = await uploadBlob(f); avatarId = a.id; drawAv(a.url); }
    catch (e) { toast(e.message); }
  };
  const avRow = el("div", "row center");
  avRow.append(preview, up, rm, file);
  const name = inputEl(S.me.display_name, { maxLength: 32, placeholder: S.me.username });
  const status = inputEl(S.me.custom_status, { maxLength: 128, placeholder: "เช่น กำลังเล่นเกม 🎮" });
  const bio = Object.assign(el("textarea"), { value: S.me.bio || "", maxLength: 190, rows: 3, placeholder: "เล่าเกี่ยวกับตัวเองสั้นๆ" });
  const save = el("button", "btn primary", "บันทึก");
  const form = el("form", "settings-form");
  form.append(avRow, field("ชื่อที่แสดง", name, "คนอื่นจะเห็นชื่อนี้แทนชื่อผู้ใช้"), field("สถานะ", status), field("เกี่ยวกับฉัน", bio), save);
  form.onsubmit = async (e) => {
    e.preventDefault();
    const patch = { display_name: name.value, custom_status: status.value, bio: bio.value };
    if (avatarId !== undefined) patch.avatar_id = avatarId;
    if (await saveProfile(patch)) toast("บันทึกโปรไฟล์แล้ว");
  };
  c.append(form);
}

function accountTab(c, redraw) {
  const box = el("div", "settings-form");
  if (S.me.is_guest) {
    box.append(el("div", "callout", "บัญชีนี้เป็นบัญชีผู้เยี่ยมชม ตั้งรหัสผ่านหรือผูกกับ Google/GitHub เพื่อเก็บบัญชีไว้ใช้ต่อ เซิร์ฟเวอร์ เพื่อน และข้อความทั้งหมดจะยังอยู่"));
    const user = inputEl(S.me.username, { maxLength: 32 });
    const email = inputEl("", { type: "email", placeholder: "ไม่บังคับ" });
    const pw = inputEl("", { type: "password", placeholder: "อย่างน้อย 8 ตัว" });
    const save = el("button", "btn primary", "บันทึกบัญชี");
    const form = el("form", "settings-form");
    form.append(field("ชื่อผู้ใช้", user), field("อีเมล", email), field("รหัสผ่าน", pw), save);
    form.onsubmit = async (e) => {
      e.preventDefault();
      try {
        const data = await api("/me/claim", { method: "POST", body: { username: user.value, email: email.value, password: pw.value } });
        S.token = data.token;
        localStorage.setItem("haven_token", S.token);
        S.me = data.user;
        renderMe();
        toast("บันทึกบัญชีแล้ว 🎉");
        redraw();
      } catch (err) { toast(err.message); }
    };
    box.append(form);
  } else {
    box.append(field("ชื่อผู้ใช้", inputEl(S.me.username, { disabled: true })));
    box.append(field("อีเมล", inputEl(S.me.email || "ยังไม่ได้ตั้ง", { disabled: true })));
    box.append(field("รหัสผ่าน", inputEl(S.me.has_password ? "••••••••" : "ไม่มี (เข้าสู่ระบบผ่าน Google/GitHub)", { disabled: true })));
  }
  box.append(el("h3", null, "การเข้าสู่ระบบที่เชื่อมไว้"));
  for (const [id, label] of [["google", "Google"], ["github", "GitHub"]]) {
    const row = el("div", "linked-row");
    row.append(el("span", null, label));
    if (S.me.providers.includes(id)) row.append(el("span", "ok-text", "✓ เชื่อมแล้ว"));
    else {
      const b = el("button", "btn small", "เชื่อมบัญชี");
      b.onclick = () => linkProvider(id);
      if (!S.providers[id]) { b.disabled = true; b.title = "ผู้ดูแลยังไม่ได้ตั้งค่า"; }
      row.append(b);
    }
    box.append(row);
  }
  c.append(box);
}

// ---------- server settings ----------
function openServerSettings() {
  openModal(`ตั้งค่า ${S.server.name}`, [
    can(P.MANAGE_SERVER) && ["ภาพรวม", (c) => serverOverviewTab(c)],
    can(P.MANAGE_ROLES) && ["ยศ", (c, redraw) => rolesTab(c, redraw)],
    can(P.BAN_MEMBERS) && ["รายชื่อที่ถูกแบน", (c, redraw) => bansTab(c, redraw)],
    S.server.owner_id === S.me.id && ["ลบเซิร์ฟเวอร์", (c) => deleteServerTab(c)],
  ]);
}

function serverOverviewTab(c) {
  let iconId;
  const preview = el("div", "icon-edit");
  const drawIcon = (url) => {
    const s = { ...S.server, icon_url: url === undefined ? S.server.icon_url : url };
    const ic = serverIcon(s);
    ic.disabled = true;
    preview.replaceChildren(ic);
  };
  drawIcon();
  const file = Object.assign(el("input"), { type: "file", accept: "image/png,image/jpeg,image/gif,image/webp", hidden: true });
  const up = el("button", "btn small", "เปลี่ยนไอคอน");
  up.type = "button";
  up.onclick = () => file.click();
  const rm = el("button", "btn small ghost", "ลบไอคอน");
  rm.type = "button";
  rm.onclick = () => { iconId = ""; drawIcon(null); };
  file.onchange = async () => {
    try { const a = await uploadBlob(file.files[0]); iconId = a.id; drawIcon(a.url); }
    catch (e) { toast(e.message); }
  };
  const row = el("div", "row center");
  row.append(preview, up, rm, file);
  const name = inputEl(S.server.name, { maxLength: 50 });
  const save = el("button", "btn primary", "บันทึก");
  const form = el("form", "settings-form");
  form.append(row, field("ชื่อเซิร์ฟเวอร์", name), save);
  form.onsubmit = async (e) => {
    e.preventDefault();
    const patch = { name: name.value };
    if (iconId !== undefined) patch.icon_id = iconId;
    try { await api(`/servers/${S.server.id}`, { method: "PATCH", body: patch }); toast("บันทึกแล้ว"); }
    catch (err) { toast(err.message); }
  };
  c.append(form);

  const inv = el("div", "settings-form");
  inv.append(el("h3", null, "โค้ดเชิญ"));
  const code = el("div", "invite-code", S.server.invite_code);
  const reset = el("button", "btn small", "สร้างโค้ดใหม่");
  reset.onclick = async () => {
    if (!confirm("สร้างโค้ดเชิญใหม่? โค้ดเดิมจะใช้ไม่ได้อีก")) return;
    try { const s = await api(`/servers/${S.server.id}/invite`, { method: "POST" }); code.textContent = s.invite_code; }
    catch (e) { toast(e.message); }
  };
  const r2 = el("div", "row center");
  r2.append(code, reset);
  inv.append(r2);
  c.append(inv);
}

function rolesTab(c, redraw) {
  const wrap = el("div", "roles-wrap");
  const list = el("div", "roles-list");
  const editor = el("div", "role-editor");
  wrap.append(list, editor);
  c.append(wrap);
  const myTop = topPosition(S.me.id);
  const sorted = [...S.roles].sort((a, b) => b.position - a.position);
  const addBtn = el("button", "btn small primary", "+ สร้างยศ");
  addBtn.onclick = async () => {
    try { const r = await api(`/servers/${S.server.id}/roles`, { method: "POST", body: { name: "ยศใหม่", color: "#3fb6ff" } }); S.selectedRole = r.id; }
    catch (e) { toast(e.message); }
  };
  list.append(addBtn);
  S.redrawRoles = redraw;
  let selected = sorted.find((r) => r.id === S.selectedRole) || sorted[0];
  for (const r of sorted) {
    const item = el("button", "role-item" + (r.id === selected?.id ? " active" : ""));
    const dot = el("span", "role-dot");
    dot.style.background = r.color || "#99aab5";
    item.append(dot, el("span", null, r.name));
    if (!r.is_default && r.position >= myTop) item.append(el("span", "lock", "🔒"));
    item.onclick = () => { S.selectedRole = r.id; redraw(); };
    list.append(item);
  }
  if (!selected) return;
  const editable = selected.is_default || myTop > selected.position;
  editor.append(el("h3", null, selected.is_default ? "@everyone (ทุกคนในเซิร์ฟเวอร์)" : "แก้ไขยศ"));
  if (!editable) editor.append(el("div", "callout", "ยศนี้สูงกว่าหรือเท่ากับยศของคุณ จึงแก้ไขไม่ได้"));
  const name = inputEl(selected.name, { maxLength: 32, disabled: selected.is_default || !editable });
  const color = inputEl(selected.color || "#99aab5", { type: "color", disabled: selected.is_default || !editable });
  if (!selected.is_default) {
    const r = el("div", "row");
    r.append(field("ชื่อยศ", name), field("สี", color));
    editor.append(r);
  }
  const perms = el("div", "perm-list");
  const myPerms = permsOf(S.me.id);
  const boxes = {};
  for (const [key, label, hint] of PERM_LABELS) {
    const row = el("label", "perm-row");
    const cb = Object.assign(el("input"), { type: "checkbox", checked: (selected.permissions & P[key]) !== 0 });
    cb.disabled = !editable || (S.server.owner_id !== S.me.id && !(myPerms & P[key]));
    boxes[key] = cb;
    const text = el("div");
    text.append(el("div", "perm-name", label));
    if (hint) text.append(el("div", "field-hint", hint));
    row.append(text, cb);
    perms.append(row);
  }
  editor.append(el("div", "pc-label", "สิทธิ์"), perms);
  if (editable) {
    const actions = el("div", "row");
    const save = el("button", "btn primary", "บันทึก");
    save.onclick = async () => {
      const permissions = PERM_LABELS.reduce((acc, [k]) => acc | (boxes[k].checked ? P[k] : 0), 0);
      const body = { permissions };
      if (!selected.is_default) Object.assign(body, { name: name.value, color: color.value });
      try { await api(`/roles/${selected.id}`, { method: "PATCH", body }); toast("บันทึกยศแล้ว"); }
      catch (e) { toast(e.message); }
    };
    actions.append(save);
    if (!selected.is_default) {
      for (const [dir, label] of [["up", "▲ เลื่อนขึ้น"], ["down", "▼ เลื่อนลง"]]) {
        const b = el("button", "btn small", label);
        b.onclick = () => api(`/roles/${selected.id}/move`, { method: "POST", body: { direction: dir } }).catch((e) => toast(e.message));
        actions.append(b);
      }
      const del = el("button", "btn small danger", "ลบยศ");
      del.onclick = () => confirm(`ลบยศ "${selected.name}"?`) && api(`/roles/${selected.id}`, { method: "DELETE" }).then(() => { S.selectedRole = null; }).catch((e) => toast(e.message));
      actions.append(del);
    }
    editor.append(actions);
  }
}

async function bansTab(c, redraw) {
  c.append(el("p", "muted", "กำลังโหลด…"));
  let bans;
  try { bans = await api(`/servers/${S.server.id}/bans`); } catch (e) { return toast(e.message); }
  c.replaceChildren();
  if (!bans.length) return c.append(el("p", "muted", "ยังไม่มีใครถูกแบน"));
  for (const b of bans) {
    const row = el("div", "friend-row");
    row.append(avatar(b.user, { size: 32 }));
    const info = el("div", "friend-info");
    info.append(el("div", "fname", dn(b.user)), el("div", "fsub", b.reason ? "เหตุผล: " + b.reason : "ไม่ได้ระบุเหตุผล"));
    row.append(info);
    const un = el("button", "btn small", "ยกเลิกแบน");
    un.onclick = () => api(`/servers/${S.server.id}/bans/${b.user.id}`, { method: "DELETE" }).then(redraw).catch((e) => toast(e.message));
    row.append(un);
    c.append(row);
  }
}

function deleteServerTab(c) {
  const box = el("div", "settings-form");
  box.append(el("div", "callout danger", `การลบ "${S.server.name}" จะลบห้อง ข้อความ และยศทั้งหมด กู้คืนไม่ได้`));
  const confirmName = inputEl("", { placeholder: "พิมพ์ชื่อเซิร์ฟเวอร์เพื่อยืนยัน" });
  const del = el("button", "btn danger-solid", "ลบเซิร์ฟเวอร์ถาวร");
  del.onclick = async () => {
    if (confirmName.value.trim() !== S.server.name) return toast("ชื่อไม่ตรงกัน");
    try { await api(`/servers/${S.server.id}`, { method: "DELETE" }); $("#modal").close(); }
    catch (e) { toast(e.message); }
  };
  box.append(field("ยืนยัน", confirmName), del);
  c.append(box);
}

// ---------- channel settings ----------
function openChannelSettings(ch) {
  openModal(`แก้ไขห้อง ${ch.kind === "voice" ? "🔊 " : "#"}${ch.name}`, [["ภาพรวม", (c) => {
    const name = inputEl(ch.name, { maxLength: 32 });
    const topic = Object.assign(el("textarea"), { value: ch.topic || "", maxLength: 300, rows: 2, placeholder: "บอกทุกคนว่าห้องนี้คุยเรื่องอะไร" });
    const cat = el("select");
    cat.append(new Option("(ไม่มีหมวดหมู่)", ""));
    for (const g of S.categories) cat.append(new Option(g.name, g.id));
    cat.value = ch.category_id || "";
    const save = el("button", "btn primary", "บันทึก");
    const del = el("button", "btn danger", "ลบห้อง");
    del.type = "button";
    del.onclick = async () => {
      if (!confirm(`ลบห้อง #${ch.name}? ข้อความทั้งหมดในห้องจะหายไป`)) return;
      try { await api(`/channels/${ch.id}`, { method: "DELETE" }); $("#modal").close(); }
      catch (e) { toast(e.message); }
    };
    const form = el("form", "settings-form");
    const actions = el("div", "row");
    actions.append(save, del);
    if (ch.kind === "voice") form.append(field("ชื่อห้อง", name), field("หมวดหมู่", cat), actions);
    else form.append(field("ชื่อห้อง", name), field("หัวข้อห้อง", topic), field("หมวดหมู่", cat), actions);
    form.onsubmit = async (e) => {
      e.preventDefault();
      try {
        await api(`/channels/${ch.id}`, { method: "PATCH", body: { name: name.value, topic: topic.value, category_id: cat.value } });
        $("#modal").close();
      } catch (err) { toast(err.message); }
    };
    c.append(form);
  }]]);
}

// =====================================================================
// Typing
// =====================================================================
function renderTyping() {
  const now = Date.now();
  const names = [];
  for (const [uid, t] of S.typing) {
    if (t.until < now) S.typing.delete(uid);
    else if (t.channel_id === S.channel?.id && uid !== S.me?.id) names.push(dn(memberById(uid)) !== "?" ? dn(memberById(uid)) : t.username);
  }
  $("#typing").textContent = names.length ? names.join(", ") + " กำลังพิมพ์..." : "";
}
setInterval(renderTyping, 1000);

// =====================================================================
// Gateway
// =====================================================================
let retry = 0;
function connect() {
  const proto = location.protocol === "https:" ? "wss" : "ws";
  const ws = new WebSocket(`${proto}://${location.host}/ws?token=${encodeURIComponent(S.token)}`);
  S.ws = ws;
  ws.onopen = () => { retry = 0; $("#conn-status").classList.add("on"); };
  ws.onclose = () => {
    $("#conn-status").classList.remove("on");
    if (!S.token) return;
    const wait = Math.min(1000 * 2 ** retry++, 15000);
    setTimeout(async () => {
      connect();
      if (S.channel) await selectChannel(S.channel.id).catch(() => {});
    }, wait);
  };
  ws.onmessage = (e) => {
    const { t, d } = JSON.parse(e.data);
    try { handlers[t]?.(d); } catch (err) { console.error(t, err); }
  };
}

async function handleDmActivity(m) {
  const known = S.dms.find((d) => d.id === m.channel_id);
  if (known) {
    known.last_message_at = m.created_at;
    S.dms.sort((a, b) => (b.last_message_at || 0) - (a.last_message_at || 0));
  } else S.dms = await api("/dms").catch(() => S.dms);
  if (S.view === "home") {
    const current = S.channels.find((c) => c.id === S.channel?.id);
    S.channels = S.dms.map(dmToChannel);
    if (current && !S.channels.some((c) => c.id === current.id)) S.channels.unshift(current);
    renderChannels();
  }
}

function applyReaction(d, add) {
  const m = S.messages.find((x) => x.id === d.message_id);
  if (!m) return;
  let r = m.reactions.find((x) => x.emoji === d.emoji);
  if (add) {
    if (!r) m.reactions.push((r = { emoji: d.emoji, count: 0, users: [] }));
    if (!r.users.includes(d.user_id)) r.users.push(d.user_id);
  } else if (r) {
    r.users = r.users.filter((u) => u !== d.user_id);
    if (!r.users.length) m.reactions = m.reactions.filter((x) => x !== r);
  }
  if (r) r.count = r.users.length;
  renderMessages();
}

function upsert(list, item) {
  const i = list.findIndex((x) => x.id === item.id);
  if (i === -1) list.push(item); else list[i] = item;
}

function refreshUserEverywhere(u) {
  const merge = (x) => x && x.id === u.id && Object.assign(x, u);
  S.members.forEach(merge);
  S.dms.forEach((d) => merge(d.user));
  S.relationships.forEach((r) => merge(r.user));
  S.channels.forEach((c) => { if (c.dm && c.user.id === u.id) { merge(c.user); c.name = dn(u); } });
  for (const m of S.messages) if (m.author_id === u.id) Object.assign(m, { author_name: dn(u), author_username: u.username, author_avatar: u.avatar_url });
}

const handlers = {
  READY(d) {
    S.presence = new Map(Object.entries(d.presences));
    S.myStatus = d.status;
    renderMe();
    renderMembers();
    renderChannels();
    if (S.view === "home" && !S.channel) renderFriends();
  },
  MESSAGE_CREATE(m) {
    S.typing.delete(m.author_id);
    renderTyping();
    const isDm = !m.server_id;
    const fromOther = m.author_id !== S.me.id;
    const mentioned = mentionsMe(m) || (isDm && fromOther);
    const visible = m.channel_id === S.channel?.id && !document.hidden;
    if (mentioned && !visible) notifyMention(m);
    if (isDm) handleDmActivity(m);
    if (m.channel_id === S.channel?.id) {
      if (S.messages.some((x) => x.id === m.id)) return;
      const stick = nearBottom() || m.author_id === S.me.id;
      const prev = S.messages[S.messages.length - 1];
      S.messages.push(m);
      if (!prev || S.editing) renderMessages();
      else $("#messages").append(messageEl(m, prev));
      if (stick) scrollToBottom();
      return;
    }
    S.unreadChannels.add(m.channel_id);
    if (isDm) {
      if (fromOther) S.dmUnread.set(m.channel_id, (S.dmUnread.get(m.channel_id) || 0) + 1);
      updateTitle();
      renderServers();
      if (S.view === "home") renderChannels();
      return;
    }
    if (mentioned) {
      S.mentionChannels.set(m.channel_id, (S.mentionChannels.get(m.channel_id) || 0) + 1);
      updateTitle();
    }
    if (m.server_id === S.server?.id) renderChannels();
    else { S.unreadServers.add(m.server_id); renderServers(); }
  },
  MESSAGE_UPDATE(m) {
    if (m.channel_id !== S.channel?.id) return;
    if (replaceMessage(m)) {
      for (const x of S.messages) if (x.reply?.id === m.id) x.reply.content = m.content.slice(0, 120);
      renderMessages();
    }
  },
  MESSAGE_DELETE(d) {
    if (d.channel_id !== S.channel?.id) return;
    S.messages = S.messages.filter((x) => x.id !== d.id);
    for (const x of S.messages) if (x.reply_to === d.id) x.reply = null;
    if (S.replyTo?.id === d.id) cancelReply();
    if (S.editing === d.id) S.editing = null;
    renderMessages();
  },
  REACTION_ADD: (d) => applyReaction(d, true),
  REACTION_REMOVE: (d) => applyReaction(d, false),

  CHANNEL_CREATE(c) {
    if (c.server_id !== S.server?.id) return;
    upsert(S.channels, c);
    renderChannels();
  },
  CHANNEL_UPDATE(c) {
    if (c.server_id !== S.server?.id) return;
    upsert(S.channels, c);
    if (S.channel?.id === c.id) S.channel = c;
    renderChannels();
    renderChatChrome();
  },
  CHANNEL_DELETE(d) {
    if (d.server_id !== S.server?.id) return;
    S.channels = S.channels.filter((c) => c.id !== d.id);
    if (S.channel?.id === d.id) selectChannel(S.channels[0]?.id);
    else renderChannels();
  },
  CATEGORY_CREATE(g) { if (g.server_id === S.server?.id) { upsert(S.categories, g); renderChannels(); } },
  CATEGORY_UPDATE(g) { if (g.server_id === S.server?.id) { upsert(S.categories, g); renderChannels(); } },
  CATEGORY_DELETE(d) {
    if (d.server_id !== S.server?.id) return;
    S.categories = S.categories.filter((g) => g.id !== d.id);
    for (const c of S.channels) if (c.category_id === d.id) c.category_id = null;
    renderChannels();
  },

  SERVER_UPDATE(s) {
    upsert(S.servers, s);
    if (S.server?.id === s.id) { S.server = s; renderServerHeader(); }
    renderServers();
  },
  SERVER_DELETE(d) {
    const s = S.servers.find((x) => x.id === d.id);
    if (s && s.owner_id !== S.me.id) toast(`เซิร์ฟเวอร์ ${s.name} ถูกลบแล้ว`);
    forgetServer(d.id);
  },
  MEMBER_JOIN(d) {
    if (d.member.id === S.me.id && !S.servers.some((s) => s.id === d.server_id)) loadServers();
    if (d.server_id === S.server?.id) { upsert(S.members, d.member); renderMembers(); }
  },
  MEMBER_REMOVE(d) {
    if (d.user_id === S.me.id) {
      const s = S.servers.find((x) => x.id === d.server_id);
      if (s && d.reason !== "leave") toast(d.reason === "ban" ? `คุณถูกแบนจาก ${s.name}` : `คุณถูกเตะออกจาก ${s.name}`);
      return forgetServer(d.server_id);
    }
    if (d.server_id === S.server?.id) { S.members = S.members.filter((m) => m.id !== d.user_id); renderMembers(); }
  },
  MEMBER_UPDATE(d) {
    if (d.server_id !== S.server?.id) return;
    const m = memberById(d.user_id);
    if (m) m.role_ids = d.role_ids;
    renderMembers();
    renderMessages();
    if (d.user_id === S.me.id) { renderChannels(); renderChatChrome(); }
  },
  ROLES_UPDATE(d) {
    if (d.server_id !== S.server?.id) return;
    S.roles = d.roles;
    renderMembers();
    renderMessages();
    renderChannels();
    renderChatChrome();
    if ($("#modal").open && S.redrawRoles && document.querySelector(".roles-wrap")) S.redrawRoles();
  },
  USER_UPDATE(u) {
    if (u.id === S.me.id) { Object.assign(S.me, u); renderMe(); }
    refreshUserEverywhere(u);
    renderMembers();
    renderMessages();
    renderChannels();
    if (S.view === "home" && !S.channel) renderFriends();
  },
  PRESENCE_UPDATE(d) {
    if (d.status === "offline") S.presence.delete(d.user_id);
    else S.presence.set(d.user_id, d.status);
    renderMembers();
    if (S.view === "home") { renderChannels(); if (!S.channel) renderFriends(); }
  },
  TYPING_START(d) {
    S.typing.set(d.user_id, { ...d, until: Date.now() + 6000 });
    renderTyping();
  },
  RELATIONSHIP_UPDATE(d) {
    const existing = S.relationships.find((r) => r.user.id === d.user.id);
    if (d.type === "incoming" && existing?.type !== "incoming") toast(`${dn(d.user)} ส่งคำขอเป็นเพื่อนถึงคุณ`);
    if (d.type === "friend" && existing?.type === "outgoing") toast(`${dn(d.user)} ตอบรับคำขอเป็นเพื่อนแล้ว 🎉`);
    if (existing) Object.assign(existing, d); else S.relationships.unshift(d);
    if (d.status && d.status !== "offline") S.presence.set(d.user.id, d.status);
    renderServers();
    if (S.view === "home") { renderChannels(); if (!S.channel) renderFriends(); }
  },
  RELATIONSHIP_REMOVE(d) {
    S.relationships = S.relationships.filter((r) => r.user.id !== d.user_id);
    renderServers();
    if (S.view === "home") { renderChannels(); if (!S.channel) renderFriends(); }
  },
};

document.addEventListener("visibilitychange", () => {
  if (!document.hidden && S.channel) {
    S.mentionChannels.delete(S.channel.id);
    S.dmUnread.delete(S.channel.id);
    updateTitle();
    renderServers();
    renderChannels();
  }
});

start();
