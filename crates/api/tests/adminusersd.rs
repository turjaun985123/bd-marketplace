//! Admin users remake, file D: the admin-flag toggle after
//! the HI-81 fix — the platform's most privileged write,
//! now transactional and audited.
//!
//! Pins: a promote and a demote each write EXACTLY ONE audit
//! row (`user.set_admin` / `user.unset_admin`, target
//! `user`, detail `{is_admin}`) attributed to the acting
//! admin; a no-op toggle is a 409 and writes NOTHING; an
//! unknown target is a 404 and writes nothing; the
//! self-toggle is the pinned 400 with its exact message; a
//! non-admin is 403; the target's detail shows the flag
//! history in `audit_entries` (newest first, acting admin
//! masked); and the two-admin sequence — one admin demotes
//! the other, the demoted admin's next toggle is a 403 (the
//! under-lock caller re-check), leaving exactly one admin
//! standing, whose own self-toggle is still the 400.
//!
//! The small helpers are copied from the Wave 9 / admin
//! returns tests on purpose. Gated on `DATABASE_URL`.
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

/// Login, then promote to admin by SQL (the only way) —
/// promotion always AFTER login, matched on the canonical
/// +880 phone form stored on the user row.
async fn make_admin(
    app: &Router,
    pool: &PgPool,
    phone_local: &str,
    phone_canonical: &str,
) -> String {
    let token = login(app, phone_local).await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(phone_canonical)
        .execute(pool)
        .await
        .expect("promote admin");
    token
}

/// The caller's own user id, via /v1/auth/me.
async fn me_id(app: &Router, token: &str) -> String {
    let (status, body) = call(app, Method::GET, "/v1/auth/me", None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
    body["id"].as_str().expect("user id").to_string()
}

/// PATCH one user's admin flag; returns (status, body).
async fn set_flag(
    app: &Router,
    token: &str,
    user_id: &str,
    is_admin: bool,
) -> (StatusCode, Value) {
    let uri = format!("/v1/admin/users/{user_id}");
    call(
        app,
        Method::PATCH,
        &uri,
        Some(json!({ "is_admin": is_admin })),
        Some(token),
    )
    .await
}

/// GET one admin user detail; returns the body.
async fn admin_detail(app: &Router, admin: &str, user_id: &str) -> Value {
    let uri = format!("/v1/admin/users/{user_id}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin user detail: {body}");
    body
}

/// How many audit rows exist for one action on one target.
async fn audit_count(pool: &PgPool, action: &str, target_id: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE action = $1 AND target_type = 'user' AND target_id = $2",
    )
    .bind(action)
    .bind(target_id)
    .fetch_one(pool)
    .await
    .expect("count audit rows")
}

/// Clean slate so the test is re-runnable against the same
/// database (the admin returns superset list — it MUST
/// include `otp_request_log`: the Wave 28 OTP throttle
/// counts from that table across the shared test DB).
async fn truncate(pool: &PgPool) {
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
    .execute(pool)
    .await
    .expect("truncate tables");
}

/// Connect + migrate, or `None` when DATABASE_URL is unset
/// (a plain local run still passes; CI provides Postgres).
async fn test_pool() -> Option<PgPool> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin users test");
            return None;
        }
    };
    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");
    Some(pool)
}

/// The dev app: SMS dev mode (OTP login) and courier dev
/// mode on, NO payments config.
fn dev_app(pool: &PgPool, secret: &str) -> Router {
    let state = AppState::new(Some(pool.clone()), secret.to_string(), true)
        .with_couriers_config(CouriersConfig {
            dev_mode: true,
            ..CouriersConfig::default()
        });
    build_app(state)
}

