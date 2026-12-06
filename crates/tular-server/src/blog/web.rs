//! Public blog pages, feed, markdown twins, sitemap, robots, llms.txt section, IndexNow key,
//! and the small admin page. Everything is server-rendered; blog routes 404 when the blog is off.
use super::{
    BlogCfg, blog_prefix, cli,
    md::{self, TocItem},
    store::{self, Faq, Post},
};
use crate::{
    app::AppState,
    error::{AppError, AppResult},
    web::{
        auth::SessionUser,
        panel::{Nav, nav_for},
        render,
    },
};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use tular_core::{Error, Locale, Tr, time};

const PAGE_SIZE: i64 = 20;
const SHORT_CACHE: &str = "public, max-age=300, must-revalidate";
const ARTICLE_CACHE: &str = "public, max-age=3600";
const TZ: &str = "Asia/Jakarta";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/blog", get(index_id))
        .route("/blog/page/{n}", get(page_id))
        .route("/blog/feed.xml", get(feed_id))
        .route("/blog/{slug}", get(post_id))
        .route("/en/blog", get(index_en))
        .route("/en/blog/page/{n}", get(page_en))
        .route("/en/blog/feed.xml", get(feed_en))
        .route("/en/blog/{slug}", get(post_en))
        .route("/sitemap.xml", get(sitemap))
        .route("/robots.txt", get(robots))
        .route("/admin/blog", get(admin_index))
        .route("/admin/blog/{id}/hold", post(admin_hold))
        .route("/admin/blog/{id}/unhold", post(admin_unhold))
        .route("/admin/blog/{id}/preview", get(admin_preview))
}

fn not_found() -> AppError {
    AppError::from(Error::NotFound)
}

fn blog(st: &AppState) -> AppResult<&BlogCfg> {
    st.blog.as_deref().ok_or_else(not_found)
}

fn base(st: &AppState) -> String {
    st.cfg.base_url.trim_end_matches('/').to_string()
}

fn locale(lang: &str) -> Locale {
    if lang == "en" { Locale::En } else { Locale::Id }
}

fn lang_static(lang: &str) -> &'static str {
    if lang == "en" { "en" } else { "id" }
}

fn with_cache(mut r: Response, v: &'static str) -> Response {
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(v));
    r
}

fn text_response(ct: &'static str, body: String, cache: &'static str) -> Response {
    with_cache(
        ([(header::CONTENT_TYPE, HeaderValue::from_static(ct))], body).into_response(),
        cache,
    )
}

// ------------------------------------------------------------------ view models

/// What the shared public header and footer read.
pub struct BMeta {
    pub lang: &'static str,
    pub path_id: String,
    pub path_en: String,
    pub base_url: String,
}

pub struct Head {
    pub title: String,
    pub description: String,
    pub canonical: String,
    pub og_type: &'static str,
    pub og_image: String,
    pub locale: &'static str,
    /// (hreflang, url); empty when the page has no twin.
    pub alternates: Vec<(String, String)>,
    pub jsonld: Vec<String>,
    pub rss: String,
    pub noindex: bool,
}

pub struct Card {
    pub title: String,
    pub description: String,
    pub href: String,
    pub date: String,
    pub iso: String,
    pub pillar: String,
    pub minutes: String,
}

pub struct FaqView {
    pub q: String,
    pub a: String,
}

fn card(p: &Post, tr: Tr) -> Card {
    let at = p.publish_at.unwrap_or(p.created_at);
    Card {
        title: p.title.clone(),
        description: p.description.clone(),
        href: format!("{}/{}", blog_prefix(&p.lang), p.slug),
        date: tr.date(at, TZ),
        iso: iso_day(at),
        pillar: p.pillar.clone(),
        minutes: tr.tf1(
            "blog.read_min",
            "n",
            &md::reading_minutes(p.word_count).to_string(),
        ),
    }
}

fn iso_day(ts: i64) -> String {
    super::schedule::wib_day(ts).to_string()
}

