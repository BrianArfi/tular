# Tular REST API

Base URL: `https://tular.brianarfi.com` (hosted) or your own `TULAR_BASE_URL`.
The machine-readable spec is at `/openapi.json`, the interactive reference at `/docs/api`.
The remote MCP server at `/mcp` exposes the same operations, see `docs/MCP.md`.

## Conventions

- **Auth:** `Authorization: Bearer <key>`.
  - `tular_pk_...` public key. Safe in a browser. Can read config, quote (preview only), read slot counters, track clicks and read a share kit.
  - `tular_sk_...` secret key, bound to one site. Server side only. Everything for that site.
  - `tular_ak_...` account key. Account level calls (`/v1/me`, sites, keys) and every site call; pick the site with the `X-Tular-Site: <slug|id>` header or `?site=`.
- **Money** is an integer in minor units. IDR has no decimals, so `199000` means Rp199.000. Never send floats.
- **Percent** values are basis points: `1000` = 10%, `10000` = 100%.
- **Time** is an RFC 3339 string (`2026-12-31T23:59:59Z`).
- **Errors:** `{"error":{"code":"snake_case","message":"English text","field":null}}`.

| Status | Meaning |
|---|---|
| 400 | Validation (`code` says which rule, `field` which input). Also `invalid_json`, `invalid_query`, `invalid_path`, `site_required` |
| 401 | Missing, invalid or revoked key |
| 402 | Plan limit reached (`limit_exceeded`) |
| 403 | Wrong key kind (`secret_key_required`, `account_key_required`, `reserve_requires_secret_key`), or a browser rule (`origin_not_allowed`, `secret_key_in_browser`) |
| 404 | Unknown id, or it belongs to another site |
| 409 | Conflict (duplicate email, order already refunded, quote already committed) |
| 429 | Rate limited, see `Retry-After` |
| 500 | `internal error`, details only in server logs |

- **Lists** return `{"data":[...],"next_cursor":null}`. Query: `limit` (default 50, max 200) and `cursor` (pass the previous `next_cursor` back). Cursors are opaque.
- **Bodies** are JSON, at most 64 KB.
- **Rate limits** per client IP: browser (pk) endpoints and `/r/*` 120/min, `/v1/signup` and `/login` 10/min, secret endpoints and `/mcp` 600/min.

## Browser endpoints (pk, CORS)

These endpoints send CORS headers. A preflight (`OPTIONS`) carries no key, so it answers for any origin; the real request is then checked against the site's `allowed_origins` (empty list = any origin). An origin that is not allowed gets `403 origin_not_allowed` without CORS headers. A secret or account key used with an `Origin` header (a browser) is refused with `403 secret_key_in_browser`. Secret endpoints send no CORS headers at all.

| Method | Path | Notes |
|---|---|---|
| GET | `/v1/config` | Site name, currency, `cookie_days`, `attribution`, `branding`, public program bits (buyer discount). `?page=` (sent by `w.js`) reports the page the widget runs on; when it is the landing page, `link_mode: auto` switches affiliate links to the site's own domain |
| POST | `/v1/quote` | Price an order. `reserve: true` needs sk/ak (pk gets 403 `reserve_requires_secret_key`) |
| GET | `/v1/promos/{id}/slots` | Live counter: `slots_total`, `slots_used`, `slots_held`, `remaining` |
| POST | `/v1/track/click` | `{"ref":"CODE","referer":"..."}` -> 204. Unknown codes are ignored silently |
| GET | `/v1/share-kit?token=` | Share message and WhatsApp / Telegram / X links for an affiliate share token |

### Quote

```http
POST /v1/quote
{"items":[{"sku":"kelas-ai","qty":1}],"code":"KOMUNITAS","ref":"ANDI7K2",
 "customer":{"email":"budi@example.com"},"checkout_ref":"cart-123","reserve":true}
```

Items with a known `sku` use the stored product price (server-trusted); other items need `unit_price`. Without items pass `subtotal`. The result lists `lines`, applied `discounts` (`auto`, `code`, `referral`), `rejected` codes with a reason, `total`, `slots` and, when reserved, `quote_id` and `expires_at` (hold is `TULAR_HOLD_MINUTES`, default 15). Re-quoting the same `checkout_ref` replaces the hold and never takes a second slot.

## Secret endpoints (sk / ak)

