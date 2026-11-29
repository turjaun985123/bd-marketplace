//! Admin analytics remake (surface 19), file C: what a
//! RETURN and a CANCELLATION do to the figures.
//!
//! Canon pinned here:
//! - A delivered slice that comes back drops OUT of
//!   commission (delivered-only, snapshots never
//!   rewritten) but stays IN GMV — GMV is the canonical
//!   committed figure, the same rule the Overview uses;
//!   `status_breakdown` is where the returned share is
//!   visible. Refunds themselves live on the Returns
//!   surface; this surface must not silently net them.
//! - The coupons block follows the Coupons surface's
//!   usage canon: redemptions are written at checkout
//!   and never reversed, so the gross keeps counting a
//!   returned order's and a cancelled order's discount —
//!   and the block now says so, with the cancelled and
//!   returned shares split out and the net beside them.
//!
//! Fixture (hand-computed): one store, one 200_000
//! product, a fixed 20_000 store coupon. Order 1 with
//! the coupon: GMV 200_000 − 20_000 + 6_000 = 186_000;
//! store-coupon commission base 180_000 at 8% = 14_400
//! once delivered. Order 2 with the coupon, cancelled
//! by the buyer while placed.
//!
//! Helpers copied from Wave 9 / Wave 16 on purpose;
//! `call` is instrumented like file A's.
//!
//! Gated on `DATABASE_URL` (skips cleanly without one).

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
        match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => panic!(
                "non-JSON response (status {status}): {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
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

/// Promote a user to admin by SQL — AFTER their first
/// login created the row. Canonical phone form.
async fn promote_admin(pool: &PgPool, canonical_phone: &str) {
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(canonical_phone)
        .execute(pool)
        .await
        .expect("admin promotion lands");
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

/// Checkout the buyer's cart with COD and a coupon code;
/// returns the order.
async fn checkout_with_coupon(app: &Router, token: &str, coupon_code: &str) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": "01999999999",
            "delivery_address": "House 9, Road 3, Khulna",
            "delivery_zone": "inside_dhaka",
            "payment_method": "cod",
            "coupon_code": coupon_code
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

/// Buy one unit of the product (with the coupon) and
/// drive the order to delivered; returns (order, sub id).
async fn buy_and_deliver_with_coupon(
    app: &Router,
    buyer: &str,
    seller: &str,
    product_id: &str,
    coupon_code: &str,
) -> (Value, String) {
    add_to_cart(app, buyer, product_id, 1).await;
    let order = checkout_with_coupon(app, buyer, coupon_code).await;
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
    (order, sub_order_id)
}

/// GET the admin analytics as the admin; asserts 200.
async fn get_analytics(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        "/v1/admin/analytics?days=30",
        None,
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin analytics: {body}");
    body
}

/// The count for one status in a status_breakdown array.
fn breakdown_count(breakdown: &Value, status: &str) -> i64 {
    breakdown
        .as_array()
        .expect("breakdown array")
        .iter()
        .find(|row| row["status"] == status)
        .map(|row| row["count"].as_i64().expect("count"))
        .unwrap_or(0)
}

/// Build the test app (SMS + courier dev modes on), or
/// None when no database is configured.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin analytics C test");
            return None;
        }
    };
    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");
    sqlx::query(
        "TRUNCATE notifications, admin_audit_log, otp_request_log, \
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
    let state = AppState::new(
        Some(pool.clone()),
        "adminanalyticsc-test-secret".to_string(),
        true,
    )
    .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminanalyticsc_return_and_cancel_effects() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let admin = login(&app, "01710000003").await;
    promote_admin(&pool, "+8801710000003").await;
    let seller = login(&app, "01714111111").await;
    let store = create_store(&app, &seller, "ana-c-store").await;
    let product = create_product(&app, &seller, &store, "Returnable Product", 200_000, 10).await;
    let buyer = login(&app, "01914111111").await;

    // The store's fixed ৳200 store coupon.
    let (status, coupon) = call(
        &app,
        Method::POST,
        "/v1/seller/coupons",
        Some(json!({
            "code": "RET200",
            "discount_type": "fixed",
            "discount_value": 20_000
        })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "store coupon: {coupon}");

    // Order 1: bought with the coupon and delivered.
    let (_order, sub_order_id) =
        buy_and_deliver_with_coupon(&app, &buyer, &seller, &product, "RET200").await;

    let analytics = get_analytics(&app, &admin).await;
    let totals = &analytics["totals"];
    assert_eq!(totals["gmv_poisha"], 186_000, "totals: {totals}");
    assert_eq!(totals["commission_poisha"], 14_400, "totals: {totals}");
    assert_eq!(totals["coupons"]["redemptions"], 1, "totals: {totals}");
    assert_eq!(totals["coupons"]["discount_poisha"], 20_000, "totals: {totals}");
    assert_eq!(totals["coupons"]["cancelled_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["returned_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["coupons"]["net_discount_poisha"], 20_000, "totals: {totals}");
    assert_eq!(breakdown_count(&analytics["status_breakdown"], "delivered"), 1);

    // The buyer returns it; the seller approves and marks
    // it received — the sub-order flips to `returned`.
    let uri = format!("/v1/buyer/sub-orders/{sub_order_id}/return-request");
    let (status, request) = call(
        &app,
        Method::POST,
        &uri,
        Some(json!({ "reason": "পণ্য ত্রুটিপূর্ণ" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "return request: {request}");
    let return_id = request["id"].as_str().expect("return id").to_string();

    let uri = format!("/v1/seller/return-requests/{return_id}/approve");
    let (status, approved) = call(
        &app,
        Method::POST,
        &uri,
        Some(json!({ "note": "ফেরত পাঠিয়ে দিন" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "approve return: {approved}");

    let uri = format!("/v1/seller/return-requests/{return_id}/received");
    let (status, received) = call(&app, Method::POST, &uri, None, Some(&seller)).await;
    assert_eq!(status, StatusCode::OK, "receive return: {received}");

    // After the return: commission drops to zero, GMV
    // keeps the slice (canon), the breakdown shows the
    // return, and the coupon's discount moves from net
    // to the returned share — the gross never moves.
    let analytics = get_analytics(&app, &admin).await;
    let totals = &analytics["totals"];
    assert_eq!(totals["commission_poisha"], 0, "totals: {totals}");
    assert_eq!(totals["gmv_poisha"], 186_000, "totals: {totals}");
    assert_eq!(breakdown_count(&analytics["status_breakdown"], "delivered"), 0);
    assert_eq!(breakdown_count(&analytics["status_breakdown"], "returned"), 1);
    assert_eq!(totals["coupons"]["redemptions"], 1, "totals: {totals}");
    assert_eq!(totals["coupons"]["discount_poisha"], 20_000, "totals: {totals}");
    assert_eq!(totals["coupons"]["returned_discount_poisha"], 20_000, "totals: {totals}");
    assert_eq!(totals["coupons"]["net_discount_poisha"], 0, "totals: {totals}");

    // Order 2: bought with the coupon, cancelled by the
    // buyer while still placed.
    add_to_cart(&app, &buyer, &product, 1).await;
    let order2 = checkout_with_coupon(&app, &buyer, "RET200").await;
    let order2_id = order2["id"].as_str().expect("order 2 id").to_string();
    let uri = format!("/v1/orders/{order2_id}/cancel");
    let (status, cancelled) = call(&app, Method::POST, &uri, None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::OK, "buyer cancel: {cancelled}");

    // The cancelled order's discount joins the gross and
    // the cancelled share; GMV and the daily order count
    // still see only order 1 (returned counts as a live
    // slice for the daily population; cancelled does not).
    let analytics = get_analytics(&app, &admin).await;
    let totals = &analytics["totals"];
    assert_eq!(totals["orders"], 2, "totals: {totals}");
    assert_eq!(totals["sub_orders"], 2, "totals: {totals}");
    assert_eq!(totals["gmv_poisha"], 186_000, "totals: {totals}");
    assert_eq!(totals["coupons"]["redemptions"], 2, "totals: {totals}");
    assert_eq!(totals["coupons"]["discount_poisha"], 40_000, "totals: {totals}");
    assert_eq!(totals["coupons"]["cancelled_redemptions"], 1, "totals: {totals}");
    assert_eq!(totals["coupons"]["cancelled_discount_poisha"], 20_000, "totals: {totals}");
    assert_eq!(totals["coupons"]["returned_discount_poisha"], 20_000, "totals: {totals}");
    assert_eq!(totals["coupons"]["net_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(breakdown_count(&analytics["status_breakdown"], "cancelled"), 1);
    let daily = analytics["daily"].as_array().expect("daily");
    let today = &daily[daily.len() - 1];
    assert_eq!(today["orders"], 1, "today: {today}");
    assert_eq!(today["gmv_poisha"], 186_000, "today: {today}");
}
