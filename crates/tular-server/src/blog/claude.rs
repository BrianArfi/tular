//! Raw HTTP client for the Anthropic Messages API and Message Batches (no official Rust SDK).
//!
//! Rules this client follows: never sends temperature, top_p or top_k; sends no `thinking`
//! field; structured output through `output_config`; the large stable system block is cached.
//! Direct calls ask for the server-side fallback beta, batch requests never do.
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

pub const API_VERSION: &str = "2026-10-21";
pub const BETA_FALLBACK: &str = "server-side-fallback-2026-07-01";
pub const MAX_RETRIES: u32 = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
}

impl Usage {
    pub fn add(&mut self, o: &Usage) {
        self.input += o.input;
        self.output += o.output;
        self.cache_read += o.cache_read;
        self.cache_write += o.cache_write;
    }

    fn from_json(v: &Value) -> Usage {
        let n = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
        Usage {
            input: n("input_tokens"),
            output: n("output_tokens"),
            cache_read: n("cache_read_input_tokens"),
            cache_write: n("cache_creation_input_tokens"),
        }
    }
}

/// USD per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prices {
    pub input: f64,
    pub output: f64,
}

/// Known model prices; an env override (`TULAR_BLOG_PRICE_IN/OUT`) covers anything else.
pub fn prices(model: &str, over_in: Option<f64>, over_out: Option<f64>) -> Option<Prices> {
    if let (Some(i), Some(o)) = (over_in, over_out) {
        return Some(Prices {
            input: i,
            output: o,
        });
    }
    match model {
        "claude-opus-5-5" => Some(Prices {
            input: 4.0,
            output: 20.0,
        }),
        _ => None,
    }
}

/// Cost of one response. Cache write = 1.25x input, cache read = 0.05x input ($0.20/M at $4/M).
/// Batch results cost 50%.
pub fn cost_usd(p: &Prices, u: &Usage, batch: bool) -> f64 {
    let c = (u.input as f64 * p.input
        + u.output as f64 * p.output
        + u.cache_write as f64 * p.input * 1.25
        + u.cache_read as f64 * p.input * 0.05)
        / 1_000_000.0;
    if batch { c * 0.5 } else { c }
}

/// What came back from one model call, after looking at `stop_reason`.
#[derive(Debug, Clone)]
pub enum Outcome {
    Ok { text: String, usage: Usage },
    Refusal { category: String, usage: Usage },
    MaxTokens { usage: Usage },
    Other { reason: String, usage: Usage },
}

impl Outcome {
    pub fn usage(&self) -> Usage {
        match self {
            Outcome::Ok { usage, .. }
            | Outcome::Refusal { usage, .. }
            | Outcome::MaxTokens { usage }
            | Outcome::Other { usage, .. } => *usage,
        }
    }
}

/// Interpret a Messages API response body. `stop_reason` is checked before the content.
pub fn parse_message(v: &Value) -> Outcome {
    let usage = v.get("usage").map(Usage::from_json).unwrap_or_default();
    let stop = v.get("stop_reason").and_then(Value::as_str).unwrap_or("");
    match stop {
        "refusal" => {
            let category = v
                .pointer("/stop_details/category")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            Outcome::Refusal { category, usage }
        }
        "max_tokens" => Outcome::MaxTokens { usage },
        _ => {
            let text = v
                .get("content")
                .and_then(Value::as_array)
                .and_then(|a| {
                    a.iter()
                        .find(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                })
                .and_then(|b| b.get("text"))
                .and_then(Value::as_str);
            match text {
                Some(t) => Outcome::Ok {
                    text: t.to_string(),
                    usage,
                },
                None => Outcome::Other {
                    reason: format!("no text block (stop_reason {stop:?})"),
                    usage,
                },
            }
        }
    }
}

/// Make a JSON schema strict: every property required, no additional properties.
pub fn strict(mut schema: Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                if m.get("type").and_then(Value::as_str) == Some("object") {
                    if let Some(props) = m.get("properties").and_then(Value::as_object) {
                        let req: Vec<Value> =
                            props.keys().map(|k| Value::String(k.clone())).collect();
                        m.insert("required".into(), Value::Array(req));
                    }
                    m.insert("additionalProperties".into(), Value::Bool(false));
                }
                for x in m.values_mut() {
                    walk(x);
                }
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut schema);
    schema
}

/// System prompt block. Put the large stable one first with `cache = true`.
#[derive(Debug, Clone)]
pub struct SysBlock {
    pub text: String,
    pub cache: bool,
}

impl SysBlock {
    pub fn cached(text: impl Into<String>) -> Self {
        SysBlock {
            text: text.into(),
            cache: true,
        }
    }
    pub fn plain(text: impl Into<String>) -> Self {
        SysBlock {
            text: text.into(),
            cache: false,
        }
    }
}

