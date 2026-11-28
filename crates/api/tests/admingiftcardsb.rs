//! Admin gift cards remake, test B: the mutation canon.
//! Wave 60's admin disable returned 200 on a no-op (and
//! rewrote the freeze timestamp + stacked a duplicate
//! audit row), took no reason, carried NO audit detail,
//! and notified nobody; adjust's note was unbounded and
//! absent from the audit detail. The remake: disable
//! REQUIRES 400-without-reason, no-op disable/enable is a
//! 409 that writes nothing, every mutation writes ONE
//! audit row WITH detail, and the store owner is notified
//! in the same transaction. Adjust keeps its settled
//! bounds: never below zero, zero delta refused — and
//! deliberately NO cap at the issued amount (a goodwill
//! top-up is pinned legitimate). The full spend cycle is
//! pinned too: disabled → checkout refused → enabled →
//! checkout succeeds.
//!
//! Gated on `DATABASE_URL`: skips cleanly without one.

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

/// Full dev-mode OTP login; returns (JWT, user id).
async fn login_with_id(app: &Router, phone: &str) -> (String, String) {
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
    let token = body["token"].as_str().expect("token issued").to_string();
    let user_id = body["user"]["id"]
        .as_str()
        .expect("user id")
        .to_string();
    (token, user_id)
}

/// Full dev-mode OTP login for a phone number; returns the JWT.
async fn login(app: &Router, phone: &str) -> String {
    login_with_id(app, phone).await.0
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin gift cards tests");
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
    let state = AppState::new(Some(pool.clone()), "admingiftcardsb-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

/// POST a store for the token's user; returns the store id.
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

/// Create one active product; returns the product id.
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

/// Count audit rows for one action, from SQL.
async fn audit_count(pool: &PgPool, action: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*)::bigint FROM admin_audit_log WHERE action = $1")
        .bind(action)
        .fetch_one(pool)
        .await
        .expect("audit count")
}

/// The audit detail text of the latest row for one action.
async fn audit_detail_text(pool: &PgPool, action: &str) -> String {
    sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log WHERE action = $1 \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("audit detail")
}

/// Count notifications of one kind addressed to one phone.
async fn notice_count(pool: &PgPool, kind: &str, phone: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE kind = $1 AND phone = $2")
        .bind(kind)
        .bind(phone)
        .fetch_one(pool)
        .await
        .expect("count notifications")
}

/// Attempt one COD checkout with a gift-card code.
async fn checkout_with_card(
    app: &Router,
    buyer: &str,
    code: &str,
) -> (StatusCode, Value) {
    call(
        app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": "01999999999",
            "delivery_address": "House 9, Road 3, Dhaka",
            "delivery_zone": "inside_dhaka",
            "payment_method": "cod",
            "gift_card_code": code
        })),
        Some(buyer),
    )
    .await
}

