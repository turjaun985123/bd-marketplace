//! Wave 62 integration test: EVENTS and STATS for the
//! new section types — the Wave 58 beacon contract keys
//! on the section id alone, so the announcement bar,
//! testimonials, gallery and video banner take part
//! with no new plumbing: views and clicks record, the
//! stats read aggregates them per section (in layout
//! order, with the type shown), and an event naming a
//! section the layout does not have is a 404, exactly
//! like the nine original types.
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

/// POST one section event beacon (public, anonymous);
/// returns the status for both the happy and sad paths.
async fn record_event(app: &Router, slug: &str, section_id: &str, kind: &str) -> StatusCode {
    let (status, _body) = call(
        app,
        Method::POST,
        &format!("/v1/stores/{slug}/section-events"),
        Some(json!({ "section_id": section_id, "kind": kind })),
        None,
    )
    .await;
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
async fn wave62_events_and_stats_cover_the_new_types() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-events").await;

    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "announce",
                    "type": "announcement_bar",
                    "config": { "text": "অফার — Offer", "link_url": "/w62-events" }
                },
                {
                    "id": "words",
                    "type": "testimonials",
                    "config": { "items": [{ "quote": "দারুণ!" }] }
                },
                {
                    "id": "pics",
                    "type": "gallery",
                    "config": { "items": [{ "image_url": "https://cdn.example.com/a.jpg" }] }
                },
                {
                    "id": "clip",
                    "type": "video_banner",
                    "config": { "video_url": "https://cdn.example.com/v.mp4" }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put new-type layout: {saved}");

    // Beacons land on all four new types.
    for (section, views, clicks) in [
        ("announce", 2, 1),
        ("words", 1, 0),
        ("pics", 3, 2),
        ("clip", 1, 1),
    ] {
        for _ in 0..views {
            assert_eq!(
                record_event(&app, "w62-events", section, "section_view").await,
                StatusCode::CREATED,
                "view beacon for {section}"
            );
        }
        for _ in 0..clicks {
            assert_eq!(
                record_event(&app, "w62-events", section, "section_click").await,
                StatusCode::CREATED,
                "click beacon for {section}"
            );
        }
    }
    // A section the layout does not have is a 404 — the
    // same guard the original types have.
    assert_eq!(
        record_event(&app, "w62-events", "not-a-section", "section_view").await,
        StatusCode::NOT_FOUND,
        "unknown section event refused"
    );

    // The stats read shows all four, in layout order,
    // with their types and counts.
    let stats = layout_stats(&app, &seller).await;
    let rows = stats["sections"].as_array().expect("stats rows");
    assert_eq!(rows.len(), 4, "one row per new-type section");
    let expected = [
        ("announce", "announcement_bar", 2, 1),
        ("words", "testimonials", 1, 0),
        ("pics", "gallery", 3, 2),
        ("clip", "video_banner", 1, 1),
    ];
    for (row, (id, kind, views, clicks)) in rows.iter().zip(expected) {
        assert_eq!(row["section_id"], json!(id));
        assert_eq!(row["type"], json!(kind));
        assert_eq!(row["views_total"], json!(views), "{id} views");
        assert_eq!(row["clicks_total"], json!(clicks), "{id} clicks");
    }
    let views_sum: i64 = rows
        .iter()
        .map(|row| row["views_total"].as_i64().expect("row views"))
        .sum();
    let clicks_sum: i64 = rows
        .iter()
        .map(|row| row["clicks_total"].as_i64().expect("row clicks"))
        .sum();
    assert_eq!(views_sum, 7, "seven views recorded in all");
    assert_eq!(clicks_sum, 4, "four clicks recorded in all");
}
