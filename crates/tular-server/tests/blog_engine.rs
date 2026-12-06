//! Blog engine against a mock Anthropic server: plan, generate (batch and direct), collect,
//! refusal and max_tokens, budget guard, gate fix loop, schedule, status, export, ping, run.
mod blog_common;
use blog_common::*;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tular_core::{testing::test_db, time};
use tular_server::blog::{
    claude,
    cli::{self, BlogCmd},
    export, gate, generate, plan, schedule, store,
};

const PILLARS: [&str; 2] = ["Promo terbatas", "Referral"];

#[tokio::test]
async fn plan_dedupes_slugs_and_keywords_and_sends_the_right_request() {
    let (db, _d) = test_db().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let mock = Mock::start(move |b| {
        if calls.fetch_add(1, Ordering::SeqCst) > 0 {
            return ok(plan_items(100, 3, &PILLARS)); // later calls bring fresh items
        }
        let mut items = plan_items(0, 5, &PILLARS)["items"]
            .as_array()
            .cloned()
            .unwrap();
        items[0]["slug"] = json!("a-one");
        items[0]["primary_keyword"] = json!("Referral Program");
        items[1]["slug"] = json!("a-one"); // duplicate slug
        items[2]["primary_keyword"] = json!("referral program"); // duplicate keyword, other case
        items[3]["pillar"] = json!("Not a pillar"); // coerced to a real pillar
        let _ = b;
        ok(json!({ "items": items }))
    })
    .await;
    let eng = engine(&db, &mock.base, None);
    let r = plan::run(&eng, "id", 3).await.unwrap();
    assert_eq!((r.inserted, r.dropped), (3, 2));
    let posts = store::all_for_lang(&db, "id").await.unwrap();
    assert_eq!(posts.len(), 3);
    assert!(
        posts
            .iter()
            .all(|p| p.status == "planned" && p.publish_at.is_none())
    );
    assert!(posts.iter().all(|p| PILLARS.contains(&p.pillar.as_str())));

    let req = &mock.requests()[0];
    assert_eq!(req.headers["x-api-key"], "test-key");
    assert_eq!(req.headers["anthropic-version"], "2026-10-21");
    assert_eq!(
        req.headers["anthropic-beta"],
        "server-side-fallback-2026-07-01"
    );
    assert_eq!(req.body["fallbacks"], "default");
    for banned in ["temperature", "top_p", "top_k", "thinking"] {
        assert!(req.body.get(banned).is_none(), "{banned}");
    }
    assert_eq!(req.body["max_tokens"], 32000);
    assert_eq!(req.body["output_config"]["effort"], "medium");
    let schema = &req.body["output_config"]["format"]["schema"];
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(req.body["system"][0]["cache_control"]["type"], "ephemeral");
    assert!(system_text(&req.body).contains("Referral (50%)"));

    // a second plan call tells the model what already exists
    plan::run(&eng, "id", 1).await.unwrap();
    let second = mock.requests().last().unwrap().clone();
    assert!(user_text(&second.body).contains("a-one | Referral Program"));
    // the stable system prefix is byte-identical between calls (prompt cache)
    assert_eq!(system_text(&req.body), system_text(&second.body));
    // one run row per stage, with cost
    let (n, cost): (i64, f64) =
        sqlx::query_as("SELECT COUNT(*), SUM(cost_usd) FROM blog_runs WHERE kind='plan'")
            .fetch_one(&db.read)
            .await
            .unwrap();
    assert_eq!(n, 2);
    assert!(cost > 0.0);
}

