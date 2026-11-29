//! Admin categories remake, file A: the mutation canon.
//! Non-admin and API-key callers are refused (403); create
//! lands audited with the slug in the detail; a no-op PATCH
//! is a 409 that writes nothing (no audit row, no
//! `updated_at` movement); a slug rename's audit detail
//! records the old and new values; a create with a missing
//! slug fails as the standard JSON 400 (not a plain-text
//! extractor rejection); a duplicate slug is a 409; and
//! the Wave 56 seed's 53 nodes are intact at the end.
//!
//! The taxonomy seed (migration 0061) is shared reference
//! data: this file never truncates `categories` and every
//! category it creates carries the `acat-a-` slug prefix;
//! it deletes only its own nodes, at the end.
//!
//! Gated on `DATABASE_URL`: without it the test skips cleanly so a
//! plain local `cargo test` (no database) still passes. CI provides
//! a Postgres 16 service and sets `DATABASE_URL` for the rust job.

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

/// Login, THEN promote by SQL (login creates the user row;
/// promoting first would land on zero rows).
async fn login_admin(app: &Router, pool: &PgPool, phone: &str) -> String {
    let token = login(app, phone).await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(format!("+880{}", &phone[1..]))
        .execute(pool)
        .await
        .expect("promote admin");
    token
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` — the taxonomy seed is shared reference
/// data (see the module doc).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin categories tests");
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
         buyer_addresses, \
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
    let state = AppState::new(Some(pool.clone()), "admincategories-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

/// POST one category as admin; returns the admin view.
async fn create_category(app: &Router, admin: &str, body: Value) -> Value {
    let (status, created) = call(
        app,
        Method::POST,
        "/v1/admin/categories",
        Some(body),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create category: {created}");
    created
}

/// The audit rows for one action, newest first.
async fn audit_rows(app: &Router, admin: &str, action: &str) -> Vec<Value> {
    let (status, log) = call(
        app,
        Method::GET,
        &format!("/v1/admin/audit-log?action={action}"),
        None,
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "audit log {action}: {log}");
    log["items"].as_array().expect("audit items").clone()
}

/// Mint an API key for the token's user; returns the full key.
async fn create_api_key(app: &Router, token: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "Categories Test Key", "scopes": ["read"] })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    body["key"].as_str().expect("full key shown once").to_string()
}

/// The 53 slugs migration 0061 seeds.
const SEED_SLUGS: [&str; 53] = [
    "fashion", "electronics", "grocery", "home-living", "beauty-health",
    "baby-kids", "sports-fitness", "motors", "agriculture", "books-stationery",
    "others", "mens-fashion", "womens-fashion", "footwear",
    "watches-accessories", "mobile-phones", "mobile-accessories", "computers",
    "home-appliances", "audio", "rice-grains", "spices", "edible-oil",
    "snacks-drinks", "furniture", "kitchen", "bedding", "lighting", "skincare",
    "makeup", "personal-care", "baby-food", "diapers", "kids-fashion", "toys",
    "cricket", "football", "exercise-equipment", "motorcycles",
    "car-accessories", "bicycle", "seeds", "fertilizer", "farm-tools",
    "academic-books", "islamic-books", "office-supplies", "panjabi",
    "shirts-t-shirts", "saree", "salwar-kameez", "laptops",
    "computer-accessories",
];

#[tokio::test]
async fn admin_categories_mutation_canon() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let admin = login_admin(&app, &pool, "01711111111").await;
    let buyer = login(&app, "01722222222").await;

    // 1. A non-admin is refused on the mutations and the list.
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/categories",
        Some(json!({ "slug": "acat-a-nope", "name_en": "Nope" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "non-admin create");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/categories",
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "non-admin list");

    // 2. An API key is refused too (the /v1/admin/* blanket),
    //    even a key minted by the admin themself.
    let key = create_api_key(&app, &admin).await;
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/categories",
        Some(json!({ "slug": "acat-a-keyed", "name_en": "Keyed" })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key create");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/categories",
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key list");

    // 3. Create lands, audited with the slug in the detail.
    let root = create_category(
        &app,
        &admin,
        json!({ "slug": "acat-a-root", "name_en": "ACat A Root" }),
    )
    .await;
    let root_id = root["id"].as_str().expect("root id").to_string();
    let creates = audit_rows(&app, &admin, "category.create").await;
    let row = creates
        .iter()
        .find(|entry| entry["target_id"] == root_id)
        .expect("category.create audited");
    assert_eq!(row["detail"]["slug"], "acat-a-root");

    // 4. A missing slug is the standard JSON 400 (the call
    //    helper itself panics on a non-JSON body, so reaching
    //    the assert proves the shape).
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories",
        Some(json!({ "name_en": "No Slug ACat" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing slug: {err}");

    // 5. A duplicate slug is a 409.
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories",
        Some(json!({ "slug": "acat-a-root", "name_en": "Duplicate" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "duplicate slug: {err}");

    // 6. A no-op PATCH is a 409 that writes nothing: no
    //    category.update audit row, no updated_at movement.
    let (status, before) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{root_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail before: {before}");
    let (status, err) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/categories/{root_id}"),
        Some(json!({ "name_en": "ACat A Root" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "no-op patch: {err}");
    let updates = audit_rows(&app, &admin, "category.update").await;
    assert!(
        updates.iter().all(|entry| entry["target_id"] != root_id),
        "a no-op patch writes no audit row: {updates:?}"
    );
    let (status, after) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{root_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after: {after}");
    assert_eq!(
        after["updated_at"], before["updated_at"],
        "a no-op patch does not move updated_at"
    );

    // 7. A slug rename succeeds and its audit detail records
    //    both values (the slug is the public URL — the log
    //    must be able to reconstruct the rename).
    let (status, renamed) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/categories/{root_id}"),
        Some(json!({ "slug": "acat-a-renamed" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "rename slug: {renamed}");
    assert_eq!(renamed["slug"], "acat-a-renamed");
    let updates = audit_rows(&app, &admin, "category.update").await;
    let row = updates
        .iter()
        .find(|entry| entry["target_id"] == root_id)
        .expect("category.update audited");
    assert_eq!(row["detail"]["slug_from"], "acat-a-root");
    assert_eq!(row["detail"]["slug_to"], "acat-a-renamed");
    let changed: Vec<String> = row["detail"]["changed_keys"]
        .as_array()
        .expect("changed keys")
        .iter()
        .map(|key| key.as_str().expect("key").to_string())
        .collect();
    assert_eq!(changed, ["slug".to_string()], "changed keys: {changed:?}");

    // 8. Renaming onto an existing slug is a 409.
    let other = create_category(
        &app,
        &admin,
        json!({ "slug": "acat-a-other", "name_en": "ACat A Other" }),
    )
    .await;
    let other_id = other["id"].as_str().expect("other id").to_string();
    let (status, err) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/categories/{other_id}"),
        Some(json!({ "slug": "acat-a-renamed" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "rename collision: {err}");

    // 9. The seed's 53 nodes are all still there.
    let seed_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM categories WHERE slug = ANY($1)")
            .bind(SEED_SLUGS.iter().map(|slug| slug.to_string()).collect::<Vec<_>>())
            .fetch_one(&pool)
            .await
            .expect("count seed categories");
    assert_eq!(seed_count, 53, "the seed survives the remake's tests");

    // Cleanup: only this file's own nodes.
    for id in [other_id, root_id] {
        let (status, body) = call(
            &app,
            Method::DELETE,
            &format!("/v1/admin/categories/{id}"),
            None,
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "cleanup delete {id}: {body}");
    }
}
