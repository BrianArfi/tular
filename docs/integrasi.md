# Panduan integrasi Tular

Panduan ini buat lo yang udah punya website (dibikin manual atau pakai AI) dan mau nambahin promo "X orang pertama", kode promo, dan referral 2 lapis. Pasang promo lewat agent cuma beberapa menit, nyambungin checkout situs lo sekitar 15 menit.

Gambaran besarnya:

1. Browser pembeli: widget Tular (pakai kunci publik `tular_pk_...`).
2. Server lo: panggil Tular saat checkout dan setelah bayar (pakai kunci rahasia `tular_sk_...`).
3. AI lo: ngatur promo lewat MCP (pakai kunci akun `tular_ak_...`).

Tular gak ngurus pembayaran. Lo tetap pakai payment gateway yang sama, Tular cuma ngitung harga dan nyatet order.

## 1. Daftar

Buka `https://tular.brianarfi.com/login`, tulis email, lalu klik link yang dikirim ke email lo. Gak ada password. Setelah masuk, lo langsung sampai di halaman Sambungin agent. Gak ada form lain.

Kalau lo self-host, lihat [SELF-HOST](https://github.com/BrianArfi/tular/blob/main/docs/SELF-HOST.md).

## 2. Ambil key

Kunci akun (`tular_ak_`) buat AI ada di menu **Sambungin agent**, satu tombol. Key situs ada di panel situs lo, menu **Key dan widget**. Ada tiga jenis key:

| Key | Awalan | Dipakai di | Boleh di browser? |
|---|---|---|---|
| Publik | `tular_pk_` | widget di halaman web | Boleh |
| Rahasia | `tular_sk_` | server lo (checkout, webhook) | **Jangan pernah** |
| Akun | `tular_ak_` | AI lewat MCP, semua situs di akun | **Jangan pernah** |

Key cuma muncul sekali saat dibuat. Simpan di environment variable server lo, bukan di kode. Kalau bocor, cabut di panel dan bikin yang baru.

## 3. Sambungin agent lo

Di menu **Sambungin agent**, tekan **Bikin kunci agent**, lalu tempel ke AI apa aja: prompt siap tempel (jalan di AI apa aja), link connector (app AI yang punya menu tambah connector custom), atau konfigurasi editor (Claude Code, Cursor, VS Code). Detailnya ada di [panduan MCP](/docs/mcp). Agent lo juga bisa bikin situs dan key situs sendiri. Setelah tersambung, coba bilang:

> Bikinin promo 50 orang pertama buat produk "Kelas AI untuk Pemula" Rp499.000, harga jadi Rp199.000. Tambah kode KOMUNITAS10 diskon 10% yang bisa ditumpuk. Pasang referral 2 lapis, komisi 20% dan 5%.

## 4. Pasang widget

Taruh satu baris ini di halaman penjualan lo:

```html
<script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>
```

Widget ini otomatis:

- nyimpan kode referral dari `?ref=` di link (localStorage dan cookie `tular_ref`) selama masa atribusi;
- ngitung klik referral;
- ngasih tau Tular kalau dia kepasang di halaman tujuan. Sejak itu link affiliate pakai domain lo sendiri, contohnya `https://situslo.com/?ref=KODE`.

Bentuk link diatur di menu **Program**, bagian **Alamat link referral** (`link_mode` di API):

- `auto` (bawaan): domain lo begitu widget kebaca di halaman tujuan, sebelum itu lewat `tular.brianarfi.com/r/...`;
- `direct`: selalu domain lo. Tanpa widget, situs lo harus nyimpen kode dari `?ref=` sendiri, dan jumlah klik gak kehitung;
- `tular`: selalu lewat Tular.

Link `/r/...` yang udah kesebar tetap jalan di semua pilihan.

Lalu tempel elemen yang lo butuhin:

```html
<!-- sisa slot promo -->
<p><span data-tular-slots="prm_..." data-format="Sisa {remaining} dari {total}"></span></p>

<!-- kotak kode promo; harga dihitung server Tular -->
<div data-tular-code-box data-subtotal="499000" data-sku="kelas-ai"></div>
```

Di JavaScript, ada `window.Tular`:

```js
const kode = Tular.getRef();                 // kode referral dari link, kalau ada
const q = await Tular.quote({ subtotal: 499000, code: "KOMUNITAS10" });
console.log(q.total, q.formatted_total, q.discounts);
```

Kirim `ref` dan kode promo yang dipakai pembeli ke server lo waktu checkout. Server lo yang nerusin ke Tular.

## 5. Hitung harga saat checkout (dari server)

Panggil `POST /v1/quote` dari **server** lo dengan key rahasia. Pakai `reserve: true` supaya slot promo dikunci selama pembeli bayar (15 menit), dan `checkout_ref` berisi ID order lo supaya panggilan berulang gak makan slot dua kali.

```js
// Node / Bun / Deno, pseudo-code
const res = await fetch("https://tular.brianarfi.com/v1/quote", {
  method: "POST",
  headers: {
    Authorization: `Bearer ${process.env.TULAR_SK}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({
    items: [{ sku: "kelas-ai", name: "Kelas AI untuk Pemula", unit_price: 499000, qty: 1 }],
    code: body.promoCode,          // dari kotak kode pembeli, boleh kosong
    ref: body.ref,                 // dari Tular.getRef(), boleh kosong
    customer: { email: body.email, name: body.name },
    checkout_ref: order.id,
    reserve: true,
  }),
});
const quote = await res.json();
// quote.total = harga akhir (rupiah, bilangan bulat)
// quote.quote_id = simpan di order lo, dipakai lagi setelah bayar
```

Buat invoice di payment gateway dengan jumlah `quote.total`. Jangan pakai harga dari browser.

Cuma mau lihat hitungannya tanpa ngunci slot? Buang `reserve`. Itu aman dipanggil dari widget pakai key publik.

## 6. Catat order setelah bayar sukses

Waktu payment gateway ngabarin pembayaran sukses lewat webhook, **verifikasi dulu tanda tangan webhook-nya** sesuai dokumentasi gateway, baru panggil `POST /v1/conversions`. `order_id` dipakai sebagai kunci, jadi kalau webhook dikirim dua kali, Tular gak akan nyatet dua kali.

### Midtrans

```js
// POST /webhooks/midtrans, pseudo-code
const n = await req.json();
// 1. verifikasi signature_key sesuai dokumentasi Midtrans
if (!(n.transaction_status === "settlement" || n.transaction_status === "capture")) return ok();
const order = await db.orders.get(n.order_id);

