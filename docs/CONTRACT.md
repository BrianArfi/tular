# Tular build contract (v1)

This file is the single source of truth for every builder. If code and this file disagree, this file wins unless the deviation is written into the "Deviations" section at the bottom (with reason) by the agent that made it.

Tular = promo + referral engine, agent-first. Hosted at `https://tular.brianarfi.com`, self-hostable, AGPL-3.0 (server), MIT (widget + examples).

---

## 0. Ground rules for every builder

- Language: Rust stable (1.97 is installed), edition 2024. No Python. No Node in the build (Node only exists for the motion-lint tool).
- **Never set `CARGO_TARGET_DIR`, `--target-dir`, or a `.cargo/config.toml` target-dir.** The machine already routes builds to one shared target dir; a guard blocks overrides.
- Repo: `C:\Users\Brian\repos\tular`. Scratch/downloads: `E:\scratch\tular\`.
- Only edit files you own (see section 12). If you must change a shared type, make it **additive** (new optional field, new enum variant at the end) and record it under Deviations.
- Keep the workspace compiling. Other agents build at the same time; if the failure is in a crate you do not own, wait a minute and retry, do not "fix" their code.
- Before you finish: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` clean for your crate(s), your tests green.
- No `unwrap()`/`expect()` in non-test code except on provably-infallible values (comment why).
- Money is `i64` in minor units (IDR exponent 0, so 1 = Rp1). Never use floats for money.
- Time is `i64` unix seconds UTC in DB and in Rust; RFC 3339 strings at the API edge.
- IDs: `{prefix}_{ulid lowercase}` e.g. `prm_01jf3k...`. Prefixes: `acc site key prd prm cod quo cus prg aff cnv com pay tpl whk`.
- All site-scoped SQL must filter by `site_id`. No exceptions.
- User-facing UI text is Indonesian (casual, "lo/gw" on landing and panel; neutral "kamu" in default customer-facing message templates). No em-dash or en-dash characters anywhere in user-facing text. API error messages are English.

## 1. Workspace layout

```
tular/
  Cargo.toml                 # [workspace], members crates/*, shared [workspace.dependencies], [profile.release] lto="thin", codegen-units=1, strip=true
  rust-toolchain.toml        # channel = "stable"
  LICENSE                    # AGPL-3.0 full text
  README.md, AGENTS.md, CONTRIBUTING.md, SECURITY.md
  deny.toml                  # cargo-deny: advisories + licenses (allow MIT, Apache-2.0, BSD-2/3-Clause, ISC, Zlib, Unicode-3.0, MPL-2.0, CDLA-Permissive-2.0, BSL-1.0, OpenSSL, AGPL-3.0-only for own crates)
  .github/workflows/ci.yml   # fmt --check, clippy -D warnings, test, cargo-deny (EmbarkStudios/cargo-deny-action)
  Dockerfile, docker-compose.yml, .dockerignore, .env.example     # (deploy phase)
  styles/app.css             # Tailwind v4 input
  widget/w.js                # MIT, vanilla JS widget (served at /w.js)
  widget/LICENSE             # MIT
  examples/demo-shop/        # MIT, static demo shop page used by E2E (served at /demo)
  skills/tular-integrate/SKILL.md   # Claude skill: integrate Tular into a site
  docs/CONTRACT.md, docs/API.md, docs/MCP.md, docs/SELF-HOST.md, docs/integrasi.md (ID)
  crates/
    tular-core/      # config, db, migrations, models, errors, ids, money, time, crypto, auth, accounts, sites, keys, products, limits, audit, mail, jobs queue, testing helpers
    tular-promo/     # promos, codes, pricing (quote), reservations (holds)
    tular-referral/  # program, affiliates, clicks, conversions, commissions, payouts, templates, share kit, webhooks, worker, stats
    tular-server/    # bin "tular": CLI, axum app, REST API, OpenAPI, MCP, web UI (askama), static assets
      migrations/ -> no, migrations live in tular-core/migrations
      templates/     # askama
      static/        # app.css (built, committed), htmx.min.js (vendored), fonts, images
      tests/         # integration tests
```

Dependency direction: `server -> referral -> promo -> core`. `server -> promo`, `server -> core`. Never the other way.

### Key crates (use latest compatible versions via `cargo add`; pin through Cargo.lock)
tokio (full), axum 0.8, tower, tower-http (trace, cors, compression-br, compression-gzip, set-header, timeout, limit, request-id), tower_governor, sqlx (runtime-tokio, sqlite, derive, migrate; NO compile-time `query!` macros, use `query`/`query_as` + `FromRow`), serde, serde_json, thiserror 2, anyhow, tracing, tracing-subscriber (env-filter, json), clap 4 (derive, env), ulid, jiff (serde; bundle tzdb so Windows works), sha2, hmac, aes-gcm, rand, base64, hex, askama (latest, render to String, wrap in `axum::response::Html`), rust-embed, rmcp (server + streamable HTTP server transport + macros), schemars (version required by rmcp), utoipa 5 (+ utoipa-scalar), reqwest (rustls, json; prefer the ring crypto provider if aws-lc fails to build on Windows), lettre (tokio1, rustls, smtp-transport, builder), url, tempfile (dev).

DTOs that cross the API/MCP boundary derive: `Debug, Clone, Serialize, Deserialize, utoipa::ToSchema, schemars::JsonSchema` (+ `sqlx::FromRow` for row structs where useful).

## 2. Configuration (env, read once in `tular_core::config::Config::from_env()`)

| Var | Default | Meaning |
|---|---|---|
| `TULAR_BIND` | `127.0.0.1:8080` | listen addr |
| `TULAR_BASE_URL` | `http://localhost:8080` | public base URL, used in links (`/r/...`, portal links, magic links) |
| `TULAR_DATABASE` | `./data/tular.db` | SQLite file path (parent dir created) |
| `TULAR_SECRET_KEY` | required (base64, 32 bytes) | master secret; subkeys derived via HMAC-SHA256(master, label) for: `aes` (field encryption), `visitor` (daily visitor salt), `token` (unused reserve) |
| `TULAR_MODE` | `selfhost` | `hosted` or `selfhost`. selfhost: every account behaves as plan `selfhost` (no limits) |
| `TULAR_BRANDING` | `true` | in selfhost, show "Powered by Tular" |
| `TULAR_SMTP_URL` | unset | e.g. `smtps://user:pass@host:465`; unset = LogMailer (prints mails to log) |
| `TULAR_MAIL_FROM` | `Tular <noreply@localhost>` | From header |
| `TULAR_ADMIN_EMAILS` | empty | comma list; these accounts get `is_admin` on login |
| `TULAR_UPGRADE_WA` | empty | digits, e.g. `628...`; upgrade CTA opens `https://wa.me/<n>?text=...` |
| `TULAR_UPGRADE_EMAIL` | empty | email for the upgrade CTA on English pages (`mailto:`); empty = fall back to WhatsApp (2026-12-07) |
| `TULAR_CONTACT` | empty | contact string shown in Privacy/Terms |
| `TULAR_TRUST_PROXY` | `false` | if true, client IP from `X-Forwarded-For` (behind Caddy) |
| `TULAR_HOLD_MINUTES` | `15` | quote hold duration |
| `TULAR_EMAIL_DAILY_CAP` | unset | optional integer; max emails the worker sends per UTC day across all sites; unset = no cap (2026-12-06 pre-deploy) |
| `TULAR_DEMO_SITE` | unset | slug of the site behind the live `/demo` shop; unset = static paste-a-key demo and `POST /demo/checkout` is 404 (2026-12-06 pre-deploy) |
| `TULAR_DEMO_PK` | unset | publishable key of the demo site, prefilled into `/demo` |
| `TULAR_DEMO_PROMO` | unset | promo id for the slot counter on `/demo` |
| `RUST_LOG` | `info` | tracing filter |

Missing `TULAR_SECRET_KEY` in `serve`: refuse to start with a clear message showing how to generate one (`tular gen-secret`).

## 3. Database

SQLite, WAL, `foreign_keys=ON`, `busy_timeout=5000`, `synchronous=NORMAL`.

**Two pools** (`tular_core::db::Db`): `read` (max 8 connections, read-only usage) and `write` (**max_connections = 1**). Every statement that writes goes through `db.write`; this serializes writes in-process so read-then-write transactions are safe without `BEGIN IMMEDIATE` gymnastics. Run exactly one server process per database file (documented for self-hosters).

Migrations: `crates/tular-core/migrations/0001_init.sql`, embedded with `sqlx::migrate!`. All tables `STRICT`.

