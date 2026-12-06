# Security review (2026-12-06, F4 QA)

Scope: whole workspace (core, promo, referral, server, templates, static, widget). Method: read of every
auth path and extractor, grep audit of SQL, templates, logging and redirects, automated check that every
non-GET panel handler verifies CSRF, plus the e2e and per-module tests. `cargo deny check` is clean.

## Fixed in this pass

| # | Severity | Finding | Fix |
|---|---|---|---|
| 1 | Medium | `POST /a/login/{slug}` (rotates an affiliate's portal token and sends mail), `POST /j/{slug}` (creates affiliates, sends mail), `GET /auth/verify` and `GET /a/*` were not rate limited. Anyone knowing an affiliate's email could mail-bomb them and keep invalidating their portal link. | `ratelimit::classify`: POST `/a/login/*`, POST `/j/*`, `/auth/verify` use the tight auth quota (10/min/IP); `/a/*` uses the public quota (120/min/IP). Test cases added. |
| 2 | Medium | `Config` derived `Debug`, so any `{:?}` of the config would print `secret_key` and the SMTP URL with its password. | Manual `Debug` for `Config` redacts both. |
| 3 | Medium | Hosted mode without `TULAR_SMTP_URL` falls back to `LogMailer`, which writes magic login links to the log: anyone who can read the log can sign in as any user. | `serve` logs a loud warning at startup in that configuration. Operators must set SMTP in hosted mode (documented in README deploy notes). |

## Checked, no issue

- **Authz.** `/v1/*` goes through `PublicSite` / `SecretSite` / `AccountKey` / `PkSite`. A `pk` is 403 on secret routes, `sk` and `pk` are bound to their site, `ak` needs `X-Tular-Site` and the site is resolved inside the account (other account: 404). Every query binds `site_id`; tenant isolation tests exist per module. Panel routes resolve the site with `sites::resolve(account, slug)`. `/admin` and `/admin/plan` call `require_admin` (non-admin sees 404); `/admin/plan` also checks CSRF. MCP: bearer middleware before rmcp, 401 without key with `WWW-Authenticate`, 403 for `pk`, `sk` cannot touch other sites or account tools.
- **CSRF.** A script checked every handler in `web/panel/*`, `panel.rs`, `admin.rs`: each non-GET handler calls `csrf()`/`check_csrf` (constant time, header `X-CSRF-Token` or `_csrf`). Portal forms check their own token (tests: 403 without or with a wrong token). `POST /login` has no CSRF by design (no session; response is identical for any email). Session cookie is HttpOnly, SameSite=Lax, Secure on https.
- **XSS.** `|safe` is used in four places: `message_preview`, `slots_fragment` and the overview chart (all built from askama sub-templates or from numbers and validated 3 letter currency codes, user text goes through askama escaping) and the docs pages (static markdown compiled in, no user input). `widget/w.js` and `static/app.js` never use `innerHTML`, `insertAdjacentHTML`, `eval` or `new Function`. No inline script or style, no `hx-on`. CSP `default-src 'self'; script-src 'self'; ...; frame-ancestors 'none'; base-uri 'none'; form-action 'self'` on every HTML response, relaxed only on `/docs/api` (Scalar).
- **SSRF.** Webhook URLs: https only in hosted mode, every resolved IP must be public (loopback, private, link-local, CGNAT, unique-local, multicast, unspecified, reserved, mapped v4 all rejected), checked at create and at delivery with pinned DNS, redirects disabled, 10 s timeout. Selfhost mode intentionally allows private targets.
- **Open redirects.** `/r/{slug}/{code}` only redirects to the site's own `url` or the program `landing_url` (owner configured, http/https only, `ref` appended); unknown codes go to the site URL. Login has no `next` parameter. All other redirects are fixed internal paths.
- **SQL.** All values are bound. The only `AssertSqlSafe` uses interpolate compile-time constants (column lists, `SITE_SCOPE`, table names from the schema) or append fixed fragments; `LIKE` input is escaped.
- **Secrets in logs.** Raw keys, tokens, share and portal tokens are never passed to `tracing`. Only hashes are stored (keys, login tokens, sessions, portal tokens). Payout details are AES-256-GCM encrypted, never echoed back in the portal. Error responses for 500 say "internal error", details go to the log only.
- **Token entropy.** Login, session, portal and share tokens use 32 random bytes from the OS RNG (base64url); API keys are random base62; lookups are by SHA-256 hash, CSRF comparison is constant time.
- **CORS.** Only the `pk` browser endpoints send CORS headers, restricted to the site's `allowed_origins` (empty = any); an `Origin` request with an `sk` or `ak` key is refused (`secret_key_in_browser`). `/w.js` is `*`.
- **Body and time limits.** 64 KB body, 15 s timeout, compression, request ids. Rate limits wired for auth, public and secret classes (X-Forwarded-For only trusted when `TULAR_TRUST_PROXY`, right-most entry).

## Low, left as is

1. `/auth/verify` consumes the magic link on `GET`. Mail scanners that prefetch links can burn a token (user just asks for another). Standard trade-off, tokens live 15 minutes.
2. Login mail can still be triggered for any address at 10/min/IP (no per-address cap). Consider a per-email throttle if abuse shows up.
3. `/r/*` redirects to an owner-chosen URL on a Tular domain. An owner could abuse that for phishing links; mitigate with abuse reports and the Terms.
4. The MCP transport runs with rmcp's DNS-rebinding host check disabled (stateless bearer auth only, no ambient credentials, so rebinding gains nothing).
5. `is_public_ip` does not special-case 6to4 (`2002::/16`) or Teredo; a hostile DNS answer using them would need a reachable relay. Hosted deploys should also block private egress at the firewall.
6. `Debug` on `SessionUser` includes the raw session id; it is never logged today, keep it that way.
