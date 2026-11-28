//! Admin returns remake, file H: the stranded-advances
//! queue on the returns surface IS the shipments
//! definition — one population, two views.
//!
//! The fixture is the Shipments remake's Flow 3, verbatim
//! in shape: a buyer pays the 41_200 advance on a 206_000
//! order (bkash, settled through the dev simulator), the
//! parcel is booked manual and walked by hand all the way
//! back to `returned`, and NO return request exists for
//! the sub-order — that absence is the population.
//!
//! Pins: the returns stranded endpoint reports
//! {shipments: 1, orders: 1, advance_paid_poisha: 41_200}
//! with the order as its one item; the shipments list
//! summary and the returns list summary carry the SAME
//! aggregate, field for field; the shipment detail flags
//! the parcel stranded. Negative controls: an advance-paid
//! parcel that was DELIVERED (not returned) changes
//! nothing, and a plain-COD parcel walked to `returned`
//! changes nothing (no advance was ever paid on it).
//!
//! The definition's third exclusion — a returned parcel
//! WITH a return-request row — is not constructible
//! through the API (a sub-order cannot be both
//! buyer-returned and courier-RTO), so it is not faked
//! here; the SQL carries it, as the shipments file noted.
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

use payments::PaymentsConfig;

/// Checkout COD with a bkash advance method (the Wave 17
/// enforcement path on a payments-dev app).
async fn checkout_advance(app: &Router, token: &str, delivery_phone: &str) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": delivery_phone,
            "delivery_address": "House 9, Road 3, Khulna",
            "delivery_zone": "inside_dhaka",
            "payment_method": "cod",
            "advance_method": "bkash"
        })),
        Some(token),
    )
    .await
}

/// Book a shipment for a confirmed sub-order; returns the view.
async fn book_shipment(app: &Router, auth: &str, sub_order_id: &str, body: Value) -> Value {
    let uri = format!("/v1/seller/sub-orders/{sub_order_id}/shipment");
    let (status, booked) = call(app, Method::POST, &uri, Some(body), Some(auth)).await;
    assert_eq!(status, StatusCode::CREATED, "book shipment: {booked}");
    booked
}

/// Move a manual shipment by seller entry.
async fn manual_status(app: &Router, auth: &str, shipment_id: &str, status: &str) {
    let uri = format!("/v1/seller/shipments/{shipment_id}/manual-status");
    let (code, body) = call(
        app,
        Method::POST,
        &uri,
        Some(json!({ "status": status })),
        Some(auth),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "manual status {status}: {body}");
}

/// Walk a manual shipment through the given statuses.
async fn walk_manual(app: &Router, auth: &str, shipment_id: &str, steps: &[&str]) {
    for step in steps {
        manual_status(app, auth, shipment_id, step).await;
    }
}

/// Pay the advance on an advance_pending order through the
/// dev simulator, confirm it, and book it manual.
async fn advance_order_booked(
    app: &Router,
    buyer: &str,
    buyer_phone: &str,
    seller: &str,
    product_id: &str,
) -> (String, String, String) {
    add_to_cart(app, buyer, product_id, 1).await;
    let (status, order) = checkout_advance(app, buyer, buyer_phone).await;
    assert_eq!(status, StatusCode::CREATED, "advance checkout: {order}");
    assert_eq!(order["payment_status"], "advance_pending");
    assert_eq!(order["advance_required_poisha"], 41_200);
    let order_id = order["id"].as_str().expect("order id").to_string();
    let payment_id = order["payment"]["id"].as_str().expect("payment id").to_string();
    let sub_order_id = order["sub_orders"][0]["id"].as_str().expect("sub-order id").to_string();
    let uri = format!("/v1/payments/{payment_id}/dev-simulate-success");
    let (status, body) = call(app, Method::POST, &uri, Some(json!({})), Some(buyer)).await;
    assert_eq!(status, StatusCode::OK, "dev simulate: {body}");
    let (status, body) = set_sub_order_status(app, seller, &sub_order_id, "confirmed").await;
    assert_eq!(status, StatusCode::OK, "confirm: {body}");
    let booked = book_shipment(
        app,
        seller,
        &sub_order_id,
        json!({ "courier": "manual", "manual_courier": "sundarban" }),
    )
    .await;
    let shipment_id = booked["id"].as_str().expect("shipment id").to_string();
    (order_id, sub_order_id, shipment_id)
}

/// The stranded aggregate as the returns endpoint reports it.
async fn stranded_summary(app: &Router, admin: &str) -> Value {
    let (status, body) = call(app, Method::GET, "/v1/admin/stranded-advances", None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "stranded list: {body}");
    body
}

