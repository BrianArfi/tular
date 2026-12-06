//! Deterministic lint: structural checks for every article, plus Brian's Indonesian voice rules
//! (`rules.json` and `kalke_idiom.json`, mounted from the data dir) with the same semantics as
//! `id_gate.py`: per-line matching, scopes heading/prose/any, severity per scope, `requires:
//! casual`, the `lo_density` metric. Python-only regex syntax is translated for `fancy-regex`;
//! a rule that still cannot compile is reported as skipped, never dropped silently.
use super::store::Post;
use fancy_regex::Regex;
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashSet, sync::LazyLock};

fn re(p: &str) -> Regex {
    // Only called with the fixed patterns below, which are known to compile (covered by tests).
    #[allow(clippy::expect_used)]
    Regex::new(p).expect("static regex")
}

static FRONTMATTER: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)\A---\s*\n.*?\n---\s*\n"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"(?ms)^```.*?^```\s*$"));
static INLINE_CODE: LazyLock<Regex> = LazyLock::new(|| re(r"`[^`\n]+`"));
static URL: LazyLock<Regex> = LazyLock::new(|| re(r"https?://\S+|www\.\S+"));
static CASUAL: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(gw|gue|gua|lo|lu|elo|elu)\b"));
static HEADING_MD: LazyLock<Regex> = LazyLock::new(|| re(r"^\s{0,3}#{1,6}\s+(.*)$"));
static HEADING_BOLD: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*\*\*([^*]{1,120})\*\*\s*$"));
static SENT_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"(?<=[.!?])\s+|\n+"));
static LO: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)\b(lo|lu|elo)\b"));
static RAW_HTML: LazyLock<Regex> = LazyLock::new(|| re(r"</?[A-Za-z][^<>]*>"));
static CHAR_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\b(misal|misalnya|contohnya|contoh|umpama|umpamanya|ibaratnya)\s+(ada|seorang|si)\b")
});

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Finding {
    pub rule: String,
    pub severity: String,
    pub scope: String,
    pub line: Option<usize>,
    #[serde(rename = "match")]
    pub matched: String,
    pub why: String,
    pub fix: String,
}

#[derive(Debug, Clone)]
enum Kind {
    Regex(Regex),
    LoDensity {
        min_sentences: usize,
        max_share: f64,
        max_per_sentence: usize,
    },
}

#[derive(Debug, Clone)]
struct Rule {
    id: String,
    kind: Kind,
    scope: String,
    sev_default: String,
    sev_scope: Vec<(String, String)>,
    requires_casual: bool,
    why: String,
    fix: String,
}

impl Rule {
    fn severity(&self, scope: &str) -> String {
        if self.sev_scope.is_empty() {
            return self.sev_default.clone();
        }
        self.sev_scope
            .iter()
            .find(|(k, _)| k == scope)
            .or_else(|| self.sev_scope.iter().find(|(k, _)| k == "any"))
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "warn".into())
    }
}

/// Brian's rule set after loading.
#[derive(Debug, Clone, Default)]
pub struct VoiceRules {
    rules: Vec<Rule>,
    /// Rules that compiled.
    pub compiled: usize,
    /// (rule id, reason) for every rule that could not be used.
    pub skipped: Vec<(String, String)>,
}

/// Python `re` syntax that `fancy-regex` spells differently.
pub fn translate_py(p: &str) -> String {
    let mut s = p.replace("(?P<", "(?<").replace("\\Z", "\\z");
    static NAMED_REF: LazyLock<Regex> = LazyLock::new(|| re(r"\(\?P=(\w+)\)"));
    s = NAMED_REF.replace_all(&s, "\\k<$1>").into_owned();
    s
}

fn compile(pattern: &str, flags: &str) -> Result<Regex, String> {
    let mut p = String::new();
    for (c, f) in [('i', 'i'), ('m', 'm'), ('s', 's'), ('x', 'x')] {
        if flags.contains(c) {
            p.push_str(&format!("(?{f})"));
        }
    }
    p.push_str(&translate_py(pattern));
    Regex::new(&p).map_err(|e| e.to_string())
}