#[tokio::test]
async fn api_retries_back_off_then_give_up() {
    let (db, _d) = test_db().await;
    let mock = Mock::start(|_| ok(plan_items(0, 1, &PILLARS))).await;
    mock.fail_first.store(2, Ordering::SeqCst);
    let eng = engine(&db, &mock.base, None);
    plan::run(&eng, "id", 1).await.unwrap();
    assert_eq!(mock.count("/v1/messages"), 3, "two 429 then success");

    let mock = Mock::start(|_| ok(plan_items(0, 1, &PILLARS))).await;
    mock.fail_first.store(50, Ordering::SeqCst);
    let eng = engine(&db, &mock.base, None);
    let e = plan::run(&eng, "id", 1).await.unwrap_err();
    assert!(format!("{e:#}").contains("giving up"), "{e:#}");
    assert_eq!(mock.count("/v1/messages"), 6, "first try plus five retries");
}

async fn planned(db: &tular_core::Db, slugs: &[&str]) -> Vec<String> {
    let mut ids = vec![];
    for (i, s) in slugs.iter().enumerate() {
        ids.push(
            store::insert_planned(db, "id", &item(s, &format!("kw {s}"), PILLARS[i % 2]))
                .await
                .unwrap()
                .unwrap(),
        );
    }
    ids
}

fn gen_handler(b: &Value) -> Value {
    let u = user_text(b);
    if u.contains("\"slug\": \"bad\"") {
        return errored();
    }
    let item: Value = serde_json::from_str(
        u.split("The plan item:\n")
            .nth(1)
            .unwrap()
            .split("\n\nThe title")
            .next()
            .unwrap(),
    )
    .unwrap();
    let kw = item["primary_keyword"].as_str().unwrap();
    let lang = if system_text(b).contains("in English.") {
        "en"
    } else {
        "id"
    };
    ok(article_for(lang, &format!("Panduan {kw}"), kw))
}

