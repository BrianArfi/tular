-- Server-side blog (feature flag TULAR_BLOG_DIR). Global content, not site-scoped.
CREATE TABLE blog_posts (
    id TEXT PRIMARY KEY,
    lang TEXT NOT NULL CHECK (lang IN ('id', 'en')),
    slug TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    primary_keyword TEXT NOT NULL DEFAULT '',
    keywords_json TEXT NOT NULL DEFAULT '[]',
    pillar TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'guide',
    intent TEXT NOT NULL DEFAULT 'informational',
    angle TEXT NOT NULL DEFAULT '',
    outline_json TEXT NOT NULL DEFAULT '[]',
    link_slugs_json TEXT NOT NULL DEFAULT '[]',
    body_md TEXT NOT NULL DEFAULT '',
    faq_json TEXT NOT NULL DEFAULT '[]',
    tags_json TEXT NOT NULL DEFAULT '[]',
    word_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'planned' CHECK (status IN ('planned', 'drafted', 'ready', 'held')),
    hold_reason TEXT,
    gate_json TEXT,
    publish_at INTEGER,
    model TEXT,
    -- batch run that currently owns the post (NULL = free to be generated)
    run_id TEXT,
    gen_attempts INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (lang, slug)
);
CREATE INDEX blog_posts_public ON blog_posts (lang, status, publish_at);

CREATE TABLE blog_runs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL CHECK (kind IN ('plan', 'generate', 'judge', 'regen')),
    lang TEXT,
    batch_id TEXT,
    -- submitted (batch in flight), collected (batch done), ok, failed
    status TEXT NOT NULL DEFAULT 'ok',
    request_count INTEGER NOT NULL DEFAULT 0,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    cache_read_tokens INTEGER NOT NULL DEFAULT 0,
    cache_write_tokens INTEGER NOT NULL DEFAULT 0,
    cost_usd REAL NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    ended_at INTEGER,
    error TEXT
);
CREATE INDEX blog_runs_open ON blog_runs (status, batch_id);
