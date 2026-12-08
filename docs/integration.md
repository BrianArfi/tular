# Tular integration guide

This guide is for you if you already have a website (built by hand or with AI) and want to add "first N buyers" pricing, promo codes and 2-level referrals. Setting up promos through an agent takes a few minutes, and wiring your site's checkout takes about 15.

The big picture:

1. The buyer's browser: the Tular widget (uses the public key `tular_pk_...`).
2. Your server: calls Tular at checkout and after payment (uses the secret key `tular_sk_...`).
3. Your AI: manages promos through MCP (uses the account key `tular_ak_...`).

Tular does not handle payments. You keep using the same payment gateway. Tular only calculates prices and records orders.

## 1. Sign up

Open `https://tular.brianarfi.com/login`, type your email, then click the link sent to it. There is no password. After you sign in you land on the Connect agent page. There are no other forms.

If you self-host, see [SELF-HOST](https://github.com/BrianArfi/tular/blob/main/docs/SELF-HOST.md).

## 2. Get your keys

The account key (`tular_ak_`) for AI is in the **Connect agent** menu, one button. Site keys are in your site panel, **Keys and widget** menu. There are three kinds of key:

| Key | Prefix | Used in | Allowed in the browser? |
|---|---|---|---|
| Public | `tular_pk_` | the widget on a web page | Yes |
| Secret | `tular_sk_` | your server (checkout, webhook) | **Never** |
| Account | `tular_ak_` | AI through MCP, all sites in the account | **Never** |

A key is shown only once, when you create it. Keep it in your server's environment variables, not in code. If it leaks, revoke it in the panel and create a new one.

## 3. Connect your agent

In the **Connect agent** menu, press **Make agent key**, then paste it into any AI: a ready-to-paste prompt (works in any AI), a connector link (AI apps with an add-custom-connector menu), or an editor config (Claude Code, Cursor, VS Code). Details are in the [MCP guide](/en/docs/mcp). Your agent can also create the site and the site keys itself. Once connected, try saying:

> Create a first-50-buyers promo for the product "AI Course for Beginners" at Rp499,000, price becomes Rp199,000. Add a stackable code KOMUNITAS10 for 10% off. Set up a 2-level referral, 20% and 5% commission.

## 4. Add the widget

Put this one line on your sales page:

```html
<script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>
```

The widget automatically:

- saves the referral code from `?ref=` in the link (localStorage and the `tular_ref` cookie) for the attribution window;
- counts referral clicks.

Then add the elements you need:

```html
<!-- promo slots left -->
<p><span data-tular-slots="prm_..." data-format="{remaining} of {total} left"></span></p>

<!-- promo code box; the price is calculated by the Tular server -->
<div data-tular-code-box data-subtotal="499000" data-sku="kelas-ai"></div>
```

In JavaScript there is `window.Tular`:

```js
const code = Tular.getRef();                 // referral code from the link, if any
const q = await Tular.quote({ subtotal: 499000, code: "KOMUNITAS10" });
console.log(q.total, q.formatted_total, q.discounts);
```

Send the `ref` and the promo code the buyer used to your server at checkout. Your server passes them on to Tular.

## 5. Calculate the price at checkout (from your server)

Call `POST /v1/quote` from your **server** with the secret key. Use `reserve: true` so the promo slot is held while the buyer pays (15 minutes), and set `checkout_ref` to your order ID so repeated calls do not use up a slot twice.

```js
// Node / Bun / Deno, pseudo-code
const res = await fetch("https://tular.brianarfi.com/v1/quote", {
  method: "POST",
  headers: {
    Authorization: `Bearer ${process.env.TULAR_SK}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({
    items: [{ sku: "kelas-ai", name: "AI Course for Beginners", unit_price: 499000, qty: 1 }],
    code: body.promoCode,          // from the buyer's code box, may be empty
    ref: body.ref,                 // from Tular.getRef(), may be empty
    customer: { email: body.email, name: body.name },
    checkout_ref: order.id,
    reserve: true,
  }),
});
const quote = await res.json();
// quote.total = final price (rupiah, whole number)
// quote.quote_id = store it on your order, used again after payment
```

Create the invoice at your payment gateway for `quote.total`. Never use a price that came from the browser.

Just want to see the math without holding a slot? Drop `reserve`. That is safe to call from the widget with the public key.

## 6. Record the order after a successful payment

When the payment gateway tells you a payment succeeded through a webhook, **verify the webhook signature first** as the gateway's docs describe, then call `POST /v1/conversions`. `order_id` is the key, so if the webhook is delivered twice, Tular will not record it twice.

### Midtrans

```js
// POST /webhooks/midtrans, pseudo-code
const n = await req.json();
// 1. verify signature_key as the Midtrans docs describe
if (!(n.transaction_status === "settlement" || n.transaction_status === "capture")) return ok();
const order = await db.orders.get(n.order_id);

