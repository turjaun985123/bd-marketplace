//! Admin categories remake, file D: the reads. The flat
//! list carries a whole-taxonomy summary that always
//! agrees with itself (active + inactive = total, total =
//! the unfiltered item count), fail-closed filters (`q`,
//! `status`, `featured` — malformed values are 400s, never
//! silently ignored), the detail carries the node's path
//! and audit history, and the drill-in paginates the
//! subtree's products with a validated status filter.
//!
//! The taxonomy seed (migration 0061) is shared reference
//! data: this file never truncates `categories` and every
//! category it creates carries the `acat-d-` slug prefix;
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

/// GET the admin category list with a raw query string.
async fn admin_list(app: &Router, admin: &str, qs: &str) -> (StatusCode, Value) {
    let uri = if qs.is_empty() {
        "/v1/admin/categories".to_string()
    } else {
        format!("/v1/admin/categories?{qs}")
    };
    call(app, Method::GET, &uri, None, Some(admin)).await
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

#[tokio::test]
async fn admin_categories_reads_canon() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let admin = login_admin(&app, &pool, "01711111111").await;
    let buyer = login(&app, "01722222222").await;

    let root = create_category(
        &app,
        &admin,
        json!({ "slug": "acat-d-root", "name_en": "ACat D Root" }),
    )
    .await;
    let root_id = root["id"].as_str().expect("root id").to_string();
    let kid = create_category(
        &app,
        &admin,
        json!({
            "slug": "acat-d-kid",
            "name_en": "ACat D Kid",
            "parent_id": root_id
        }),
    )
    .await;
    let kid_id = kid["id"].as_str().expect("kid id").to_string();
    let inactive = create_category(
        &app,
        &admin,
        json!({ "slug": "acat-d-inactive", "name_en": "ACat D Inactive", "is_active": false }),
    )
    .await;
    let inactive_id = inactive["id"].as_str().expect("inactive id").to_string();
    let featured = create_category(
        &app,
        &admin,
        json!({ "slug": "acat-d-feat", "name_en": "ACat D Feat", "is_featured": true }),
    )
    .await;
    let featured_id = featured["id"].as_str().expect("featured id").to_string();

    // 1. The unfiltered list's summary agrees with itself
    //    and with the items it rides on.
    let (status, list) = admin_list(&app, &admin, "").await;
    assert_eq!(status, StatusCode::OK, "list: {list}");
    let summary = &list["summary"];
    assert_eq!(summary["total"], list["total"], "summary total = list total");
    assert_eq!(
        summary["total"].as_i64().expect("total"),
        list["items"].as_array().expect("items").len() as i64,
        "the unfiltered list is whole"
    );
    assert_eq!(
        summary["active"].as_i64().expect("active")
            + summary["inactive"].as_i64().expect("inactive"),
        summary["total"].as_i64().expect("total"),
        "active + inactive = total"
    );
    assert!(
        summary["roots"].as_i64().expect("roots") >= 14,
        "11 seed roots + this file's 3: {summary}"
    );
    assert!(
        summary["max_depth"].as_i64().expect("max depth") >= 3,
        "the seed reaches depth 3: {summary}"
    );

    // 2. Search narrows to this file's nodes only.
    let (status, list) = admin_list(&app, &admin, "q=acat-d-").await;
    assert_eq!(status, StatusCode::OK, "search list: {list}");
    assert_eq!(list["total"], 4, "four acat-d- nodes: {list}");
    assert!(
        list["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["slug"].as_str().expect("slug").starts_with("acat-d-")),
        "every hit carries the prefix"
    );
    // …while the summary still describes the whole taxonomy.
    assert!(
        list["summary"]["total"].as_i64().expect("summary total") > 4,
        "summary is never filter-shaped: {list}"
    );

    // 3. Status and featured filters; malformed values are
    //    fail-closed 400s, never silently ignored.
    let (status, list) = admin_list(&app, &admin, "status=inactive").await;
    assert_eq!(status, StatusCode::OK, "inactive list: {list}");
    assert!(
        list["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["is_active"] == false),
        "every hit is inactive"
    );
    assert!(
        list["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["id"] == inactive_id),
        "the inactive node is listed"
    );
    let (status, err) = admin_list(&app, &admin, "status=bogus").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus status: {err}");
    let (status, list) = admin_list(&app, &admin, "featured=true").await;
    assert_eq!(status, StatusCode::OK, "featured list: {list}");
    assert!(
        list["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["is_featured"] == true),
        "every hit is featured"
    );
    assert!(
        list["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["id"] == featured_id),
        "the featured node is listed"
    );
    let (status, err) = admin_list(&app, &admin, "featured=maybe").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus featured: {err}");

    // 4. The detail carries the path and the audit history.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{kid_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail: {detail}");
    let path_names: Vec<String> = detail["path"]
        .as_array()
        .expect("path")
        .iter()
        .map(|entry| entry["name_en"].as_str().expect("name").to_string())
        .collect();
    assert_eq!(
        path_names,
        ["ACat D Root".to_string(), "ACat D Kid".to_string()],
        "path is root-first: {path_names:?}"
    );
    assert!(
        detail["audit_entries"]
            .as_array()
            .expect("audit entries")
            .iter()
            .any(|entry| entry["action"] == "category.create"),
        "the create is in the detail's history: {detail}"
    );
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/categories/00000000-0000-0000-0000-000000000000",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown detail 404s");

    // 5. The drill-in: subtree products, a validated status
    //    filter, and the admin guard.
    let seller = login(&app, "01733333333").await;
    let store = create_store(&app, &seller, "acat-d-store").await;
    let store_id = store["id"].as_str().expect("store id").to_string();
    let mut product_ids: Vec<String> = Vec::new();
    for (title, extra) in [
        ("ACat D One", json!({ "category_id": root_id })),
        ("ACat D Two", json!({ "category_id": kid_id })),
        (
            "ACat D Draft",
            json!({ "category_id": root_id, "status": "draft" }),
        ),
    ] {
        let product = create_product(&app, &seller, &store_id, title, extra).await;
        product_ids.push(product["id"].as_str().expect("product id").to_string());
    }
    let (status, drill) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{root_id}/products"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "drill: {drill}");
    assert_eq!(drill["total"], 3, "the subtree holds all three: {drill}");
    let (status, drill) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{root_id}/products?status=draft"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "drill draft: {drill}");
    assert_eq!(drill["total"], 1);
    assert_eq!(drill["items"][0]["status"], "draft");
    let (status, err) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{root_id}/products?status=bogus"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "drill bogus status: {err}");
    let (status, err) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{root_id}/products?page=abc"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "drill non-numeric page is a JSON 400: {err}"
    );
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/categories/{root_id}/products"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "non-admin drill refused");

    // Cleanup: this file's products, then its nodes
    // (leaves first).
    sqlx::query("DELETE FROM products WHERE id = ANY($1::uuid[])")
        .bind(product_ids)
        .execute(&pool)
        .await
        .expect("cleanup products");
    for id in [kid_id, root_id, inactive_id, featured_id] {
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
