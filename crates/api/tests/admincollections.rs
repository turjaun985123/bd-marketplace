//! Admin collections remake, file A: the gates (anonymous
//! 401, buyer/seller 403, an admin-owned API key 403 on the
//! whole /v1/admin/* surface), the rebuilt list (envelope +
//! whole-queue summary), the membership counts (true
//! membership beside the publicly visible count), the
//! fail-closed status filter, escaped search, the
//! domain-validated sorts, and the detail composition
//! (complete membership with per-member visibility flags,
//! raw view counts, audit history).
//!
//! Gated on `DATABASE_URL`: skips (passes) when unset/empty,
//! so a plain local `cargo test` (no database) still
//! passes. CI provides a Postgres 16 service and sets
//! `DATABASE_URL` for the rust job.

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
        Some(json!({ "name": "collections-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// Create one store as the seller; returns the store id.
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

/// Create one product with the given status; returns the id.
async fn create_product(
    app: &Router,
    token: &str,
    store_id: &str,
    title: &str,
    status: &str,
) -> String {
    let (status_code, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": 50_000,
            "stock": 5,
            "status": status
        })),
        Some(token),
    )
    .await;
    assert_eq!(status_code, StatusCode::CREATED, "create product {title}: {body}");
    body["id"].as_str().expect("product id").to_string()
}

/// Create one collection as the admin; returns the response body.
async fn create_collection(app: &Router, admin: &str, input: Value) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/admin/collections",
        Some(input),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create collection: {body}");
    body
}