```sql
CREATE TABLE accounts (
  id TEXT PRIMARY KEY,
  email TEXT NOT NULL UNIQUE COLLATE NOCASE,
  name TEXT NOT NULL DEFAULT '',
  wa TEXT NOT NULL DEFAULT '',
  plan TEXT NOT NULL DEFAULT 'free' CHECK (plan IN ('free','pro','business','selfhost')),
  is_admin INTEGER NOT NULL DEFAULT 0,
  marketing_consent INTEGER NOT NULL DEFAULT 0,
  onboarded INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  last_login_at INTEGER
) STRICT;

CREATE TABLE login_tokens (
  token_hash TEXT PRIMARY KEY,
  email TEXT NOT NULL COLLATE NOCASE,
  expires_at INTEGER NOT NULL,
  used_at INTEGER,
  created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE sessions (
  id_hash TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  csrf TEXT NOT NULL,
  expires_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE sites (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  slug TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  url TEXT NOT NULL,
  currency TEXT NOT NULL DEFAULT 'IDR',
  currency_exponent INTEGER NOT NULL DEFAULT 0,
  timezone TEXT NOT NULL DEFAULT 'Asia/Jakarta',
  allowed_origins TEXT NOT NULL DEFAULT '[]',   -- JSON array of origins; [] = any origin for pk_ endpoints
  branding INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL,
  archived_at INTEGER
) STRICT;
CREATE INDEX sites_account ON sites(account_id);

CREATE TABLE api_keys (
  id TEXT PRIMARY KEY,
  account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  site_id TEXT REFERENCES sites(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('pk','sk','ak')),
  name TEXT NOT NULL DEFAULT '',
  prefix TEXT NOT NULL,
  key_hash TEXT NOT NULL UNIQUE,
  last_used_at INTEGER,
  created_at INTEGER NOT NULL,
  revoked_at INTEGER,
  CHECK ((kind = 'ak' AND site_id IS NULL) OR (kind <> 'ak' AND site_id IS NOT NULL))
) STRICT;

CREATE TABLE products (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  sku TEXT NOT NULL,
  name TEXT NOT NULL,
  price INTEGER NOT NULL CHECK (price >= 0),
  active INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL,
  UNIQUE (site_id, sku)
) STRICT;

CREATE TABLE promos (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('auto','code')),
  discount_type TEXT NOT NULL CHECK (discount_type IN ('percent','fixed','fixed_price')),
  value INTEGER NOT NULL CHECK (value >= 0),
  max_discount INTEGER,
  min_subtotal INTEGER NOT NULL DEFAULT 0,
  starts_at INTEGER,
  ends_at INTEGER,
  slots_total INTEGER CHECK (slots_total IS NULL OR slots_total > 0),
  slots_used INTEGER NOT NULL DEFAULT 0,
  per_customer_limit INTEGER,
  product_skus TEXT NOT NULL DEFAULT '[]',
  stackable INTEGER NOT NULL DEFAULT 1,
  priority INTEGER NOT NULL DEFAULT 100,
  status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','paused','archived')),
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) STRICT;
CREATE INDEX promos_site ON promos(site_id, status);

CREATE TABLE customers (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  email TEXT COLLATE NOCASE,
  phone TEXT,
  name TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX customers_site_email ON customers(site_id, email) WHERE email IS NOT NULL;
CREATE UNIQUE INDEX customers_site_phone ON customers(site_id, phone) WHERE phone IS NOT NULL;

CREATE TABLE programs (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL UNIQUE REFERENCES sites(id) ON DELETE CASCADE,
  status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','paused')),
  l1_type TEXT NOT NULL DEFAULT 'percent' CHECK (l1_type IN ('percent','fixed')),
  l1_value INTEGER NOT NULL DEFAULT 2000,
  l2_type TEXT NOT NULL DEFAULT 'percent' CHECK (l2_type IN ('percent','fixed')),
  l2_value INTEGER NOT NULL DEFAULT 500,
  buyer_discount_type TEXT NOT NULL DEFAULT 'percent' CHECK (buyer_discount_type IN ('percent','fixed')),
  buyer_discount_value INTEGER NOT NULL DEFAULT 1000,
  buyer_discount_max INTEGER,
  buyer_discount_stackable INTEGER NOT NULL DEFAULT 1,
  hold_days INTEGER NOT NULL DEFAULT 14,
  cookie_days INTEGER NOT NULL DEFAULT 30,
  attribution TEXT NOT NULL DEFAULT 'last_click' CHECK (attribution IN ('last_click','first_click')),
  min_payout INTEGER NOT NULL DEFAULT 50000,
  auto_enroll_buyers INTEGER NOT NULL DEFAULT 1,
  open_signup INTEGER NOT NULL DEFAULT 1,
  signup_requires_approval INTEGER NOT NULL DEFAULT 0,
  landing_url TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE affiliates (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  customer_id TEXT REFERENCES customers(id) ON DELETE SET NULL,
  parent_id TEXT REFERENCES affiliates(id) ON DELETE SET NULL,
  name TEXT NOT NULL DEFAULT '',
  email TEXT COLLATE NOCASE,
  phone TEXT,
  status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('pending','active','blocked')),
  l1_value_override INTEGER,
  l2_value_override INTEGER,
  portal_token_hash TEXT NOT NULL UNIQUE,
  share_token TEXT NOT NULL UNIQUE,
  payout_details_enc TEXT,
  source TEXT NOT NULL DEFAULT 'manual' CHECK (source IN ('manual','buyer','signup','api')),
  created_at INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX affiliates_site_email ON affiliates(site_id, email) WHERE email IS NOT NULL;
CREATE UNIQUE INDEX affiliates_site_phone ON affiliates(site_id, phone) WHERE phone IS NOT NULL;
CREATE INDEX affiliates_parent ON affiliates(parent_id);

CREATE TABLE codes (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  code TEXT NOT NULL COLLATE NOCASE,
  kind TEXT NOT NULL CHECK (kind IN ('promo','affiliate')),
  promo_id TEXT REFERENCES promos(id) ON DELETE CASCADE,
  affiliate_id TEXT REFERENCES affiliates(id) ON DELETE CASCADE,
  max_uses INTEGER,
  uses INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'active' CHECK (status IN ('active','disabled')),
  created_at INTEGER NOT NULL,
  UNIQUE (site_id, code),
  CHECK ((kind = 'promo' AND promo_id IS NOT NULL AND affiliate_id IS NULL) OR (kind = 'affiliate' AND affiliate_id IS NOT NULL AND promo_id IS NULL))
) STRICT;

CREATE TABLE clicks (
  id INTEGER PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  affiliate_id TEXT NOT NULL REFERENCES affiliates(id) ON DELETE CASCADE,
  ts INTEGER NOT NULL,
  visitor_hash TEXT NOT NULL,
  source TEXT NOT NULL CHECK (source IN ('redirect','widget')),
  referer TEXT
) STRICT;
CREATE INDEX clicks_aff_ts ON clicks(affiliate_id, ts);
CREATE INDEX clicks_site_ts ON clicks(site_id, ts);

CREATE TABLE quotes (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  checkout_ref TEXT,
  customer_key TEXT,
  affiliate_id TEXT REFERENCES affiliates(id) ON DELETE SET NULL,
  code_id TEXT REFERENCES codes(id) ON DELETE SET NULL,
  input_json TEXT NOT NULL,
  result_json TEXT NOT NULL,
  subtotal INTEGER NOT NULL,
  total INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('held','committed','expired','released')),
  expires_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE (site_id, checkout_ref)
) STRICT;
CREATE INDEX quotes_status ON quotes(status, expires_at);

CREATE TABLE quote_promos (
  quote_id TEXT NOT NULL REFERENCES quotes(id) ON DELETE CASCADE,
  promo_id TEXT NOT NULL REFERENCES promos(id) ON DELETE CASCADE,
  amount INTEGER NOT NULL,
  PRIMARY KEY (quote_id, promo_id)
) STRICT;
CREATE INDEX quote_promos_promo ON quote_promos(promo_id);

CREATE TABLE conversions (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  order_id TEXT NOT NULL,
  quote_id TEXT REFERENCES quotes(id) ON DELETE SET NULL,
  customer_id TEXT REFERENCES customers(id) ON DELETE SET NULL,
  affiliate_id TEXT REFERENCES affiliates(id) ON DELETE SET NULL,
  code_id TEXT REFERENCES codes(id) ON DELETE SET NULL,
  product_name TEXT NOT NULL DEFAULT '',
  subtotal INTEGER NOT NULL DEFAULT 0,
  discount_total INTEGER NOT NULL DEFAULT 0,
  amount_paid INTEGER NOT NULL CHECK (amount_paid >= 0),
  currency TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'completed' CHECK (status IN ('completed','refunded')),
  source TEXT NOT NULL CHECK (source IN ('api','manual','mcp')),
  over_limit INTEGER NOT NULL DEFAULT 0,
  metadata TEXT NOT NULL DEFAULT '{}',
  occurred_at INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  refunded_at INTEGER,
  UNIQUE (site_id, order_id)
) STRICT;
CREATE INDEX conversions_site_ts ON conversions(site_id, occurred_at);
CREATE INDEX conversions_aff ON conversions(affiliate_id);

CREATE TABLE conversion_promos (
  conversion_id TEXT NOT NULL REFERENCES conversions(id) ON DELETE CASCADE,
  promo_id TEXT NOT NULL REFERENCES promos(id) ON DELETE CASCADE,
  amount INTEGER NOT NULL,
  PRIMARY KEY (conversion_id, promo_id)
) STRICT;

CREATE TABLE payouts (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  affiliate_id TEXT NOT NULL REFERENCES affiliates(id) ON DELETE CASCADE,
  amount INTEGER NOT NULL CHECK (amount > 0),
  destination_enc TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('requested','paid','rejected')),
  note TEXT NOT NULL DEFAULT '',
  requested_at INTEGER NOT NULL,
  decided_at INTEGER
) STRICT;

CREATE TABLE commissions (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  conversion_id TEXT REFERENCES conversions(id) ON DELETE SET NULL,
  affiliate_id TEXT NOT NULL REFERENCES affiliates(id) ON DELETE CASCADE,
  level INTEGER NOT NULL CHECK (level IN (1,2)),
  kind TEXT NOT NULL DEFAULT 'commission' CHECK (kind IN ('commission','adjustment')),
  amount INTEGER NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('pending','approved','paid','reversed')),
  approve_at INTEGER NOT NULL,
  payout_id TEXT REFERENCES payouts(id) ON DELETE SET NULL,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
) STRICT;
CREATE INDEX commissions_aff ON commissions(affiliate_id, status);
CREATE INDEX commissions_due ON commissions(status, approve_at);

CREATE TABLE message_templates (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('share','thank_you_email','reminder_email','payout_paid_email','portal_link_email')),
  subject TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL,
  enabled INTEGER NOT NULL DEFAULT 1,
  delay_hours INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL,
  UNIQUE (site_id, kind)
) STRICT;

CREATE TABLE webhooks (
  id TEXT PRIMARY KEY,
  site_id TEXT NOT NULL REFERENCES sites(id) ON DELETE CASCADE,
  url TEXT NOT NULL,
  secret_enc TEXT NOT NULL,
  events TEXT NOT NULL DEFAULT '["*"]',
  active INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE jobs (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  site_id TEXT,
  payload TEXT NOT NULL,
  run_at INTEGER NOT NULL,
  attempts INTEGER NOT NULL DEFAULT 0,
  max_attempts INTEGER NOT NULL DEFAULT 8,
  status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','done','failed','skipped')),
  last_error TEXT,
  locked_until INTEGER,
  created_at INTEGER NOT NULL,
  finished_at INTEGER
) STRICT;
CREATE INDEX jobs_due ON jobs(status, run_at);
CREATE INDEX jobs_site_kind ON jobs(site_id, kind, status, finished_at);

CREATE TABLE audit_log (
  id INTEGER PRIMARY KEY,
  account_id TEXT,
  site_id TEXT,
  actor TEXT NOT NULL,
  action TEXT NOT NULL,
  target TEXT,
  data TEXT NOT NULL DEFAULT '{}',
  ts INTEGER NOT NULL
) STRICT;
CREATE INDEX audit_site_ts ON audit_log(site_id, ts);
```

Value encodings:
- `percent` values are **basis points** (1000 = 10%, max 10000).
- `fixed` = minor units off the order (once per order, not per item).
- `fixed_price` = target **unit** price in minor units for eligible lines.
- JSON columns are TEXT holding JSON.
- Codes are stored **uppercase**; lookups uppercase the input and trim spaces.

## 4. Core types and helpers (`tular-core`)

```rust
pub mod error {
  #[derive(thiserror::Error, Debug)]
  pub enum Error {
    #[error("not found")] NotFound,
    #[error("unauthorized")] Unauthorized,
    #[error("forbidden")] Forbidden,
    #[error("{message}")] Validation { field: Option<String>, code: String, message: String },
    #[error("{0}")] Conflict(String),
    #[error("limit exceeded: {what} (max {limit})")] LimitExceeded { what: String, limit: i64 },
    #[error("rate limited")] RateLimited,
    #[error(transparent)] Internal(#[from] anyhow::Error),
  }
  pub type Result<T> = std::result::Result<T, Error>;
  // impl From<sqlx::Error> (RowNotFound -> NotFound; unique violation -> Conflict) and From<serde_json::Error> -> Internal
  pub fn invalid(field: &str, code: &str, msg: &str) -> Error;  // helper
}
pub mod ids { pub fn new_id(prefix: &str) -> String; }
pub mod time { pub fn now() -> i64; pub fn to_rfc3339(ts: i64) -> String; pub fn parse_rfc3339(s: &str) -> Result<i64>; pub fn month_start_utc(ts: i64) -> i64; pub fn day_key(ts: i64) -> String /* YYYY-MM-DD UTC */; }
pub mod money {
  pub fn bp(amount: i64, bp: i64) -> i64;            // floor(amount * bp / 10000), i128 intermediate
  pub fn fmt(amount: i64, currency: &str, exponent: u32) -> String; // IDR -> "Rp199.000"; others "USD 12.50"
  pub fn fmt_rate(kind: &str /*percent|fixed*/, value: i64, currency: &str, exponent: u32) -> String; // "10%" / "12,5%" / "Rp10.000"
}
pub mod phone { pub fn normalize(raw: &str) -> Option<String>; } // digits only; "08.." -> "628..", "+62.." -> "62..", "8.." -> "628..", reject < 8 digits
pub mod crypto {
  pub struct Secrets { /* derived subkeys */ }
  impl Secrets {
    pub fn from_master_b64(s: &str) -> Result<Self>;
    pub fn encrypt(&self, plaintext: &str) -> String;      // AES-256-GCM, base64(nonce||ct)
    pub fn decrypt(&self, enc: &str) -> Result<String>;
    pub fn visitor_hash(&self, day_key: &str, ip: &str, ua: &str) -> String; // sha256 hex of HMAC-derived daily salt + ip + ua
  }
  pub fn sha256_hex(s: &str) -> String;
  pub fn random_token(bytes: usize) -> String;    // base64url no pad
  pub fn random_code(len: usize) -> String;       // alphabet ABCDEFGHJKMNPQRSTUVWXYZ23456789
  pub fn hmac_sha256_hex(key: &[u8], msg: &[u8]) -> String;
  pub fn constant_time_eq(a: &str, b: &str) -> bool;
}
pub mod config { pub struct Config { /* fields from section 2 */ } impl Config { pub fn from_env() -> anyhow::Result<Self>; pub fn is_hosted(&self) -> bool; } }
pub mod db { pub struct Db { pub read: SqlitePool, pub write: SqlitePool } impl Db { pub async fn open(path: &str) -> anyhow::Result<Db>; pub async fn migrate(&self) -> anyhow::Result<()>; } }
```

### Models (row structs, `FromRow`, also `Serialize` where exposed)
`Account { id, email, name, wa, plan: Plan, is_admin: bool, marketing_consent: bool, onboarded: bool, created_at, last_login_at: Option<i64> }`
`Plan` enum `Free | Pro | Business | Selfhost` (serde lowercase, sqlx as TEXT).
`Site { id, account_id, slug, name, url, currency, currency_exponent: i64, timezone, allowed_origins: Vec<String> (decoded), branding: bool, created_at, archived_at }`
`ApiKeyInfo { id, account_id, site_id: Option<String>, kind: KeyKind, name, prefix, last_used_at, created_at, revoked_at }`, `KeyKind` enum `Pk | Sk | Ak`.
`Product { id, site_id, sku, name, price, active, created_at }`

### Principals and context
```rust
pub enum Principal {
  User { account: Account },                         // dashboard session
  Key { account: Account, key: ApiKeyInfo },         // any API key
}
pub enum Actor { User(String /*account_id*/), Key(String /*key_id*/), Mcp(String /*key_id*/), Affiliate(String), Admin(String), System }
impl Actor { pub fn as_str(&self) -> String } // "user:acc_..", "key:key_..", "mcp:key_..", "affiliate:aff_..", "admin:acc_..", "system"

pub struct SiteCtx { pub site: Site, pub account: Account, pub actor: Actor, pub key_kind: Option<KeyKind> }
pub struct AccountCtx { pub account: Account, pub actor: Actor }
```
Rules: `pk` keys -> SiteCtx with key_kind Pk (server enforces pk-only endpoints). `sk` keys -> SiteCtx of their site. `ak` keys -> AccountCtx; SiteCtx obtained with `sites::resolve(db, &account, site_ref)` where site_ref is slug or id and must belong to the account (else NotFound).

