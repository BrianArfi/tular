# Security policy

## Reporting a vulnerability

Please report security issues privately through GitHub security advisories:

https://github.com/BrianArfi/tular/security/advisories/new

Do not open a public issue for a vulnerability. Include what you found, how to reproduce it, and the version or commit. You can expect an acknowledgement within a few days. We will keep you updated while we fix it and credit you in the advisory if you want.

## Scope

In scope: the Tular server, the REST API and MCP server, the web panel and affiliate portal, the widget (`widget/w.js`), and the self-host configuration.

Particularly interesting: cross-tenant data access (one site reading another site's data), slot overselling or race conditions in promo reservation, authentication and session flaws, CSRF, SSRF through webhook URLs, key or secret leakage, and anything that exposes encrypted payout details.

Out of scope: findings that need a compromised server or a leaked `TULAR_SECRET_KEY`, missing rate limits on authenticated low-risk endpoints, and reports from automated scanners without a demonstrated impact.

## Handling secrets

- Never commit `tular_sk_` or `tular_ak_` keys or `TULAR_SECRET_KEY`.
- If a key leaks, revoke it in the panel and create a new one. If `TULAR_SECRET_KEY` leaks on a self-hosted instance, rotate it and re-enter encrypted data such as payout details and webhook secrets.

## Supported versions

Only the latest release on the default branch receives security fixes.
