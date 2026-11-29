//! Wave 62 integration test: MULTIPLE INSTANCES of the
//! new types in one layout — two announcement bars and
//! two galleries coexist (ids unique, order preserved,
//! each with its own style), because nothing in the
//! model makes a type a singleton; and RESET after a
//! styled layout returns the store to the platform
//! default — style-free, nine sections — on both reads.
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

/// The ids of a layout body's sections, in order.
fn section_ids(body: &Value) -> Vec<String> {
    body["sections"]
        .as_array()
        .expect("sections array")
        .iter()
        .map(|section| section["id"].as_str().expect("section id").to_string())
        .collect()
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

#[tokio::test]
async fn wave62_multiple_instances_and_reset() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-multi").await;

    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "announce-top",
                    "type": "announcement_bar",
                    "config": { "text": "প্রথম বার্তা — First" },
                    "style": { "background_color": "#1B5E20", "text_color": "#FFFFFF" }
                },
                {
                    "id": "pics-front",
                    "type": "gallery",
                    "config": { "items": [{ "image_url": "https://cdn.example.com/front.jpg" }] }
                },
                {
                    "id": "announce-mid",
                    "type": "announcement_bar",
                    "config": { "text": "দ্বিতীয় বার্তা — Second" },
                    "style": { "background_color": "#B71C1C", "text_color": "#FFFFFF" }
                },
                {
                    "id": "pics-back",
                    "type": "gallery",
                    "config": { "items": [{ "image_url": "https://cdn.example.com/back.jpg" }] },
                    "style": { "padding": "large" }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put multi-instance layout: {saved}");

    // All four resolve publicly, in order, each with
    // its own style (or none).
    let public = public_layout(&app, "w62-multi").await;
    assert_eq!(
        section_ids(&public),
        vec!["announce-top", "pics-front", "announce-mid", "pics-back"]
    );
    let top = section_by_id(&public, "announce-top").expect("top bar");
    assert_eq!(top["style"]["background_color"], json!("#1B5E20"));
    let mid = section_by_id(&public, "announce-mid").expect("mid bar");
    assert_eq!(mid["style"]["background_color"], json!("#B71C1C"));
    let front = section_by_id(&public, "pics-front").expect("front gallery");
    assert!(front.get("style").is_none(), "the plain gallery stays plain");
    let back = section_by_id(&public, "pics-back").expect("back gallery");
    assert_eq!(back["style"], json!({ "padding": "large" }));

    // Reset: the styled document is gone and the
    // platform default — nine sections, no styles —
    // is the effective layout again.
    let (status, fresh) = call(
        &app,
        Method::POST,
        "/v1/seller/store/layout/reset",
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reset: {fresh}");
    assert_eq!(fresh["is_custom"], json!(false));
    assert_eq!(fresh["sections"].as_array().expect("sections").len(), 9);
    for section in fresh["sections"].as_array().expect("sections") {
        assert!(
            section.get("style").is_none(),
            "default section {} is style-free after reset",
            section["id"]
        );
    }
    let public = public_layout(&app, "w62-multi").await;
    assert_eq!(public["is_custom"], json!(false));
    for section in public["sections"].as_array().expect("resolved") {
        assert!(section.get("style").is_none());
    }
}