#[tokio::test]
async fn generate_batch_end_to_end_with_collect() {
    let (db, _d) = test_db().await;
    let mock = Mock::start_with(gen_handler, 3).await;
    let eng = engine(&db, &mock.base, None);
    let ids = planned(&db, &["one", "two", "bad"]).await;

    let runs = generate::submit(&eng, Some("id"), None).await.unwrap();
    assert_eq!(runs.len(), 1);
    // posts are claimed, so a second submit sends nothing
    assert!(
        generate::submit(&eng, Some("id"), None)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(mock.count("/v1/messages/batches"), 1);
    let create = mock
        .requests()
        .into_iter()
        .find(|r| r.path == "/v1/messages/batches")
        .unwrap();
    assert!(
        !create.headers.contains_key("anthropic-beta"),
        "batch requests carry no fallback beta"
    );
    let reqs = create.body["requests"].as_array().unwrap();
    assert_eq!(reqs.len(), 3);
    for r in reqs {
        assert!(ids.contains(&r["custom_id"].as_str().unwrap().to_string()));
        assert!(r["params"].get("fallbacks").is_none());
        for banned in ["temperature", "top_p", "top_k", "thinking"] {
            assert!(r["params"].get(banned).is_none());
        }
        assert_eq!(r["params"]["max_tokens"], 16000);
        assert_eq!(
            r["params"]["system"][0]["cache_control"]["type"],
            "ephemeral"
        );
    }
    // the run is stored so `collect` can resume after a restart
    let open = store::open_batch_runs(&db).await.unwrap();
    assert_eq!(open.len(), 1);
    assert!(
        open[0]
            .batch_id
            .as_deref()
            .unwrap()
            .starts_with("msgbatch_")
    );

    let rep = generate::wait_and_collect(&eng, std::time::Duration::from_millis(5))
        .await
        .unwrap();
    assert_eq!((rep.drafted, rep.requeued, rep.held), (2, 1, 0));
    let one = store::get(&db, &ids[0]).await.unwrap().unwrap();
    assert_eq!(one.status, "drafted");
    assert!(one.body_md.contains("## Bagian 1") && one.word_count > 1000);
    assert_eq!(one.faq().len(), 3);
    assert_eq!(one.model.as_deref(), Some("claude-opus-5-5"));
    let bad = store::get(&db, &ids[2]).await.unwrap().unwrap();
    assert_eq!(
        (bad.status.as_str(), bad.run_id.clone(), bad.gen_attempts),
        ("planned", None, 1),
        "errored item goes back to the queue"
    );

    // collect is idempotent
    let again = generate::collect(&eng).await.unwrap();
    assert_eq!(
        (again.drafted, again.requeued, again.pending_batches),
        (0, 0, 0)
    );
    // cost: two successes at batch price (50%), cache read and write counted
    let (cost, status): (f64, String) =
        sqlx::query_as("SELECT cost_usd, status FROM blog_runs WHERE kind='generate'")
            .fetch_one(&db.read)
            .await
            .unwrap();
    assert_eq!(status, "collected");
    assert!((cost - 2.0 * 0.02425).abs() < 1e-9, "{cost}");
}

#[tokio::test]
async fn refusal_and_max_tokens_are_handled_in_direct_mode() {
    let (db, _d) = test_db().await;
    let flaky = Arc::new(AtomicUsize::new(0));
    let f2 = flaky.clone();
    let mock = Mock::start(move |b| {
        let u = user_text(b);
        if u.contains("\"slug\": \"refuse-me\"") {
            refusal("cyber")
        } else if u.contains("\"slug\": \"toolong\"")
            || (u.contains("\"slug\": \"flaky\"") && f2.fetch_add(1, Ordering::SeqCst) == 0)
        {
            max_tokens()
        } else {
            gen_handler(b)
        }
    })
    .await;
    let eng = engine(&db, &mock.base, None);
    let ids = planned(&db, &["refuse-me", "toolong", "flaky"]).await;
    let rep = generate::direct(&eng, Some("id"), None).await.unwrap();
    assert_eq!((rep.drafted, rep.held), (1, 2));
    let get = |i: usize| store::get(&db, &ids[i]);
    let r = get(0).await.unwrap().unwrap();
    assert_eq!(
        (r.status.as_str(), r.hold_reason.as_deref()),
        ("held", Some("refusal: cyber"))
    );
    let t = get(1).await.unwrap().unwrap();
    assert_eq!(t.status, "held");
    assert!(t.hold_reason.unwrap().contains("max_tokens"));
    assert_eq!(
        get(2).await.unwrap().unwrap().status,
        "drafted",
        "one retry fixes a flaky item"
    );
    let calls = |slug: &str| {
        mock.requests()
            .iter()
            .filter(|r| user_text(&r.body).contains(&format!("\"slug\": \"{slug}\"")))
            .count()
    };
    assert_eq!(
        (calls("refuse-me"), calls("toolong"), calls("flaky")),
        (1, 2, 2)
    );
    let r = mock
        .requests()
        .into_iter()
        .find(|r| r.path == "/v1/messages")
        .unwrap();
    assert_eq!(
        r.headers["anthropic-beta"],
        "server-side-fallback-2026-07-01"
    );
    assert_eq!(r.body["fallbacks"], "default");
}

#[tokio::test]
async fn budget_guard_refuses_before_any_call() {
    let (db, _d) = test_db().await;
    let mock = Mock::start(gen_handler).await;
    let mut eng = engine(&db, &mock.base, None);
    eng.cfg.budget_usd = 0.01;
    planned(&db, &["one", "two"]).await;
    let e = generate::submit(&eng, Some("id"), None).await.unwrap_err();
    assert!(format!("{e:#}").contains("TULAR_BLOG_BUDGET_USD"), "{e:#}");
    assert_eq!(mock.requests().len(), 0);
    let e = plan::run(&eng, "id", 5).await.unwrap_err();
    assert!(format!("{e:#}").contains("exceed"));
    // past spend counts too
    let mut eng = engine(&db, &mock.base, None);
    eng.cfg.budget_usd = 1.0;
    let id = store::new_run(&db, "plan", Some("id"), None, "ok", 1)
        .await
        .unwrap();
    store::finish_run(&db, &id, "ok", &claude::Usage::default(), 0.995, 1, None)
        .await
        .unwrap();
    assert!(generate::submit(&eng, Some("id"), None).await.is_err());
    // an unknown model needs explicit prices
    let mut eng = engine(&db, &mock.base, None);
    eng.cfg.model = "claude-mystery-1".into();
    let e = plan::run(&eng, "id", 1).await.unwrap_err();
    assert!(format!("{e:#}").contains("TULAR_BLOG_PRICE_IN"));
    eng.cfg.price_in = Some(1.0);
    eng.cfg.price_out = Some(2.0);
    assert!(eng.prices().is_ok());
}

const RULES_SAMPLE: &str = r#"{"rules":[
  {"id":"dash_em_en","pattern":"[\\u2014\\u2013]","scope":"any","severity":"block","why":"no dashes"},
  {"id":"gue_lo","pattern":"\\banda\\b","flags":"i","scope":"any","severity":"block","requires":"casual","why":"pakai lo"}]}"#;

