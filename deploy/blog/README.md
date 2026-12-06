# Blog runbook (server)

Feature description for self-hosters: `docs/BLOG.md`. This file is the checklist for the hosted site.

## 1. Data directory

```
~/tular/blog/
  strategy.id.md  strategy.en.md  facts.md  competitors.txt
  voice/panduan_bahasa_id.md  voice/rules.json  voice/kalke_idiom.json
```

Copy the editorial files and Brian's voice files from the workstation (the voice files are not in the repo):

```bash
ssh server 'mkdir -p ~/tular/blog/voice'
scp strategy.id.md strategy.en.md facts.md competitors.txt server:~/tular/blog/
scp panduan_bahasa_id.md rules.json kalke_idiom.json server:~/tular/blog/voice/
```

The container mounts the directory read-only (`/blog`). The CLI reads the files on every command, so edits to `facts.md` or the strategy files need no restart. The public pages do not read them.

## 2. Environment

- `docker-compose.snippet.yml` in this folder: volume `~/tular/blog:/blog:ro`, `TULAR_BLOG_DIR=/blog`.
- `ANTHROPIC_API_KEY` goes in the server's secrets env file (never in the compose file, never in git).
- Optional: `TULAR_BLOG_BUDGET_USD` (default 75), `TULAR_BLOG_MODEL`, `TULAR_INDEXNOW_KEY`.
- `docker compose -f docker-compose.prod.yml up -d` to apply. The migration (`blog_posts`, `blog_runs`) runs on start.

## 3. Stock up six months

180 posts per language, first slot the day after you start:

```bash
docker exec tular tular blog run --lang both --count 180 --start 2026-12-08
```

It plans (6 chunks of 30 per language), submits one Message Batch per language, waits (polls every 60 s, can take up to a few hours), gates, schedules and prints the cost. Keep the terminal alive with `tmux` or `nohup`. If it is interrupted, run the same command again: it resumes (open batches are collected, finished stages are skipped).

Check at any time:

```bash
docker exec tular tular blog status
docker exec tular tular blog status --json
```

Expect roughly $25 to $45 for 360 posts at the default model; the budget guard stops the run before it goes past `TULAR_BLOG_BUDGET_USD` and prints the numbers.

## 4. Daily operation

Nothing to do. One post per language goes live at 07:00 WIB; the cron in `crontab.txt` pings IndexNow at 07:05 and writes a Monday stock report (exit code 3 and an `ALERT` line when under 21 days remain). Install it with `crontab -e`.

Top up when the report warns: `docker exec tular tular blog run --lang both --count <new total> --start <day after the last slot>`. `count` is the total number of posts per language you want to exist, so it plans only the difference.

## 5. When held posts pile up

`blog status` shows the number held; `/admin/blog` lists them with the reason.

- Reason `refusal: ...` or `max_tokens twice`: the model could not write it. Plan a replacement post (`blog plan`, then `blog generate`); the held row can stay as a record.
- Reason starts with `lint:` or `judge score`: read the reason, then either
  - fix it locally: `blog export --lang id --status held --dir /tmp/held`, edit, run Brian's official gate on the files, `blog import --dir /tmp/held --status ready`, `blog schedule`;
  - or `blog unhold <id> --reslot` after a manual fix.
- A pile of the same reason means the prompt or a rule needs attention; fix that first, then `blog gate` again on a few drafted posts before releasing the rest.

Take a live post down at once: `blog hold <id> --reason "..."` or the Hold button in `/admin/blog` (it disappears from pages, feed, sitemap and llms.txt immediately).

## 6. Budget

Total spend is the sum of `blog_runs.cost_usd` (see `blog status`). A 180 + 180 run is dominated by the article batch (output tokens at half price) plus the judge pass. Raise `TULAR_BLOG_BUDGET_USD` only on purpose; the guard is there so a loop or a wrong `--count` cannot spend more than planned.
