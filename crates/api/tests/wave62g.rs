//! Wave 62 integration test: the VIDEO BANNER section
//! end to end — a valid banner (an external https
//! video, or a site-relative `/media/…` path for a
//! store-uploaded clip) resolves on the public read
//! with its video, poster, title and caption; and the
//! video URL rule refuses what it must: a `javascript:`
//! URL, a protocol-relative URL, a URL carrying
//! credentials, a backslash, a missing video, and a
//! poster that is not an image URL. The video rule
//! follows the banner-link shape (http/https or a site
//! path) with the smuggling bans on top, because a
//! video `src` is an active embed, not a picture.
//!
//! Gated on `DATABASE_URL`: when it is unset the test
//! returns early and passes, so a plain local
//! `cargo test` (no database) still passes. CI provides
//! a Postgres 16 service and sets `DATABASE_URL` for
//! the rust job.

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use courier::CouriersConfig;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

/// Send one JSON request through the router and return
/// (status, body). A non-JSON body panics WITH the
/// status and the body text.
async fn call(
    app: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("Authorization", format!("Bearer {token}"));
    }
    let request = match body {
        Some(value) => builder
            .header("Content-Type", "application/json")
            .body(Body::from(value.to_string()))
            .expect("request builds"),
        None => builder.body(Body::empty()).expect("request builds"),
    };
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router responds");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body reads");
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            panic!(
                "response is JSON (status {status}): {}",
                String::from_utf8_lossy(&bytes)
            )
        })
    };
    (status, parsed)
}

/// Full dev-mode OTP login for a phone number; returns the JWT.
async fn login(app: &Router, phone: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/auth/request-otp",
        Some(json!({ "phone": phone })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "request-otp {phone}: {body}");
    let dev_otp = body["dev_otp"]
        .as_str()
        .expect("dev mode returns dev_otp")
        .to_string();
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/auth/verify-otp",
        Some(json!({ "phone": phone, "code": dev_otp })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "verify-otp {phone}: {body}");
    body["token"].as_str().expect("token issued").to_string()
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping Wave 62 integration tests");
            return None;
        }
    };
    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");
    sqlx::query(
        "TRUNCATE notifications, admin_audit_log, otp_request_log, \
         promotions, seller_charges, product_questions, wishlist_items, \
         stock_adjustments, invoices, store_invoice_counters, store_verifications, \
         return_requests, sidra_suggestions, messages, conversations, \
         coupon_redemptions, coupons, platform_settings, payouts, payout_accounts, \
         review_replies, reviews, shipment_events, shipments, payment_events, \
         payments, order_items, sub_orders, orders, cart_items, carts, \
         buyer_addresses, bulk_imports, store_layouts, storefront_events, \
         store_collections, store_collection_products, \
         product_images, product_variants, products, store_members, store_follows, \
         stores, otp_codes, users, home_banners, collections, collection_products, \
         flash_sales, flash_sale_items, merch_events, saved_searches, \
         search_queries CASCADE",
    )
    .execute(&pool)
    .await
    .expect("truncate tables");
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "wave62-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

/// POST a store for the token's user; returns the store view.
async fn create_store(app: &Router, token: &str, slug: &str) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/stores",
        Some(json!({ "name": format!("Store {slug}"), "slug": slug })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create store {slug}: {body}");
    body
}

/// Find one section in a layout body by id.
fn section_by_id<'a>(body: &'a Value, id: &str) -> Option<&'a Value> {
    body["sections"]
        .as_array()?
        .iter()
        .find(|section| section["id"].as_str() == Some(id))
}

/// PUT a whole layout document for the seller.
async fn put_layout(app: &Router, token: &str, document: Value) -> (StatusCode, Value) {
    call(
        app,
        Method::PUT,
        "/v1/seller/store/layout",
        Some(document),
        Some(token),
    )
    .await
}

/// GET a store's public resolved layout.
async fn public_layout(app: &Router, slug: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        &format!("/v1/stores/{slug}/layout"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "public layout {slug}: {body}");
    body
}

/// A layout document holding one video banner section
/// with the given config.
fn video_doc(config: Value) -> Value {
    json!({
        "version": 1,
        "sections": [
            { "id": "clip", "type": "video_banner", "config": config },
            { "id": "all-products", "type": "product_grid", "config": {} }
        ]
    })
}

#[tokio::test]
async fn wave62_video_banner_end_to_end_and_url_rules() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-video").await;

    // An external https video with a poster.
    let (status, saved) = put_layout(
        &app,
        &seller,
        video_doc(json!({
            "video_url": "https://cdn.example.com/intro.mp4",
            "poster_url": "https://cdn.example.com/intro.jpg",
            "title": "কীভাবে তৈরি হয় — How it is made",
            "caption": "কারখানা থেকে সরাসরি"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put video banner: {saved}");
    let public = public_layout(&app, "w62-video").await;
    let clip = section_by_id(&public, "clip").expect("video banner resolved");
    assert_eq!(
        clip["config"]["video_url"],
        json!("https://cdn.example.com/intro.mp4")
    );
    assert_eq!(
        clip["config"]["poster_url"],
        json!("https://cdn.example.com/intro.jpg")
    );
    assert_eq!(
        clip["config"]["title"],
        json!("কীভাবে তৈরি হয় — How it is made")
    );
    assert_eq!(clip["config"]["caption"], json!("কারখানা থেকে সরাসরি"));

    // A store-uploaded clip under /media resolves too.
    let (status, _saved) = put_layout(
        &app,
        &seller,
        video_doc(json!({ "video_url": "/media/intro.mp4" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "site-relative video accepted");
    let public = public_layout(&app, "w62-video").await;
    let clip = section_by_id(&public, "clip").expect("media video resolved");
    assert_eq!(clip["config"]["video_url"], json!("/media/intro.mp4"));

    // The URL rules refuse.
    for bad in [
        video_doc(json!({ "video_url": "javascript:alert(1)" })),
        video_doc(json!({ "video_url": "//evil.example.com/x.mp4" })),
        video_doc(json!({ "video_url": "https://user:pass@cdn.example.com/x.mp4" })),
        video_doc(json!({ "video_url": "https://cdn.example.com\\x.mp4" })),
        video_doc(json!({ "title": "No video at all" })),
        video_doc(json!({
            "video_url": "https://cdn.example.com/x.mp4",
            "poster_url": "data:image/png;base64,AAAA"
        })),
    ] {
        let (status, body) = put_layout(&app, &seller, bad).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "bad video banner refused: {body}"
        );
    }
}
