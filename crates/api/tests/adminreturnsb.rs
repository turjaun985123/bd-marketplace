//! Admin returns remake, file B: the rebuilt list over a
//! seven-return population spanning both lifecycles.
//!
//! Pins: the whole-queue summary (counts by status and by
//! refund status, the metrics populations for open returns
//! and pending refunds, the done total), the summary's
//! EQUALITY with /v1/admin/metrics (the overview's own
//! numbers — the queue and the overview can never
//! disagree), every filter (status, refund_status,
//! store_id, both queues), the summary's byte-identity
//! under a filter (whole-queue canon: a summary is never
//! filter-shaped), pagination, the set-wise items on a
//! list row, and fail-closed 400s for unknown filter and
//! sort values.
//!
//! Fixtures use a FRESH BUYER per return: a buyer with
//! received returns accumulates the history the Wave 17
//! risk shield reads, and no flow here should depend on
//! another flow's buyer.
//!
//! The small helpers are copied from the Wave 9 / Wave 16
//! tests on purpose. Gated on `DATABASE_URL`.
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

/// Create an active product; returns the product id.
async fn create_product(
    app: &Router,
    token: &str,
    store_id: &str,
    title: &str,
    price_poisha: i64,
    stock: i64,
) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": price_poisha,
            "stock": stock,
            "status": "active"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create product {title}: {body}");
    body["id"].as_str().expect("product id").to_string()
}

/// Add a product to the buyer's cart.
async fn add_to_cart(app: &Router, token: &str, product_id: &str, quantity: i64) {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/cart/items",
        Some(json!({ "product_id": product_id, "quantity": quantity })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "add to cart: {body}");
}

/// Checkout the buyer's current cart with COD, delivering to
/// the given phone number.
async fn checkout_cod(app: &Router, token: &str, delivery_phone: &str) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": delivery_phone,
            "delivery_address": "House 9, Road 3, Khulna",
            "delivery_zone": "inside_dhaka",
            "payment_method": "cod"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "cod checkout: {body}");
    body
}

/// Move one sub-order to a new status as its seller.
async fn set_sub_order_status(
    app: &Router,
    token: &str,
    sub_order_id: &str,
    status: &str,
) -> (StatusCode, Value) {
    let uri = format!("/v1/seller/sub-orders/{sub_order_id}/status");
    call(
        app,
        Method::PATCH,
        &uri,
        Some(json!({ "status": status })),
        Some(token),
    )
    .await
}

/// Buy one unit and drive the order all the way to delivered
/// through the DEV courier; returns (order id, sub-order id).
async fn buy_and_deliver(
    app: &Router,
    buyer: &str,
    buyer_phone: &str,
    seller: &str,
    product_id: &str,
) -> (String, String) {
    add_to_cart(app, buyer, product_id, 1).await;
    let order = checkout_cod(app, buyer, buyer_phone).await;
    let order_id = order["id"].as_str().expect("order id").to_string();
    let sub_order_id = order["sub_orders"][0]["id"]
        .as_str()
        .expect("sub-order id")
        .to_string();

    let (status, body) = set_sub_order_status(app, seller, &sub_order_id, "confirmed").await;
    assert_eq!(status, StatusCode::OK, "confirm: {body}");

    let uri = format!("/v1/seller/sub-orders/{sub_order_id}/shipment");
    let (status, shipment) = call(app, Method::POST, &uri, Some(json!({})), Some(seller)).await;
    assert_eq!(status, StatusCode::CREATED, "book shipment: {shipment}");
    let shipment_id = shipment["id"].as_str().expect("shipment id").to_string();

    // Four polls walk the DEV courier created -> delivered.
    for _ in 0..4 {
        let uri = format!("/v1/shipments/{shipment_id}/refresh");
        let (status, _) = call(app, Method::POST, &uri, None, Some(seller)).await;
        assert_eq!(status, StatusCode::OK, "refresh");
    }
    (order_id, sub_order_id)
}

/// POST a return request for a sub-order as a buyer.
async fn request_return(
    app: &Router,
    token: &str,
    sub_order_id: &str,
    reason: &str,
) -> (StatusCode, Value) {
    let uri = format!("/v1/buyer/sub-orders/{sub_order_id}/return-request");
    call(
        app,
        Method::POST,
        &uri,
        Some(json!({ "reason": reason })),
        Some(token),
    )
    .await
}

