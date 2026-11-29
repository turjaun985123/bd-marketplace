//! Admin audit remake, part C: the rebuilt read filters —
//! family isolation, target type + id, actor, the
//! Asia/Dhaka calendar-day range (half-open: `from` and
//! `to` are both inclusive days, a future `from` and a past
//! `to` both exclude everything seeded today), combined
//! filters, and the validated sort (newest is the default;
//! `oldest` reverses the page). Two admins act, so the
//! actor filter has something real to separate.
//!
//! All phone numbers are FRESH to this surface: the OTP
//! throttle counts requests per phone across the whole
//! shared test database.
//!
//! Helpers are copied from the Wave 9 / admin notifications
//! tests on purpose, since integration test files stay
//! self-contained. Gated on `DATABASE_URL`: without it the
//! test skips cleanly so a plain local `cargo test` (no
//! database) still passes. CI provides a Postgres 16
//! service and sets `DATABASE_URL` for the rust job.

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use chrono::{FixedOffset, Utc};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

/// Send one JSON request through the router and return
/// (status, body). A non-JSON response (an extractor
/// rejection is plain text) fails with the status and body
/// printed, so the failure names what actually came back.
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
        match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => panic!(
                "response is JSON ({error}); status {status}; body: {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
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

/// Promote a user to admin by SQL — AFTER their first
/// login (login-before-promote; the phone is canonical).
async fn promote_admin(pool: &PgPool, canonical_phone: &str) {
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(canonical_phone)
        .execute(pool)
        .await
        .expect("admin promotion lands");
}

/// The id of the user with this canonical phone.
async fn user_id(pool: &PgPool, canonical_phone: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE phone = $1")
        .bind(canonical_phone)
        .fetch_one(pool)
        .await
        .expect("user exists")
}

/// Create a store for the token's user; returns the store id.
async fn create_store(app: &Router, token: &str, slug: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/stores",
        Some(json!({ "name": format!("Store {slug}"), "slug": slug })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create store {slug}: {body}");
    body["id"].as_str().expect("store id").to_string()
}

/// POST one category as an admin; returns the created id.
async fn create_category(app: &Router, admin: &str, slug: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/admin/categories",
        Some(json!({ "slug": slug, "name_en": format!("Audit C {slug}") })),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create category {slug}: {body}");
    body["id"].as_str().expect("category id").to_string()
}

/// GET the audit log with a query string; asserts 200.
async fn get_log(app: &Router, admin: &str, query: &str) -> Value {
    let uri = format!("/v1/admin/audit-log?{query}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "audit log ?{query}: {body}");
    body
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin audit C test");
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
         payments, order_items, sub_orders, orders, cart_items, carts, products, \
         stores, otp_codes, users CASCADE",
    )
    .execute(&pool)
    .await
    .expect("truncate tables");
    let state = AppState::new(
        Some(pool.clone()),
        "adminauditc-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminaudit_family_target_actor_date_and_sort_filters() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: TWO admins and a seller with a store.
    let admin1 = login(&app, "01516111111").await;
    promote_admin(&pool, "+8801516111111").await;
    let admin2 = login(&app, "01816111111").await;
    promote_admin(&pool, "+8801816111111").await;
    let seller = login(&app, "01618111111").await;
    let store = create_store(&app, &seller, "aauditc-store").await;
    let admin1_id = user_id(&pool, "+8801516111111").await;
    let admin2_id = user_id(&pool, "+8801816111111").await;

    // Four actions in a known order: admin1 creates
    // category A, admin2 creates category B, admin1
    // suspends the store, admin2 reactivates it.
    let category_a = create_category(&app, &admin1, "aauditc-a").await;
    create_category(&app, &admin2, "aauditc-b").await;
    let status_uri = format!("/v1/admin/stores/{store}/status");
    let (status, body) = call(
        &app,
        Method::PATCH,
        &status_uri,
        Some(json!({ "status": "suspended", "note": "Audit C suspension" })),
        Some(&admin1),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "suspend: {body}");
    let (status, body) = call(
        &app,
        Method::PATCH,
        &status_uri,
        Some(json!({ "status": "active" })),
        Some(&admin2),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reactivate: {body}");

    // Family isolation: each family sees only its own rows.
    let categories = get_log(&app, &admin1, "family=category").await;
    assert_eq!(categories["total"], 2, "category family: {categories}");
    for item in categories["items"].as_array().expect("category items") {
        assert_eq!(item["family"], "category");
    }
    let stores = get_log(&app, &admin1, "family=store").await;
    assert_eq!(stores["total"], 2, "store family: {stores}");
    for item in stores["items"].as_array().expect("store items") {
        assert_eq!(item["family"], "store");
    }

    // Target filters: type + id pin the exact rows.
    let by_store = get_log(
        &app,
        &admin1,
        &format!("target_type=store&target_id={store}"),
    )
    .await;
    assert_eq!(by_store["total"], 2, "store target: {by_store}");
    let by_category = get_log(
        &app,
        &admin1,
        &format!("target_type=category&target_id={category_a}"),
    )
    .await;
    assert_eq!(by_category["total"], 1, "category target: {by_category}");
    assert_eq!(by_category["items"][0]["action"], "category.create");

    // Actor filter: each admin sees only their own two rows.
    let by_admin1 = get_log(&app, &admin1, &format!("admin_id={admin1_id}")).await;
    assert_eq!(by_admin1["total"], 2, "admin1 rows: {by_admin1}");
    for item in by_admin1["items"].as_array().expect("admin1 items") {
        assert_eq!(item["admin_user_id"], admin1_id.to_string());
    }
    let by_admin2 = get_log(&app, &admin1, &format!("admin_id={admin2_id}")).await;
    assert_eq!(by_admin2["total"], 2, "admin2 rows: {by_admin2}");

    // Combined: family + actor narrows to exactly one row.
    let combined = get_log(
        &app,
        &admin1,
        &format!("family=category&admin_id={admin2_id}"),
    )
    .await;
    assert_eq!(combined["total"], 1, "combined: {combined}");
    assert_eq!(combined["items"][0]["action"], "category.create");

    // Date range, Asia/Dhaka calendar days: today includes
    // all four rows; starting tomorrow or ending yesterday
    // excludes them all.
    let dhaka = FixedOffset::east_opt(6 * 3600).expect("dhaka offset");
    let today = Utc::now().with_timezone(&dhaka).date_naive();
    let tomorrow = today + chrono::Duration::days(1);
    let yesterday = today - chrono::Duration::days(1);
    let today_range = get_log(
        &app,
        &admin1,
        &format!("from={today}&to={today}"),
    )
    .await;
    assert_eq!(today_range["total"], 4, "today range: {today_range}");
    let future = get_log(&app, &admin1, &format!("from={tomorrow}")).await;
    assert_eq!(future["total"], 0, "future from: {future}");
    let past = get_log(&app, &admin1, &format!("to={yesterday}")).await;
    assert_eq!(past["total"], 0, "past to: {past}");

    // Sort: newest (the default) leads with the last action;
    // oldest reverses the page and leads with the first.
    let newest = get_log(&app, &admin1, "").await;
    assert_eq!(newest["total"], 4);
    assert_eq!(newest["items"][0]["action"], "store.reactivate");
    let oldest = get_log(&app, &admin1, "sort=oldest").await;
    assert_eq!(oldest["items"][0]["action"], "category.create");
    assert_eq!(oldest["items"][0]["target_id"], category_a);
    assert_eq!(oldest["items"][3]["action"], "store.reactivate");
}
