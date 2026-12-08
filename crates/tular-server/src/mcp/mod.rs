//! Remote MCP server at `/mcp` (contract section 8): rmcp Streamable HTTP, stateless, JSON
//! responses. A bearer middleware authenticates `tular_ak_` / `tular_sk_` keys before rmcp sees
//! the request and puts the principal into the request extensions; tools read it back from the
//! `http::request::Parts` that rmcp injects into the request context.
//!
//! `/mcp/k/{key}` is the connector link: the same server with the key in the path, for apps
//! whose "add custom connector" box takes only a URL (Claude Desktop, claude.ai, ChatGPT).
//! The link is the key: it is shown once in the panel and revoked like any key.
mod tools;

use crate::{api::extract::authenticate, app::AppState, error::AppError};
use axum::{
    Extension, Router,
    body::Body,
    extract::{Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, GetPromptRequestParams, GetPromptResponse,
        Implementation, ListPromptsResult, ListResourcesResult, ListToolsResult,
        PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, Resource, ResourceContents, ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
    },
};
use std::sync::Arc;
use tower::ServiceExt;
use tular_core::{Account, ApiKeyInfo, KeyKind};

pub const DOCS_URI: &str = "tular://docs/integration";

/// Authenticated caller, stored in the request extensions by [`auth`].
#[derive(Clone)]
pub struct McpCaller {
    pub state: AppState,
    pub account: Account,
    pub key: ApiKeyInfo,
}

const INSTRUCTIONS: &str = "Tular is a promo and referral engine for websites: discount promos with limited slots, promo codes, affiliate links with two commission levels, and signed webhooks. \
Account keys (tular_ak_) must pass `site` (slug or id) to every site tool; secret keys (tular_sk_) are bound to one site and may omit it. \
Money is an integer in minor units (IDR has no decimals: 199000 means Rp199.000). Percent values are basis points (1000 = 10%, 10000 = 100%). \
Times are RFC 3339 strings. Errors come back as tool errors with the same JSON body as the REST API. \
Read the tular://docs/integration resource for the integration guide, and use the launch_promo prompt to set up an early bird promo.";

#[derive(Clone, Default)]
pub struct TularMcp;

fn caller(ctx: &RequestContext<RoleServer>) -> Result<McpCaller, ErrorData> {
    ctx.extensions
        .get::<axum::http::request::Parts>()
        .and_then(|p| p.extensions.get::<McpCaller>())
        .cloned()
        .ok_or_else(|| ErrorData::internal_error("missing authenticated caller", None))
}

impl ServerHandler for TularMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new("tular", env!("CARGO_PKG_VERSION")))
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult {
            tools: tools::tool_defs(),
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let cx = caller(&ctx)?;
        let args = serde_json::Value::Object(request.arguments.unwrap_or_default());
        Ok(tools::call(&cx, request.name.as_ref(), args).await.into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(ListResourcesResult {
            resources: vec![
                Resource::new(DOCS_URI, "Tular integration guide")
                    .with_description(
                        "How to integrate Tular into a site: widget, API, MCP, webhooks.",
                    )
                    .with_mime_type("text/markdown"),
            ],
            ..Default::default()
        })
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri != DOCS_URI {
            return Err(ErrorData::resource_not_found(
                format!("unknown resource {}", request.uri),
                None,
            ));
        }
        Ok(ReadResourceResult::new(vec![
            ResourceContents::text(crate::web::public::LLMS_FULL_TXT, DOCS_URI)
                .with_mime_type("text/markdown"),
        ])
        .into())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult {
            prompts: vec![tools::launch_promo_prompt()],
            ..Default::default()
        })
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _ctx: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        if request.name != "launch_promo" {
            return Err(ErrorData::invalid_params(
                format!("unknown prompt {}", request.name),
                None,
            ));
        }
        let args = request.arguments.unwrap_or_default();
        Ok(tools::launch_promo_result(&args).into())
    }
}

type Mcp = StreamableHttpService<TularMcp, NeverSessionManager>;

/// Bearer auth before rmcp: 401 with `WWW-Authenticate: Bearer` without a valid key, 403 for pk.
async fn entry(
    State(state): State<AppState>,
    Extension(service): Extension<Mcp>,
    mut req: Request,
) -> Response {
    match authenticate(&state, req.headers()).await {
        Ok((account, key)) => {
            if key.kind == KeyKind::Pk {
                return AppError::new(
                    StatusCode::FORBIDDEN,
                    "secret_key_required",
                    "MCP needs a secret or account key",
                )
                .into_response();
            }
            req.extensions_mut().insert(McpCaller {
                state,
                account,
                key,
            });
            match service.oneshot(req).await {
                Ok(res) => res.map(Body::new),
                Err(never) => match never {},
            }
        }
        Err(e) => {
            let mut res = e.into_response();
            if res.status() == StatusCode::UNAUTHORIZED {
                res.headers_mut().insert(
                    header::WWW_AUTHENTICATE,
                    HeaderValue::from_static("Bearer realm=\"tular\""),
                );
            }
            res
        }
    }
}

/// `/mcp/k/{key}`: copy the key from the path into the `Authorization` header and continue as
/// [`entry`]. Only account and secret keys qualify; anything else is a plain 401.
async fn entry_link(
    State(state): State<AppState>,
    Extension(service): Extension<Mcp>,
    Path(key): Path<String>,
    mut req: Request,
) -> Response {
    let ok = (key.starts_with("tular_ak_") || key.starts_with("tular_sk_"))
        && key.len() < 200
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    let value = ok
        .then(|| HeaderValue::from_str(&format!("Bearer {key}")).ok())
        .flatten();
    let Some(value) = value else {
        return AppError::from(tular_core::Error::Unauthorized).into_response();
    };
    req.headers_mut().insert(header::AUTHORIZATION, value);
    entry(State(state), Extension(service), req).await
}

/// Host names the MCP transport accepts: the host of `TULAR_BASE_URL` (any port, so a proxy
/// that keeps or drops the port both work) plus the loopback names for local use and the
/// Docker healthcheck. This is rmcp's DNS-rebinding guard.
pub fn allowed_hosts(cfg: &tular_core::Config) -> Vec<String> {
    let mut hosts: Vec<String> = ["localhost", "127.0.0.1", "::1"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(h) = url::Url::parse(&cfg.base_url).ok().and_then(|u| {
        u.host_str()
            .map(|h| h.trim_matches(['[', ']']).to_ascii_lowercase())
    }) && !hosts.contains(&h)
    {
        hosts.push(h);
    }
    hosts
}

pub fn routes(cfg: &tular_core::Config) -> Router<AppState> {
    let config = StreamableHttpServerConfig::default()
        // Stateless: no session ids, every POST stands alone.
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_sse_keep_alive(None)
        // DNS-rebinding guard: only our own public host and loopback may be addressed.
        .with_allowed_hosts(allowed_hosts(cfg));
    let service: Mcp = StreamableHttpService::new(
        || Ok(TularMcp),
        Arc::new(NeverSessionManager::default()),
        config,
    );
    Router::new()
        .route("/mcp", any(entry))
        .route("/mcp/k/{key}", any(entry_link))
        .layer(Extension(service))
}
