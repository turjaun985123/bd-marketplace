//! Admin users remake, file C: the buyer-risk visibility —
//! the Wave 17 shield's verdict surfaced on the admin list,
//! the summary's risk population, the risk filter, and the
//! detail's risk block, all against a REAL returns fixture.
//!
//! The fixture walks the buyer-return receipt path (buy →
//! deliver via the dev courier → return request → seller
//! approve → seller received), because `received` is the
//! transition that sets `sub_orders.status = 'returned'`,
//! which is what the shield counts. (The manual-courier RTO
//! walk does NOT work here: it passes through `delivered`,
//! and the sub-order table has no delivered → returned
//! edge, so that sub-order would count as delivered.)
//!
//! Target buyer: 4 delivered, 2 converted to returns →
//! delivered 2, returned_rto 2, rate 5000 bps →
//! requires_advance TRUE, level high. Control buyer: 3
//! delivered, 1 converted → delivered 2, returned_rto 1,
//! rate 3333 bps → requires_advance FALSE, level medium.
//! Every number is cross-pinned against the seller
//! buyer-risk endpoint (the same canonical aggregate), so
//! the admin surface can never disagree with the seller's.
//!
//! All deliveries are built BEFORE any return is opened:
//! checkout evaluates the shield at order time.
//!
//! The small helpers are copied from the Wave 9 / admin
//! returns tests on purpose. Gated on `DATABASE_URL`.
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