async fn drafted(db: &tular_core::Db, lang: &str, slug: &str) -> String {
    let kw = format!("kw {slug}");
    seed_post(
        db,
        lang,
        slug,
        PILLARS[0],
        "drafted",
        &article_for(lang, &format!("Panduan {kw}"), &kw),
        None,
    )
    .await
}

fn judge_script(
    calls: Arc<AtomicUsize>,
    first: Value,
    rest: Value,
) -> impl Fn(&Value) -> Value + Send + Sync + 'static {
    move |b| {
        if is_judge(b) {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            ok(if n == 0 { first.clone() } else { rest.clone() })
        } else {
            gen_handler(b)
        }
    }
}

#[tokio::test]
async fn gate_surgical_fix_then_ready() {
    let (db, _d) = test_db().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let first = json!({"natural": true, "score": 5, "calques": [{"quote":"Ini kalimat unik yang cuma muncul sekali di artikel.","english":"x","intent":"y","fix":"Kalimat ini sudah diperbaiki."}], "issues": [], "factual_risks": []});
    let mock = Mock::start(judge_script(calls.clone(), first, judge_pass_id())).await;
    let eng = engine(&db, &mock.base, Some(RULES_SAMPLE));
    let id = drafted(&db, "id", "satu").await;
    let r = gate::run(&eng, Some("id"), None, false).await.unwrap();
    assert_eq!((r.ready, r.held), (1, 0));
    assert_eq!((r.rules_compiled, r.rules_skipped.len()), (2, 0));
    let p = store::get(&db, &id).await.unwrap().unwrap();
    assert_eq!(p.status, "ready");
    assert!(
        p.body_md.contains("Kalimat ini sudah diperbaiki.") && !p.body_md.contains("kalimat unik")
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        mock.requests().iter().filter(|r| is_gen(&r.body)).count(),
        0,
        "no regeneration needed"
    );
    let g: Value = serde_json::from_str(p.gate_json.as_deref().unwrap()).unwrap();
    assert_eq!(g["rounds"], 1);
    assert_eq!(g["judge"]["score"], 5);
}

#[tokio::test]
async fn gate_regenerates_once_with_the_notes() {
    let (db, _d) = test_db().await;
    let calls = Arc::new(AtomicUsize::new(0));
    let first = json!({"natural": true, "score": 2, "calques": [], "issues": [{"quote":"tidak ada di teks","fix":"x","why":"kaku"}], "factual_risks": [{"quote":"q","why":"angka ngarang"}]});
    let mock = Mock::start(judge_script(calls.clone(), first, judge_pass_id())).await;
    let eng = engine(&db, &mock.base, Some(RULES_SAMPLE));
    let id = drafted(&db, "id", "dua").await;
    let r = gate::run(&eng, Some("id"), None, false).await.unwrap();
    assert_eq!((r.ready, r.held), (1, 0));
    let gens: Vec<_> = mock
        .requests()
        .into_iter()
        .filter(|r| is_gen(&r.body))
        .collect();
    assert_eq!(gens.len(), 1);
    let u = user_text(&gens[0].body);
    assert!(u.contains("failed review") && u.contains("angka ngarang"));
    assert_eq!(store::get(&db, &id).await.unwrap().unwrap().status, "ready");
}

