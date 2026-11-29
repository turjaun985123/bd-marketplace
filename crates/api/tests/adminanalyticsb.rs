//! Admin analytics remake (surface 19), file B: THE
//! gift-card commission pin.
//!
//! The pre-remake admin commission recomputed
//! SUM(goods − discount − seller_payout) over delivered
//! sub-orders and claimed it equalled the stored
//! `commission_poisha` snapshots. Since Wave 60 the
//! payout snapshot also nets out the gift-card
//! redemption, so the recompute returned commission +
//! gift-card value. This fixture is the Wave 60 worked
//! example, hand-computed:
//!
//! - Store A: goods 200_000, store coupon 20_000, gift
//!   card 50_000 → commission base 130_000 at 8% →
//!   snapshot commission 10_400, payout 119_600. The old
//!   recompute would report 200_000 − 20_000 − 119_600 =
//!   60_400 for this slice alone.
//! - Store B: goods 245_000, no coupon, no card →
//!   snapshot commission 19_600, payout 225_400.
//!
//! Canonical platform commission once both slices are
//! delivered: 10_400 + 19_600 = 30_000. The old formula
//! would have reported 80_000. The test also pins the
//! GMV bridge identity (GMV − gift card − loyalty =
//! buyer payable = the order's grand total) and the
//! agreement with the Overview's all-time
//! `commission_earned_poisha` for the same world.
//!
//! Helpers copied from Wave 9 / Wave 60 on purpose;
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

