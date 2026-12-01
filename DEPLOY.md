# การนำ JLC Nexus Cord ขึ้นเว็บจริงแบบฟรี

## ⭐ วิธีที่แนะนำ: Render + Neon (ฟรี ไม่ต้องใช้บัตร)

1. **ฐานข้อมูล:** สมัคร <https://neon.tech> (ใช้บัญชี GitHub ได้) แล้วสร้างโปรเจกต์ใน region **AWS Asia Pacific (Singapore)**
   กด **Connect** ปิด *Connection pooling* แล้วคัดลอก connection string
2. **เว็บ:** สมัคร <https://render.com> (ใช้บัญชี GitHub ได้) แล้วกด **New → Blueprint** เลือก repo นี้
   Render จะอ่านไฟล์ [`render.yaml`](render.yaml) ให้เอง จากนั้นวาง connection string ในช่อง `DATABASE_URL` แล้วกด Deploy
3. รอ build ประมาณ 10 นาที จะได้ลิงก์ถาวร เช่น `https://jlc-nexus-cord.onrender.com`

ข้อจำกัดของแพ็กเกจฟรี:
- เว็บจะหลับถ้าไม่มีคนใช้ 15 นาที คนแรกที่เข้ามาหลังจากนั้นต้องรอประมาณ 1 นาที
- ฐานข้อมูล Neon ฟรีมีพื้นที่ประมาณ 0.5–1 GB ซึ่งรวมไฟล์ที่อัปโหลดด้วย

---

## วิธีอื่น

มี 2 วิธี เลือกตามการใช้งาน

| | วิธี A: เปิดจากเครื่องตัวเอง | วิธี B: Oracle Cloud Always Free |
|---|---|---|
| ค่าใช้จ่าย | ฟรี | ฟรีตลอด (ต้องใช้บัตรยืนยันตัวตนตอนสมัคร แต่ไม่ถูกเก็บเงิน) |
| ต้องสมัครอะไร | ไม่ต้อง | บัญชี Oracle Cloud และโดเมนฟรีจาก DuckDNS |
| ออนไลน์ | เฉพาะตอนเปิดคอม | 24 ชั่วโมง |
| ลิงก์ | สุ่มใหม่ทุกครั้ง (`*.trycloudflare.com`) | ถาวร เช่น `https://jlcnexus.duckdns.org` |
| HTTPS | ✅ | ✅ (Caddy ขอใบรับรองให้อัตโนมัติ) |

---

## วิธี A: เปิดจากเครื่องตัวเองผ่าน Cloudflare Tunnel

```powershell
.\start-public.ps1
```

สคริปต์จะ build และเปิดเซิร์ฟเวอร์ ติดตั้ง `cloudflared` ให้ถ้ายังไม่มี แล้วแสดงลิงก์ `https://….trycloudflare.com`
ส่งลิงก์นี้ให้เพื่อนได้เลย ถ้าปิดหน้าต่างนี้ เว็บจะออฟไลน์

> ลิงก์จะเปลี่ยนทุกครั้งที่รันใหม่ ถ้าอยากได้ลิงก์ถาวรจากเครื่องตัวเอง ต้องมีโดเมนที่อยู่บน Cloudflare แล้วใช้ named tunnel
> ([คู่มือ Cloudflare](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/))

---

## วิธี B: Oracle Cloud Always Free (ออนไลน์ 24 ชม. ฟรีตลอด)

Oracle แจกเครื่อง Ampere A1 (ARM) ฟรีตลอดชีพ สเปกรวมสูงสุด 4 CPU / 24 GB RAM ซึ่งเหลือเฟือสำหรับแอปนี้

### 1. สมัครและสร้างเครื่อง
1. สมัครที่ <https://www.oracle.com/cloud/free/> และเลือก Home Region ที่ใกล้ไทย เช่น **Singapore**
   (ต้องใส่บัตรเพื่อยืนยันตัวตน แต่ทรัพยากรแบบ Always Free ไม่เสียเงิน)
2. ไปที่ **Compute → Instances → Create instance**
   - Image: **Ubuntu 24.04**
   - Shape: **Ampere → VM.Standard.A1.Flex** (1–2 OCPU, 6–12 GB ก็พอ)
   - ดาวน์โหลด SSH key เก็บไว้
3. ไปที่ **Networking → Virtual Cloud Network → Security List** แล้วเพิ่ม Ingress rule ให้เปิดพอร์ต **80** และ **443** (TCP, source `0.0.0.0/0`)

### 2. โดเมนฟรีจาก DuckDNS
1. เข้า <https://www.duckdns.org> แล้วล็อกอิน
2. สร้างชื่อ เช่น `jlcnexus` แล้วใส่ Public IP ของเครื่อง Oracle จะได้โดเมน `jlcnexus.duckdns.org`

### 3. ติดตั้งบนเซิร์ฟเวอร์
```bash
ssh -i <ไฟล์-key> ubuntu@<PUBLIC_IP>

# Docker
curl -fsSL https://get.docker.com | sudo sh
sudo usermod -aG docker $USER && newgrp docker

# เปิดไฟร์วอลล์ในเครื่อง (Ubuntu บน Oracle บล็อกไว้ตั้งแต่แรก)
sudo iptables -I INPUT 6 -m state --state NEW -p tcp --dport 80 -j ACCEPT
sudo iptables -I INPUT 6 -m state --state NEW -p tcp --dport 443 -j ACCEPT
sudo netfilter-persistent save

# โค้ด
git clone https://github.com/JLCCHANNAL/nexus-chat.git
cd nexus-chat
cp .env.example .env
nano .env        # ตั้ง DOMAIN=jlcnexus.duckdns.org และ PUBLIC_URL=https://jlcnexus.duckdns.org

cd deploy
docker compose up -d --build
```

ครั้งแรกจะใช้เวลา build ประมาณ 5–10 นาที จากนั้นเปิด `https://jlcnexus.duckdns.org` ได้เลย
ข้อมูล (ฐานข้อมูล ไฟล์ที่อัปโหลด และคีย์) เก็บอยู่ใน Docker volume `nexus-data` จึงไม่หายตอนอัปเดต

### อัปเดตเวอร์ชันใหม่
```bash
cd ~/nexus-chat && git pull && cd deploy && docker compose up -d --build
```

### สำรองข้อมูล
```bash
docker run --rm -v deploy_nexus-data:/data -v $PWD:/backup alpine tar czf /backup/nexus-backup.tgz -C /data .
```

---

## ใช้ล็อกอิน Google / GitHub บนเว็บจริง
ตั้ง `PUBLIC_URL` ให้ตรงกับโดเมนจริง แล้วเพิ่ม redirect URI ในหน้าตั้งค่าของ Google / GitHub เป็น
`https://<โดเมน>/auth/google/callback` และ `https://<โดเมน>/auth/github/callback`
(ใช้ไม่ได้กับลิงก์ trycloudflare แบบสุ่ม เพราะลิงก์เปลี่ยนทุกครั้ง)
