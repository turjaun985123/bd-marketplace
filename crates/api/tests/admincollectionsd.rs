//! Admin collections remake, file D: ordering — the
//! reorder endpoint (exact-set, restamps 0..n, audited
//! with no single target), the total order it composes
//! with (a same-position, same-timestamp pair lists in
//! id order — the tie the pre-remake ORDER BY left to
//! chance), and the list ≡ home-feed agreement the
//! shared tiebreaker buys.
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

/// Create one collection as the admin; returns its id.
async fn create_collection(app: &Router, admin: &str, slug: &str, title: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": slug, "title": title })),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create collection {slug}: {body}");
    body["id"].as_str().expect("collection id").to_string()
}

/// The admin list's ids in home order (one page, limit 100).
async fn list_ids(app: &Router, admin: &str) -> Vec<String> {
    let (status, list) = call(
        &app,
        Method::GET,
        "/v1/admin/collections?limit=100",
        None,
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list: {list}");
    list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["id"].as_str().expect("id").to_string())
        .collect()
}

#[tokio::test]
async fn admincollections_reorder_and_total_order() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin collections test D");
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
    let state = AppState::new(Some(pool.clone()), "admincollectionsd-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    // The cast: login BEFORE the SQL promotion (the canon).
    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let buyer = login(&app, "01999999999").await;

    // ------------------------------------------------------------------
    // 1. The tie pair: two collections with the SAME
    //    position and the SAME created_at, inserted by SQL.
    //    The pre-remake ORDER BY (position, created_at) left
    //    their relative order to chance; the list must now
    //    order them by id.
    // ------------------------------------------------------------------
    for slug in ["tie-alpha", "tie-beta"] {
        sqlx::query(
            "INSERT INTO collections (slug, title, is_active, position, created_at, updated_at) \
             VALUES ($1, $2, true, 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        )
        .bind(slug)
        .bind(format!("Tie {slug}"))
        .execute(&pool)
        .await
        .expect("insert tie collection");
    }
    let tie_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id::text FROM collections WHERE slug LIKE 'tie-%' ORDER BY id ASC",
    )
    .fetch_all(&pool)
    .await
    .expect("read tie ids");
    assert_eq!(tie_ids.len(), 2, "both tie rows inserted");
    let listed = list_ids(&app, &admin).await;
    assert_eq!(listed, tie_ids, "a full tie resolves by id ASC: {listed:?}");

    // ------------------------------------------------------------------
    // 2. Three API-created collections join the set; a
    //    reversed exact-set reorder restamps positions 0..n
    //    and the list (and feed) follow it.
    // ------------------------------------------------------------------
    let c1 = create_collection(&app, &admin, "order-one", "Order One").await;
    let c2 = create_collection(&app, &admin, "order-two", "Order Two").await;
    let c3 = create_collection(&app, &admin, "order-three", "Order Three").await;
    let current = list_ids(&app, &admin).await;
    assert_eq!(current.len(), 5, "five collections in the queue");
    let mut reversed = current.clone();
    reversed.reverse();

    let (status, _) = call(
        &app,
        Method::PUT,
        "/v1/admin/collections",
        Some(json!({ "ids": reversed.clone() })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer reorder refused");

    let (status, ack) = call(
        &app,
        Method::PUT,
        "/v1/admin/collections",
        Some(json!({ "ids": reversed.clone() })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reorder: {ack}");
    assert_eq!(ack["reordered"], true, "the ack: {ack}");
    assert_eq!(ack["count"], 5, "the ack count: {ack}");

    let after = list_ids(&app, &admin).await;
    assert_eq!(after, reversed, "the list follows the new order");
    // Positions are restamped 0..n in that exact order.
    let stamped: Vec<(String, i32)> = sqlx::query_as(
        "SELECT id::text, position FROM collections ORDER BY position ASC",
    )
    .fetch_all(&pool)
    .await
    .expect("read restamped positions");
    let stamped_ids: Vec<String> = stamped.iter().map(|(id, _)| id.clone()).collect();
    assert_eq!(stamped_ids, reversed, "positions restamped in the new order");
    let positions: Vec<i32> = stamped.iter().map(|(_, position)| *position).collect();
    assert_eq!(positions, [0, 1, 2, 3, 4], "positions are exactly 0..n");

    // The reorder was audited once, with no single target.
    let reorder_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE action = 'collection.reorder' AND target_id IS NULL",
    )
    .fetch_one(&pool)
    .await
    .expect("count reorder rows");
    assert_eq!(reorder_rows, 1, "one target-less reorder row");

    // The feed (cap 4) carries the first four of the same
    // order — list and feed agree by construction now.
    let (status, feed) = call(&app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "home feed: {feed}");
    let feed_ids: Vec<String> = feed["collections"]
        .as_array()
        .expect("feed collections")
        .iter()
        .map(|s| s["id"].as_str().expect("section id").to_string())
        .collect();
    assert_eq!(
        feed_ids,
        reversed[..4].to_vec(),
        "the feed's first four match the list's home order"
    );
    // And the summary states the cap honestly.
    let (status, list) = call(
        &app,
        Method::GET,
        "/v1/admin/collections",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list: {list}");
    assert_eq!(list["summary"]["in_feed"], 4, "four fit the feed cap");
    assert_eq!(list["summary"]["overflow"], 1, "one active collection overflows");

    // ------------------------------------------------------------------
    // 3. Non-exact sets are 400s that write nothing: a
    //    missing id, a duplicated id, an unknown id.
    // ------------------------------------------------------------------
    let missing = reversed[..4].to_vec();
    let (status, _) = call(
        &app,
        Method::PUT,
        "/v1/admin/collections",
        Some(json!({ "ids": missing })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a missing id is refused");
    let mut duplicated = reversed.clone();
    duplicated[4] = duplicated[0].clone();
    let (status, _) = call(
        &app,
        Method::PUT,
        "/v1/admin/collections",
        Some(json!({ "ids": duplicated })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a duplicated id is refused");
    let mut unknown = reversed.clone();
    unknown[4] = uuid::Uuid::new_v4().to_string();
    let (status, _) = call(
        &app,
        Method::PUT,
        "/v1/admin/collections",
        Some(json!({ "ids": unknown })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "an unknown id is refused");

    let still = list_ids(&app, &admin).await;
    assert_eq!(still, reversed, "the refused reorders changed no order");
    let reorder_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log WHERE action = 'collection.reorder'",
    )
    .fetch_one(&pool)
    .await
    .expect("count reorder rows after refusals");
    assert_eq!(reorder_rows, 1, "the refused reorders wrote no audit rows");

    // c1..c3 were named in the plan; keep the compiler's
    // dead-code eye off the fixtures by asserting their
    // membership in the final order directly.
    for id in [&c1, &c2, &c3] {
        assert!(still.contains(id), "created collection {id} is in the order");
    }
}
