//! Markdown for articles: raw HTML becomes text, headings get ids, external links get
//! `rel="noopener"`, images are dropped, unsafe link schemes are dropped.
use pulldown_cmark::{CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd, html};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocItem {
    pub id: String,
    pub text: String,
}

pub struct Rendered {
    pub html: String,
    pub toc: Vec<TocItem>,
}

pub fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            _ => o.push(c),
        }
    }
    o
}

fn safe_href(u: &str) -> bool {
    let l = u.trim().to_ascii_lowercase();
    l.starts_with("https://")
        || l.starts_with("http://")
        || l.starts_with("mailto:")
        || l.starts_with('#')
        || (l.starts_with('/') && !l.starts_with("//"))
}

fn id_slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = true;
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "section".into()
    } else {
        out
    }
}

pub fn render(md: &str) -> Rendered {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH;
    let events: Vec<Event> = Parser::new_ext(md, opts).collect();

    // heading ids (H2 only appear in the table of contents)
    let mut toc: Vec<TocItem> = Vec::new();
    let mut ids: Vec<Option<String>> = vec![None; events.len()];
    let mut used = std::collections::HashSet::new();
    let mut i = 0;
    while i < events.len() {
        if let Event::Start(Tag::Heading { level, .. }) = &events[i] {
            let level = *level;
            let mut text = String::new();
            let mut j = i + 1;
            while j < events.len() && !matches!(events[j], Event::End(TagEnd::Heading(_))) {
                if let Event::Text(t) | Event::Code(t) = &events[j] {
                    text.push_str(t);
                }
                j += 1;
            }
            let base = id_slug(&text);
            let mut id = base.clone();
            let mut n = 2;
            while !used.insert(id.clone()) {
                id = format!("{base}-{n}");
                n += 1;
            }
            if level == HeadingLevel::H2 {
                toc.push(TocItem {
                    id: id.clone(),
                    text: text.trim().to_string(),
                });
            }
            ids[i] = Some(id);
        }
        i += 1;
    }

    let mut out: Vec<Event> = Vec::with_capacity(events.len());
    let mut link_open: Vec<bool> = Vec::new();
    for (idx, ev) in events.into_iter().enumerate() {
        match ev {
            Event::Html(s) | Event::InlineHtml(s) => out.push(Event::Text(s)),
            Event::Start(Tag::Heading {
                level,
                classes,
                attrs,
                id: _,
            }) => {
                out.push(Event::Start(Tag::Heading {
                    level,
                    id: ids[idx].clone().map(CowStr::from),
                    classes,
                    attrs,
                }));
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                if safe_href(&dest_url) {
                    let ext = dest_url.starts_with("http://") || dest_url.starts_with("https://");
                    out.push(Event::Html(
                        format!(
                            "<a href=\"{}\"{}>",
                            escape(dest_url.trim()),
                            if ext { " rel=\"noopener\"" } else { "" }
                        )
                        .into(),
                    ));
                    link_open.push(true);
                } else {
                    link_open.push(false);
                }
            }
            Event::End(TagEnd::Link) => {
                if link_open.pop().unwrap_or(false) {
                    out.push(Event::Html("</a>".into()));
                }
            }
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            other => out.push(other),
        }
    }
    let mut html_out = String::new();
    html::push_html(&mut html_out, out.into_iter());
    Rendered {
        html: html_out,
        toc,
    }
}

pub fn reading_minutes(words: i64) -> i64 {
    ((words + 199) / 200).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_is_escaped_and_links_hardened() {
        let r = render(
            "Intro <script>alert(1)</script> text\n\n## Satu\n\n[a](https://x.com) [b](/blog/y) [c](javascript:alert(1))\n\n<div onclick=x>hi</div>\n\n![alt](http://i.png)\n\n## Satu\n",
        );
        assert!(!r.html.contains("<script"));
        assert!(!r.html.contains("<div"));
        assert!(r.html.contains("&lt;script&gt;"));
        assert!(
            r.html
                .contains("<a href=\"https://x.com\" rel=\"noopener\">a</a>")
        );
        assert!(r.html.contains("<a href=\"/blog/y\">b</a>"));
        assert!(!r.html.contains("javascript:"));
        assert!(!r.html.contains("<img"));
        assert!(r.html.contains("<h2 id=\"satu\">"));
        assert!(r.html.contains("<h2 id=\"satu-2\">"));
        assert_eq!(r.toc.len(), 2);
        assert_eq!(r.toc[1].id, "satu-2");
    }

    #[test]
    fn minutes() {
        assert_eq!(reading_minutes(0), 1);
        assert_eq!(reading_minutes(1400), 7);
    }
}
