//! Admin users remake, file A: the rebuilt list and detail
//! over a four-user platform (one admin, one seller with a
//! store, two plain buyers).
//!
//! Pins: the gates (a non-admin gets 403 on list, detail
//! AND the flag toggle; an API key gets the blanket 403 on
//! all three — admin reads are JWT-only), the masking rule
//! (the row carries `phone_masked` and NO `phone` key, and
//! the raw body contains neither the canonical nor the
//! local form of ANY fixture phone — the account phone is
//! the login credential and stays masked even in detail),
//! the envelope + whole-queue summary values against the
//! fixtures, and the detail composition (stores rollup with
//! the effective plan, zeroed activity/risk/loyalty blocks,
//! the API-key count block — counts only, never material).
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

/// Create a read API key for the token's user; returns the
/// full key (shown once, Wave 37).
async fn create_key(app: &Router, token: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "Users Test Key", "scopes": ["read"] })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    body["key"].as_str().expect("full key shown once").to_string()
}

/// GET the admin user list with a raw query string; returns the body.
async fn admin_list(app: &Router, admin: &str, qs: &str) -> Value {
    let uri = format!("/v1/admin/users?{qs}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list {qs}: {body}");
    body
}

/// GET one admin user detail; returns the body.
async fn admin_detail(app: &Router, admin: &str, user_id: &str) -> Value {
    let uri = format!("/v1/admin/users/{user_id}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin user detail: {body}");
    body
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

/// The row of one user in a list body, found by id.
fn row_of<'a>(list: &'a Value, user_id: &str) -> &'a Value {
    list["items"]
        .as_array()
        .expect("items array")
        .iter()
        .find(|item| item["id"] == user_id)
        .expect("user row present")
}

