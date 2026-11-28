//! Admin returns remake, file G: the Wave 41 payment
//! settlement under the remade refund-done, on a
//! payments-DEV app (this file's own secret).
//!
//! Flow 1 (accumulation): on the standard two-store cart
//! paid online, the first refund-done accumulates 245_000
//! onto a still-`paid` payment; the second flips payment
//! AND order to `refunded` — at 445_000 accumulated of
//! 457_000 paid, because the flip is driven by EVERY
//! sub-order's refund being done, not by amount equality
//! (the 12_000 delivery is never refunded).
//!
//! Flow 2 (the remake's fix): a fully gift-card-funded
//! online order — the buyer paid only the 6_000 delivery
//! by gateway — receives a ZERO-cash refund. Before the
//! remake, refund-done gated the settlement on
//! `refund > 0`, so this completion never ran the count
//! and the payment stayed `paid` forever. Now the
//! no-reference refund-done succeeds (no cash moves) and
//! the unconditional settlement flips the payment to
//! `refunded` with a zero accumulation; no buyer notice
//! is sent (the receipt already told the gift-card story).
//!
//! Flow 3 (COD regression): a plain COD return's
//! refund-done creates no payment state at all.
//!
//! Gated on `DATABASE_URL`.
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

/// Drive one already-placed sub-order to delivered through
/// the DEV courier (confirm, book, four polls).
async fn deliver_sub(app: &Router, seller: &str, sub_order_id: &str) {
    let (status, body) = set_sub_order_status(app, seller, sub_order_id, "confirmed").await;
    assert_eq!(status, StatusCode::OK, "confirm: {body}");
    let uri = format!("/v1/seller/sub-orders/{sub_order_id}/shipment");
    let (status, shipment) = call(app, Method::POST, &uri, Some(json!({})), Some(seller)).await;
    assert_eq!(status, StatusCode::CREATED, "book shipment: {shipment}");
    let shipment_id = shipment["id"].as_str().expect("shipment id").to_string();
    for _ in 0..4 {
        let uri = format!("/v1/shipments/{shipment_id}/refresh");
        let (status, _) = call(app, Method::POST, &uri, None, Some(seller)).await;
        assert_eq!(status, StatusCode::OK, "refresh");
    }
}

/// The public gift-card balance for a code (Wave 60 helper).
async fn balance_check(app: &Router, code: &str) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        "/v1/gift-cards/balance",
        Some(json!({ "code": code })),
        None,
    )
    .await
}

/// A user's id by canonical phone (ground truth from SQL).
async fn user_id(pool: &PgPool, phone_canonical: &str) -> String {
    sqlx::query_scalar("SELECT id::text FROM users WHERE phone = $1")
        .bind(phone_canonical)
        .fetch_one(pool)
        .await
        .expect("user id")
}

/// The audit detail text of the refund-done row for a return.
async fn refund_done_audit_detail(pool: &PgPool, return_id: &str) -> String {
    sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE action = 'return.refund_done' AND target_id = $1",
    )
    .bind(return_id)
    .fetch_one(pool)
    .await
    .expect("refund-done audit row")
}

/// How many `return_refund_done` notices a user has.
async fn refund_done_notice_count(pool: &PgPool, user_id: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications \
         WHERE kind = 'return_refund_done' AND user_id = $1::uuid",
    )
    .bind(user_id)
    .fetch_one(pool)
    .await
    .expect("notice count")
}

use payments::{sign_dev_callback, PaymentsConfig};

const DEV_SECRET: &str = "adminreturnsg-dev-secret";

/// Checkout the buyer's current cart (Wave 41 helper).
/// `payment_method` is "cod" or an online method;
/// `advance_method` is added to the body when present.
async fn checkout(
    app: &Router,
    token: &str,
    payment_method: &str,
    advance_method: Option<&str>,
) -> (StatusCode, Value) {
    let mut body = json!({
        "delivery_name": "Test Buyer",
        "delivery_phone": "01941000099",
        "delivery_address": "House 9, Road 3, Khulna",
        "delivery_zone": "inside_dhaka",
        "payment_method": payment_method
    });
    if let Some(method) = advance_method {
        body["advance_method"] = json!(method);
    }
    call(app, Method::POST, "/v1/orders", Some(body), Some(token)).await
}

/// POST one gateway webhook callback for a payment reference.
async fn webhook(
    app: &Router,
    method: &str,
    payment_ref: &str,
    amount_poisha: i64,
    callback_status: &str,
    signature: &str,
) -> (StatusCode, Value) {
    let uri = format!("/v1/payments/webhook/{method}");
    call(
        app,
        Method::POST,
        &uri,
        Some(json!({
            "payment_ref": payment_ref,
            "amount_poisha": amount_poisha,
            "status": callback_status,
            "signature": signature,
        })),
        None,
    )
    .await
}

