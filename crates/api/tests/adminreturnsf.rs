//! Admin returns remake, file F: refund-done's refusal
//! shapes — every one writes NOTHING.
//!
//! Pins: on a pending cash refund, a missing or invalid
//! payment reference is a 400 (no body, empty body, null,
//! empty, whitespace-only, too short, too long, non-ASCII,
//! control characters) and the return row, the audit log
//! and the buyer's notifications are byte-identical
//! afterwards; a padded reference is stored TRIMMED; a
//! valid reference on a not-yet-received return is a 409
//! and on an unknown id a 404; and a second refund-done —
//! the double-record — is a 409 that changes nothing: the
//! first reference, the stamps, the single audit row and
//! the single notice all stand.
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

/// The refund-done-relevant state of one return, from SQL:
/// (refund_status, refund_poisha, done-stamp set, done-actor
/// set, stored reference, refund-done audit rows,
/// refund-done notices for the buyer).
#[allow(clippy::type_complexity)]
async fn snap(
    pool: &PgPool,
    return_id: &str,
    buyer_canonical: &str,
) -> (String, Option<i64>, bool, bool, Option<String>, i64, i64) {
    let row: (String, Option<i64>, bool, bool, Option<String>) = sqlx::query_as(
        "SELECT refund_status, refund_poisha, refund_done_at IS NOT NULL, \
         refund_done_by_user_id IS NOT NULL, refund_reference \
         FROM return_requests WHERE id = $1::uuid",
    )
    .bind(return_id)
    .fetch_one(pool)
    .await
    .expect("snapshot row");
    let audit: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE action = 'return.refund_done' AND target_id = $1",
    )
    .bind(return_id)
    .fetch_one(pool)
    .await
    .expect("audit count");
    let notices: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE kind = 'return_refund_done' \
         AND user_id = (SELECT id FROM users WHERE phone = $1)",
    )
    .bind(buyer_canonical)
    .fetch_one(pool)
    .await
    .expect("notice count");
    (row.0, row.1, row.2, row.3, row.4, audit, notices)
}

/// POST refund-done with a raw optional body.
async fn refund_done_raw(
    app: &Router,
    admin: &str,
    return_id: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let uri = format!("/v1/admin/return-requests/{return_id}/refund-done");
    call(app, Method::POST, &uri, body, Some(admin)).await
}

#[tokio::test]
async fn admin_returns_refund_done_refusals() {
    let Some(pool) = test_pool().await else { return };
    truncate(&pool).await;
    let app = dev_app(&pool, "adminreturnsf-test-secret");

    let admin = make_admin(&app, &pool, "01711111118", "+8801711111118").await;
    let seller = login(&app, "01722222233").await;
    let store = create_store(&app, &seller, "returns-f-a").await;
    let product = create_product(&app, &seller, &store, "Returns F Product", 200_000, 50).await;

    // The main fixture: received, 200_000 of cash pending.
    let buyer1 = login(&app, "01811111131").await;
    let (_, _, r_main) = buy_deliver_return(&app, &buyer1, "01811111131", &seller, &product).await;
    approve_return(&app, &seller, &r_main).await;
    receive_return(&app, &seller, &r_main).await;
    // A second pending return, for the trim success.
    let buyer2 = login(&app, "01811111132").await;
    let (_, _, r_trim) = buy_deliver_return(&app, &buyer2, "01811111132", &seller, &product).await;
    approve_return(&app, &seller, &r_trim).await;
    receive_return(&app, &seller, &r_trim).await;
    // A requested return and a rejected return.
    let buyer3 = login(&app, "01811111133").await;
    let (_, _, r_req) = buy_deliver_return(&app, &buyer3, "01811111133", &seller, &product).await;
    let buyer4 = login(&app, "01811111134").await;
    let (_, _, r_rej) = buy_deliver_return(&app, &buyer4, "01811111134", &seller, &product).await;
    reject_return(&app, &seller, &r_rej).await;

    let before = snap(&pool, &r_main, "+8801811111131").await;
    assert_eq!(before.0, "pending");
    assert_eq!(before.1, Some(200_000));
    assert_eq!(before.5, 0, "no audit rows yet");
    assert_eq!(before.6, 0, "no notices yet");

    // Every missing/invalid reference shape -> 400.
    let long_reference = "A".repeat(129);
    let bad_bodies: Vec<Option<Value>> = vec![
        None,
        Some(json!({})),
        Some(json!({ "payment_reference": null })),
        Some(json!({ "payment_reference": "" })),
        Some(json!({ "payment_reference": "   " })),
        Some(json!({ "payment_reference": "AB1" })),
        Some(json!({ "payment_reference": long_reference })),
        Some(json!({ "payment_reference": "বিকাশ১২৩৪" })),
        Some(json!({ "payment_reference": "BKASH\n1234" })),
        Some(json!({ "payment_reference": "BKASH\t1234" })),
    ];
    for body in bad_bodies {
        let (status, resp) = refund_done_raw(&app, &admin, &r_main, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body {body:?}: {resp}");
    }
    let after = snap(&pool, &r_main, "+8801811111131").await;
    assert_eq!(after, before, "the refusals wrote nothing");

    // A padded reference succeeds and is stored trimmed.
    let (status, done) = refund_done_raw(
        &app,
        &admin,
        &r_trim,
        Some(json!({ "payment_reference": "  BKASHF-OK-1  " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "trimmed reference: {done}");
    assert_eq!(done["refund_reference"], "BKASHF-OK-1");
    let trim_snap = snap(&pool, &r_trim, "+8801811111132").await;
    assert_eq!(trim_snap.0, "done");
    assert_eq!(trim_snap.4.as_deref(), Some("BKASHF-OK-1"));
    assert_eq!(trim_snap.5, 1, "one audit row");
    assert_eq!(trim_snap.6, 1, "one notice");

    // State refusals: a valid reference cannot fix them.
    let (status, resp) = refund_done_raw(
        &app,
        &admin,
        &r_req,
        Some(json!({ "payment_reference": "BKASHF-REQ-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "requested return: {resp}");
    let (status, resp) = refund_done_raw(
        &app,
        &admin,
        &r_rej,
        Some(json!({ "payment_reference": "BKASHF-REJ-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "rejected return: {resp}");
    let (status, resp) = refund_done_raw(
        &app,
        &admin,
        "00000000-0000-0000-0000-000000000000",
        Some(json!({ "payment_reference": "BKASHF-UNK-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown return: {resp}");

    // The double-record: a second done on the trimmed
    // return, with a DIFFERENT valid reference, is a 409
    // and the first record stands untouched.
    let (status, resp) = refund_done_raw(
        &app,
        &admin,
        &r_trim,
        Some(json!({ "payment_reference": "BKASHF-OK-2" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "second done: {resp}");
    let final_snap = snap(&pool, &r_trim, "+8801811111132").await;
    assert_eq!(final_snap, trim_snap, "the first record stands");
}
