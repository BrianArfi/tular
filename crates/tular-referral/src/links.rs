//! Affiliate link building: the site's own domain (`landing?ref=CODE`) or the Tular redirect
//! (`{base_url}/r/{slug}/{code}`), depending on `program.link_mode`.
use crate::{LinkMode, program::ProgramRow};
use tular_core::Site;
use url::Url;

/// Where the referral link lands: the program's landing page, else the site address.
fn destination<'a>(site: &'a Site, p: &'a ProgramRow) -> &'a str {
    p.landing_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(&site.url)
}

fn http_url(s: &str) -> Option<Url> {
    Url::parse(s.trim())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
}

/// `host[:port]/path` without `www.`, trailing slash, scheme, query and fragment.
fn page_key(s: &str) -> Option<String> {
    let u = http_url(s)?;
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!("{host}{port}{}", u.path().trim_end_matches('/')))
}

/// `dest` with `ref=CODE`. No `via=t`: that marks a click the redirect already counted, and here
/// the widget has to count it. Every other parameter stays.
fn with_ref(dest: &str, code: &str) -> Option<String> {
    let mut u = http_url(dest)?;
    let keep: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, v)| k != "ref" && !(k == "via" && v == "t"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    u.query_pairs_mut()
        .clear()
        .extend_pairs(&keep)
        .append_pair("ref", code);
    Some(u.to_string())
}

/// True when the widget reported itself on the current landing page.
fn widget_on_landing(site: &Site, p: &ProgramRow) -> bool {
    let seen = p.widget_page.as_deref().and_then(page_key);
    seen.is_some() && seen == page_key(destination(site, p))
}

/// Is `page` the landing page of this program?
pub(crate) fn is_landing(site: &Site, p: &ProgramRow, page: &str) -> bool {
    let k = page_key(page);
    k.is_some() && k == page_key(destination(site, p))
}

/// Affiliate link. `base` is empty when the caller has no `Config` (see `affiliates::with_base`).
pub(crate) fn link(base: &str, site: &Site, p: Option<&ProgramRow>, code: &str) -> String {
    p.filter(|p| match p.link_mode {
        LinkMode::Direct => true,
        LinkMode::Tular => false,
        LinkMode::Auto => widget_on_landing(site, p),
    })
    .filter(|_| !code.is_empty())
    .and_then(|p| with_ref(destination(site, p), code))
    .unwrap_or_else(|| format!("{base}/r/{}/{code}", site.slug))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ref_is_added_and_other_params_stay() {
        let f = |d| with_ref(d, "RINA").unwrap();
        assert_eq!(f("https://shop.test"), "https://shop.test/?ref=RINA");
        assert_eq!(
            f("https://shop.test/p?utm=ig&via=mail&ref=OLD#beli"),
            "https://shop.test/p?utm=ig&via=mail&ref=RINA#beli"
        );
        assert_eq!(f("https://shop.test/?via=t"), "https://shop.test/?ref=RINA");
        assert!(with_ref("javascript:alert(1)", "X").is_none());
    }

    #[test]
    fn page_key_ignores_noise_but_not_path_or_host() {
        let k = |s| page_key(s).unwrap();
        assert_eq!(k("https://www.Shop.test/p/?a=1#x"), k("http://shop.test/p"));
        assert_ne!(k("https://shop.test/p"), k("https://shop.test/q"));
        assert_ne!(k("https://shop.test"), k("https://app.shop.test"));
        assert_ne!(k("http://localhost:3000"), k("http://localhost:4000"));
    }
}
