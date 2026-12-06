//! Mock Anthropic server (axum on 127.0.0.1:0) and fixtures for the blog tests. No real network.
#![allow(dead_code)]
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tular_core::Db;
use tular_server::blog::{
    BlogCfg, BlogData, Engine,
    store::{self, Draft, Faq, PlanItem},
};

pub type Handler = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Value,
}

#[derive(Default)]
struct BatchState {
    /// id -> (polls so far, polls needed, results as JSONL lines)
    batches: HashMap<String, (usize, usize, Vec<String>)>,
}

#[derive(Clone)]
struct S {
    handler: Handler,
    reqs: Arc<Mutex<Vec<Recorded>>>,
    batches: Arc<Mutex<BatchState>>,
    next: Arc<AtomicUsize>,
    base: Arc<Mutex<String>>,
    polls_needed: usize,
    fail_first: Arc<AtomicUsize>,
}

pub struct Mock {
    pub base: String,
    pub reqs: Arc<Mutex<Vec<Recorded>>>,
    pub fail_first: Arc<AtomicUsize>,
}

impl Mock {
    /// `handler` turns a request body (`params` for batch items) into a Messages API response.
    pub async fn start(handler: impl Fn(&Value) -> Value + Send + Sync + 'static) -> Mock {
        Self::start_with(handler, 2).await
    }

    pub async fn start_with(
        handler: impl Fn(&Value) -> Value + Send + Sync + 'static,
        polls_needed: usize,
    ) -> Mock {
        let reqs = Arc::new(Mutex::new(Vec::new()));
        let fail_first = Arc::new(AtomicUsize::new(0));
        let s = S {
            handler: Arc::new(handler),
            reqs: reqs.clone(),
            batches: Arc::default(),
            next: Arc::new(AtomicUsize::new(1)),
            base: Arc::default(),
            polls_needed,
            fail_first: fail_first.clone(),
        };
        let app = Router::new()
            .route("/v1/messages", post(messages))
            .route("/v1/messages/batches", post(batch_create))
            .route("/v1/messages/batches/{id}", get(batch_get))
            .route("/v1/messages/batches/{id}/results", get(batch_results))
            .route("/indexnow", post(indexnow))
            .with_state(s.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        *s.base.lock().unwrap() = base.clone();
        tokio::spawn(async move {
            axum::serve(l, app).await.unwrap();
        });
        Mock {
            base,
            reqs,
            fail_first,
        }
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.reqs.lock().unwrap().clone()
    }

    pub fn count(&self, path: &str) -> usize {
        self.requests().iter().filter(|r| r.path == path).count()
    }
}

fn record(s: &S, method: &str, path: &str, h: &HeaderMap, body: Value) {
    let headers = h
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    s.reqs.lock().unwrap().push(Recorded {
        method: method.into(),
        path: path.into(),
        headers,
        body,
    });
}

async fn messages(State(s): State<S>, h: HeaderMap, Json(b): Json<Value>) -> impl IntoResponse {
    record(&s, "POST", "/v1/messages", &h, b.clone());
    // simulate rate limiting for the first N calls
    if s.fail_first.load(Ordering::SeqCst) > 0 {
        s.fail_first.fetch_sub(1, Ordering::SeqCst);
        let mut hm = HeaderMap::new();
        hm.insert("retry-after", "0".parse().unwrap());
        return (
            StatusCode::TOO_MANY_REQUESTS,
            hm,
            Json(json!({"error":{"type":"rate_limit_error","message":"slow down"}})),
        )
            .into_response();
    }
    (StatusCode::OK, Json((s.handler)(&b))).into_response()
}

async fn batch_create(State(s): State<S>, h: HeaderMap, Json(b): Json<Value>) -> impl IntoResponse {
    record(&s, "POST", "/v1/messages/batches", &h, b.clone());
    let id = format!("msgbatch_{}", s.next.fetch_add(1, Ordering::SeqCst));
    let mut lines = Vec::new();
    for r in b["requests"].as_array().cloned().unwrap_or_default() {
        let cid = r["custom_id"].as_str().unwrap_or("").to_string();
        let msg = (s.handler)(&r["params"]);
        let line = if msg.get("__errored").is_some() {
            json!({"custom_id": cid, "result": {"type": "errored", "error": {"type": "error", "error": {"type": "api_error", "message": "boom"}}}})
        } else {
            json!({"custom_id": cid, "result": {"type": "succeeded", "message": msg}})
        };
        lines.push(line.to_string());
    }
    lines.reverse(); // results arrive in any order
    s.batches
        .lock()
        .unwrap()
        .batches
        .insert(id.clone(), (0, s.polls_needed, lines));
    Json(json!({"id": id, "processing_status": "in_progress", "results_url": null}))
}

async fn batch_get(State(s): State<S>, h: HeaderMap, Path(id): Path<String>) -> impl IntoResponse {
    record(&s, "GET", "/v1/messages/batches/{id}", &h, Value::Null);
    let base = s.base.lock().unwrap().clone();
    let mut g = s.batches.lock().unwrap();
    let Some(b) = g.batches.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error":{"message":"no such batch"}})),
        )
            .into_response();
    };
    b.0 += 1;
    if b.0 >= b.1 {
        Json(json!({"id": id, "processing_status": "ended", "results_url": format!("{base}/v1/messages/batches/{id}/results")})).into_response()
    } else {
        Json(json!({"id": id, "processing_status": "in_progress", "results_url": null}))
            .into_response()
    }
}

