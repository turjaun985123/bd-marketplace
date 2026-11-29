//! Admin categories remake, file B: guard parity. Every
//! write path that can express a tree violation refuses it
//! with a 400 and leaves the tree unchanged: depth-4 via
//! CREATE, a cycle and a depth overflow via UPDATE
//! (reparent), a depth overflow via MERGE (a height-3
//! source into a depth-2 target), a cycle and a depth-4
//! chain via IMPORT, a bad slug via IMPORT, and a
//! duplicated id via REORDER.
//!
//! The taxonomy seed (migration 0061) is shared reference
//! data: this file never truncates `categories` and every
//! category it creates carries the `acat-b-` slug prefix;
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

/// Find a category's admin view by slug in the admin list.
async fn admin_category(app: &Router, admin: &str, slug: &str) -> Option<Value> {
    let (status, list) = call(app, Method::GET, "/v1/admin/categories", None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list: {list}");
    list["items"]
        .as_array()
        .expect("admin items")
        .iter()
        .find(|item| item["slug"] == slug)
        .cloned()
}

/// Create one category and return its id.
async fn create_id(app: &Router, admin: &str, slug: &str, parent_id: Option<&str>) -> String {
    let mut body = json!({ "slug": slug, "name_en": format!("ACat {slug}") });
    if let Some(parent) = parent_id {
        body["parent_id"] = json!(parent);
    }
    create_category(app, admin, body)
        .await["id"]
        .as_str()
        .expect("category id")
        .to_string()
}

/// DELETE one of this file's own categories; asserts success.
async fn delete_own(app: &Router, admin: &str, id: &str) {
    let (status, body) = call(
        app,
        Method::DELETE,
        &format!("/v1/admin/categories/{id}"),
        None,
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "cleanup delete {id}: {body}");
}

#[tokio::test]
async fn admin_categories_guard_parity() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let admin = login_admin(&app, &pool, "01711111111").await;

    // A depth-3 chain: d1 (root) → d2 → d3.
    let d1 = create_id(&app, &admin, "acat-b-d1", None).await;
    let d2 = create_id(&app, &admin, "acat-b-d2", Some(&d1)).await;
    let d3 = create_id(&app, &admin, "acat-b-d3", Some(&d2)).await;

    // 1. Depth-4 via CREATE: a child under d3 is refused,
    //    and nothing is created.
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories",
        Some(json!({
            "slug": "acat-b-d4",
            "name_en": "ACat B D4",
            "parent_id": d3
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "create depth 4: {err}");
    assert!(admin_category(&app, &admin, "acat-b-d4").await.is_none());

    // 2. Cycle via UPDATE: reparenting d1 under its own
    //    descendant d3 is refused; d1 stays a root.
    let (status, err) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/categories/{d1}"),
        Some(json!({ "parent_id": d3 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "reparent cycle: {err}");
    let d1_after = admin_category(&app, &admin, "acat-b-d1")
        .await
        .expect("d1 survives");
    assert!(d1_after["parent_id"].is_null(), "d1 is still a root");

    // 3. Depth overflow via UPDATE: a height-2 subtree
    //    (y → y1) reparented under d2 (depth 2) would put
    //    y1 at depth 4.
    let y = create_id(&app, &admin, "acat-b-y", None).await;
    let y1 = create_id(&app, &admin, "acat-b-y1", Some(&y)).await;
    let (status, err) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/categories/{y}"),
        Some(json!({ "parent_id": d2 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "reparent depth: {err}");
    let y_after = admin_category(&app, &admin, "acat-b-y")
        .await
        .expect("y survives");
    assert!(y_after["parent_id"].is_null(), "y is still a root");

    // 4. Depth overflow via MERGE: a height-3 source chain
    //    (s → s1 → s2) merged into d2 (depth 2) would put
    //    s2 at depth 4. The source survives untouched.
    let s = create_id(&app, &admin, "acat-b-s", None).await;
    let s1 = create_id(&app, &admin, "acat-b-s1", Some(&s)).await;
    let s2 = create_id(&app, &admin, "acat-b-s2", Some(&s1)).await;
    let (status, err) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/categories/{s}/merge"),
        Some(json!({ "target_id": d2 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "merge depth: {err}");
    assert!(admin_category(&app, &admin, "acat-b-s").await.is_some());
    assert!(admin_category(&app, &admin, "acat-b-s2").await.is_some());

    // 5. Cycle via IMPORT: two new nodes naming each other
    //    as parent abort the whole import.
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories/import",
        Some(json!({
            "categories": [
                { "slug": "acat-b-cyc1", "name_en": "Cyc 1", "parent_slug": "acat-b-cyc2" },
                { "slug": "acat-b-cyc2", "name_en": "Cyc 2", "parent_slug": "acat-b-cyc1" }
            ]
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "import cycle: {err}");
    assert!(admin_category(&app, &admin, "acat-b-cyc1").await.is_none());
    assert!(admin_category(&app, &admin, "acat-b-cyc2").await.is_none());

    // 6. Depth-4 via IMPORT: a four-node chain in one
    //    document aborts whole; none of it lands.
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories/import",
        Some(json!({
            "categories": [
                { "slug": "acat-b-i1", "name_en": "I1" },
                { "slug": "acat-b-i2", "name_en": "I2", "parent_slug": "acat-b-i1" },
                { "slug": "acat-b-i3", "name_en": "I3", "parent_slug": "acat-b-i2" },
                { "slug": "acat-b-i4", "name_en": "I4", "parent_slug": "acat-b-i3" }
            ]
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "import depth: {err}");
    for slug in ["acat-b-i1", "acat-b-i2", "acat-b-i3", "acat-b-i4"] {
        assert!(
            admin_category(&app, &admin, slug).await.is_none(),
            "{slug} was not imported"
        );
    }

    // 7. A malformed slug via IMPORT is a 400.
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories/import",
        Some(json!({
            "categories": [{ "slug": "Bad Slug!", "name_en": "Bad" }]
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "import bad slug: {err}");

    // 8a. A grammar-invalid parent_slug via IMPORT is a
    //     400 that names the parent slug as malformed (the
    //     pre-remake code let it fall through to the
    //     merged-tree lookup and misreported it as an
    //     "unknown parent slug").
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories/import",
        Some(json!({
            "categories": [
                { "slug": "acat-b-kid-x", "name_en": "Kid X", "parent_slug": "Bad Parent!" }
            ]
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "import bad parent: {err}");
    assert!(
        err["error"]
            .as_str()
            .expect("error message")
            .contains("Bad Parent!"),
        "the malformed parent slug is named: {err}"
    );
    assert!(admin_category(&app, &admin, "acat-b-kid-x").await.is_none());

    // 8b. An import row missing its English name, and a
    //     document missing the categories array entirely,
    //     are the standard JSON 400s (the call helper
    //     panics on a non-JSON body, so reaching the
    //     asserts proves the shape).
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories/import",
        Some(json!({ "categories": [{ "slug": "acat-b-noname" }] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "import missing name: {err}");
    assert!(admin_category(&app, &admin, "acat-b-noname").await.is_none());
    let (status, err) = call(
        &app,
        Method::POST,
        "/v1/admin/categories/import",
        Some(json!({})),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "import missing array: {err}");

    // 8. A duplicated id via REORDER is a 400 (the
    //    pre-remake write applied it twice and inflated
    //    the audited count).
    let (status, err) = call(
        &app,
        Method::PUT,
        "/v1/admin/categories/reorder",
        Some(json!({
            "items": [
                { "id": d1, "sort_order": 1 },
                { "id": d1, "sort_order": 2 }
            ]
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "reorder duplicate: {err}");

    // Cleanup: this file's own nodes, leaves first.
    for id in [d3, d2, s2, s1, s, y1, y, d1] {
        delete_own(&app, &admin, &id).await;
    }
}