/// JSON for an inline `ld+json` block; `<` is escaped so the data can never close the tag.
fn ld(v: &Value) -> String {
    v.to_string().replace('<', "\\u003c")
}

fn og_image(base: &str, lang: &str) -> String {
    format!("{base}/static/img/landing/panel-overview-{lang}.webp")
}

fn breadcrumbs(items: &[(&str, String)]) -> Value {
    json!({
        "@context": "https://schema.org",
        "@type": "BreadcrumbList",
        "itemListElement": items.iter().enumerate().map(|(i, (name, url))| json!({
            "@type": "ListItem", "position": i + 1, "name": name, "item": url
        })).collect::<Vec<_>>()
    })
}

fn org(base: &str) -> Value {
    json!({"@type": "Organization", "name": "Tular", "url": base})
}

// ------------------------------------------------------------------ index

#[derive(Template)]
#[template(path = "blog/index.html")]
struct IndexPage {
    m: BMeta,
    h: Head,
    tr: Tr,
    cards: Vec<Card>,
    pages: i64,
    newer: Option<String>,
    older: Option<String>,
    feed_href: String,
    page_text: String,
}

async fn index_page(st: &AppState, lang: &str, n: i64) -> AppResult<Response> {
    blog(st)?;
    let lang = lang_static(lang);
    let tr = Tr::new(locale(lang));
    let now = time::now();
    let total = store::public_count(&st.db, lang, now).await?;
    let pages = ((total + PAGE_SIZE - 1) / PAGE_SIZE).max(1);
    if n < 1 || n > pages {
        return Err(not_found());
    }
    let posts = store::public_page(&st.db, lang, now, PAGE_SIZE, (n - 1) * PAGE_SIZE).await?;
    let b = base(st);
    let prefix = blog_prefix(lang);
    let path = if n == 1 {
        prefix.to_string()
    } else {
        format!("{prefix}/page/{n}")
    };
    let url = format!("{b}{path}");
    let alternates = if n == 1 {
        vec![
            ("id".to_string(), format!("{b}/blog")),
            ("en".to_string(), format!("{b}/en/blog")),
            ("x-default".to_string(), format!("{b}/blog")),
        ]
    } else {
        vec![]
    };
    let title = tr.t("blog.meta.title");
    let desc = tr.t("blog.meta.description");
    let home = if lang == "en" {
        format!("{b}/en")
    } else {
        format!("{b}/")
    };
    let collection = json!({
        "@context": "https://schema.org",
        "@type": "CollectionPage",
        "name": tr.t("blog.title"),
        "description": desc,
        "url": url,
        "inLanguage": lang,
        "isPartOf": {"@type": "WebSite", "name": "Tular", "url": b},
        "publisher": org(&b),
    });
    let crumbs = breadcrumbs(&[
        (&tr.t("blog.crumb.home"), home),
        (&tr.t("blog.title"), format!("{b}{prefix}")),
    ]);
    let page = IndexPage {
        m: BMeta {
            lang,
            path_id: "/blog".into(),
            path_en: "/en/blog".into(),
            base_url: b.clone(),
        },
        h: Head {
            title: title.clone(),
            description: desc,
            canonical: url,
            og_type: "website",
            og_image: og_image(&b, lang),
            locale: if lang == "en" { "en_US" } else { "id_ID" },
            alternates,
            jsonld: vec![ld(&collection), ld(&crumbs)],
            rss: format!("{b}{prefix}/feed.xml"),
            noindex: false,
        },
        cards: posts.iter().map(|p| card(p, tr)).collect(),
        pages,
        newer: (n > 1).then(|| {
            if n == 2 {
                prefix.to_string()
            } else {
                format!("{prefix}/page/{}", n - 1)
            }
        }),
        older: (n < pages).then(|| format!("{prefix}/page/{}", n + 1)),
        feed_href: format!("{prefix}/feed.xml"),
        page_text: tr.tf2(
            "blog.page_n",
            "n",
            &n.to_string(),
            "total",
            &pages.to_string(),
        ),
        tr,
    };
    Ok(with_cache(render(page)?.into_response(), SHORT_CACHE))
}