#[tokio::test]
async fn gate_holds_after_one_regeneration_and_records_why() {
    let (db, _d) = test_db().await;
    let bad =
        json!({"natural": false, "score": 2, "calques": [], "issues": [], "factual_risks": []});
    let mock = Mock::start(move |b| {
        if is_judge(b) {
            ok(bad.clone())
        } else {
            gen_handler(b)
        }
    })
    .await;
    let eng = engine(&db, &mock.base, Some(RULES_SAMPLE));
    let id = drafted(&db, "id", "tiga").await;
    let r = gate::run(&eng, None, None, false).await.unwrap();
    assert_eq!((r.ready, r.held), (0, 1));
    let p = store::get(&db, &id).await.unwrap().unwrap();
    assert_eq!(p.status, "held");
    let why = p.hold_reason.unwrap();
    assert!(
        why.contains("judge score 2") && why.contains("not natural"),
        "{why}"
    );
    assert_eq!(
        mock.requests().iter().filter(|r| is_gen(&r.body)).count(),
        1,
        "regenerate once, never twice"
    );
    assert_eq!(
        mock.requests().iter().filter(|r| is_judge(&r.body)).count(),
        2
    );
}

#[tokio::test]
async fn gate_english_post_needs_score_and_no_factual_risk() {
    let (db, _d) = test_db().await;
    let mock = Mock::start(|b| {
        if is_judge(b) {
            ok(judge_pass_en())
        } else {
            gen_handler(b)
        }
    })
    .await;
    let eng = engine(&db, &mock.base, None);
    let id = drafted(&db, "en", "en-one").await;
    let r = gate::run(&eng, Some("en"), None, false).await.unwrap();
    assert_eq!(r.ready, 1);
    assert_eq!(store::get(&db, &id).await.unwrap().unwrap().status, "ready");
    // the EN judge prompt has no voice guide
    let j = mock
        .requests()
        .into_iter()
        .find(|r| is_judge(&r.body))
        .unwrap();
    assert!(!system_text(&j.body).contains("PANDUAN SUARA"));
    assert!(system_text(&j.body).contains("rule one"));
}

#[tokio::test]
async fn gate_judge_pass_rule_ignores_a_pass_when_the_lint_blocks() {
    let (db, _d) = test_db().await;
    // judge always happy, but the draft names a competitor and regen keeps doing it
    let mock = Mock::start(|b| {
        if is_judge(b) {
            ok(judge_pass_id())
        } else {
            let mut a = gen_handler(b);
            let mut v: Value =
                serde_json::from_str(a["content"][1]["text"].as_str().unwrap()).unwrap();
            v["body_md"] = json!(format!("{} AcmeRefer", v["body_md"].as_str().unwrap()));
            a["content"][1]["text"] = json!(v.to_string());
            a
        }
    })
    .await;
    let eng = engine(&db, &mock.base, None);
    let kw = "kw saingan";
    let mut art = article(&format!("Panduan {kw}"), kw);
    art["body_md"] = json!(format!("{} AcmeRefer", art["body_md"].as_str().unwrap()));
    let id = seed_post(&db, "id", "saingan", PILLARS[0], "drafted", &art, None).await;
    let r = gate::run(&eng, Some("id"), None, true).await.unwrap();
    assert_eq!((r.ready, r.held), (0, 1));
    assert!(
        store::get(&db, &id)
            .await
            .unwrap()
            .unwrap()
            .hold_reason
            .unwrap()
            .contains("competitor")
    );
    assert_eq!(
        mock.count("/v1/messages/batches"),
        1,
        "first judging went through a batch"
    );
}

