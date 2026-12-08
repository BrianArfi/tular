# Tular

**Promo and referral engine for websites built with AI. Agent-first.**

You built a landing page with AI in an hour. Now you want "first 50 buyers" pricing, a community promo code and referrals, and you realise you are about to hand-build slot counters, stackable codes, 2-level commissions and payouts. Tell your AI agent instead. Tular does it.

- **First-N promos with slots that never oversell.** Slots are counted on the server and held during checkout.
- **Stackable promo codes.** Early-bird price, community code and referral discount are computed in a defined order, and every result can be explained.
- **2-level referral.** Affiliates and buyers get links, commissions are recorded for 2 levels, only from real sales.
- **Post-purchase reminders** with your own message templates, and a share card on the thank-you page.
- **Affiliate portal and payout ledger.** Tular never holds money. It is a bookkeeping engine; you pay commissions yourself and mark them paid.
- **Panel, REST API and MCP server** over the same data.

Hosted: https://tular.brianarfi.com (free plan available). Self-host: one Rust binary plus one SQLite file.

## Quickstart (hosted)

1. Sign in at https://tular.brianarfi.com/login (magic link, no password).
2. On the **Connect agent** page press one button to make an account key (`tular_ak_...`).
3. Paste it into any AI agent (connector link, ready-made prompt, or editor config). The agent creates your site. Prefer to click yourself? Use the site panel.
4. Add the widget to your page:

   ```html
   <script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>
   <span data-tular-slots="prm_..."></span>
   <div data-tular-code-box data-subtotal="499000"></div>
   ```

5. At checkout, from your **server**, price the order and hold the slot:

   ```bash
   curl https://tular.brianarfi.com/v1/quote \
     -H "Authorization: Bearer $TULAR_SK" -H "Content-Type: application/json" \
     -d '{"items":[{"sku":"course","unit_price":499000,"qty":1}],"code":"COMMUNITY10","checkout_ref":"ORD-1001","reserve":true}'
   ```

6. After the payment succeeds, record the order:

   ```bash
   curl https://tular.brianarfi.com/v1/conversions \
     -H "Authorization: Bearer $TULAR_SK" -H "Content-Type: application/json" \
     -d '{"order_id":"ORD-1001","quote_id":"quo_...","amount_paid":170145,"customer":{"email":"buyer@example.com"}}'
   ```

Step-by-step guide: [docs/integration.md](docs/integration.md) (English), [docs/integrasi.md](docs/integrasi.md) (Indonesian), also served at `/en/docs` and `/docs`. Agents: `/llms.txt` and `/llms-full.txt`.

## Quickstart (self-host)

```bash
git clone https://github.com/BrianArfi/tular
cd tular
cp .env.example .env                         # config file, filled in below
docker compose run --rm tular gen-secret     # prints a master key (first image build takes a few minutes)
# open the .env file: paste the key into TULAR_SECRET_KEY, then adjust TULAR_BASE_URL
docker compose up -d --build
```

Details, environment variables, reverse proxy and backups: [docs/SELF-HOST.md](docs/SELF-HOST.md).

## MCP setup

Let any AI agent manage promos, codes, affiliates and payouts. Press **Make agent key** in the panel, then use the connector link `https://tular.brianarfi.com/mcp/k/<key>`, the ready-made prompt, or an editor config. Example for Claude Code:

```bash
claude mcp add --transport http tular https://tular.brianarfi.com/mcp \
  --header "Authorization: Bearer tular_ak_..."
```

Cursor and VS Code configs, the full tool list and example prompts: [docs/MCP.md](docs/MCP.md). There is also an agent skill that wires Tular into an existing site: [skills/tular-integrate](skills/tular-integrate/SKILL.md).

## API overview

Auth is `Authorization: Bearer <key>`. Keys: `tular_pk_` (public, browser-safe), `tular_sk_` (secret, server only), `tular_ak_` (account key for MCP and automation).

| Area | Endpoints |
|---|---|
| Pricing | `POST /v1/quote` (preview or reserve), `GET /v1/promos/{id}/slots` |
| Orders | `POST /v1/conversions`, `GET /v1/conversions`, `POST /v1/conversions/{id}/refund` |
| Promos and codes | `/v1/promos`, `/v1/codes`, `/v1/products` |
| Referral | `/v1/program`, `/v1/affiliates`, `/v1/commissions`, `/v1/payouts` |
| Messages and hooks | `/v1/templates`, `/v1/webhooks` |
| Account | `/v1/me`, `/v1/sites`, `/v1/stats` |

Money is an integer in minor units (IDR: Rp199.000 is `199000`), percent values are basis points (`1000` is 10%), times are RFC 3339. Interactive reference at `/docs/api`, machine-readable spec at `/openapi.json`.

## Layout

```
crates/tular-core      config, database, auth, accounts, sites, limits, mail, jobs
crates/tular-promo     promos, codes, pricing and slot holds
crates/tular-referral  program, affiliates, conversions, commissions, payouts, worker
crates/tular-server    CLI, axum app, REST API, MCP, web panel, static assets
widget/                browser widget (MIT)
examples/demo-shop/    demo shop using the widget (MIT)
skills/tular-integrate agent skill (works with any agent that reads SKILL.md)
docs/                  contract, integration guide, MCP, self-host
```

## License

- Server and everything outside `widget/` and `examples/`: [AGPL-3.0](LICENSE).
- `widget/` and `examples/`: MIT (see [widget/LICENSE](widget/LICENSE)).

If you just use the hosted service, you do not need to think about licenses. AGPL only matters if you run a modified server for other people: you must share those changes.

Built in Jakarta by [Brian Arfi](https://brianarfi.com). Contributions welcome, see [CONTRIBUTING.md](CONTRIBUTING.md). Security reports: [SECURITY.md](SECURITY.md).