async fn index_id(State(st): State<AppState>) -> AppResult<Response> {
    index_page(&st, "id", 1).await
}
async fn index_en(State(st): State<AppState>) -> AppResult<Response> {
    index_page(&st, "en", 1).await
}
async fn page_id(State(st): State<AppState>, Path(n): Path<i64>) -> AppResult<Response> {
    if n == 1 {
        return Ok(Redirect::permanent("/blog").into_response());
    }
    index_page(&st, "id", n).await
}
async fn page_en(State(st): State<AppState>, Path(n): Path<i64>) -> AppResult<Response> {
    if n == 1 {
        return Ok(Redirect::permanent("/en/blog").into_response());
    }
    index_page(&st, "en", n).await
}

// ------------------------------------------------------------------ article

#[derive(Template)]
#[template(path = "blog/post.html")]
struct PostPage {
    m: BMeta,
    h: Head,
    tr: Tr,
    title: String,
    date: String,
    iso: String,
    minutes: String,
    pillar: String,
    toc: Vec<TocItem>,
    body: String,
    faq: Vec<FaqView>,
    related: Vec<Card>,
    prev: Option<Card>,
    next: Option<Card>,
    index_href: String,
    connect_href: String,
    demo_href: String,
    md_href: String,
    preview: bool,
}

async fn build_post_page(st: &AppState, p: &Post, now: i64, preview: bool) -> AppResult<PostPage> {
    let lang = lang_static(&p.lang);
    let tr = Tr::new(locale(lang));
    let b = base(st);
    let prefix = blog_prefix(lang);
    let url = format!("{b}{prefix}/{}", p.slug);
    let rendered = md::render(&p.body_md);
    let faq: Vec<Faq> = p.faq();
    let at = p.publish_at.unwrap_or(p.created_at);
    let modified = p.updated_at.max(at);
    let home = if lang == "en" {
        format!("{b}/en")
    } else {
        format!("{b}/")
    };
    let image = og_image(&b, lang);
    let posting = json!({
        "@context": "https://schema.org",
        "@type": "BlogPosting",
        "headline": p.title,
        "description": p.description,
        "datePublished": time::to_rfc3339(at),
        "dateModified": time::to_rfc3339(modified),
        "inLanguage": lang,
        "author": org(&b),
        "publisher": org(&b),
        "mainEntityOfPage": {"@type": "WebPage", "@id": url},
        "image": image,
        "articleSection": p.pillar,
        "keywords": p.tags().join(", "),
        "wordCount": p.word_count,
    });
    let crumbs = breadcrumbs(&[
        (&tr.t("blog.crumb.home"), home),
        (&tr.t("blog.title"), format!("{b}{prefix}")),
        (&p.title, url.clone()),
    ]);
    let mut jsonld = vec![ld(&posting), ld(&crumbs)];
    if !faq.is_empty() {
        jsonld.push(ld(&json!({
            "@context": "https://schema.org",
            "@type": "FAQPage",
            "mainEntity": faq.iter().map(|f| json!({
                "@type": "Question", "name": f.q,
                "acceptedAnswer": {"@type": "Answer", "text": f.a}
            })).collect::<Vec<_>>()
        })));
    }
    let related = store::related(&st.db, p, now, 3).await?;
    let (older, newer) = store::neighbours(&st.db, p, now).await?;
    let suffix_title = if p.title.chars().count() + 8 <= 70 {
        format!("{} | Tular", p.title)
    } else {
        p.title.clone()
    };
    Ok(PostPage {
        m: BMeta {
            lang,
            path_id: "/blog".into(),
            path_en: "/en/blog".into(),
            base_url: b.clone(),
        },
        h: Head {
            title: suffix_title,
            description: p.description.clone(),
            canonical: url,
            og_type: "article",
            og_image: image,
            locale: if lang == "en" { "en_US" } else { "id_ID" },
            alternates: vec![],
            jsonld,
            rss: format!("{b}{prefix}/feed.xml"),
            noindex: preview,
        },
        title: p.title.clone(),
        date: tr.date(at, TZ),
        iso: iso_day(at),
        minutes: tr.tf1(
            "blog.read_min",
            "n",
            &md::reading_minutes(p.word_count).to_string(),
        ),
        pillar: p.pillar.clone(),
        toc: rendered.toc,
        body: rendered.html,
        faq: faq
            .into_iter()
            .map(|f| FaqView { q: f.q, a: f.a })
            .collect(),
        related: related.iter().map(|r| card(r, tr)).collect(),
        prev: older.as_ref().map(|r| card(r, tr)),
        next: newer.as_ref().map(|r| card(r, tr)),
        index_href: prefix.to_string(),
        connect_href: if lang == "en" {
            "/en#connect".into()
        } else {
            "/#connect".into()
        },
        demo_href: if lang == "en" {
            "/en/demo".into()
        } else {
            "/demo".into()
        },
        md_href: format!("{prefix}/{}.md", p.slug),
        preview,
        tr,
    })
}