impl VoiceRules {
    /// `rules_json` is rules.json, `kalke_json` kalke_idiom.json (optional). Entries of the
    /// kalke file with an empty pattern are judge references only and are not counted.
    pub fn load(rules_json: Option<&str>, kalke_json: Option<&str>) -> VoiceRules {
        let mut v = VoiceRules::default();
        let mut entries: Vec<Value> = Vec::new();
        for (name, raw, is_kalke) in [
            ("rules.json", rules_json, false),
            ("kalke_idiom.json", kalke_json, true),
        ] {
            let Some(raw) = raw else { continue };
            match serde_json::from_str::<Value>(raw) {
                Ok(j) => {
                    for e in j
                        .get("rules")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                    {
                        if is_kalke
                            && e.get("pattern")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .is_empty()
                        {
                            continue;
                        }
                        entries.push(e);
                    }
                }
                Err(e) => v
                    .skipped
                    .push((name.to_string(), format!("file is not valid JSON: {e}"))),
            }
        }
        for e in entries {
            let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let id = s("id");
            let ty = e.get("type").and_then(Value::as_str).unwrap_or("regex");
            let (sev_default, sev_scope) = match e.get("severity") {
                Some(Value::Object(m)) => (
                    "warn".to_string(),
                    m.iter()
                        .filter_map(|(k, x)| x.as_str().map(|x| (k.clone(), x.to_string())))
                        .collect(),
                ),
                Some(Value::String(x)) => (x.clone(), vec![]),
                _ => ("warn".to_string(), vec![]),
            };
            let kind = match ty {
                "regex" => match compile(&s("pattern"), &s("flags")) {
                    Ok(r) => Kind::Regex(r),
                    Err(why) => {
                        v.skipped.push((id, why));
                        continue;
                    }
                },
                "metric" if id == "lo_density" => Kind::LoDensity {
                    min_sentences: e.get("min_sentences").and_then(Value::as_u64).unwrap_or(4)
                        as usize,
                    max_share: e.get("max_share").and_then(Value::as_f64).unwrap_or(0.6),
                    max_per_sentence: e
                        .get("max_per_sentence")
                        .and_then(Value::as_u64)
                        .unwrap_or(2) as usize,
                },
                other => {
                    v.skipped
                        .push((id, format!("unsupported rule type {other}")));
                    continue;
                }
            };
            v.rules.push(Rule {
                id,
                kind,
                scope: e
                    .get("scope")
                    .and_then(Value::as_str)
                    .unwrap_or("any")
                    .to_string(),
                sev_default,
                sev_scope,
                requires_casual: e.get("requires").and_then(Value::as_str) == Some("casual"),
                why: s("why"),
                fix: s("fix"),
            });
        }
        v.compiled = v.rules.len();
        v
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Same as `id_gate.lint(text, kind="page")`, minus the external `bahasa_gate` warnings.
    pub fn lint(&self, text: &str) -> Vec<Finding> {
        let casual = CASUAL.is_match(text).unwrap_or(false);
        let lines = lint_lines(text);
        let mut out = Vec::new();
        for r in &self.rules {
            if r.requires_casual && !casual {
                continue;
            }
            match &r.kind {
                Kind::LoDensity {
                    min_sentences,
                    max_share,
                    max_per_sentence,
                } => {
                    let scoped: Vec<&(usize, String, &'static str)> = lines
                        .iter()
                        .filter(|l| r.scope == "any" || r.scope == l.2)
                        .collect();
                    out.extend(lo_density(
                        r,
                        &scoped,
                        *min_sentences,
                        *max_share,
                        *max_per_sentence,
                    ));
                }
                Kind::Regex(rx) => {
                    for (no, line, lscope) in &lines {
                        if r.scope != "any" && r.scope != *lscope {
                            continue;
                        }
                        if let Ok(Some(m)) = rx.find(line) {
                            out.push(Finding {
                                rule: r.id.clone(),
                                severity: r.severity(lscope),
                                scope: (*lscope).to_string(),
                                line: Some(*no),
                                matched: m.as_str().trim().chars().take(80).collect(),
                                why: r.why.clone(),
                                fix: r.fix.clone(),
                            });
                        }
                    }
                }
            }
        }
        out
    }
}

fn lo_density(
    r: &Rule,
    lines: &[&(usize, String, &'static str)],
    min_sentences: usize,
    max_share: f64,
    max_per: usize,
) -> Vec<Finding> {
    let mut sents: Vec<String> = Vec::new();
    for (_, line, _) in lines {
        let mut last = 0;
        let mut parts: Vec<&str> = Vec::new();
        let mut it = SENT_SPLIT.find_iter(line);
        while let Some(Ok(m)) = it.next() {
            parts.push(&line[last..m.start()]);
            last = m.end();
        }
        parts.push(&line[last..]);
        sents.extend(
            parts
                .into_iter()
                .filter(|s| s.split_whitespace().count() >= 2)
                .map(str::to_string),
        );
    }
    let mut out = Vec::new();
    if sents.is_empty() {
        return out;
    }
    let per: Vec<usize> = sents
        .iter()
        .map(|s| LO.find_iter(s).filter(|m| m.is_ok()).count())
        .collect();
    let worst = per.iter().copied().max().unwrap_or(0);
    if worst > max_per {
        let idx = per.iter().position(|n| *n == worst).unwrap_or(0);
        out.push(Finding {
            rule: r.id.clone(),
            severity: r.severity("prose"),
            scope: "prose".into(),
            line: None,
            matched: sents[idx].chars().take(80).collect(),
            why: r.why.clone(),
            fix: r.fix.clone(),
        });
    }
    let share = per.iter().filter(|n| **n > 0).count() as f64 / per.len() as f64;
    if sents.len() >= min_sentences && share > max_share {
        out.push(Finding {
            rule: r.id.clone(),
            severity: r.severity("prose"),
            scope: "prose".into(),
            line: None,
            matched: String::new(),
            why: r.why.clone(),
            fix: r.fix.clone(),
        });
    }
    out
}

/// `(lineno, line, scope)`: front matter, code fences, inline code, URLs and `>` quotes removed.
pub fn lint_lines(text: &str) -> Vec<(usize, String, &'static str)> {
    let body = FRONTMATTER.replace(text, "").into_owned();
    let body = FENCE
        .replace_all(&body, |c: &fancy_regex::Captures| {
            "\n".repeat(c[0].matches('\n').count())
        })
        .into_owned();
    let mut out = Vec::new();
    for (i, raw) in body.split('\n').enumerate() {
        let no_code = INLINE_CODE.replace_all(raw, " ");
        let line = URL.replace_all(&no_code, " ").trim_end().to_string();
        if line.trim().is_empty() || line.trim_start().starts_with('>') {
            continue;
        }
        let m = HEADING_MD
            .captures(&line)
            .ok()
            .flatten()
            .or_else(|| HEADING_BOLD.captures(&line).ok().flatten());
        match m {
            Some(c) => out.push((
                i + 1,
                c[1].trim().trim_matches('*').trim().to_string(),
                "heading",
            )),
            None => out.push((i + 1, line.trim().to_string(), "prose")),
        }
    }
    out
}

// ------------------------------------------------------------------ structural lint

pub struct LintCtx<'a> {
    pub lang: &'a str,
    pub base_url: &'a str,
    pub allowed_urls: &'a [&'static str],
    /// Slugs of other posts in this language that may be linked.
    pub linkable_slugs: &'a HashSet<String>,
    pub competitors: &'a [String],
    pub voice: Option<&'a VoiceRules>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LintReport {
    pub blocks: Vec<String>,
    pub warns: Vec<String>,
}

impl LintReport {
    pub fn ok(&self) -> bool {
        self.blocks.is_empty()
    }
}

/// The text Brian's gate sees: title, description, body and FAQ in one markdown document.
pub fn compose(p: &Post) -> String {
    let mut s = format!(
        "# {}\n\n{}\n\n{}\n",
        p.title,
        p.description,
        p.body_md.trim()
    );
    for f in p.faq() {
        s.push_str(&format!("\n## {}\n\n{}\n", f.q, f.a));
    }
    s
}

fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// All keyword tokens appear in the title; a trailing plural s is tolerated.
pub fn title_has_keyword(title: &str, keyword: &str) -> bool {
    let t = title.to_lowercase();
    let toks = tokens(keyword);
    !toks.is_empty()
        && toks.iter().all(|k| {
            t.contains(k.as_str())
                || (k.len() > 3 && k.ends_with('s') && t.contains(&k[..k.len() - 1]))
        })
}

/// Path of an internal link, or `None` for an external one.
fn internal_path(dest: &str, base_url: &str) -> Option<String> {
    let base = base_url.trim_end_matches('/');
    let rest = if !base.is_empty() && dest.starts_with(base) {
        &dest[base.len()..]
    } else if dest.starts_with('/') && !dest.starts_with("//") {
        dest
    } else {
        return None;
    };
    let rest = if rest.is_empty() { "/" } else { rest };
    let end = rest.find(['#', '?']).unwrap_or(rest.len());
    let p = &rest[..end];
    let p = if p.is_empty() { "/" } else { p };
    Some(
        if p.len() > 1 {
            p.trim_end_matches('/')
        } else {
            p
        }
        .to_string(),
    )
}

pub fn lint_post(p: &Post, cx: &LintCtx<'_>) -> LintReport {
    let mut r = LintReport::default();
    let words = super::store::count_words(&p.body_md);
    if !(1000..=1900).contains(&words) {
        r.blocks
            .push(format!("word_count {words} is outside 1000 to 1900"));
    }
    let tl = p.title.chars().count();
    if tl == 0 || tl > 65 {
        r.blocks.push(format!("title is {tl} characters (max 65)"));
    }
    if !title_has_keyword(&p.title, &p.primary_keyword) {
        r.blocks.push(format!(
            "title does not contain the primary keyword \"{}\"",
            p.primary_keyword
        ));
    }
    let dl = p.description.chars().count();
    if !(110..=160).contains(&dl) {
        r.blocks.push(format!(
            "meta description is {dl} characters (need 110 to 160)"
        ));
    }
    let faq = p.faq();
    if !(3..=5).contains(&faq.len()) {
        r.blocks
            .push(format!("FAQ has {} questions (need 3 to 5)", faq.len()));
    }
    if faq
        .iter()
        .any(|f| f.q.trim().is_empty() || f.a.trim().is_empty())
    {
        r.blocks.push("FAQ has an empty question or answer".into());
    }
    let tags = p.tags();
    if !(2..=5).contains(&tags.len()) {
        r.warns.push(format!("{} tags (want 2 to 5)", tags.len()));
    }
    let all = compose(p);
    if all.contains('\u{2014}') || all.contains('\u{2013}') {
        r.blocks.push("contains an em dash or en dash".into());
    }
    let mut meta_text = format!("{} {}", p.title, p.description);
    for f in &faq {
        meta_text.push(' ');
        meta_text.push_str(&f.q);
        meta_text.push(' ');
        meta_text.push_str(&f.a);
    }
    if RAW_HTML.is_match(&meta_text).unwrap_or(false) {
        r.blocks
            .push("raw HTML in title, description or FAQ".into());
    }

    // markdown structure and links
    let mut h2 = 0;
    let mut bad_heading = false;
    let mut raw_html = false;
    let mut image = false;
    let mut dests: Vec<String> = Vec::new();
    for ev in Parser::new_ext(
        &p.body_md,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    ) {
        match ev {
            Event::Start(Tag::Heading { level, .. }) => match level {
                HeadingLevel::H2 => h2 += 1,
                HeadingLevel::H3 => {}
                _ => bad_heading = true,
            },
            Event::Html(_) | Event::InlineHtml(_) => raw_html = true,
            Event::Start(Tag::Image { .. }) => image = true,
            Event::Start(Tag::Link { dest_url, .. }) => dests.push(dest_url.to_string()),
            _ => {}
        }
    }
    if !(4..=7).contains(&h2) {
        r.blocks.push(format!("{h2} H2 sections (need 4 to 7)"));
    }
    if bad_heading {
        r.blocks
            .push("body uses an H1 or a heading deeper than H3".into());
    }
    if raw_html {
        r.blocks.push("raw HTML in the body".into());
    }
    if image {
        r.blocks.push("images are not allowed".into());
    }
    let prefix = super::blog_prefix(cx.lang);
    let mut site_links = 0;
    for d in &dests {
        let Some(path) = internal_path(d, cx.base_url) else {
            if d.starts_with("http://")
                || d.starts_with("https://")
                || d.starts_with("mailto:")
                || d.starts_with('#')
            {
                continue;
            }
            r.blocks
                .push(format!("link \"{d}\" is neither absolute nor a site path"));
            continue;
        };
        if cx.allowed_urls.contains(&path.as_str()) {
            site_links += 1;
            continue;
        }
        let ok_post = path
            .strip_prefix(prefix)
            .and_then(|s| s.strip_prefix('/'))
            .is_some_and(|slug| cx.linkable_slugs.contains(slug) && slug != p.slug);
        if ok_post {
            continue;
        }
        r.blocks.push(format!(
            "internal link \"{d}\" is not an allowed URL or a planned post of this language"
        ));
    }
    if site_links == 0 {
        r.warns.push("no link to a Tular site page".into());
    }
    let lower = all.to_lowercase();
    for c in cx.competitors {
        let c = c.to_lowercase();
        if !c.is_empty() && lower.contains(&c) {
            r.blocks.push(format!("names a competitor: {c}"));
        }
    }
    if cx.lang == "id" {
        if let Ok(Some(m)) = CHAR_LABEL.find(&all) {
            r.blocks
                .push(format!("\"{}\" style label before a character", m.as_str()));
        }
        if let Some(v) = cx.voice {
            for f in v.lint(&all) {
                let msg = format!("{}: \"{}\" ({})", f.rule, f.matched, f.why);
                if f.severity == "block" {
                    r.blocks.push(msg);
                } else {
                    r.warns.push(msg);
                }
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = r#"{"rules":[
      {"id":"dash","pattern":"[\\u2014\\u2013]","scope":"any","severity":"block","why":"no dashes"},
      {"id":"heading_ing","pattern":"^\\s*Cara\\b","flags":"i","scope":"heading","severity":"block","why":"heading"},
      {"id":"split","pattern":"\\bkita\\b","flags":"i","scope":"any","severity":{"heading":"block","prose":"warn"},"why":"kita"},
      {"id":"casual_only","pattern":"\\bAnda\\b","flags":"i","scope":"prose","severity":"block","requires":"casual","why":"pakai lo"},
      {"id":"named","pattern":"(?P<w>ha)(?P=w)","scope":"any","severity":"warn","why":"haha"},
      {"id":"look","pattern":"(?<=sangat )penting","scope":"any","severity":"warn","why":"lookbehind"},
      {"id":"bad","pattern":"(unclosed","scope":"any","severity":"warn","why":"broken"},
      {"id":"lo_density","type":"metric","scope":"prose","requires":"casual","severity":"warn","min_sentences":4,"max_share":0.6,"max_per_sentence":2,"why":"lo dense","fix":"cut"},
      {"id":"mystery","type":"metric","scope":"prose","severity":"warn","why":"x"}
    ]}"#;
    const KALKE: &str = r#"{"rules":[
      {"id":"kalke_a","english":"x","pattern":"\\bmuncul\\s+sebagai\\b","flags":"i","scope":"any","severity":"warn","why":"kalke"},
      {"id":"kalke_ref","english":"y","pattern":"","severity":"warn"}
    ]}"#;

    #[test]
    fn loads_and_counts() {
        let v = VoiceRules::load(Some(RULES), Some(KALKE));
        // 9 rules.json + 1 kalke with a pattern (empty-pattern entry is reference only)
        assert_eq!(v.compiled, 8);
        let skipped: Vec<&str> = v.skipped.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(skipped, vec!["bad", "mystery"]);
    }

    #[test]
    fn python_syntax_is_translated() {
        assert_eq!(translate_py("(?P<w>a)(?P=w)\\Z"), "(?<w>a)\\k<w>\\z");
        let v = VoiceRules::load(Some(RULES), None);
        let f = v.lint("hahaha lucu");
        assert!(f.iter().any(|x| x.rule == "named"));
        let f = v.lint("ini sangat penting banget");
        assert!(f.iter().any(|x| x.rule == "look"));
    }

    #[test]
    fn scopes_severity_and_casual() {
        let v = VoiceRules::load(Some(RULES), Some(KALKE));
        // heading scope vs prose scope, per-scope severity
        let f = v.lint("## Cara kita jualan\n\nKita mulai dari nol.\n");
        let heading: Vec<_> = f.iter().filter(|x| x.rule == "heading_ing").collect();
        assert_eq!(heading.len(), 1);
        let kita: Vec<_> = f.iter().filter(|x| x.rule == "split").collect();
        assert_eq!(kita.len(), 2);
        assert_eq!(
            kita.iter().find(|x| x.scope == "heading").unwrap().severity,
            "block"
        );
        assert_eq!(
            kita.iter().find(|x| x.scope == "prose").unwrap().severity,
            "warn"
        );
        // `requires: casual` only when the text uses gw/lo
        assert!(
            !v.lint("Anda bisa mulai sekarang.")
                .iter()
                .any(|x| x.rule == "casual_only")
        );
        assert!(
            v.lint("Lo bisa mulai. Anda juga.")
                .iter()
                .any(|x| x.rule == "casual_only")
        );
        // kalke rule is loaded as a plain regex
        assert!(
            v.lint("dia muncul sebagai suami")
                .iter()
                .any(|x| x.rule == "kalke_a")
        );
        // code, urls, quotes and front matter are not linted
        assert!(v.lint("`kita` https://x.com/kita\n> kita\n").is_empty());
        assert!(v.lint("---\ntitle: kita\n---\nhalo\n").is_empty());
        assert!(!v.lint("a \u{2014} b").is_empty());
    }

    #[test]
    fn lo_density_metric() {
        let v = VoiceRules::load(Some(RULES), None);
        let dense = "Lo buka file. Lo baca. Lo tulis. Lo kirim.";
        assert!(v.lint(dense).iter().any(|x| x.rule == "lo_density"));
        let ok = "Buka file-nya, baca, tulis. Terus kirim ke tim. Lo tinggal tunggu. Beres deh semuanya.";
        assert!(!v.lint(ok).iter().any(|x| x.rule == "lo_density"));
        let twice = "Lo kira lo bisa lo lakukan sendiri.";
        assert!(v.lint(twice).iter().any(|x| x.rule == "lo_density"));
    }

    fn post(body: &str) -> Post {
        Post {
            id: "blg_1".into(),
            lang: "id".into(),
            slug: "cara-bikin-promo".into(),
            title: "Cara bikin promo pembeli pertama".into(),
            description: "Panduan langkah demi langkah bikin promo pembeli pertama yang kuotanya gak jebol, lengkap dengan hitungan contoh.".into(),
            primary_keyword: "promo pembeli pertama".into(),
            keywords_json: "[]".into(),
            pillar: "p".into(),
            kind: "guide".into(),
            intent: "informational".into(),
            angle: String::new(),
            outline_json: "[]".into(),
            link_slugs_json: "[]".into(),
            body_md: body.into(),
            faq_json: r#"[{"q":"a?","a":"b"},{"q":"c?","a":"d"},{"q":"e?","a":"f"}]"#.into(),
            tags_json: r#"["promo","toko"]"#.into(),
            word_count: 0,
            status: "drafted".into(),
            hold_reason: None,
            gate_json: None,
            publish_at: None,
            model: None,
            run_id: None,
            gen_attempts: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn good_body() -> String {
        let para = "Lo punya toko online dan mau bikin promo. ".repeat(20);
        let mut s = format!("{para}\n\n");
        for i in 1..=5 {
            s.push_str(&format!(
                "## Bagian {i}\n\n{}\n\n",
                "Isi paragraf yang cukup panjang buat lolos. ".repeat(30)
            ));
        }
        s.push_str("Coba [demo Tular](/demo) dan [panduan](/docs/mcp) serta [artikel lain](/blog/artikel-lain).\n");
        s
    }

    fn ctx<'a>(
        slugs: &'a HashSet<String>,
        allowed: &'a [&'static str],
        comp: &'a [String],
    ) -> LintCtx<'a> {
        LintCtx {
            lang: "id",
            base_url: "https://tular.example.com",
            allowed_urls: allowed,
            linkable_slugs: slugs,
            competitors: comp,
            voice: None,
        }
    }

