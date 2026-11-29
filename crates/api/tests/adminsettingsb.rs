//! Admin settings remake, the prospective law: a
//! commission change applies to NEW orders only — an
//! order placed before the change keeps the commission
//! and payout snapshots it was placed with, verified on
//! the stored sub-order rows — and the newly exposed
//! gift-card default validity reaches issuance: a card
//! issued before the change carries the old default, a
//! card issued after carries the new one.
//!
//! Gated on `DATABASE_URL`: without it the test returns
//! early, so a plain local `cargo test` (no database)
//! still passes. CI provides a Postgres 16 service and
//! sets `DATABASE_URL` for the rust job.

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

/// Send one JSON request through the router and return
/// (status, body). A non-JSON response (an extractor
/// rejection is plain text) fails with the status and body
/// printed, so the failure names what actually came back.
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
            Err(error) => panic!(
                "response is JSON ({error}); status {status}; body: {}",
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
/// login (login-before-promote; the phone is canonical).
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

/// The stored money snapshots of an order's single sub-order.
async fn sub_order_money(pool: &PgPool, order_id: &str) -> (i64, i64) {
    sqlx::query_as::<_, (i64, i64)>(
        "SELECT commission_poisha, seller_payout_poisha FROM sub_orders \
         WHERE order_id = $1::uuid",
    )
    .bind(order_id)
    .fetch_one(pool)
    .await
    .expect("sub-order money reads")
}

/// Issue one gift card for the seller's store; returns the card id.
async fn issue_card(app: &Router, token: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/seller/gift-cards",
        Some(json!({ "amount_poisha": 10_000 })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "issue card: {body}");
    body["cards"][0]["id"]
        .as_str()
        .expect("card id")
        .to_string()
}

/// The issued card's validity span in days, from the stored row.
async fn card_validity_days(pool: &PgPool, card_id: &str) -> f64 {
    sqlx::query_scalar::<_, f64>(
        "SELECT (EXTRACT(EPOCH FROM (expires_at - created_at)) / 86400.0)::float8 \
         FROM gift_cards WHERE id = $1::uuid",
    )
    .bind(card_id)
    .fetch_one(pool)
    .await
    .expect("card validity reads")
}

/// PUT a settings patch as the admin; asserts 200.
async fn put_settings(app: &Router, admin: &str, patch: Value) {
    let (status, body) = call(
        app,
        Method::PUT,
        "/v1/admin/settings",
        Some(patch),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "settings save: {body}");
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin settings B test");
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
         payments, order_items, sub_orders, orders, cart_items, carts, products, \
         stores, otp_codes, users CASCADE",
    )
    .execute(&pool)
    .await
    .expect("truncate tables");
    let state = AppState::new(
        Some(pool.clone()),
        "adminsettingsb-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminsettingsb_money_changes_are_prospective() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let admin = login(&app, "01713000203").await;
    promote_admin(&pool, "+8801713000203").await;
    let seller = login(&app, "01713000201").await;
    let store = create_store(&app, &seller, "bsettings-store").await;
    let product = create_product(&app, &seller, &store, "Settings saree", 200_000, 10).await;
    let buyer = login(&app, "01713000202").await;

    // 1. Order A at the default 8%: the sub-order carries
    //    a 16,000-poisha commission snapshot and a
    //    184,000 seller payout.
    add_to_cart(&app, &buyer, &product, 1).await;
    let order_a = checkout_cod(&app, &buyer).await;
    let order_a_id = order_a["id"].as_str().expect("order A id").to_string();
    let (commission, payout) = sub_order_money(&pool, &order_a_id).await;
    assert_eq!(commission, 16_000, "order A commission at 8%");
    assert_eq!(payout, 184_000, "order A payout at 8%");

    // 2. A card issued before any validity change carries
    //    the 365-day default.
    let card_before = issue_card(&app, &seller).await;
    let days = card_validity_days(&pool, &card_before).await;
    assert!(
        (364.0..366.0).contains(&days),
        "default validity is a year, got {days}"
    );

    // 3. The admin raises commission to 10% and cuts the
    //    gift-card default validity to 5 days.
    put_settings(
        &app,
        &admin,
        json!({ "commission_bps": 1000, "gift_card_default_validity_days": 5 }),
    )
    .await;

    // 4. Order A's stored snapshots are untouched.
    let (commission, payout) = sub_order_money(&pool, &order_a_id).await;
    assert_eq!(commission, 16_000, "order A commission survives the change");
    assert_eq!(payout, 184_000, "order A payout survives the change");

    // 5. Order B, placed after the change, snapshots the
    //    new 10% rate.
    add_to_cart(&app, &buyer, &product, 1).await;
    let order_b = checkout_cod(&app, &buyer).await;
    let order_b_id = order_b["id"].as_str().expect("order B id").to_string();
    let (commission, payout) = sub_order_money(&pool, &order_b_id).await;
    assert_eq!(commission, 20_000, "order B commission at 10%");
    assert_eq!(payout, 180_000, "order B payout at 10%");

    // 6. A card issued after the change carries the new
    //    5-day default.
    let card_after = issue_card(&app, &seller).await;
    let days = card_validity_days(&pool, &card_after).await;
    assert!(
        (4.9..5.1).contains(&days),
        "new validity is five days, got {days}"
    );
}
