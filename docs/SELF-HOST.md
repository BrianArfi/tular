# Self-host Tular

Tular itu satu binary Rust dan satu file SQLite. Gak butuh Postgres, Redis, atau antrean terpisah.

## Syarat

- Docker (dan Docker Compose kalau mau pakai compose), atau toolchain Rust stable kalau mau build sendiri.
- Satu proses server per file database. Jangan jalankan dua instance di satu file SQLite.
- Domain dengan HTTPS di depan (Caddy atau Nginx) kalau dipakai publik.

## Satu perintah (Docker)

```bash
docker run -d --name tular -p 8080:8080 -v tular-data:/data ghcr.io/brianarfi/tular:latest
```

Selesai. Gak perlu file konfigurasi dan gak perlu bikin kunci: di mode `selfhost`, kalau `TULAR_SECRET_KEY` kosong, server bikin kunci acak sendiri saat start pertama dan menyimpannya di `/data/secret.key` (izin 0600, satu folder dengan database). Start berikutnya kunci itu dipakai lagi. Log cuma menyebut lokasi file, gak pernah isinya.

Image ini multi-arch (amd64 dan arm64), jadi jalan juga di Raspberry Pi 4/5 dan di host Apple Silicon. Docker memilih arsitektur yang pas otomatis.

Login pertama: tanpa SMTP, link login dicetak di log. Buka `http://localhost:8080/login`, isi email lo, lalu:

```bash
docker logs tular
```

Cari baris email berisi link `/auth/verify?t=...` dan buka link itu. Cara lain, tanpa lewat form:

```bash
docker exec tular tular admin create-account --email lo@mail.com --name Lo --plan selfhost
docker exec tular tular admin login-link --email lo@mail.com
```

Habis masuk, buka menu **Sambungin agent**, tekan **Bikin kunci agent**, lalu tempel ke AI lo. Ganti `tular.brianarfi.com` di link atau prompt dengan domain lo.

Perintah `docker run` di atas membuka port 8080 ke semua interface. Buat akses publik, pakai compose di bawah (hanya loopback) dan taruh Caddy di depan.

Cek: `curl http://localhost:8080/healthz` harus membalas `{"ok":true,...}`. Docker juga menjalankan `tular healthcheck` otomatis.

## Docker Compose

```bash
git clone https://github.com/BrianArfi/tular
cd tular
docker compose up -d
docker logs tular
```

`docker-compose.yml` memakai image `ghcr.io/brianarfi/tular:latest`, volume bernama `tular-data` di `/data`, dan port `127.0.0.1:8080:8080`. File env itu opsional: kalau ada, dibaca lewat `env_file`. Buat ngatur `TULAR_BASE_URL`, SMTP, dan lainnya, salin dulu contohnya:

```bash
cp .env.example .env     # lalu edit; semua variabel dijelaskan di dalamnya
docker compose up -d
```

Mau build dari sumber alih-alih tarik image? Di `docker-compose.yml`, aktifkan baris `build: .` dan `image: tular:local` (hapus tanda komentarnya, dan matikan baris `image: ghcr.io/...`), lalu `docker compose up -d --build`.

`TULAR_BIND` dan `TULAR_DATABASE` sudah diatur oleh image (`0.0.0.0:8080` dan `/data/tular.db`), jangan diubah di Docker. Image jalan sebagai user non-root (uid 65532) dan volume sudah punya pemilik yang benar, jadi gak perlu `chown`.

### Kalau paket GHCR masih private

Repo ini publik, jadi paket biasanya ikut publik lewat label `org.opencontainers.image.source`. Kalau `docker pull` minta login (`denied`), buka https://github.com/users/BrianArfi/packages/container/tular/settings, turun ke bagian "Danger Zone", pilih "Change visibility", lalu jadikan Public. Cukup sekali. Cara lain: `docker login ghcr.io` dengan token yang punya scope `read:packages`.

## Build dari sumber

```bash
cargo build --release -p tular-server
./target/release/tular serve
```

Di mode `selfhost` kunci dibuat otomatis di `secret.key` di folder database (default `./data/`). Mau kunci sendiri: `TULAR_SECRET_KEY="$(./target/release/tular gen-secret)" ./target/release/tular serve`.

Simpan kuncinya di tempat aman. **Kalau hilang, data terenkripsi (rekening affiliate, secret webhook) gak bisa dibuka lagi.**

## Konfigurasi (environment)

