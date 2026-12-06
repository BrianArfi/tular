# Self-host Tular

Tular itu satu binary Rust dan satu file SQLite. Gak butuh Postgres, Redis, atau antrean terpisah.

## Syarat

- Docker dan Docker Compose, atau toolchain Rust stable kalau mau build sendiri.
- Satu proses server per file database. Jangan jalankan dua instance di satu file SQLite.
- Domain dengan HTTPS di depan (Caddy atau Nginx) kalau dipakai publik.

## Cara cepat: Docker Compose

```bash
git clone https://github.com/BrianArfi/tular
cd tular
cargo run -p tular-server -- gen-secret      # cetak kunci master baru
cp .env.example .env                         # lalu isi TULAR_SECRET_KEY dan TULAR_BASE_URL
docker compose up -d
```

Cek: `curl http://localhost:8080/healthz` harus membalas `{"ok":true,...}`.

Buat akun pertama dan link login:

```bash
docker compose exec tular tular admin create-account --email lo@example.com --name Lo --plan selfhost
docker compose exec tular tular admin login-link --email lo@example.com
```

## Build dari sumber

```bash
cargo build --release -p tular-server
TULAR_SECRET_KEY="$(./target/release/tular gen-secret)" ./target/release/tular serve
```

Simpan `TULAR_SECRET_KEY` di tempat aman. **Kalau hilang, data terenkripsi (rekening affiliate, secret webhook) gak bisa dibuka lagi.**

## Konfigurasi (environment)

| Variabel | Default | Arti |
|---|---|---|
| `TULAR_BIND` | `127.0.0.1:8080` | alamat dengar |
| `TULAR_BASE_URL` | `http://localhost:8080` | URL publik, dipakai di link dan email |
| `TULAR_DATABASE` | `./data/tular.db` | lokasi file SQLite |
| `TULAR_SECRET_KEY` | wajib | kunci master, base64 32 byte (`tular gen-secret`) |
| `TULAR_MODE` | `selfhost` | `selfhost` (tanpa batas) atau `hosted` (batas per paket) |
| `TULAR_BRANDING` | `true` | tampilkan "Powered by Tular"; matikan dengan `false` |
| `TULAR_SMTP_URL` | kosong | mis. `smtps://user:pass@host:465`; kosong = email hanya dicetak di log |
| `TULAR_MAIL_FROM` | `Tular <noreply@localhost>` | pengirim email |
| `TULAR_ADMIN_EMAILS` | kosong | daftar email (koma) yang jadi admin |
| `TULAR_UPGRADE_WA` | kosong | nomor WA tujuan tombol upgrade |
| `TULAR_CONTACT` | kosong | kontak yang tampil di halaman Privacy dan Terms |
| `TULAR_TRUST_PROXY` | `false` | `true` kalau di belakang proxy (pakai `X-Forwarded-For`) |
| `TULAR_HOLD_MINUTES` | `15` | lama slot dikunci saat checkout |
| `RUST_LOG` | `info` | level log |

Tanpa `TULAR_SMTP_URL`, link login dan email muncul di log server. Cukup buat tes lokal. Buat produksi, isi SMTP.

## Di belakang Caddy

```
tular.contoh.com {
  reverse_proxy 127.0.0.1:8080
}
```

Lalu set `TULAR_BASE_URL=https://tular.contoh.com` dan `TULAR_TRUST_PROXY=true`.

## Backup

```bash
tular backup --out /backup/tular-$(date +%F).db
```

Perintah ini memakai `VACUUM INTO`, aman dijalankan saat server hidup. Backup juga `TULAR_SECRET_KEY`-nya.

## Update

Tarik versi baru, build ulang atau `docker compose pull && docker compose up -d`. Migrasi database jalan otomatis saat `serve` mulai.

## Lisensi

Server: AGPL-3.0. Kalau lo mengubah Tular dan menawarkannya sebagai layanan lewat jaringan, lo wajib membuka kode perubahan itu. Widget dan contoh kode: MIT.
