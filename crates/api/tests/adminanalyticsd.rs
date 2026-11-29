//! Admin analytics remake (surface 19), file D: the
//! window's edges and the payouts block's stage flows.
//!
//! Window pins:
//! - A delivered order 8 days old is invisible at
//!   `days=7` and fully visible at `days=30` (the window
//!   is the last N Asia/Dhaka days including today).
//! - The same order FUTURE-dated by a day is invisible
//!   even at `days=30`: the remake closed the window at
//!   the top (start of tomorrow, Dhaka). Pre-remake, the
//!   totals had no upper bound, so a future-dated row
//!   inflated them while appearing in no daily bucket.
//!
//! Payout pins (the block is now event flows, not a
//! created cohort read through current status):
//! - A request counts in `requested_*` at creation and
//!   STAYS there after approval and payment — the stages
//!   are separate flows, keyed on their own stamps.
//! - Approval lands in `approved_poisha`, payment in
//!   `paid_poisha` — including the decisive case the old
//!   derivation could never show: backdate the request's
//!   creation 40 days (outside a 30-day window) while its
//!   `paid_at` is today, and the payment still counts in
//!   the window where the money actually moved, while
//!   the request itself no longer counts as created
//!   there.
//!
//! Helpers copied from Wave 9 / the payouts remake on
//! purpose; `call` is instrumented like file A's.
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