async fn ready(db: &tular_core::Db, lang: &str, slug: &str, pillar: &str) -> String {
    seed_post(
        db,
        lang,
        slug,
        pillar,
        "ready",
        &article_for(lang, &format!("Panduan kw {slug}"), &format!("kw {slug}")),
        None,
    )
    .await
}

#[tokio::test]
async fn schedule_one_per_day_per_language_with_continuation_and_wib() {
    let (db, _d) = test_db().await;
    for (i, p) in ["A", "A", "A", "B", "B", "B"].iter().enumerate() {
        ready(&db, "id", &format!("id-{i}"), p).await;
    }
    for i in 0..3 {
        ready(&db, "en", &format!("en-{i}"), "A").await;
    }
    let held = seed_post(
        &db,
        "id",
        "held-one",
        "A",
        "held",
        &article("Panduan kw held", "kw held"),
        None,
    )
    .await;
    let now = time::parse_rfc3339("2026-12-06T12:00:00Z").unwrap();
    let rep = schedule::run(&db, None, Some("2026-12-10"), "07:00", now)
        .await
        .unwrap();
    assert_eq!((rep.per_lang["id"], rep.per_lang["en"]), (6, 3));
    let rows: Vec<(String, i64, String)> = sqlx::query_as("SELECT lang, publish_at, pillar FROM blog_posts WHERE publish_at IS NOT NULL ORDER BY lang, publish_at").fetch_all(&db.read).await.unwrap();
    assert_eq!(rows.len(), 9);
    for lang in ["id", "en"] {
        let l: Vec<_> = rows.iter().filter(|r| r.0 == lang).collect();
        for (i, r) in l.iter().enumerate() {
            // 07:00 WIB is 00:00 UTC; consecutive days, so never two on one day
            assert_eq!(
                time::to_rfc3339(r.1),
                format!("2026-12-{:02}T00:00:00Z", 10 + i),
                "{lang} {i}"
            );
        }
    }
    let id_rows: Vec<_> = rows.iter().filter(|r| r.0 == "id").collect();
    for w in id_rows.windows(2) {
        assert_ne!(w[0].2, w[1].2, "neighbouring days differ in pillar");
    }
    assert!(
        store::get(&db, &held)
            .await
            .unwrap()
            .unwrap()
            .publish_at
            .is_none(),
        "held is never scheduled"
    );

    // more posts continue the day after the last one, even with an earlier --start
    ready(&db, "id", "id-late", "B").await;
    schedule::run(&db, Some("id"), Some("2026-12-01"), "07:00", now)
        .await
        .unwrap();
    let last: i64 = sqlx::query_scalar("SELECT MAX(publish_at) FROM blog_posts WHERE lang='id'")
        .fetch_one(&db.read)
        .await
        .unwrap();
    assert_eq!(time::to_rfc3339(last), "2026-12-16T00:00:00Z");
    // default start is tomorrow in WIB: 18:00 UTC on the 6th is already the 7th in Jakarta
    let (db2, _d2) = test_db().await;
    ready(&db2, "id", "x", "A").await;
    let late = time::parse_rfc3339("2026-12-06T18:00:00Z").unwrap();
    schedule::run(&db2, Some("id"), None, "05:30", late)
        .await
        .unwrap();
    let t: i64 = sqlx::query_scalar("SELECT publish_at FROM blog_posts")
        .fetch_one(&db2.read)
        .await
        .unwrap();
    assert_eq!(
        time::to_rfc3339(t),
        "2026-12-07T22:30:00Z",
        "08 Dec 05:30 WIB"
    );
}

