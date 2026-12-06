//! `/v1/config` tells the widget which language the site speaks.
mod api_common;
use api_common::*;
use serde_json::json;
use tular_core::Plan;

#[tokio::test]
async fn config_includes_the_site_locale() {
    let e = env(Plan::Pro).await;
    let r = e.get("/v1/config", &e.pk).await;
    assert_eq!(r.status, 200);
    assert!(
        matches!(r.body["locale"].as_str(), Some("id" | "en")),
        "{:?}",
        r.body
    );

    let r = e
        .patch(
            &format!("/v1/sites/{}", e.site.id),
            &e.ak,
            json!({"locale": "en"}),
        )
        .await;
    assert_eq!(r.status, 200, "{:?}", r.body);
    let r = e.get("/v1/config", &e.pk).await;
    assert_eq!(r.body["locale"], "en");

    let r = e
        .patch(
            &format!("/v1/sites/{}", e.site.id),
            &e.ak,
            json!({"locale": "id"}),
        )
        .await;
    assert_eq!(r.status, 200);
    assert_eq!(e.get("/v1/config", &e.pk).await.body["locale"], "id");
}
