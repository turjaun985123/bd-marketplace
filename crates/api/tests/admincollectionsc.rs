//! Admin collections remake, file C: membership
//! visibility — the write admits any existing product
//! (existence-only, the flash-sale precedent), and every
//! public read filters the non-public members out: a
//! draft member never reaches the landing or the feed,
//! a taken-down member vanishes while taken down and
//! RETURNS on restore (dormant membership, no curator
//! action), and the admin detail flags each member's
//! current visibility. Plus the write's own discipline:
//! duplicates and unknown products are 400s, an unknown
//! (or deleted) collection is a 404, and the shared
//! 100-member cap is enforced at 101 and respected at
//! exactly 100.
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

/// The product ids of a detail-shaped body's `products`, in order.
fn product_ids(body: &Value) -> Vec<String> {
    body["products"]
        .as_array()
        .expect("products array")
        .iter()
        .map(|p| p["id"].as_str().expect("product id").to_string())
        .collect()
}

#[tokio::test]
async fn admincollections_membership_visibility_and_cap() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin collections test C");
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
    let state = AppState::new(Some(pool.clone()), "admincollectionsc-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    // The cast: login BEFORE the SQL promotion (the canon).
    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let seller = login(&app, "01799999999").await;

    // ------------------------------------------------------------------
    // 1. The cast of products: one active, one draft, one
    //    active that will be taken down mid-test.
    // ------------------------------------------------------------------
    let store_id = create_store(&app, &seller, "mixed-store").await;
    let visible = create_product(&app, &seller, &store_id, "Visible One", "active").await;
    let draft = create_product(&app, &seller, &store_id, "Draft One", "draft").await;
    let fragile = create_product(&app, &seller, &store_id, "Fragile One", "active").await;

    let (status, created) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "mixed-shelf", "title": "Mixed Shelf" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create collection: {created}");
    let id = created["id"].as_str().expect("collection id").to_string();

    // ------------------------------------------------------------------
    // 2. The write admits all three (existence-only); the
    //    response is the ADMIN view — all three members.
    // ------------------------------------------------------------------
    let (status, set_body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": [visible, draft, fragile] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set membership: {set_body}");
    assert_eq!(
        product_ids(&set_body),
        [visible.as_str(), draft.as_str(), fragile.as_str()],
        "the admin view carries every member in order"
    );

    // ------------------------------------------------------------------
    // 3. The public reads filter: the landing shows only
    //    the publicly visible member; so does the feed.
    // ------------------------------------------------------------------
    let (status, landing) = call(&app, Method::GET, "/v1/collections/mixed-shelf", None, None).await;
    assert_eq!(status, StatusCode::OK, "public landing: {landing}");
    assert_eq!(landing["title"], "Mixed Shelf", "landing header: {landing}");
    assert_eq!(
        product_ids(&landing),
        [visible.as_str(), fragile.as_str()],
        "the draft member never reaches the landing; both active members do \
         (fragile is only taken down later in this test)"
    );

    let (status, feed) = call(&app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "home feed: {feed}");
    let sections = feed["collections"].as_array().expect("feed collections");
    assert_eq!(sections.len(), 1, "one active collection: {feed}");
    assert_eq!(
        product_ids(&sections[0]),
        [visible.as_str(), fragile.as_str()],
        "the feed rail filters identically"
    );

    // The admin detail flags each member honestly.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin detail: {detail}");
    let flags: Vec<(String, bool)> = detail["products"]
        .as_array()
        .expect("members")
        .iter()
        .map(|p| {
            (
                p["id"].as_str().expect("id").to_string(),
                p["publicly_visible"].as_bool().expect("flag"),
            )
        })
        .collect();
    assert_eq!(
        flags,
        [
            (visible.clone(), true),
            (draft.clone(), false),
            (fragile.clone(), true)
        ],
        "per-member visibility flags: {detail}"
    );

    // ------------------------------------------------------------------
    // 4. Takedown: the member goes dormant — invisible on
    //    every public read, flagged in admin — and restore
    //    brings it back with NO curator action.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/products/{fragile}/takedown"),
        Some(json!({ "note": "নকল পণ্য" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "takedown: {body}");

    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after takedown: {detail}");
    assert_eq!(detail["product_count"], 3, "membership itself is untouched: {detail}");
    assert_eq!(detail["visible_product_count"], 1, "only one visible now: {detail}");
    let fragile_flag = detail["products"]
        .as_array()
        .expect("members")
        .iter()
        .find(|p| p["id"] == fragile)
        .expect("fragile member")
        ["publicly_visible"]
        .as_bool()
        .expect("flag");
    assert!(!fragile_flag, "the taken-down member is flagged hidden");

    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/products/{fragile}/restore"),
        Some(json!({ "note": "প্রমাণ যাচাই হয়েছে" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "restore: {body}");
    let (status, landing) = call(&app, Method::GET, "/v1/collections/mixed-shelf", None, None).await;
    assert_eq!(status, StatusCode::OK, "landing after restore: {landing}");
    assert_eq!(
        product_ids(&landing),
        [visible.as_str(), fragile.as_str()],
        "the restored member reappears in membership order, the draft stays out"
    );

    // ------------------------------------------------------------------
    // 5. The write's discipline: duplicates and unknown
    //    products are 400s that change nothing; an unknown
    //    collection is a 404; a deleted collection is a
    //    404 too (the sequential form of the race the row
    //    lock closes).
    // ------------------------------------------------------------------
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": [visible, visible] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a duplicated member is refused");
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": [uuid::Uuid::new_v4()] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "an unknown product is refused");
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after refusals: {detail}");
    assert_eq!(detail["product_count"], 3, "the refused writes changed nothing");

    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{}/products", uuid::Uuid::new_v4()),
        Some(json!({ "product_ids": [visible] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an unknown collection is a 404");

    let (status, gone) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "gone-shelf", "title": "Gone Shelf" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create doomed: {gone}");
    let gone_id = gone["id"].as_str().expect("doomed id").to_string();
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/collections/{gone_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete doomed");
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{gone_id}/products"),
        Some(json!({ "product_ids": [visible] })),
        Some(&admin),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "writing membership into a deleted collection is a clean 404, never a phantom 200"
    );

    // An empty list clears the collection.
    let (status, cleared) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": [] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "clear membership: {cleared}");
    assert_eq!(product_ids(&cleared).len(), 0, "the membership is cleared");

    // ------------------------------------------------------------------
    // 6. The cap: 101 members is a 400; exactly 100 is
    //    accepted (the shared domain rule the store
    //    collections already obeyed).
    // ------------------------------------------------------------------
    // The cap section needs 101 MORE products in this store,
    // but the free plan caps a store at 50 products total
    // (Wave 36) — put the store on pro (cap 500) by direct
    // SQL, the same spirit as the admin promotion above.
    sqlx::query(
        "INSERT INTO store_subscriptions (store_id, plan, status, expires_at) \
         VALUES ($1::uuid, 'pro', 'active', now() + interval '30 days')",
    )
    .bind(&store_id)
    .execute(&pool)
    .await
    .expect("raise the store to the pro plan");
    let mut cap_ids: Vec<String> = Vec::new();
    for i in 0..101 {
        let pid = create_product(
            &app,
            &seller,
            &store_id,
            &format!("Cap Product {i:03}"),
            "active",
        )
        .await;
        cap_ids.push(pid);
    }
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": cap_ids.clone() })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "101 members exceeds the cap: {body}");
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after cap refusal: {detail}");
    assert_eq!(detail["product_count"], 0, "the refused write changed nothing");

    let hundred = &cap_ids[..100];
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": hundred.to_vec() })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "exactly 100 members is accepted: {body}");
    // Assert the stored membership through the admin
    // detail endpoint, which loads it completely.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail at the cap: {detail}");
    assert_eq!(detail["product_count"], 100, "all 100 members stored: {detail}");
    assert_eq!(
        detail["products"].as_array().expect("members").len(),
        100,
        "the admin detail loads the complete membership"
    );
}