#[tokio::test]
async fn status_counts_stock_and_alert_exit_code() {
    let (db, _d) = test_db().await;
    let cfg = blog_cfg("http://127.0.0.1:1");
    let now = time::now();
    for i in 0..3 {
        seed_post(
            &db,
            "id",
            &format!("s{i}"),
            "A",
            "ready",
            &article(&format!("Panduan kw s{i}"), &format!("kw s{i}")),
            Some(now + 86_400 * (i + 1)),
        )
        .await;
    }
    seed_post(
        &db,
        "id",
        "past",
        "A",
        "ready",
        &article("Panduan kw past", "kw past"),
        Some(now - 3600),
    )
    .await;
    seed_post(
        &db,
        "en",
        "e0",
        "A",
        "ready",
        &article("Panduan kw e0", "kw e0"),
        Some(now + 86_400),
    )
    .await;
    let r = cli::status(&db, &cfg, now).await.unwrap();
    assert_eq!(r.counts["id"]["ready"], 4);
    assert_eq!((r.stock_days["id"], r.stock_days["en"]), (3, 1));
    assert_eq!(r.next.len(), 4);
    assert_eq!(r.next[0].lang.len(), 2);
    let code = |n| {
        cli::run(
            BlogCmd::Status {
                json: false,
                alert_days: Some(n),
            },
            db.clone(),
            Some(cfg.clone()),
            "https://x.test",
        )
    };
    assert_eq!(code(2).await.unwrap(), 3, "en has 1 day left, under 2");
    assert_eq!(code(1).await.unwrap(), 0);
    // blog off
    let e = cli::run(
        BlogCmd::Status {
            json: false,
            alert_days: None,
        },
        db.clone(),
        None,
        "https://x.test",
    )
    .await
    .unwrap_err();
    assert!(e.to_string().contains("blog disabled"));
}

#[tokio::test]
async fn hold_unhold_reslot_and_export_import_roundtrip() {
    let (db, _d) = test_db().await;
    let id = ready(&db, "id", "roundtrip", "A").await;
    let now = time::parse_rfc3339("2026-12-06T12:00:00Z").unwrap();
    schedule::run(&db, Some("id"), Some("2026-12-10"), "07:00", now)
        .await
        .unwrap();
    cli::hold_post(&db, &id, "salah fakta").await.unwrap();
    let p = store::get(&db, &id).await.unwrap().unwrap();
    assert_eq!(
        (p.status.as_str(), p.hold_reason.as_deref()),
        ("held", Some("salah fakta"))
    );
    assert!(!p.is_public(i64::MAX), "held is never public");
    assert!(cli::hold_post(&db, &id, " ").await.is_err());
    cli::unhold_post(&db, &id, true, now).await.unwrap();
    let p = store::get(&db, &id).await.unwrap().unwrap();
    assert_eq!(p.status, "ready");
    assert_eq!(
        time::to_rfc3339(p.publish_at.unwrap()),
        "2026-12-07T00:00:00Z",
        "reslotted to tomorrow"
    );

    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        export::export(&db, "id", Some("ready"), dir.path())
            .await
            .unwrap(),
        1
    );
    let f = dir.path().join("roundtrip.md");
    let text = std::fs::read_to_string(&f).unwrap();
    assert!(text.starts_with("---\nid: "));
    let edited = text.replace("## Bagian 1", "## Bagian satu").replace(
        "title: \"Panduan kw roundtrip\"",
        "title: \"Judul baru kw roundtrip\"",
    );
    std::fs::write(&f, edited).unwrap();
    assert_eq!(export::import(&db, dir.path(), None).await.unwrap(), 1);
    let p = store::get(&db, &id).await.unwrap().unwrap();
    assert!(p.body_md.contains("## Bagian satu soal") && p.title == "Judul baru kw roundtrip");
    assert_eq!(p.status, "ready", "status is kept");
    assert!(p.publish_at.is_some(), "slot is kept");
    export::import(&db, dir.path(), Some("held")).await.unwrap();
    assert_eq!(store::get(&db, &id).await.unwrap().unwrap().status, "held");
}

