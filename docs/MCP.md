# Tular MCP

Tular punya server MCP (Model Context Protocol) bawaan. Dengan itu AI apa aja yang bisa MCP (Claude, ChatGPT, Claude Code, Cursor, VS Code, dan lainnya) bisa bikin promo, kode, dan program referral, mencatat order, dan baca statistik, semuanya lewat chat.

Alamat server: `https://tular.brianarfi.com/mcp` (Streamable HTTP, stateless). Kalau self-host, ganti dengan `https://domain-lo/mcp`.

## Autentikasi

Kirim header `Authorization: Bearer <key>`:

- `tular_ak_...` (key akun): bisa kelola semua situs di akun lo. Wajib isi parameter `site` di tiap tool.
- `tular_sk_...` (key rahasia situs): terkunci ke satu situs.

Kunci akun dibikin di panel, menu **Sambungin agent** (satu tombol, langsung muncul setelah daftar). Perlakukan seperti password. Jangan masukkan ke repo.

## Pasang

### AI apa aja (prompt siap tempel)

Di menu **Sambungin agent** ada prompt siap tempel berisi URL, header, link connector, dan panduan REST. Tempel ke chat AI mana pun, AI-nya yang nyambung sendiri.

### Link connector

App AI yang punya menu tambah connector custom cuma nerima satu URL tanpa header. Pakai link connector, isinya kunci lo:

```
https://tular.brianarfi.com/mcp/k/tular_ak_...
```

1. Buka pengaturan di app AI lo, cari menu Connector, MCP, atau Tools.
2. Pilih tambah connector custom. Isi nama: Tular.
3. Tempel link di atas di kolom URL. Kalau ditanya soal login atau autentikasi, pilih tanpa autentikasi.

Contoh: Claude (Settings, Connectors, Add custom connector).

Link ini sama dengan kunci. Kalau bocor, cabut kuncinya di panel dan bikin baru.

### Editor kode

Buat yang ngoding pakai AI di editor. Pilih yang sesuai, sekali pasang.

#### Claude Code

```bash
claude mcp add --transport http tular https://tular.brianarfi.com/mcp \
  --header "Authorization: Bearer tular_ak_..."
```

#### Cursor

`.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "tular": {
      "url": "https://tular.brianarfi.com/mcp",
      "headers": { "Authorization": "Bearer tular_ak_..." }
    }
  }
}
```

#### VS Code

`.vscode/mcp.json`:

```json
{
  "servers": {
    "tular": {
      "type": "http",
      "url": "https://tular.brianarfi.com/mcp",
      "headers": { "Authorization": "Bearer tular_ak_..." }
    }
  }
}
```

## Aturan satuan

- Uang: bilangan bulat rupiah (Rp199.000 = `199000`).
- Persen: basis poin. `1000` = 10%, `10000` = 100%.
- Waktu: RFC 3339, misalnya `2026-12-31T23:59:00+07:00`.

## Daftar tool

| Tool | Fungsi |
|---|---|
| `whoami` | akun, paket, batas, dan pemakaian |
| `list_sites`, `create_site`, `update_site` | kelola situs |
| `create_api_key` | bikin key `pk` atau `sk` untuk satu situs |
| `list_products`, `upsert_product` | katalog produk (sku, nama, harga) |
| `list_promos`, `create_promo`, `update_promo`, `promo_stats` | promo otomatis dan promo kode, slot, jadwal |
| `create_codes`, `list_codes` | kode promo, termasuk kode massal (paket Pro ke atas) |
| `quote` | hitung harga akhir tanpa ngunci slot |
| `get_program`, `update_program` | aturan referral: komisi 2 lapis, diskon pembeli, masa tahan, bentuk link (`link_mode`) |
| `list_affiliates`, `create_affiliate`, `update_affiliate` | kelola affiliate |
| `record_conversion`, `refund_conversion`, `list_conversions` | catat, refund, dan lihat order |
| `list_payouts`, `mark_payout_paid`, `reject_payout` | pencairan komisi |
| `list_templates`, `update_template`, `preview_template` | pesan custom (ajakan, pengingat, dan lain-lain) |
| `get_stats` | ringkasan penjualan, klik, komisi |
| `list_webhooks`, `create_webhook`, `delete_webhook` | webhook keluar ke server lo |

Resource: `tular://docs/integration` (panduan integrasi, isinya sama dengan `/llms-full.txt`).
Prompt: `launch_promo` (argumen: product, normal_price, early_bird_price, early_bird_slots, community_code, community_discount_percent) menghasilkan daftar langkah peluncuran promo.

## Contoh perintah

1. "Bikinin promo 50 orang pertama buat Kelas AI Rp499.000, harga jadi Rp199.000, plus kode KOMUNITAS10 diskon 10% yang bisa ditumpuk."
2. "Pasang referral 2 lapis: komisi 20% buat yang ngajak, 5% buat yang ngajak orang yang ngajak. Pembeli otomatis dapat link sendiri."
3. "Sisa berapa slot promo, siapa affiliate teratas bulan ini, dan komisi mana yang sudah boleh dicairkan?"

## Keamanan

- Aksi yang mengubah data tercatat di log audit dengan pelaku `mcp:<id key>`.
- Tool pencairan hanya mencatat status. Tular gak memindahkan uang.
- Cabut key yang bocor dari panel. Key langsung berhenti berlaku.

English version: [/en/docs/mcp](/en/docs/mcp).