    #[test]
    fn structural_lint_passes_a_good_post_and_flags_bad_ones() {
        let slugs: HashSet<String> = ["artikel-lain".to_string()].into();
        let allowed = super::super::allowed_urls("id");
        let comp = vec!["AcmeRefer".to_string()];
        let c = ctx(&slugs, &allowed, &comp);
        let p = post(&good_body());
        let r = lint_post(&p, &c);
        assert!(r.ok(), "{:?}", r.blocks);

        let mut bad = post(&good_body());
        bad.title = "Judul yang sama sekali lain dan terlalu panjang untuk dipakai sebagai judul artikel ini".into();
        bad.description = "pendek".into();
        bad.body_md = format!(
            "# H1\n\nkata \u{2014} kata <b>html</b> acmerefer\n\n[x](/nope) [y](/en/demo) [z](/blog/ghost) ![i](a.png)\n\n{}",
            "kata ".repeat(10)
        );
        bad.faq_json = "[]".into();
        let r = lint_post(&bad, &c);
        let all = r.blocks.join("\n");
        for needle in [
            "word_count",
            "title is",
            "primary keyword",
            "meta description",
            "FAQ has 0",
            "dash",
            "H2 sections",
            "H1",
            "raw HTML",
            "images",
            "competitor",
            "\"/nope\"",
            "\"/en/demo\"",
            "\"/blog/ghost\"",
        ] {
            assert!(all.contains(needle), "missing {needle} in:\n{all}");
        }
    }

