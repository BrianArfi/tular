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
