# Blog engine (optional, off by default)

Tular can run its own blog. Articles are written by the Claude API on your server, checked, stocked up front and released one per language per day by the clock. No scheduler, no cron: a post is public when its status is `ready` and its `publish_at` time has passed.

Everything is behind one switch. Without `TULAR_BLOG_DIR` the blog routes return 404 and `tular blog ...` exits with "blog disabled". `/sitemap.xml` and `/robots.txt` always work (without posts when the blog is off).

## Turn it on

1. Make a data directory and mount it read-only into the container:

   ```
   blog/
     strategy.id.md        audience, pillars (1. Name (25%): ...), content rules ("## Aturan isi")
     strategy.en.md        same in English ("## Content rules")
     facts.md              product fact sheet; the only source of numbers about the product
     competitors.txt       optional, one name per line; banned in articles
     voice/panduan_bahasa_id.md   optional Indonesian voice guide (used in the ID prompts)
     voice/rules.json             optional lint rules, see below
     voice/kalke_idiom.json       optional calque rules
   ```

2. Set the environment:

   | Variable | Default | Meaning |
   |---|---|---|
   | `TULAR_BLOG_DIR` | unset = off | path of the data dir |
   | `ANTHROPIC_API_KEY` | | needed by plan, generate and gate (never by the public site) |
   | `TULAR_BLOG_MODEL` | `claude-opus-5-5` | model for every call |
   | `TULAR_BLOG_BUDGET_USD` | `75` | total spend ceiling, enforced before each stage |
   | `TULAR_ANTHROPIC_BASE_URL` | `https://api.anthropic.com` | API base (tests point it at a mock) |
   | `TULAR_BLOG_PRICE_IN`, `TULAR_BLOG_PRICE_OUT` | | USD per million tokens, required only for a model the price table does not know |
   | `TULAR_INDEXNOW_KEY` | unset | enables `/<key>.txt` and `tular blog ping` (letters, digits, hyphen) |
   | `TULAR_BASE_URL` | | used for every absolute URL (canonical, sitemap, feed) |

## Pipeline

```
tular blog run --lang both --count 180 --start 2026-12-08
```

`run` is plan, generate (one Message Batch, waits), gate, schedule, and prints the cost. It is resumable: stages already done for a language are skipped. The stages are also separate commands:

| Command | What it does |
|---|---|
| `blog status [--json] [--alert-days N]` | posts by language and status, spend, days of stock, next 7 titles; exit code 3 when a language has fewer than N days of stock |
| `blog plan --lang id\|en --count N` | editorial plan in chunks of 30; slugs and primary keywords are deduplicated in code; pillar shares follow the strategy file |
| `blog generate [--lang] [--limit N] [--direct] [--wait]` | write planned posts; a batch by default (`blog collect` later), `--direct` for single calls |
| `blog collect` | fetch results of every open batch, safe to repeat |
| `blog gate [--lang] [--limit N] [--batch]` | lint, judge, fix loop: `ready` or `held` |
| `blog schedule [--lang] [--start YYYY-MM-DD] [--time 07:00]` | one slot per language per day (WIB), pillars interleaved |
| `blog export --lang L [--status S] --dir D`, `blog import --dir D [--status S]` | round trip through `.md` files with front matter |
| `blog hold <id> --reason R`, `blog unhold <id> [--reslot]` | take a post offline, bring it back |
| `blog ping` | IndexNow for posts that went live in the last 26 hours |

### The gate

1. Lint (deterministic): 1,000 to 1,900 words, title at most 65 characters containing the primary keyword, meta description 110 to 160, 4 to 7 H2, 3 to 5 FAQ items, no em or en dash, no raw HTML or images, internal links only to allowed site URLs or other posts of the same language, no competitor names. Indonesian posts also run `voice/rules.json` and `voice/kalke_idiom.json` with the semantics of Brian's `id_gate.py` (per-line matching, heading/prose scopes, severity per scope, `requires: casual`, the `lo_density` metric). Python-only regex syntax is translated; a rule that cannot compile is listed as skipped in the gate output.
2. Judge (Claude): Indonesian needs `natural`, score 4 or more, no calques, no factual risks; English needs score 4 or more and no factual risks.
3. Fix loop: replace each quoted passage with its fix when the quote occurs exactly once, re-lint and re-judge; still failing, regenerate once with the notes; still failing, `held` with the reason. The judge JSON is kept in `gate_json`.

### Cost

Prices are in code (`claude-opus-5-5`: input $4 per million, output $20, cache write 1.25x input, cache read $0.20; batches are 50%). Before each stage the engine estimates the cost and refuses when spend so far plus the estimate would pass `TULAR_BLOG_BUDGET_USD`. Every run is a row in `blog_runs` with tokens and cost.

## What the site serves

| Route | |
|---|---|
| `/blog`, `/blog/page/{n}`, `/en/blog`, `/en/blog/page/{n}` | index, 20 per page, newest first |
| `/blog/{slug}`, `/en/blog/{slug}` | article with TOC, FAQ, call to action, related posts |
| `/blog/{slug}.md`, `/en/blog/{slug}.md` | markdown with front matter, for agents |
| `/blog/feed.xml`, `/en/blog/feed.xml` | RSS 2.0, latest 30 |
| `/sitemap.xml`, `/robots.txt` | all public pages with hreflang alternates, public posts with lastmod |
| `/llms.txt`, `/llms-full.txt` | the static text plus a Blog section with the latest 20 posts per language |
| `/<TULAR_INDEXNOW_KEY>.txt` | IndexNow key file |
| `/admin/blog` | stock, schedule, held posts, Hold and Unhold (admin only) |

Pages carry canonical, Open Graph, Twitter card and JSON-LD (BlogPosting, BreadcrumbList, FAQPage; CollectionPage on indexes). The JSON-LD blocks are data, not scripts, so the strict CSP (`script-src 'self'`) is unchanged.

## Data model

`blog_posts` (one row per article, `UNIQUE(lang, slug)`) and `blog_runs` (one row per API stage or batch). Both are global content, not site-scoped, so the per-site rule does not apply.
