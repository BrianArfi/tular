//! `GET /r/{site_slug}/{code}`: count the click, then 302 to the landing page with `ref` and `via=t`.
use crate::{app::AppState, error::AppResult, ratelimit::client_ip};
use axum::{
    Router,
    extract::{ConnectInfo, Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing::get,
};
use std::net::SocketAddr;
use tular_core::{Actor, SiteCtx, accounts, sites};
use tular_referral::{ClickSource, clicks, program};
use url::Url;

pub fn routes() -> Router<AppState> {
    Router::new().route("/r/{slug}/{code}", get(go))
}

fn found(to: &str) -> Response {
    let mut res = StatusCode::FOUND.into_response();
    if let Ok(v) = HeaderValue::from_str(to) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

/// Destination with `ref=CODE&via=t` added to whatever query it already has.
pub fn with_ref(dest: &str, code: &str) -> Option<String> {
    let mut u = Url::parse(dest).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let keep: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| k != "ref" && k != "via")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut q = u.query_pairs_mut();
        q.clear();
        for (k, v) in &keep {
            q.append_pair(k, v);
        }
        q.append_pair("ref", code);
        q.append_pair("via", "t");
    }
    Some(u.to_string())
}

async fn go(
    State(state): State<AppState>,
    Path((slug, code)): Path<(String, String)>,
    parts: Parts,
) -> AppResult<Response> {
    let site = sites::by_slug(&state.db, &slug).await?;
    let code = code.trim().to_uppercase();
    let headers: &HeaderMap = &parts.headers;
    let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>();
    let ip = client_ip(state.cfg.trust_proxy, headers, peer).to_string();
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let referer = headers.get(header::REFERER).and_then(|v| v.to_str().ok());
    let hit = clicks::track(
        &state.db,
        &state.secrets,
        &site,
        &code,
        &ip,
        ua,
        ClickSource::Redirect,
        referer,
    )
    .await?;
    if hit.is_none() {
        return Ok(found(&site.url));
    }
    let owner = accounts::get(&state.db, &site.account_id).await?;
    let ctx = SiteCtx {
        site: site.clone(),
        account: owner,
        actor: Actor::System,
        key_kind: None,
    };
    let landing = program::get(&state.db, &ctx)
        .await?
        .and_then(|p| p.landing_url)
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| site.url.clone());
    let to = with_ref(&landing, &code)
        .or_else(|| with_ref(&site.url, &code))
        .unwrap_or_else(|| site.url.clone());
    Ok(found(&to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_ref_and_via() {
        assert_eq!(
            with_ref("https://shop.example.com/promo", "RINA").as_deref(),
            Some("https://shop.example.com/promo?ref=RINA&via=t")
        );
        assert_eq!(
            with_ref("https://a.test/?x=1&ref=OLD", "NEW").as_deref(),
            Some("https://a.test/?x=1&ref=NEW&via=t")
        );
        assert!(with_ref("javascript:alert(1)", "X").is_none());
    }
}
