//! Admin flash sales remake, file B: create/update
//! validation (a missing title or bound is the handler's
//! JSON 400, never a plain-text extractor rejection), the
//! audit rows (create snapshot; update with changed keys
//! and the full before/after), the no-op update 409 that
//! writes nothing, and the W52 overlap pins re-verified
//! through the remade handlers (create overlap, dormant
//! activation, edit-into-overlap, touching windows,
//! deactivate/reactivate).
//!
//! Gated on `DATABASE_URL`: without it the test prints a skip
//! notice and passes, so a plain local `cargo test` (no
//! database) still passes. CI provides a Postgres 16 service
//! and sets `DATABASE_URL` for the rust job.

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
/// windows relative to the database clock without a date
/// library.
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

/// Count audit rows for one action (optionally one target).
async fn audit_count(pool: &PgPool, action: &str, target_id: Option<&str>) -> i64 {
    match target_id {
        Some(target) => sqlx::query_scalar(
            "SELECT COUNT(*) FROM admin_audit_log \
             WHERE action = $1 AND target_id = $2",
        )
        .bind(action)
        .bind(target)
        .fetch_one(pool)
        .await
        .expect("count audit rows"),
        None => sqlx::query_scalar("SELECT COUNT(*) FROM admin_audit_log WHERE action = $1")
            .bind(action)
            .fetch_one(pool)
            .await
            .expect("count audit rows"),
    }
}

/// The detail text of the latest audit row for one action.
async fn latest_detail(pool: &PgPool, action: &str) -> String {
    sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE action = $1 ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("read audit detail")
}

#[tokio::test]
async fn adminflashsalesb_create_update_audit_and_overlap() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin flash sales test B");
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
    let state = AppState::new(
        Some(pool.clone()),
        "adminflashsalesb-test-secret".to_string(),
        true,
    )
    .with_couriers_config(dev_couriers);
    let app = build_app(state);

    // The cast: login BEFORE the SQL promotion (the canon).
    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");

    let t0 = db_now_unix(&pool).await;

    // ------------------------------------------------------------------
    // 1. Validation: missing title, missing bound and an
    //    inverted window are JSON 400s; nothing is written.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "starts_at": rfc3339_from_unix(t0 - 60),
            "ends_at": rfc3339_from_unix(t0 + 3_600)
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing title: {body}");
    assert!(body["error"].is_string(), "JSON error body: {body}");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "No End",
            "starts_at": rfc3339_from_unix(t0 - 60)
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing ends_at");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Inverted",
            "starts_at": rfc3339_from_unix(t0 + 3_600),
            "ends_at": rfc3339_from_unix(t0)
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "inverted window");
    assert_eq!(audit_count(&pool, "flash_sale.create", None).await, 0);

    // ------------------------------------------------------------------
    // 2. Create: 201 + the create audit row with the
    //    identity snapshot.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "B Sale Before",
            "starts_at": rfc3339_from_unix(t0 - 60),
            "ends_at": rfc3339_from_unix(t0 + 3_600),
            "is_active": true
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create live sale: {body}");
    let live_id = body["id"].as_str().expect("sale id").to_string();
    assert_eq!(audit_count(&pool, "flash_sale.create", Some(&live_id)).await, 1);
    let detail = latest_detail(&pool, "flash_sale.create").await;
    assert!(detail.contains("\"title\": \"B Sale Before\""), "create detail: {detail}");
    assert!(detail.contains("\"is_active\": true"), "create detail: {detail}");

    // ------------------------------------------------------------------
    // 3. Update: a real change writes ONE update row with
    //    changed keys and the full before/after; a no-op
    //    patch is a 409 that writes nothing.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{live_id}"),
        Some(json!({ "title": "B Sale After" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "rename sale: {body}");
    assert_eq!(body["title"], "B Sale After");
    assert_eq!(audit_count(&pool, "flash_sale.update", Some(&live_id)).await, 1);
    let detail = latest_detail(&pool, "flash_sale.update").await;
    assert!(detail.contains("\"changed_keys\": [\"title\"]"), "update detail: {detail}");
    assert!(detail.contains("\"B Sale Before\""), "before title: {detail}");
    assert!(detail.contains("\"B Sale After\""), "after title: {detail}");

    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{live_id}"),
        Some(json!({ "is_active": true })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "no-op patch refused");
    assert_eq!(
        audit_count(&pool, "flash_sale.update", Some(&live_id)).await,
        1,
        "the no-op wrote no second audit row"
    );

    let ghost = uuid::Uuid::new_v4();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{ghost}"),
        Some(json!({ "title": "Nope" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "update of a missing sale");

    // ------------------------------------------------------------------
    // 4. The overlap pins (W52 law through the remade
    //    handlers): overlapping active create 409; a dormant
    //    sale may be created overlapping but not activated
    //    into the overlap; touching windows schedule; an
    //    edit that moves a sale INTO an overlap is refused.
    // ------------------------------------------------------------------
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Overlap",
            "starts_at": rfc3339_from_unix(t0),
            "ends_at": rfc3339_from_unix(t0 + 1_800),
            "is_active": true
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "overlapping create");

    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Dormant",
            "starts_at": rfc3339_from_unix(t0),
            "ends_at": rfc3339_from_unix(t0 + 1_800),
            "is_active": false
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "dormant create: {body}");
    let dormant_id = body["id"].as_str().expect("dormant id").to_string();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{dormant_id}"),
        Some(json!({ "is_active": true })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "activation into overlap");

    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Back To Back",
            "starts_at": rfc3339_from_unix(t0 + 3_600),
            "ends_at": rfc3339_from_unix(t0 + 7_200),
            "is_active": true
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "touching create: {body}");
    let next_id = body["id"].as_str().expect("next id").to_string();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{next_id}"),
        Some(json!({ "starts_at": rfc3339_from_unix(t0 + 1_800) })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "edit into overlap");

    // ------------------------------------------------------------------
    // 5. The kill switch and its restore: deactivate the
    //    live sale (200), reactivate it (200 — its window
    //    only touches the next sale, so the gate passes).
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{live_id}"),
        Some(json!({ "is_active": false })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "deactivate: {body}");
    assert_eq!(body["is_active"], false);
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{live_id}"),
        Some(json!({ "is_active": true })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reactivate: {body}");
    assert_eq!(body["is_active"], true);
}
