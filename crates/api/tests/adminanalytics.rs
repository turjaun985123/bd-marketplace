//! Admin analytics remake (surface 19), file A: the
//! gates, the zero state, and the window contract.
//!
//! The surface is read-only and admin-only: an anonymous
//! caller is a 401, a buyer or seller JWT is a 403, and
//! an API key — even one minted by an admin — is a
//! blanket 403 on `/v1/admin/*`. On an empty platform the
//! response is a full set of honest zeros (never an
//! error, never a NaN-shaped payload), the daily series
//! is zero-filled to exactly the clamped window length,
//! and `window_start` / `window_end` are the daily
//! series' own first / last Dhaka dates. The `days`
//! clamp (absent = 30, 7..=90) is pinned at both ends.
//!
//! The small helpers are copied from the Wave 9 / admin
//! notifications tests on purpose, since integration test
//! files stay self-contained. The `call` helper is
//! instrumented (media-remake lesson): a non-JSON
//! response panics with the status and the raw body —
//! extractor rejections are plain text and must be
//! diagnosable, not a bare "response is JSON" failure.
//!
//! Gated on `DATABASE_URL`: the test skips cleanly when
//! no database is configured, so a plain local
//! `cargo test` still passes. CI provides a Postgres 16
//! service and sets `DATABASE_URL`.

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
        Some(json!({ "name": "analytics-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// GET the admin analytics for a URI as the admin; asserts 200.
async fn get_analytics(app: &Router, token: &str, uri: &str) -> Value {
    let (status, body) = call(app, Method::GET, uri, None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "admin analytics {uri}: {body}");
    body
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin analytics test");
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
        "adminanalytics-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminanalytics_gates_zero_state_and_window() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: an admin (login BEFORE the SQL promotion), a
    // plain buyer, and a seller with a store.
    let admin = login(&app, "01513111111").await;
    promote_admin(&pool, "+8801513111111").await;
    let buyer = login(&app, "01913111111").await;
    let seller = login(&app, "01713111111").await;
    create_store(&app, &seller, "ana-gates-store").await;

    // Gates: anonymous 401; buyer and seller 403; an
    // admin-minted API key is a blanket 403 on /v1/admin/*.
    let (status, body) = call(&app, Method::GET, "/v1/admin/analytics", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anon: {body}");
    for (label, token) in [("buyer", &buyer), ("seller", &seller)] {
        let (status, body) = call(
            &app,
            Method::GET,
            "/v1/admin/analytics",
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
        "/v1/admin/analytics",
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key refused: {body}");

    // Zero state: no orders exist, so every money and
    // volume figure is an honest zero — while the three
    // logins and the one store DO count as gross
    // registrations in the window.
    let analytics = get_analytics(&app, &admin, "/v1/admin/analytics").await;
    assert_eq!(analytics["days"], 30, "analytics: {analytics}");
    let totals = &analytics["totals"];
    assert_eq!(totals["gmv_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["commission_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["gift_card_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["loyalty_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["orders"], 0, "totals: {totals}");
    assert_eq!(totals["sub_orders"], 0, "totals: {totals}");
    assert_eq!(totals["new_users"], 3, "totals: {totals}");
    assert_eq!(totals["new_stores"], 1, "totals: {totals}");
    assert_eq!(totals["payouts"]["requested_count"], 0, "totals: {totals}");
    assert_eq!(totals["payouts"]["requested_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["payouts"]["approved_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["payouts"]["paid_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["payouts"]["rejected_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["charges_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["promotion_charges_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["subscription_charges_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["redemptions"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["cancelled_redemptions"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["cancelled_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["returned_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["net_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["community"]["total_follows"], 0, "totals: {totals}");
    assert_eq!(totals["community"]["new_follows"], 0, "totals: {totals}");
    assert_eq!(totals["community"]["muted_follows"], 0, "totals: {totals}");
    assert_eq!(totals["community"]["store_collections"], 0, "totals: {totals}");
    assert_eq!(
        analytics["status_breakdown"].as_array().map(Vec::len),
        Some(0),
        "analytics: {analytics}"
    );
    assert_eq!(
        analytics["top_stores"].as_array().map(Vec::len),
        Some(0),
        "analytics: {analytics}"
    );
    assert_eq!(
        analytics["courier_breakdown"].as_array().map(Vec::len),
        Some(0),
        "analytics: {analytics}"
    );

    // The daily series is zero-filled to the full window,
    // and the window dates are its own first / last days.
    let daily = analytics["daily"].as_array().expect("daily series");
    assert_eq!(daily.len(), 30, "daily length: {analytics}");
    assert!(
        daily.iter().all(|row| row["gmv_poisha"] == 0 && row["orders"] == 0),
        "daily all zero: {daily:?}"
    );
    assert_eq!(analytics["window_start"], daily[0]["date"], "analytics: {analytics}");
    assert_eq!(
        analytics["window_end"],
        daily[daily.len() - 1]["date"],
        "analytics: {analytics}"
    );

    // The clamp: below the floor the API answers 7 (never
    // an error, never an empty window); above the cap, 90.
    let week = get_analytics(&app, &admin, "/v1/admin/analytics?days=3").await;
    assert_eq!(week["days"], 7, "week: {week}");
    assert_eq!(week["daily"].as_array().expect("week daily").len(), 7);
    assert_eq!(week["window_start"], week["daily"][0]["date"], "week: {week}");
    let quarter = get_analytics(&app, &admin, "/v1/admin/analytics?days=500").await;
    assert_eq!(quarter["days"], 90, "quarter: {quarter}");
    assert_eq!(quarter["daily"].as_array().expect("quarter daily").len(), 90);
}