fn markdown_twin(st: &AppState, p: &Post) -> String {
    let b = base(st);
    let at = p.publish_at.unwrap_or(p.created_at);
    let mut s = format!(
        "---\ntitle: {}\nurl: {b}{}/{}\ndate: {}\nlang: {}\n---\n\n# {}\n\n{}\n",
        serde_json::to_string(&p.title).unwrap_or_default(),
        blog_prefix(&p.lang),
        p.slug,
        iso_day(at),
        p.lang,
        p.title,
        p.body_md.trim()
    );
    let faq = p.faq();
    if !faq.is_empty() {
        s.push_str("\n## FAQ\n");
        for f in faq {
            s.push_str(&format!("\n### {}\n\n{}\n", f.q, f.a));
        }
    }
    s
}

async fn post_page(st: &AppState, lang: &str, slug: &str) -> AppResult<Response> {
    blog(st)?;
    let lang = lang_static(lang);
    let now = time::now();
    if let Some(s) = slug.strip_suffix(".md") {
        let p = store::public_by_slug(&st.db, lang, s, now)
            .await?
            .ok_or_else(not_found)?;
        return Ok(text_response(
            "text/markdown; charset=utf-8",
            markdown_twin(st, &p),
            ARTICLE_CACHE,
        ));
    }
    let p = store::public_by_slug(&st.db, lang, slug, now)
        .await?
        .ok_or_else(not_found)?;
    let page = build_post_page(st, &p, now, false).await?;
    Ok(with_cache(render(page)?.into_response(), ARTICLE_CACHE))
}

async fn post_id(State(st): State<AppState>, Path(slug): Path<String>) -> AppResult<Response> {
    post_page(&st, "id", &slug).await
}
async fn post_en(State(st): State<AppState>, Path(slug): Path<String>) -> AppResult<Response> {
    post_page(&st, "en", &slug).await
}

// ------------------------------------------------------------------ feed

pub fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\r' | '\t') => {}
            c => o.push(c),
        }
    }
    o
}

