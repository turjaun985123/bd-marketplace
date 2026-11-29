//! Wave 62 integration test: STATS × STYLE EDITS —
//! restyling a section is a document edit, not an
//! identity change: views and clicks recorded before a
//! style-only re-save are still the section's after it,
//! and an event recorded after the re-save lands on the
//! same row. (The drag-and-drop law, restated for
//! styles: identity is the id, never the presentation.)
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

/// POST one section event beacon (public, anonymous).
async fn record_event(app: &Router, slug: &str, section_id: &str, kind: &str) {
    let (status, body) = call(
        app,
        Method::POST,
        &format!("/v1/stores/{slug}/section-events"),
        Some(json!({ "section_id": section_id, "kind": kind })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "record {kind}: {body}");
}

/// GET the seller's layout stats.
async fn layout_stats(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        "/v1/seller/store/layout/stats",
        None,
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "layout stats: {body}");
    body
}

/// The stats row for one section.
fn stats_row<'a>(stats: &'a Value, section_id: &str) -> &'a Value {
    stats["sections"]
        .as_array()
        .expect("stats rows")
        .iter()
        .find(|row| row["section_id"] == json!(section_id))
        .unwrap_or_else(|| panic!("stats row for {section_id}"))
}

#[tokio::test]
async fn wave62_stats_survive_style_only_edits() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-stats-style").await;

    // The section starts unstyled.
    let (status, _saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "words",
                    "type": "testimonials",
                    "config": { "items": [{ "quote": "ভালো" }] }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put unstyled");
    record_event(&app, "w62-stats-style", "words", "section_view").await;
    record_event(&app, "w62-stats-style", "words", "section_view").await;
    record_event(&app, "w62-stats-style", "words", "section_click").await;

    // Restyle it — a style-only document edit.
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "words",
                    "type": "testimonials",
                    "config": { "items": [{ "quote": "ভালো" }] },
                    "style": {
                        "background_color": "#FFF8E1",
                        "align": "center",
                        "padding": "large"
                    }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put styled: {saved}");

    // The history is intact, and new events keep landing
    // on the same row.
    record_event(&app, "w62-stats-style", "words", "section_view").await;
    let stats = layout_stats(&app, &seller).await;
    let row = stats_row(&stats, "words");
    assert_eq!(row["type"], json!("testimonials"));
    assert_eq!(row["views_total"], json!(3), "two views before + one after");
    assert_eq!(row["clicks_total"], json!(1));

    // Unstyle it again: still the same section.
    let (status, _saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "words",
                    "type": "testimonials",
                    "config": { "items": [{ "quote": "ভালো" }] }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put unstyled again");
    let stats = layout_stats(&app, &seller).await;
    let row = stats_row(&stats, "words");
    assert_eq!(row["views_total"], json!(3), "history outlives the style");
    assert_eq!(row["clicks_total"], json!(1));
}