/// Body of a `/v1/messages` request (also the `params` of a batch item).
pub fn request_body(
    model: &str,
    system: &[SysBlock],
    user: &str,
    schema: &Value,
    max_tokens: u32,
) -> Value {
    let sys: Vec<Value> = system
        .iter()
        .map(|b| {
            let mut o = json!({"type": "text", "text": b.text});
            if b.cache {
                o["cache_control"] = json!({"type": "ephemeral"});
            }
            o
        })
        .collect();
    json!({
        "model": model,
        "max_tokens": max_tokens,
        "system": sys,
        "messages": [{"role": "user", "content": user}],
        "output_config": {
            "effort": "medium",
            "format": {"type": "json_schema", "schema": strict(schema.clone())}
        }
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct BatchInfo {
    pub id: String,
    #[serde(default)]
    pub processing_status: String,
    pub results_url: Option<String>,
}

pub struct BatchItemResult {
    pub custom_id: String,
    pub result: std::result::Result<Outcome, String>,
}

#[derive(Clone)]
pub struct Claude {
    http: reqwest::Client,
    base: String,
    key: String,
    /// Base of the exponential backoff, milliseconds (tests use 1).
    pub backoff_ms: u64,
}

impl Claude {
    pub fn new(base: &str, key: &str) -> Result<Claude> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(900))
            .connect_timeout(Duration::from_secs(20))
            .user_agent(concat!("tular-blog/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Claude {
            http,
            base: base.trim_end_matches('/').to_string(),
            key: key.to_string(),
            backoff_ms: 2000,
        })
    }

    fn req(&self, m: reqwest::Method, path_or_url: &str, beta: bool) -> reqwest::RequestBuilder {
        let url = if path_or_url.starts_with("http") {
            path_or_url.to_string()
        } else {
            format!("{}{}", self.base, path_or_url)
        };
        let mut r = self
            .http
            .request(m, url)
            .header("x-api-key", &self.key)
            .header("anthropic-version", API_VERSION)
            .header("content-type", "application/json");
        if beta {
            r = r.header("anthropic-beta", BETA_FALLBACK);
        }
        r
    }

    /// Send with retries: 429, 5xx and connection errors back off (honouring `retry-after`);
    /// any other 4xx fails at once with the API's message.
    async fn send(
        &self,
        m: reqwest::Method,
        path: &str,
        body: Option<&Value>,
        beta: bool,
    ) -> Result<reqwest::Response> {
        let mut attempt = 0u32;
        loop {
            let mut rb = self.req(m.clone(), path, beta);
            if let Some(b) = body {
                rb = rb.json(b);
            }
            let (retry_after, err) = match rb.send().await {
                Ok(res) => {
                    let st = res.status();
                    if st.is_success() {
                        return Ok(res);
                    }
                    let ra = res
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.trim().parse::<f64>().ok());
                    let text = res.text().await.unwrap_or_default();
                    let msg = format!("HTTP {}: {}", st.as_u16(), api_error_message(&text));
                    if st.as_u16() == 429 || st.is_server_error() {
                        (ra, anyhow!(msg))
                    } else {
                        bail!(msg);
                    }
                }
                Err(e) => (None, anyhow!("request failed: {e}")),
            };
            if attempt >= MAX_RETRIES {
                return Err(err.context(format!("giving up after {MAX_RETRIES} retries")));
            }
            let wait = match retry_after {
                Some(s) => Duration::from_millis((s.clamp(0.0, 120.0) * 1000.0) as u64),
                None => Duration::from_millis((self.backoff_ms << attempt.min(6)).min(60_000)),
            };
            tracing::warn!("claude api: {err}; retry {} in {:?}", attempt + 1, wait);
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }

    /// One direct call. Adds the fallback beta header and `"fallbacks": "default"`.
    pub async fn message(&self, mut body: Value) -> Result<Outcome> {
        body["fallbacks"] = json!("default");
        let res = self
            .send(reqwest::Method::POST, "/v1/messages", Some(&body), true)
            .await?;
        let v: Value = res.json().await.context("bad JSON from /v1/messages")?;
        Ok(parse_message(&v))
    }

    /// Create a batch. Items must not carry `fallbacks`.
    pub async fn batch_create(&self, items: Vec<(String, Value)>) -> Result<BatchInfo> {
        let requests: Vec<Value> = items
            .into_iter()
            .map(|(id, mut params)| {
                if let Some(o) = params.as_object_mut() {
                    o.remove("fallbacks");
                }
                json!({"custom_id": id, "params": params})
            })
            .collect();
        let res = self
            .send(
                reqwest::Method::POST,
                "/v1/messages/batches",
                Some(&json!({ "requests": requests })),
                false,
            )
            .await?;
        res.json().await.context("bad JSON from batch create")
    }

    pub async fn batch_get(&self, id: &str) -> Result<BatchInfo> {
        let res = self
            .send(
                reqwest::Method::GET,
                &format!("/v1/messages/batches/{id}"),
                None,
                false,
            )
            .await?;
        res.json().await.context("bad JSON from batch get")
    }

    /// Fetch and parse the JSONL results of an ended batch.
    pub async fn batch_results(&self, url: &str) -> Result<Vec<BatchItemResult>> {
        let res = self.send(reqwest::Method::GET, url, None, false).await?;
        let text = res.text().await?;
        let mut out = Vec::new();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let v: Value = serde_json::from_str(line).context("bad JSONL line in batch results")?;
            let id = v
                .get("custom_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let kind = v
                .pointer("/result/type")
                .and_then(Value::as_str)
                .unwrap_or("");
            let result = match kind {
                "succeeded" => match v.pointer("/result/message") {
                    Some(m) => Ok(parse_message(m)),
                    None => Err("succeeded without message".to_string()),
                },
                "errored" => Err(format!(
                    "errored: {}",
                    v.pointer("/result/error/error/message")
                        .or_else(|| v.pointer("/result/error/message"))
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                )),
                other => Err(other.to_string()),
            };
            out.push(BatchItemResult {
                custom_id: id,
                result,
            });
        }
        Ok(out)
    }
}

fn api_error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| body.chars().take(200).collect())
}

