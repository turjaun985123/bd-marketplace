//! Admin settings remake, effect pins for the display
//! and media keys: a delivery-range change is visible in
//! the settings view (with its source) AND on the public
//! delivery estimate the buyer sees, audits as an
//! old-to-new range pair, and refuses a repeat save as a
//! no-op; and the media cap's EFFECT reaches the bulk
//! URL-attach batch pre-check — a batch above the
//! effective cap is refused up front, and raising the cap
//! through settings makes the same batch land (the
//! pre-check used to read the compiled constant, so a
//! raised cap could never be used in one batch).
//!
//! Gated on `DATABASE_URL`: without it the test returns
//! early, so a plain local `cargo test` (no database)
//! still passes. CI provides a Postgres 16 service and
//! sets `DATABASE_URL` for the rust job.

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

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

/// Create an active product; returns the product id.
async fn create_product(
    app: &Router,
    token: &str,
    store_id: &str,
    title: &str,
    price_poisha: i64,
    stock: i64,
) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": price_poisha,
            "stock": stock,
            "status": "active"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create product {title}: {body}");
    body["id"].as_str().expect("product id").to_string()
}

/// PUT a settings patch; returns (status, body).
async fn put_settings(app: &Router, token: &str, patch: Value) -> (StatusCode, Value) {
    call(
        app,
        Method::PUT,
        "/v1/admin/settings",
        Some(patch),
        Some(token),
    )
    .await
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin settings C test");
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
        "adminsettingsc-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminsettingsc_delivery_and_media_effects() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let admin = login(&app, "01713000301").await;
    promote_admin(&pool, "+8801713000301").await;
    let seller = login(&app, "01713000302").await;
    let store = create_store(&app, &seller, "csettings-store").await;
    let product = create_product(&app, &seller, &store, "Settings kurti", 50_000, 5).await;

    // 1. The inside-Dhaka range moves to [2, 4]: the
    //    settings view shows it as stored, and the PUBLIC
    //    estimate a buyer sees follows immediately.
    let (status, updated) = put_settings(
        &app,
        &admin,
        json!({ "delivery_days_inside_dhaka": [2, 4] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "range saves: {updated}");
    assert_eq!(updated["delivery_days_inside_dhaka"], json!([2, 4]));
    assert_eq!(updated["sources"]["delivery_days_inside_dhaka"], "stored");
    assert_eq!(updated["sources"]["delivery_days_dhaka_suburb"], "default");
    let (status, estimate) = call(
        &app,
        Method::GET,
        "/v1/delivery-estimate?zone=inside_dhaka&weight_grams=1000",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "public estimate: {estimate}");
    assert_eq!(estimate["min_days"], 2);
    assert_eq!(estimate["max_days"], 4);

    // 2. The audit row carries the range pair old -> new.
    let (status, log) = call(
        &app,
        Method::GET,
        "/v1/admin/audit-log?action=settings.update",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "audit log: {log}");
    assert_eq!(log["total"], 1, "one settings row: {log}");
    let change = &log["items"][0]["detail"]["changes"]["delivery_days_inside_dhaka"];
    assert_eq!(change["from"], json!([1, 2]), "range before: {change}");
    assert_eq!(change["to"], json!([2, 4]), "range after: {change}");

    // 3. Saving the same range again is a no-op refusal,
    //    and an inverted range is a 400 that stores
    //    nothing.
    let (status, _) = put_settings(
        &app,
        &admin,
        json!({ "delivery_days_inside_dhaka": [2, 4] }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "repeat range save is a no-op");
    let (status, _) = put_settings(
        &app,
        &admin,
        json!({ "delivery_days_dhaka_suburb": [9, 2] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "inverted range refused");
    let (status, settings) = call(&app, Method::GET, "/v1/admin/settings", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "settings re-read: {settings}");
    assert_eq!(settings["delivery_days_dhaka_suburb"], json!([2, 3]));

    // 4. The media cap binds the bulk URL-attach batch:
    //    with the cap lowered to 3, a 4-URL batch is
    //    refused up front; with the cap raised to 20, the
    //    same batch lands in full.
    let (status, _) = put_settings(&app, &admin, json!({ "media_max_images_per_product": 3 })).await;
    assert_eq!(status, StatusCode::OK, "cap lowered");
    let urls: Vec<String> = (0..4)
        .map(|i| format!("https://cdn.example.com/settings-c-{i}.jpg"))
        .collect();
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/products/{product}/images/from-urls"),
        Some(json!({ "urls": urls })),
        Some(&seller),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "batch above the effective cap refused up front: {body}"
    );
    let (status, _) = put_settings(&app, &admin, json!({ "media_max_images_per_product": 20 })).await;
    assert_eq!(status, StatusCode::OK, "cap raised");
    let urls: Vec<String> = (0..4)
        .map(|i| format!("https://cdn.example.com/settings-c-{i}.jpg"))
        .collect();
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/products/{product}/images/from-urls"),
        Some(json!({ "urls": urls })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "batch under the raised cap lands: {body}");
    assert_eq!(
        body["created"].as_array().expect("created list").len(),
        4,
        "all four URLs attach: {body}"
    );
}