| Method | Path | Notes |
|---|---|---|
| GET POST | `/v1/products` | POST is an upsert by `sku` |
| PATCH DELETE | `/v1/products/{id}` | PATCH: `name`, `price`, `active` |
| GET POST | `/v1/promos` | `?status=active\|paused\|archived` |
| GET PATCH | `/v1/promos/{id}` | PATCH also changes `status` (pause, resume, archive) |
| GET | `/v1/promos/{id}/stats` | Uses, discount given, revenue, slots |
| GET POST | `/v1/codes` | `?promo_id=&kind=promo\|affiliate`. POST: one `code` or bulk `count` + `prefix` (paid plans) |
| PATCH | `/v1/codes/{id}` | `{"status":"active\|disabled"}` |
| GET PUT | `/v1/program` | GET is 404 `program_not_configured` until the first PUT. PUT is an upsert |
| GET POST | `/v1/affiliates` | `?status=&q=`. POST returns `portal_url` (secret, shown once) and the share kit |
| GET PATCH | `/v1/affiliates/{id}` | PATCH: `name`, `status`, `l1_value_override`, `l2_value_override` |
| POST | `/v1/affiliates/{id}/rotate-portal-link` | Old link stops working |
| GET | `/v1/affiliates/{id}/referrals` | Buyer names are masked |
| GET POST | `/v1/conversions` | `?status=&affiliate_id=`. POST is idempotent on `order_id` |
| GET | `/v1/conversions/{id}` | |
| POST | `/v1/conversions/{id}/refund` | Reverses commissions, releases promo slots. Twice = 409 |
| GET | `/v1/commissions` | `?status=&affiliate_id=&conversion_id=` |
| GET | `/v1/payouts` | `?status=requested\|paid\|rejected`, includes the payout destination |
| POST | `/v1/payouts/{id}/mark-paid`, `/reject` | Optional `{"note":"..."}` |
| GET | `/v1/templates` | The five message templates |
| PUT DELETE | `/v1/templates/{kind}` | DELETE resets to the default and returns it |
| POST | `/v1/templates/{kind}/preview` | Optional body with unsaved edits |
| GET POST | `/v1/webhooks` | POST returns the `whsec_...` secret |
| DELETE | `/v1/webhooks/{id}` | |
| GET | `/v1/stats?from=&to=` | RFC 3339 or `YYYY-MM-DD`; default last 30 days |
| DELETE | `/v1/customers/{id}` | Anonymizes (email, phone cleared, name "Dihapus"); sales rows stay |
| GET | `/v1/me` | Account, effective plan, limits, usage, visible sites (ak or sk) |

### Recording a conversion (idempotent)

```http
POST /v1/conversions
{"order_id":"INV-1001","amount_paid":199000,"quote_id":"quo_...","code":"ANDI7K2",
 "customer":{"email":"budi@example.com","name":"Budi"},"product_name":"Kelas AI"}
```

A new order answers `201` with `"created": true`. Sending the same `order_id` again answers `200` with `"created": false` and the stored conversion, with no new commissions or side effects. Check `warnings` (`self_referral`, `over_limit`, `promo_slots_full`, `order_id_replayed_with_different_payload`, ...). Orders over the monthly plan limit are still recorded, flagged `over_limit`.

## Account endpoints (ak)

| Method | Path | Notes |
|---|---|---|
| GET POST | `/v1/sites` | POST: `{"name","url","slug?","currency?","timezone?"}` |
| PATCH | `/v1/sites/{id}` | `name`, `url`, `allowed_origins`, `branding` (false needs a paid plan), `timezone` |
| GET POST | `/v1/sites/{id}/keys` | POST `{"kind":"pk\|sk","name":"..."}` returns the raw key once in `raw` |
| DELETE | `/v1/keys/{id}` | Revoke |

`{id}` for sites accepts the slug or the id.

## Signup (no key)

`POST /v1/signup` with `{"email","name?","wa?"}` answers `202` and emails a magic link. The answer is the same whether or not the address already has an account (no enumeration); `name` and `wa` only fill a profile that is still empty. Limited to 10 per minute per IP, and at most 3 login emails per address per 15 minutes (extra requests still answer 202 but send nothing).

## Webhooks

Deliveries are `POST` with a JSON body `{"id":"evt_...","type":"conversion.created","created_at":...,"data":{...}}` and headers `Tular-Event` and `Tular-Signature: t=<unix>,v1=<hex>` where `v1 = hex(hmac_sha256(secret, "<t>.<raw body>"))`. Reject signatures older than a few minutes. Events: `conversion.created`, `conversion.refunded`, `affiliate.created`, `commission.approved`, `payout.paid`, `reminder.due`. Non-2xx is retried with backoff (up to 8 attempts). On the hosted server the URL must be https and resolve to a public address.

## OpenAPI and docs UI

- `GET /openapi.json` is generated from the code (utoipa), every request and response type is a registered schema.
- `GET /docs/api` is the Scalar reference. Scalar ships as one HTML file with inline script and style, so this route alone sends a relaxed `Content-Security-Policy` (`script-src` and `style-src` add `'unsafe-inline'`, `img-src` and `font-src` add `data:`). Every other page keeps the strict CSP. The page holds no cookies and no user content.