fn rfc2822(ts: i64) -> String {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let t = jiff::Timestamp::from_second(ts).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    let dt = jiff::tz::TimeZone::UTC.to_datetime(t);
    let wd = dt.date().weekday().to_monday_zero_offset() as usize;
    format!(
        "{}, {} {} {} {:02}:{:02}:{:02} +0000",
        DAYS[wd.min(6)],
        dt.day(),
        MONTHS[(dt.month().clamp(1, 12) - 1) as usize],
        dt.year(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

async fn feed(st: &AppState, lang: &str) -> AppResult<Response> {
    blog(st)?;
    let lang = lang_static(lang);
    let tr = Tr::new(locale(lang));
    let now = time::now();
    let posts = store::public_recent(&st.db, lang, now, 30).await?;
    let b = base(st);
    let prefix = blog_prefix(lang);
    let mut x = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss version=\"2.0\" xmlns:atom=\"http://www.w3.org/2005/Atom\">\n<channel>\n",
    );
    x.push_str(&format!(
        "<title>{}</title>\n",
        xml_escape(&tr.t("blog.feed.title"))
    ));
    x.push_str(&format!(
        "<link>{}</link>\n",
        xml_escape(&format!("{b}{prefix}"))
    ));
    x.push_str(&format!(
        "<description>{}</description>\n",
        xml_escape(&tr.t("blog.feed.description"))
    ));
    x.push_str(&format!("<language>{lang}</language>\n"));
    let last = posts.first().and_then(|p| p.publish_at).unwrap_or(now);
    x.push_str(&format!(
        "<lastBuildDate>{}</lastBuildDate>\n",
        rfc2822(last)
    ));
    x.push_str(&format!(
        "<atom:link href=\"{}\" rel=\"self\" type=\"application/rss+xml\"/>\n",
        xml_escape(&format!("{b}{prefix}/feed.xml"))
    ));
    for p in &posts {
        let link = format!("{b}{prefix}/{}", p.slug);
        x.push_str("<item>\n");
        x.push_str(&format!("<title>{}</title>\n", xml_escape(&p.title)));
        x.push_str(&format!("<link>{}</link>\n", xml_escape(&link)));
        x.push_str(&format!(
            "<guid isPermaLink=\"true\">{}</guid>\n",
            xml_escape(&link)
        ));
        x.push_str(&format!(
            "<pubDate>{}</pubDate>\n",
            rfc2822(p.publish_at.unwrap_or(p.created_at))
        ));
        x.push_str(&format!(
            "<description>{}</description>\n",
            xml_escape(&p.description)
        ));
        if !p.pillar.is_empty() {
            x.push_str(&format!("<category>{}</category>\n", xml_escape(&p.pillar)));
        }
        x.push_str("</item>\n");
    }
    x.push_str("</channel>\n</rss>\n");
    Ok(text_response(
        "application/rss+xml; charset=utf-8",
        x,
        SHORT_CACHE,
    ))
}

async fn feed_id(State(st): State<AppState>) -> AppResult<Response> {
    feed(&st, "id").await
}
async fn feed_en(State(st): State<AppState>) -> AppResult<Response> {
    feed(&st, "en").await
}

// ------------------------------------------------------------------ sitemap, robots

/// Static public pages that exist in both languages: (id path, en path).
const PAIRS: [(&str, &str); 5] = [
    ("/", "/en"),
    ("/demo", "/en/demo"),
    ("/docs", "/en/docs"),
    ("/docs/mcp", "/en/docs/mcp"),
    ("/privacy", "/en/privacy"),
];
const TERMS: (&str, &str) = ("/terms", "/en/terms");

fn url_entry(loc: &str, lastmod: Option<&str>, alts: &[(&str, String)]) -> String {
    let mut s = format!("<url><loc>{}</loc>", xml_escape(loc));
    if let Some(l) = lastmod {
        s.push_str(&format!("<lastmod>{l}</lastmod>"));
    }
    for (hl, href) in alts {
        s.push_str(&format!(
            "<xhtml:link rel=\"alternate\" hreflang=\"{hl}\" href=\"{}\"/>",
            xml_escape(href)
        ));
    }
    s.push_str("</url>\n");
    s
}

async fn sitemap(State(st): State<AppState>) -> AppResult<Response> {
    let b = base(&st);
    let now = time::now();
    let enabled = st.blog.is_some();
    let posts = if enabled {
        store::public_all(&st.db, now).await?
    } else {
        vec![]
    };
    let mut pairs: Vec<(&str, &str)> = PAIRS.to_vec();
    pairs.push(TERMS);
    if enabled {
        pairs.push(("/blog", "/en/blog"));
    }
    let mut x = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\" xmlns:xhtml=\"http://www.w3.org/1999/xhtml\">\n",
    );
    for (id, en) in pairs {
        let alts = [
            ("id", format!("{b}{id}")),
            ("en", format!("{b}{en}")),
            ("x-default", format!("{b}{id}")),
        ];
        let newest = |lang: &str| {
            posts
                .iter()
                .filter(|p| p.lang == lang)
                .filter_map(|p| p.publish_at)
                .max()
                .map(iso_day)
        };
        let (lm_id, lm_en) = if id == "/blog" {
            (newest("id"), newest("en"))
        } else {
            (None, None)
        };
        x.push_str(&url_entry(&format!("{b}{id}"), lm_id.as_deref(), &alts));
        x.push_str(&url_entry(&format!("{b}{en}"), lm_en.as_deref(), &alts));
    }
    x.push_str(&url_entry(&format!("{b}/docs/api"), None, &[]));
    for p in &posts {
        let at = p.publish_at.unwrap_or(p.created_at);
        let lm = iso_day(p.updated_at.max(at));
        x.push_str(&url_entry(
            &format!("{b}{}/{}", blog_prefix(&p.lang), p.slug),
            Some(&lm),
            &[],
        ));
    }
    x.push_str("</urlset>\n");
    Ok(text_response(
        "application/xml; charset=utf-8",
        x,
        SHORT_CACHE,
    ))
}

async fn robots(State(st): State<AppState>) -> Response {
    let b = base(&st);
    let body = format!(
        "User-agent: *\nAllow: /\nDisallow: /admin\nDisallow: /panel\nDisallow: /a/\nDisallow: /j/\nDisallow: /r/\nDisallow: /v1/\nDisallow: /mcp\nDisallow: /auth/\nDisallow: /login\nDisallow: /logout\nDisallow: /demo/checkout\n\nSitemap: {b}/sitemap.xml\n"
    );
    text_response("text/plain; charset=utf-8", body, SHORT_CACHE)
}

// ------------------------------------------------------------------ llms.txt, IndexNow key

/// `llms.txt` / `llms-full.txt` with a Blog section appended when the blog is on and has posts.
pub async fn llms_with_blog(st: &AppState, base_text: &str) -> String {
    let mut out = base_text.to_string();
    if st.blog.is_none() {
        return out;
    }
    let b = base(st);
    let now = time::now();
    let mut section = String::new();
    for (lang, name) in [("id", "Indonesian"), ("en", "English")] {
        let Ok(posts) = store::public_recent(&st.db, lang, now, 20).await else {
            continue;
        };
        if posts.is_empty() {
            continue;
        }
        section.push_str(&format!("\n### {name}\n\n"));
        for p in posts {
            section.push_str(&format!(
                "- [{}]({b}{}/{}.md): {}\n",
                p.title,
                blog_prefix(lang),
                p.slug,
                p.description
            ));
        }
    }
    if !section.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str("\n## Blog\n\nLatest articles, each with a markdown version for agents.\n");
        out.push_str(&section);
    }
    out
}