/// Ask for a return and assert it was created; returns the return id.
async fn make_return(app: &Router, buyer: &str, sub_order_id: &str) -> String {
    let (status, body) = request_return(app, buyer, sub_order_id, "পণ্যে ত্রুটি আছে").await;
    assert_eq!(status, StatusCode::CREATED, "create return: {body}");
    body["id"].as_str().expect("return id").to_string()
}

/// Seller approves a return request.
async fn approve_return(app: &Router, seller: &str, return_id: &str) {
    let uri = format!("/v1/seller/return-requests/{return_id}/approve");
    let (status, body) = call(app, Method::POST, &uri, Some(json!({})), Some(seller)).await;
    assert_eq!(status, StatusCode::OK, "approve return: {body}");
}

/// Seller rejects a return request (with a note).
async fn reject_return(app: &Router, seller: &str, return_id: &str) {
    let uri = format!("/v1/seller/return-requests/{return_id}/reject");
    let (status, body) = call(
        app,
        Method::POST,
        &uri,
        Some(json!({ "note": "ক্ষতিগ্রস্ত পণ্য গ্রহণযোগ্য নয়" })),
        Some(seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reject return: {body}");
}

/// Seller marks a return received; returns the seller view
/// (with the refund snapshot).
async fn receive_return(app: &Router, seller: &str, return_id: &str) -> Value {
    let uri = format!("/v1/seller/return-requests/{return_id}/received");
    let (status, body) = call(app, Method::POST, &uri, None, Some(seller)).await;
    assert_eq!(status, StatusCode::OK, "receive return: {body}");
    body
}

/// Buy one unit, deliver it, and open a return on it;
/// returns (order id, sub-order id, return id).
async fn buy_deliver_return(
    app: &Router,
    buyer: &str,
    buyer_phone: &str,
    seller: &str,
    product_id: &str,
) -> (String, String, String) {
    let (order_id, sub_order_id) =
        buy_and_deliver(app, buyer, buyer_phone, seller, product_id).await;
    let return_id = make_return(app, buyer, &sub_order_id).await;
    (order_id, sub_order_id, return_id)
}

/// Clean slate so the test is re-runnable against the same
/// database (the admincoupons superset list — it MUST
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
            eprintln!("DATABASE_URL not set — skipping admin returns test");
            return None;
        }
    };
    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");
    Some(pool)
}

/// The app most files use: SMS dev mode (OTP login) and
/// courier dev mode (deliveries) on, NO payments config —
/// an over-threshold COD checkout takes the Wave 17
/// degraded path and proceeds as plain COD.
fn dev_app(pool: &PgPool, secret: &str) -> Router {
    let state = AppState::new(Some(pool.clone()), secret.to_string(), true)
        .with_couriers_config(CouriersConfig {
            dev_mode: true,
            ..CouriersConfig::default()
        });
    build_app(state)
}

/// GET the admin list with a raw query string; returns the body.
async fn admin_list(app: &Router, admin: &str, qs: &str) -> Value {
    let uri = format!("/v1/admin/return-requests?{qs}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list {qs}: {body}");
    body
}

/// The ids of a list body, in response order.
fn list_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_string())
        .collect()
}

/// Assert a filtered list holds exactly the expected id set.
fn assert_id_set(body: &Value, expected: &[&String], label: &str) {
    let ids = list_ids(body);
    assert_eq!(ids.len(), expected.len(), "{label}: {body}");
    for id in expected {
        assert!(ids.iter().any(|got| got == *id), "{label} missing {id}: {body}");
    }
    assert_eq!(body["total"], expected.len() as i64, "{label} total: {body}");
}

