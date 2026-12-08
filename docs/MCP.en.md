# Tular MCP

Tular has a built-in MCP (Model Context Protocol) server. With it, any AI that speaks MCP (Claude, ChatGPT, Claude Code, Cursor, VS Code and others) can create promos, codes and referral programs, record orders and read stats, all through chat.

Server address: `https://tular.brianarfi.com/mcp` (Streamable HTTP, stateless). If you self-host, use `https://your-domain/mcp`.

## Authentication

Send the header `Authorization: Bearer <key>`:

- `tular_ak_...` (account key): can manage every site in your account. Every tool needs the `site` parameter.
- `tular_sk_...` (site secret key): locked to one site.

Make the account key in the panel, **Connect agent** menu (one button, shown right after sign up). Treat it like a password. Never commit it to a repo.

## Install

### Any AI (paste-in prompt)

The **Connect agent** menu has a ready-to-paste prompt with the URL, header, connector link and the REST guide. Paste it into any AI chat and the AI connects itself.

### Connector link

AI apps with an add-custom-connector menu take one URL with no headers. Use the connector link, which carries your key:

```
https://tular.brianarfi.com/mcp/k/tular_ak_...
```

1. Open your AI app's settings and find the Connectors, MCP or Tools menu.
2. Choose to add a custom connector. Name: Tular.
3. Paste the link above into the URL field. If it asks about sign-in or authentication, choose none.

Example: Claude (Settings, Connectors, Add custom connector).

The link is the key. If it leaks, revoke the key in the panel and make a new one.

### Code editor

For people coding with AI in an editor. Pick yours, set it up once.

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

## Units

- Money: whole rupiah as an integer (Rp199,000 = `199000`).
- Percent: basis points. `1000` = 10%, `10000` = 100%.
- Time: RFC 3339, for example `2026-12-31T23:59:00+07:00`.

## Tools

| Tool | What it does |
|---|---|
| `whoami` | account, plan, limits and usage |
| `list_sites`, `create_site`, `update_site` | manage sites |
| `create_api_key` | create a `pk` or `sk` key for one site |
| `list_products`, `upsert_product` | product catalog (sku, name, price) |
| `list_promos`, `create_promo`, `update_promo`, `promo_stats` | automatic and code promos, slots, schedule |
| `create_codes`, `list_codes` | promo codes, including bulk unique codes (Pro plan and up) |
| `quote` | calculate the final price without holding a slot |
| `get_program`, `update_program` | referral rules: 2-level commission, buyer discount, hold period |
| `list_affiliates`, `create_affiliate`, `update_affiliate` | manage affiliates |
| `record_conversion`, `refund_conversion`, `list_conversions` | record, refund and list orders |
| `list_payouts`, `mark_payout_paid`, `reject_payout` | commission payouts |
| `list_templates`, `update_template`, `preview_template` | custom messages (invite, reminder, and so on) |
| `get_stats` | sales, clicks and commission summary |
| `list_webhooks`, `create_webhook`, `delete_webhook` | outgoing webhooks to your server |

Resource: `tular://docs/integration` (the integration guide, same content as `/llms-full.txt`).
Prompt: `launch_promo` (arguments: product, normal_price, early_bird_price, early_bird_slots, community_code, community_discount_percent) produces a step list for launching a promo.

## Example prompts

1. "Create a first-50-buyers promo for the AI Course at Rp499,000, price becomes Rp199,000, plus a stackable code KOMUNITAS10 for 10% off."
2. "Set up a 2-level referral: 20% commission for the person who invites, 5% for whoever invited that person. Buyers get their own link automatically."
3. "How many promo slots are left, who is the top affiliate this month, and which commissions can be paid out?"

## Security

- Actions that change data are written to the audit log with the actor `mcp:<key id>`.
- Payout tools only record a status. Tular does not move money.
- Revoke a leaked key from the panel. It stops working immediately.

Indonesian version: [/docs/mcp](/docs/mcp).