#[tokio::test]
async fn ping_sends_recent_posts_to_indexnow() {
    let (db, _d) = test_db().await;
    let mock = Mock::start(|_| ok(json!({}))).await;
    let cfg = blog_cfg(&mock.base);
    let now = time::now();
    seed_post(
        &db,
        "id",
        "fresh",
        "A",
        "ready",
        &article("Panduan kw fresh", "kw fresh"),
        Some(now - 3600),
    )
    .await;
    seed_post(
        &db,
        "en",
        "fresh-en",
        "A",
        "ready",
        &article("Panduan kw fresh en", "kw fresh en"),
        Some(now - 7200),
    )
    .await;
    seed_post(
        &db,
        "id",
        "old",
        "A",
        "ready",
        &article("Panduan kw old", "kw old"),
        Some(now - 30 * 3600),
    )
    .await;
    seed_post(
        &db,
        "id",
        "later",
        "A",
        "ready",
        &article("Panduan kw later", "kw later"),
        Some(now + 3600),
    )
    .await;
    cli::ping(&db, &cfg, "https://tular.example.com", now)
        .await
        .unwrap();
    let r = mock
        .requests()
        .into_iter()
        .find(|r| r.path == "/indexnow")
        .unwrap();
    assert_eq!(r.body["host"], "tular.example.com");
    assert_eq!(r.body["key"], "abc123key");
    assert_eq!(
        r.body["keyLocation"],
        "https://tular.example.com/abc123key.txt"
    );
    let urls: Vec<String> = serde_json::from_value(r.body["urlList"].clone()).unwrap();
    assert_eq!(urls.len(), 2);
    assert!(urls.contains(&"https://tular.example.com/blog/fresh".to_string()));
    assert!(urls.contains(&"https://tular.example.com/en/blog/fresh-en".to_string()));
    // without a key nothing is sent and nothing fails
    let mut cfg2 = blog_cfg(&mock.base);
    cfg2.indexnow_key = None;
    cli::ping(&db, &cfg2, "https://tular.example.com", now)
        .await
        .unwrap();
    // an unreachable endpoint never fails loudly
    let mut cfg3 = blog_cfg(&mock.base);
    cfg3.indexnow_url = "http://127.0.0.1:1/indexnow".into();
    cli::ping(&db, &cfg3, "https://tular.example.com", now)
        .await
        .unwrap();
}

#[tokio::test]
async fn run_pipeline_plans_generates_gates_and_schedules_both_languages() {
    let (db, _d) = test_db().await;
    let calls = Arc::new(Mutex::new((0usize, 0usize)));
    let c = calls.clone();
    let mock = Mock::start_with(
        move |b| {
            if is_plan(b) {
                let n: usize = user_text(b)
                    .split("exactly ")
                    .nth(1)
                    .unwrap()
                    .split(' ')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                c.lock().unwrap().0 += 1;
                ok(plan_items(0, n, &PILLARS))
            } else if is_judge(b) {
                ok(judge_pass_id())
            } else {
                c.lock().unwrap().1 += 1;
                gen_handler(b)
            }
        },
        2,
    )
    .await;
    let eng = engine(&db, &mock.base, None);
    cli::run_pipeline(&eng, "both", 4, Some("2026-12-20"))
        .await
        .unwrap();
    for lang in ["id", "en"] {
        let posts = store::all_for_lang(&db, lang).await.unwrap();
        assert_eq!(posts.len(), 4, "{lang}");
        assert!(
            posts
                .iter()
                .all(|p| p.status == "ready" && p.publish_at.is_some()),
            "{lang}"
        );
    }
    assert_eq!(calls.lock().unwrap().1, 8);
    let kinds: Vec<(String,)> = sqlx::query_as("SELECT DISTINCT kind FROM blog_runs ORDER BY kind")
        .fetch_all(&db.read)
        .await
        .unwrap();
    assert_eq!(
        kinds.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
        ["generate", "judge", "plan"]
    );
    assert!(store::spent_total(&db).await.unwrap() > 0.0);
    // resumable: a second run changes nothing and costs nothing
    let before = mock.requests().len();
    cli::run_pipeline(&eng, "both", 4, Some("2026-12-20"))
        .await
        .unwrap();
    assert_eq!(mock.requests().len(), before);
}
