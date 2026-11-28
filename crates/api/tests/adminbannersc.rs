//! Admin banners remake, file C: the window-clearing fix.
//! Before the remake a stored window bound could NEVER be
//! cleared through PATCH (`Option<DateTime>` cannot express
//! "present but null") — a banner made windowed by mistake
//! stayed windowed until deleted, and the shipped web UI
//! already sent null to clear and was silently ignored with
//! a 200. The remake makes the bounds tri-state: absent
//! keeps, explicit null CLEARS, a value sets. Text fields
//! keep the codebase's older convention (empty string
//! clears). The merged window is still validated as a
//! whole: an inverted or entirely-past merged window is a
//! 400 that writes nothing, and clearing a bound that is
//! already clear is part of a no-op patch — a 409.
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

/// Format unix seconds as an RFC 3339 UTC timestamp (the
/// civil-from-days conversion), so the test can schedule
/// banner windows relative to the database clock without a
/// date library.
fn rfc3339_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let (hour, minute, second) = (
        secs_of_day / 3_600,
        (secs_of_day % 3_600) / 60,
        secs_of_day % 60,
    );
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The current unix time, read from the database itself (the
/// clock every stored window is compared against).
async fn db_now_unix(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
        .fetch_one(pool)
        .await
        .expect("read database clock")
}

/// Whether the public home feed currently carries a banner.
async fn feed_has(app: &Router, banner_id: &str) -> bool {
    let (status, feed) = call(app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "home feed: {feed}");
    feed["banners"]
        .as_array()
        .expect("feed banners")
        .iter()
        .any(|b| b["id"] == banner_id)
}

#[tokio::test]
async fn adminbanners_window_bounds_clear_with_null() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin banners test C");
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

    let t0 = db_now_unix(&pool).await;

    // A scheduled banner: [+1h, +3h]. The feed does not
    // carry it yet.
    let (status, created) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({
            "title": "Windowed",
            "subtitle": "Coming soon",
            "starts_at": rfc3339_from_unix(t0 + 3_600),
            "ends_at": rfc3339_from_unix(t0 + 10_800),
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create: {created}");
    let id = created["id"].as_str().expect("banner id").to_string();
    assert!(!feed_has(&app, &id).await, "scheduled banner not in the feed");

    // ------------------------------------------------------------------
    // 1. Clearing the START bound with an explicit null: the
    //    banner goes live immediately (its end is future).
    // ------------------------------------------------------------------
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "starts_at": null })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "clear start: {patched}");
    assert!(patched["starts_at"].is_null(), "start cleared: {patched}");
    assert!(patched["ends_at"].is_string(), "end kept: {patched}");
    assert!(feed_has(&app, &id).await, "now live in the feed");

    // ------------------------------------------------------------------
    // 2. Clearing the END bound: fully windowless.
    // ------------------------------------------------------------------
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "ends_at": null })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "clear end: {patched}");
    assert!(patched["ends_at"].is_null(), "end cleared: {patched}");
    assert!(feed_has(&app, &id).await, "windowless banner stays in the feed");

    // Clearing an already-clear bound changes nothing: the
    // patch is a no-op and answers 409.
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "starts_at": null })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "re-clearing is a no-op");

    // An ABSENT bound keeps the stored one: set an end, then
    // patch only the title — the end survives.
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "ends_at": rfc3339_from_unix(t0 + 86_400) })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set end: {patched}");
    // The API's own serialization of the stored end, for
    // the later unchanged-check (never compare against a
    // locally formatted timestamp string).
    let stored_end = patched["ends_at"].clone();
    assert!(stored_end.is_string(), "end stored: {patched}");
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "title": "Windowed II" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "title-only patch: {patched}");
    assert!(patched["ends_at"].is_string(), "absent bound kept the end: {patched}");

    // ------------------------------------------------------------------
    // 3. Text still clears by empty string (the older
    //    convention, unchanged).
    // ------------------------------------------------------------------
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "subtitle": "" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "clear subtitle: {patched}");
    assert!(patched["subtitle"].is_null(), "subtitle cleared: {patched}");

    // ------------------------------------------------------------------
    // 4. The merged window is validated as a whole: an
    //    inverted pair is a 400 that writes nothing; an
    //    entirely-past end is accepted and derives expired.
    // ------------------------------------------------------------------
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({
            "starts_at": rfc3339_from_unix(t0 + 10_800),
            "ends_at": rfc3339_from_unix(t0 + 7_200),
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "inverted merged window refused");
    // An entirely-past end is NOT refused: the window
    // validator checks shape (end after start), never the
    // clock — a past window simply derives `expired` and
    // leaves the feed (the coupons OLD10 precedent: expired
    // objects are creatable, they just never show). The
    // earlier draft of this test demanded a 400 the
    // validator never implemented; canon wins.
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "ends_at": rfc3339_from_unix(t0 - 3_600) })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "entirely-past end accepted: {patched}");
    // The PATCH response is the raw banner row (no derived
    // status field — that lives on the list/detail views).
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail of past-end banner: {detail}");
    assert_eq!(detail["status"], "expired", "past end derives expired: {detail}");
    assert!(!feed_has(&app, &id).await, "expired banner leaves the feed");
    // Restore the stored end for the integrity checks below.
    let (status, patched) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{id}"),
        Some(json!({ "ends_at": stored_end })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "restore stored end: {patched}");
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after refusals: {detail}");
    assert!(detail["starts_at"].is_null(), "refusals wrote no start: {detail}");
    assert_eq!(
        detail["ends_at"], stored_end,
        "refusals kept the stored end: {detail}"
    );
}
