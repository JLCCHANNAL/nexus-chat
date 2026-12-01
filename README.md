<p align="center">
  <img src="docs/logo-wordmark.svg" alt="JLC Nexus Cord" width="520">
</p>

<p align="center">
  <b>JLC Nexus Cord</b> — <b>แอปแชทคอมมิวนิตี้แบบเรียลไทม์ ที่ตั้งเซิร์ฟเวอร์เองได้ เขียนด้วย Rust</b><br>
  A self-hosted, realtime community chat app — Rust backend, zero-build web client.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-axum%20%2B%20tokio-orange?logo=rust">
  <img alt="PostgreSQL" src="https://img.shields.io/badge/DB-PostgreSQL-336791?logo=postgresql">
  <img alt="WebSocket" src="https://img.shields.io/badge/realtime-WebSocket-3fb6ff">
  <img alt="License" src="https://img.shields.io/badge/license-MIT-7c5cff">
</p>

<p align="center">
  <a href="https://jlc-nexus-cord.onrender.com"><b>🌐 ลองใช้งานจริง: jlc-nexus-cord.onrender.com</b></a>
</p>

<p align="center">
  <img src="docs/screenshots/chat.jpg" alt="หน้าแชทของ JLC Nexus Cord" width="820">
</p>

---

## ✨ ฟีเจอร์

**บัญชีและการเข้าสู่ระบบ**
- สมัครด้วยชื่อผู้ใช้ หรืออีเมล + รหัสผ่าน (เข้ารหัสด้วย Argon2)
- เข้าสู่ระบบด้วย **Google** และ **GitHub** (OAuth 2.0 พร้อมกันการปลอมคำขอด้วย state + cookie)
- **โหมดผู้เยี่ยมชม** เข้าใช้ได้ทันทีโดยไม่ต้องสมัคร แล้วค่อยบันทึกบัญชีหรือผูกกับ Google/GitHub ภายหลัง
- โปรไฟล์: รูปโปรไฟล์ ชื่อที่แสดง คำอธิบายตัวเอง และสถานะข้อความ
- สถานะ: ออนไลน์ / ไม่อยู่ / ห้ามรบกวน (ปิดแจ้งเตือน) / ซ่อนตัว
- **ล็อกอินค้างไว้**: ปิดเบราว์เซอร์แล้วกลับมาก็ยังอยู่ในระบบ session ต่ออายุเองทุกครั้งที่เข้าใช้ และหมดอายุเมื่อไม่ได้เข้าใช้เกิน 7 วัน

**แชท**
- ข้อความเรียลไทม์ผ่าน WebSocket พร้อมสถานะ "กำลังพิมพ์..."
- แก้ไข ลบ ตอบกลับ รีแอคชันด้วยอีโมจิ และปักหมุดข้อความ
- แนบไฟล์และรูปได้ (ลากวาง หรือวางจากคลิปบอร์ด)
- จัดรูปแบบข้อความ: `**หนา**` `*เอียง*` `~~ขีดฆ่า~~` `` `โค้ด` `` บล็อกโค้ด และลิงก์
- @แท็กชื่อ พร้อมไฮไลต์ ตัวเลขแจ้งเตือน และแจ้งเตือนบนเดสก์ท็อป
- ค้นหาข้อความทั้งเซิร์ฟเวอร์ หรือในแชทส่วนตัว

**เซิร์ฟเวอร์และคอมมิวนิตี้**
- สร้างเซิร์ฟเวอร์ ตั้งไอคอน และเชิญเพื่อนด้วยโค้ดเชิญ (สร้างโค้ดใหม่ได้)
- หมวดหมู่ห้อง (พับเก็บได้) และหัวข้อของแต่ละห้อง
- **ยศและสิทธิ์**: ยศมีสี ลำดับชั้น และสิทธิ์ 10 แบบ เช่น จัดการห้อง จัดการข้อความ เตะ แบน
- กฎลำดับยศ: จัดการได้เฉพาะคนหรือยศที่ต่ำกว่าตัวเอง และให้สิทธิ์ที่ตัวเองไม่มีไม่ได้
- เตะ แบน (พร้อมเหตุผล) ยกเลิกแบน และออกจากเซิร์ฟเวอร์

**ห้องเสียงและวิดีโอ** 🔊
- ห้องเสียงแบบกดแล้วเข้าได้ทันที ใช้ WebRTC ส่งเสียงตรงระหว่างผู้ใช้ด้วย Opus คุณภาพสูง พร้อมตัดเสียงรบกวนและเสียงสะท้อน
- ตัวชี้คนกำลังพูด รายชื่อคนในห้องใต้ชื่อห้อง ปิดไมค์ ปิดเสียงทั้งหมด และปรับเสียงรายคน
- **เปิดกล้อง** และ **แชร์หน้าจอ** (มีป้าย LIVE) คลิกช่องเพื่อขยายเต็มจอ
- เสียงแจ้งตอนมีคนเข้าหรือออก ห้องละสูงสุด 8 คน และตั้งค่าเซิร์ฟเวอร์ TURN เพิ่มได้