### Core services (all `async`, take `&Db` first)
```rust
pub mod accounts {
  pub async fn find_or_create(db, email: &str, admin_emails: &[String]) -> Result<Account>;
  pub async fn get(db, id: &str) -> Result<Account>;
  pub async fn update_profile(db, id, name: &str, wa: &str, marketing_consent: bool) -> Result<Account>; // sets onboarded=1, wa normalized via phone::normalize
  pub async fn set_plan(db, id_or_email: &str, plan: Plan) -> Result<Account>;
  pub async fn list_all(db, limit: i64, offset: i64) -> Result<Vec<AccountSummary>>; // admin: + sites count, conversions last 30d
  pub async fn export_json(db, id) -> Result<serde_json::Value>; // everything the account owns
  pub async fn delete(db, id) -> Result<()>;                     // hard delete (cascade)
  pub fn effective_plan(account: &Account, cfg: &Config) -> Plan; // selfhost mode -> Selfhost
}
pub mod auth {
  pub async fn create_login_token(db, email: &str) -> Result<String /*raw*/>;   // 15 min
  pub async fn consume_login_token(db, raw: &str, admin_emails: &[String]) -> Result<Account>; // single use
  pub async fn create_session(db, account_id) -> Result<(String /*raw*/, String /*csrf*/)>; // 30 days
  pub async fn session(db, raw: &str) -> Result<(Account, String /*csrf*/)>;
  pub async fn delete_session(db, raw: &str) -> Result<()>;
  pub async fn create_key(db, account_id, site_id: Option<&str>, kind: KeyKind, name: &str) -> Result<(ApiKeyInfo, String /*raw*/)>;
  pub async fn authenticate_key(db, raw: &str) -> Result<Principal>; // updates last_used_at at most once per minute
  pub async fn list_keys(db, account_id, site_id: Option<&str>) -> Result<Vec<ApiKeyInfo>>;
  pub async fn revoke_key(db, account_id, key_id) -> Result<()>;
}
// key format: "tular_pk_" / "tular_sk_" / "tular_ak_" + 32 random base62 chars. prefix = first 16 chars. key_hash = sha256_hex(raw).
pub mod sites {
  pub struct NewSite { pub name: String, pub url: String, pub slug: Option<String>, pub currency: Option<String>, pub timezone: Option<String> }
  pub struct SitePatch { name, url, allowed_origins: Option<Vec<String>>, branding: Option<bool>, timezone }   // all Option
  pub async fn create(db, cfg, account: &Account, input: NewSite) -> Result<Site>;  // checks limits::Sites; slug from name if absent (a-z0-9-, max 32, dedupe -2,-3); validates url is http(s)
  pub async fn list(db, account_id) -> Result<Vec<Site>>;
  pub async fn resolve(db, account: &Account, site_ref: &str) -> Result<Site>;
  pub async fn by_slug(db, slug) -> Result<Site>;  // public lookups (/r, /j)
  pub async fn update(db, cfg, ctx: &SiteCtx, patch: SitePatch) -> Result<Site>; // branding=false only allowed if plan != Free
}
pub mod products { list(db, ctx), upsert(db, ctx, ProductInput{sku,name,price,active?}) -> Product, delete(db, ctx, id) }
pub mod limits {
  pub struct Limits { pub sites: Option<i64>, pub active_promos: Option<i64>, pub conversions_per_month: Option<i64>, pub emails_per_month: Option<i64>, pub bulk_codes: bool, pub csv_export: bool, pub remove_branding: bool }
  pub fn for_plan(plan: Plan) -> Limits;
  // free: 1 site, 5 active promos, 200 conv/mo, 100 emails/mo, no bulk, no csv, no remove_branding
  // pro: 3, None, 2000, 1000, yes, yes, yes ; business: 10, None, 20000, 5000, yes, yes, yes ; selfhost: all None/yes (pricing 6 Des 2026, see Deviations)
  pub enum LimitKind { Sites, ActivePromos, ConversionsThisMonth, EmailsThisMonth, BulkCodes, CsvExport, RemoveBranding }
  pub async fn check(db, cfg, account: &Account, kind: LimitKind) -> Result<()>;   // Err(LimitExceeded) for hard limits
  pub async fn usage(db, account: &Account) -> Result<Usage>;                       // sites, active_promos, conversions_this_month, emails_this_month
  pub fn branding_on(cfg, account: &Account, site: &Site) -> bool;                 // Free => always true; else site.branding (selfhost: cfg.branding && site.branding)
}
// Conversions over the monthly limit are still recorded (never lose sales data) with over_limit=1; emails over the limit are skipped (job status 'skipped').
pub mod audit { pub async fn log(db, account_id: Option<&str>, site_id: Option<&str>, actor: &Actor, action: &str, target: Option<&str>, data: serde_json::Value) -> Result<()>; }
pub mod mail {
  pub struct Email { pub to: String, pub subject: String, pub text: String }
  #[async_trait-free: use `trait Mailer: Send + Sync { fn send(&self, e: Email) -> BoxFuture<'_, Result<()>>; }` or native async fn in trait with dyn-compatible wrapper]
  pub struct SmtpMailer; pub struct LogMailer; pub struct MemoryMailer { pub sent: Mutex<Vec<Email>> }
  pub fn from_config(cfg) -> Arc<dyn Mailer>;
}
pub mod jobs {
  pub async fn enqueue(conn: &mut SqliteConnection, kind: &str, site_id: Option<&str>, payload: serde_json::Value, run_at: i64) -> Result<i64>;
  pub async fn claim_due(db, now: i64, limit: i64) -> Result<Vec<Job>>;   // status queued & run_at<=now -> running, locked_until=now+300
  pub async fn complete(db, id) -> Result<()>;
  pub async fn skip(db, id, reason: &str) -> Result<()>;
  pub async fn fail(db, id, err: &str, now: i64) -> Result<()>;           // attempts+1; retry with backoff 30s * 2^attempts until max_attempts then 'failed'
  pub async fn requeue_stale(db, now) -> Result<u64>;                     // running with locked_until < now -> queued
}
pub mod testing { // behind `#[cfg(any(test, feature = "testing"))]`
  pub async fn test_db() -> (Db, tempfile::TempDir);
  pub fn test_config() -> Config;   // hosted mode, fixed secret
  pub async fn seed(db, plan: Plan) -> (Account, Site, SiteCtx);
}
```

## 5. Promo engine (`tular-promo`)

### DTOs (`types.rs`)
```rust
pub struct Promo { id, site_id, name, kind: PromoKind /*auto|code*/, discount_type: DiscountType /*percent|fixed|fixed_price*/, value: i64, max_discount: Option<i64>, min_subtotal: i64, starts_at: Option<String /*rfc3339*/>, ends_at: Option<String>, slots_total: Option<i64>, slots_used: i64, slots_held: i64, slots_remaining: Option<i64>, per_customer_limit: Option<i64>, product_skus: Vec<String>, stackable: bool, priority: i64, status: PromoStatus /*active|paused|archived*/, codes: Vec<String> /*first 20 promo codes*/, created_at: String, updated_at: String }
pub struct NewPromo { name, kind, discount_type, value, max_discount?, min_subtotal?, starts_at?, ends_at?, slots_total?, per_customer_limit?, product_skus?, stackable? (default true), priority? (default 100), code?: Option<String> /* for kind=code: create this code immediately */ }
pub struct PromoPatch { all fields Option<_>, status: Option<PromoStatus> }
pub struct Slots { promo_id, name, slots_total: Option<i64>, slots_used, slots_held, remaining: Option<i64>, status, ends_at: Option<String> }
pub struct PromoStats { promo_id, uses: i64, discount_total: i64, revenue: i64, slots: Slots }
pub struct Code { id, code, kind: CodeKind /*promo|affiliate*/, promo_id: Option<String>, affiliate_id: Option<String>, max_uses: Option<i64>, uses: i64, status, created_at: String }
pub struct NewCodes { promo_id: String, code: Option<String>, count: Option<i64> /*bulk, 1..=1000*/, prefix: Option<String>, max_uses: Option<i64> }