/// Parse the JSON the model returned for a schema-constrained call.
pub fn parse_json<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T> {
    let t = text.trim();
    serde_json::from_str(t).with_context(|| {
        format!(
            "model output is not the expected JSON ({} chars)",
            t.chars().count()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_math() {
        let p = prices("claude-opus-5-5", None, None).unwrap();
        let u = Usage {
            input: 1_000_000,
            output: 1_000_000,
            cache_read: 1_000_000,
            cache_write: 1_000_000,
        };
        // 4 + 20 + 5 (write 1.25x) + 0.20 (read)
        assert!((cost_usd(&p, &u, false) - 29.2).abs() < 1e-9);
        assert!((cost_usd(&p, &u, true) - 14.6).abs() < 1e-9);
        assert!(prices("claude-mystery", None, None).is_none());
        assert!(prices("claude-mystery", Some(1.0), None).is_none());
        assert_eq!(
            prices("claude-mystery", Some(1.0), Some(2.0)),
            Some(Prices {
                input: 1.0,
                output: 2.0
            })
        );
    }

    #[test]
    fn stop_reason_comes_first() {
        let v = json!({"stop_reason":"refusal","stop_details":{"category":"cyber"},"content":[{"type":"text","text":"{}"}],"usage":{"input_tokens":3}});
        assert!(
            matches!(parse_message(&v), Outcome::Refusal { category, .. } if category == "cyber")
        );
        let v = json!({"stop_reason":"max_tokens","content":[{"type":"text","text":"{"}]});
        assert!(matches!(parse_message(&v), Outcome::MaxTokens { .. }));
        let v = json!({"stop_reason":"end_turn","content":[{"type":"thinking","thinking":"x"},{"type":"text","text":"{\"a\":1}"}],"usage":{"input_tokens":1,"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4}});
        match parse_message(&v) {
            Outcome::Ok { text, usage } => {
                assert_eq!(text, "{\"a\":1}");
                assert_eq!(
                    usage,
                    Usage {
                        input: 1,
                        output: 2,
                        cache_read: 3,
                        cache_write: 4
                    }
                );
            }
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn strict_schema_requires_everything() {
        let s = strict(
            json!({"type":"object","properties":{"a":{"type":"string"},"b":{"type":"array","items":{"type":"object","properties":{"c":{"type":"string"}}}}}}),
        );
        assert_eq!(s["required"], json!(["a", "b"]));
        assert_eq!(s["additionalProperties"], json!(false));
        assert_eq!(s["properties"]["b"]["items"]["required"], json!(["c"]));
    }

    #[test]
    fn request_body_has_no_banned_fields() {
        let b = request_body(
            "claude-opus-5-5",
            &[SysBlock::cached("big"), SysBlock::plain("small")],
            "hi",
            &json!({"type":"object","properties":{}}),
            16000,
        );
        for banned in ["temperature", "top_p", "top_k", "thinking", "fallbacks"] {
            assert!(b.get(banned).is_none(), "{banned}");
        }
        assert_eq!(b["system"][0]["cache_control"]["type"], "ephemeral");
        assert!(b["system"][1].get("cache_control").is_none());
        assert_eq!(b["output_config"]["effort"], "medium");
        assert_eq!(b["output_config"]["format"]["type"], "json_schema");
    }
}
