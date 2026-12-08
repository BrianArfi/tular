//! `/panel/agent`: the main door of the panel. One button makes an account key (`tular_ak_`),
//! then the page shows every way to hand it to an agent: a connector link for apps that take
//! only a URL, a prompt for any other agent, and the editor configs. Works with zero sites,
//! because the agent creates the site itself.
use super::{Nav, Q, csrf, done, failed, flash_msg_tr, nav_for};
use crate::{
    app::AppState,
    error::AppResult,
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tular_core::{KeyKind, Tr, auth, sites};

pub struct AgentKeyRow {
    pub name: String,
    pub prefix: String,
    pub last_used: String,
    pub revoke_action: String,
}

pub struct AgentSnippets {
    pub link: String,
    pub prompt: String,
    pub claude: String,
    pub cursor: String,
    pub vscode: String,
}

#[derive(Template)]
#[template(path = "panel/agent.html")]
struct AgentPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    /// The raw key, only right after it was made.
    new_key: Option<String>,
    keys: Vec<AgentKeyRow>,
    snippets: AgentSnippets,
    /// (element id, text) per example request.
    examples: Vec<(String, String)>,
    /// The "do it by hand" line under the page, with its link.
    manual_html: String,
}

/// Every snippet for one key (raw, or a placeholder when no fresh key is on screen).
pub fn agent_snippets(tr: Tr, base: &str, key: &str) -> AgentSnippets {
    let link = format!("{base}/mcp/k/{key}");
    AgentSnippets {
        prompt: tr.tf(
            "panel.agent.prompt",
            &[
                ("mcp", &format!("{base}/mcp")),
                ("key", key),
                ("link", &link),
                ("docs", &format!("{base}/llms-full.txt")),
            ],
        ),
        claude: format!(
            "claude mcp add --transport http tular {base}/mcp \\\n  --header \"Authorization: Bearer {key}\""
        ),
        cursor: format!(
            "{{\n  \"mcpServers\": {{\n    \"tular\": {{\n      \"url\": \"{base}/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {key}\" }}\n    }}\n  }}\n}}"
        ),
        vscode: format!(
            "{{\n  \"servers\": {{\n    \"tular\": {{\n      \"type\": \"http\",\n      \"url\": \"{base}/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {key}\" }}\n    }}\n  }}\n}}"
        ),
        link,
    }
}

async fn build(
    state: &AppState,
    user: &SessionUser,
    q: &Q,
    new_key: Option<String>,
) -> AppResult<Response> {
    let tr = Tr::new(user.account.locale);
    let list = sites::list(&state.db, &user.account.id).await?;
    let mut nav = nav_for(state, user, list.first(), "agent").await?;
    nav.flash = flash_msg_tr(tr, q);
    let keys = auth::list_keys(&state.db, &user.account.id, None)
        .await?
        .into_iter()
        .filter(|k| k.kind == KeyKind::Ak && k.revoked_at.is_none())
        .map(|k| AgentKeyRow {
            name: if k.name.is_empty() {
                tr.t("panel.int.unnamed")
            } else {
                k.name.clone()
            },
            prefix: k.prefix.clone(),
            last_used: k
                .last_used_at
                .map(|t| tr.datetime(t, "Asia/Jakarta"))
                .unwrap_or_else(|| tr.t("panel.int.never")),
            revoke_action: format!("/panel/agent/keys/{}/revoke", k.id),
        })
        .collect();
    let placeholder = tr.t("panel.agent.placeholder");
    let key_text = new_key.as_deref().unwrap_or(placeholder.as_str());
    let page = AgentPage {
        csrf: Some(user.csrf.clone()),
        nav,
        tr,
        snippets: agent_snippets(tr, &state.cfg.base_url, key_text),
        new_key,
        keys,
        examples: (1..=4)
            .map(|i| {
                (
                    format!("agent-ex{i}"),
                    tr.t(&format!("panel.agent.example{i}")),
                )
            })
            .collect(),
        manual_html: if list.is_empty() {
            tr.tf1(
                "panel.agent.manual",
                "link",
                &format!(
                    "<a href=\"/panel/sites/new\">{}</a>",
                    tr.t("panel.agent.manual_link")
                ),
            )
        } else {
            tr.tf1(
                "panel.agent.manual_site",
                "link",
                &format!(
                    "<a href=\"/panel\">{}</a>",
                    tr.t("panel.agent.manual_site_link")
                ),
            )
        },
    };
    let mut res = render(page)?.into_response();
    // The fresh key is in the HTML: never cache it.
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    build(&state, &user, &q, None).await
}

#[derive(Deserialize, Default)]
pub struct CsrfOnly {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
}

/// `POST /panel/agent/key`: one click, no form. The key is named after its number.
pub async fn create_key(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let tr = Tr::new(user.account.locale);
    let n = auth::list_keys(&state.db, &user.account.id, None)
        .await?
        .iter()
        .filter(|k| k.kind == KeyKind::Ak)
        .count();
    let name = tr.tf1("panel.agent.key_name", "n", &(n + 1).to_string());
    let (_info, raw) =
        auth::create_key(&state.db, &user.account.id, None, KeyKind::Ak, &name).await?;
    build(&state, &user, &Q::default(), Some(raw)).await
}

pub async fn revoke_key(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(id): Path<String>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let back = "/panel/agent";
    match auth::revoke_key(&state.db, &user.account.id, &id).await {
        Ok(()) => Ok(done(back, "revoked")),
        Err(e) => failed(back, e),
    }
}