/// Checkout the buyer's current cart with COD; returns the order.
async fn checkout_cod(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": "01999999999",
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

/// Buy one unit of the product and drive the order all
/// the way to delivered through the DEV courier.
async fn buy_and_deliver(app: &Router, buyer: &str, seller: &str, product_id: &str) {
    add_to_cart(app, buyer, product_id, 1).await;
    let order = checkout_cod(app, buyer).await;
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
}

/// GET the admin analytics for a URI as the admin; asserts 200.
async fn get_analytics(app: &Router, token: &str, uri: &str) -> Value {
    let (status, body) = call(app, Method::GET, uri, None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "admin analytics {uri}: {body}");
    body
}

/// Shift every order + sub-order creation time by a SQL
/// interval expression (e.g. "- interval '8 days'").
async fn shift_order_creation(pool: &PgPool, shift: &str) {
    sqlx::query(&format!("UPDATE sub_orders SET created_at = now() {shift}"))
        .execute(pool)
        .await
        .expect("shift sub-order creation");
    sqlx::query(&format!("UPDATE orders SET created_at = now() {shift}"))
        .execute(pool)
        .await
        .expect("shift order creation");
}

/// Build the test app (SMS + courier dev modes on), or
/// None when no database is configured.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin analytics D test");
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
        "adminanalyticsd-test-secret".to_string(),
        true,
    )
    .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminanalyticsd_window_edges_and_payout_stage_flows() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let admin = login(&app, "01710000004").await;
    promote_admin(&pool, "+8801710000004").await;
    let seller = login(&app, "01715111111").await;
    let store = create_store(&app, &seller, "ana-d-store").await;
    // A delivered unit of 200_000: commission 16_000,
    // GMV 206_000 (goods + inside-Dhaka delivery 6_000),
    // seller earnings 184_000.
    let product = create_product(&app, &seller, &store, "Window Product", 200_000, 10).await;
    let buyer = login(&app, "01915111111").await;
    buy_and_deliver(&app, &buyer, &seller, &product).await;

    // Baseline at 30 days.
    let analytics = get_analytics(&app, &admin, "/v1/admin/analytics?days=30").await;
    assert_eq!(analytics["totals"]["commission_poisha"], 16_000, "analytics: {analytics}");
    assert_eq!(analytics["totals"]["gmv_poisha"], 206_000, "analytics: {analytics}");
    assert_eq!(analytics["totals"]["orders"], 1, "analytics: {analytics}");

    // Eight days old: outside a 7-day window, inside 30.
    shift_order_creation(&pool, "- interval '8 days'").await;
    let week = get_analytics(&app, &admin, "/v1/admin/analytics?days=7").await;
    assert_eq!(week["totals"]["commission_poisha"], 0, "week: {week}");
    assert_eq!(week["totals"]["gmv_poisha"], 0, "week: {week}");
    assert_eq!(week["totals"]["orders"], 0, "week: {week}");
    assert_eq!(week["totals"]["sub_orders"], 0, "week: {week}");
    let month = get_analytics(&app, &admin, "/v1/admin/analytics?days=30").await;
    assert_eq!(month["totals"]["commission_poisha"], 16_000, "month: {month}");
    assert_eq!(month["totals"]["gmv_poisha"], 206_000, "month: {month}");
    assert_eq!(month["totals"]["orders"], 1, "month: {month}");

    // Future-dated by a day: the closed window excludes
    // it from the totals (and it is in no daily bucket).
    shift_order_creation(&pool, "+ interval '1 day'").await;
    let future = get_analytics(&app, &admin, "/v1/admin/analytics?days=30").await;
    assert_eq!(future["totals"]["commission_poisha"], 0, "future: {future}");
    assert_eq!(future["totals"]["gmv_poisha"], 0, "future: {future}");
    assert_eq!(future["totals"]["orders"], 0, "future: {future}");
    assert_eq!(future["totals"]["sub_orders"], 0, "future: {future}");
    shift_order_creation(&pool, "").await;

    // --- Payout stage flows --------------------------------
    // The seller saves a bKash payout account and requests
    // 100_000 of the 184_000 earned.
    let (status, account) = call(
        &app,
        Method::PUT,
        "/v1/seller/payout-account",
        Some(json!({
            "method": "bkash",
            "account_name": "Window Seller",
            "account_number": "01715111111"
        })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "payout account: {account}");

    let (status, payout) = call(
        &app,
        Method::POST,
        "/v1/seller/payouts",
        Some(json!({ "amount_poisha": 100_000 })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "request payout: {payout}");
    let payout_id = payout["id"].as_str().expect("payout id").to_string();

    let analytics = get_analytics(&app, &admin, "/v1/admin/analytics?days=30").await;
    let payouts = &analytics["totals"]["payouts"];
    assert_eq!(payouts["requested_count"], 1, "payouts: {payouts}");
    assert_eq!(payouts["requested_poisha"], 100_000, "payouts: {payouts}");
    assert_eq!(payouts["approved_poisha"], 0, "payouts: {payouts}");
    assert_eq!(payouts["paid_poisha"], 0, "payouts: {payouts}");
    assert_eq!(payouts["rejected_poisha"], 0, "payouts: {payouts}");

    // Approve: the request STAYS in requested_* (creation
    // flow) and the approval lands in its own flow.
    let uri = format!("/v1/admin/payouts/{payout_id}/approve");
    let (status, body) = call(&app, Method::POST, &uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "approve payout: {body}");

    let analytics = get_analytics(&app, &admin, "/v1/admin/analytics?days=30").await;
    let payouts = &analytics["totals"]["payouts"];
    assert_eq!(payouts["requested_count"], 1, "payouts: {payouts}");
    assert_eq!(payouts["requested_poisha"], 100_000, "payouts: {payouts}");
    assert_eq!(payouts["approved_poisha"], 100_000, "payouts: {payouts}");
    assert_eq!(payouts["paid_poisha"], 0, "payouts: {payouts}");

    // Mark paid (earnings 184_000 cover the 100_000): the
    // payment lands in paid_poisha; the approval stays in
    // approved_poisha — each stage counted when it happened.
    let uri = format!("/v1/admin/payouts/{payout_id}/mark-paid");
    let (status, body) = call(
        &app,
        Method::POST,
        &uri,
        Some(json!({ "payment_reference": "TXN-D-001" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "mark paid: {body}");

    let analytics = get_analytics(&app, &admin, "/v1/admin/analytics?days=30").await;
    let payouts = &analytics["totals"]["payouts"];
    assert_eq!(payouts["requested_count"], 1, "payouts: {payouts}");
    assert_eq!(payouts["approved_poisha"], 100_000, "payouts: {payouts}");
    assert_eq!(payouts["paid_poisha"], 100_000, "payouts: {payouts}");
    assert_eq!(payouts["rejected_poisha"], 0, "payouts: {payouts}");

    // The decisive case: the request was CREATED 40 days
    // ago (outside the window) but approved and paid
    // today. The old derivation (status + created_at)
    // showed the payment nowhere; the stage flows show
    // the money that moved in this window.
    sqlx::query("UPDATE payouts SET created_at = now() - interval '40 days'")
        .execute(&pool)
        .await
        .expect("backdate payout creation");
    let analytics = get_analytics(&app, &admin, "/v1/admin/analytics?days=30").await;
    let payouts = &analytics["totals"]["payouts"];
    assert_eq!(payouts["requested_count"], 0, "payouts: {payouts}");
    assert_eq!(payouts["requested_poisha"], 0, "payouts: {payouts}");
    assert_eq!(payouts["approved_poisha"], 100_000, "payouts: {payouts}");
    assert_eq!(payouts["paid_poisha"], 100_000, "payouts: {payouts}");
}
