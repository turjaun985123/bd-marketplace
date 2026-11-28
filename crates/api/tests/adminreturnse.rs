//! Admin returns remake, file E: refund-done's happy path —
//! the money, the stamps, the audit detail and the buyer
//! notice.
//!
//! Flow 1 pins the Wave 14 canon on the standard two-store
//! cart with a platform coupon: refunds are goods minus the
//! ALLOCATED discount per sub-order (242_247 / 197_753 —
//! delivery never refunded), refund-done stores the
//! reference and stamps, writes exactly one audit row whose
//! detail carries the reference and the CASH figure, and
//! enqueues exactly one `return_refund_done` notice per
//! refund, its body carrying the reference.
//!
//! Flow 2 pins the Wave 60 netting end to end: a refund
//! whose basis was part gift-card comes back as card
//! balance at RECEIPT; refund-done then records only the
//! cash figure (130_000) — the card is not restored twice.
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

/// Checkout with a coupon (and optionally a gift card).
async fn checkout_discounted(
    app: &Router,
    token: &str,
    delivery_phone: &str,
    coupon_code: Option<&str>,
    gift_card_code: Option<&str>,
) -> Value {
    let mut body = json!({
        "delivery_name": "Test Buyer",
        "delivery_phone": delivery_phone,
        "delivery_address": "House 9, Road 3, Khulna",
        "delivery_zone": "inside_dhaka",
        "payment_method": "cod"
    });
    if let Some(code) = coupon_code {
        body["coupon_code"] = json!(code);
    }
    if let Some(code) = gift_card_code {
        body["gift_card_code"] = json!(code);
    }
    let (status, order) = call(app, Method::POST, "/v1/orders", Some(body), Some(token)).await;
    assert_eq!(status, StatusCode::CREATED, "checkout: {order}");
    order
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

/// POST refund-done and assert success; returns the admin view.
async fn refund_done_ok(app: &Router, admin: &str, return_id: &str, reference: &str) -> Value {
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
    body
}

#[tokio::test]
async fn admin_returns_refund_done_happy_path() {
    let Some(pool) = test_pool().await else { return };
    truncate(&pool).await;
    let app = dev_app(&pool, "adminreturnse-test-secret");

    let admin = make_admin(&app, &pool, "01711111117", "+8801711111117").await;

    // ---- Flow 1: two-store cart, platform coupon --------
    let (status, coupon) = call(
        &app,
        Method::POST,
        "/v1/admin/coupons",
        Some(json!({
            "code": "EID10R",
            "discount_type": "percent",
            "discount_value": 10,
            "max_discount_poisha": 5000
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "platform coupon: {coupon}");

    let seller_a = login(&app, "01722222231").await;
    let store_a = create_store(&app, &seller_a, "returns-e-a").await;
    let product_a = create_product(&app, &seller_a, &store_a, "Returns E Product A", 245_000, 20).await;
    let seller_b = login(&app, "01733333337").await;
    let store_b = create_store(&app, &seller_b, "returns-e-b").await;
    let product_b = create_product(&app, &seller_b, &store_b, "Returns E Product B", 200_000, 20).await;

    let buyer = login(&app, "01811111121").await;
    let buyer_id = user_id(&pool, "+8801811111121").await;
    add_to_cart(&app, &buyer, &product_a, 1).await;
    add_to_cart(&app, &buyer, &product_b, 1).await;
    let order = checkout_discounted(&app, &buyer, "01811111121", Some("EID10R"), None).await;
    assert_eq!(order["goods_total_poisha"], 445_000);
    assert_eq!(order["discount_total_poisha"], 5_000);
    assert_eq!(order["grand_total_poisha"], 452_000);
    let sub_a = sub_of(&order, &store_a);
    let sub_b = sub_of(&order, &store_b);
    deliver_sub(&app, &seller_a, &sub_a).await;
    deliver_sub(&app, &seller_b, &sub_b).await;

    let return_a = make_return(&app, &buyer, &sub_a).await;
    approve_return(&app, &seller_a, &return_a).await;
    let received = receive_return(&app, &seller_a, &return_a).await;
    assert_eq!(received["refund_poisha"], 242_247, "A refund = 245_000 - 2_753: {received}");
    let return_b = make_return(&app, &buyer, &sub_b).await;
    approve_return(&app, &seller_b, &return_b).await;
    let received = receive_return(&app, &seller_b, &return_b).await;
    assert_eq!(received["refund_poisha"], 197_753, "B refund = 200_000 - 2_247: {received}");

    let done = refund_done_ok(&app, &admin, &return_a, "BKASH-E-A001").await;
    assert_eq!(done["refund_status"], "done");
    assert_eq!(done["refund_reference"], "BKASH-E-A001");
    assert!(done["refund_done_at"].is_string(), "stamp on the response: {done}");
    let detail = refund_done_audit_detail(&pool, &return_a).await;
    assert!(detail.contains("\"refund_poisha\": 242247"), "audit detail: {detail}");
    assert!(detail.contains("\"refund_reference\": \"BKASH-E-A001\""), "audit detail: {detail}");
    assert_eq!(refund_done_notice_count(&pool, &buyer_id).await, 1);
    let notice_body: String = sqlx::query_scalar(
        "SELECT body FROM notifications WHERE kind = 'return_refund_done' AND user_id = $1::uuid",
    )
    .bind(&buyer_id)
    .fetch_one(&pool)
    .await
    .expect("notice body");
    assert!(notice_body.contains("BKASH-E-A001"), "notice carries the reference: {notice_body}");

    refund_done_ok(&app, &admin, &return_b, "BKASH-E-B001").await;
    assert_eq!(refund_done_notice_count(&pool, &buyer_id).await, 2);
    let (status, list) = call(&app, Method::GET, "/v1/admin/return-requests", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "list after dones: {list}");
    assert_eq!(list["summary"]["refunds_pending"]["count"], 0);
    assert_eq!(list["summary"]["refunds_pending"]["amount_poisha"], 0);
    assert_eq!(list["summary"]["refunds_done_amount_poisha"], 440_000);

    // ---- Flow 2: the gift-card-funded share -------------
    let seller_c = login(&app, "01744444438").await;
    let store_c = create_store(&app, &seller_c, "returns-e-c").await;
    let product_c = create_product(&app, &seller_c, &store_c, "Returns E Product C", 200_000, 20).await;
    let (status, store_coupon) = call(
        &app,
        Method::POST,
        "/v1/seller/coupons",
        Some(json!({
            "code": "RET200E",
            "discount_type": "fixed",
            "discount_value": 20_000
        })),
        Some(&seller_c),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "store coupon: {store_coupon}");
    let (status, issued) = call(
        &app,
        Method::POST,
        "/v1/seller/gift-cards",
        Some(json!({ "amount_poisha": 50_000 })),
        Some(&seller_c),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "issue card: {issued}");
    let card_code = issued["cards"][0]["code"].as_str().expect("card code").to_string();
    let card_id = issued["cards"][0]["id"].as_str().expect("card id").to_string();

    let buyer2 = login(&app, "01822222222").await;
    let buyer2_id = user_id(&pool, "+8801822222222").await;
    add_to_cart(&app, &buyer2, &product_c, 1).await;
    let order = checkout_discounted(
        &app,
        &buyer2,
        "01822222222",
        Some("RET200E"),
        Some(&card_code),
    )
    .await;
    assert_eq!(order["gift_card_discount_poisha"], 50_000);
    let sub_c = sub_of(&order, &store_c);
    deliver_sub(&app, &seller_c, &sub_c).await;
    let (status, balance) = balance_check(&app, &card_code).await;
    assert_eq!(status, StatusCode::OK, "balance: {balance}");
    assert_eq!(balance["balance_poisha"], 0, "card spent at checkout");

    let return_c = make_return(&app, &buyer2, &sub_c).await;
    approve_return(&app, &seller_c, &return_c).await;
    let received = receive_return(&app, &seller_c, &return_c).await;
    assert_eq!(received["refund_poisha"], 130_000, "cash = 180_000 basis - 50_000 restored: {received}");
    let (status, balance) = balance_check(&app, &card_code).await;
    assert_eq!(status, StatusCode::OK, "balance: {balance}");
    assert_eq!(balance["balance_poisha"], 50_000, "card restored at receipt");

    refund_done_ok(&app, &admin, &return_c, "BKASH-E-GC01").await;
    let detail = refund_done_audit_detail(&pool, &return_c).await;
    assert!(detail.contains("\"refund_poisha\": 130000"), "audit carries the CASH figure: {detail}");
    assert_eq!(refund_done_notice_count(&pool, &buyer2_id).await, 1);
    let (status, balance) = balance_check(&app, &card_code).await;
    assert_eq!(status, StatusCode::OK, "balance: {balance}");
    assert_eq!(balance["balance_poisha"], 50_000, "no second restore at done time");
    let restores: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM gift_card_ledger WHERE gift_card_id = $1::uuid AND kind = 'return_restore'",
    )
    .bind(&card_id)
    .fetch_one(&pool)
    .await
    .expect("restore rows");
    assert_eq!(restores, 1, "exactly one restore, at receipt");
}
