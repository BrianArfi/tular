//! Blog pages and SEO plumbing: visibility clock, article markup, JSON-LD, feed, sitemap, robots,
//! llms.txt, IndexNow key, admin hold/unhold, blog disabled.
mod blog_common;
mod web_common;
use axum::http::{StatusCode, header};
use blog_common::*;
use serde_json::{Value, json};
use tular_core::{Plan, testing::test_config, time};
use tular_server::router;
use web_common::*;

async fn blog_h() -> H {
    let mut cfg = test_config();
    cfg.admin_emails = vec!["boss@example.com".into()];
    let mut h = harness_with(cfg).await;
    h.state = h
        .state
        .clone()
        .with_blog(Some(blog_cfg("http://127.0.0.1:1")));
    h.app = router::build(h.state.clone());
    h
}

async fn post_at(
    h: &H,
    lang: &str,
    slug: &str,
    pillar: &str,
    status: &str,
    at: Option<i64>,
) -> String {
    let kw = format!("kw {slug}");
    seed_post(
        &h.state.db,
        lang,
        slug,
        pillar,
        status,
        &article(&format!("Panduan {kw}"), &kw),
        at,
    )
    .await
}

fn ago(secs: i64) -> Option<i64> {
    Some(time::now() - secs)
}

/// Minimal XML well-formedness check: nesting, no bare `&` or `<` in text.
fn well_formed(xml: &str) {
    let mut stack: Vec<String> = vec![];
    let mut i = 0;
    let b = xml.as_bytes();
    let mut root_closed = false;
    while i < b.len() {
        if b[i] == b'<' {
            let end = xml[i..].find('>').expect("unterminated tag") + i;
            let tag = &xml[i + 1..end];
            if tag.starts_with('?') || tag.starts_with('!') {
            } else if let Some(name) = tag.strip_prefix('/') {
                assert_eq!(
                    stack.pop().as_deref(),
                    Some(name.trim()),
                    "mismatched close {name}"
                );
                root_closed = stack.is_empty();
            } else {
                let name = tag
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap()
                    .to_string();
                if !tag.ends_with('/') {
                    stack.push(name);
                }
                assert!(!root_closed, "content after root");
            }
            i = end + 1;
        } else {
            let end = xml[i..].find('<').map(|n| n + i).unwrap_or(b.len());
            let text = &xml[i..end];
            for (j, c) in text.char_indices() {
                if c == '&' {
                    let rest = &text[j..];
                    assert!(
                        ["&amp;", "&lt;", "&gt;", "&quot;", "&apos;"]
                            .iter()
                            .any(|e| rest.starts_with(e)),
                        "bare & in {text:?}"
                    );
                }
            }
            i = end;
        }
    }
    assert!(stack.is_empty(), "unclosed {stack:?}");
}

fn ld_blocks(html: &str) -> Vec<Value> {
    html.split("<script type=\"application/ld+json\">")
        .skip(1)
        .map(|s| serde_json::from_str(s.split("</script>").next().unwrap()).expect("valid JSON-LD"))
        .collect()
}

fn ld_types(html: &str) -> Vec<String> {
    ld_blocks(html)
        .iter()
        .map(|v| v["@type"].as_str().unwrap().to_string())
        .collect()
}

fn no_dashes(s: &str) {
    assert!(!s.contains('\u{2014}') && !s.contains('\u{2013}'));
}

#[tokio::test]
async fn blog_off_means_404_everywhere_but_sitemap_and_robots_still_work() {
    let h = harness().await; // blog not configured
    for p in [
        "/blog",
        "/en/blog",
        "/blog/x",
        "/en/blog/x",
        "/blog/x.md",
        "/blog/feed.xml",
        "/en/blog/feed.xml",
        "/blog/page/2",
        "/abc123key.txt",
    ] {
        assert_eq!(h.get(p, None).await.status(), StatusCode::NOT_FOUND, "{p}");
    }
    let admin = {
        let mut cfg = test_config();
        cfg.admin_emails = vec!["boss@example.com".into()];
        let h2 = harness_with(cfg).await;
        let u = h2.user("boss@example.com", Plan::Selfhost).await;
        assert_eq!(
            h2.get("/admin/blog", Some(&u)).await.status(),
            StatusCode::NOT_FOUND
        );
        1
    };
    assert_eq!(admin, 1);
    let sm = h.get("/sitemap.xml", None).await;
    assert_eq!(sm.status(), StatusCode::OK);
    let xml = body(sm).await;
    well_formed(&xml);
    assert!(xml.contains("<loc>http://localhost:8080/en/docs</loc>") && !xml.contains("/blog"));
    let robots = body(h.get("/robots.txt", None).await).await;
    assert!(robots.contains("Sitemap: http://localhost:8080/sitemap.xml"));
    assert!(
        !body(h.get("/llms.txt", None).await)
            .await
            .contains("## Blog")
    );
}

