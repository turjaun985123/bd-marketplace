//! Wave 62 integration test: ATOMICITY under the new
//! surface — a layout whose LAST section carries a bad
//! style refuses as a whole and the previously saved
//! layout survives byte-identical (the drag-and-drop
//! editor PUTs the whole document on every drop; a
//! partial write would corrupt the storefront), and a
//! manual rail pointing at ANOTHER store's product
//! refuses even when the section is styled (reference
//! validation runs on styled sections exactly as on
//! plain ones — Wave 58 law, re-pinned for Wave 62).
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

/// POST one active product into a store; returns its id.
async fn create_product(app: &Router, token: &str, store_id: &str, title: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": 100_000,
            "stock": 10,
            "status": "active"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create product {title}: {body}");
    body["id"].as_str().expect("product id").to_string()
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

#[tokio::test]
async fn wave62_put_atomicity_and_styled_reference_validation() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-atomic").await;

    // A good styled layout lands first.
    let good = json!({
        "version": 1,
        "sections": [
            { "id": "hero", "type": "hero", "config": {} },
            {
                "id": "note",
                "type": "rich_text",
                "config": { "body": "ভালো সংস্করণ" },
                "style": { "align": "center", "padding": "medium" }
            },
            { "id": "all-products", "type": "product_grid", "config": {} }
        ]
    });
    let (status, saved) = put_layout(&app, &seller, good).await;
    assert_eq!(status, StatusCode::OK, "put good layout: {saved}");

    // The same document with ONE bad style on the LAST
    // section refuses — and the stored layout is the
    // good one, byte for byte.
    let mut bad = saved.clone();
    bad["sections"][2]["style"] = json!({ "background_color": "url(evil)" });
    let (status, body) = put_layout(&app, &seller, bad).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad tail refused: {body}");
    let after = seller_layout(&app, &seller).await;
    assert_eq!(
        after, saved,
        "a refused PUT leaves the previous layout untouched"
    );

    // A styled manual rail pointing at another store's
    // product refuses too — styling does not bypass
    // reference validation.
    let other = login(&app, "01722222222").await;
    let other_store = create_store(&app, &other, "w62-atomic-other").await;
    let other_store_id = other_store["id"].as_str().expect("store id").to_string();
    let foreign_product = create_product(&app, &other, &other_store_id, "Foreign").await;
    let (status, body) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "rail",
                    "type": "product_rail",
                    "config": { "source": "manual", "product_ids": [foreign_product] },
                    "style": { "padding": "large" }
                }
            ]
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "foreign product in a styled rail refused: {body}"
    );
    let after = seller_layout(&app, &seller).await;
    assert_eq!(after, saved, "still the good layout");
}