/// Replace one collection's membership; asserts success.
async fn set_products(app: &Router, admin: &str, collection_id: &str, ids: &[&str]) {
    let (status, body) = call(
        app,
        Method::PUT,
        &format!("/v1/admin/collections/{collection_id}/products"),
        Some(json!({ "product_ids": ids })),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set products: {body}");
}

#[tokio::test]
async fn admincollections_gates_list_summary_and_detail() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin collections test A");
            return;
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
    let state = AppState::new(Some(pool.clone()), "admincollections-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    // The cast: login BEFORE the SQL promotion (the canon).
    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let buyer = login(&app, "01999999999").await;
    let seller = login(&app, "01799999999").await;

    // ------------------------------------------------------------------
    // 1. The gates: anonymous 401, non-admin 403 on reads and
    //    writes, and an admin-owned API key 403 everywhere on
    //    /v1/admin/* — with nothing written by refused calls.
    // ------------------------------------------------------------------
    let (status, _) = call(&app, Method::GET, "/v1/admin/collections", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous list");
    let (status, _) = call(&app, Method::GET, "/v1/admin/collections", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer list");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "seller-shelf", "title": "Seller Shelf" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller create");
    let ghost = uuid::Uuid::new_v4();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/collections/{ghost}"),
        Some(json!({ "title": "Nope" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer patch");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/collections/{ghost}"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer delete");
    let (status, _) = call(
        &app,
        Method::PUT,
        "/v1/admin/collections",
        Some(json!({ "ids": [] })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer reorder");
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{ghost}/products"),
        Some(json!({ "product_ids": [] })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer set products");

    let key = create_key(&app, &admin).await;
    let (status, _) = call(&app, Method::GET, "/v1/admin/collections", None, Some(&key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key list");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "key-shelf", "title": "Key Shelf" })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key create");
    let collection_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM collections")
        .fetch_one(&pool)
        .await
        .expect("count collections");
    assert_eq!(collection_rows, 0, "refused calls wrote no collections");
    let audit_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log WHERE target_type = 'collection'",
    )
    .fetch_one(&pool)
    .await
    .expect("count collection audit rows");
    assert_eq!(audit_rows, 0, "refused calls wrote no audit rows");

    // ------------------------------------------------------------------
    // 2. Fixtures: one active + one draft product; C1 mixed
    //    membership, C2 inactive + empty, C3 active with only
    //    a draft member (populated but publicly empty).
    // ------------------------------------------------------------------
    let store_id = create_store(&app, &seller, "shelf-store").await;
    let active_product = create_product(&app, &seller, &store_id, "Visible Kurti", "active").await;
    let draft_product = create_product(&app, &seller, &store_id, "Draft Kurti", "draft").await;

    let c1 = create_collection(
        &app,
        &admin,
        json!({ "slug": "eid-shelf", "title": "Eid Shelf", "subtitle": "Festive picks" }),
    )
    .await;
    let c1_id = c1["id"].as_str().expect("c1 id").to_string();
    let c2 = create_collection(
        &app,
        &admin,
        json!({ "slug": "winter-shelf", "title": "Winter Shelf", "is_active": false }),
    )
    .await;
    let c2_id = c2["id"].as_str().expect("c2 id").to_string();
    let c3 = create_collection(
        &app,
        &admin,
        json!({ "slug": "hidden-shelf", "title": "Hidden Shelf", "position": 1 }),
    )
    .await;
    let c3_id = c3["id"].as_str().expect("c3 id").to_string();

    set_products(&app, &admin, &c1_id, &[&active_product, &draft_product]).await;
    set_products(&app, &admin, &c3_id, &[&draft_product]).await;

    // ------------------------------------------------------------------
    // 3. The list: envelope + the whole-queue summary + the
    //    membership counts per row.
    // ------------------------------------------------------------------
    let (status, list) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?limit=100",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin list: {list}");
    assert_eq!(list["total"], 3, "list total: {list}");
    let summary = &list["summary"];
    assert_eq!(summary["total"], 3, "summary total: {summary}");
    assert_eq!(summary["active"], 2, "summary active: {summary}");
    assert_eq!(summary["inactive"], 1, "summary inactive: {summary}");
    assert_eq!(summary["empty"], 1, "summary empty (C2): {summary}");
    assert_eq!(
        summary["with_hidden_members"], 2,
        "C1 and C3 carry a draft member: {summary}"
    );
    assert_eq!(summary["in_feed"], 2, "both active collections fit the cap: {summary}");
    assert_eq!(summary["overflow"], 0, "nothing past the cap: {summary}");
    assert_eq!(summary["collection_views_total"], 0, "no views yet: {summary}");
    let row = |id: &str| {
        list["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["id"] == id)
            .expect("row present")
            .clone()
    };
    let c1_row = row(&c1_id);
    assert_eq!(c1_row["product_count"], 2, "C1 true membership: {c1_row}");
    assert_eq!(c1_row["visible_product_count"], 1, "C1 visible membership: {c1_row}");
    let c3_row = row(&c3_id);
    assert_eq!(c3_row["product_count"], 1, "C3 true membership: {c3_row}");
    assert_eq!(c3_row["visible_product_count"], 0, "C3 is publicly empty: {c3_row}");

    // ------------------------------------------------------------------
    // 4. Filters: status is fail-closed, search matches and
    //    is LIKE-escaped, sorts are domain-validated.
    // ------------------------------------------------------------------
    let (status, filtered) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?status=inactive",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "status filter: {filtered}");
    assert_eq!(filtered["total"], 1, "one inactive: {filtered}");
    assert_eq!(filtered["items"][0]["id"], c2_id, "the inactive one");
    // The summary ignores the filter (whole-queue canon).
    assert_eq!(filtered["summary"]["total"], 3, "summary is filter-independent");

    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?status=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown status refused");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?sort=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown sort refused");

    let (status, found) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?q=Festive",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "search by subtitle: {found}");
    assert_eq!(found["total"], 1, "one subtitle matches: {found}");
    assert_eq!(found["items"][0]["id"], c1_id, "the matching collection");

    // A bare % must be a literal percent, not a wildcard:
    // no title contains one, so the search finds nothing.
    let (status, escaped) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?q=%25",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "escaped search: {escaped}");
    assert_eq!(escaped["total"], 0, "% is literal, not a wildcard: {escaped}");

    let (status, sorted) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?sort=title_asc",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "title sort: {sorted}");
    let titles: Vec<&str> = sorted["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["title"].as_str().expect("title"))
        .collect();
    assert_eq!(titles, ["Eid Shelf", "Hidden Shelf", "Winter Shelf"], "title order");

    // ------------------------------------------------------------------
    // 5. The detail: counts, per-member visibility flags,
    //    view counts and the audit history.
    // ------------------------------------------------------------------
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{c1_id}"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer detail");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{}", uuid::Uuid::new_v4()),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown detail");

    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{c1_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin detail: {detail}");
    assert_eq!(detail["product_count"], 2, "detail membership: {detail}");
    assert_eq!(detail["visible_product_count"], 1, "detail visible: {detail}");
    assert_eq!(detail["views_total"], 0, "no views yet: {detail}");
    assert_eq!(detail["views_today"], 0, "no views today: {detail}");
    let members = detail["products"].as_array().expect("members");
    assert_eq!(members.len(), 2, "the COMPLETE membership: {detail}");
    assert_eq!(members[0]["id"], active_product, "membership order kept");
    assert_eq!(members[0]["publicly_visible"], true, "active member is visible");
    assert_eq!(members[1]["id"], draft_product, "draft member second");
    assert_eq!(members[1]["publicly_visible"], false, "draft member is flagged hidden");
    let mut actions: Vec<&str> = detail["audit_entries"]
        .as_array()
        .expect("audit entries")
        .iter()
        .map(|e| e["action"].as_str().expect("action"))
        .collect();
    actions.sort();
    assert_eq!(
        actions,
        ["collection.create", "collection.set_products"],
        "the create and the membership write were audited: {detail}"
    );

    // ------------------------------------------------------------------
    // 6. The feed cross-pin: the home feed carries the two
    //    active collections in home order; C1 shows only its
    //    visible member, C3 shows none, C2 is absent.
    // ------------------------------------------------------------------
    let (status, feed) = call(&app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "home feed: {feed}");
    let sections = feed["collections"].as_array().expect("feed collections");
    let section_ids: Vec<&str> = sections
        .iter()
        .map(|s| s["id"].as_str().expect("section id"))
        .collect();
    assert_eq!(section_ids, [&c1_id, &c3_id], "active collections in home order");
    let c1_products: Vec<&str> = sections[0]["products"]
        .as_array()
        .expect("c1 feed products")
        .iter()
        .map(|p| p["id"].as_str().expect("product id"))
        .collect();
    assert_eq!(c1_products, [&active_product], "the draft member is filtered from the feed");
    assert_eq!(
        sections[1]["products"].as_array().expect("c3 products").len(),
        0,
        "an all-hidden collection renders an empty rail"
    );
}