pub struct QuoteItem { sku: Option<String>, name: Option<String>, unit_price: Option<i64>, qty: Option<i64> /*default 1*/ }
pub struct CustomerInput { email: Option<String>, phone: Option<String>, name: Option<String> }
pub struct QuoteInput { items: Option<Vec<QuoteItem>>, subtotal: Option<i64>, code: Option<String>, r#ref: Option<String> /*json name "ref"*/, customer: Option<CustomerInput>, checkout_ref: Option<String>, reserve: Option<bool> }
pub enum DiscountSource { Auto, Code, Referral }
pub struct AppliedDiscount { source: DiscountSource, promo_id: Option<String>, code: Option<String>, name: String, amount: i64 }
pub struct RejectedCode { code: String, reason: RejectReason }
pub enum RejectReason { NotFound, Inactive, NotStarted, Expired, SlotsFull, MinSubtotal, PerCustomerLimit, MaxUses, SelfReferral, ScopeMismatch, NotStackable, ProgramInactive }   // serde snake_case
pub struct QuoteLine { sku: Option<String>, name: String, unit_price: i64, qty: i64, line_total: i64 }
pub struct QuoteResult { quote_id: Option<String>, expires_at: Option<String>, currency: String, lines: Vec<QuoteLine>, subtotal: i64, discounts: Vec<AppliedDiscount>, discount_total: i64, total: i64, affiliate_code: Option<String>, rejected: Vec<RejectedCode>, slots: Vec<Slots>, formatted_total: String }
pub struct CommittedQuote { quote_id: String, promo_amounts: Vec<(String /*promo_id*/, i64)>, code_id: Option<String>, affiliate_id: Option<String>, subtotal: i64, discount_total: i64, total: i64 }
pub enum QuoteMode { Preview, Reserve }
```

### Functions
```rust
pub mod promos { create(db, cfg, ctx, NewPromo) -> Promo /*checks ActivePromos limit when status active*/; get(db, ctx, id); list(db, ctx, status: Option<PromoStatus>); update(db, cfg, ctx, id, PromoPatch) -> Promo /*re-activating checks limit*/; slots(db, ctx, id) -> Slots; stats(db, ctx, id) -> PromoStats }
pub mod codes {
  create(db, cfg, ctx, NewCodes) -> Vec<Code>   // count>1 requires limits::BulkCodes; generated = PREFIX + random_code(6)
  list(db, ctx, promo_id: Option<&str>, kind: Option<CodeKind>, limit, cursor) -> Page<Code>
  set_status(db, ctx, id, CodeStatus) -> Code
  create_affiliate_code(conn: &mut SqliteConnection, site_id, affiliate_id, name_hint: &str) -> Result<Code>  // used by referral crate; UPPERCASE first name letters (A-Z, max 6) + random_code(3); retry on collision; empty name -> random_code(7)
  resolve(db_or_conn, site_id, raw_code) -> Option<ResolvedCode { code: Code, promo: Option<Promo-row>, affiliate_id: Option<String> }>
}
pub mod pricing {
  pub async fn quote(db, cfg, ctx, input: QuoteInput, mode: QuoteMode) -> Result<QuoteResult>;
  pub async fn commit_quote(conn: &mut SqliteConnection, site_id: &str, quote_id: &str, now: i64) -> Result<CommittedQuote>;
  pub async fn evaluate_for_conversion(conn: &mut SqliteConnection, ctx: &SiteCtx, code: Option<&str>, r#ref: Option<&str>, customer: Option<&CustomerInput>, subtotal: i64, now: i64) -> Result<CommittedQuote-like result without quote_id>; // manual/API conversions without quote: validates and consumes slots/uses directly
  pub async fn release_expired(db, now: i64) -> Result<u64>;   // held & expires_at<=now -> expired (worker calls every 60 s)
  pub async fn refund_release(conn, site_id, conversion_id) -> Result<()>; // slots_used -1 for each conversion_promos row, codes.uses -1
}
```

### Pricing algorithm (normative, tests must match)
1. **Lines.** For each item: if `sku` matches an active product of the site, `unit_price` = product price (server-trusted) and name = product name; else use given `unit_price` (required, >= 0) and name (default "Item"). qty default 1, 1..=1000. If no items: `subtotal` required (>= 0) and treated as one line "Order". Subtotal = sum of line totals.
2. **Customer key** = sha256_hex(lowercased email) if email else sha256_hex(normalized phone) if phone else None.
3. **Candidates**, in this order:
   a. Auto promos of the site: `kind='auto'`, `status='active'`, in window, ordered by `priority ASC, created_at ASC`.
   b. The code (if given): uppercase+trim, look up in `codes`. If kind=promo -> that promo (must be kind='code'). If kind=affiliate -> treated as the referral (overrides `ref`). Unknown -> rejected NotFound.
   c. Referral: affiliate from code (b) or else `ref` (uppercase). Requires program for site with status active, affiliate status active, and `buyer_discount_value > 0`. Self-referral (customer email/phone equals affiliate email/phone, or affiliate.customer_id is that customer) -> rejected SelfReferral and no attribution. Even when buyer discount is 0, a valid affiliate is still returned as `affiliate_code` for attribution.
4. **Eligibility per promo** (reject with reason, auto promos that fail are just skipped silently, code promos go into `rejected`): status active (Inactive), now >= starts_at (NotStarted), now < ends_at (Expired), eligible base >= min_subtotal where eligible base = sum of lines whose sku is in product_skus (or all lines when product_skus empty) (MinSubtotal; ScopeMismatch if base = 0 because no line matches), slots: `slots_total - slots_used - active_holds(excluding this checkout_ref's own quote) > 0` (SlotsFull), per_customer_limit vs count of completed conversions of this customer key with this promo (PerCustomerLimit, only checked when customer known), code max_uses vs uses (MaxUses), code status active (Inactive).
5. **Discount amount** for a promo against the running total of its eligible lines:
   - percent: `min(bp(eligible_running, value), max_discount.unwrap_or(MAX))`
   - fixed: `min(value, eligible_running)`
   - fixed_price: `sum over eligible lines of max(0, unit_price - value) * qty`, limited to eligible_running
   - referral buyer discount: same as percent/fixed with `buyer_discount_max`, applied to the whole running total.
   Discounts apply **sequentially** in candidate order; each sees the running total after previous discounts (track running total per line proportionally: simplest correct approach is to keep a per-line remaining amount and reduce lines in order; for whole-order discounts distribute proportionally with remainder to the last line). Total never below 0.
6. **Stacking.** Let A = applicable discounts in order. If every member of A is stackable (referral stackability = `buyer_discount_stackable`), apply all. Otherwise candidates = {apply all stackable members together} ∪ {each non-stackable member alone}; pick the lowest total; ties -> the earlier candidate (the all-stackable set counts as earliest). Discounts that were applicable but not chosen go to `rejected` with NotStackable **only if they came from a code** (auto ones are silent).
7. **Reserve mode** (only allowed for sk_/ak_/user, server enforces): if `checkout_ref` matches an existing `held` quote of this site, replace it (delete its quote_promos, update row). If it matches a `committed` quote -> Conflict. Insert `quotes` row (status held, expires now + hold minutes) and `quote_promos` for chosen promos. All of this inside one `db.write` transaction, slot availability computed inside that transaction. `QuoteResult.quote_id`/`expires_at` set.
   Preview mode never writes.
8. **commit_quote**: quote must belong to site; status held or expired (expired is still honored, the buyer already paid). For each quote_promos row: `slots_used += 1`, insert conversion_promos later (by referral crate), code uses += 1 if code_id is a promo code. Status -> committed. Committed again -> Conflict.
9. `active_holds(promo)` = count of quote_promos joined to quotes with status 'held' and expires_at > now.

### Required tests (`crates/tular-promo/tests/`)
- percent / percent with cap / fixed / fixed_price / min_subtotal / window not started & expired / product scope / code max_uses / per_customer_limit.
- Stacking table: early bird fixed_price Rp199.000 (from Rp499.000) + code 10% stackable + referral 5% stackable -> 199000 -> 179100 -> 170145. Same with code non-stackable -> best single vs stackable set.
- **Concurrency:** promo with 10 slots, 100 tokio tasks each `quote(Reserve)` with distinct checkout_ref and customer -> exactly 10 results contain the promo; then 10 `commit_quote` -> slots_used = 10, remaining 0.
- Hold expiry: hold 1 slot of a 1-slot promo, advance time past expiry (inject `now` via an internal fn taking `now`), next reserve gets it.
- Re-quote with same checkout_ref does not consume a second slot.
- Tenant isolation: ctx of site A cannot get/update/quote-with promos or codes of site B (NotFound / code NotFound).

## 6. Referral engine (`tular-referral`)

### DTOs
```rust
pub struct Program { id, status, l1_type, l1_value, l2_type, l2_value, buyer_discount_type, buyer_discount_value, buyer_discount_max: Option<i64>, buyer_discount_stackable: bool, hold_days, cookie_days, attribution, min_payout, auto_enroll_buyers: bool, open_signup: bool, signup_requires_approval: bool, landing_url: Option<String>, updated_at: String }
pub struct ProgramInput { every field Option<_> }   // upsert: creates with defaults (section 3) then applies fields
pub struct Affiliate { id, name, email: Option<String>, phone: Option<String>, status, code: String, link: String, parent_id: Option<String>, parent_name: Option<String>, source, l1_value_override: Option<i64>, l2_value_override: Option<i64>, has_payout_details: bool, created_at: String, stats: Option<AffiliateStats> }
pub struct NewAffiliate { name: String, email: Option<String>, phone: Option<String>, parent_code: Option<String>, code: Option<String> /*custom code*/, status: Option<AffiliateStatus> }
pub struct AffiliatePatch { name?, status?, l1_value_override?: Option<Option<i64>>, l2_value_override?: Option<Option<i64>> }
pub struct CreatedAffiliate { affiliate: Affiliate, portal_url: String /*raw token inside, shown once*/, share_kit: ShareKit }
pub struct AffiliateStats { clicks: i64, unique_clicks: i64, referrals_l1: i64, referrals_l2: i64, revenue_l1: i64, pending: i64, approved: i64, paid: i64, requested: i64, available: i64 /* approved - requested */ }
pub struct Referral { conversion_id, level: i64, name_masked: String /*"Bu***"*/, amount_paid: i64, commission: i64, commission_status: String, status: String /*completed|refunded*/, occurred_at: String }
pub struct ShareKit { code: String, link: String, message: String, wa_url: String, telegram_url: String, x_url: String, friend_discount: String, commission: String, branding: bool }
pub struct ConversionInput { order_id: String, quote_id: Option<String>, amount_paid: i64, currency: Option<String>, customer: Option<CustomerInput>, code: Option<String>, r#ref: Option<String>, product_name: Option<String>, subtotal: Option<i64>, occurred_at: Option<String>, metadata: Option<serde_json::Value> }
pub struct Conversion { id, order_id, quote_id, customer: Option<CustomerPublic{ id, name, email, phone }>, affiliate_id: Option<String>, affiliate_code: Option<String>, code: Option<String>, product_name, subtotal, discount_total, amount_paid, currency, status, source, over_limit: bool, occurred_at: String, created_at: String, refunded_at: Option<String> }
pub struct ConversionResult { conversion: Conversion, created: bool /*false when idempotent replay*/, commissions: Vec<Commission>, share_kit: Option<ShareKit>, share_token: Option<String>, portal_url: Option<String> /*only when the buyer affiliate was created now*/, warnings: Vec<String> /* "self_referral", "promo_slots_full", "over_limit", ... */ }
pub struct Commission { id, conversion_id: Option<String>, affiliate_id, affiliate_name: String, level: i64, kind, amount: i64, status, approve_at: String, payout_id: Option<String>, created_at: String }
pub struct PayoutDetails { method: String /*bank|ewallet*/, provider: String /*BCA, DANA, ...*/, account_number: String, account_name: String }
pub struct Payout { id, affiliate_id, affiliate_name, amount, destination: Option<PayoutDetails> /*decrypted only for owner views*/, status, note, requested_at: String, decided_at: Option<String> }
pub struct Template { kind: TemplateKind, subject: String, body: String, enabled: bool, delay_hours: i64, is_default: bool }
pub struct TemplateInput { subject?, body?, enabled?, delay_hours? }
pub struct Rendered { subject: String, body: String }
pub struct Webhook { id, url, events: Vec<String>, active: bool, created_at: String }
pub struct CreatedWebhook { webhook: Webhook, secret: String /*whsec_..., shown at creation; also retrievable by owner*/ }
pub struct Overview { from: String, to: String, revenue: i64, orders: i64, discount_total: i64, clicks: i64, unique_clicks: i64, conversion_rate_bp: i64, commissions_pending: i64, commissions_approved: i64, commissions_paid: i64, payouts_requested: i64, top_affiliates: Vec<TopAffiliate{ id, name, code, orders, revenue, commission }>, promos: Vec<PromoUsage{ id, name, uses, discount_total, slots_remaining: Option<i64> }>, daily: Vec<DailyPoint{ day: String, revenue: i64, orders: i64, clicks: i64 }> }
```

### Functions
```rust
pub mod program { get(db, ctx) -> Option<Program>; upsert(db, ctx, ProgramInput) -> Program; }
pub mod affiliates {
  create(db, cfg, secrets, ctx, NewAffiliate, source) -> CreatedAffiliate     // unique email/phone per site -> Conflict; parent via parent_code (affiliate code of same site)
  list(db, ctx, status: Option, q: Option<&str>, limit, cursor) -> Page<Affiliate>
  get(db, ctx, id) -> Affiliate (with stats)
  update(db, ctx, id, AffiliatePatch) -> Affiliate
  rotate_portal(db, cfg, ctx, id) -> String /*portal_url*/
  stats(db, site_id, affiliate_id) -> AffiliateStats
  referrals(db, site_id, affiliate_id, limit) -> Vec<Referral>
  by_portal_token(db, raw) -> (Site, Affiliate)                // public portal
  share_kit(db, cfg, site: &Site, account: &Account, affiliate_id) -> ShareKit
  by_share_token(db, cfg, site_id, token) -> ShareKit
  signup(db, cfg, secrets, site_slug, name, email, phone, parent_code) -> CreatedAffiliate   // public /j/{slug}; requires program.open_signup; status pending if signup_requires_approval
  request_portal_link(db, cfg, mailer, site_slug, email) -> ()   // rotates token and emails portal_link_email; always returns Ok (no account enumeration)
  set_payout_details(db, secrets, site_id, affiliate_id, PayoutDetails) -> ()
}
// portal_url = {base_url}/a/{raw_portal_token}; link = {base_url}/r/{site_slug}/{code}
pub mod clicks { track(db, secrets, site: &Site, code: &str, ip: &str, ua: &str, source, referer: Option<&str>) -> Result<Option<String /*affiliate_id*/>> } // unique per visitor_hash+affiliate per UTC day; returns None for unknown/blocked
pub mod conversions {
  record(db, cfg, secrets, ctx, ConversionInput, source: ConversionSource) -> ConversionResult
  refund(db, ctx, id) -> Conversion
  list(db, ctx, status: Option, affiliate_id: Option, limit, cursor) -> Page<Conversion>
  get(db, ctx, id) -> Conversion
}
pub mod commissions { approve_due(db, now) -> u64; list(db, ctx, filter, limit, cursor) -> Page<Commission>; }
pub mod payouts {
  request(db, cfg, secrets, site_id, affiliate_id) -> Payout     // requires payout details; amount = available; available >= program.min_payout else Validation
  list(db, ctx, status: Option, limit, cursor) -> Page<Payout>
  mark_paid(db, ctx, id, note) -> Payout                          // commissions in payout -> paid; enqueue payout_paid_email + webhook payout.paid
  reject(db, ctx, id, note) -> Payout                             // commissions back to approved, payout_id NULL
  list_for_affiliate(db, site_id, affiliate_id) -> Vec<Payout>
}
pub mod templates { list(db, ctx) -> Vec<Template>; upsert(db, ctx, kind, TemplateInput) -> Template; reset(db, ctx, kind); render(db, cfg, ctx-or-site, kind, &Vars) -> Rendered; preview(db, cfg, ctx, kind, Option<TemplateInput>) -> Rendered; defaults(kind) -> Template }
// SSRF guard (hosted mode): webhook URL must be https, and at create time AND at delivery time every resolved IP must be public (reject loopback, private, link-local, CGNAT 100.64/10, unique-local, multicast, unspecified, the server's own host). Redirects are not followed.
pub mod webhooks { list(db, ctx); create(db, secrets, ctx, url, events) -> CreatedWebhook /*https only in hosted mode*/; delete(db, ctx, id); secret(db, secrets, ctx, id) -> String; emit(conn, site_id, event: &str, payload: serde_json::Value) -> Result<()> /*enqueue one deliver_webhook job per matching active webhook*/ }
pub mod worker { pub async fn run(db: Db, cfg: Arc<Config>, secrets: Arc<Secrets>, mailer: Arc<dyn Mailer>, shutdown: CancellationToken-or-watch) ; pub async fn tick(db, cfg, secrets, mailer, http, now) -> Result<TickReport> /* testable single pass */ }
pub mod stats { overview(db, ctx, from: i64, to: i64) -> Overview }
```

### Conversion recording algorithm (normative)
All in ONE `db.write` transaction:
1. Idempotency: if `(site_id, order_id)` exists -> return it with `created=false` (no side effects). Different amount on replay -> still return existing, add warning "order_id_replayed_with_different_payload".
2. Upsert customer (match by email first, then phone; fill missing fields).
3. Promo usage: if `quote_id` -> `promo::pricing::commit_quote`. Else resolve `code` with `promo::codes::resolve`: an affiliate code only feeds attribution (step 4); a promo code -> `promo::pricing::evaluate_for_conversion` (consumes slots/uses only for promos still valid; invalid -> warning, conversion still recorded). `ref` never triggers promo evaluation. Write `conversion_promos`.
4. Attribution (L1): affiliate from quote, else from affiliate code, else from `ref`. Drop if blocked/pending or self-referral (warning "self_referral").
5. over_limit flag via limits (ConversionsThisMonth, soft).
6. Insert conversion (status completed). `product_name` from input, else first quote line name, else site name.
7. Commissions (only if program exists and status active and amount_paid > 0 and L1 present):
   L1 = rate(l1_type, l1_value_override or l1_value) on amount_paid; L2 = if l2_value > 0 and L1.parent_id is active and parent is not the buyer: rate(l2_type, l2_value_override-of-parent or l2_value). Status pending, approve_at = occurred_at + hold_days*86400. Zero amounts are not inserted.
8. Auto-enroll buyer (program active, auto_enroll_buyers, customer has email or phone): if the buyer is not yet an affiliate on this site, create one (source buyer, parent_id = L1 affiliate id or NULL, code via `create_affiliate_code`), return `portal_url` + `share_token`. If already an affiliate, return its share kit + share_token (no portal_url).
9. Jobs: `send_email` thank_you_email (if template enabled and email present) at now; `reminder` at occurred_at + reminder_email.delay_hours (default 72); webhook events `conversion.created`, plus `affiliate.created` when enrolled.
10. Audit log.
Refund: status refunded, refunded_at; commissions pending/approved -> reversed; commissions already paid -> insert adjustment commission (kind adjustment, negative amount, status approved, approve_at now); `refund_release`; webhook `conversion.refunded`. Refunding twice -> Conflict.

### Jobs handled by the worker
- `send_email` {to, kind, site_id, vars...}: checks emails quota (skip if exceeded), renders template, appends branding footer when `branding_on`: "\n\n--\nDikirim lewat Tular, mesin promo + referral gratis buat website kamu: https://tular.brianarfi.com", sends.
- `reminder` {conversion_id}: skip if conversion refunded or template disabled; if customer email -> send reminder_email; always emit webhook `reminder.due` with {customer, rendered message, share_kit}.
- `deliver_webhook` {webhook_id, event, payload}: POST JSON `{"id": "evt_...", "type": event, "created_at": ..., "data": payload}` with headers `Tular-Signature: t=<unix>,v1=<hex hmac_sha256(secret, "<t>.<body>")>` and `Tular-Event: <event>`; 10 s timeout; non-2xx -> fail (retry with backoff, max 8).
- periodic in `tick`: `commissions::approve_due`, `promo::pricing::release_expired`, `jobs::requeue_stale`; emit `commission.approved` webhook per affiliate batch.
Worker loop: tick every 2 s for jobs, periodic tasks every 60 s.

### Template defaults (Indonesian, "kamu", no dashes)
- share: `Aku baru ikut {produk} dan beneran kepake. Pakai link ini biar kamu dapet diskon {diskon_teman}: {link}` ; when branding on, append `\n\nvia tular.brianarfi.com`.
- thank_you_email subject `Makasih udah beli {produk}, ini link buat ngajak teman kamu`; body: greeting {nama}, link {link}, "Teman kamu dapat diskon {diskon_teman}, kamu dapat komisi {komisi} tiap ada yang beli lewat link ini.", portal line `Lihat hasil ajakan dan komisi kamu: {portal}` (only when portal known, else omit line), short closing.
- reminder_email (delay 72 h) subject `Ada teman yang butuh {produk} juga?`; body nudges to share the same knowledge, includes {link} and {jumlah_ajak} so far.
- payout_paid_email subject `Komisi {jumlah} udah dibayar`; portal_link_email subject `Link portal affiliate kamu di {situs}`.
Variables: `{nama} {produk} {situs} {link} {kode} {diskon_teman} {komisi} {portal} {sisa_slot} {jumlah} {jumlah_ajak}`. Rendering = plain `{var}` replacement, unknown vars left as-is, no HTML (plain-text emails only).

### Required tests (`crates/tular-referral/tests/`)
- 3-buyer chain: A (manual affiliate) -> buyer B buys with A's code -> B auto-enrolled with parent A -> C buys with B's link -> commissions: B gets L1 of C's order, A gets L2 of C's order, A gets L1 of B's order. Amounts exact (program 20% / 5%).
- Self-referral blocked; blocked affiliate gets nothing; L2 skipped when parent is the buyer.
- Idempotent order_id. Refund reverses pending; refund after paid creates negative adjustment and balance accounts for it.
- approve_due after hold_days; payout request below min_payout rejected; mark_paid / reject transitions.
- Webhook signature: compute and verify against a fixed vector.
- Template render with all variables; branding line on Free, absent on Pro.
- Tenant isolation for affiliates, conversions, payouts, templates, webhooks.

## 7. HTTP API (`tular-server/src/api`)

Auth header `Authorization: Bearer <key>`. Site selection for `ak_` keys: header `X-Tular-Site: <slug|id>` or query `site=`. Error body: `{"error":{"code":"<snake>","message":"...","field":null}}`. Status map: Validation 400 (code from error), Unauthorized 401, Forbidden 403, NotFound 404, Conflict 409, LimitExceeded 402 (`limit_exceeded`), RateLimited 429, Internal 500 (message "internal error", details only in logs). Lists: `?limit=` (default 50, max 200) `&cursor=`; response `{"data":[...],"next_cursor":null|"..."}`. JSON bodies max 64 KB.

| Method | Path | Key | Notes |
|---|---|---|---|
| GET | /v1/config | pk | site name, currency, program public bits (cookie_days, attribution, buyer discount display), branding bool |
| POST | /v1/quote | pk / sk / ak | `reserve: true` rejected (403 `reserve_requires_secret_key`) for pk |
| GET | /v1/promos/{id}/slots | pk / sk / ak | |
| POST | /v1/track/click | pk | body `{ref, referer?}`; IP/UA from request; 204 |
| GET | /v1/share-kit?token= | pk | |
| GET POST | /v1/products, PATCH DELETE /v1/products/{id} | sk / ak | |
| GET POST | /v1/promos ; GET PATCH /v1/promos/{id} ; GET /v1/promos/{id}/stats | sk / ak | |
| GET POST | /v1/codes ; PATCH /v1/codes/{id} | sk / ak | |
| GET PUT | /v1/program | sk / ak | |
| GET POST | /v1/affiliates ; GET PATCH /v1/affiliates/{id} ; POST /v1/affiliates/{id}/rotate-portal-link ; GET /v1/affiliates/{id}/referrals | sk / ak | |
| GET POST | /v1/conversions ; GET /v1/conversions/{id} ; POST /v1/conversions/{id}/refund | sk / ak | |
| GET | /v1/commissions | sk / ak | |
| GET | /v1/payouts ; POST /v1/payouts/{id}/mark-paid ; POST /v1/payouts/{id}/reject | sk / ak | |
| GET | /v1/templates ; PUT DELETE /v1/templates/{kind} ; POST /v1/templates/{kind}/preview | sk / ak | DELETE = reset to default |
| GET POST | /v1/webhooks ; DELETE /v1/webhooks/{id} | sk / ak | |
| GET | /v1/stats?from=&to= | sk / ak | default last 30 days |
| DELETE | /v1/customers/{id} | sk / ak | anonymize (null email/phone, name "Dihapus") for data-subject requests |
| GET | /v1/me | ak / sk | account, effective plan, limits, usage, sites |
| GET POST | /v1/sites ; PATCH /v1/sites/{id} | ak | |
| GET POST | /v1/sites/{id}/keys ; DELETE /v1/keys/{id} | ak | POST returns raw key once |
| POST | /v1/signup | none | `{email, name?, wa?}` -> 202, sends magic link; rate limited |
| GET | /openapi.json, /docs/api | none | utoipa spec + Scalar UI |

CORS: pk endpoints allow the site's `allowed_origins` (or any when empty), methods GET/POST/OPTIONS, headers Authorization/Content-Type. Secret endpoints: no CORS headers. `/w.js`: `Access-Control-Allow-Origin: *`.

Rate limits (tower_governor, client IP honours `TULAR_TRUST_PROXY`): pk endpoints + `/r/*` 120/min per IP; `/v1/signup`, `/login` 10/min per IP; secret endpoints 600/min per IP. 429 JSON body.

Security headers on every HTML response: `Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: strict-origin-when-cross-origin` (portal pages: `no-referrer`), `Permissions-Policy: camera=(), microphone=(), geolocation=()`, `Strict-Transport-Security: max-age=31536000` when base URL is https. `/docs/api` (Scalar) may need a relaxed CSP for its own route only; document it.

## 8. MCP (`tular-server/src/mcp`)

Remote MCP at `POST/GET /mcp`, rmcp Streamable HTTP, **stateless** mode, JSON responses. Auth: `Authorization: Bearer tular_ak_...` or `tular_sk_...` checked in axum middleware before rmcp; the resolved principal is put in request extensions and read by tools (rmcp exposes `http::request::Parts` in the request context extensions). Unauthenticated -> 401 with `WWW-Authenticate: Bearer`.

Server info: name `tular`, instructions (short): what Tular is, that `site` param (slug or id) is required with account keys, money is integer rupiah, percent values are basis points (1000 = 10%), times are RFC 3339.

Tools (each calls the same service functions as REST, actor `Mcp`): `whoami`, `list_sites`, `create_site`, `update_site`, `create_api_key` (kind pk|sk for a site), `list_products`, `upsert_product`, `list_promos`, `create_promo`, `update_promo`, `promo_stats`, `create_codes`, `list_codes`, `quote`, `get_program`, `update_program`, `list_affiliates`, `create_affiliate`, `update_affiliate`, `record_conversion` (source mcp), `refund_conversion`, `list_conversions`, `list_payouts`, `mark_payout_paid`, `reject_payout`, `list_templates`, `update_template`, `preview_template`, `get_stats`, `list_webhooks`, `create_webhook`, `delete_webhook`. Tool descriptions are precise and include units. Errors return MCP tool errors with the same code/message as REST.
Resource: `tular://docs/integration` (markdown, same content as `/llms-full.txt`). Prompt: `launch_promo` (args: product, normal_price, early_bird_price, early_bird_slots, community_code, community_discount_percent) -> step list of tool calls.

## 9. Web UI (`tular-server/src/web` + `templates/`)

Askama + htmx 2 (vendored `static/htmx.min.js`, with `<meta name="htmx-config" content='{"includeIndicatorStyles":false}'>` so CSP holds) + Tailwind v4 built CSS `static/app.css` (committed; built with the standalone CLI downloaded to `E:\scratch\tular\bin\`). Small `static/app.js` for copy-to-clipboard, tabs, two-step confirm. **No inline scripts or styles, no `hx-on`, no native `alert/confirm/prompt`** (use two-step confirm buttons). Font: self-hosted Plus Jakarta Sans woff2 (OFL) in `static/fonts/`, fallback system-ui. Mobile-first, works at 360 px. Motion follows the `app-motion` skill (`C:\Users\Brian\.claude\skills\app-motion\SKILL.md`), run `node C:\Users\Brian\.claude\skills\app-motion\scripts\motion-lint.mjs <templates> <styles> <static/app.js> <widget>` before done.

Session cookie `tular_s` (HttpOnly, SameSite=Lax, Secure when https, 30 days). CSRF: hidden `_csrf` field in forms and `hx-headers='{"X-CSRF-Token":"..."}'` on `<body>`; every non-GET panel route verifies it (constant-time).

Routes:
- Public (front agent): `/` landing, `/docs` (integration guide ID, rendered from `docs/integrasi.md` at build via `include_str!` + pulldown-cmark), `/docs/mcp`, `/privacy`, `/terms`, `/llms.txt`, `/llms-full.txt`, `/w.js`, `/static/*`, `/demo` (examples/demo-shop), `/healthz` (F1).
- Auth (F1): `GET /login`, `POST /login` (always shows "cek email", rate limited; in LogMailer mode the link is logged), `GET /auth/verify?t=` shows a confirm page, `POST /auth/verify` (field `t`) -> session -> `/panel` (see Deviations, 2026-12-08), `POST /logout`.
- Panel (panel agent): `/onboarding` (name, WA, consent checkbox with clear text, first site name + URL), `/panel` (redirect to first site or "bikin situs"), `/panel/sites/new`, `/panel/s/{slug}` overview (stat tiles + 30-day bar chart as server-rendered SVG + funnel + top affiliates), `/panel/s/{slug}/promos` (+ `/new`, `/{id}` edit, live slots counter), `/codes`, `/program`, `/affiliates` (+ `/{id}`), `/conversions` (+ manual entry form, refund button), `/payouts` (mark paid / reject with note), `/messages` (template editor with live preview via htmx), `/integrasi` (create/revoke keys, MCP config snippets for Claude Code / Cursor / VS Code with the key placeholder, widget snippet, server code examples), `/webhooks`, `/settings` (site settings, allowed origins, branding toggle gated by plan), `/panel/account` (plan, usage bars, upgrade CTA to WA, export JSON, delete account with typed confirmation).
- Admin (panel agent): `/admin` (accounts table, plan setter, usage, CSV leads export with consent column).
- Affiliate portal (panel agent): `/a/{token}` (stats tiles, share kit with buttons, referrals list masked, commissions, payouts, payout-details form, request payout), `/a/login/{site_slug}` (email form -> request_portal_link), `/j/{site_slug}` (affiliate signup if open_signup; `?ref=CODE` sets parent).
- Redirect: `GET /r/{site_slug}/{code}` -> track click (source redirect) -> 302 to `program.landing_url || site.url` with `ref=CODE&via=t` added to the query. Unknown code -> 302 to site url without ref. Unknown site -> 404 page.

## 10. Widget (`widget/w.js`, MIT)

`<script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>` (API origin = the script's own origin). Vanilla ES2020, no deps, < 8 KB gzipped, Shadow DOM for its UI, honours `prefers-reduced-motion`.
- On load: read `?ref=`; store in localStorage + first-party cookie `tular_ref` for `cookie_days` (from `/v1/config`; first_click = do not overwrite). If `via` param is not `t`, POST `/v1/track/click`.
- `window.Tular = { getRef(), quote({items|subtotal, code, customer}) -> Promise<QuoteResult>, on(event, fn), ready }`.
- `<span data-tular-slots="prm_...">` -> "Sisa 7 dari 50" (template override via `data-format="Sisa {remaining} slot"`), refresh every 30 s.
- `<div data-tular-code-box data-subtotal="199000" data-sku="...">` -> input + "Pakai" button -> shows applied discounts and total; emits `tular:quote` DOM event; stores applied code for `getCode()`.
- `<div data-tular-share data-token="...">` -> share card (message, WA / Telegram / X / Salin buttons).
- Branding: when config says branding, small "Powered by Tular" link under code box and share card.

## 11. CLI (`tular` binary, clap)

`tular serve` (migrate then serve + worker), `tular migrate`, `tular gen-secret`, `tular healthcheck` (GET `http://<bind>/healthz`, exit code; for distroless Docker), `tular admin create-account --email --name --plan`, `tular admin set-plan --email --plan`, `tular admin create-key --email --kind ak|sk|pk [--site slug]` (prints raw key), `tular admin login-link --email` (prints magic link), `tular backup --out <file>` (`VACUUM INTO`).

## 12. File ownership by phase

| Phase / agent | Owns |
|---|---|
| F1a core | root `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, `deny.toml`, `LICENSE`, `.github/workflows/ci.yml`, `crates/tular-core/**`; creates `crates/tular-promo` and `crates/tular-referral` with **complete DTO types** (`src/types.rs`) and all public fn signatures stubbed with `todo!()` so dependents compile. Exceptions that F1a implements for real (others depend on them in parallel): `tular_promo::codes::resolve`, `tular_promo::codes::create_affiliate_code`, and `tular_referral::worker::run` as a harmless loop (sleep until shutdown) instead of `todo!()` |
| F1b server skeleton | `crates/tular-server/**` skeleton: `main.rs` (CLI), `app.rs` (AppState: db, cfg, secrets, mailer, http client), `router.rs` (merges module routers), `security.rs`, `ratelimit.rs`, `error.rs` (Error -> JSON/HTML), `web/auth.rs` (login flow + session/CSRF extractors), `api/extract.rs` (key extractors -> SiteCtx/AccountCtx), `templates/base.html` + `templates/auth/*`, stubs `api/mod.rs`, `mcp/mod.rs`, `web/public.rs`, `web/panel.rs`, `web/portal.rs`, `web/admin.rs` each with `pub fn routes() -> Router<AppState>` returning an empty router; worker spawn in `serve`; first commit |
| F2 promo | `crates/tular-promo/src/**`, `crates/tular-promo/tests/**` |
| F2 referral | `crates/tular-referral/src/**`, `crates/tular-referral/tests/**` |
| F2 front | `styles/**`, `crates/tular-server/static/**`, `crates/tular-server/templates/base.html` (restyle), `templates/components/**`, `templates/public/**`, `crates/tular-server/src/web/public.rs`, `widget/**`, `examples/**`, `docs/integrasi.md`, `docs/MCP.md`, `docs/SELF-HOST.md`, `skills/**`, `README.md`, `AGENTS.md`, `CONTRIBUTING.md`, `SECURITY.md`, llms text sources `crates/tular-server/content/**` |
| F3 api+mcp | `crates/tular-server/src/api/**` (except extract.rs edits must be additive), `src/mcp/**`, `src/openapi.rs`, `crates/tular-server/tests/api_*.rs`, `tests/mcp_*.rs`, `docs/API.md` |
| F3 panel | `crates/tular-server/src/web/{panel,portal,admin,redirect}.rs` (+ submodules), `templates/{panel,portal,admin,onboarding}/**`, `crates/tular-server/tests/web_*.rs`; may add classes and rebuild `static/app.css` |
| F4 QA | anything, to fix integration bugs; adds `crates/tular-server/tests/e2e_*.rs` |

## 13. Deviations
(append: date, agent, what, why)
- 2026-12-06, F1a core: **Workspace versions.** Latest crates were newer than the contract text: sqlx 0.9 (needs features `macros` + `migrate`; dynamic SQL strings must be wrapped in `sqlx::AssertSqlSafe(..)`), sha2 0.11, hmac 0.13, aes-gcm 0.11, rand 0.10, base64 0.23, ulid 3 (`Ulid::generate()`), jiff 1.1 (feature `tzdb-bundle-always`), reqwest 0.13, tower-http 0.7, utoipa kept at 5. rmcp, utoipa-scalar, askama, rust-embed are NOT yet in `[workspace.dependencies]`; the owner who needs them adds them there (additive).
- 2026-12-06, F1a core: `tular_core::page::{Page<T>, clamp_limit}` added (contract used `Page<T>` without defining it): `Page { data: Vec<T>, next_cursor: Option<String> }`. `clamp_limit(Option<i64>) -> i64` = default 50, 1..=200. Cursor format is up to each list function.
- 2026-12-06, F1a core: `Config` fields are all `pub`: `bind, base_url (no trailing slash), database, secret_key: Option<String>, mode: config::Mode {Hosted, Selfhost}, branding, smtp_url: Option<String>, mail_from, admin_emails (lowercased), upgrade_wa, contact, trust_proxy, hold_minutes: i64`. Extra: `Config::from_lookup(closure)`, `is_https()`, and `secrets() -> anyhow::Result<Secrets>` (clear "run tular gen-secret" error when unset). `from_env` does not fail on a missing secret so `migrate`/`gen-secret` work; `serve` must call `cfg.secrets()`.
- 2026-12-06, F1a core: `Db` is `Clone`. The `read` pool is opened `read_only(true)`: writing through it errors by design. `Db::open` creates the parent directory.
- 2026-12-06, F1a core: `jobs::fail` backoff is `30s * 2^(attempts before this failure)` (30s, 60s, 120s, ...), job becomes `failed` when attempts reaches `max_attempts`. `Job` row struct is public (`payload` decoded to `serde_json::Value`). `limits::check` for counted kinds returns `LimitExceeded` when current usage >= max (i.e. no room for one more); boolean kinds return `LimitExceeded { limit: 0 }`. `emails_this_month` counts `send_email` jobs with status `done`. `limits::Usage` derives Serialize.
- 2026-12-06, F1a core: `auth::list_keys` returns only non-revoked keys. `auth::create_key` validates that pk/sk site belongs to the account (NotFound otherwise). `sites::slugify` is public. `accounts::normalize_email` is public. `accounts::AccountSummary` lives in `models`. Extra helpers: `crypto::random_base62`, `MemoryMailer::new()/take()`.
- 2026-12-06, F1a core: `mail::Mailer::send` returns `mail::BoxFuture<'_, Result<()>>` (own alias, no futures dep). `SmtpMailer::new(url, from)`.
- 2026-12-06, F1a core: promo/referral signatures where the contract was loose, now fixed by the stubs (F2 builders may refine, but keep callers compiling): lists take `limit: i64, cursor: Option<&str>`; `tular_promo::codes::resolve<'e, E: sqlx::SqliteExecutor<'e>>(ex, site_id, raw_code)` (works with `&db.read`, `&mut *conn`, `&mut *tx`); `tular_promo::CommittedQuote.promo_amounts` and new `ConversionEval` use `Vec<(String, i64)>`; `ConversionEval { promo_amounts, code_id, affiliate_id, subtotal, discount_total, total, warnings }` is the return of `pricing::evaluate_for_conversion`; raw row structs `PromoRow`, `CodeRow` (+ `From<CodeRow> for Code`) live in `tular_promo::types`. `CommittedQuote`/`ConversionEval` have no ToSchema.
- 2026-12-06, F1a core: referral additions: enums `ProgramStatus, RateType (percent|fixed), Attribution, AffiliateStatus, AffiliateSource, ConversionStatus, ConversionSource, CommissionStatus, CommissionKind, PayoutStatus, ClickSource, TemplateKind (+ALL, as_str)`, all snake_case and `sqlx::Type`; `CommissionFilter {status, affiliate_id, conversion_id}` for `commissions::list`; `Vars = BTreeMap<String,String>` (keys without braces); `TickReport` counters. `templates::render(db, cfg, site: &Site, account: &Account, kind, &Vars)` (account needed for `limits::branding_on`). `webhooks::create` takes an extra `cfg: &Config` (needs the hosted/selfhost mode for the https-only rule). `affiliates::request_portal_link` takes `mailer: &dyn Mailer`; `signup` takes `email/phone/parent_code: Option<&str>`. `Program*/Affiliate*Patch` nullable columns use `Option<Option<T>>` (`Some(None)` clears). `worker::run(db: Db, cfg: Arc<Config>, secrets: Arc<Secrets>, mailer: Arc<dyn Mailer>, shutdown: tokio_util::sync::CancellationToken)`; `worker::tick(db, cfg, secrets, mailer: &dyn Mailer, http: &reqwest::Client, now)`.
- 2026-12-06, F1a core: tular-server is only a stub bin (`tular` prints its version); F1b replaces it. All promo/referral bodies are `todo!("F2 ...")` with `#![allow(unused_variables)]` at the top of each module file; F2 should delete that attribute when done.
- 2026-12-06, F1b server skeleton: **Crate layout.** `tular-server` is now a lib (`tular_server`, so integration tests can build the router) plus the `tular` bin. Workspace deps added (additive): `askama = "0.16"`, `rust-embed = "8"`, `governor = "0.10"`. `tower_governor` is NOT used: a single layer cannot give different quotas per route class, so `ratelimit.rs` uses `governor` directly in one middleware (classes: auth 10/min = `POST /login` + `/v1/signup`; public 120/min = `/r/*` + `/v1/*` with a `tular_pk_` bearer; secret 600/min = other `/v1/*` + `/mcp`). Quotas are per client IP; with `TULAR_TRUST_PROXY` the right-most `X-Forwarded-For` entry is used. `ratelimit::client_ip` is public for click tracking.
- 2026-12-06, F1b server skeleton: **Errors.** Handlers (API, MCP, web) return `Result<T, tular_server::AppError>` (`AppResult<T>`). `AppError: From<tular_core::Error>`, `From<sqlx::Error>`, `From<askama::Error>`, and `AppError::new(status, code, msg)` for explicit codes (e.g. 403 `reserve_requires_secret_key`). It always produces the JSON body; the `html_errors` middleware swaps it for an Indonesian HTML page on every path except `/v1`, `/mcp`, `/openapi.json`. Unknown routes hit a fallback 404 with the same logic.
- 2026-12-06, F1b server skeleton: **Static files.** `/static/*` is served by `assets.rs` (rust-embed from `crates/tular-server/static/`, ETag, 5 min cache, tiny built-in extension-to-mime map). F2 front must NOT register `/static` in `web/public.rs` (axum panics on duplicate routes); it only replaces files in `static/`. Placeholder `app.css`, `app.js`, `htmx.min.js` exist for F2 front to overwrite.
- 2026-12-06, F1b server skeleton: **Auth and CSRF.** `web::auth::{SessionUser, MaybeSession}` extractors (`SessionUser` rejects with a redirect to `/login`, or `HX-Redirect` for htmx requests); `SessionUser::check_csrf(&headers, form_field: Option<&str>)` accepts `X-CSRF-Token` or the `_csrf` form field, constant time, 403 `csrf_invalid`. `POST /login` itself has no CSRF token (no session yet, SameSite=Lax cookie, rate limited). `web::render(template) -> AppResult<Html<String>>` helper. Every template struct that extends `base.html` needs a `csrf: Option<String>` field (use `Some(user.csrf.clone())` when logged in). `api::extract` also exports `authenticate`, `site_ctx`, `bearer`, `SITE_HEADER` for MCP middleware reuse.
- 2026-12-06, F1b server skeleton: `security::middleware` sets `X-Content-Type-Options: nosniff` on every response and the HTML-only headers on `text/html` responses; it never overwrites a header a handler already set (so `/docs/api` can set its own relaxed CSP). `Referrer-Policy: no-referrer` for `/a/*` and `/auth/*`. `GET /auth/verify` sends `Cache-Control: no-store`. Added `templates/error.html` (extends base). Tests live in `crates/tular-server/tests/skeleton.rs`.
- 2026-12-06, F2 promo: `pricing::quote_at(db, cfg, ctx, input, mode, now)` added (clock injection; `quote` calls it). `evaluate_for_conversion` evaluates only the given code and referral (auto promos are NOT evaluated or consumed there, there is no proof they applied); it returns warnings `code_<reason>`, `promo_slots_full`, `self_referral`. The referral buyer discount is part of `discount_total`/`total` of a quote but has no `quote_promos` row (FK needs a promo), so `CommittedQuote.promo_amounts` lists real promos only and `discount_total = subtotal - total`. `quotes.code_id` stores the promo code row only when its promo took effect, or the affiliate code row when attribution came from the `code` field. Reserve with a `pk` key returns `Error::Forbidden`. `codes::list` cursor = last code id (ordered by id). `codes::normalize_code` rule: 3-32 chars of A-Z 0-9 `_` `-`. Codes can only attach to promos of kind=code. Self-referral and ref-based referral attribution: a bad `ref` is silent, a bad affiliate in the `code` field is reported in `rejected`; a self-referral is reported either way. Added `as_str()` helpers on the promo enums in `types.rs`.
- 2026-12-06, F2 referral: `tular-referral/Cargo.toml` gained the workspace dependency `url` (webhook URL validation). New internal module `util` (private).
- 2026-12-06, F2 referral: **Relative links.** `affiliates::get/list/update/by_portal_token` have no `Config`, so `Affiliate.link` there is the path `/r/{slug}/{code}`; `create`, `signup` and conversion results return it absolute. Additive helper `affiliates::with_base(&Config, Affiliate) -> Affiliate` makes any of them absolute.
- 2026-12-06, F2 referral: **Payout destination.** `payouts::list/mark_paid/reject/list_for_affiliate` have no `Secrets`, so `destination` is `None` there. Additive owner-view functions `payouts::list_with_destination(db, secrets, ctx, status, limit, cursor)` and `payouts::get_with_destination(db, secrets, ctx, id)` return it decrypted; `payouts::request` (affiliate's own action) returns it decrypted too.
- 2026-12-06, F2 referral: additive public helpers: `webhooks::{sign, verify_signature, check_url, is_public_ip, KNOWN_EVENTS}` (header format `Tular-Signature: t=<unix>,v1=<hex>`, HMAC key = the whole `whsec_...` string; event names: conversion.created, conversion.refunded, affiliate.created, commission.approved, payout.paid, reminder.due); `worker::{periodic, process_jobs}` (`tick` = `periodic` + `process_jobs`; `periodic` includes `jobs::requeue_stale`). `deliver_webhook` job payload: `{webhook_id, event, event_id, payload}`; `send_email` payload: `{to, kind, site_id, vars:{...}}`. Max 20 webhooks per site (LimitExceeded). Webhook URL is stored normalized (`Url::as_str`).
- 2026-12-06, F2 referral: `commissions::approve_due` itself emits the `commission.approved` webhook (one per site+affiliate batch). Overview commission/payout figures are current outstanding totals, the rest is range-bound (both ends inclusive). A `reminder` job enqueues a normal `send_email` job (so it counts against the email quota) plus the `reminder.due` webhook; it is skipped when the conversion is refunded, the reminder template is disabled, or the buyer is not an affiliate. Thank-you and reminder jobs are only queued when the buyer was auto-enrolled or already is an affiliate (they need a link). `refund` calls `pricing::refund_release` only when the conversion has `conversion_promos` rows or a promo code. Refund of a commission inside a requested payout shrinks that payout (or rejects it when nothing is left). Conversion warnings used: self_referral, affiliate_blocked, affiliate_pending, affiliate_not_found, code_not_found, ref_not_found, over_limit, order_id_replayed_with_different_payload (+ whatever promo returns).
- 2026-12-06, F2 front: **Dependency.** `pulldown-cmark = "0.13"` (default features off, `html`) added to `crates/tular-server/Cargo.toml` (not the workspace table) to render `docs/integrasi.md` and `docs/MCP.md` at `/docs` and `/docs/mcp`.
- 2026-12-06, F2 front: **Public routes (`web/public.rs`).** `/`, `/docs`, `/docs/mcp`, `/privacy`, `/terms`, `/llms.txt`, `/llms-full.txt`, `/w.js` (CORS `*`, `max-age=3600`), `/demo` (+ `/demo/`), `/demo/thank-you`, `/demo/demo.css`, `/demo/demo.js`. The demo needs its own css/js files because the CSP forbids inline script and style. Everything is embedded with `include_str!` from `docs/`, `widget/`, `examples/` and `crates/tular-server/content/`, so Docker build contexts must include those folders. `pub const LLMS_FULL_TXT` in `web::public` is the text for the MCP resource `tular://docs/integration` (F3 can `use` it). `/docs/api` is NOT registered by the front agent (F3).
- 2026-12-06, F2 front: **Templates.** `base.html` blocks: `title`, `description`, `head`, `content`; still requires `csrf: Option<String>` on every template struct. New files: `templates/components/{ui,navbar,footer}.html` (`ui.html` holds Askama macros `button badge stat field empty code confirm_button flash`; import with `{% import "components/ui.html" as ui %}`), `templates/public/{landing,privacy,terms,doc,doc_layout}.html` (`doc_layout.html` = navbar + footer shell other pages can extend and fill block `doc`). CSS component classes (`.card .table-wrap .table .badge .btn .input .field .stat .flash .tabs-list .tab .code .empty .prose-t`) live in `styles/app.css`. Bare `<main>` elements without a class directly under `<body>` get a narrow centered style (used by login and error pages); give `<main>` a class to opt out.
- 2026-12-06, F2 front: **Widget assumptions about F3 response shapes** (bare JSON, `data` wrapper tolerated): `GET /v1/config` returns `cookie_days`, `attribution`, `branding` (top level or under `program`); `GET /v1/promos/{id}/slots` returns `remaining` and `slots_total`; `GET /v1/share-kit` returns the `ShareKit` DTO; `POST /v1/quote` returns `QuoteResult`. `data-no-branding` attribute on the code box hides its branding line.
- 2026-12-06, F3 api+mcp: **Dependencies.** Workspace deps added (additive): `rmcp = "3"` (features `server`, `macros`, `transport-streamable-http-server`; the 3.x API differs from 0.x: `ServerConfig`, `CallToolResponse`), `utoipa-scalar = "0.4"` (it pulls utoipa 6 beside our utoipa 5, so the spec is handed to Scalar as `serde_json::Value`). `tular-server` gained `rmcp`, `utoipa`, `utoipa-scalar`, `schemars`, `tokio-stream` (unused, harmless) in its own Cargo.toml.
- 2026-12-06, F3 api+mcp: **Structure.** `src/lib.rs` gained `pub mod openapi;` (additive). API modules: `api/{common,errors,svc,public,account,catalog,referral}.rs`. `api/svc.rs` is glue shared by REST and MCP (same service calls, same behaviour). New extractors in `api/common.rs` (extract.rs untouched): `ApiJson/ApiJsonOpt/ApiQuery/ApiPath` (bad input is a 400 JSON envelope, axum 422 is mapped to 400), `PkSite`, `SecretKey`, `ClientInfo`, the `pk_cors` layer. List endpoints over services that return a `Vec` (promos, products, webhooks, templates, keys, sites, referrals) use an offset cursor (`svc::page_of_vec`).
- 2026-12-06, F3 api+mcp: **CORS.** Preflight carries no key, so `OPTIONS` on pk routes echoes the requesting origin; the real request is checked against `allowed_origins` in `PkSite` (403 `origin_not_allowed`, no CORS headers). A non-pk key sent with an `Origin` header (other than the server's own origin, for the Scalar "try it") is 403 `secret_key_in_browser`. Secret routes never add CORS headers.
- 2026-12-06, F3 api+mcp: **Response shapes.** `GET /v1/config` returns `{site, branding, cookie_days, attribution, program}` (cookie_days/attribution also at top level, defaults 30/last_click without a program). `GET /v1/program` is 404 `program_not_configured` when none exists. `POST /v1/conversions` is 201 when created and 200 on an idempotent replay. `POST /v1/codes` returns `{data:[Code]}`. `DELETE /v1/templates/{kind}` returns the default template. `GET /v1/payouts` and `mark-paid`/`reject` return the decrypted destination (owner view). `DELETE /v1/customers/{id}` also scrubs affiliate rows linked to that customer. `/v1/me` works for ak and sk. `POST /v1/signup` fills `name`/`wa` only while the profile is empty and never sets `onboarded`.
- 2026-12-06, F3 api+mcp: **MCP.** Stateless (`legacy_session_mode=false`, `NeverSessionManager`), JSON responses, loopback Host allowlist disabled (public server, every call has a bearer key). Auth runs in the `/mcp` handler before rmcp: 401 with `WWW-Authenticate: Bearer realm="tular"`, 403 for pk. Tools are a table in `mcp/tools.rs` (manual `list_tools`/`call_tool`, no `#[tool]` macros) with schemars input schemas; results are pretty JSON text plus `structuredContent` for objects; errors are `isError` results whose text is the REST error body. `get_program` returns `{"program":null}` when unset. Resource `tular://docs/integration` = `web::public::LLMS_FULL_TXT`, prompt `launch_promo`.
- 2026-12-06, F3 api+mcp: **Docs UI.** `/docs/api` serves Scalar with its own relaxed CSP (`script-src`/`style-src` add `'unsafe-inline'`, `img-src`/`font-src` add `data:`); documented in `openapi.rs` and `docs/API.md`.
- 2026-12-06, F3 panel: **Files and routes.** Added `web/redirect.rs` (`/r/{slug}/{code}`, merged from `portal::routes()`; `pub mod redirect;` added to `web/mod.rs`) and `jiff` to tular-server deps. Panel code is `web/panel.rs` + `web/panel/*.rs`; shared form helpers (`Errors`, `Cx`, money/percent/date parsing) live in `panel.rs`. Extra routes beyond the contract list: `/panel/s/{slug}/settings/products` (product CRUD, needed so promo scopes and trusted prices work), `/panel/s/{slug}/promos/{id}/slots` (htmx live counter), `/panel/s/{slug}/messages/{kind}/preview` (htmx), `/panel/account/export.json`, `/admin/plan`, `/admin/leads.csv`. Validation errors re-render the form with status 422; action posts redirect with `?ok=<code>` or `?err=<code>` (fixed codes only, never free text).
- 2026-12-06, F3 panel: **Portal and public forms CSRF.** The portal has no session, so its forms carry `_csrf = HMAC(secret, "portal-csrf:" + url token)`; all portal actions are one `POST /a/{token}` with hidden `do=payout|details` (avoids a route clash with `/a/login/{slug}`). `/a/login/{slug}` and `/j/{slug}` forms carry `HMAC(secret, "public-csrf:<scope>:<UTC day>")`, today or yesterday accepted. Not rate limited yet (ratelimit.rs is F1b): consider adding both POSTs to the auth class.
- 2026-12-06, F3 panel: new CSS component classes (panel shell, form errors, meter, chart, kv, secret-box) appended to `styles/app.css`; `static/app.css` rebuilt.

### F4 QA + integration (2026-12-06)
- 2026-12-06 F4: `Config` no longer derives `Debug`; a manual impl redacts `secret_key` and `smtp_url`.
- 2026-12-06 F4: rate limit classes extended: POST `/a/login/*`, POST `/j/*` and `/auth/verify` use the auth quota (10/min/IP), `/a/*` uses the public quota (120/min/IP).
- 2026-12-06 F4: `serve` warns at startup in hosted mode when `TULAR_SMTP_URL` is unset (LogMailer writes login links to the log).
- 2026-12-06 F4: `deny.toml` allow-list gained `0BSD`. Added `tests/e2e_flow.rs` (full DoD scenario) and `docs/SECURITY-REVIEW.md`.

### Pre-deploy fixes (2026-12-06, role "pre-deploy")
- 2026-12-06 pre-deploy: **Scanner-safe magic link.** `GET /auth/verify?t=` no longer consumes the token (mail scanners prefetch links). It renders a confirm page (`templates/auth/verify.html`, button "Masuk ke Tular") whose form POSTs `t` to `/auth/verify`; only the POST consumes the token, creates the session and redirects as before. Invalid, used or expired token on either method: friendly page (`verify_expired.html`) with a link to `/login`, status 400 (was 401 JSON-ish error page). `tular_core::auth::peek_login_token` checks validity without consuming. The POST needs no CSRF token (the single-use token is the credential), uses the auth rate limit class.
- 2026-12-06 pre-deploy: **Per-address login throttle.** `tular_core::auth::create_login_token_throttled`: at most 3 `login_tokens` rows per email address per 15 minutes (`LOGIN_THROTTLE_MAX`, `LOGIN_THROTTLE_WINDOW`). `POST /login` and `POST /v1/signup` share `web::auth::send_login_mail`; beyond the limit they answer exactly as before ("cek email" / 202) and send nothing. `create_login_token` (used by `tular admin login-link`) is unthrottled.
- 2026-12-06 pre-deploy: **Email caps in the worker.** New `Config.email_daily_cap: Option<i64>` (`TULAR_EMAIL_DAILY_CAP`). `send_email` and `reminder` jobs are skipped with reason `daily_cap` once `send_email` jobs with status `done` and `finished_at` in the current UTC day reach the cap (a `reminder` job is skipped as a whole, including its `reminder.due` webhook). Login emails are not jobs and never count. New `tular_core::mail::is_undeliverable`: domains ending in `.invalid`, `.test`, `.example`, `.localhost` (or equal to those labels), `localhost`, `example.com`, `example.org`, `example.net` are skipped with reason `undeliverable_domain` (send_email and reminder). Test fixtures that need delivered mail must use another domain (the referral tests moved from `x.test` to `x.dev`).
- 2026-12-06 pre-deploy: **Nullable patch fields.** `tular_core::double_option` (`#[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "tular_core::double_option")]`) on every `Option<Option<T>>` DTO field: `ProgramInput.{buyer_discount_max, landing_url}`, `AffiliatePatch.{l1,l2}_value_override`, `PromoPatch.{max_discount, starts_at, ends_at, slots_total, per_customer_limit}`. Absent = no change, JSON `null` = clear, value = set. `SitePatch` has no nullable fields. Applies to REST and MCP (same DTOs).
- 2026-12-06 pre-deploy: **Status labels.** `web/labels.rs` is the single mapping of every status enum to an Indonesian label and badge tone. Commission: Tertahan / Siap cair / Dibayar / Batal. Payout: Diajukan / Dibayar / Ditolak. Conversion: Selesai / Refund. Affiliate: Menunggu / Aktif / Diblokir. Promo: Aktif / Jeda / Arsip. Program: Aktif / Jeda. Code: Aktif / Nonaktif. Jobs: Antre / Jalan / Selesai / Gagal / Dilewati. Panel selects and the payout tab use the same words (promo "Dijeda"/"Diarsipkan" became "Jeda"/"Arsip", payout "Diminta" became "Diajukan"). Portal and affiliate-detail tables use the CSS class `table-stack` (cards under 640 px, every `td` has `data-label`), so nothing is cut off at 390 px.
- 2026-12-06 pre-deploy: **Live demo.** Optional env `TULAR_DEMO_SITE`, `TULAR_DEMO_PK`, `TULAR_DEMO_PROMO`. New `web/demo.rs` owns all `/demo*` routes (moved out of `web/public.rs`). The static files in `examples/demo-shop` carry `%%PLACEHOLDERS%%` (`DEMO_KEY`, `DEMO_PROMO`, `DEMO_CHECKOUT`, `SHARE_ATTR`, `SHARE_TOKEN`, `PORTAL_PATH`) that the server fills; unfilled ones are treated as unset by `demo.js`, so the folder still works as a static page with the paste box. `POST /demo/checkout` (fields `name` required max 60 chars, `code`, `ref`; 404 unless `TULAR_DEMO_SITE` is set; auth rate limit class) builds a system `SiteCtx` (`Actor::System`) for the demo site, quotes in Reserve mode (SKU `kelas-ai` if that product exists, else subtotal 499000), records a conversion (source `api`, order id `demo-<random>`, buyer `buyer-<random>@demo.invalid`, which the worker never mails) and answers 303 to `/demo/thank-you?t=<share_token>&p=<portal path, only for a new buyer>`. `/demo/thank-you` is `no-store`, only accepts `t` made of `[A-Za-z0-9_-]` and `p` of the form `/a/<token>`, and renders the share card plus "Lihat portal affiliate kamu". No inline script or style.
- 2026-12-06 pre-deploy: **Repository URL.** `https://github.com/BrianArfi/tular`; every crate inherits it (`repository.workspace = true`).
- 2026-12-06 pre-deploy: **Docker.** `Dockerfile` (builder `rust:1-bookworm` with a dependency-only layer from stubbed workspace members, runtime `gcr.io/distroless/cc-debian12:nonroot`, binary `/usr/local/bin/tular`, `/data` created owned by 65532 in the builder and copied with `--chown`, `HEALTHCHECK tular healthcheck`), `.dockerignore`, `docker-compose.yml` (127.0.0.1:8080, named volume `tular-data`, `env_file`), `.env.example` documenting every variable in section 2 and the new ones. The build context must contain `crates`, `docs`, `widget`, `examples` (include_str! paths). `docs/SELF-HOST.md` and README quickstart match.
- 2026-12-06 pre-deploy: **MCP Host allowlist.** rmcp 3.10 supports `with_allowed_hosts`; MCP now accepts only the host of `TULAR_BASE_URL` (any port) plus `localhost`, `127.0.0.1`, `::1` (`mcp::allowed_hosts`, `mcp::routes(&Config)`); other `Host` headers get 403. Replaces the earlier "disabled" deviation. A reverse proxy must pass the public `Host` through (Caddy does by default).
- 2026-12-06 pre-deploy: `docs/SECURITY-REVIEW.md` low findings 1, 2 and 4 are now fixed (see that file).
- 2026-12-07 role C (docker): **Secret bootstrap.** In `TULAR_MODE=selfhost` with `TULAR_SECRET_KEY` unset, `tular serve` reads `secret.key` from the directory of `TULAR_DATABASE` (Docker: `/data/secret.key`), creating it on first start (random `gen-secret` value, mode 0600 on unix, `create_new`) and logging only its path. An empty key file is an error. Hosted mode still requires the env var. Implemented in `tular-server/src/main.rs::bootstrap_secret` (no change to `tular-core::Config`). Image publishing: `.github/workflows/docker.yml` builds amd64 (ubuntu-latest) and arm64 (ubuntu-24.04-arm) natively, pushes by digest, merges into one manifest list `ghcr.io/brianarfi/tular` (tags `latest` on main, `sha-<short>`, semver on `v*`) with OCI labels and annotations. `docker-compose.yml` now pulls that image (`build: .` kept as a commented alternative) and `env_file` is optional.
- 2026-12-07 role A backend (i18n, pricing, own SMTP): **i18n foundation.** `tular_core::i18n` (`Locale {Id, En}`, `Locale::negotiate`, `t`/`tf`, `Tr`, `fmt_date`/`fmt_datetime`/`fmt_int`/`fmt_money`), catalogs in `crates/tular-core/locales/{id,en}/<ns>.json` (flat keys, embedded; list in `i18n::FILES`, empty `panel/portal/email/widget/landing` files are reserved for their owners). Parity test in `i18n.rs`. How-to in `docs/I18N.md`. Deviates from section 4's "UI text is Indonesian": UI text is now per locale, Indonesian is the default and the fallback.
- 2026-12-07 role A backend: **Migration `0002_i18n_smtp.sql`.** `accounts.locale`, `sites.locale` (`TEXT NOT NULL DEFAULT 'id' CHECK IN ('id','en')`), `sites.smtp_url_enc`, `sites.mail_from`, and `jobs.via_own_smtp INTEGER NOT NULL DEFAULT 0` (marks a `send_email` job sent through the site's own SMTP so the monthly quota, `usage().emails_this_month` and `TULAR_EMAIL_DAILY_CAP` skip it). Model changes are additive: `Account.locale`, `Site.locale`, `Site.mail_from`, `Site.smtp_url_enc` (serialized as `has_smtp: bool`, never as the ciphertext; excluded from `accounts::export_json`). New `NewSite.locale: Option<Locale>` (default: account language) and `SitePatch.locale`. API and MCP site objects show `locale`, `mail_from` and `has_smtp`; the SMTP URL is never exposed by API or MCP and can only be set in the panel.
- 2026-12-07 role A backend: **Account creation language.** `accounts::find_or_create_with_locale` and `auth::consume_login_token_with_locale` (old fns delegate with `Locale::Id`). `POST /v1/signup` and the web verify step pass `Accept-Language` through `Locale::negotiate`. Existing accounts keep their language; change it with `accounts::set_locale` (Account page).
- 2026-12-07 role A backend: **Pricing and limits (Brian, 6 Des 2026).** `limits::for_plan`: Free 1 site / 5 active promos / 200 conversions / 100 emails; Pro 3 / unlimited / 2,000 / 1,000 (bulk codes, CSV, branding removable); Business 10 / unlimited / 20,000 / 5,000 (everything in Pro). Prices: IDR Pro Rp19.000, Business Rp49.000; USD Pro $5, Business $15 per month (display only, `tular_core::pricing`, keys `pricing.*`). Business "coming soon" items (team members, automatic commission payouts, official WhatsApp messages, custom domain for referral links) are listed in `pricing::features`, not enforced. Upgrade CTA: Indonesian pages open WhatsApp (`TULAR_UPGRADE_WA`), English pages open `mailto:` to the new `TULAR_UPGRADE_EMAIL`, falling back to WhatsApp when it is empty (`pricing::upgrade_url`). Checkout automation is phase 2.
- 2026-12-07 role A backend: **Own SMTP per site.** `sites::set_smtp(db, cfg, secrets, ctx, url, from)` (validates `smtp://` or `smtps://`, host, explicit port, a usable From; encrypts with the `aes` subkey; a URL whose password is `********` keeps the stored password), `sites::clear_smtp`, `sites::smtp_view` (masked URL for the settings page), `sites::smtp_url` (decrypt, worker and test mail only). A site with its own SMTP sends its `send_email` jobs through it: unlimited, not counted in `usage()`, and exempt from `TULAR_EMAIL_DAILY_CAP` (the daily cap and quota checks apply only to mail through the global mailer; the reminder job's cap check is skipped for such sites too). Free keeps the branding footer. From = `sites.mail_from`, else the SMTP user (must then be an address). Worker seam: `mail::SiteMailers` (per-site cache keyed by site id, invalidated when the stored ciphertext or From changes, plus a factory hook for tests); `worker::tick_with` and `worker::process_jobs_with` take it, `tick`/`process_jobs`/`run` keep their signatures and use `SiteMailers::global()`. Hosted mode: `tular_core::netguard::check_host` (public-IP SSRF guard, same address rules as webhooks, a copy in core because core cannot depend on referral) runs when saving, when sending the test mail and again before every worker send; a blocked host skips the job with reason `smtp host blocked`. Send errors are stored with the password redacted. Test mail: `POST /panel/s/{slug}/settings/smtp/test` (3 per site per 10 minutes, in memory).
- 2026-12-07 role A backend: **Shared-file edits outside the owned list, additive only.** `web/panel.rs`: three routes (`settings/smtp`, `settings/smtp/delete`, `settings/smtp/test`) and the `Site` literal in its unit test; `web/auth.rs`: `verify_submit` passes `Accept-Language`; `api/public.rs`: `signup` does the same. Pre-existing CRLF files were left as they were.
- 2026-12-06 role L landing: **Agent-first public landing and AA contrast.** `/` and `/en` are reordered: hero (agent chat, the replay terminal reused with `data-replay` and a `data-typed` prompt), why agent-first (`#agent`, 4 cards with numbers from code: 32 MCP tools of which 14 are read-only, key scopes, 15-minute slot hold, idempotent `record_conversion`, audit log, 5 machine-readable entry points), connect (`#connect`, the Claude Code / Cursor / VS Code tabs), 6 copy-ready prompts (`#prompt`, `data-copy-target="prompt-N"`, handled by `app.js`), the real replay (`#ai`), then the old sections. The hero video moved into the how-it-works section (still gated by `has_video`). New FAQ entry about not using an agent. `layout.html` is unchanged; the landing adds `og:description` through the existing `head` block. Header and footer gain "For agents" (`#agent`) and a "Blog" link (`/blog`, `/en/blog`, owned by the blog builder). The first paragraph of `content/llms.txt` and `llms-full.txt` now says Tular is agent-first and how an agent connects. Contrast: `--lp-muted` is `#526074`, inactive language switch and `.lp-stat span` use `#475569`, `.lp-dark .lp-code` has light text (the chip was `#f1f5f9` on inherited light text), and `.lp-dark a:not(.btn)` stops recolouring buttons. axe-core color-contrast is zero on `/`, `/en`, `/demo`, `/en/demo`, `/docs`, `/docs/mcp`, `/docs/api`, `/en/docs`, `/en/docs/mcp`, `/privacy`, `/terms`, `/en/privacy`, `/en/terms` at 390 and 1440 px. No schema, route or API change.
- 2026-12-06, G blog: **Blog engine added behind `TULAR_BLOG_DIR`** (see `docs/BLOG.md`). New migration `0003_blog.sql` (`blog_posts`, `blog_runs`); if another migration also takes 0003, renumber this one. Extra columns on `blog_posts` beyond the design: `run_id` (batch that owns a planned post, NULL = free) and `gen_attempts` (retry counter before a hold). `blog_runs.status` values: `submitted` (batch in flight), `collected`, `ok`, `failed`.
- 2026-12-06, G blog: **Global tables.** `blog_posts` and `blog_runs` are not site-scoped, so the `site_id` rule and the tenant isolation test do not apply to them. All writes still go through `db.write`.
- 2026-12-06, G blog: **Code lives in `tular-server/src/blog/`**, not in core or promo, because the engine needs `reqwest` and core must not grow HTTP clients. Config is `BlogCfg::from_env()` held in `AppState.blog` (`AppState::with_blog`), not in `tular_core::Config`. New workspace dep `fancy-regex` (Python-compatible lookarounds and backreferences for Brian's rules); `futures` is now also used by the server crate.
- 2026-12-06, G blog: **JSON-LD blocks.** Blog pages emit `<script type="application/ld+json">`. These are data blocks that are never executed, so `script-src 'self'` is unchanged, but they are the one `<script>` tag with inline content in the templates. `<` is escaped as `<` inside them.
- 2026-12-06, G blog: **Router fallback** is now `blog::web::fallback` (404 as before; serves `/<TULAR_INDEXNOW_KEY>.txt` when set). `/sitemap.xml` and `/robots.txt` are served from `blog::web` for every deployment. The `llms.txt` and `llms-full.txt` handlers append the Blog section through `blog::web::llms_with_blog`; the static texts are untouched. `AppError` gained `From<anyhow::Error>` (internal error).
- 2026-12-06, G blog: **Prompt layout.** The link catalogue (allowed site URLs plus the other posts of the language) is a second cached system block, not part of the per-item user message, so it is read from cache instead of resent per item. The user message holds only the plan item. The catalogue includes the post being written; the prompt tells the model not to link to itself and the lint rejects a self link.
- 2026-12-06, G blog: **Blog UI strings** live in `locales/{id,en}/blog.json` (namespace `blog`, listed in `i18n::FILES`). The article CTA links to the landing `#ai` section (`/#ai`, `/en#ai`), which exists today; there is no `#connect` anchor yet. Change `connect_href` in `blog/web.rs` if the landing gains one.
- 2026-12-06, G blog: **Schedule semantics.** `blog schedule` with `--start` never goes earlier than the day after the last scheduled post of that language; without `--start` it continues from that day, but never before tomorrow (WIB). `blog unhold` keeps the old slot unless `--reslot`; a kept slot in the past means the post is live at once.
- 2026-12-08, agent-first panel (Brian: "user cuma perlu register, bikin key jadi menu utama"): **Onboarding form removed.** `POST /auth/verify` always redirects to `/panel`; `/panel` goes to the first site or, with no site, to the new `GET /panel/agent`. `GET /onboarding` is a redirect to `/panel/agent` (old links); the profile form (name, WA, consent) lives only on `/panel/account`. `accounts.onboarded` stays in the schema but nothing gates on it. `/panel/agent` (account level, works with zero sites) has one button `POST /panel/agent/key` that makes a `tular_ak_` key named "Kunci agent N" and renders it once (no-store) inside a connector link, a universal prompt and the Claude Code / Cursor / VS Code configs; `POST /panel/agent/keys/{id}/revoke`. "Sambungin agent" is the first sidebar item. `/panel/s/{slug}/integrasi` now manages only pk/sk keys and links to `/panel/agent`. **Connector link** `ANY /mcp/k/{key}`: same MCP server, the path key (`tular_ak_` or `tular_sk_`, `[A-Za-z0-9_]`, under 200 chars) is copied into `Authorization` before the bearer check; anything else is 401. Reason: Claude Desktop, claude.ai and ChatGPT custom connectors accept only a URL (no headers) until OAuth lands (phase 2). Risk accepted by Brian: the link is the key; there is no URI access log in the app, revoke works as for any key.
- 2026-12-22, own-domain referral links (Brian): **`programs.link_mode` and `programs.widget_page`** (migration 0004). `Affiliate.link`, the share kit, templates and webhooks are built in `tular-referral/src/links.rs`: `auto` gives `{landing_url or site.url}?ref=CODE` (no `via=t`, so the widget counts the click) once the widget reported itself on that page, else `{base_url}/r/{slug}/{code}`; `direct` and `tular` force one form. `w.js` sends `GET /v1/config?page=<origin+path>`; the server accepts it only with a pk key and a matching `Origin`, and stores it only when it is the landing page (`www.`, scheme, query and trailing slash ignored). `/r/` is unchanged.