#[tokio::test]
async fn admin_returns_list_population_filters_summary() {
    let Some(pool) = test_pool().await else { return };
    truncate(&pool).await;
    let app = dev_app(&pool, "adminreturnsb-test-secret");

    let admin = make_admin(&app, &pool, "01711111112", "+8801711111112").await;
    let seller_a = login(&app, "01722222223").await;
    let store_a = create_store(&app, &seller_a, "returns-b-a").await;
    let product_a = create_product(&app, &seller_a, &store_a, "Returns B Product A", 245_000, 50).await;
    let seller_b = login(&app, "01733333334").await;
    let store_b = create_store(&app, &seller_b, "returns-b-b").await;
    let product_b = create_product(&app, &seller_b, &store_b, "Returns B Product B", 200_000, 50).await;

    // R1: requested, store A.
    let buyer1 = login(&app, "01811111112").await;
    let (_, _, r1) = buy_deliver_return(&app, &buyer1, "01811111112", &seller_a, &product_a).await;
    // R2: approved, store A.
    let buyer2 = login(&app, "01811111113").await;
    let (_, _, r2) = buy_deliver_return(&app, &buyer2, "01811111113", &seller_a, &product_a).await;
    approve_return(&app, &seller_a, &r2).await;
    // R3: rejected, store A.
    let buyer3 = login(&app, "01811111114").await;
    let (_, _, r3) = buy_deliver_return(&app, &buyer3, "01811111114", &seller_a, &product_a).await;
    reject_return(&app, &seller_a, &r3).await;
    // R4: received, refund pending 245_000, store A.
    let buyer4 = login(&app, "01811111115").await;
    let (_, _, r4) = buy_deliver_return(&app, &buyer4, "01811111115", &seller_a, &product_a).await;
    approve_return(&app, &seller_a, &r4).await;
    let received = receive_return(&app, &seller_a, &r4).await;
    assert_eq!(received["refund_poisha"], 245_000, "R4 snapshot: {received}");
    // R5: received, refund done 245_000, store A.
    let buyer5 = login(&app, "01811111116").await;
    let (_, _, r5) = buy_deliver_return(&app, &buyer5, "01811111116", &seller_a, &product_a).await;
    approve_return(&app, &seller_a, &r5).await;
    receive_return(&app, &seller_a, &r5).await;
    let uri = format!("/v1/admin/return-requests/{r5}/refund-done");
    let (status, done) = call(
        &app,
        Method::POST,
        &uri,
        Some(json!({ "payment_reference": "BKASH-B-005" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "R5 refund done: {done}");
    assert_eq!(done["refund_status"], "done");
    // R6: requested, store B.
    let buyer6 = login(&app, "01811111117").await;
    let (_, _, r6) = buy_deliver_return(&app, &buyer6, "01811111117", &seller_b, &product_b).await;
    // R7: received, refund pending 200_000, store B.
    let buyer7 = login(&app, "01811111118").await;
    let (_, _, r7) = buy_deliver_return(&app, &buyer7, "01811111118", &seller_b, &product_b).await;
    approve_return(&app, &seller_b, &r7).await;
    let received = receive_return(&app, &seller_b, &r7).await;
    assert_eq!(received["refund_poisha"], 200_000, "R7 snapshot: {received}");

    // The unfiltered list: total, newest first, and the
    // whole-queue summary.
    let list = admin_list(&app, &admin, "").await;
    assert_eq!(list["total"], 7, "total: {list}");
    assert_eq!(list_ids(&list)[0], r7, "newest first: {list}");
    let summary = &list["summary"];
    assert_eq!(summary["total"], 7);
    assert_eq!(summary["by_status"]["requested"], 2);
    assert_eq!(summary["by_status"]["approved"], 1);
    assert_eq!(summary["by_status"]["rejected"], 1);
    assert_eq!(summary["by_status"]["received"], 3);
    assert_eq!(summary["by_refund_status"]["none"], 4);
    assert_eq!(summary["by_refund_status"]["pending"], 2);
    assert_eq!(summary["by_refund_status"]["done"], 1);
    assert_eq!(summary["open_returns"], 3);
    assert_eq!(summary["refunds_pending"]["count"], 2);
    assert_eq!(summary["refunds_pending"]["amount_poisha"], 445_000);
    assert_eq!(summary["refunds_done_amount_poisha"], 245_000);
    assert_eq!(summary["pending_age"]["unknown_age_count"], 0);
    assert!(summary["pending_age"]["oldest_age_secs"].as_i64().is_some());

    // Cross-pin: the overview metrics agree, field for field.
    let (status, metrics) = call(&app, Method::GET, "/v1/admin/metrics", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "metrics: {metrics}");
    assert_eq!(metrics["open_returns"], summary["open_returns"]);
    assert_eq!(metrics["refunds_pending"]["count"], summary["refunds_pending"]["count"]);
    assert_eq!(
        metrics["refunds_pending"]["amount_poisha"],
        summary["refunds_pending"]["amount_poisha"]
    );

    // A list row carries its items set-wise and the masked
    // account phone.
    let r4_row = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == r4.as_str())
        .expect("R4 row")
        .clone();
    assert_eq!(r4_row["store_name"], "Store returns-b-a");
    assert_eq!(r4_row["buyer_phone_masked"], "018****115");
    assert_eq!(r4_row["items"][0]["title_snapshot"], "Returns B Product A");
    assert_eq!(r4_row["items"][0]["quantity"], 1);
    assert_eq!(r4_row["items"][0]["line_total_poisha"], 245_000);
    assert!(r4_row["received_at"].is_string(), "receipt stamp: {r4_row}");
    assert!(r4_row["refund_done_at"].is_null(), "not done yet: {r4_row}");

    // Filters: exact populations.
    assert_id_set(&admin_list(&app, &admin, "status=received").await, &[&r4, &r5, &r7], "status=received");
    assert_id_set(&admin_list(&app, &admin, "status=requested").await, &[&r1, &r6], "status=requested");
    assert_id_set(&admin_list(&app, &admin, "refund_status=pending").await, &[&r4, &r7], "refund_status=pending");
    assert_id_set(&admin_list(&app, &admin, "refund_status=done").await, &[&r5], "refund_status=done");
    assert_id_set(&admin_list(&app, &admin, "refund_status=none").await, &[&r1, &r2, &r3, &r6], "refund_status=none");
    assert_id_set(
        &admin_list(&app, &admin, &format!("store_id={store_a}")).await,
        &[&r1, &r2, &r3, &r4, &r5],
        "store A",
    );
    assert_id_set(
        &admin_list(&app, &admin, &format!("store_id={store_b}")).await,
        &[&r6, &r7],
        "store B",
    );
    assert_id_set(
        &admin_list(&app, &admin, &format!("status=received&store_id={store_b}")).await,
        &[&r7],
        "received in store B",
    );
    assert_id_set(&admin_list(&app, &admin, "queue=awaiting_refund").await, &[&r4, &r7], "queue=awaiting_refund");
    assert_id_set(
        &admin_list(&app, &admin, "queue=awaiting_decision").await,
        &[&r1, &r2, &r6],
        "queue=awaiting_decision",
    );

    // The refund queue works oldest-first by default.
    let refund_queue = admin_list(&app, &admin, "queue=awaiting_refund").await;
    assert_eq!(list_ids(&refund_queue), vec![r4.clone(), r7.clone()]);

    // The summary is whole-queue: byte-identical under a filter.
    let filtered = admin_list(&app, &admin, "status=received").await;
    assert_eq!(filtered["summary"], list["summary"], "summary must not follow filters");

    // Pagination: 3 / 3 / 1, disjoint, covering all seven.
    let page1 = admin_list(&app, &admin, "limit=3&page=1").await;
    let page2 = admin_list(&app, &admin, "limit=3&page=2").await;
    let page3 = admin_list(&app, &admin, "limit=3&page=3").await;
    assert_eq!(list_ids(&page1).len(), 3);
    assert_eq!(list_ids(&page2).len(), 3);
    assert_eq!(list_ids(&page3).len(), 1);
    let mut all: Vec<String> = Vec::new();
    for page in [&page1, &page2, &page3] {
        all.extend(list_ids(page));
    }
    all.sort();
    let mut expected = vec![r1, r2, r3, r4, r5, r6, r7];
    expected.sort();
    assert_eq!(all, expected, "pages partition the queue");

    // Fail-closed: unknown values are 400s, never empty pages.
    for qs in [
        "status=bogus",
        "refund_status=bogus",
        "queue=bogus",
        "sort=bogus",
        "store_id=not-a-uuid",
    ] {
        let uri = format!("/v1/admin/return-requests?{qs}");
        let (status, body) = call(&app, Method::GET, &uri, None, Some(&admin)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{qs}: {body}");
    }
}