    #[test]
    fn character_label_and_keyword_inflection() {
        let slugs = HashSet::new();
        let allowed = super::super::allowed_urls("id");
        let mut p = post(&good_body());
        p.body_md = p
            .body_md
            .replace("Lo punya toko", "Misalnya ada pemilik toko");
        let r = lint_post(&p, &ctx(&slugs, &allowed, &[]));
        assert!(
            r.blocks
                .iter()
                .any(|b| b.contains("label before a character"))
        );
        assert!(title_has_keyword(
            "5 referral programs that work",
            "referral program"
        ));
        assert!(!title_has_keyword(
            "Promo apa saja",
            "promo pembeli pertama"
        ));
    }

    #[test]
    fn internal_paths() {
        let b = "https://tular.example.com";
        assert_eq!(internal_path("/docs/", b).as_deref(), Some("/docs"));
        assert_eq!(
            internal_path("https://tular.example.com/#harga", b).as_deref(),
            Some("/")
        );
        assert_eq!(internal_path("/en#pricing", b).as_deref(), Some("/en"));
        assert_eq!(internal_path("https://example.org/x", b), None);
        assert_eq!(internal_path("//evil.com/x", b), None);
    }

    /// Manual check against the real voice files (not in the repo):
    /// `TULAR_VOICE_DIR=<dir with rules.json and kalke_idiom.json> cargo test real_rules -- --ignored --nocapture`
    #[test]
    #[ignore = "needs TULAR_VOICE_DIR"]
    fn real_rules_compile_report() {
        let dir = std::env::var("TULAR_VOICE_DIR").expect("TULAR_VOICE_DIR");
        let rd = |n: &str| std::fs::read_to_string(std::path::Path::new(&dir).join(n)).ok();
        let v = VoiceRules::load(
            rd("rules.json").as_deref(),
            rd("kalke_idiom.json").as_deref(),
        );
        println!("compiled {} skipped {}", v.compiled, v.skipped.len());
        for (id, why) in &v.skipped {
            println!("skipped {id}: {why}");
        }
        if let Ok(f) = std::env::var("TULAR_PARITY_FILE") {
            let t = std::fs::read_to_string(f).expect("parity file");
            for f in v.lint(&t) {
                println!(
                    "PARITY {} {} {} {}",
                    f.rule,
                    f.severity,
                    f.scope,
                    f.line.map_or("None".to_string(), |l| l.to_string())
                );
            }
        }
        let sample = "Gue bilang lo harus muncul sebagai suami \u{2014} bener.\n## Judul kita\n";
        for f in v.lint(sample) {
            println!("finding {} {} {}", f.rule, f.severity, f.scope);
        }
    }
}