#[tokio::test]
async fn admin_returns_stranded_matches_shipments_definition() {
    let Some(pool) = test_pool().await else { return };
    truncate(&pool).await;
    let state = AppState::new(Some(pool.clone()), "adminreturnsh-test-secret".to_string(), true)
        .with_payments_config(PaymentsConfig {
            dev_mode: true,
            dev_secret: "adminreturnsh-dev-secret".to_string(),
            ..PaymentsConfig::default()
        })
        .with_couriers_config(CouriersConfig {
            dev_mode: true,
            ..CouriersConfig::default()
        });
    let app = build_app(state);

    let admin = make_admin(&app, &pool, "01711111116", "+8801711111116").await;
    let seller = login(&app, "01722222229").await;
    let store = create_store(&app, &seller, "returns-h-stranded").await;
    let product = create_product(&app, &seller, &store, "Returns H Product", 200_000, 20).await;

    // The stranded fixture: advance paid, parcel walked
    // all the way back by hand.
    let buyer = login(&app, "01999999994").await;
    let (order_id, sub_order_id, shipment_id) =
        advance_order_booked(&app, &buyer, "01999999994", &seller, &product).await;
    walk_manual(
        &app,
        &seller,
        &shipment_id,
        &["picked_up", "in_transit", "out_for_delivery", "delivered", "return_in_transit", "returned"],
    )
    .await;

    // No return request exists for the sub-order — that
    // absence IS the population.
    let return_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM return_requests WHERE sub_order_id = $1::uuid",
    )
    .bind(&sub_order_id)
    .fetch_one(&pool)
    .await
    .expect("count return requests");
    assert_eq!(return_rows, 0);

    // The returns surface's stranded queue.
    let stranded = stranded_summary(&app, &admin).await;
    assert_eq!(stranded["summary"]["shipments"], 1, "one stranded parcel: {stranded}");
    assert_eq!(stranded["summary"]["orders"], 1);
    assert_eq!(stranded["summary"]["advance_paid_poisha"], 41_200);
    assert_eq!(stranded["total"], 1);
    let items = stranded["items"].as_array().expect("stranded items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["order_id"], order_id);
    assert_eq!(items[0]["advance_paid_poisha"], 41_200);
    assert_eq!(items[0]["advance_required_poisha"], 41_200);
    assert_eq!(items[0]["grand_total_poisha"], 206_000);
    assert_eq!(items[0]["stranded_shipments"], 1);
    assert_eq!(items[0]["store_slugs"], json!(["returns-h-stranded"]));
    assert_eq!(items[0]["buyer_phone_masked"], "019****994");
    assert!(items[0]["oldest_age_secs"].as_i64().expect("age") >= 0);

    // Cross-pin: the shipments summary and the returns
    // list summary carry the SAME aggregate object.
    let (status, shipments) = call(&app, Method::GET, "/v1/admin/shipments", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "shipments list: {shipments}");
    assert_eq!(
        shipments["summary"]["advance_stranded"], stranded["summary"],
        "shipments and returns must agree on the stranded aggregate"
    );
    let (status, returns) = call(&app, Method::GET, "/v1/admin/return-requests", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "returns list: {returns}");
    assert_eq!(returns["summary"]["advance_stranded"], stranded["summary"]);

    // The shipment detail flags the same parcel.
    let uri = format!("/v1/admin/shipments/{shipment_id}");
    let (status, detail) = call(&app, Method::GET, &uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "shipment detail: {detail}");
    assert_eq!(detail["advance_stranded"], true);
    assert_eq!(detail["advance_paid_poisha"], 41_200);
    assert!(detail["return_request"].is_null(), "no return request: {detail}");

    // Negative control 1: an advance-paid parcel that was
    // DELIVERED (not returned) is not stranded.
    let buyer2 = login(&app, "01999999995").await;
    let (_, _, shipment2) = advance_order_booked(&app, &buyer2, "01999999995", &seller, &product).await;
    walk_manual(&app, &seller, &shipment2, &["picked_up", "in_transit", "out_for_delivery", "delivered"]).await;
    let stranded = stranded_summary(&app, &admin).await;
    assert_eq!(stranded["summary"]["shipments"], 1, "delivered is not stranded: {stranded}");
    assert_eq!(stranded["summary"]["orders"], 1);
    assert_eq!(stranded["summary"]["advance_paid_poisha"], 41_200);

    // Negative control 2: a plain-COD parcel walked to
    // `returned` paid no advance — not stranded either.
    let cheap = create_product(&app, &seller, &store, "Returns H Cheap", 100_000, 20).await;
    let buyer3 = login(&app, "01999999996").await;
    let (_, sub3) = buy_and_deliver_setup_cod(&app, &buyer3, &seller, &cheap).await;
    let booked = book_shipment(
        &app,
        &seller,
        &sub3,
        json!({ "courier": "manual", "manual_courier": "sundarban" }),
    )
    .await;
    let shipment3 = booked["id"].as_str().expect("shipment 3 id").to_string();
    walk_manual(
        &app,
        &seller,
        &shipment3,
        &["picked_up", "in_transit", "out_for_delivery", "delivered", "return_in_transit", "returned"],
    )
    .await;
    let stranded = stranded_summary(&app, &admin).await;
    assert_eq!(stranded["summary"]["shipments"], 1, "a COD RTO strands nothing: {stranded}");
    assert_eq!(stranded["summary"]["orders"], 1);
    assert_eq!(stranded["summary"]["advance_paid_poisha"], 41_200);
    assert_eq!(stranded["items"].as_array().expect("items").len(), 1);
}

/// Place a plain COD order and confirm it (no shipment
/// yet); returns (order id, sub-order id). The product is
/// priced under the advance threshold, so even on the
/// payments-dev app this is a plain COD checkout.
async fn buy_and_deliver_setup_cod(
    app: &Router,
    buyer: &str,
    seller: &str,
    product_id: &str,
) -> (String, String) {
    add_to_cart(app, buyer, product_id, 1).await;
    let (status, order) = call(
        app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": "01999999996",
            "delivery_address": "House 9, Road 3, Khulna",
            "delivery_zone": "inside_dhaka",
            "payment_method": "cod"
        })),
        Some(buyer),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "cod checkout: {order}");
    assert_eq!(order["advance_paid_poisha"], 0, "no advance on this order");
    let order_id = order["id"].as_str().expect("order id").to_string();
    let sub_order_id = order["sub_orders"][0]["id"].as_str().expect("sub-order id").to_string();
    let (status, body) = set_sub_order_status(app, seller, &sub_order_id, "confirmed").await;
    assert_eq!(status, StatusCode::OK, "confirm: {body}");
    (order_id, sub_order_id)
}