#[tokio::test]
async fn a_post_is_public_only_when_ready_and_its_time_has_come() {
    let h = blog_h().await;
    post_at(&h, "id", "live", "A", "ready", ago(3600)).await;
    post_at(&h, "id", "future", "A", "ready", Some(time::now() + 3600)).await;
    post_at(&h, "id", "held", "A", "held", ago(3600)).await;
    post_at(&h, "id", "draft", "A", "drafted", ago(3600)).await;
    post_at(&h, "id", "unscheduled", "A", "ready", None).await;
    post_at(&h, "en", "live", "A", "ready", ago(60)).await;
    for (p, want) in [
        ("/blog/live", 200),
        ("/blog/live.md", 200),
        ("/en/blog/live", 200),
        ("/blog/future", 404),
        ("/blog/future.md", 404),
        ("/blog/held", 404),
        ("/blog/draft", 404),
        ("/blog/unscheduled", 404),
        ("/en/blog/future", 404),
        ("/blog/ghost", 404),
    ] {
        assert_eq!(h.get(p, None).await.status().as_u16(), want, "{p}");
    }
    let list = body(h.get("/blog", None).await).await;
    assert!(
        list.contains("/blog/live\"")
            && !list.contains("/blog/future\"")
            && !list.contains("/blog/held\"")
    );
    // the clock needs no cron: pull the publish time into the past and the post appears
    sqlx::query("UPDATE blog_posts SET publish_at = ? WHERE slug = 'future'")
        .bind(time::now() - 1)
        .execute(&h.state.db.write)
        .await
        .unwrap();
    assert_eq!(h.get("/blog/future", None).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn article_markup_seo_and_safety() {
    let h = blog_h().await;
    let kw = "kw hostile";
    let mut art = article(&format!("Panduan {kw}"), kw);
    art["title"] = json!("Promo </script><img src=x onerror=alert(1)> & kode kw hostile");
    art["body_md"] = json!(format!(
        "{}\n\n<script>alert(1)</script>\n\n[x](javascript:alert(1)) [ok](https://example.org/a) ![img](https://e.com/i.png)\n",
        art["body_md"].as_str().unwrap()
    ));
    let id = seed_post(
        &h.state.db,
        "id",
        "hostile",
        "Promo terbatas",
        "ready",
        &art,
        ago(3600),
    )
    .await;
    post_at(&h, "id", "sibling", "Promo terbatas", "ready", ago(7200)).await;
    post_at(&h, "id", "newer", "Promo terbatas", "ready", ago(60)).await;
    let _ = id;
    let res = h.get("/blog/hostile", None).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers()[header::CACHE_CONTROL], "public, max-age=3600");
    assert!(
        res.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert!(
        res.headers().contains_key(header::CONTENT_SECURITY_POLICY),
        "strict CSP stays"
    );
    let html = body(res).await;
    no_dashes(&html);
    // hostile content stays inert
    assert!(
        !html.contains("<script>alert")
            && !html.contains("</script><img")
            && !html.contains("<img")
    );
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(!html.contains("javascript:"));
    assert!(html.contains("<a href=\"https://example.org/a\" rel=\"noopener\">ok</a>"));
    assert!(
        !html.contains(" style=\"") && !html.contains("<script>"),
        "CSP: no inline scripts or styles"
    );
    // head
    assert!(html.contains("<html lang=\"id\">"));
    assert!(html.contains("<link rel=\"canonical\" href=\"http://localhost:8080/blog/hostile\">"));
    for needle in [
        "<meta property=\"og:type\" content=\"article\">",
        "property=\"og:title\"",
        "property=\"og:description\"",
        "<meta property=\"og:url\" content=\"http://localhost:8080/blog/hostile\">",
        "<meta property=\"og:image\" content=\"http://localhost:8080/static/img/landing/panel-overview-id.webp\">",
        "<meta name=\"twitter:card\" content=\"summary_large_image\">",
        "<meta name=\"description\" content=\"Panduan praktis kw hostile",
        "href=\"/static/blog.css\"",
    ] {
        assert!(html.contains(needle), "missing {needle}");
    }
    assert!(
        !html.contains("hreflang=\"en\" href=\"http://localhost:8080/en/blog/hostile"),
        "articles have no twin"
    );
    let article_head = html.split("</head>").next().unwrap();
    assert!(
        !article_head.contains("rel=\"alternate\" hreflang"),
        "no hreflang on an article"
    );
    // JSON-LD
    assert_eq!(
        ld_types(&html),
        ["BlogPosting", "BreadcrumbList", "FAQPage"]
    );
    let ld = ld_blocks(&html);
    assert_eq!(ld[0]["inLanguage"], "id");
    assert_eq!(ld[0]["author"]["name"], "Tular");
    assert_eq!(ld[0]["publisher"]["@type"], "Organization");
    assert_eq!(
        ld[0]["mainEntityOfPage"]["@id"],
        "http://localhost:8080/blog/hostile"
    );
    assert!(time::parse_rfc3339(ld[0]["datePublished"].as_str().unwrap()).is_ok());
    assert!(
        ld[0]["headline"].as_str().unwrap().contains("</script>"),
        "data survives, markup does not"
    );
    assert_eq!(ld[1]["itemListElement"].as_array().unwrap().len(), 3);
    assert_eq!(ld[2]["mainEntity"].as_array().unwrap().len(), 3);
    // structure: H1, ids on H2, TOC, FAQ details, CTA, related, prev/next
    assert_eq!(html.matches("<h1").count(), 1);
    assert!(html.contains("<h2 id=\"bagian-1-soal-kw-hostile\">"));
    assert!(html.contains("href=\"#bagian-1-soal-kw-hostile\""));
    assert!(html.contains("<details>") && html.contains("Jawaban dua."));
    assert!(html.contains("href=\"/#connect\"") && html.contains("href=\"/demo\""));
    assert!(html.contains("/blog/sibling") && html.contains("Baca juga"));
    assert!(html.contains("blog-pn"), "prev/next present");
    assert!(html.contains("href=\"/blog/hostile.md\""));
    assert!(html.contains("Bacanya 7 menit") || html.contains("Bacanya"));
    // English article
    post_at(&h, "en", "english", "Promos", "ready", ago(60)).await;
    let en = body(h.get("/en/blog/english", None).await).await;
    assert!(
        en.contains("<html lang=\"en\">")
            && en.contains("content=\"en_US\"")
            && en.contains("href=\"/en#connect\"")
            && en.contains("min read")
    );
    assert!(en.contains("panel-overview-en.webp"));
}

#[tokio::test]
async fn index_lists_newest_first_in_pages_of_twenty_with_hreflang() {
    let h = blog_h().await;
    for i in 0..25 {
        post_at(
            &h,
            "id",
            &format!("p{i:02}"),
            "A",
            "ready",
            ago(1000 + i * 100),
        )
        .await;
    }
    post_at(&h, "en", "e1", "A", "ready", ago(10)).await;
    let res = h.get("/blog", None).await;
    assert_eq!(
        res.headers()[header::CACHE_CONTROL],
        "public, max-age=300, must-revalidate"
    );
    let html = body(res).await;
    assert_eq!(html.matches("class=\"blog-card\"").count(), 20);
    assert!(
        html.find("/blog/p00\"").unwrap() < html.find("/blog/p01\"").unwrap(),
        "newest first"
    );
    assert!(!html.contains("/blog/p20\"") && html.contains("href=\"/blog/page/2\""));
    assert!(
        html.contains(
            "<link rel=\"alternate\" hreflang=\"id\" href=\"http://localhost:8080/blog\">"
        )
    );
    assert!(
        html.contains("hreflang=\"en\" href=\"http://localhost:8080/en/blog\"")
            && html.contains("hreflang=\"x-default\"")
    );
    assert!(html.contains("<link rel=\"canonical\" href=\"http://localhost:8080/blog\">"));
    assert_eq!(ld_types(&html), ["CollectionPage", "BreadcrumbList"]);
    assert!(html.contains("Satu artikel baru tiap hari") && html.contains("MCP"));
    let p2 = body(h.get("/blog/page/2", None).await).await;
    assert_eq!(p2.matches("class=\"blog-card\"").count(), 5);
    assert!(p2.contains("<link rel=\"canonical\" href=\"http://localhost:8080/blog/page/2\">"));
    assert!(!p2.contains("hreflang=\"en\" href"));
    assert_eq!(
        h.get("/blog/page/3", None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get("/blog/page/0", None).await.status(),
        StatusCode::NOT_FOUND
    );
    let r = h.get("/blog/page/1", None).await;
    assert_eq!(r.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(location(&r), "/blog");
    let en = body(h.get("/en/blog", None).await).await;
    assert_eq!(en.matches("class=\"blog-card\"").count(), 1);
    assert!(en.contains("<html lang=\"en\">") && en.contains("One new article every day"));
}

#[tokio::test]
async fn empty_index_is_a_friendly_200() {
    let h = blog_h().await;
    let r = h.get("/blog", None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(body(r).await.contains("Belum ada artikel"));
}

#[tokio::test]
async fn markdown_twin_for_agents() {
    let h = blog_h().await;
    post_at(&h, "id", "md-one", "A", "ready", ago(3600)).await;
    let r = h.get("/blog/md-one.md", None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(
        r.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/markdown")
    );
    let md = body(r).await;
    assert!(md.starts_with(
        "---\ntitle: \"Panduan kw md-one\"\nurl: http://localhost:8080/blog/md-one\ndate: "
    ));
    assert!(
        md.contains("\nlang: id\n---\n")
            && md.contains("# Panduan kw md-one")
            && md.contains("## Bagian 1")
            && md.contains("### Apa itu?")
    );
    no_dashes(&md);
}

#[tokio::test]
async fn rss_feed_is_valid_escaped_and_capped_at_30() {
    let h = blog_h().await;
    for i in 0..32 {
        post_at(
            &h,
            "id",
            &format!("f{i:02}"),
            "A",
            "ready",
            ago(100 + i * 10),
        )
        .await;
    }
    let mut art = article("Promo & kode <b> kw amp", "kw amp");
    art["meta_description"] = json!(
        "Deskripsi dengan & dan <tag> di dalam, cukup panjang supaya masuk akal sebagai deskripsi meta artikel blog Tular ini."
    );
    seed_post(&h.state.db, "id", "amp", "A", "ready", &art, ago(5)).await;
    post_at(&h, "en", "feed-en", "A", "ready", ago(5)).await;
    post_at(
        &h,
        "id",
        "feed-future",
        "A",
        "ready",
        Some(time::now() + 999),
    )
    .await;
    let r = h.get("/blog/feed.xml", None).await;
    assert!(
        r.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/rss+xml")
    );
    let xml = body(r).await;
    well_formed(&xml);
    assert_eq!(xml.matches("<item>").count(), 30);
    assert!(xml.contains("<rss version=\"2.0\"") && xml.contains("<language>id</language>"));
    assert!(xml.contains("<title>Promo &amp; kode &lt;b&gt; kw amp</title>"));
    assert!(xml.contains("<link>http://localhost:8080/blog/amp</link>"));
    assert!(xml.contains("<guid isPermaLink=\"true\">http://localhost:8080/blog/amp</guid>"));
    assert!(!xml.contains("feed-future") && !xml.contains("feed-en"));
    let date = xml
        .split("<pubDate>")
        .nth(1)
        .unwrap()
        .split("</pubDate>")
        .next()
        .unwrap();
    assert!(date.ends_with(" +0000") && date.len() > 20, "{date}");
    let en = body(h.get("/en/blog/feed.xml", None).await).await;
    well_formed(&en);
    assert_eq!(en.matches("<item>").count(), 1);
    assert!(en.contains("<language>en</language>") && en.contains("/en/blog/feed-en"));
}

#[tokio::test]
async fn sitemap_has_static_pages_alternates_and_public_posts_only() {
    let h = blog_h().await;
    post_at(&h, "id", "in-map", "A", "ready", ago(3600)).await;
    post_at(&h, "en", "in-map-en", "A", "ready", ago(3600)).await;
    post_at(&h, "id", "not-yet", "A", "ready", Some(time::now() + 3600)).await;
    post_at(&h, "id", "held-map", "A", "held", ago(3600)).await;
    let r = h.get("/sitemap.xml", None).await;
    assert!(
        r.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/xml")
    );
    let xml = body(r).await;
    well_formed(&xml);
    for u in [
        "/",
        "/demo",
        "/docs",
        "/docs/mcp",
        "/docs/api",
        "/privacy",
        "/terms",
        "/blog",
        "/en",
        "/en/demo",
        "/en/docs",
        "/en/docs/mcp",
        "/en/privacy",
        "/en/terms",
        "/en/blog",
    ] {
        assert!(
            xml.contains(&format!("<loc>http://localhost:8080{u}</loc>")),
            "{u}"
        );
    }
    assert!(xml.contains(
        "<xhtml:link rel=\"alternate\" hreflang=\"en\" href=\"http://localhost:8080/en/docs\"/>"
    ));
    assert!(xml.contains(
        "<xhtml:link rel=\"alternate\" hreflang=\"id\" href=\"http://localhost:8080/docs\"/>"
    ));
    assert!(xml.contains(
        "<xhtml:link rel=\"alternate\" hreflang=\"x-default\" href=\"http://localhost:8080/blog\"/>"
    ));
    let today = time::day_key(time::now());
    assert!(xml.contains("<loc>http://localhost:8080/blog/in-map</loc><lastmod>"));
    assert!(xml.contains("<loc>http://localhost:8080/en/blog/in-map-en</loc>"));
    assert!(xml.contains(&format!("<lastmod>{today}</lastmod>")) || xml.contains("<lastmod>"));
    assert!(!xml.contains("not-yet") && !xml.contains("held-map"));
}

#[tokio::test]
async fn robots_allows_all_and_hides_private_areas() {
    let h = blog_h().await;
    let r = body(h.get("/robots.txt", None).await).await;
    for line in [
        "User-agent: *",
        "Allow: /",
        "Disallow: /admin",
        "Disallow: /panel",
        "Disallow: /a/",
        "Disallow: /v1/",
        "Disallow: /mcp",
        "Disallow: /auth/",
        "Sitemap: http://localhost:8080/sitemap.xml",
    ] {
        assert!(r.contains(line), "{line}");
    }
    assert!(!r.contains("Disallow: /blog") && !r.contains("Disallow: /docs"));
}

#[tokio::test]
async fn llms_files_keep_their_text_and_gain_a_blog_section() {
    let h = blog_h().await;
    for i in 0..22 {
        post_at(&h, "id", &format!("l{i:02}"), "A", "ready", ago(100 + i)).await;
    }
    post_at(&h, "en", "l-en", "A", "ready", ago(10)).await;
    post_at(&h, "id", "l-future", "A", "ready", Some(time::now() + 500)).await;
    for path in ["/llms.txt", "/llms-full.txt"] {
        let t = body(h.get(path, None).await).await;
        assert!(t.starts_with("# Tular"), "{path} keeps its intro");
        let blog = t
            .split("## Blog")
            .nth(1)
            .unwrap_or_else(|| panic!("{path} has a Blog section"));
        assert_eq!(
            blog.matches("(http://localhost:8080/blog/").count(),
            20,
            "latest 20 per language"
        );
        assert!(blog.contains("(http://localhost:8080/en/blog/l-en.md)"));
        assert!(blog.contains(".md): "));
        assert!(!blog.contains("l-future"));
    }
}

#[tokio::test]
async fn indexnow_key_file() {
    let h = blog_h().await;
    let r = h.get("/abc123key.txt", None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(body(r).await, "abc123key");
    assert_eq!(
        h.get("/wrongkey.txt", None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get("/abc123key", None).await.status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn every_allowed_url_in_the_prompt_is_a_real_page() {
    let h = blog_h().await;
    for lang in ["id", "en"] {
        for u in tular_server::blog::allowed_urls(lang) {
            assert_eq!(h.get(u, None).await.status(), StatusCode::OK, "{u}");
        }
    }
}

#[tokio::test]
async fn admin_hold_unhold_needs_admin_and_csrf() {
    let h = blog_h().await;
    let id = post_at(&h, "id", "adm", "A", "ready", ago(3600)).await;
    let later = post_at(
        &h,
        "en",
        "adm-later",
        "A",
        "ready",
        Some(time::now() + 86_400),
    )
    .await;
    let held = post_at(&h, "id", "adm-held", "A", "held", ago(3600)).await;
    sqlx::query("UPDATE blog_posts SET hold_reason='salah fakta' WHERE id=?")
        .bind(&held)
        .execute(&h.state.db.write)
        .await
        .unwrap();
    let normal = h.user("normal@example.com", Plan::Free).await;
    let boss = h.user("boss@example.com", Plan::Selfhost).await;
    assert!(boss.account.is_admin);

    assert_eq!(
        h.get("/admin/blog", None).await.status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        h.get("/admin/blog", Some(&normal)).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.get(&format!("/admin/blog/{id}/preview"), Some(&normal))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.post_as(
            &format!("/admin/blog/{id}/hold"),
            &normal,
            &[("reason", "x")]
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    let page = body(h.get("/admin/blog", Some(&boss)).await).await;
    assert!(
        page.contains("Panduan kw adm-later")
            && page.contains("Panduan kw adm-held")
            && page.contains("salah fakta")
    );
    assert!(
        page.contains(&format!("action=\"/admin/blog/{held}/unhold\""))
            && page.contains(&format!("action=\"/admin/blog/{later}/hold\""))
    );
    assert!(page.contains("Hari stok") && page.contains('$'));

    // no CSRF token, wrong token: 403 and nothing changes
    let r = h
        .post(
            &format!("/admin/blog/{id}/hold"),
            Some(&boss),
            None,
            &[("reason", "x")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = h
        .post(
            &format!("/admin/blog/{id}/hold"),
            Some(&boss),
            Some("nope"),
            &[("reason", "x")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    assert_eq!(h.get("/blog/adm", None).await.status(), StatusCode::OK);

    let r = h
        .post_as(
            &format!("/admin/blog/{id}/hold"),
            &boss,
            &[("reason", "cek ulang angka")],
        )
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        h.get("/blog/adm", None).await.status(),
        StatusCode::NOT_FOUND,
        "held means offline at once"
    );
    let page = body(h.get("/admin/blog", Some(&boss)).await).await;
    assert!(page.contains("cek ulang angka"));

    let r = h
        .post(&format!("/admin/blog/{id}/unhold"), Some(&boss), None, &[])
        .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = h
        .post_as(&format!("/admin/blog/{id}/unhold"), &boss, &[])
        .await;
    assert_eq!(r.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        h.get("/blog/adm", None).await.status(),
        StatusCode::OK,
        "back online"
    );
    assert_eq!(
        h.post_as("/admin/blog/blg_nope/hold", &boss, &[("reason", "x")])
            .await
            .status(),
        StatusCode::NOT_FOUND
    );

    // preview shows any post, noindex, never cached
    let r = h
        .get(&format!("/admin/blog/{later}/preview"), Some(&boss))
        .await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(r).await;
    assert!(
        html.contains("noindex") && html.contains("Pratinjau admin")
            || html.contains("Admin preview")
    );
    assert_eq!(
        h.get("/en/blog/adm-later", None).await.status(),
        StatusCode::NOT_FOUND,
        "public URL stays 404"
    );
    let r = h
        .get(&format!("/admin/blog/{held}/preview"), Some(&boss))
        .await;
    assert_eq!(r.status(), StatusCode::OK);
}
