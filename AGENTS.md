# AGENTS.md

Guide for coding agents and contributors working on Tular. Read `docs/CONTRACT.md` first: it is the source of truth for schema, types, algorithms, routes and file ownership. If code and the contract disagree, the contract wins unless a deviation is recorded at its bottom.

## What this is

Promo + referral engine, agent-first. Rust workspace (edition 2024): `tular-core`, `tular-promo`, `tular-referral`, `tular-server`. SQLite via sqlx (no compile-time `query!` macros). Axum 0.8, Askama templates, htmx 2, Tailwind v4 built CSS, rmcp for MCP.

Dependency direction: `server -> referral -> promo -> core`. Never the other way.

## Commands

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p tular-server -- gen-secret
TULAR_SECRET_KEY=<key> TULAR_DATABASE=./data/dev.db cargo run -p tular-server -- serve
```

Rebuild the CSS after you add Tailwind classes to templates (command in `CONTRIBUTING.md`). `static/app.css` is committed.

## Rules that bite

- Money is `i64` in minor units. No floats for money. Percent values are basis points.
- Time is unix seconds UTC in Rust and the database, RFC 3339 at the API edge.
- Every site-scoped SQL statement filters by `site_id`. No exceptions. Add a tenant isolation test when you add a table.
- Every statement that writes goes through `db.write` (single connection). Slot checks and consumption happen inside one transaction.
- No `unwrap()` or `expect()` in non-test code unless provably infallible, with a comment saying why.
- API error messages are English. User-facing UI text is Indonesian, casual (lo/gw on landing and panel). No em dash or en dash characters in user-facing text.
- No inline scripts, inline styles, `hx-on` or native `alert`/`confirm`/`prompt` in templates. The CSP is `script-src 'self'; style-src 'self'`. Use the components in `templates/components/` and `static/app.js` (two-step confirm button instead of confirm).
- Motion follows the `app-motion` skill: transform and opacity only, ease-out tokens, under 300 ms, reduced-motion respected. Run the motion lint before you finish UI work.
- Never put `tular_sk_` or `tular_ak_` keys in browser code, examples shown to browsers, or logs.
- No Python in the repo. Scratch files go outside the repo.
- Do not set a custom cargo target directory.

## Where things live

| Area | Path |
|---|---|
| Config, auth, sites, limits, jobs | `crates/tular-core/src` |
| Pricing algorithm | `crates/tular-promo/src/pricing.rs` |
| Conversion, commissions, payouts | `crates/tular-referral/src` |
| REST API | `crates/tular-server/src/api` |
| MCP tools | `crates/tular-server/src/mcp` |
| Public pages, docs, widget route | `crates/tular-server/src/web/public.rs` |
| Templates and components | `crates/tular-server/templates` |
| Design tokens and CSS source | `styles/app.css` |
| Widget (MIT) | `widget/w.js` |
| Integration guide (rendered at `/docs`) | `docs/integrasi.md` |
| Agent docs (`/llms.txt`, `/llms-full.txt`) | `crates/tular-server/content` |
| Blog engine, CLI, pages, SEO (off unless `TULAR_BLOG_DIR`) | `crates/tular-server/src/blog`, `docs/BLOG.md` |

`docs/integrasi.md` and `docs/MCP.md` are compiled into the binary with `include_str!`, so a Docker build context must include `docs/`, `widget/` and `examples/`.

## Before you open a PR

1. `cargo fmt --all` and clippy with `-D warnings`.
2. `cargo test --workspace` is green.
3. If you changed an API route, MCP tool or limit, update `crates/tular-server/content/llms-full.txt`, `docs/MCP.md` and `docs/API.md`.
4. If you changed templates or CSS, rebuild `static/app.css`, run the motion lint, and look at the page at 390 px and 1440 px wide.