#[tokio::test]
async fn admin_users_flag_toggle_is_transactional_and_audited() {
    let Some(pool) = test_pool().await else {
        return;
    };
    truncate(&pool).await;
    let app = dev_app(&pool, "admin-users-d-secret");

    // Fixtures: two SQL-promoted admins, two plain users.
    let admin = make_admin(&app, &pool, "01711111111", "+8801711111111").await;
    let admin2 = make_admin(&app, &pool, "01855555555", "+8801855555555").await;
    let plain = login(&app, "01644444444").await;
    let plain2 = login(&app, "01933333333").await;
    let admin_id = me_id(&app, &admin).await;
    let admin2_id = me_id(&app, &admin2).await;
    let plain_id = me_id(&app, &plain).await;

    // 1. Promote: 200, the flag flips, and exactly one audit
    // row appears — right action, right target, the acting
    // admin attributed, the detail carrying the new value.
    let (status, body) = set_flag(&app, &admin, &plain_id, true).await;
    assert_eq!(status, StatusCode::OK, "promote: {body}");
    assert_eq!(body["is_admin"], true);
    assert_eq!(audit_count(&pool, "user.set_admin", &plain_id).await, 1);
    let (actor, detail_text): (String, String) = sqlx::query_as(
        "SELECT admin_user_id::text, detail::text FROM admin_audit_log \
         WHERE action = 'user.set_admin' AND target_id = $1",
    )
    .bind(&plain_id)
    .fetch_one(&pool)
    .await
    .expect("read set_admin audit row");
    assert_eq!(actor, admin_id, "audit actor is the acting admin");
    assert!(
        detail_text.contains("\"is_admin\": true"),
        "audit detail: {detail_text}"
    );

    // The promoted user's very next admin call succeeds
    // (require_admin re-reads the row per request).
    let (status, body) = call(&app, Method::GET, "/v1/admin/users", None, Some(&plain)).await;
    assert_eq!(status, StatusCode::OK, "promoted user reaches admin: {body}");

    // 2. A no-op toggle is a 409 and writes NOTHING.
    let (status, body) = set_flag(&app, &admin, &plain_id, true).await;
    assert_eq!(status, StatusCode::CONFLICT, "re-promote: {body}");
    assert_eq!(audit_count(&pool, "user.set_admin", &plain_id).await, 1);

    // 3. Demote: 200, one unset row; a second demote is the
    // same 409 with nothing written.
    let (status, body) = set_flag(&app, &admin, &plain_id, false).await;
    assert_eq!(status, StatusCode::OK, "demote: {body}");
    assert_eq!(body["is_admin"], false);
    assert_eq!(audit_count(&pool, "user.unset_admin", &plain_id).await, 1);
    let (status, body) = set_flag(&app, &admin, &plain_id, false).await;
    assert_eq!(status, StatusCode::CONFLICT, "re-demote: {body}");
    assert_eq!(audit_count(&pool, "user.unset_admin", &plain_id).await, 1);

    // 4. An unknown target 404s and writes nothing.
    let (status, body) = set_flag(
        &app,
        &admin,
        "123e4567-e89b-42d3-a456-426614174000",
        true,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown target: {body}");
    assert_eq!(
        audit_count(&pool, "user.set_admin", "123e4567-e89b-42d3-a456-426614174000").await,
        0
    );

    // 5. The self-toggle is the pinned 400 with its exact
    // message (wave10's pin, unchanged).
    let (status, body) = set_flag(&app, &admin, &admin_id, false).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "self-demote: {body}");
    assert!(
        body["error"]
            .as_str()
            .expect("error message")
            .contains("your own admin flag"),
        "self-demote message: {body}"
    );

    // 6. A non-admin cannot toggle at all.
    let (status, body) = set_flag(&app, &plain2, &plain_id, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "plain toggle: {body}");

    // 7. The target's detail shows the flag history: both
    // entries, newest first, the acting admin MASKED.
    let detail = admin_detail(&app, &admin, &plain_id).await;
    let entries = detail["audit_entries"].as_array().expect("audit entries");
    assert_eq!(entries.len(), 2, "flag history: {detail}");
    assert_eq!(entries[0]["action"], "user.unset_admin");
    assert_eq!(entries[1]["action"], "user.set_admin");
    assert_eq!(entries[0]["admin_phone_masked"], "017****111");
    assert_eq!(entries[0]["detail"]["is_admin"], false);
    assert_eq!(entries[1]["detail"]["is_admin"], true);
    let raw = detail.to_string();
    assert!(
        !raw.contains("+8801711111111") && !raw.contains("01711111111"),
        "detail leaks the acting admin's phone: {raw}"
    );

    // 8. The two-admin sequence: admin2 demotes admin (200 —
    // admin2 remains), the demoted admin's next toggle is a
    // 403, and the last admin standing still cannot demote
    // themself. The platform can never be left admin-less
    // through this API.
    let (status, body) = set_flag(&app, &admin2, &admin_id, false).await;
    assert_eq!(status, StatusCode::OK, "admin2 demotes admin: {body}");
    assert_eq!(audit_count(&pool, "user.unset_admin", &admin_id).await, 1);
    let (status, body) = set_flag(&app, &admin, &plain_id, true).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "demoted admin toggle: {body}");
    let (status, body) = set_flag(&app, &admin2, &admin2_id, false).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "last admin self: {body}");
    let admins_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE is_admin")
        .fetch_one(&pool)
        .await
        .expect("count admins");
    assert_eq!(admins_left, 1, "exactly one admin remains");
}
