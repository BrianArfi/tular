//! Prompt text and JSON schemas for plan, generate and judge calls.
//!
//! The first system block of each kind is byte-identical across items (no ids, no times) so the
//! prompt cache hits. Per-item data goes in the user message.
use super::{BlogData, allowed_urls, blog_prefix, claude::SysBlock, store::Post};
use serde_json::{Value, json};

pub const KINDS: [&str; 5] = ["guide", "explainer", "list", "mistakes", "comparison"];
pub const INTENTS: [&str; 3] = ["informational", "commercial", "navigational"];

#[derive(Debug, Clone, PartialEq)]
pub struct Pillar {
    pub name: String,
    pub share: f64,
}

/// Pillars from a strategy file: lines like `1. Name (25%): description`.
pub fn pillars(strategy: &str) -> Vec<Pillar> {
    let mut out = Vec::new();
    for line in strategy.lines() {
        let l = line.trim();
        let Some((num, rest)) = l.split_once(". ") else {
            continue;
        };
        if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Some(open) = rest.find('(') else { continue };
        let Some(close) = rest[open..].find("%)") else {
            continue;
        };
        let Ok(share) = rest[open + 1..open + close].trim().parse::<f64>() else {
            continue;
        };
        out.push(Pillar {
            name: rest[..open].trim().to_string(),
            share,
        });
    }
    out
}

/// A `## ` section whose heading starts with one of `names`, up to the next `## `.
pub fn section(md: &str, names: &[&str]) -> Option<String> {
    let mut out = String::new();
    let mut on = false;
    for line in md.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            if on {
                break;
            }
            on = names
                .iter()
                .any(|n| h.trim().to_lowercase().starts_with(&n.to_lowercase()));
        }
        if on {
            out.push_str(line);
            out.push('\n');
        }
    }
    (!out.is_empty()).then_some(out)
}

pub fn content_rules(data: &BlogData, lang: &str) -> String {
    let names: &[&str] = if lang == "en" {
        &["content rules"]
    } else {
        &["aturan isi"]
    };
    section(data.strategy(lang), names).unwrap_or_else(|| data.strategy(lang).to_string())
}

fn lang_name(lang: &str) -> &'static str {
    if lang == "en" {
        "English"
    } else {
        "Indonesian (casual Jakarta register, reader addressed as lo)"
    }
}

const HARD_RULES: &str = "\
Hard rules for every article:
- Never use the em dash or en dash characters anywhere. Use a comma, a period or a new sentence.
- Body is markdown: intro paragraph first, then H2 sections, H3 allowed inside them. No H1, no raw HTML, no images, no tables of fake data. The FAQ goes in the separate faq field, never in the body.
- 1,100 to 1,700 words in body_md. 4 to 7 H2 sections.
- Title at most 65 characters and it must contain the primary keyword (inflection is fine). Meta description 120 to 155 characters.
- Numbers about Tular only from the fact sheet. Worked examples must be labeled as examples. Never invent statistics, studies, surveys, quotes, testimonials, customer names or case studies. Never name competitor products.
- Mention Tular naturally at most three times in the body. Close with one clear next step. The article must stay useful for readers who never use Tular.
- Internal links: only the allowed site URLs and the other posts listed in the system prompt, written as normal markdown links with root-relative paths. 1 to 3 site links, plus links to other posts only when they truly fit.
- If an AI agent could do the task, include one copy-ready prompt in a fenced code block.
- Open with a short second-person scene (a moment the reader knows, its consequence, the turning point), not a named person and not an invented first-person story.";

/// Stable prefix shared by every plan call for a language.
pub fn plan_system(data: &BlogData, lang: &str) -> Vec<SysBlock> {
    let t = format!(
        "You are the editorial planner for the Tular blog. Write plan items in {lang_name}.\n\n\
         # Strategy\n{strategy}\n\n# Product fact sheet\n{facts}\n\n\
         # Planning rules\n\
         - Every item is a distinct article with its own primary keyword. No two items may target the same or near-identical keyword, and no two titles may be near duplicates.\n\
         - slug: lowercase ascii letters, digits and hyphens only, at most 70 characters, derived from the title.\n\
         - pillar must be exactly one of the pillar names from the strategy (copy the text before the percentage).\n\
         - kind is one of guide, explainer, list, mistakes, comparison. Mix them. intent is informational, commercial or navigational (mostly informational).\n\
         - angle: one or two sentences saying what makes this article specific and useful.\n\
         - outline: 4 to 7 H2 headings.\n\
         - link_slugs: 0 to 3 slugs of OTHER planned posts that this article should link to (only slugs that exist in the list you are given or in the same response).\n\
         - Never use the em dash or en dash characters. Never name competitor products.\n\
         Respond with JSON only.",
        lang_name = lang_name(lang),
        strategy = data.strategy(lang),
        facts = data.facts
    );
    vec![SysBlock::cached(t)]
}