#[tokio::test]
async fn admingiftcards_mutation_canon() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    let buyer = login(&app, "01733333333").await;
    // Admin: login FIRST (creates the user row), then the
    // SQL promotion — the standing convention.
    let (admin, admin_id) = login_with_id(&app, "01744444444").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE id = $1")
        .bind(sqlx::types::Uuid::parse_str(&admin_id).expect("uuid"))
        .execute(&pool)
        .await
        .expect("promote admin");

    let store_id = create_store(&app, &seller, "agcb-store").await;
    let product = create_product(&app, &seller, &store_id, "Thing", 60_000, 10).await;
    let (status, issued) = call(
        &app,
        Method::POST,
        "/v1/seller/gift-cards",
        Some(json!({ "amount_poisha": 40_000 })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "issue: {issued}");
    let card_id = issued["cards"][0]["id"].as_str().expect("card id").to_string();
    let code = issued["cards"][0]["code"].as_str().expect("code").to_string();
    let card_uuid = sqlx::types::Uuid::parse_str(&card_id).expect("uuid");
    let disable_uri = format!("/v1/admin/gift-cards/{card_id}/disable");
    let enable_uri = format!("/v1/admin/gift-cards/{card_id}/enable");
    let adjust_uri = format!("/v1/admin/gift-cards/{card_id}/adjust");
    let reason = "জাল কোড ছড়িয়ে পড়েছে";

    // 1. Disable REQUIRES a reason: no body and a blank
    // reason are both 400s, and neither writes anything.
    let (status, _) = call(&app, Method::POST, &disable_uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "disable without a reason");
    let (status, _) = call(
        &app,
        Method::POST,
        &disable_uri,
        Some(json!({ "reason": "   " })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "disable with a blank reason");
    assert_eq!(audit_count(&pool, "gift_card.disable").await, 0);

    // 2. A reasoned disable lands: one audit row WITH the
    // reason in its detail, one notice to the store owner.
    let (status, view) = call(
        &app,
        Method::POST,
        &disable_uri,
        Some(json!({ "reason": reason })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "disable: {view}");
    assert_eq!(view["status"], "disabled");
    assert_eq!(audit_count(&pool, "gift_card.disable").await, 1);
    let detail = audit_detail_text(&pool, "gift_card.disable").await;
    assert!(
        detail.contains(&format!("\"reason\": \"{reason}\"")),
        "disable audit detail: {detail}"
    );
    assert_eq!(
        notice_count(&pool, "gift_card_disabled", "+8801711111111").await,
        1,
        "owner notified of the disable"
    );
    let frozen_at: String = sqlx::query_scalar(
        "SELECT disabled_at::text FROM gift_cards WHERE id = $1",
    )
    .bind(card_uuid)
    .fetch_one(&pool)
    .await
    .expect("disabled_at");

    // 3. A no-op disable is a 409 that writes NOTHING: no
    // second audit row, no second notice, and the original
    // freeze moment survives.
    let (status, _) = call(
        &app,
        Method::POST,
        &disable_uri,
        Some(json!({ "reason": "again" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "no-op disable");
    assert_eq!(audit_count(&pool, "gift_card.disable").await, 1);
    assert_eq!(
        notice_count(&pool, "gift_card_disabled", "+8801711111111").await,
        1
    );
    let frozen_at_after: String = sqlx::query_scalar(
        "SELECT disabled_at::text FROM gift_cards WHERE id = $1",
    )
    .bind(card_uuid)
    .fetch_one(&pool)
    .await
    .expect("disabled_at after no-op");
    assert_eq!(frozen_at, frozen_at_after, "the freeze moment is preserved");

    // 4. The frozen card refuses at checkout.
    add_to_cart(&app, &buyer, &product, 1).await;
    let (status, body) = checkout_with_card(&app, &buyer, &code).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "disabled card refused: {body}");

    // 5. Enable: one audit row whose detail preserves the
    // outgoing disable's reason, one notice. A second
    // enable is a no-op 409.
    let (status, view) = call(&app, Method::POST, &enable_uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "enable: {view}");
    assert_eq!(view["status"], "active");
    assert_eq!(audit_count(&pool, "gift_card.enable").await, 1);
    let detail = audit_detail_text(&pool, "gift_card.enable").await;
    assert!(
        detail.contains(&format!("\"previous_reason\": \"{reason}\"")),
        "enable audit detail: {detail}"
    );
    assert_eq!(
        notice_count(&pool, "gift_card_enabled", "+8801711111111").await,
        1,
        "owner notified of the enable"
    );
    let (status, _) = call(&app, Method::POST, &enable_uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::CONFLICT, "no-op enable");
    assert_eq!(audit_count(&pool, "gift_card.enable").await, 1);

    // 6. The re-enabled card spends (the cart from step 4
    // still holds its product).
    let (status, order) = checkout_with_card(&app, &buyer, &code).await;
    assert_eq!(status, StatusCode::CREATED, "spend after enable: {order}");
    assert_eq!(order["gift_card_discount_poisha"], 40_000);

    // 7. Adjust bounds on the now-empty card: a zero delta,
    // a below-zero result and an over-long note are 400s
    // that write nothing.
    for (input, label) in [
        (json!({ "delta_poisha": 0, "note": "nothing" }), "zero delta"),
        (json!({ "delta_poisha": -1, "note": "below zero" }), "below zero"),
        (
            json!({ "delta_poisha": 100, "note": "x".repeat(501) }),
            "note too long",
        ),
    ] {
        let (status, body) = call(
            &app,
            Method::POST,
            &adjust_uri,
            Some(input),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "adjust {label}: {body}");
    }
    assert_eq!(audit_count(&pool, "gift_card.adjust").await, 0);

    // 8. A valid adjust: ledger row + audit row (the note
    // now rides in BOTH) + a notice to the owner.
    let note = "হারানো কার্ডের মান ফেরত";
    let (status, view) = call(
        &app,
        Method::POST,
        &adjust_uri,
        Some(json!({ "delta_poisha": 15_000, "note": note })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "adjust: {view}");
    assert_eq!(view["balance_poisha"], 15_000);
    assert_eq!(audit_count(&pool, "gift_card.adjust").await, 1);
    let detail = audit_detail_text(&pool, "gift_card.adjust").await;
    assert!(
        detail.contains(&format!("\"note\": \"{note}\"")),
        "adjust audit detail: {detail}"
    );
    assert_eq!(
        notice_count(&pool, "gift_card_adjusted", "+8801711111111").await,
        1,
        "owner notified of the adjust"
    );

    // 9. NO CAP at the issued amount: a goodwill top-up
    // past the 40_000 issue value is legitimate and lands.
    let (status, view) = call(
        &app,
        Method::POST,
        &adjust_uri,
        Some(json!({ "delta_poisha": 50_000, "note": "goodwill top-up" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "top-up past issue value: {view}");
    assert_eq!(view["balance_poisha"], 65_000);
    assert_eq!(audit_count(&pool, "gift_card.adjust").await, 2);
}