/// Router fallback: serves `/<TULAR_INDEXNOW_KEY>.txt`, everything else is a plain 404.
pub async fn fallback(State(st): State<AppState>, uri: Uri) -> Response {
    if let Some(key) = st.blog.as_ref().and_then(|b| b.indexnow_key.as_ref())
        && uri
            .path()
            .strip_prefix('/')
            .and_then(|p| p.strip_suffix(".txt"))
            == Some(key.as_str())
    {
        return text_response("text/plain; charset=utf-8", key.clone(), SHORT_CACHE);
    }
    not_found().into_response()
}

// ------------------------------------------------------------------ admin

fn require_admin(user: &SessionUser) -> AppResult<()> {
    if user.account.is_admin {
        Ok(())
    } else {
        Err(not_found())
    }
}

pub struct StockRow {
    pub lang: String,
    pub planned: i64,
    pub drafted: i64,
    pub ready: i64,
    pub held: i64,
    pub days: i64,
}

pub struct AdminRow {
    pub id: String,
    pub lang: String,
    pub date: String,
    pub title: String,
    pub reason: String,
}

#[derive(Template)]
#[template(path = "blog/admin.html")]
struct AdminPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    stock: Vec<StockRow>,
    spent: String,
    budget: String,
    next: Vec<AdminRow>,
    held: Vec<AdminRow>,
}