pub fn plan_user(
    lang: &str,
    n: usize,
    quotas: &[(String, i64)],
    existing: &[(String, String)],
) -> String {
    let mut s = format!(
        "Plan exactly {n} new articles for the {lang} blog.\n\nPillar quota for this response (items per pillar):\n"
    );
    for (name, q) in quotas {
        s.push_str(&format!("- {name}: {q}\n"));
    }
    if existing.is_empty() {
        s.push_str("\nNothing is planned yet.\n");
    } else {
        s.push_str("\nAlready planned (do not repeat or cannibalise these; format `slug | primary keyword`):\n");
        for (slug, kw) in existing {
            s.push_str(&format!("{slug} | {kw}\n"));
        }
    }
    s
}

pub fn plan_schema(pillar_names: &[String]) -> Value {
    let pillar = if pillar_names.is_empty() {
        json!({"type": "string"})
    } else {
        json!({"type": "string", "enum": pillar_names})
    };
    json!({
        "type": "object",
        "properties": {"items": {"type": "array", "items": {
            "type": "object",
            "properties": {
                "title": {"type": "string"},
                "slug": {"type": "string"},
                "primary_keyword": {"type": "string"},
                "secondary_keywords": {"type": "array", "items": {"type": "string"}},
                "pillar": pillar,
                "kind": {"type": "string", "enum": KINDS},
                "intent": {"type": "string", "enum": INTENTS},
                "angle": {"type": "string"},
                "outline": {"type": "array", "items": {"type": "string"}},
                "link_slugs": {"type": "array", "items": {"type": "string"}}
            }
        }}}
    })
}

/// The two cached system blocks of a generation run: writing brief, then the link catalogue.
pub fn gen_system(data: &BlogData, lang: &str, others: &[(String, String)]) -> Vec<SysBlock> {
    let mut brief = format!(
        "You write articles for the Tular blog in {lang_name}. Output JSON only, matching the schema.\n\n\
         # Strategy\n{strategy}\n\n# Product fact sheet\n{facts}\n\n# {hard}",
        lang_name = lang_name(lang),
        strategy = data.strategy(lang),
        facts = data.facts,
        hard = HARD_RULES,
    );
    if lang == "id"
        && let Some(g) = &data.voice_guide
    {
        brief.push_str("\n\n# Voice guide (follow it exactly)\n");
        brief.push_str(g);
    }
    let prefix = blog_prefix(lang);
    let mut links = String::from(
        "# Allowed site URLs (use only these for site links; the page names in the strategy are indicative)\n",
    );
    for u in allowed_urls(lang) {
        links.push_str(&format!("- {u}\n"));
    }
    links.push_str(&format!(
        "\n# Other posts in this language (link as {prefix}/<slug>; never link to the post you are writing)\n"
    ));
    for (slug, title) in others {
        links.push_str(&format!("- {slug} | {title}\n"));
    }
    vec![SysBlock::cached(brief), SysBlock::cached(links)]
}

pub fn gen_user(p: &Post, notes: Option<&str>) -> String {
    let item = json!({
        "title": p.title,
        "slug": p.slug,
        "primary_keyword": p.primary_keyword,
        "secondary_keywords": p.keywords(),
        "pillar": p.pillar,
        "kind": p.kind,
        "intent": p.intent,
        "angle": p.angle,
        "outline": p.outline(),
        "link_slugs": p.link_slugs(),
    });
    let mut s = format!(
        "Write this article now. The plan item:\n{}\n\nThe title field you return may refine the planned title but must keep the primary keyword and stay within 65 characters.",
        serde_json::to_string_pretty(&item).unwrap_or_default()
    );
    if let Some(n) = notes {
        s.push_str("\n\nA previous draft of this article failed review. Write a new full version that fixes every point below:\n");
        s.push_str(n);
    }
    s
}

pub fn gen_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "title": {"type": "string"},
            "meta_description": {"type": "string"},
            "body_md": {"type": "string"},
            "faq": {"type": "array", "items": {"type": "object", "properties": {"q": {"type": "string"}, "a": {"type": "string"}}}},
            "tags": {"type": "array", "items": {"type": "string"}}
        }
    })
}

