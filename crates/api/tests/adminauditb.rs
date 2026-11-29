//! Admin audit remake, part B: rows written by REAL admin
//! actions across four families (payout approve + mark-paid,
//! store suspend, notification broadcast) appear in the
//! audit-log list with the correct registry family, the
//! acting admin's masked phone, and their detail — and the
//! list applies the remake's READ-SIDE masking: a
//! phone-shaped payment reference, a phone number inside a
//! free-text suspension note, and a broadcast's announcement
//! text never leave through this viewer, while the STORED
//! rows stay byte-identical (masking is read-side only) and
//! the owning surface's embedded history (the payout
//! detail's `audit_entries`) still shows its own detail
//! verbatim — the masking split is deliberate: this viewer
//! does not rewrite other surfaces' settled displays.
//!
//! All phone numbers are FRESH to this surface: the OTP
//! throttle counts requests per phone across the whole
//! shared test database.
//!
//! Helpers are copied from the Wave 9 / admin payouts tests
//! on purpose, since integration test files stay
//! self-contained. Gated on `DATABASE_URL`: without it the
//! test skips cleanly so a plain local `cargo test` (no
//! database) still passes. CI provides a Postgres 16
//! service and sets `DATABASE_URL` for the rust job.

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

/// Buy one unit of the product and drive the order all the
/// way to delivered through the DEV courier.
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

/// Save the seller's bKash payout account.
async fn save_account(app: &Router, seller: &str, number: &str) {
    let (status, body) = call(
        app,
        Method::PUT,
        "/v1/seller/payout-account",
        Some(json!({
            "method": "bkash",
            "account_name": "Audit B Seller",
            "account_number": number
        })),
        Some(seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "save payout account: {body}");
}

/// The stored detail text of the newest audit row for an action.
async fn stored_detail(pool: &PgPool, action: &str) -> String {
    sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log WHERE action = $1 \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("stored audit row exists")
}

/// Build the test app (SMS + courier dev modes on), or None
/// when no database is configured. Truncates the tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin audit B test");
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
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(
        Some(pool.clone()),
        "adminauditb-test-secret".to_string(),
        true,
    )
    .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminaudit_real_actions_actor_and_read_side_masking() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: a seller with a store and a delivered sale, a
    // buyer, and an admin (login BEFORE the SQL promotion).
    let seller = login(&app, "01318111111").await;
    let store = create_store(&app, &seller, "aauditb-store").await;
    // A delivered unit of 200_000 earns exactly 184_000.
    let product = create_product(&app, &seller, &store, "Audit B Product", 200_000, 10).await;
    let buyer = login(&app, "01418111111").await;
    let admin = login(&app, "01815111111").await;
    promote_admin(&pool, "+8801815111111").await;

    buy_and_deliver(&app, &buyer, &seller, &product).await;
    save_account(&app, &seller, "01318111111").await;

    // Payout family: request -> approve -> mark-paid with a
    // PHONE-SHAPED payment reference (a bKash wallet number
    // IS a phone number; the reference validator accepts it).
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

    let approve_uri = format!("/v1/admin/payouts/{payout_id}/approve");
    let (status, body) = call(&app, Method::POST, &approve_uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "approve: {body}");

    let paid_uri = format!("/v1/admin/payouts/{payout_id}/mark-paid");
    let (status, body) = call(
        &app,
        Method::POST,
        &paid_uri,
        Some(json!({ "payment_reference": "01712345678" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "mark-paid: {body}");

    // Store family: suspend with a note that embeds a phone
    // number (the note validator has no digit-run guard —
    // the census finding; the VIEWER masks it at read).
    let suspend_uri = format!("/v1/admin/stores/{store}/status");
    let (status, body) = call(
        &app,
        Method::PATCH,
        &suspend_uri,
        Some(json!({
            "status": "suspended",
            "note": "Seller unreachable at 01712345678 repeatedly"
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "suspend: {body}");

    // Notification family: a broadcast whose announcement
    // text the audit detail carries in full at write time.
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/notifications",
        Some(json!({ "audience": "all", "text": "Audit masking probe announcement" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "broadcast: {body}");

    // Read the whole log back through the viewer.
    let (status, log) = call(
        &app,
        Method::GET,
        "/v1/admin/audit-log?limit=100",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "audit log: {log}");
    let items = log["items"].as_array().expect("audit items");
    let row = |action: &str| {
        items
            .iter()
            .find(|item| item["action"] == action)
            .unwrap_or_else(|| panic!("row {action} in the log: {log}"))
            .clone()
    };
    let expected_masked_admin = domain::mask_phone("+8801815111111");

    // Payout approve: family, actor and detail all correct.
    let approve = row("payout.approve");
    assert_eq!(approve["family"], "payout");
    assert_eq!(approve["admin_phone_masked"], expected_masked_admin);
    assert_eq!(approve["detail"]["from"], "requested");
    assert_eq!(approve["detail"]["to"], "approved");
    assert_eq!(approve["target_type"], "payout");
    assert_eq!(approve["target_id"], payout_id);

    // Mark-paid: the phone-shaped reference is digit-masked
    // in this viewer, and the raw number appears NOWHERE in
    // the whole list response.
    let mark_paid = row("payout.mark_paid");
    assert_eq!(mark_paid["detail"]["payment_reference"], "017****678");
    let whole = log.to_string();
    assert!(
        !whole.contains("01712345678"),
        "the raw phone-shaped value never leaves through the viewer"
    );

    // Suspend: the note's embedded number is masked too.
    let suspend = row("store.suspend");
    assert_eq!(suspend["family"], "store");
    let note = suspend["detail"]["note"].as_str().expect("suspend note");
    assert!(note.contains("017****678"), "note masked at read: {note}");
    assert!(!note.contains("01712345678"), "note raw number gone: {note}");

    // Broadcast: the announcement text is fully masked in
    // this viewer (it bypasses the notification body gate),
    // while the audience stays visible.
    let broadcast = row("notification.broadcast");
    assert_eq!(broadcast["family"], "notification");
    assert_eq!(broadcast["detail"]["text"], "[masked]");
    assert_eq!(broadcast["detail"]["audience"], "all");

    // The STORED rows are untouched: masking is read-side
    // only, the log itself keeps the full evidence.
    let stored_paid = stored_detail(&pool, "payout.mark_paid").await;
    assert!(
        stored_paid.contains("01712345678"),
        "stored mark-paid detail keeps the reference: {stored_paid}"
    );
    let stored_broadcast = stored_detail(&pool, "notification.broadcast").await;
    assert!(
        stored_broadcast.contains("Audit masking probe announcement"),
        "stored broadcast detail keeps the text: {stored_broadcast}"
    );

    // The masking split: the payout detail's embedded
    // history (written for the payouts surface) still shows
    // its own reference verbatim — this viewer does not
    // rewrite other surfaces' settled displays.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/payouts/{payout_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "payout detail: {detail}");
    let entries = detail["audit_entries"].as_array().expect("audit entries");
    let embedded = entries
        .iter()
        .find(|entry| entry["action"] == "payout.mark_paid")
        .expect("embedded mark-paid entry");
    assert_eq!(embedded["detail"]["payment_reference"], "01712345678");
}
