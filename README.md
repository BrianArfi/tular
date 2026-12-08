# Tular

**Promos and referrals for your website, set up by the AI you already use.**

Sign in with your email, make an agent key in one click, and paste it into Claude, ChatGPT or any AI that takes a connector link or a prompt. The agent creates the promo, the codes and the referral program. Hosted is free to start, and the server is open source.

![Animated. On the left, the headline "Promos and referrals your AI agent sets up for you". On the right, an AI chat connected to Tular types "Give my course a price for the first 50 buyers, a community code, and referrals." Four work lines follow: whoami, connected as your account; create_site kelasrina.com; launch_promo with 50 early-bird slots and the code KOMUNITAS10; update_program with 2-level commission. A card lands: promo live on your site, with a slot counter that never oversells, a stackable community code, and a referral link for every buyer. Last line: works with any AI that can add a connector or read a prompt.](docs/readme/hero.gif)

## Sound familiar?

- You built the landing page with AI in an hour. Then you want "first 50 buyers" pricing.
- Slot 51 sells anyway, because two people checked out at the same second.
- The early-bird price and the community code both apply, and nobody can say which goes first.
- A buyer shares the link with a friend, and you track who earned what in a spreadsheet.
- Payday for affiliates means scrolling WhatsApp to rebuild who sold what.

## Who it is for

- You sell a course, a class, an ebook or a small product from a site you built with AI.
- You want launch pricing, promo codes and referrals without building them yourself.
- You would rather ask an agent than click through settings. The panel is there if you prefer clicking.

**Not for you if** you need Tular to collect money. It never holds money: your payment provider takes the payment, Tular prices the order, holds the slot and keeps the commission ledger. You pay affiliates yourself and mark them paid.

![Animated before and after. Before: six cards pile up. You built the landing page with AI in an hour. First 50 buyers pricing means a slot counter that can oversell. The community code and the early-bird price fight each other. Referral means tracking two levels of commission by hand. Payouts live in a spreadsheet. The hour has turned into a week. A green wipe turns the label to After: an AI chat runs "Set up a first-50 promo, a community code and referrals." and five outcomes appear: slots counted and held on the server, codes stacked in a fixed order with an explanation, 2-level commission only from real sales, a payout ledger where you mark commissions paid, and the same data in the panel, REST API and MCP.](docs/readme/before-after.gif)

## How it works

![Animated diagram of four steps, left to right. 1, sign in: an email magic link, no password, no form. 2, make an agent key: one button on the Connect agent page gives a tular_ak_ key. 3, highlighted, paste it into your AI: a connector link /mcp/k/ followed by the key for Claude or ChatGPT, a ready-made prompt for any AI, or a config for Claude Code, Cursor and VS Code. 4, your agent works: it creates the site, the promos and codes, and the referral program. Below, a loop line: want to click yourself? Everything the agent does is also in the panel.](docs/readme/how-it-works.gif)

1. **Sign in** at https://tular.brianarfi.com/login with an email magic link. No password, no form.
2. **Make an agent key.** On the **Connect agent** page, one button gives you a `tular_ak_...` key.
3. **Paste it into your AI.** Use the connector link `https://tular.brianarfi.com/mcp/k/<key>` in apps with an "add custom connector" menu (Claude, ChatGPT), the ready-made prompt for any other AI, or a config for Claude Code, Cursor and VS Code.
4. **Ask for what you want.** For example: "Give my course a price for the first 50 buyers, a community code, and referrals." The agent calls Tular's MCP tools (`create_site`, `launch_promo`, `create_codes`, `update_program`) and gives you the widget snippet for your page.

## What you get

- **First-N promos with slots that never oversell.** Slots are counted on the server and held during checkout.
- **Stackable promo codes.** Early-bird price, community code and referral discount are computed in a defined order, and every result can be explained.
- **2-level referral.** Affiliates and buyers get links, commissions are recorded for 2 levels, only from real sales.
- **Post-purchase reminders** with your own message templates, and a share card on the thank-you page.
- **Affiliate portal and payout ledger.** You pay commissions yourself and mark them paid.
- **Panel, REST API and MCP server** over the same data.

Self-host: one Rust binary plus one SQLite file.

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
