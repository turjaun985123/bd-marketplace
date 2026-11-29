//! Admin categories remake, file C: merge semantics and
//! the delete guard. A merge re-points the source's
//! products (a synced label re-syncs to the target's name;
//! a hand-typed label on a linked product is left exactly
//! as typed), re-roots the source's children, deletes the
//! source, and its audit detail names BOTH slugs. Unknown
//! merge endpoints are 404s (the remake's load-before-
//! validate order). Delete refuses (409) while children
//! or products are attached, succeeds on a leaf, and a
//! second delete of the same node is a 404.
//!
//! The taxonomy seed (migration 0061) is shared reference
//! data: this file never truncates `categories` and every
//! category it creates carries the `acat-c-` slug prefix;
//! it removes only its own nodes and products, at the end.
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

/// POST one product with extra fields merged in; returns the view.
async fn create_product(
    app: &Router,
    token: &str,
    store_id: &str,
    title: &str,
    extra: Value,
) -> Value {
    let mut body = json!({
        "store_id": store_id,
        "title": title,
        "price_poisha": 10_000,
        "stock": 5,
        "status": "active"
    });
    if let (Some(target), Some(source)) = (body.as_object_mut(), extra.as_object()) {
        for (key, value) in source {
            target.insert(key.clone(), value.clone());
        }
    }
    let (status, created) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(body),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create product {title}: {created}");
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

#[tokio::test]
async fn admin_categories_merge_and_delete() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let admin = login_admin(&app, &pool, "01711111111").await;
    let seller = login(&app, "01733333333").await;
    let store = create_store(&app, &seller, "acat-c-store").await;
    let store_id = store["id"].as_str().expect("store id").to_string();

    let source = create_category(
        &app,
        &admin,
        json!({ "slug": "acat-c-src", "name_en": "ACat C Src" }),
    )
    .await;
    let source_id = source["id"].as_str().expect("source id").to_string();
    let kid = create_category(
        &app,
        &admin,
        json!({
            "slug": "acat-c-src-kid",
            "name_en": "ACat C Src Kid",
            "parent_id": source_id
        }),
    )
    .await;
    let kid_id = kid["id"].as_str().expect("kid id").to_string();
    let target = create_category(
        &app,
        &admin,
        json!({ "slug": "acat-c-target", "name_en": "ACat C Target" }),
    )
    .await;
    let target_id = target["id"].as_str().expect("target id").to_string();

    // Two products linked to the source: one's label is the
    // synced node name; the other's is hand-typed after the
    // link (fixture UPDATE — the API never produces this
    // combination on a linked product, merge must respect it).
    let synced = create_product(
        &app,
        &seller,
        &store_id,
        "ACat C Synced",
        json!({ "category_id": source_id }),
    )
    .await;
    assert_eq!(synced["category"], "ACat C Src", "label synced at link");
    let synced_id = synced["id"].as_str().expect("synced id").to_string();
    let hand = create_product(
        &app,
        &seller,
        &store_id,
        "ACat C Hand",
        json!({ "category_id": source_id }),
    )
    .await;
    let hand_id = hand["id"].as_str().expect("hand id").to_string();
    sqlx::query("UPDATE products SET category = 'ACat Hand Label' WHERE id = $1::uuid")
        .bind(&hand_id)
        .execute(&pool)
        .await
        .expect("hand-type the label");

    // 1. Unknown merge endpoints are 404s, not 400s.
    let nil = "00000000-0000-0000-0000-000000000000";
    let (status, err) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/categories/{source_id}/merge"),
        Some(json!({ "target_id": nil })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "merge unknown target: {err}");
    let (status, err) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/categories/{nil}/merge"),
        Some(json!({ "target_id": target_id })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "merge unknown source: {err}");

    // 2. The merge: products and children move, the source
    //    goes, synced labels re-sync, hand labels stay.
    let (status, report) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/categories/{source_id}/merge"),
        Some(json!({ "target_id": target_id })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "merge: {report}");
    assert_eq!(report["products_moved"], 2);
    assert_eq!(report["children_moved"], 1);
    assert_eq!(report["target"]["slug"], "acat-c-target");

    let (status, after) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{synced_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "synced after: {after}");
    assert_eq!(after["category_id"], target_id);
    assert_eq!(after["category"], "ACat C Target", "synced label re-syncs");
    let (status, after) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{hand_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "hand after: {after}");
    assert_eq!(after["category_id"], target_id);
    assert_eq!(after["category"], "ACat Hand Label", "hand label untouched");

    let (status, kid_after) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{kid_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "kid after: {kid_after}");
    assert_eq!(kid_after["parent_id"], target_id, "child re-rooted");

    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{source_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "source is gone");

    // 3. The merge audit row names BOTH slugs.
    let merges = audit_rows(&app, &admin, "category.merge").await;
    let row = merges
        .iter()
        .find(|entry| entry["target_id"] == source_id)
        .expect("category.merge audited");
    assert_eq!(row["detail"]["source_slug"], "acat-c-src");
    assert_eq!(row["detail"]["target_slug"], "acat-c-target");
    assert_eq!(row["detail"]["products_moved"], 2);
    assert_eq!(row["detail"]["children_moved"], 1);

    // 4. Delete guards: the target now has a child and
    //    products — 409. The kid is a clean leaf — 200,
    //    audited with its slug; a repeat delete is a 404.
    let (status, err) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/categories/{target_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "delete guarded: {err}");
    let (status, body) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/categories/{kid_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete leaf: {body}");
    let deletes = audit_rows(&app, &admin, "category.delete").await;
    let row = deletes
        .iter()
        .find(|entry| entry["target_id"] == kid_id)
        .expect("category.delete audited");
    assert_eq!(row["detail"]["slug"], "acat-c-src-kid");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/categories/{kid_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "second delete 404s");

    // Cleanup: remove this file's products (they guard the
    // target's delete), then the target itself.
    sqlx::query("DELETE FROM products WHERE id = ANY($1::uuid[])")
        .bind(vec![synced_id, hand_id])
        .execute(&pool)
        .await
        .expect("cleanup products");
    let (status, body) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/categories/{target_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "cleanup target: {body}");
}