/// Settle one online payment through the dev webhook.
async fn settle_online(app: &Router, gateway_ref: &str, amount_poisha: i64) {
    let sig = sign_dev_callback(DEV_SECRET, gateway_ref, amount_poisha, "success");
    let (status, payment) = webhook(app, "bkash", gateway_ref, amount_poisha, "success", &sig).await;
    assert_eq!(status, StatusCode::OK, "webhook settle: {payment}");
}

/// A payment row's (status, refund_amount_poisha,
/// refunded_at set?) from the database (ground truth).
async fn payment_row(pool: &PgPool, payment_id: &str) -> (String, i64, bool) {
    sqlx::query_as(
        "SELECT status, refund_amount_poisha, refunded_at IS NOT NULL FROM payments WHERE id = $1::uuid",
    )
    .bind(payment_id)
    .fetch_one(pool)
    .await
    .expect("payment row")
}

/// The buyer's view of one order.
async fn get_order(app: &Router, token: &str, order_id: &str) -> Value {
    let uri = format!("/v1/orders/{order_id}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "get order: {body}");
    body
}

/// The sub-order id of one store inside an order view.
fn sub_of(order: &Value, store_id: &str) -> String {
    order["sub_orders"]
        .as_array()
        .expect("sub-orders")
        .iter()
        .find(|sub| sub["store_id"] == store_id)
        .expect("store's sub-order")["id"]
        .as_str()
        .expect("sub-order id")
        .to_string()
}

/// POST refund-done with a reference; assert success.
async fn refund_done_ok(app: &Router, admin: &str, return_id: &str, reference: &str) {
    let uri = format!("/v1/admin/return-requests/{return_id}/refund-done");
    let (status, body) = call(
        app,
        Method::POST,
        &uri,
        Some(json!({ "payment_reference": reference })),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refund done {return_id}: {body}");
    assert_eq!(body["refund_status"], "done");
}

#[tokio::test]
async fn admin_returns_settle_accumulation_and_zero_cash_flip() {
    let Some(pool) = test_pool().await else { return };
    truncate(&pool).await;
    // Payments DEV simulator with THIS test's own secret,
    // courier DEV simulator.
    let state = AppState::new(Some(pool.clone()), "adminreturnsg-test-secret".to_string(), true)
        .with_payments_config(PaymentsConfig {
            dev_mode: true,
            dev_secret: DEV_SECRET.to_string(),
            ..PaymentsConfig::default()
        })
        .with_couriers_config(CouriersConfig {
            dev_mode: true,
            ..CouriersConfig::default()
        });
    let app = build_app(state);

    let admin = make_admin(&app, &pool, "01711111115", "+8801711111115").await;

    // ---- Flow 1: accumulation on the standard cart ------
    let seller_a = login(&app, "01722222229").await;
    let store_a = create_store(&app, &seller_a, "returns-g-a").await;
    let product_a = create_product(&app, &seller_a, &store_a, "Returns G Product A", 245_000, 20).await;
    let seller_b = login(&app, "01733333335").await;
    let store_b = create_store(&app, &seller_b, "returns-g-b").await;
    let product_b = create_product(&app, &seller_b, &store_b, "Returns G Product B", 200_000, 20).await;

    let buyer = login(&app, "01911111112").await;
    add_to_cart(&app, &buyer, &product_a, 1).await;
    add_to_cart(&app, &buyer, &product_b, 1).await;
    let (status, order) = checkout(&app, &buyer, "bkash", None).await;
    assert_eq!(status, StatusCode::CREATED, "online checkout: {order}");
    assert_eq!(order["grand_total_poisha"], 457_000);
    let order_id = order["id"].as_str().expect("order id").to_string();
    let payment_id = order["payment"]["id"].as_str().expect("payment id").to_string();
    let gateway_ref = order["payment"]["gateway_ref"].as_str().expect("gateway ref").to_string();
    settle_online(&app, &gateway_ref, 457_000).await;
    let sub_a = sub_of(&order, &store_a);
    let sub_b = sub_of(&order, &store_b);
    deliver_sub(&app, &seller_a, &sub_a).await;
    deliver_sub(&app, &seller_b, &sub_b).await;
    let return_a = make_return(&app, &buyer, &sub_a).await;
    approve_return(&app, &seller_a, &return_a).await;
    receive_return(&app, &seller_a, &return_a).await;
    let return_b = make_return(&app, &buyer, &sub_b).await;
    approve_return(&app, &seller_b, &return_b).await;
    receive_return(&app, &seller_b, &return_b).await;

    refund_done_ok(&app, &admin, &return_a, "BKASH-G-A01").await;
    assert_eq!(
        payment_row(&pool, &payment_id).await,
        ("paid".to_string(), 245_000, false),
        "partial refund accumulates, payment stays paid"
    );
    let view = get_order(&app, &buyer, &order_id).await;
    assert_eq!(view["payment_status"], "paid");

    refund_done_ok(&app, &admin, &return_b, "BKASH-G-B01").await;
    assert_eq!(
        payment_row(&pool, &payment_id).await,
        ("refunded".to_string(), 445_000, true),
        "445_000 of 457_000: the flip is count-driven, delivery never refunded"
    );
    let view = get_order(&app, &buyer, &order_id).await;
    assert_eq!(view["payment_status"], "refunded");

    // ---- Flow 2: the zero-cash completion flip ----------
    let seller_c = login(&app, "01744444436").await;
    let store_c = create_store(&app, &seller_c, "returns-g-c").await;
    let product_c = create_product(&app, &seller_c, &store_c, "Returns G Product C", 200_000, 20).await;
    let (status, issued) = call(
        &app,
        Method::POST,
        "/v1/seller/gift-cards",
        Some(json!({ "amount_poisha": 200_000 })),
        Some(&seller_c),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "issue card: {issued}");
    let card_code = issued["cards"][0]["code"].as_str().expect("card code").to_string();
    let card_id = issued["cards"][0]["id"].as_str().expect("card id").to_string();

    let buyer2 = login(&app, "01922222223").await;
    let buyer2_id = user_id(&pool, "+8801922222223").await;
    add_to_cart(&app, &buyer2, &product_c, 1).await;
    let (status, order2) = call(
        &app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": "01922222223",
            "delivery_address": "House 9, Road 3, Khulna",
            "delivery_zone": "inside_dhaka",
            "payment_method": "bkash",
            "gift_card_code": card_code
        })),
        Some(&buyer2),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "gift-card online checkout: {order2}");
    assert_eq!(order2["gift_card_discount_poisha"], 200_000);
    let order2_id = order2["id"].as_str().expect("order 2 id").to_string();
    let payment2_id = order2["payment"]["id"].as_str().expect("payment 2 id").to_string();
    let gateway_ref2 = order2["payment"]["gateway_ref"].as_str().expect("gateway ref 2").to_string();
    // The order view's PaymentSummary carries no amount —
    // the 6_000 (delivery only; the card covered the
    // goods) is read from the payment row itself.
    let (paid_amount,): (i64,) =
        sqlx::query_as("SELECT amount_poisha FROM payments WHERE id = $1::uuid")
            .bind(&payment2_id)
            .fetch_one(&pool)
            .await
            .expect("payment 2 row");
    assert_eq!(paid_amount, 6_000, "only the delivery was gateway-paid");
    settle_online(&app, &gateway_ref2, 6_000).await;
    let sub_c = sub_of(&order2, &store_c);
    deliver_sub(&app, &seller_c, &sub_c).await;
    let return_c = make_return(&app, &buyer2, &sub_c).await;
    approve_return(&app, &seller_c, &return_c).await;
    let received = receive_return(&app, &seller_c, &return_c).await;
    assert_eq!(received["refund_poisha"], 0, "the whole refund restored to the card: {received}");
    let (status, balance) = balance_check(&app, &card_code).await;
    assert_eq!(status, StatusCode::OK, "balance: {balance}");
    assert_eq!(balance["balance_poisha"], 200_000, "card whole again");

    // No body at all: a zero-cash completion needs no
    // reference — and it must still run the settlement.
    let uri = format!("/v1/admin/return-requests/{return_c}/refund-done");
    let (status, done) = call(&app, Method::POST, &uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "zero-cash refund done: {done}");
    assert_eq!(done["refund_status"], "done");
    assert_eq!(
        payment_row(&pool, &payment2_id).await,
        ("refunded".to_string(), 0, true),
        "the unconditional settle flips the payment at zero accumulation"
    );
    let view = get_order(&app, &buyer2, &order2_id).await;
    assert_eq!(view["payment_status"], "refunded");
    assert_eq!(refund_done_notice_count(&pool, &buyer2_id).await, 0, "no cash, no notice");
    let kinds: Vec<String> = sqlx::query_scalar(
        "SELECT kind FROM gift_card_ledger WHERE gift_card_id = $1::uuid ORDER BY created_at, id",
    )
    .bind(&card_id)
    .fetch_all(&pool)
    .await
    .expect("ledger kinds");
    assert_eq!(kinds, vec!["issue", "redeem", "return_restore"]);

    // ---- Flow 3: plain COD creates no payment state -----
    let product_c2 = create_product(&app, &seller_c, &store_c, "Returns G Product C2", 100_000, 20).await;
    let buyer3 = login(&app, "01933333324").await;
    let (order3_id, sub_c2) = buy_and_deliver(&app, &buyer3, "01933333324", &seller_c, &product_c2).await;
    let return_c2 = make_return(&app, &buyer3, &sub_c2).await;
    approve_return(&app, &seller_c, &return_c2).await;
    receive_return(&app, &seller_c, &return_c2).await;
    refund_done_ok(&app, &admin, &return_c2, "BKASH-G-C01").await;
    let payment_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM payments WHERE order_id = $1::uuid")
        .bind(&order3_id)
        .fetch_one(&pool)
        .await
        .expect("payment rows for COD order");
    assert_eq!(payment_rows, 0, "the unconditional settle creates nothing for COD");
}