await fetch("https://tular.brianarfi.com/v1/conversions", {
  method: "POST",
  headers: { Authorization: `Bearer ${process.env.TULAR_SK}`, "Content-Type": "application/json" },
  body: JSON.stringify({
    order_id: n.order_id,
    quote_id: order.tularQuoteId,
    amount_paid: Math.round(Number(n.gross_amount)),   // "199000.00" jadi 199000
    customer: { email: order.email, name: order.name },
    product_name: order.productName,
  }),
});
```

### Xendit

```js
// POST /webhooks/xendit, pseudo-code
// 1. cek header x-callback-token sama dengan token webhook lo
const n = await req.json();
if (n.status !== "PAID") return ok();
const order = await db.orders.getByExternalId(n.external_id);

await fetch("https://tular.brianarfi.com/v1/conversions", {
  method: "POST",
  headers: { Authorization: `Bearer ${process.env.TULAR_SK}`, "Content-Type": "application/json" },
  body: JSON.stringify({
    order_id: n.external_id,
    quote_id: order.tularQuoteId,
    amount_paid: n.paid_amount ?? n.amount,
    customer: { email: order.email, name: order.name },
  }),
});
```

### Mayar

```js
// POST /webhooks/mayar, pseudo-code
// Nama field di payload Mayar bisa beda per jenis transaksi, cek dokumentasi Mayar dan webhook asli lo.
const n = await req.json();
// 1. verifikasi webhook sesuai dokumentasi Mayar
// 2. pastikan statusnya pembayaran sukses
const order = await db.orders.getByGatewayId(n.data.id);

await fetch("https://tular.brianarfi.com/v1/conversions", {
  method: "POST",
  headers: { Authorization: `Bearer ${process.env.TULAR_SK}`, "Content-Type": "application/json" },
  body: JSON.stringify({
    order_id: order.id,
    quote_id: order.tularQuoteId,
    amount_paid: order.totalPaid,
    customer: { email: order.email, name: order.name },
  }),
});
```

Responsnya berisi `share_kit` dan `share_token` kalau pembeli otomatis didaftarkan jadi affiliate. Simpan `share_token` di order lo, dipakai di langkah berikutnya.

Kalau lo gak pakai `quote_id` (misalnya pembayaran di luar checkout lo), kirim `code` dan `ref` langsung. Tular bakal ngevalidasi dan makai slot promonya.

## 7. Munculin kartu ajak teman

Di halaman terima kasih, munculin kartu share pakai token tadi:

```html
<script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>
<div data-tular-share data-token="ISI_SHARE_TOKEN_DARI_ORDER"></div>
```

Pembeli bakal lihat pesan siap kirim dan tombol WhatsApp, Telegram, X, dan Salin. Contoh lengkapnya ada di `/demo` dan `/demo/thank-you`.

## 8. Catat order manual

Gak punya backend? Ada dua cara:

- **Panel**: menu **Order**, isi form order manual (nomor order, jumlah, email pembeli, kode atau ref kalau ada).
- **AI lewat MCP**: bilang "catat order INV-102, Rp199.000, atas nama Budi, email budi@example.com, pakai kode KOMUNITAS10". AI yang manggil `record_conversion`.

## 9. Tes sebelum live

Cek hitungan tanpa ngunci slot:

```bash
curl -s https://tular.brianarfi.com/v1/quote \
  -H "Authorization: Bearer tular_pk_..." \
  -H "Content-Type: application/json" \
  -d '{"subtotal": 499000, "code": "KOMUNITAS10"}'
```

Lalu catat satu order percobaan (nomor order `TEST-1`), cek muncul di panel, dan refund dari panel kalau udah.

## 10. Kalau ada masalah

| Gejala | Penyebab biasa |
|---|---|
| 401 `unauthorized` | key salah, udah dicabut, atau kurang `Bearer ` di depan |
| 403 `reserve_requires_secret_key` | `reserve: true` dipanggil dari browser; pindahin ke server |
| 402 `limit_exceeded` | batas paket tercapai (situs, promo aktif); upgrade atau arsipin promo lama |
| Slot gak berkurang | `reserve` belum dipakai, atau order belum dicatat lewat `/v1/conversions` |
| Komisi gak muncul | order gak punya `ref` atau kode affiliate, atau program belum aktif |
| Widget gak muncul | cek konsol browser; `data-key` kosong, atau asal situs belum masuk daftar origin yang diizinkan di Pengaturan |

Referensi lengkap endpoint: [/docs/api](/docs/api). Buat AI agent: [/llms-full.txt](/llms-full.txt).

English version: [/en/docs](/en/docs).