#[tokio::test]
async fn admin_users_gates_masking_summary_and_detail() {
    let Some(pool) = test_pool().await else {
        return;
    };
    truncate(&pool).await;
    let app = dev_app(&pool, "admin-users-secret");

    // Fixtures: one admin, one seller with a store, two
    // plain buyers (one of whom owns an API key).
    let admin = make_admin(&app, &pool, "01711111111", "+8801711111111").await;
    let seller = login(&app, "01722222222").await;
    let _store_id = create_store(&app, &seller, "users-alpha").await;
    let buyer = login(&app, "01644444444").await;
    let _buyer2 = login(&app, "01933333333").await;
    let api_key = create_key(&app, &buyer).await;

    let seller_id = me_id(&app, &seller).await;
    let buyer_id = me_id(&app, &buyer).await;

    // 1. Gates: a non-admin is 403 on list, detail and the
    // toggle; an API key is blanket-403 on all three (admin
    // surfaces are JWT-only, Wave 37).
    let (status, body) = call(&app, Method::GET, "/v1/admin/users", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer list: {body}");
    let uri = format!("/v1/admin/users/{seller_id}");
    let (status, body) = call(&app, Method::GET, &uri, None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer detail: {body}");
    let (status, body) = call(
        &app,
        Method::PATCH,
        &uri,
        Some(json!({ "is_admin": true })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer toggle: {body}");

    let (status, body) = call(&app, Method::GET, "/v1/admin/users", None, Some(&api_key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key list: {body}");
    let (status, body) = call(&app, Method::GET, &uri, None, Some(&api_key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key detail: {body}");
    let (status, body) = call(
        &app,
        Method::PATCH,
        &uri,
        Some(json!({ "is_admin": true })),
        Some(&api_key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key toggle: {body}");

    // 2. The list: envelope, summary, masking.
    let list = admin_list(&app, &admin, "").await;
    assert_eq!(list["total"], 4, "list total: {list}");
    assert_eq!(list["page"], 1);
    assert_eq!(list["limit"], 20);
    assert_eq!(list["items"].as_array().expect("items").len(), 4);
    let summary = &list["summary"];
    assert_eq!(summary["total_users"], 4, "summary: {summary}");
    assert_eq!(summary["admins"], 1);
    assert_eq!(summary["store_owners"], 1);
    assert_eq!(summary["new_today"], 4);
    assert_eq!(summary["new_last_7d"], 4);
    assert_eq!(summary["risk_requires_advance"], 0);

    // The raw body carries NEITHER phone form of ANY user.
    let raw = list.to_string();
    for phone in [
        "+8801711111111",
        "01711111111",
        "+8801722222222",
        "01722222222",
        "+8801644444444",
        "01644444444",
        "+8801933333333",
        "01933333333",
    ] {
        assert!(!raw.contains(phone), "list leaks phone {phone}: {raw}");
    }

    let seller_row = row_of(&list, &seller_id);
    assert_eq!(seller_row["phone_masked"], "017****222");
    assert!(seller_row.get("phone").is_none(), "no phone key: {seller_row}");
    assert_eq!(seller_row["role"], "seller");
    assert_eq!(seller_row["is_admin"], false);
    assert_eq!(seller_row["store_count"], 1);
    assert_eq!(seller_row["order_count"], 0);
    assert_eq!(seller_row["risk_level"], "low");
    assert_eq!(seller_row["requires_advance"], false);
    assert!(seller_row["name"].is_null(), "name unset: {seller_row}");

    // 3. The seller's detail: the rollup, still masked.
    let detail = admin_detail(&app, &admin, &seller_id).await;
    assert_eq!(detail["phone_masked"], "017****222");
    assert!(detail.get("phone").is_none(), "detail phone key: {detail}");
    let raw_detail = detail.to_string();
    assert!(
        !raw_detail.contains("+8801722222222") && !raw_detail.contains("01722222222"),
        "detail leaks the seller phone: {raw_detail}"
    );
    assert_eq!(detail["activity"]["orders_total"], 0);
    assert_eq!(detail["activity"]["orders_cancelled"], 0);
    assert_eq!(detail["activity"]["sub_orders"], 0);
    assert_eq!(detail["activity"]["spend_gmv_poisha"], 0);
    assert_eq!(detail["activity"]["delivered_spend_poisha"], 0);
    assert_eq!(detail["risk"]["total_orders"], 0);
    assert_eq!(detail["risk"]["risk_level"], "low");
    assert_eq!(detail["risk"]["requires_advance"], false);
    assert_eq!(detail["risk"]["return_rate_bps"], 0);
    assert_eq!(detail["loyalty"]["available_points"], 0);
    assert_eq!(detail["loyalty"]["lifetime_earned"], 0);
    assert_eq!(detail["loyalty"]["lifetime_redeemed"], 0);
    assert_eq!(detail["api_keys"]["total"], 0);
    assert_eq!(detail["notifications"]["total"], 0);
    assert_eq!(detail["notifications"]["unread"], 0);
    assert_eq!(detail["addresses"]["count"], 0);
    assert_eq!(detail["addresses"]["has_default"], false);
    assert_eq!(detail["engagement"]["wishlist_count"], 0);
    assert_eq!(detail["engagement"]["reviews_count"], 0);
    assert_eq!(detail["engagement"]["questions_count"], 0);
    assert_eq!(detail["engagement"]["unanswered_questions"], 0);
    let owned = detail["stores_owned"].as_array().expect("stores_owned");
    assert_eq!(owned.len(), 1, "owned stores: {detail}");
    assert_eq!(owned[0]["store_slug"], "users-alpha");
    assert_eq!(owned[0]["status"], "active");
    assert_eq!(owned[0]["tier"], "unverified");
    assert_eq!(owned[0]["verification_status"], "none");
    assert_eq!(owned[0]["plan"], "free");
    assert_eq!(detail["memberships"], json!([]));
    assert_eq!(detail["audit_entries"], json!([]));

    // 4. The buyer's detail: the API-key block counts the
    // key (metadata only), and nothing else exists yet.
    let buyer_detail = admin_detail(&app, &admin, &buyer_id).await;
    assert_eq!(buyer_detail["api_keys"]["total"], 1);
    assert_eq!(buyer_detail["api_keys"]["active"], 1);
    assert_eq!(buyer_detail["api_keys"]["expired"], 0);
    assert_eq!(buyer_detail["api_keys"]["revoked"], 0);
    assert!(buyer_detail["api_keys"]["last_used_at"].is_null());
    assert_eq!(buyer_detail["stores_owned"], json!([]));
    let raw_buyer = buyer_detail.to_string();
    assert!(
        !raw_buyer.contains(&api_key),
        "detail must never carry key material: {raw_buyer}"
    );

    // 5. An unknown user id 404s.
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/users/123e4567-e89b-42d3-a456-426614174000",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown detail: {body}");
}
