//! Wave 62 integration test: the new types' FIELD CAPS
//! and LINK rules — the announcement bar's link obeys
//! the shared link rule (a `javascript:` link refuses),
//! its text caps at 200 characters, a testimonial's
//! author caps at 80, a gallery caption at 120 and its
//! link at the link rule, and a video banner's title
//! and caption cap at 80/120 (the shared section title
//! and caption caps). Every refusal is a 400 and stores
//! nothing (the store stays on the default layout
//! throughout).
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

/// GET the seller's layout document.
async fn seller_layout(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        "/v1/seller/store/layout",
        None,
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller layout: {body}");
    body
}

/// A one-section layout document of the given type and
/// config.
fn one_section(kind: &str, config: Value) -> Value {
    json!({
        "version": 1,
        "sections": [
            { "id": "only", "type": kind, "config": config }
        ]
    })
}

#[tokio::test]
async fn wave62_new_type_caps_and_link_rules() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-caps").await;

    let bad_documents = [
        // The bar's link obeys the link rule.
        one_section(
            "announcement_bar",
            json!({ "text": "অফার", "link_url": "javascript:alert(1)" }),
        ),
        // The bar's text caps at 200 characters.
        one_section("announcement_bar", json!({ "text": "x".repeat(201) })),
        // The bar's link label caps at 60.
        one_section(
            "announcement_bar",
            json!({
                "text": "অফার",
                "link_url": "/w62-caps",
                "link_label": "x".repeat(61)
            }),
        ),
        // A testimonial author caps at 80.
        one_section(
            "testimonials",
            json!({ "items": [{ "quote": "ভালো", "author": "x".repeat(81) }] }),
        ),
        // A testimonials title caps like every title (80).
        one_section(
            "testimonials",
            json!({
                "title": "x".repeat(81),
                "items": [{ "quote": "ভালো" }]
            }),
        ),
        // A gallery caption caps at 120.
        one_section(
            "gallery",
            json!({
                "items": [{ "image_url": "https://cdn.example.com/a.jpg", "caption": "x".repeat(121) }]
            }),
        ),
        // A gallery link obeys the link rule.
        one_section(
            "gallery",
            json!({
                "items": [{ "image_url": "https://cdn.example.com/a.jpg", "link_url": "data:text/html;base64,AAAA" }]
            }),
        ),
        // A video title caps at 80, its caption at 120.
        one_section(
            "video_banner",
            json!({
                "video_url": "https://cdn.example.com/v.mp4",
                "title": "x".repeat(81)
            }),
        ),
        one_section(
            "video_banner",
            json!({
                "video_url": "https://cdn.example.com/v.mp4",
                "caption": "x".repeat(121)
            }),
        ),
    ];
    for bad in bad_documents {
        let (status, body) = put_layout(&app, &seller, bad).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "over-cap or bad-link document refused: {body}"
        );
    }
    let doc = seller_layout(&app, &seller).await;
    assert_eq!(
        doc["is_custom"],
        json!(false),
        "every refusal stored nothing — still the default layout"
    );

    // And the same fields AT their caps save fine.
    let (status, saved) = put_layout(
        &app,
        &seller,
        one_section(
            "testimonials",
            json!({
                "title": "x".repeat(80),
                "items": [{ "quote": "ভালো", "author": "x".repeat(80) }]
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "at-cap document saves: {saved}");
}
