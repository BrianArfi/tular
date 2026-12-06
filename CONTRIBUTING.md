# Contributing to Tular

Thanks for helping. Read [AGENTS.md](AGENTS.md) for the rules and [docs/CONTRACT.md](docs/CONTRACT.md) for the design.

## Setup

- Rust stable (see `rust-toolchain.toml`).
- No Node, Python or database server is needed to build the Rust code. Node is only used for the optional motion lint.

```bash
git clone https://github.com/BrianArfi/tular
cd tular
cargo run -p tular-server -- gen-secret
TULAR_SECRET_KEY=<key> TULAR_DATABASE=./data/dev.db cargo run -p tular-server -- serve
```

Without `TULAR_SMTP_URL`, login links are printed in the server log.

## Building the CSS

The UI uses Tailwind CSS v4. The built file `crates/tular-server/static/app.css` is committed, so contributors who do not touch the UI never need the CLI.

1. Download the standalone Tailwind CSS CLI for your platform from https://github.com/tailwindlabs/tailwindcss/releases/latest (no npm needed).
2. From the repository root run:

   ```bash
   tailwindcss -i styles/app.css -o crates/tular-server/static/app.css --minify
   ```

   On Windows, use `tailwindcss-windows-x64.exe` (any path is fine).

`styles/app.css` holds the `@theme` tokens (brand green, amber accent, radius, shadows, motion) and the component classes. Tailwind scans `crates/tular-server/templates`, so add classes there and rebuild. Commit the rebuilt `static/app.css` together with your template change.

## Front-end rules

- Plain templates in `crates/tular-server/templates`. Reusable pieces are Askama macros in `templates/components/ui.html` (button, badge, stat tile, form field, empty state, code block with copy, two-step confirm button, flash message) plus `navbar.html` and `footer.html`. Cards and tables are CSS classes (`.card`, `.table-wrap` with `.table`).
- Behaviour lives in `static/app.js` (copy, tabs, two-step confirm, mobile nav toggle) using `data-*` attributes. No inline scripts or styles, no `hx-on`, no native `alert`/`confirm`.
- Fonts are self-hosted (Plus Jakarta Sans, OFL) in `static/fonts/`.
- Motion: follow the `app-motion` skill. Transform and opacity only, use the tokens from `styles/app.css`, keep it under 300 ms, respect `prefers-reduced-motion`. If you have the skill installed, run its `motion-lint.mjs` on `templates`, `styles`, `static/app.js` and `widget`.
- Check the page at 390 px and 1440 px wide. Mobile-first.

## Writing text

- UI text is Indonesian and casual (lo/gw on the landing page and panel). Customer-facing message templates use neutral "kamu".
- No em dash or en dash characters in user-facing text.
- API error messages are English.

## Tests and checks

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Add a test for every bug you fix. New tables or queries need a tenant isolation test.

## Licenses

By contributing you agree that your contribution is licensed under AGPL-3.0, or MIT for files under `widget/` and `examples/`.
