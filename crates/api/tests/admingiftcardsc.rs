//! Admin gift cards remake, test C: the auth gates.
//! Anonymous callers get 401 on all five admin routes;
//! non-admins get 403 — including a disable posted WITHOUT
//! a body (the body extractor is optional precisely so the
//! admin guard, not a body parse, answers first); and an
//! API key gets the blanket 403 on every route — pinned
//! with an ADMIN-OWNED key, so the refusal can only come
//! from the API-key gate itself, never from require_admin
//! (a seller-owned key would 403 either way and could mask
//! a gate regression). Every refused call is also pinned
//! side-effect-free: the card stays active and untouched,
//! and no audit row exists.
//!
//! Gated on `DATABASE_URL`: skips cleanly without one.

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

/// Full dev-mode OTP login; returns (JWT, user id).
async fn login_with_id(app: &Router, phone: &str) -> (String, String) {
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
    let token = body["token"].as_str().expect("token issued").to_string();
    let user_id = body["user"]["id"]
        .as_str()
        .expect("user id")
        .to_string();
    (token, user_id)
}

/// Full dev-mode OTP login for a phone number; returns the JWT.
async fn login(app: &Router, phone: &str) -> String {
    login_with_id(app, phone).await.0
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin gift cards tests");
            return None;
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
    let state = AppState::new(Some(pool.clone()), "admingiftcardsc-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

/// POST a store for the token's user; returns the store id.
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

/// Create a read/write API key for the token's user;
/// returns the full key (shown once, Wave 37).
async fn create_key(app: &Router, jwt: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "gift-cards-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// Hit all five admin gift-card routes with one credential
/// (None = anonymous) and collect the five statuses in
/// route order: list, detail, disable, enable, adjust.
async fn probe_all(
    app: &Router,
    card_id: &str,
    credential: Option<&str>,
) -> Vec<StatusCode> {
    let mut statuses = Vec::new();
    let (status, _) = call(app, Method::GET, "/v1/admin/gift-cards", None, credential).await;
    statuses.push(status);
    let uri = format!("/v1/admin/gift-cards/{card_id}");
    let (status, _) = call(app, Method::GET, &uri, None, credential).await;
    statuses.push(status);
    let uri = format!("/v1/admin/gift-cards/{card_id}/disable");
    let (status, _) = call(
        app,
        Method::POST,
        &uri,
        Some(json!({ "reason": "probe" })),
        credential,
    )
    .await;
    statuses.push(status);
    let uri = format!("/v1/admin/gift-cards/{card_id}/enable");
    let (status, _) = call(app, Method::POST, &uri, None, credential).await;
    statuses.push(status);
    let uri = format!("/v1/admin/gift-cards/{card_id}/adjust");
    let (status, _) = call(
        app,
        Method::POST,
        &uri,
        Some(json!({ "delta_poisha": 100, "note": "probe" })),
        credential,
    )
    .await;
    statuses.push(status);
    statuses
}

#[tokio::test]
async fn admingiftcards_auth_gates() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    // Admin: login FIRST (creates the user row), then the
    // SQL promotion — the standing convention.
    let (admin, admin_id) = login_with_id(&app, "01744444444").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE id = $1")
        .bind(sqlx::types::Uuid::parse_str(&admin_id).expect("uuid"))
        .execute(&pool)
        .await
        .expect("promote admin");
    // The API key belongs to the ADMIN: only the blanket
    // API-key gate can refuse it on these routes.
    let admin_key = create_key(&app, &admin).await;

    create_store(&app, &seller, "agcc-store").await;
    let (status, issued) = call(
        &app,
        Method::POST,
        "/v1/seller/gift-cards",
        Some(json!({ "amount_poisha": 40_000 })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "issue: {issued}");
    let card_id = issued["cards"][0]["id"].as_str().expect("card id").to_string();

    // 1. Anonymous: 401 on every route.
    let statuses = probe_all(&app, &card_id, None).await;
    assert_eq!(statuses, vec![StatusCode::UNAUTHORIZED; 5], "anonymous");

    // 2. A non-admin JWT: 403 on every route.
    let statuses = probe_all(&app, &card_id, Some(&seller)).await;
    assert_eq!(statuses, vec![StatusCode::FORBIDDEN; 5], "non-admin");

    // 3. The guard order: a non-admin disable posted
    // WITHOUT a body still gets the 403 — the optional
    // body extractor must not turn it into a 400.
    let uri = format!("/v1/admin/gift-cards/{card_id}/disable");
    let (status, _) = call(&app, Method::POST, &uri, None, Some(&seller)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "non-admin bodiless disable");

    // 4. The admin-owned API key: the blanket 403 on every
    // route.
    let statuses = probe_all(&app, &card_id, Some(&admin_key)).await;
    assert_eq!(statuses, vec![StatusCode::FORBIDDEN; 5], "api key");

    // 5. No side effects from any refused call: the card
    // is still active with its full balance, its ledger
    // holds only the issue row, and no gift-card audit row
    // or notice exists.
    let uri = format!("/v1/admin/gift-cards/{card_id}");
    let (status, detail) = call(&app, Method::GET, &uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "admin detail after probes: {detail}");
    assert_eq!(detail["status"], "active");
    assert_eq!(detail["balance_poisha"], 40_000);
    assert_eq!(detail["ledger_total"], 1);
    let audit_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM admin_audit_log WHERE target_type = 'gift_card'",
    )
    .fetch_one(&pool)
    .await
    .expect("count gift-card audit rows");
    assert_eq!(audit_rows, 0, "refused calls write no audit rows");
    let notices: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM notifications WHERE kind LIKE 'gift_card_%' \
         AND kind <> 'gift_card_expiring'",
    )
    .fetch_one(&pool)
    .await
    .expect("count gift-card notices");
    assert_eq!(notices, 0, "refused calls enqueue no notices");
}
