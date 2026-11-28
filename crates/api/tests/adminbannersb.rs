//! Admin banners remake, file B: the audit discipline.
//! Before the remake NO banner mutation wrote an audit row
//! (the handlers discarded the admin identity entirely);
//! now create / update / delete each write exactly one
//! `banner.*` row inside the mutation's own transaction,
//! with the canon detail shapes (create: the title; update:
//! the changed keys; delete: the destroyed row's snapshot
//! including its click count). A no-op update — identical
//! values, or an empty patch — is a 409 that writes
//! NOTHING: no audit row, no `updated_at` bump. A refused
//! caller (403) writes nothing either.
//!
//! Gated on `DATABASE_URL`: when it is unset the test returns
//! early, so a plain local `cargo test` (no database) still
//! passes. CI provides a Postgres 16 service and sets
//! `DATABASE_URL` for the rust job.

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

/// Send one JSON request through the router and return (status, body).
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
        serde_json::from_slice(&bytes).expect("response is JSON")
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

/// Count audit rows for one banner and action.
async fn audit_count(pool: &PgPool, banner_id: &str, action: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE target_type = 'banner' AND target_id = $1 AND action = $2",
    )
    .bind(banner_id)
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("count audit rows")
}

/// The detail text of the single audit row for a banner+action
/// (jsonb renders with a space after each colon).
async fn audit_detail(pool: &PgPool, banner_id: &str, action: &str) -> String {
    sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE target_type = 'banner' AND target_id = $1 AND action = $2",
    )
    .bind(banner_id)
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("read audit detail")
}

#[tokio::test]
async fn adminbanners_audit_discipline_and_noop_conflict() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin banners test B");
            return;
        }
    };

    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");
    sqlx::query(
        "TRUNCATE notifications, admin_audit_log, otp_request_log, api_keys, \
         promotions, seller_charges, product_questions, wishlist_items, \
         stock_adjustments, invoices, store_invoice_counters, store_verifications, \
         return_requests, sidra_suggestions, messages, conversations, \
         coupon_redemptions, coupons, platform_settings, payouts, payout_accounts, \
         review_replies, reviews, shipment_events, shipments, payment_events, \
         payments, order_items, sub_orders, orders, cart_items, carts, \
         buyer_addresses, bulk_imports, store_layouts, storefront_events, \
         store_pages, store_posts, store_post_events, \
         store_collections, store_collection_products, \
         product_images, product_variants, products, store_members, store_follows, \
         gift_card_ledger, gift_cards, \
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
    let state = AppState::new(Some(pool.clone()), "adminbanners-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let buyer = login(&app, "01999999999").await;

    // ------------------------------------------------------------------
    // 1. Create writes exactly one banner.create row.
    // ------------------------------------------------------------------
    let (status, created) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Audit Banner", "position": 3 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create: {created}");
    let id = created["id"].as_str().expect("banner id").to_string();
    assert_eq!(audit_count(&pool, &id, "banner.create").await, 1, "one create row");
    let detail = audit_detail(&pool, &id, "banner.create").await;
    assert!(
        detail.contains("\"title\": \"Audit Banner\""),
        "create detail names the title: {detail}"
    );

    // A missing title is a service JSON 400 (not the
    // extractor's plain-text one) and writes nothing.
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "subtitle": "no title" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing title: {body}");
    assert!(
        body["error"].as_str().is_some_and(|e| !e.is_empty()),
        "JSON error body: {body}"
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM home_banners")
        .fetch_one(&pool)
        .await
        .expect("count banners");
    assert_eq!(rows, 1, "the refused create wrote no row");

    // ------------------------------------------------------------------
    // 2. A real update writes one banner.update row naming
    //    the changed keys — and only those.
    // ------------------------------------------------------------------
    let (status, updated) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "title": "Audit Banner II", "position": 3 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "update: {updated}");
    assert_eq!(audit_count(&pool, &id, "banner.update").await, 1, "one update row");
    let detail = audit_detail(&pool, &id, "banner.update").await;
    assert!(
        detail.contains("\"changed_keys\": [\"title\"]"),
        "only the title changed (position was resent identically): {detail}"
    );

    // ------------------------------------------------------------------
    // 3. No-op updates are 409 and write NOTHING.
    // ------------------------------------------------------------------
    let (_, before) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{id}"),
        None,
        Some(&admin),
    )
    .await;
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "title": "Audit Banner II" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "identical patch is a no-op");
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({})),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "empty patch is a no-op");
    assert_eq!(
        audit_count(&pool, &id, "banner.update").await,
        1,
        "no-op patches wrote no audit rows"
    );
    let (_, after) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(
        after["updated_at"], before["updated_at"],
        "no-op patches did not bump updated_at"
    );

    // A refused caller writes nothing either.
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "title": "Buyer Rename" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer patch refused");
    assert_eq!(audit_count(&pool, &id, "banner.update").await, 1, "still one row");

    // An unknown banner is a bilingual 404, not a write.
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{}", uuid::Uuid::new_v4()),
        Some(json!({ "title": "Ghost" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown banner: {body}");

    // ------------------------------------------------------------------
    // 4. Delete writes one banner.delete row carrying the
    //    destroyed row's snapshot, clicks included; the
    //    click events themselves survive (append-only).
    // ------------------------------------------------------------------
    sqlx::query(
        "INSERT INTO merch_events (kind, target_id) VALUES ('banner_click', $1)",
    )
    .bind(uuid::Uuid::parse_str(&id).expect("id parses"))
    .execute(&pool)
    .await
    .expect("insert one click");
    let (status, deleted) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/banners/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete: {deleted}");
    assert_eq!(deleted["deleted"], true, "delete body: {deleted}");
    assert_eq!(audit_count(&pool, &id, "banner.delete").await, 1, "one delete row");
    let detail = audit_detail(&pool, &id, "banner.delete").await;
    assert!(
        detail.contains("\"title\": \"Audit Banner II\""),
        "delete snapshot names the title: {detail}"
    );
    assert!(
        detail.contains("\"banner_clicks_total\": 1"),
        "delete snapshot carries the click count: {detail}"
    );
    let clicks: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM merch_events WHERE kind = 'banner_click' AND target_id = $1",
    )
    .bind(uuid::Uuid::parse_str(&id).expect("id parses"))
    .fetch_one(&pool)
    .await
    .expect("count surviving clicks");
    assert_eq!(clicks, 1, "the click events survive the banner");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the banner is gone");
}
