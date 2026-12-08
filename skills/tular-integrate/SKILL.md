---
name: tular-integrate
description: Integrate Tular (first-N-buyers promo slots, stackable codes, 2-level referral) into a user website on any stack. Use for early-bird pricing, promo codes, referral or affiliate links, "pasang Tular", "integrasi Tular", "promo 50 orang pertama".
---

# tular-integrate

Wire Tular into an existing website: widget in the browser, quote and conversion calls on the server, a share card on the thank-you page. Tular only does pricing and bookkeeping. It never touches payments.

Reference: https://tular.brianarfi.com/llms-full.txt (fetch it if you need exact fields). Indonesian guide: https://tular.brianarfi.com/docs.

## Hard rules

- `tular_sk_` and `tular_ak_` keys NEVER go into browser code, HTML, client bundles, `NEXT_PUBLIC_*` variables, public repos or logs. Only `tular_pk_` is browser-safe.
- The amount charged always comes from the server-side quote `total`, never from browser input.
- Do not paste keys the user gives you into files that are committed. Put them in the environment file that the project already uses and that is git-ignored, and show the user the variable names.
- Money is an integer in minor units (IDR: Rp199.000 is `199000`). Percent values are basis points (`1000` is 10%).

## Steps

1. **Detect the stack.** Look for `package.json` (Next.js, Express, Nuxt, Astro), `composer.json` (Laravel, WordPress plugins), `requirements.txt` or `pyproject.toml`, `go.mod`, `Gemfile`, or plain `.html`. Find where checkout happens and where the payment gateway webhook is handled (Midtrans, Xendit, Mayar, or others). Tell the user in one or two lines what you found.
2. **Ask for what you need**, only what is missing:
   - the site's public key `tular_pk_...` (browser) and secret key `tular_sk_...` (server). Ask the user for them, or create them yourself with the MCP tool `create_api_key` (kind pk or sk) if you are connected with an account key. They are also in the panel menu Key dan widget (Keys and widget). If the user has no account, send them to https://tular.brianarfi.com/login.
   - the promo ID (`prm_...`) if they want a slots counter.
   - if the Tular MCP is connected, you can call `whoami` and `list_promos` yourself instead of asking.
3. **Widget (browser).** Add before `</body>` of the sales page:

   ```html
   <script src="https://tular.brianarfi.com/w.js" data-key="tular_pk_..." defer></script>
   ```

   Optional elements: `<span data-tular-slots="prm_...">` for the remaining slots, `<div data-tular-code-box data-subtotal="499000" data-sku="...">` for a promo code box. Read the buyer's code and referral with `Tular.getRef()` and the code box event `tular:quote`, and send them to your server with the checkout request.
4. **Server quote.** In the checkout handler, before creating the payment, call `POST https://tular.brianarfi.com/v1/quote` with `Authorization: Bearer $TULAR_SK`, body `{items | subtotal, code, ref, customer, checkout_ref: <your order id>, reserve: true}`. Charge `total`. Save `quote_id` on the order. Handle `rejected` (show the reason) and a 4xx without losing the sale: fall back to the normal price if Tular is unreachable.
5. **Server conversion.** In the payment webhook, after verifying the gateway signature and confirming the status is paid, call `POST /v1/conversions` with `{order_id, quote_id, amount_paid, customer: {email, name, phone}, product_name}`. It is idempotent by `order_id`, so retries are safe. Save `share_token` from the response on the order.
6. **Share card.** On the thank-you page add the widget script and `<div data-tular-share data-token="{{share_token}}"></div>`. Without a backend, tell the user to record orders in the panel or through MCP `record_conversion`, and skip steps 4 and 5.
7. **Test.**
   - Preview quote with the public key: `curl -s https://tular.brianarfi.com/v1/quote -H "Authorization: Bearer tular_pk_..." -H "Content-Type: application/json" -d '{"subtotal":499000,"code":"CODE"}'`.
   - Run the checkout with a test order, confirm the conversion appears in the panel, then refund it (`POST /v1/conversions/{id}/refund`) so it does not count.
   - Check that no `tular_sk_` or `tular_ak_` string appears in any browser-served file: search the repo and the built output for `tular_sk_` and `tular_ak_`.
8. **Report** what you changed (files), which environment variables the user must set (`TULAR_SK`), and what is left for them (create promos, set the program, add the webhook URL at the gateway).

## Optional: set up promos for the user

If the Tular MCP is connected with an account key, offer to create the promo, code and program with `create_promo`, `create_codes`, `update_program`. Confirm the numbers with the user first (price, slots, percentages) and repeat them back.

## Common mistakes

- Calling `reserve: true` from the browser: it returns 403 `reserve_requires_secret_key`.
- Using a new `checkout_ref` on every retry: reuse the order id so a slot is not held twice.
- Recording the conversion before the payment is confirmed.
- Sending `amount_paid` as a string with decimals (`"199000.00"`): convert to an integer.