/// Drive one sub-order to delivered through the DEV
/// courier, as its own seller.
async fn deliver_sub_order(app: &Router, seller: &str, sub_order_id: &str) {
    let (status, body) = set_sub_order_status(app, seller, sub_order_id, "confirmed").await;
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

/// Issue one gift card for the caller's store; returns the code.
async fn issue_card(app: &Router, token: &str, amount_poisha: i64) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/seller/gift-cards",
        Some(json!({ "amount_poisha": amount_poisha })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "issue card: {body}");
    body["cards"][0]["code"]
        .as_str()
        .expect("full code shown once")
        .to_string()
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

/// Build the test app (SMS + courier dev modes on), or
/// None when no database is configured.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin analytics B test");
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
        "adminanalyticsb-test-secret".to_string(),
        true,
    )
    .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminanalyticsb_gift_card_commission_is_the_snapshot_sum() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let admin = login(&app, "01710000002").await;
    promote_admin(&pool, "+8801710000002").await;
    let seller_a = login(&app, "01711111112").await;
    let seller_b = login(&app, "01722222223").await;
    let buyer = login(&app, "01733333334").await;
    let store_a = create_store(&app, &seller_a, "ana-b-alpha").await;
    let store_b = create_store(&app, &seller_b, "ana-b-beta").await;
    let product_a = create_product(&app, &seller_a, &store_a, "Alpha Widget", 200_000, 10).await;
    let product_b = create_product(&app, &seller_b, &store_b, "Beta Gadget", 245_000, 10).await;

    // Store A's fixed ৳200 store coupon.
    let (status, coupon) = call(
        &app,
        Method::POST,
        "/v1/seller/coupons",
        Some(json!({
            "code": "ANA200",
            "discount_type": "fixed",
            "discount_value": 20_000
        })),
        Some(&seller_a),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "store coupon: {coupon}");

    // Store A's ৳500 gift card.
    let code = issue_card(&app, &seller_a, 50_000).await;

    // One order, both stores, coupon + card on A.
    add_to_cart(&app, &buyer, &product_a, 1).await;
    add_to_cart(&app, &buyer, &product_b, 1).await;
    let (status, order) = call(
        &app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": "01999999999",
            "delivery_address": "House 9, Road 3, Dhaka",
            "delivery_zone": "inside_dhaka",
            "payment_method": "cod",
            "coupon_code": "ANA200",
            "gift_card_code": code
        })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "checkout: {order}");
    // The order's own snapshots are the hand-computed ones.
    assert_eq!(order["grand_total_poisha"], 387_000, "order: {order}");
    let subs = order["sub_orders"].as_array().expect("sub-orders");
    let sub_a = subs
        .iter()
        .find(|sub| sub["store_id"] == store_a)
        .expect("sub-order A");
    assert_eq!(sub_a["commission_poisha"], 10_400, "sub A: {sub_a}");
    assert_eq!(sub_a["seller_payout_poisha"], 119_600, "sub A: {sub_a}");
    let sub_b = subs
        .iter()
        .find(|sub| sub["store_id"] == store_b)
        .expect("sub-order B");
    assert_eq!(sub_b["commission_poisha"], 19_600, "sub B: {sub_b}");
    let sub_a_id = sub_a["id"].as_str().expect("sub A id").to_string();
    let sub_b_id = sub_b["id"].as_str().expect("sub B id").to_string();

    // Before delivery, commission is zero (delivered-only).
    let analytics = get_analytics(&app, &admin).await;
    assert_eq!(analytics["totals"]["commission_poisha"], 0, "analytics: {analytics}");

    deliver_sub_order(&app, &seller_a, &sub_a_id).await;
    deliver_sub_order(&app, &seller_b, &sub_b_id).await;

    let analytics = get_analytics(&app, &admin).await;
    let totals = &analytics["totals"];
    // THE PIN: the snapshot sum 30_000 — not the 80_000
    // the pre-remake recompute reported for this world.
    assert_eq!(totals["commission_poisha"], 30_000, "totals: {totals}");
    // GMV by the canonical formula, and the bridge closes:
    // GMV − gift card − loyalty = the order's grand total.
    assert_eq!(totals["gmv_poisha"], 437_000, "totals: {totals}");
    assert_eq!(totals["gift_card_discount_poisha"], 50_000, "totals: {totals}");
    assert_eq!(totals["loyalty_discount_poisha"], 0, "totals: {totals}");
    assert_eq!(
        totals["gmv_poisha"].as_i64().expect("gmv")
            - totals["gift_card_discount_poisha"].as_i64().expect("gift")
            - totals["loyalty_discount_poisha"].as_i64().expect("loyalty"),
        387_000,
        "totals: {totals}"
    );
    assert_eq!(totals["orders"], 1, "totals: {totals}");
    assert_eq!(totals["sub_orders"], 2, "totals: {totals}");

    // The daily bucket and the status breakdown agree.
    let daily = analytics["daily"].as_array().expect("daily");
    let today = &daily[daily.len() - 1];
    assert_eq!(today["orders"], 1, "today: {today}");
    assert_eq!(today["gmv_poisha"], 437_000, "today: {today}");
    let breakdown = analytics["status_breakdown"].as_array().expect("breakdown");
    assert_eq!(breakdown.len(), 1, "breakdown: {breakdown:?}");
    assert_eq!(breakdown[0]["status"], "delivered");
    assert_eq!(breakdown[0]["count"], 2);

    // Top stores: B (251_000) ahead of A (186_000), both
    // carrying their current status.
    let top = analytics["top_stores"].as_array().expect("top stores");
    assert_eq!(top.len(), 2, "top: {top:?}");
    assert_eq!(top[0]["store_id"], store_b, "top: {top:?}");
    assert_eq!(top[0]["gmv_poisha"], 251_000, "top: {top:?}");
    assert_eq!(top[0]["status"], "active", "top: {top:?}");
    assert_eq!(top[1]["store_id"], store_a, "top: {top:?}");
    assert_eq!(top[1]["gmv_poisha"], 186_000, "top: {top:?}");

    // Cross-surface agreement: the Overview's all-time
    // earned commission for the same world is the same
    // 30_000 — analytics and Overview no longer disagree.
    let (status, overview) = call(
        &app,
        Method::GET,
        "/v1/admin/overview",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "overview: {overview}");
    assert_eq!(
        overview["commission_earned_poisha"], 30_000,
        "overview: {overview}"
    );
}
