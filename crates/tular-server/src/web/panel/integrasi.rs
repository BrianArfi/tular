//! `/panel/s/{slug}/integrasi`: API keys, MCP config, widget and server snippets.
use super::{Cx, Nav, Opt, Q, csrf, done, failed, opt, show_ts};
use crate::{
    app::AppState,
    error::AppResult,
    web::{auth::SessionUser, render},
};
use askama::Template;
use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use tular_core::{KeyKind, Tr, auth};

pub struct KeyRow {
    pub name: String,
    pub kind_label: String,
    pub tone: &'static str,
    pub prefix: String,
    pub last_used: String,
    pub revoke_action: String,
}

pub struct NewKey {
    pub name: String,
    pub raw: String,
}

pub struct Snippets {
    pub claude: String,
    pub cursor: String,
    pub vscode: String,
    pub widget: String,
    pub curl: String,
    pub node: String,
    pub php: String,
}

#[derive(Template)]
#[template(path = "panel/integrasi.html")]
struct IntegrasiPage {
    csrf: Option<String>,
    nav: Nav,
    tr: Tr,
    mcp_sub: String,
    docs_html: String,
    keys: Vec<KeyRow>,
    new_key: Option<NewKey>,
    kinds: Vec<Opt>,
    form_name: String,
    key_error: String,
    snippets: Snippets,
}

fn snippets(tr: Tr, base: &str, pk: &str) -> Snippets {
    let key = tr.t("panel.int.snip.key");
    let sk = tr.t("panel.int.snip.sk");
    let t = |k: &str| tr.t(&format!("panel.int.snip.{k}"));
    let (c_quote, c_record, c_start, c_after) = (t("quote"), t("record"), t("start"), t("after"));
    let (email, name) = (t("email"), t("name"));
    let code = tr.t("panel.ph.code");
    Snippets {
        claude: format!(
            "claude mcp add --transport http tular {base}/mcp \\\n  --header \"Authorization: Bearer {key}\""
        ),
        cursor: format!(
            "{{\n  \"mcpServers\": {{\n    \"tular\": {{\n      \"url\": \"{base}/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {key}\" }}\n    }}\n  }}\n}}"
        ),
        vscode: format!(
            "{{\n  \"servers\": {{\n    \"tular\": {{\n      \"type\": \"http\",\n      \"url\": \"{base}/mcp\",\n      \"headers\": {{ \"Authorization\": \"Bearer {key}\" }}\n    }}\n  }}\n}}"
        ),
        widget: format!("<script src=\"{base}/w.js\" data-key=\"{pk}\" defer></script>"),
        curl: format!(
            "# {c_quote}\ncurl -X POST {base}/v1/quote \\\n  -H \"Authorization: Bearer {sk}\" -H \"Content-Type: application/json\" \\\n  -d '{{\"subtotal\": 499000, \"code\": \"{code}\", \"ref\": \"RINA\", \"checkout_ref\": \"cart-123\", \"reserve\": true}}'\n\n# {c_record}\ncurl -X POST {base}/v1/conversions \\\n  -H \"Authorization: Bearer {sk}\" -H \"Content-Type: application/json\" \\\n  -d '{{\"order_id\": \"INV-1001\", \"quote_id\": \"quo_...\", \"amount_paid\": 179100, \"customer\": {{\"email\": \"{email}\", \"name\": \"{name}\"}}}}'"
        ),
        node: format!(
            "const TULAR = \"{base}\";\nconst headers = {{ Authorization: `Bearer ${{process.env.TULAR_SK}}`, \"Content-Type\": \"application/json\" }};\n\n// {c_start}\nconst quote = await (await fetch(`${{TULAR}}/v1/quote`, {{\n  method: \"POST\", headers,\n  body: JSON.stringify({{ subtotal: 499000, code, ref, checkout_ref: cartId, reserve: true }}),\n}})).json();\n\n// {c_after}\nawait fetch(`${{TULAR}}/v1/conversions`, {{\n  method: \"POST\", headers,\n  body: JSON.stringify({{ order_id: orderId, quote_id: quote.quote_id, amount_paid: quote.total, customer: {{ email }} }}),\n}});"
        ),
        php: format!(
            "<?php\n$ch = curl_init('{base}/v1/conversions');\ncurl_setopt_array($ch, [\n  CURLOPT_POST => true,\n  CURLOPT_RETURNTRANSFER => true,\n  CURLOPT_HTTPHEADER => ['Authorization: Bearer ' . getenv('TULAR_SK'), 'Content-Type: application/json'],\n  CURLOPT_POSTFIELDS => json_encode(['order_id' => $orderId, 'amount_paid' => $total, 'customer' => ['email' => $email]]),\n]);\n$result = json_decode(curl_exec($ch), true);"
        ),
    }
}