pub fn judge_system(data: &BlogData, lang: &str) -> Vec<SysBlock> {
    let rules = content_rules(data, lang);
    let t = if lang == "id" {
        format!(
            "You are a strict Indonesian language editor and fact checker for the Tular blog.\n\n\
             # Voice guide (verbatim)\n{guide}\n\n# Content rules for the blog\n{rules}\n\n\
             # Product fact sheet\n{facts}\n\n# Your job\n\
             Read the article. Decide whether it sounds like a native Jakarta speaker wrote it (natural), not like a translation. \
             Score 1 to 5 (5 = indistinguishable from a native writer who follows the guide, 4 = publishable, 3 or below = needs work). \
             List every calque (word for word English idiom): quote the exact Indonesian text, the English source phrase, the intended meaning, and a drop-in Indonesian fix of similar length. \
             List other issues (quote, fix, why) that break the voice guide or content rules. \
             List factual_risks: claims about Tular, numbers, laws or technology that are not supported by the fact sheet or are invented (quote, why). Worked examples labeled as examples are fine. \
             Quotes must be copied exactly from the article and be unique enough to find once. Respond with JSON only.",
            guide = data
                .voice_guide
                .as_deref()
                .unwrap_or("(voice guide not provided)"),
            facts = data.facts,
        )
    } else {
        format!(
            "You are a strict editor and fact checker for the Tular blog (English).\n\n\
             # Content rules for the blog\n{rules}\n\n# Product fact sheet\n{facts}\n\n# Your job\n\
             Read the article. Score 1 to 5 (5 = excellent, plain and direct, 4 = publishable, 3 or below = needs work). \
             List issues (quote, fix, why) that break the content rules or read as awkward, padded or generic. \
             List factual_risks: claims about Tular, numbers, laws or technology that are not supported by the fact sheet or are invented (quote, why). Worked examples labeled as examples are fine. \
             Quotes must be copied exactly from the article and be unique enough to find once. Respond with JSON only.",
            facts = data.facts,
        )
    };
    vec![SysBlock::cached(t)]
}

pub fn judge_user(p: &Post) -> String {
    let faq: Vec<String> = p
        .faq()
        .iter()
        .map(|f| format!("Q: {}\nA: {}", f.q, f.a))
        .collect();
    format!(
        "Title: {}\nMeta description: {}\nPrimary keyword: {}\n\n# Body\n{}\n\n# FAQ\n{}",
        p.title,
        p.description,
        p.primary_keyword,
        p.body_md,
        faq.join("\n\n")
    )
}

pub fn judge_schema(lang: &str) -> Value {
    let issue = json!({"type":"object","properties":{"quote":{"type":"string"},"fix":{"type":"string"},"why":{"type":"string"}}});
    let risk =
        json!({"type":"object","properties":{"quote":{"type":"string"},"why":{"type":"string"}}});
    if lang == "id" {
        json!({
            "type": "object",
            "properties": {
                "natural": {"type": "boolean"},
                "score": {"type": "integer"},
                "calques": {"type": "array", "items": {"type":"object","properties":{"quote":{"type":"string"},"english":{"type":"string"},"intent":{"type":"string"},"fix":{"type":"string"}}}},
                "issues": {"type": "array", "items": issue},
                "factual_risks": {"type": "array", "items": risk}
            }
        })
    } else {
        json!({
            "type": "object",
            "properties": {
                "score": {"type": "integer"},
                "issues": {"type": "array", "items": issue},
                "factual_risks": {"type": "array", "items": risk}
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pillars_parse() {
        let md = "## Pillars\n1. Agent-first operations (25%): x\n2. Referral (25%): y\n5. Growth (15%): z\n- not a pillar (5%)\n";
        let p = pillars(md);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].name, "Agent-first operations");
        assert_eq!(p[2].share, 15.0);
    }

    #[test]
    fn section_cut() {
        let md = "## A\na\n## Content rules\nr1\nr2\n## Z\nz\n";
        assert_eq!(
            section(md, &["content rules"]).unwrap(),
            "## Content rules\nr1\nr2\n"
        );
        assert!(section(md, &["nope"]).is_none());
    }

    #[test]
    fn prompts_have_no_dashes() {
        let d = BlogData {
            strategy_id: "s".into(),
            strategy_en: "s".into(),
            facts: "f".into(),
            ..Default::default()
        };
        for lang in ["id", "en"] {
            let mut all = String::new();
            for b in gen_system(&d, lang, &[])
                .iter()
                .chain(plan_system(&d, lang).iter())
                .chain(judge_system(&d, lang).iter())
            {
                all.push_str(&b.text);
            }
            assert!(
                !all.contains('\u{2014}') && !all.contains('\u{2013}'),
                "{lang}"
            );
        }
    }
}