| Variabel | Default | Arti |
|---|---|---|
| `TULAR_BIND` | `127.0.0.1:8080` (Docker: `0.0.0.0:8080`) | alamat dengar |
| `TULAR_BASE_URL` | `http://localhost:8080` | URL publik, dipakai di link dan email |
| `TULAR_DATABASE` | `./data/tular.db` (Docker: `/data/tular.db`) | lokasi file SQLite |
| `TULAR_SECRET_KEY` | selfhost: dibuat otomatis di `secret.key` di folder database. hosted: wajib | kunci master, base64 32 byte (`tular gen-secret`) |
| `TULAR_MODE` | `selfhost` | `selfhost` (tanpa batas) atau `hosted` (batas per paket) |
| `TULAR_BRANDING` | `true` | tampilkan "Powered by Tular"; matikan dengan `false` |
| `TULAR_SMTP_URL` | kosong | mis. `smtps://user:pass@host:465`; kosong = email hanya dicetak di log |
| `TULAR_MAIL_FROM` | `Tular <noreply@localhost>` | pengirim email |
| `TULAR_ADMIN_EMAILS` | kosong | daftar email (koma) yang jadi admin |
| `TULAR_UPGRADE_WA` | kosong | nomor WA tujuan tombol upgrade |
| `TULAR_CONTACT` | kosong | kontak yang tampil di halaman Privacy dan Terms |
| `TULAR_TRUST_PROXY` | `false` | `true` kalau di belakang proxy (pakai `X-Forwarded-For`) |
| `TULAR_HOLD_MINUTES` | `15` | lama slot dikunci saat checkout |
| `TULAR_EMAIL_DAILY_CAP` | kosong | batas email per hari UTC (semua situs) yang dikirim worker: email terima kasih dan pengingat. Kosong = tanpa batas. Lewat batas, job dilewati dengan alasan `daily_cap`. Email login tidak dihitung. |
| `TULAR_DEMO_SITE` | kosong | slug situs untuk demo live di `/demo`. Diisi = `/demo` jalan tanpa tempel key dan `POST /demo/checkout` aktif |
| `TULAR_DEMO_PK` | kosong | public key (`tular_pk_...`) situs demo itu |
| `TULAR_DEMO_PROMO` | kosong | ID promo (`prm_...`) buat penghitung slot di `/demo` |
| `RUST_LOG` | `info` | level log |

Tanpa `TULAR_SMTP_URL`, link login dan email muncul di log server (`docker logs tular`). Cukup buat login pertama dan tes lokal. Buat produksi, isi SMTP.

Soal email: satu alamat maksimal 3 email login per 15 menit (sisanya tidak dikirim, tampilannya tetap "cek email"). Alamat dengan domain `.invalid`, `.test`, `.example`, `.localhost`, `example.com`, `example.org`, dan `example.net` gak pernah dikirimi email terima kasih atau pengingat.

## Demo live di /demo (opsional)

Tanpa konfigurasi, `/demo` adalah halaman statis tempat pengunjung menempel public key sendiri. Biar demo langsung jalan:

1. Buat situs demo (nama `demo` jadi slug `demo`), tambah produk dengan SKU `kelas-ai` harga 499000 (opsional), aktifkan program referral, dan bikin satu promo "X orang pertama".
2. Ambil public key situs itu (menu Key dan widget, atau `tular admin create-key --kind pk --site demo`) dan ID promonya.
3. Isi `TULAR_DEMO_SITE`, `TULAR_DEMO_PK`, `TULAR_DEMO_PROMO` di file env, lalu `docker compose up -d`.

Sekarang `/demo` sudah terisi, dan form belinya memanggil `POST /demo/checkout`: server mencatat satu pembelian contoh (email `buyer-xxxx@demo.invalid`, gak ada email yang dikirim), memakai slot promo, lalu mengarahkan ke kartu ajak teman. Pembeli berikutnya yang datang lewat link ajak pembeli sebelumnya menghasilkan komisi lapis 1 buat si pengajak, jadi seluruh alurnya bisa dicoba tanpa setup tambahan.

## Di belakang Caddy (HTTPS)

Pakai compose di atas (port hanya di loopback). Contoh `Caddyfile`; sertifikat HTTPS diurus Caddy otomatis:

```
tular.contoh.com {
  reverse_proxy 127.0.0.1:8080
}
```

Lalu set `TULAR_BASE_URL=https://tular.contoh.com` dan `TULAR_TRUST_PROXY=true` di file env, dan `docker compose up -d` lagi. Caddy meneruskan header `Host` apa adanya, dan itu yang dibutuhkan MCP.

## Backup

```bash
docker exec tular tular backup --out /data/backup.db
docker cp tular:/data/backup.db ./tular-$(date +%F).db
docker cp tular:/data/secret.key ./tular-secret.key
```

`backup` memakai `VACUUM INTO`, aman dijalankan saat server hidup, dan menolak menimpa file yang sudah ada (pakai nama baru tiap kali, mis. `/data/backup-2026-12-07.db`). Simpan juga `secret.key` (atau `TULAR_SECRET_KEY` kalau lo set lewat env): tanpa kunci itu data terenkripsi gak bisa dibuka.

## Update

```bash
docker pull ghcr.io/brianarfi/tular:latest
docker rm -f tular
docker run -d --name tular -p 8080:8080 -v tular-data:/data ghcr.io/brianarfi/tular:latest
```

Dengan compose: `docker compose pull && docker compose up -d`. Data ada di volume, jadi aman. Migrasi database jalan otomatis saat `serve` mulai. Bikin backup dulu sebelum update besar. Image juga punya tag `sha-<commit>` dan tag versi (mis. `1.2.3`) buat rilis, kalau lo mau mengunci versi.

## Lisensi

Server: AGPL-3.0. Widget dan contoh kode: MIT. Kalau lo cuma jalanin sendiri atau pakai layanan hosted, lo gak perlu mikirin lisensi. AGPL baru berlaku kalau lo jalanin server yang udah lo ubah buat dipakai orang lain: perubahannya wajib dibuka.