async fn build(
    state: &AppState,
    cx: Cx,
    new_key: Option<NewKey>,
    form_name: String,
    key_error: String,
) -> AppResult<Response> {
    let site = cx.site().clone();
    let tr = cx.tr;
    let all = auth::list_keys(&state.db, &cx.ctx.account.id, None).await?;
    let keys: Vec<KeyRow> = all
        .iter()
        .filter(|k| k.kind == KeyKind::Ak || k.site_id.as_deref() == Some(site.id.as_str()))
        .map(|k| KeyRow {
            name: if k.name.is_empty() {
                tr.t("panel.int.unnamed")
            } else {
                k.name.clone()
            },
            kind_label: tr.t(match k.kind {
                KeyKind::Pk => "panel.int.kind_label_pk",
                KeyKind::Sk => "panel.int.kind_label_sk",
                KeyKind::Ak => "panel.int.kind_label_ak",
            }),
            tone: match k.kind {
                KeyKind::Pk => "green",
                KeyKind::Sk => "amber",
                KeyKind::Ak => "blue",
            },
            prefix: k.prefix.clone(),
            last_used: k
                .last_used_at
                .map(|t| show_ts(tr, &site, t))
                .unwrap_or_else(|| tr.t("panel.int.never")),
            revoke_action: format!("/panel/s/{}/integrasi/keys/{}/revoke", site.slug, k.id),
        })
        .collect();
    let pk_text = match &new_key {
        Some(k) if k.raw.starts_with("tular_pk_") => k.raw.clone(),
        _ => all
            .iter()
            .find(|k| k.kind == KeyKind::Pk && k.site_id.as_deref() == Some(site.id.as_str()))
            .map(|k| format!("{}...", k.prefix))
            .unwrap_or_else(|| "tular_pk_...".into()),
    };
    let page = IntegrasiPage {
        csrf: cx.csrf.clone(),
        nav: cx.nav,
        tr,
        mcp_sub: tr.tf2(
            "panel.int.mcp_sub",
            "placeholder",
            &format!("<code>{}</code>", tr.t("panel.int.snip.key")),
            "slug",
            &format!("<code>{}</code>", site.slug),
        ),
        docs_html: tr.tf2(
            "panel.int.docs",
            "docs",
            "<a href=\"/docs\">/docs</a>",
            "api",
            "<a href=\"/docs/api\">/docs/api</a>",
        ),
        keys,
        new_key,
        kinds: vec![
            opt("pk", &tr.t("panel.int.kind_pk")),
            opt("sk", &tr.t("panel.int.kind_sk")),
            opt("ak", &tr.t("panel.int.kind_ak")),
        ],
        form_name,
        key_error,
        snippets: snippets(tr, &state.cfg.base_url, &pk_text),
    };
    let mut res = render(page)?.into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

pub async fn page(
    State(state): State<AppState>,
    user: SessionUser,
    Path(slug): Path<String>,
    Query(q): Query<Q>,
) -> AppResult<Response> {
    let cx = Cx::open(&state, &user, &slug, "integrasi", &q).await?;
    build(&state, cx, None, String::new(), String::new()).await
}

#[derive(Deserialize, Default)]
pub struct KeyPost {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: String,
}

pub async fn create_key(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(p): Form<KeyPost>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "integrasi", &Q::default()).await?;
    let tr = cx.tr;
    let name = p.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 80 {
        let mut res = build(
            &state,
            cx,
            None,
            name,
            tr.t("panel.int.key_name_err"),
        )
        .await?;
        *res.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
        return Ok(res);
    }
    let (kind, site_id) = match p.kind.as_str() {
        "sk" => (KeyKind::Sk, Some(cx.site().id.clone())),
        "ak" => (KeyKind::Ak, None),
        _ => (KeyKind::Pk, Some(cx.site().id.clone())),
    };
    let (_info, raw) = auth::create_key(
        &state.db,
        &cx.ctx.account.id,
        site_id.as_deref(),
        kind,
        &name,
    )
    .await?;
    build(
        &state,
        cx,
        Some(NewKey { name, raw }),
        String::new(),
        String::new(),
    )
    .await
}

#[derive(Deserialize, Default)]
pub struct CsrfOnly {
    #[serde(rename = "_csrf")]
    csrf: Option<String>,
}

pub async fn revoke_key(
    State(state): State<AppState>,
    user: SessionUser,
    headers: HeaderMap,
    Path((slug, id)): Path<(String, String)>,
    Form(p): Form<CsrfOnly>,
) -> AppResult<Response> {
    csrf(&user, &headers, &p.csrf)?;
    let cx = Cx::open(&state, &user, &slug, "integrasi", &Q::default()).await?;
    let back = format!("/panel/s/{}/integrasi", cx.site().slug);
    match auth::revoke_key(&state.db, &cx.ctx.account.id, &id).await {
        Ok(()) => Ok(done(&back, "revoked")),
        Err(e) => failed(&back, e),
    }
}
