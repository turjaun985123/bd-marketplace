//! Wave 62 integration test: REORDERING — the drag-and-
//! drop editor's server contract. The layout PUT
//! accepts an arbitrary reordering of the same sections
//! atomically; the seller read and the public resolved
//! read both follow the new order exactly; and a
//! section's analytics (recorded against its id) travel
//! with the section to its new position — stats rows
//! come back in the NEW layout order with the OLD
//! counts, because identity is the id, never the slot.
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

/// POST one section event beacon (public, anonymous).
async fn record_event(app: &Router, slug: &str, section_id: &str, kind: &str) -> StatusCode {
    let (status, body) = call(
        app,
        Method::POST,
        &format!("/v1/stores/{slug}/section-events"),
        Some(json!({ "section_id": section_id, "kind": kind })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "record {kind} for {section_id}: {body}");
    status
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

#[tokio::test]
async fn wave62_reorder_persists_and_stats_follow_the_section_id() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-reorder").await;

    let note_a = json!({
        "id": "note-a", "type": "rich_text", "config": { "body": "First note" }
    });
    let note_b = json!({
        "id": "note-b", "type": "rich_text", "config": { "body": "Second note" }
    });
    let grid = json!({ "id": "all-products", "type": "product_grid", "config": {} });

    // Order one: a, b, grid.
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({ "version": 1, "sections": [note_a.clone(), note_b.clone(), grid.clone()] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put order one: {saved}");
    assert_eq!(section_ids(&saved), vec!["note-a", "note-b", "all-products"]);
    let public = public_layout(&app, "w62-reorder").await;
    assert_eq!(
        section_ids(&public),
        vec!["note-a", "note-b", "all-products"],
        "public read follows the saved order"
    );

    // Analytics land on note-b BEFORE the move.
    record_event(&app, "w62-reorder", "note-b", "section_view").await;
    record_event(&app, "w62-reorder", "note-b", "section_click").await;
    record_event(&app, "w62-reorder", "note-a", "section_view").await;

    // Order two: the exact reverse — the drag-and-drop
    // editor's drop produces precisely this document.
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({ "version": 1, "sections": [grid, note_b, note_a] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put order two: {saved}");
    assert_eq!(section_ids(&saved), vec!["all-products", "note-b", "note-a"]);
    let fetched = seller_layout(&app, &seller).await;
    assert_eq!(fetched, saved, "the reorder is the stored document");
    let public = public_layout(&app, "w62-reorder").await;
    assert_eq!(
        section_ids(&public),
        vec!["all-products", "note-b", "note-a"],
        "public read follows the new order"
    );

    // The stats rows come back in the NEW layout order,
    // and note-b's counts travelled with its id — the
    // move neither lost nor reassigned its history.
    let stats = layout_stats(&app, &seller).await;
    let rows = stats["sections"].as_array().expect("stats rows");
    let row_ids: Vec<&str> = rows
        .iter()
        .map(|row| row["section_id"].as_str().expect("row id"))
        .collect();
    assert_eq!(row_ids, vec!["all-products", "note-b", "note-a"]);
    let row_b = &rows[1];
    assert_eq!(row_b["type"], json!("rich_text"));
    assert_eq!(row_b["views_total"], json!(1), "note-b keeps its view");
    assert_eq!(row_b["clicks_total"], json!(1), "note-b keeps its click");
    let row_a = &rows[2];
    assert_eq!(row_a["views_total"], json!(1));
    assert_eq!(row_a["clicks_total"], json!(0));
}