async fn batch_results(
    State(s): State<S>,
    h: HeaderMap,
    Path(id): Path<String>,
) -> impl IntoResponse {
    record(
        &s,
        "GET",
        "/v1/messages/batches/{id}/results",
        &h,
        Value::Null,
    );
    let g = s.batches.lock().unwrap();
    let lines = g
        .batches
        .get(&id)
        .map(|b| b.2.join("\n"))
        .unwrap_or_default();
    ([("content-type", "application/x-jsonl")], lines)
}

async fn indexnow(State(s): State<S>, h: HeaderMap, Json(b): Json<Value>) -> impl IntoResponse {
    record(&s, "POST", "/indexnow", &h, b);
    StatusCode::OK
}

// ------------------------------------------------------------------ message builders

pub fn usage() -> Value {
    json!({"input_tokens": 1000, "output_tokens": 2000, "cache_read_input_tokens": 10000, "cache_creation_input_tokens": 500})
}

/// A normal response whose text block is `payload` as JSON (a thinking block comes first).
pub fn ok(payload: Value) -> Value {
    json!({"stop_reason": "end_turn", "content": [{"type": "thinking", "thinking": "..."}, {"type": "text", "text": payload.to_string()}], "usage": usage()})
}
pub fn refusal(category: &str) -> Value {
    json!({"stop_reason": "refusal", "stop_details": {"category": category}, "content": [], "usage": usage()})
}
pub fn max_tokens() -> Value {
    json!({"stop_reason": "max_tokens", "content": [{"type": "text", "text": "{\"title\":"}], "usage": usage()})
}
pub fn errored() -> Value {
    json!({"__errored": true})
}

