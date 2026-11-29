//! Admin content remake integration test (a): the
//! gates. Before the remake the admin content surface
//! was four routes (two lists, two status writes) with
//! NO detail read and NO takedown at all — moderation
//! was sight-unseen. This file pins who may touch the
//! rebuilt surface: anonymous callers get 401, a
//! logged-in non-admin (the seller who OWNS the
//! content included) gets 403 on every admin content
//! route — list, detail, takedown, restore, and the
//! legacy status lane — and an API key gets the
//! blanket 403 the whole `/v1/admin/*` tree carries,
//! with the refused calls writing nothing: no flag,
//! no audit row, no notification.
//!
//! Gated on `DATABASE_URL`: without it the test skips
//! cleanly so a plain local `cargo test` (no database)
//! still passes. CI provides a Postgres 16 service and
//! sets `DATABASE_URL` for the rust job.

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
        Some(json!({ "name": "content-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin content tests");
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
    let state = AppState::new(Some(pool.clone()), "admincontent-test-secret".to_string(), true)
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

/// Promote a user to admin by SQL (the platform's only
/// promotion path) — AFTER their first login created
/// the row.
async fn promote_admin(pool: &PgPool, phone: &str) {
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(phone)
        .execute(pool)
        .await
        .expect("admin promotion lands");
}

#[tokio::test]
async fn admincontent_gates() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01738111111").await;
    create_store(&app, &seller, "ac-gate").await;
    let (status, post) = call(
        &app,
        Method::POST,
        "/v1/seller/store/posts",
        Some(json!({
            "slug": "gate-post",
            "title": "গেট পোস্ট",
            "body": "গেটের লেখা।",
            "status": "published"
        })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "post: {post}");
    let post_id = post["id"].as_str().expect("post id").to_string();
    let (status, page) = call(
        &app,
        Method::POST,
        "/v1/seller/store/pages",
        Some(json!({
            "slug": "gate-page",
            "title": "গেট পেজ",
            "body": "পেজের লেখা।"
        })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "page: {page}");
    let page_id = page["id"].as_str().expect("page id").to_string();

    // 1. Anonymous: every admin content route is 401.
    for uri in [
        "/v1/admin/content/posts".to_string(),
        "/v1/admin/content/pages".to_string(),
        format!("/v1/admin/content/posts/{post_id}"),
        format!("/v1/admin/content/pages/{page_id}"),
    ] {
        let (status, _) = call(&app, Method::GET, &uri, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous GET {uri}");
    }
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/posts/{post_id}/takedown"),
        Some(json!({ "note": "কারণ" })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous takedown");

    // 2. The owning seller (logged in, not an admin):
    // 403 on list, detail, takedown, restore and the
    // legacy status lane, for posts AND pages.
    for uri in [
        "/v1/admin/content/posts".to_string(),
        "/v1/admin/content/pages".to_string(),
        format!("/v1/admin/content/posts/{post_id}"),
        format!("/v1/admin/content/pages/{page_id}"),
    ] {
        let (status, _) = call(&app, Method::GET, &uri, None, Some(&seller)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "seller GET {uri}");
    }
    for uri in [
        format!("/v1/admin/content/posts/{post_id}/takedown"),
        format!("/v1/admin/content/posts/{post_id}/restore"),
        format!("/v1/admin/content/pages/{page_id}/takedown"),
        format!("/v1/admin/content/pages/{page_id}/restore"),
        format!("/v1/admin/content/posts/{post_id}/status"),
        format!("/v1/admin/content/pages/{page_id}/status"),
    ] {
        let (status, _) = call(
            &app,
            Method::POST,
            &uri,
            Some(json!({ "note": "কারণ", "status": "archived" })),
            Some(&seller),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "seller POST {uri}");
    }

    // 3. An unrelated logged-in buyer is equally refused.
    let buyer = login(&app, "01738333333").await;
    let (status, _) = call(&app, Method::GET, "/v1/admin/content/posts", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer list");
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/pages/{page_id}/takedown"),
        Some(json!({ "note": "কারণ" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer takedown");

    // 4. The API-key blanket: a key minted by a REAL
    // admin still gets 403 on every admin content
    // route (keys are seller tooling; the admin tree
    // is JWT-admin only).
    let admin = login(&app, "01738222222").await;
    promote_admin(&pool, "+8801738222222").await;
    let key = create_key(&app, &admin).await;
    for uri in [
        "/v1/admin/content/posts".to_string(),
        format!("/v1/admin/content/posts/{post_id}"),
    ] {
        let (status, _) = call(&app, Method::GET, &uri, None, Some(&key)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "api key GET {uri}");
    }
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/posts/{post_id}/takedown"),
        Some(json!({ "note": "কারণ" })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key takedown");

    // 5. The refused calls wrote nothing: no flag on
    // either row, no audit rows, no notifications —
    // and the post is still publicly live.
    let flagged: i64 = sqlx::query_scalar(
        "SELECT (SELECT COUNT(*) FROM store_posts WHERE admin_hidden_at IS NOT NULL) \
              + (SELECT COUNT(*) FROM store_pages WHERE admin_hidden_at IS NOT NULL)",
    )
    .fetch_one(&pool)
    .await
    .expect("count flagged rows");
    assert_eq!(flagged, 0, "refused calls set no flag");
    let audit_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM admin_audit_log")
        .fetch_one(&pool)
        .await
        .expect("count audit rows");
    assert_eq!(audit_rows, 0, "refused calls wrote no audit rows");
    let notices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notifications")
        .fetch_one(&pool)
        .await
        .expect("count notifications");
    assert_eq!(notices, 0, "refused calls sent no notifications");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-gate/posts/gate-post", None, None).await;
    assert_eq!(status, StatusCode::OK, "the post is untouched and public");
}