async fn admin_index(State(st): State<AppState>, user: SessionUser) -> AppResult<Response> {
    require_admin(&user)?;
    let cfg = blog(&st)?;
    let now = time::now();
    let rep = cli::status(&st.db, cfg, now).await?;
    let tr = Tr::new(user.account.locale);
    let stock = rep
        .counts
        .iter()
        .map(|(l, m)| {
            let g = |s: &str| m.get(s).copied().unwrap_or(0);
            StockRow {
                lang: l.clone(),
                planned: g("planned"),
                drafted: g("drafted"),
                ready: g("ready"),
                held: g("held"),
                days: rep.stock_days.get(l).copied().unwrap_or(0),
            }
        })
        .collect();
    let next = store::upcoming(&st.db, None, now, 14)
        .await?
        .into_iter()
        .map(|p| AdminRow {
            date: p.publish_at.map(iso_day).unwrap_or_default(),
            id: p.id,
            lang: p.lang,
            title: p.title,
            reason: String::new(),
        })
        .collect();
    let held = store::held(&st.db)
        .await?
        .into_iter()
        .map(|p| AdminRow {
            date: String::new(),
            id: p.id,
            lang: p.lang,
            title: p.title,
            reason: p.hold_reason.unwrap_or_default(),
        })
        .collect();
    let nav = nav_for(&st, &user, None, "admin").await?;
    Ok(render(AdminPage {
        csrf: Some(user.csrf.clone()),
        nav,
        tr,
        stock,
        spent: format!("${:.2}", rep.spent_usd),
        budget: format!("${:.2}", rep.budget_usd),
        next,
        held,
    })?
    .into_response())
}

#[derive(Deserialize, Default)]
pub struct HoldForm {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    reason: String,
}

async fn admin_hold(
    State(st): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(f): Form<HoldForm>,
) -> AppResult<Response> {
    user.check_csrf(&headers, f.csrf.as_deref())?;
    require_admin(&user)?;
    blog(&st)?;
    let reason = if f.reason.trim().is_empty() {
        "held manually"
    } else {
        f.reason.trim()
    };
    cli::hold_post(&st.db, &id, reason)
        .await
        .map_err(|_| not_found())?;
    Ok(Redirect::to("/admin/blog").into_response())
}

async fn admin_unhold(
    State(st): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(f): Form<HoldForm>,
) -> AppResult<Response> {
    user.check_csrf(&headers, f.csrf.as_deref())?;
    require_admin(&user)?;
    blog(&st)?;
    cli::unhold_post(&st.db, &id, false, time::now())
        .await
        .map_err(|_| not_found())?;
    Ok(Redirect::to("/admin/blog").into_response())
}

async fn admin_preview(
    State(st): State<AppState>,
    user: SessionUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    require_admin(&user)?;
    blog(&st)?;
    let p = store::get(&st.db, &id).await?.ok_or_else(not_found)?;
    let page = build_post_page(&st, &p, time::now(), true).await?;
    let mut r = render(page)?.into_response();
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r.headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_escaping() {
        assert_eq!(
            xml_escape("a & b <c> \"d\" 'e'\u{1}"),
            "a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos;"
        );
    }

    #[test]
    fn jsonld_cannot_close_the_tag() {
        let s = ld(&json!({"x": "</script><b>"}));
        assert!(!s.contains("</script"));
        assert!(serde_json::from_str::<Value>(&s).is_ok());
    }

    #[test]
    fn rfc2822_format() {
        assert_eq!(rfc2822(0), "Thu, 1 Jan 1970 00:00:00 +0000");
    }
}