pub fn system_text(body: &Value) -> String {
    body["system"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}
pub fn user_text(body: &Value) -> String {
    body["messages"][0]["content"]
        .as_str()
        .unwrap_or("")
        .to_string()
}
pub fn is_plan(body: &Value) -> bool {
    system_text(body).contains("editorial planner")
}
pub fn is_judge(body: &Value) -> bool {
    let s = system_text(body);
    s.contains("strict Indonesian language editor") || s.contains("strict editor and fact checker")
}
pub fn is_gen(body: &Value) -> bool {
    system_text(body).contains("You write articles for the Tular blog")
}

// ------------------------------------------------------------------ fixtures

pub const STRATEGY_ID: &str = "# Strategi\n\n## Pilar topik\n1. Promo terbatas (50%): a\n2. Referral (50%): b\n\n## Aturan isi\n- aturan satu\n";
pub const STRATEGY_EN: &str = "# Strategy\n\n## Topic pillars\n1. Promos (50%): a\n2. Referrals (50%): b\n\n## Content rules\n- rule one\n";

pub fn data(rules: Option<&str>) -> BlogData {
    BlogData {
        strategy_id: STRATEGY_ID.into(),
        strategy_en: STRATEGY_EN.into(),
        facts: "Tular fact sheet. Free plan: 1 site.".into(),
        competitors: vec!["AcmeRefer".into()],
        voice_guide: Some("PANDUAN SUARA (contoh, bukan milik Brian)".into()),
        rules_json: rules.map(str::to_string),
        kalke_json: None,
    }
}

pub fn blog_cfg(base: &str) -> BlogCfg {
    BlogCfg::from_lookup(|k| match k {
        "TULAR_BLOG_DIR" => Some("/nonexistent".into()),
        "ANTHROPIC_API_KEY" => Some("test-key".into()),
        "TULAR_ANTHROPIC_BASE_URL" => Some(base.into()),
        "TULAR_INDEXNOW_KEY" => Some("abc123key".into()),
        "TULAR_INDEXNOW_URL" => Some(format!("{base}/indexnow")),
        _ => None,
    })
    .unwrap()
    .unwrap()
}

pub fn engine(db: &Db, base: &str, rules: Option<&str>) -> Engine {
    let mut e = Engine::with_data(
        db.clone(),
        blog_cfg(base),
        data(rules),
        "https://tular.example.com",
    )
    .unwrap();
    e.poll = std::time::Duration::from_millis(5);
    e.set_backoff_ms(1);
    e
}

pub fn item(slug: &str, kw: &str, pillar: &str) -> PlanItem {
    PlanItem {
        title: format!("Panduan {kw}"),
        slug: slug.into(),
        primary_keyword: kw.into(),
        secondary_keywords: vec![],
        pillar: pillar.into(),
        kind: "guide".into(),
        intent: "informational".into(),
        angle: "sudut".into(),
        outline: (1..=5).map(|i| format!("Bagian {i}")).collect(),
        link_slugs: vec![],
    }
}

/// JSON a plan call returns for `n` items starting at `from`.
pub fn plan_items(from: usize, n: usize, pillars: &[&str]) -> Value {
    let items: Vec<Value> = (from..from + n)
        .map(|i| {
            json!({
                "title": format!("Judul rencana {i}"), "slug": format!("judul-rencana-{i}"),
                "primary_keyword": format!("kata kunci {i}"), "secondary_keywords": ["x"],
                "pillar": pillars[i % pillars.len()], "kind": "guide", "intent": "informational",
                "angle": "Sudut pandang spesifik.", "outline": ["A", "B", "C", "D", "E"], "link_slugs": []
            })
        })
        .collect();
    json!({ "items": items })
}

/// An article that passes the structural lint for `kw` (Indonesian, casual).
pub fn article(title: &str, kw: &str) -> Value {
    let mut body = String::from(
        "Lo lagi pasang promo dan kuotanya gak jebol. Itu momen yang bikin tenang, lalu lo tau apa yang harus dicek. Ini kalimat unik yang cuma muncul sekali di artikel.\n\n",
    );
    for i in 1..=5 {
        body.push_str(&format!("## Bagian {i} soal {kw}\n\n"));
        for _ in 0..10 {
            body.push_str("Paragraf ini nulis langkah nyata buat nyetel promo dengan hitungan sederhana, jadi lo bisa langsung nyoba tanpa ribet sama sekali hari ini juga. ");
        }
        body.push_str("\n\n");
    }
    body.push_str("Coba [demo Tular](/demo) dan baca [panduan MCP](/docs/mcp).\n");
    json!({
        "title": title,
        "meta_description": format!("Panduan praktis {kw} buat toko online di website sendiri, lengkap dengan contoh hitungan dan langkah yang bisa lo ikutin hari ini."),
        "body_md": body,
        "faq": [{"q":"Apa itu?","a":"Jawaban satu."},{"q":"Kenapa?","a":"Jawaban dua."},{"q":"Gimana?","a":"Jawaban tiga."}],
        "tags": ["promo", "toko"]
    })
}

pub fn judge_pass_id() -> Value {
    json!({"natural": true, "score": 5, "calques": [], "issues": [], "factual_risks": []})
}
pub fn judge_pass_en() -> Value {
    json!({"score": 5, "issues": [], "factual_risks": []})
}

/// Insert a post and move it to `status` with the given article payload.
pub async fn seed_post(
    db: &Db,
    lang: &str,
    slug: &str,
    pillar: &str,
    status: &str,
    art: &Value,
    publish_at: Option<i64>,
) -> String {
    let mut it = item(
        slug,
        art["title"]
            .as_str()
            .map(|t| t.trim_start_matches("Panduan "))
            .unwrap_or("kata"),
        pillar,
    );
    it.title = art["title"].as_str().unwrap_or("T").to_string();
    let id = store::insert_planned(db, lang, &it).await.unwrap().unwrap();
    let faq: Vec<Faq> = serde_json::from_value(art["faq"].clone()).unwrap_or_default();
    let tags: Vec<String> = serde_json::from_value(art["tags"].clone()).unwrap_or_default();
    store::save_draft(
        db,
        &id,
        &Draft {
            title: art["title"].as_str().unwrap_or(""),
            description: art["meta_description"].as_str().unwrap_or(""),
            body_md: art["body_md"].as_str().unwrap_or(""),
            faq: &faq,
            tags: &tags,
            model: "claude-opus-5-5",
        },
        "drafted",
    )
    .await
    .unwrap();
    if status != "drafted" {
        store::set_status(
            db,
            &id,
            status,
            if status == "held" {
                Some("test hold")
            } else {
                None
            },
            None,
        )
        .await
        .unwrap();
    }
    if publish_at.is_some() {
        store::set_publish_at(db, &id, publish_at).await.unwrap();
    }
    id
}

/// Same article with English site links (the allowed URL list differs per language).
pub fn article_en(title: &str, kw: &str) -> Value {
    let mut a = article(title, kw);
    let b = a["body_md"]
        .as_str()
        .unwrap()
        .replace("](/demo)", "](/en/demo)")
        .replace("](/docs/mcp)", "](/en/docs/mcp)");
    a["body_md"] = json!(b);
    a
}

pub fn article_for(lang: &str, title: &str, kw: &str) -> Value {
    if lang == "en" {
        article_en(title, kw)
    } else {
        article(title, kw)
    }
}
