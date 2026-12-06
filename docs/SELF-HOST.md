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
cp .env.example .env                         # file konfigurasi, diisi di langkah berikutnya
docker compose run --rm tular gen-secret     # cetak kunci master baru (build image pertama makan beberapa menit)
# buka file .env: tempel hasilnya ke TULAR_SECRET_KEY, lalu sesuaikan TULAR_BASE_URL
docker compose up -d --build
```

Isi file `.env` dibaca `docker compose` lewat `env_file`. Semua variabel ada di `.env.example` lengkap dengan penjelasan. `TULAR_BIND` dan `TULAR_DATABASE` sudah diatur oleh image (`0.0.0.0:8080` dan `/data/tular.db`), jangan diubah di Docker.

Port 8080 hanya dibuka ke `127.0.0.1`. Buat akses publik, taruh Caddy atau Nginx di depan (lihat bawah). Data (SQLite) ada di volume Docker `tular-data` yang di-mount ke `/data`. Image jalan sebagai user non-root (uid 65532) dan volume sudah punya pemilik yang benar, jadi gak perlu `chown`.

Cek: `curl http://localhost:8080/healthz` harus membalas `{"ok":true,...}`. Docker juga menjalankan `tular healthcheck` otomatis.

Buat akun pertama dan link login:

```bash
docker compose exec tular tular admin create-account --email lo@mail.com --name Lo --plan selfhost
docker compose exec tular tular admin login-link --email lo@mail.com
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
| `TULAR_EMAIL_DAILY_CAP` | kosong | batas email per hari UTC (semua situs) yang dikirim worker: email terima kasih dan pengingat. Kosong = tanpa batas. Lewat batas, job dilewati dengan alasan `daily_cap`. Email login tidak dihitung. |
| `TULAR_DEMO_SITE` | kosong | slug situs untuk demo live di `/demo`. Diisi = `/demo` jalan tanpa tempel key dan `POST /demo/checkout` aktif |
| `TULAR_DEMO_PK` | kosong | public key (`tular_pk_...`) situs demo itu |
| `TULAR_DEMO_PROMO` | kosong | ID promo (`prm_...`) buat penghitung slot di `/demo` |
| `RUST_LOG` | `info` | level log |

Tanpa `TULAR_SMTP_URL`, link login dan email muncul di log server. Cukup buat tes lokal. Buat produksi, isi SMTP.

Soal email: satu alamat maksimal 3 email login per 15 menit (sisanya tidak dikirim, tampilannya tetap "cek email"). Alamat dengan domain `.invalid`, `.test`, `.example`, `.localhost`, `example.com`, `example.org`, dan `example.net` gak pernah dikirimi email terima kasih atau pengingat.

## Demo live di /demo (opsional)

Tanpa konfigurasi, `/demo` adalah halaman statis tempat pengunjung menempel public key sendiri. Biar demo langsung jalan:

1. Buat situs demo (nama `demo` jadi slug `demo`), tambah produk dengan SKU `kelas-ai` harga 499000 (opsional), aktifkan program referral, dan bikin satu promo "X orang pertama".
2. Ambil public key situs itu (halaman Integrasi atau `tular admin create-key --kind pk --site demo`) dan ID promonya.
3. Isi `TULAR_DEMO_SITE`, `TULAR_DEMO_PK`, `TULAR_DEMO_PROMO` di file `.env`, lalu `docker compose up -d`.

Sekarang `/demo` sudah terisi, dan form belinya memanggil `POST /demo/checkout`: server mencatat satu pembelian contoh (email `buyer-xxxx@demo.invalid`, gak ada email yang dikirim), memakai slot promo, lalu mengarahkan ke kartu ajak teman. Pembeli berikutnya yang datang lewat link ajak pembeli sebelumnya menghasilkan komisi lapis 1 buat si pengajak, jadi seluruh alurnya bisa dicoba tanpa setup tambahan.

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
