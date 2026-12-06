//! `blog export` / `blog import`: one markdown file per post with a small front matter, so the
//! lead can run Brian's official gate on the files and import the fixes back.
use super::store::{self, Draft, Faq, Post};
use anyhow::{Context, Result, bail};
use std::path::Path;
use tular_core::Db;

const STATUSES: [&str; 4] = ["planned", "drafted", "ready", "held"];

fn q(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

pub fn render(p: &Post) -> String {
    format!(
        "---\nid: {}\nlang: {}\nslug: {}\nstatus: {}\ntitle: {}\ndescription: {}\nfaq: {}\ntags: {}\n---\n\n{}\n",
        p.id,
        p.lang,
        p.slug,
        p.status,
        q(&p.title),
        q(&p.description),
        store::js(&p.faq()),
        store::js(&p.tags()),
        p.body_md.trim()
    )
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub faq: Option<Vec<Faq>>,
    pub tags: Option<Vec<String>>,
    pub body: String,
}

pub fn parse(text: &str) -> Result<Parsed> {
    let rest = text.strip_prefix("---\n").context("missing front matter")?;
    let end = rest.find("\n---\n").context("front matter is not closed")?;
    let (head, body) = (&rest[..end], &rest[end + 5..]);
    let mut p = Parsed {
        body: body.trim().to_string(),
        ..Default::default()
    };
    for line in head.lines() {
        let Some((k, v)) = line.split_once(": ") else {
            continue;
        };
        match k {
            "id" => p.id = v.trim().to_string(),
            "title" => {
                p.title = Some(serde_json::from_str(v).context("title must be a JSON string")?)
            }
            "description" => {
                p.description =
                    Some(serde_json::from_str(v).context("description must be a JSON string")?)
            }
            "faq" => p.faq = Some(serde_json::from_str(v).context("faq must be JSON")?),
            "tags" => p.tags = Some(serde_json::from_str(v).context("tags must be JSON")?),
            _ => {}
        }
    }
    if p.id.is_empty() {
        bail!("front matter has no id");
    }
    Ok(p)
}

pub async fn export(db: &Db, lang: &str, status: Option<&str>, dir: &Path) -> Result<usize> {
    let lang = super::check_lang(lang)?;
    if let Some(s) = status
        && !STATUSES.contains(&s)
    {
        bail!("unknown status {s}");
    }
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let posts = store::all_for_lang(db, lang).await?;
    let mut n = 0;
    for p in posts
        .iter()
        .filter(|p| status.is_none_or(|s| p.status == s) && !p.body_md.is_empty())
    {
        std::fs::write(dir.join(format!("{}.md", p.slug)), render(p))?;
        n += 1;
    }
    Ok(n)
}

/// Update title/description/body/faq/tags of existing posts. Status stays unless `status` is given.
pub async fn import(db: &Db, dir: &Path, status: Option<&str>) -> Result<usize> {
    if let Some(s) = status
        && !STATUSES.contains(&s)
    {
        bail!("unknown status {s}");
    }
    let mut n = 0;
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("cannot read {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    files.sort();
    for f in files {
        let text = std::fs::read_to_string(&f)?;
        let parsed = parse(&text).with_context(|| f.display().to_string())?;
        let Some(cur) = store::get(db, &parsed.id).await? else {
            println!(
                "import: skipping {} (unknown id {})",
                f.display(),
                parsed.id
            );
            continue;
        };
        let faq = parsed.faq.unwrap_or_else(|| cur.faq());
        let tags = parsed.tags.unwrap_or_else(|| cur.tags());
        let title = parsed.title.unwrap_or_else(|| cur.title.clone());
        let description = parsed
            .description
            .unwrap_or_else(|| cur.description.clone());
        store::save_draft(
            db,
            &cur.id,
            &Draft {
                title: &title,
                description: &description,
                body_md: &parsed.body,
                faq: &faq,
                tags: &tags,
                model: cur.model.as_deref().unwrap_or(""),
            },
            status.unwrap_or(&cur.status),
        )
        .await?;
        // save_draft clears the hold reason; keep it for posts that stay held, keep the slot
        if status.is_none() && cur.status == "held" {
            store::set_status(db, &cur.id, "held", cur.hold_reason.as_deref(), None).await?;
        }
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_front_matter() {
        let text = "---\nid: blg_1\nlang: id\nslug: x\nstatus: drafted\ntitle: \"Judul \\\"kutip\\\"\"\ndescription: \"d\"\nfaq: [{\"q\":\"a?\",\"a\":\"b\"}]\ntags: [\"t\"]\n---\n\nIsi paragraf.\n\n---\n\nLanjut.\n";
        let p = parse(text).unwrap();
        assert_eq!(p.id, "blg_1");
        assert_eq!(p.title.as_deref(), Some("Judul \"kutip\""));
        assert_eq!(p.faq.unwrap()[0].a, "b");
        assert_eq!(p.body, "Isi paragraf.\n\n---\n\nLanjut.");
        assert!(parse("no front matter").is_err());
    }
}
