//! Admin flash sales remake, file A: the gates (anonymous
//! 401, buyer/seller 403, an admin-owned API key 403 on the
//! whole /v1/admin/* surface, with nothing written by
//! refused calls) and the rebuilt list (envelope +
//! whole-queue lifecycle summary, fail-closed status and
//! sort, LIKE-escaped search, the default window order,
//! pagination).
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

/// Mint an API key with a JWT; returns the full key (shown once).
async fn create_key(app: &Router, jwt: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "flash-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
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

/// Create one flash sale as the admin; returns the sale id.
async fn create_sale(
    app: &Router,
    admin: &str,
    title: &str,
    starts_at: i64,
    ends_at: i64,
    is_active: bool,
) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": title,
            "starts_at": rfc3339_from_unix(starts_at),
            "ends_at": rfc3339_from_unix(ends_at),
            "is_active": is_active
        })),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create sale {title}: {body}");
    body["id"].as_str().expect("sale id").to_string()
}

#[tokio::test]
async fn adminflashsales_gates_and_list_canon() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin flash sales test A");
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
        "adminflashsales-test-secret".to_string(),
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
    let buyer = login(&app, "01999999999").await;
    let seller = login(&app, "01799999999").await;

    let t0 = db_now_unix(&pool).await;
    let ghost = uuid::Uuid::new_v4();

    // ------------------------------------------------------------------
    // 1. The gates: anonymous 401, non-admin 403 on reads and
    //    every mutation, an admin-owned API key 403 — and the
    //    refused calls write nothing (no sale, no audit row).
    // ------------------------------------------------------------------
    let (status, _) = call(&app, Method::GET, "/v1/admin/flash-sales", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous list");
    let (status, _) = call(&app, Method::GET, "/v1/admin/flash-sales", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer list");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/flash-sales/{ghost}"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer detail");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Buyer Sale",
            "starts_at": rfc3339_from_unix(t0 - 60),
            "ends_at": rfc3339_from_unix(t0 + 3_600)
        })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer create");
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{ghost}"),
        Some(json!({ "is_active": false })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller patch");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/flash-sales/{ghost}"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer delete");
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{ghost}/items"),
        Some(json!({ "items": [] })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller set items");

    let key = create_key(&app, &admin).await;
    let (status, _) = call(&app, Method::GET, "/v1/admin/flash-sales", None, Some(&key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key list");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Key Sale",
            "starts_at": rfc3339_from_unix(t0 - 60),
            "ends_at": rfc3339_from_unix(t0 + 3_600)
        })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key create");
    let sale_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM flash_sales")
        .fetch_one(&pool)
        .await
        .expect("count flash sales");
    assert_eq!(sale_rows, 0, "refused calls wrote no sales");
    let audit_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log WHERE target_type = 'flash_sale'",
    )
    .fetch_one(&pool)
    .await
    .expect("count flash audit rows");
    assert_eq!(audit_rows, 0, "refused calls wrote no audit rows");

    // ------------------------------------------------------------------
    // 2. Four sales, one per lifecycle state. The live one's
    //    title carries a literal % so the search-escape pin
    //    has something to bite on.
    // ------------------------------------------------------------------
    let live_id = create_sale(&app, &admin, "100% Mega Sale", t0 - 60, t0 + 3_600, true).await;
    let scheduled_id = create_sale(&app, &admin, "Future Sale", t0 + 7_200, t0 + 10_800, true).await;
    let expired_id = create_sale(&app, &admin, "Old Sale", t0 - 7_200, t0 - 3_600, true).await;
    let inactive_id = create_sale(&app, &admin, "Off Sale", t0 - 60, t0 + 3_600, false).await;

    let (status, list) = call(&app, Method::GET, "/v1/admin/flash-sales", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list: {list}");
    assert_eq!(list["total"], 4, "list total: {list}");
    assert_eq!(list["page"], 1);
    let summary = &list["summary"];
    assert_eq!(summary["total"], 4, "summary total: {summary}");
    assert_eq!(summary["live"], 1, "summary live: {summary}");
    assert_eq!(summary["scheduled"], 1, "summary scheduled: {summary}");
    assert_eq!(summary["expired"], 1, "summary expired: {summary}");
    assert_eq!(summary["inactive"], 1, "summary inactive: {summary}");
    assert_eq!(summary["empty"], 4, "summary empty: {summary}");
    assert_eq!(summary["items_total"], 0, "summary items: {summary}");
    assert_eq!(summary["units_sold_total"], 0, "summary sold: {summary}");
    // The default order is the pre-remake one — newest
    // window first — so the scheduled sale leads.
    let items = list["items"].as_array().expect("list items");
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["id"], scheduled_id, "default order: {list}");
    // Every row carries the server's lifecycle derivation.
    let status_of = |id: &str| {
        items
            .iter()
            .find(|item| item["id"] == id)
            .map(|item| item["status"].as_str().expect("status").to_string())
            .expect("row present")
    };
    assert_eq!(status_of(&live_id), "live");
    assert_eq!(status_of(&scheduled_id), "scheduled");
    assert_eq!(status_of(&expired_id), "expired");
    assert_eq!(status_of(&inactive_id), "inactive");

    // ------------------------------------------------------------------
    // 3. Filters: fail-closed status and sort, the status
    //    filter itself, escaped search, ending-soon sort,
    //    pagination.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/flash-sales?status=live",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "status filter: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["id"], live_id);
    // The summary stays whole-queue under a filter.
    assert_eq!(body["summary"]["total"], 4, "summary unfiltered: {body}");

    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/flash-sales?status=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown status refused");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/flash-sales?sort=title",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown sort refused");

    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/flash-sales?q=Mega",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "search: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["id"], live_id);
    // A bare % must NOT act as a wildcard: escaped, it
    // matches only the title that literally contains one.
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/flash-sales?q=%25",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "percent search: {body}");
    assert_eq!(body["total"], 1, "percent is literal, not a wildcard: {body}");
    assert_eq!(body["items"][0]["id"], live_id);

    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/flash-sales?sort=ending_soon",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ending soon: {body}");
    assert_eq!(body["items"][0]["id"], expired_id, "earliest end first: {body}");

    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/flash-sales?limit=2&page=2",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "page two: {body}");
    assert_eq!(body["total"], 4);
    assert_eq!(body["items"].as_array().expect("page items").len(), 2);
}