await fetch("https://tular.brianarfi.com/v1/conversions", {
  method: "POST",
  headers: { Authorization: `Bearer ${process.env.TULAR_SK}`, "Content-Type": "application/json" },
  body: JSON.stringify({
    order_id: n.order_id,
    quote_id: order.tularQuoteId,
    amount_paid: Math.round(Number(n.gross_amount)),   // "199000.00" becomes 199000
    customer: { email: order.email, name: order.name },
    product_name: order.productName,
  }),
});
```

### Xendit

```js
// POST /webhooks/xendit, pseudo-code
// 1. check that the x-callback-token header equals your webhook token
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
// Field names in the Mayar payload can differ per transaction type, check the Mayar docs and your real webhook.
const n = await req.json();
// 1. verify the webhook as the Mayar docs describe
// 2. make sure the status is a successful payment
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

The response contains `share_kit` and `share_token` when the buyer was automatically enrolled as an affiliate. Store `share_token` on your order, it is used in the next step.

If you do not use `quote_id` (for example a payment outside your checkout), send `code` and `ref` directly. Tular validates them and uses the promo slot.

## 7. Show the share card

On the thank-you page, show the share card using that token:

```html
<script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>
<div data-tular-share data-token="SHARE_TOKEN_FROM_THE_ORDER"></div>
```

The buyer sees a ready-to-send message and buttons for WhatsApp, Telegram, X and Copy. Full examples are at `/demo` and `/demo/thank-you`.

## 8. Record orders by hand

No backend? There are two ways:

- **Panel**: the **Orders** menu, fill in the manual order form (order number, amount, buyer email, code or ref if any).
- **AI through MCP**: say "record order INV-102, Rp199,000, for Budi, email budi@example.com, using code KOMUNITAS10". The AI calls `record_conversion`.

## 9. Test before going live

Check the math without holding a slot:

```bash
curl -s https://tular.brianarfi.com/v1/quote \
  -H "Authorization: Bearer tular_pk_..." \
  -H "Content-Type: application/json" \
  -d '{"subtotal": 499000, "code": "KOMUNITAS10"}'
```

Then record one test order (order number `TEST-1`), check it shows up in the panel, and refund it from the panel when you are done.

## 10. When something goes wrong

| Symptom | Usual cause |
|---|---|
| 401 `unauthorized` | wrong key, revoked key, or a missing `Bearer ` prefix |
| 403 `reserve_requires_secret_key` | `reserve: true` was called from the browser; move it to the server |
| 402 `limit_exceeded` | a plan limit was reached (sites, active promos); upgrade or archive old promos |
| Slots do not go down | `reserve` was not used, or the order was not recorded through `/v1/conversions` |
| No commission shows up | the order has no `ref` or affiliate code, or the program is not active |
| Widget does not show | check the browser console; `data-key` is empty, or your site's origin is not in the allowed origins list in Settings |

Full endpoint reference: [/docs/api](/docs/api). For AI agents: [/llms-full.txt](/llms-full.txt).

Indonesian version: [/docs](/docs).
