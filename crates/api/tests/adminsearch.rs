//! Admin search analytics remake (surface 20), file A:
//! the gates, the zero state, and the window contract.
//!
//! The surface is read-only and admin-only: an anonymous
//! caller is a 401, a buyer or seller JWT is a 403, and
//! an API key — even one minted by an admin — is a
//! blanket 403 on `/v1/admin/*`. On an empty log the
//! response is a full set of honest zeros with empty
//! lists (never an error), the window echoes the
//! validated rule (absent = 30, 1..=90, fail-closed 400 —
//! this surface deliberately does NOT clamp like the
//! Analytics surface), and the payload carries the exact
//! rolling-window bounds it used: a shorter window starts
//! strictly later than a longer one. A non-integer `days`
//! is the framework's plain-text 400 (extractor rejection,
//! before the handler) — pinned as documented behaviour.
//!
//! The small helpers are copied from the Wave 9 / admin
//! analytics tests on purpose, since integration test
//! files stay self-contained. The `call` helper is
//! instrumented (media-remake lesson): a non-JSON
//! response panics with the status and the raw body —
//! extractor rejections are plain text and must be
//! diagnosable, not a bare "response is JSON" failure.
//!
//! Gated on `DATABASE_URL`: skipped (not failed) when no
//! database is configured, so a plain local `cargo test`
//! still passes. CI provides a Postgres 16 service and
//! sets `DATABASE_URL`.

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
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
        match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => panic!(
                "non-JSON response (status {status}): {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
    };
    (status, parsed)
}

/// Send one request and return the RAW body (for the
/// plain-text extractor-rejection pin).
async fn call_raw(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("Authorization", format!("Bearer {token}"));
    }
    let request = builder.body(Body::empty()).expect("request builds");
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router responds");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body reads");
    (status, String::from_utf8_lossy(&bytes).to_string())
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

/// Promote a user to admin by SQL (the platform's only
/// promotion path) — AFTER their first login created
/// the row. The phone is the canonical stored form.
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

/// Mint an API key with a JWT; returns the full key (shown once).
async fn create_key(app: &Router, jwt: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "search-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// GET the admin search analytics for a URI as the admin; asserts 200.
async fn get_search_analytics(app: &Router, token: &str, uri: &str) -> Value {
    let (status, body) = call(app, Method::GET, uri, None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "search analytics {uri}: {body}");
    body
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin search test");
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
    let state = AppState::new(
        Some(pool.clone()),
        "adminsearch-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminsearch_gates_zero_state_and_window() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: an admin (login BEFORE the SQL promotion), a
    // plain buyer, and a seller with a store.
    let admin = login(&app, "01514111111").await;
    promote_admin(&pool, "+8801514111111").await;
    let buyer = login(&app, "01914111111").await;
    let seller = login(&app, "01714111111").await;
    create_store(&app, &seller, "admsearch-gates-store").await;

    // Gates: anonymous 401; buyer and seller 403; an
    // admin-minted API key is a blanket 403 on /v1/admin/*.
    let (status, body) = call(&app, Method::GET, "/v1/admin/search-analytics", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anon: {body}");
    for (label, token) in [("buyer", &buyer), ("seller", &seller)] {
        let (status, body) = call(
            &app,
            Method::GET,
            "/v1/admin/search-analytics",
            None,
            Some(token),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{label} refused: {body}");
    }
    let key = create_key(&app, &admin).await;
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/search-analytics",
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key refused: {body}");

    // Zero state: the log is empty, so every figure is an
    // honest zero and every list is empty — never an
    // error, never a NaN-shaped payload.
    let analytics = get_search_analytics(&app, &admin, "/v1/admin/search-analytics").await;
    assert_eq!(analytics["window_days"], 30, "analytics: {analytics}");
    assert_eq!(analytics["total_searches"], 0, "analytics: {analytics}");
    assert_eq!(analytics["text_searches"], 0, "analytics: {analytics}");
    assert_eq!(analytics["zero_result_total"], 0, "analytics: {analytics}");
    for list in ["top_searches", "zero_result_searches", "top_filter_combinations"] {
        assert_eq!(
            analytics[list].as_array().map(Vec::len),
            Some(0),
            "{list} empty: {analytics}"
        );
    }

    // The exact rolling window rides the payload: both
    // bounds are RFC 3339 instants, start before end, and
    // a 7-day window starts strictly later than the
    // 30-day one (same end, shorter reach).
    let start30 = analytics["window_start"].as_str().expect("window_start");
    let end30 = analytics["window_end"].as_str().expect("window_end");
    assert!(start30.contains('T') && end30.contains('T'), "instants: {analytics}");
    assert!(start30 < end30, "start before end: {analytics}");
    let week = get_search_analytics(&app, &admin, "/v1/admin/search-analytics?days=7").await;
    assert_eq!(week["window_days"], 7, "week: {week}");
    let start7 = week["window_start"].as_str().expect("week window_start");
    assert!(start7 > start30, "7d window starts later: {week} vs {analytics}");

    // The window rule is fail-closed (no clamping):
    // 0, 91 and -1 are 400s with the JSON error shape.
    for days in ["0", "91", "-1"] {
        let (status, body) = call(
            &app,
            Method::GET,
            &format!("/v1/admin/search-analytics?days={days}"),
            None,
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "days={days}: {body}");
    }

    // A non-integer `days` never reaches the handler: the
    // Query extractor rejects it with a plain-text 400.
    // Documented framework behaviour, pinned as-is.
    let (status, raw) = call_raw(
        &app,
        Method::GET,
        "/v1/admin/search-analytics?days=abc",
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "days=abc raw: {raw}");
    assert!(
        raw.contains("Failed to deserialize"),
        "extractor rejection shape: {raw}"
    );
}
