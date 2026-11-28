//! Admin returns remake, file D: the detail endpoint —
//! the money breakdown from snapshots, the delivery block,
//! the payment block's absence on a pure COD order, and
//! the migration 0082 stamps across the lifecycle.
//!
//! Pins: before receipt every stamp is null; receipt
//! stamps the moment and the ACTING seller; refund-done
//! stamps the moment, the admin and the reference; the
//! audit history holds exactly the one refund-done entry
//! with its detail; and a row whose stamps are nulled by
//! SQL (the shape a pre-remake row keeps) renders those
//! nulls honestly — nothing is reconstructed at read time.
//!
//! The migration 0082 BACKFILL itself is not testable
//! inside this suite, and this file does not pretend
//! otherwise: migrations run atomically on an empty schema
//! before any fixture can exist, so the backfill UPDATE
//! can only ever hit zero rows here. It is verified by
//! construction (the Wave 28 audit pivot, copied from
//! migration 0072) and belongs to a scratch-database
//! migration test if one is ever built.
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

/// A user's id by canonical phone (ground truth from SQL).
async fn user_id(pool: &PgPool, phone_canonical: &str) -> String {
    sqlx::query_scalar("SELECT id::text FROM users WHERE phone = $1")
        .bind(phone_canonical)
        .fetch_one(pool)
        .await
        .expect("user id")
}

/// GET the admin detail of one return.
async fn admin_detail(app: &Router, token: &str, return_id: &str) -> Value {
    let uri = format!("/v1/admin/return-requests/{return_id}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "detail: {body}");
    body
}

#[tokio::test]
async fn admin_returns_detail_and_stamps() {
    let Some(pool) = test_pool().await else { return };
    truncate(&pool).await;
    let app = dev_app(&pool, "adminreturnsd-test-secret");

    let admin = make_admin(&app, &pool, "01711111114", "+8801711111114").await;
    let admin_id = user_id(&pool, "+8801711111114").await;
    let seller = login(&app, "01722222227").await;
    let seller_id = user_id(&pool, "+8801722222227").await;
    let store = create_store(&app, &seller, "returns-d-a").await;
    let product = create_product(&app, &seller, &store, "Returns D Product", 245_000, 10).await;
    let buyer = login(&app, "01811111111").await;
    let (_, _, return_id) =
        buy_deliver_return(&app, &buyer, "01811111111", &seller, &product).await;
    approve_return(&app, &seller, &return_id).await;

    // Before receipt: every stamp null; the money block
    // reads the snapshots; a pure COD order has NO payment
    // block; the delivery block is full, the account phone
    // stays masked.
    let detail = admin_detail(&app, &admin, &return_id).await;
    assert!(detail["received_at"].is_null(), "received_at: {detail}");
    assert!(detail["received_by_user_id"].is_null());
    assert!(detail["refund_done_at"].is_null());
    assert!(detail["refund_done_by_user_id"].is_null());
    assert!(detail["refund_reference"].is_null());
    assert_eq!(detail["buyer_phone_masked"], "018****111");
    assert_eq!(detail["delivery_name"], "Test Buyer");
    assert_eq!(detail["delivery_phone"], "+8801811111111");
    assert_eq!(detail["money"]["goods_subtotal_poisha"], 245_000);
    assert_eq!(detail["money"]["discount_poisha"], 0);
    assert_eq!(detail["money"]["gift_card_discount_poisha"], 0);
    assert_eq!(detail["money"]["gift_card_restored_poisha"], 0);
    assert_eq!(detail["money"]["loyalty_discount_poisha"], 0);
    assert_eq!(detail["money"]["delivery_charge_poisha"], 6_000);
    assert_eq!(detail["money"]["commission_poisha"], 19_600);
    assert_eq!(detail["money"]["seller_payout_poisha"], 225_400);
    assert!(detail["payment"].is_null(), "pure COD has no payment row: {detail}");
    assert_eq!(detail["order_payment_status"], "pay_on_delivery");
    assert_eq!(detail["shipment"]["status"], "delivered");
    assert_eq!(detail["audit_entries"], json!([]), "no admin action yet: {detail}");

    // Receipt stamps the moment and the acting seller.
    receive_return(&app, &seller, &return_id).await;
    let detail = admin_detail(&app, &admin, &return_id).await;
    assert!(detail["received_at"].is_string(), "received_at set: {detail}");
    assert_eq!(detail["received_by_user_id"], seller_id);
    assert!(detail["refund_done_at"].is_null());

    // Refund-done stamps the moment, the admin and the
    // reference; the audit history holds exactly that act.
    let uri = format!("/v1/admin/return-requests/{return_id}/refund-done");
    let (status, done) = call(
        &app,
        Method::POST,
        &uri,
        Some(json!({ "payment_reference": "BKASHDREF2026" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refund done: {done}");
    let detail = admin_detail(&app, &admin, &return_id).await;
    assert!(detail["refund_done_at"].is_string(), "refund_done_at set: {detail}");
    assert_eq!(detail["refund_done_by_user_id"], admin_id);
    assert_eq!(detail["refund_reference"], "BKASHDREF2026");
    assert_eq!(detail["refund_status"], "done");
    let entries = detail["audit_entries"].as_array().expect("audit entries");
    assert_eq!(entries.len(), 1, "one audit entry: {detail}");
    assert_eq!(entries[0]["action"], "return.refund_done");
    assert_eq!(entries[0]["detail"]["refund_reference"], "BKASHDREF2026");
    assert_eq!(entries[0]["detail"]["refund_poisha"], 245_000);
    assert_eq!(entries[0]["detail"]["from"], "pending");
    assert_eq!(entries[0]["detail"]["to"], "done");

    // A pre-remake-shaped row (stamps nulled by SQL) renders
    // its nulls honestly — no read-time fabrication.
    sqlx::query(
        "UPDATE return_requests SET refund_done_at = NULL, \
         refund_done_by_user_id = NULL, refund_reference = NULL WHERE id = $1::uuid",
    )
    .bind(&return_id)
    .execute(&pool)
    .await
    .expect("null the stamps");
    let detail = admin_detail(&app, &admin, &return_id).await;
    assert!(detail["refund_done_at"].is_null(), "nulled stamp stays null: {detail}");
    assert!(detail["refund_done_by_user_id"].is_null());
    assert!(detail["refund_reference"].is_null());
    assert_eq!(detail["refund_status"], "done", "the state itself stands: {detail}");

    // Unknown id -> 404; the buyer may not read the detail.
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/return-requests/00000000-0000-0000-0000-000000000000",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown detail: {body}");
    let uri = format!("/v1/admin/return-requests/{return_id}");
    let (status, body) = call(&app, Method::GET, &uri, None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer detail: {body}");
}