/// The caller's own user id, via /v1/auth/me.
async fn me_id(app: &Router, token: &str) -> String {
    let (status, body) = call(app, Method::GET, "/v1/auth/me", None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
    body["id"].as_str().expect("user id").to_string()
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
/// through the DEV courier; returns (order id, sub-order id,
/// grand total poisha).
async fn buy_and_deliver(
    app: &Router,
    buyer: &str,
    buyer_phone: &str,
    seller: &str,
    product_id: &str,
) -> (String, String, i64) {
    add_to_cart(app, buyer, product_id, 1).await;
    let order = checkout_cod(app, buyer, buyer_phone).await;
    let order_id = order["id"].as_str().expect("order id").to_string();
    let sub_order_id = order["sub_orders"][0]["id"]
        .as_str()
        .expect("sub-order id")
        .to_string();
    let grand_total = order["grand_total_poisha"]
        .as_i64()
        .expect("grand total");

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
    (order_id, sub_order_id, grand_total)
}

/// Ask for a return and assert it was created; returns the return id.
async fn make_return(app: &Router, buyer: &str, sub_order_id: &str) -> String {
    let uri = format!("/v1/buyer/sub-orders/{sub_order_id}/return-request");
    let (status, body) = call(
        app,
        Method::POST,
        &uri,
        Some(json!({ "reason": "পণ্যে ত্রুটি আছে" })),
        Some(buyer),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create return: {body}");
    body["id"].as_str().expect("return id").to_string()
}

/// Seller approves a return request.
async fn approve_return(app: &Router, seller: &str, return_id: &str) {
    let uri = format!("/v1/seller/return-requests/{return_id}/approve");
    let (status, body) = call(app, Method::POST, &uri, Some(json!({})), Some(seller)).await;
    assert_eq!(status, StatusCode::OK, "approve return: {body}");
}

/// Seller marks a return received — THE transition that
/// sets the sub-order to `returned`.
async fn receive_return(app: &Router, seller: &str, return_id: &str) {
    let uri = format!("/v1/seller/return-requests/{return_id}/received");
    let (status, body) = call(app, Method::POST, &uri, None, Some(seller)).await;
    assert_eq!(status, StatusCode::OK, "receive return: {body}");
}

/// Convert one delivered sub-order into a received return.
async fn convert_to_return(app: &Router, buyer: &str, seller: &str, sub_order_id: &str) {
    let return_id = make_return(app, buyer, sub_order_id).await;
    approve_return(app, seller, &return_id).await;
    receive_return(app, seller, &return_id).await;
}

/// GET the admin user list with a raw query string; returns the body.
async fn admin_list(app: &Router, admin: &str, qs: &str) -> Value {
    let uri = format!("/v1/admin/users?{qs}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list {qs}: {body}");
    body
}

/// GET one admin user detail; returns the body.
async fn admin_detail(app: &Router, admin: &str, user_id: &str) -> Value {
    let uri = format!("/v1/admin/users/{user_id}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin user detail: {body}");
    body
}

/// The seller buyer-risk lookup for one phone (the canonical
/// aggregate's own surface — the cross-pin target).
async fn seller_risk(app: &Router, seller: &str, phone_local: &str) -> Value {
    let uri = format!("/v1/seller/buyer-risk?phone={phone_local}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(seller)).await;
    assert_eq!(status, StatusCode::OK, "seller buyer-risk: {body}");
    body
}

/// The row of one user in a list body, found by id.
fn row_of<'a>(list: &'a Value, user_id: &str) -> &'a Value {
    list["items"]
        .as_array()
        .expect("items array")
        .iter()
        .find(|item| item["id"] == user_id)
        .expect("user row present")
}

/// Clean slate so the test is re-runnable against the same
/// database (the admin returns superset list — it MUST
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
            eprintln!("DATABASE_URL not set — skipping admin users test");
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

#[tokio::test]
async fn admin_users_risk_visibility_against_real_returns() {
    let Some(pool) = test_pool().await else {
        return;
    };
    truncate(&pool).await;
    let app = dev_app(&pool, "admin-users-c-secret");

    let admin = make_admin(&app, &pool, "01711111111", "+8801711111111").await;
    let seller = login(&app, "01722222222").await;
    let store_id = create_store(&app, &seller, "users-gamma").await;
    let product = create_product(&app, &seller, &store_id, "Risk Product", 100_000, 50).await;
    let target = login(&app, "01644444444").await;
    let control = login(&app, "01933333333").await;
    let target_id = me_id(&app, &target).await;
    let control_id = me_id(&app, &control).await;

    // Build ALL deliveries first (checkout reads the shield
    // at order time), then convert.
    let mut target_subs: Vec<String> = Vec::new();
    let mut target_total = 0i64;
    for _ in 0..4 {
        let (_order, sub, grand) =
            buy_and_deliver(&app, &target, "01644444444", &seller, &product).await;
        target_subs.push(sub);
        target_total += grand;
    }
    let mut control_subs: Vec<String> = Vec::new();
    for _ in 0..3 {
        let (_order, sub, _grand) =
            buy_and_deliver(&app, &control, "01933333333", &seller, &product).await;
        control_subs.push(sub);
    }

    // Convert: target 2 of 4, control 1 of 3.
    convert_to_return(&app, &target, &seller, &target_subs[0]).await;
    convert_to_return(&app, &target, &seller, &target_subs[1]).await;
    convert_to_return(&app, &control, &seller, &control_subs[0]).await;

    // 1. Cross-pin against the seller lookup (the canonical
    // aggregate): the fixture really is what we think it is.
    let risk = seller_risk(&app, &seller, "01644444444").await;
    assert_eq!(risk["found"], true, "target risk: {risk}");
    assert_eq!(risk["total_orders"], 4);
    assert_eq!(risk["delivered"], 2);
    assert_eq!(risk["returned_rto"], 2);
    assert_eq!(risk["buyer_cancelled"], 0);
    assert_eq!(risk["requires_advance"], true);
    assert_eq!(risk["risk_level"], "high");
    let risk = seller_risk(&app, &seller, "01933333333").await;
    assert_eq!(risk["found"], true, "control risk: {risk}");
    assert_eq!(risk["total_orders"], 3);
    assert_eq!(risk["delivered"], 2);
    assert_eq!(risk["returned_rto"], 1);
    assert_eq!(risk["requires_advance"], false);
    assert_eq!(risk["risk_level"], "medium");

    // 2. The admin list rows carry the same verdicts.
    let list = admin_list(&app, &admin, "limit=100").await;
    let target_row = row_of(&list, &target_id);
    assert_eq!(target_row["risk_level"], "high", "target row: {target_row}");
    assert_eq!(target_row["requires_advance"], true);
    assert_eq!(target_row["order_count"], 4);
    let control_row = row_of(&list, &control_id);
    assert_eq!(control_row["risk_level"], "medium", "control row: {control_row}");
    assert_eq!(control_row["requires_advance"], false);
    assert_eq!(control_row["order_count"], 3);

    // 3. The summary counts the forced population: exactly
    // the target buyer.
    assert_eq!(
        list["summary"]["risk_requires_advance"], 1,
        "summary: {}", list["summary"]
    );

    // 4. The risk filter returns exactly that population.
    let forced = admin_list(&app, &admin, "risk=requires_advance").await;
    assert_eq!(forced["total"], 1, "risk filter: {forced}");
    assert_eq!(forced["items"][0]["id"], target_id);

    // 5. The detail risk blocks equal the seller lookup's
    // numbers, and the activity block sums the W27 formula
    // (each order's grand total IS goods − discount +
    // delivery for a single-slice order).
    let detail = admin_detail(&app, &admin, &target_id).await;
    assert_eq!(detail["risk"]["total_orders"], 4, "detail risk: {}", detail["risk"]);
    assert_eq!(detail["risk"]["delivered"], 2);
    assert_eq!(detail["risk"]["returned_rto"], 2);
    assert_eq!(detail["risk"]["buyer_cancelled"], 0);
    assert_eq!(detail["risk"]["risk_level"], "high");
    assert_eq!(detail["risk"]["requires_advance"], true);
    assert_eq!(detail["risk"]["return_rate_bps"], 5000);
    assert_eq!(detail["activity"]["orders_total"], 4);
    assert_eq!(detail["activity"]["orders_cancelled"], 0);
    assert_eq!(detail["activity"]["sub_orders"], 4);
    assert_eq!(
        detail["activity"]["spend_gmv_poisha"], target_total,
        "spend = the four orders' grand totals: {}", detail["activity"]
    );
    assert_eq!(
        detail["activity"]["delivered_spend_poisha"],
        target_total / 2,
        "two of the four equal orders stayed delivered: {}", detail["activity"]
    );

    let control_detail = admin_detail(&app, &admin, &control_id).await;
    assert_eq!(control_detail["risk"]["total_orders"], 3);
    assert_eq!(control_detail["risk"]["delivered"], 2);
    assert_eq!(control_detail["risk"]["returned_rto"], 1);
    assert_eq!(control_detail["risk"]["risk_level"], "medium");
    assert_eq!(control_detail["risk"]["requires_advance"], false);
    assert_eq!(control_detail["risk"]["return_rate_bps"], 3333);
}