**เพื่อนและข้อความส่วนตัว**
- ส่งคำขอเป็นเพื่อน ตอบรับ ปฏิเสธ ลบเพื่อน และบล็อก
- ข้อความส่วนตัว (DM) กับเพื่อน หรือคนที่อยู่เซิร์ฟเวอร์เดียวกัน คนที่ถูกบล็อกจะส่งหาไม่ได้

<table>
  <tr>
    <td><img src="docs/screenshots/login.jpg" alt="หน้าเข้าสู่ระบบ"></td>
    <td><img src="docs/screenshots/friends.jpg" alt="หน้าเพื่อน"></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/profile.jpg" alt="การ์ดโปรไฟล์และยศ"></td>
    <td><img src="docs/screenshots/roles.jpg" alt="ตั้งค่ายศและสิทธิ์"></td>
  </tr>
</table>

## 🚀 เริ่มใช้งาน

ต้องมี [Rust](https://rustup.rs) (stable) และฐานข้อมูล PostgreSQL ใช้ [Neon](https://neon.tech) แบบฟรีได้ ไม่ต้องใช้บัตร
ส่วนบน Windows ต้องมี Visual Studio Build Tools (C++) ด้วย

```bash
git clone https://github.com/JLCCHANNAL/nexus-chat.git
cd nexus-chat
cp .env.example .env      # ใส่ connection string ของ Postgres ใน DATABASE_URL
cargo run --release
```

แล้วเปิด <http://localhost:3000> ระบบจะสร้างตารางในฐานข้อมูลให้เองตอนรันครั้งแรก ไฟล์ที่อัปโหลดก็เก็บในฐานข้อมูลด้วย ตัวเซิร์ฟเวอร์จึงไม่ต้องเก็บไฟล์ไว้ในเครื่อง

> **Windows:** ใช้ `.\run.ps1` ได้เลย สคริปต์นี้แยกไฟล์ build ออกไปไว้ที่ `%LOCALAPPDATA%\nexus-target` เพื่อเลี่ยงปัญหาไฟล์ถูกล็อก

### 🌐 นำขึ้นเว็บจริง (ฟรี)

- **เปิดจากเครื่องตัวเองทันที:** `.\start-public.ps1` จะได้ลิงก์ `https://….trycloudflare.com` ผ่าน Cloudflare Tunnel โดยไม่ต้องสมัครอะไร
- **ออนไลน์ถาวรฟรี (ไม่ต้องใช้บัตร):** ใช้ [Render](https://render.com) คู่กับ [Neon](https://neon.tech) ผ่านไฟล์ [`render.yaml`](render.yaml) ที่เตรียมไว้แล้ว
- **เซิร์ฟเวอร์ของตัวเอง:** ใช้ Docker + Caddy (HTTPS อัตโนมัติ) เช่น บน Oracle Cloud Always Free

ดูขั้นตอนทั้งหมดใน **[DEPLOY.md](DEPLOY.md)**

### ตั้งค่าเข้าสู่ระบบด้วย Google / GitHub (ไม่บังคับ)

1. คัดลอก `.env.example` เป็น `.env`
2. **Google:** สร้าง OAuth Client ID (ประเภท Web application) ที่ [Google Cloud Console](https://console.cloud.google.com/apis/credentials)
   แล้วเพิ่ม Authorized redirect URI เป็น `http://localhost:3000/auth/google/callback`
3. **GitHub:** สร้าง OAuth App ที่ [GitHub Developer settings](https://github.com/settings/developers)
   แล้วตั้ง Authorization callback URL เป็น `http://localhost:3000/auth/github/callback`
4. ใส่ Client ID และ Secret ลงใน `.env` แล้วรีสตาร์ทเซิร์ฟเวอร์ ปุ่มเข้าสู่ระบบจะใช้งานได้ทันที

ถ้านำขึ้นเซิร์ฟเวอร์จริง ให้ตั้ง `PUBLIC_URL` เป็นโดเมนจริง (เช่น `https://chat.example.com`) และแก้ redirect URI ให้ตรงกัน

## 🏗️ สถาปัตยกรรม

```
Browser (HTML/CSS/JS ล้วน)
   │  REST  /api/*          ──►  axum handlers  ──►  PostgreSQL (sqlx)
   │  WebSocket  /ws        ◄──  broadcast bus (tokio) — ส่งเฉพาะคนที่ควรเห็น
   │  OAuth  /auth/*        ──►  Google / GitHub
   └  Files  /files/{id}    ──►  PostgreSQL (BYTEA)
```

| ไฟล์ | หน้าที่ |
|---|---|
| [`src/main.rs`](src/main.rs) | อ่านค่าตั้งค่า เริ่มเซิร์ฟเวอร์ และกำหนด route |
| [`src/db.rs`](src/db.rs) | สร้างตารางและอัปเกรดฐานข้อมูลเดิมอัตโนมัติ |
| [`src/users.rs`](src/users.rs) | สมัคร เข้าสู่ระบบ ผู้เยี่ยมชม โปรไฟล์ สถานะ และเพื่อน |
| [`src/oauth.rs`](src/oauth.rs) | เข้าสู่ระบบด้วย Google / GitHub และผูกบัญชี |
| [`src/servers.rs`](src/servers.rs) | เซิร์ฟเวอร์ ห้อง หมวดหมู่ ยศ สมาชิก และการแบน |
| [`src/perms.rs`](src/perms.rs) | คำนวณสิทธิ์จากยศ (bit flags) และลำดับชั้น |
| [`src/messages.rs`](src/messages.rs) | ข้อความ รีแอคชัน ปักหมุด ค้นหา และไฟล์แนบ |
| [`src/dms.rs`](src/dms.rs) | ข้อความส่วนตัว |
| [`src/gateway.rs`](src/gateway.rs) | WebSocket gateway และสถานะออนไลน์ |
| [`src/voice.rs`](src/voice.rs) | ห้องเสียง: สมาชิกในห้อง และส่งต่อสัญญาณ WebRTC |
| [`src/ratelimit.rs`](src/ratelimit.rs) | จำกัดจำนวนคำขอต่อ IP |
| [`Dockerfile`](Dockerfile), [`deploy/`](deploy/) | Docker และ Caddy สำหรับเซิร์ฟเวอร์จริง |
| [`static/`](static/) | หน้าเว็บ ไม่ต้อง build |

### ความปลอดภัย
- รหัสผ่านเข้ารหัสด้วย Argon2 และยืนยันตัวตนด้วย JWT
- เซิร์ฟเวอร์ตรวจสิทธิ์ทุกคำขอ (หน้าเว็บแค่ซ่อนปุ่มเพื่อความสะดวก)
- ข้อความแสดงแบบ escape ก่อนจัดรูปแบบ จึงกัน XSS ได้
- ไฟล์ที่ไม่ใช่รูปภาพจะถูกบังคับให้ดาวน์โหลด (`Content-Disposition: attachment` + `nosniff`)
- OAuth ใช้ state ที่เซ็นแล้วคู่กับ cookie แบบ HttpOnly และไม่รวมบัญชีอัตโนมัติจากอีเมลที่ยังไม่ยืนยัน
- จำกัดจำนวนคำขอต่อ IP (เช่น ล็อกอินได้ 10 ครั้งต่อนาที) กันการเดารหัสผ่านและสแปม
- ส่ง header `X-Frame-Options: DENY` และ `Referrer-Policy`

## 📡 API (ย่อ)

<details>
<summary>ดูรายการ endpoint</summary>

```
POST /api/auth/register | /api/auth/login | /api/auth/guest | /api/auth/refresh      GET /api/auth/providers
GET|PATCH /api/me        POST /api/me/claim        GET /api/users/{id}
GET|POST /api/relationships     PUT|DELETE /api/relationships/{id}     POST /api/relationships/{id}/block

GET|POST /api/servers    POST /api/servers/join    PATCH|DELETE /api/servers/{id}    POST /api/servers/{id}/invite
GET|POST /api/servers/{id}/channels    PATCH|DELETE /api/channels/{id}
GET|POST /api/servers/{id}/categories  PATCH|DELETE /api/categories/{id}
GET|POST /api/servers/{id}/roles       PATCH|DELETE /api/roles/{id}     POST /api/roles/{id}/move
GET /api/servers/{id}/members          DELETE /api/servers/{id}/members/{user|@me}
PUT|DELETE /api/servers/{id}/members/{user}/roles/{role}
GET /api/servers/{id}/bans             PUT|DELETE /api/servers/{id}/bans/{user}

GET|POST /api/channels/{id}/messages   PATCH|DELETE /api/messages/{id}
PUT|DELETE /api/messages/{id}/reactions/{emoji}    PUT|DELETE /api/messages/{id}/pin
GET /api/channels/{id}/pins            GET /api/search?q=&server_id=|channel_id=
POST /api/uploads                      GET /files/{id}
GET|POST /api/dms

WS /ws?token=…   events: READY, MESSAGE_*, REACTION_*, CHANNEL_*, CATEGORY_*, SERVER_*,
                 MEMBER_*, ROLES_UPDATE, USER_UPDATE, PRESENCE_UPDATE, TYPING_START, RELATIONSHIP_*
```
</details>

## 🗺️ แผนต่อไป
- [x] ห้องเสียงและวิดีโอ (WebRTC)
- [ ] ห้องเสียงขนาดใหญ่ผ่าน SFU (LiveKit)
- [ ] ยืนยันอีเมลและรีเซ็ตรหัสผ่าน
- [ ] สิทธิ์รายห้อง (channel overrides)
- [ ] แอปเดสก์ท็อปด้วย Tauri

## 📄 License

[MIT](LICENSE) © 2026 JLCCHANNAL
