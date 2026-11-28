//! Admin banners remake, file E: ordering. Before the
//! remake there was NO reorder endpoint at all (bulk order
//! changes meant N single PATCHes) and the list/feed
//! ordering `position, created_at` had no final tiebreaker
//! — ties are the DEFAULT (position defaults to 0 and
//! created_at is transaction time), so tied rows had no
//! guaranteed order. The remake: every banner ordering ends
//! in `id ASC`, and `PUT /v1/admin/banners` restamps the
//! whole carousel 0..n in one audited transaction — the id
//! set must name every banner exactly once (missing,
//! duplicate or unknown ids are 400s that write nothing),
//! and the home feed follows the new order.
//!
//! Gated on `DATABASE_URL`: when it is unset the test returns
//! early, so a plain local `cargo test` (no database) still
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

/// The admin list's banner ids in returned order.
async fn list_ids(app: &Router, admin: &str) -> Vec<String> {
    let (status, list) = call(
        app,
        Method::GET,
        "/v1/admin/banners?limit=100",
        None,
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list: {list}");
    list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|b| b["id"].as_str().expect("id").to_string())
        .collect()
}

/// Count banner.reorder audit rows (they carry no target).
async fn reorder_audit_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE target_type = 'banner' AND action = 'banner.reorder' AND target_id IS NULL",
    )
    .fetch_one(pool)
    .await
    .expect("count reorder audit rows")
}

#[tokio::test]
async fn adminbanners_reorder_and_ordering_tiebreak() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin banners test E");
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
    let state = AppState::new(Some(pool.clone()), "adminbanners-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let buyer = login(&app, "01999999999").await;

    // Three banners, all at the default position 0.
    let mut ids: Vec<String> = Vec::new();
    for title in ["First", "Second", "Third"] {
        let (status, body) = call(
            &app,
            Method::POST,
            "/v1/admin/banners",
            Some(json!({ "title": title })),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "create {title}: {body}");
        ids.push(body["id"].as_str().expect("banner id").to_string());
    }
    let (a, b, c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());

    // ------------------------------------------------------------------
    // 1. The exact-set reorder restamps 0..n, audits once,
    //    and the feed follows the new order.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/admin/banners",
        Some(json!({ "ids": [c, a, b] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reorder: {body}");
    assert_eq!(body["reordered"], true, "reorder body: {body}");
    assert_eq!(body["count"], 3, "reorder count: {body}");
    assert_eq!(reorder_audit_count(&pool).await, 1, "one reorder audit row");
    assert_eq!(
        list_ids(&app, &admin).await,
        [c.clone(), a.clone(), b.clone()],
        "the list follows the restamped positions"
    );
    let (status, feed) = call(&app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "feed: {feed}");
    let feed_ids: Vec<&str> = feed["banners"]
        .as_array()
        .expect("feed banners")
        .iter()
        .map(|item| item["id"].as_str().expect("feed id"))
        .collect();
    assert_eq!(feed_ids, [c.as_str(), a.as_str(), b.as_str()], "feed order follows");

    // ------------------------------------------------------------------
    // 2. Refused sets write nothing: missing, duplicate,
    //    unknown — and a non-admin caller.
    // ------------------------------------------------------------------
    let refused: Vec<Value> = vec![
        json!({ "ids": [a.clone(), b.clone()] }),
        json!({ "ids": [a.clone(), a.clone(), b.clone(), c.clone()] }),
        json!({ "ids": [a.clone(), b.clone(), uuid::Uuid::new_v4()] }),
    ];
    for body in refused {
        let (status, _) = call(
            &app,
            Method::PUT,
            "/v1/admin/banners",
            Some(body),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "inexact set refused");
    }
    let (status, _) = call(
        &app,
        Method::PUT,
        "/v1/admin/banners",
        Some(json!({ "ids": [a.clone(), b.clone(), c.clone()] })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer reorder refused");
    assert_eq!(reorder_audit_count(&pool).await, 1, "refusals wrote no audit rows");
    assert_eq!(
        list_ids(&app, &admin).await,
        [c.clone(), a.clone(), b.clone()],
        "refusals left the order untouched"
    );

    // ------------------------------------------------------------------
    // 3. The tie-break: two rows with identical position AND
    //    identical created_at (inserted in reverse id order)
    //    list in id order — the order is a function of the
    //    data, never of physical row order.
    // ------------------------------------------------------------------
    let mut pair = [uuid::Uuid::new_v4(), uuid::Uuid::new_v4()];
    pair.sort();
    for id in pair.iter().rev() {
        sqlx::query(
            "INSERT INTO home_banners (id, title, position, created_at, updated_at) \
             VALUES ($1, 'Tie', 99, '2020-06-01T00:00:00Z', '2020-06-01T00:00:00Z')",
        )
        .bind(id)
        .execute(&pool)
        .await
        .expect("insert tie banner");
    }
    let listed = list_ids(&app, &admin).await;
    let first = listed
        .iter()
        .position(|id| *id == pair[0].to_string())
        .expect("smaller id listed");
    let second = listed
        .iter()
        .position(|id| *id == pair[1].to_string())
        .expect("larger id listed");
    assert!(first < second, "tied rows list in id order: {listed:?}");
}
