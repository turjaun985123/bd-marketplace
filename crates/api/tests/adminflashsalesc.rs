//! Admin flash sales remake, file C: the W52 money pins
//! re-verified through the remade handlers — a live sale's
//! price reaches a real checkout (goods subtotal and the
//! product view), the cap + OVERSHOOT behaviour is
//! unchanged, the detail's sold counts equal the cap
//! aggregate's ground truth after real orders, the list
//! summary's sold total agrees — plus the remake's two new
//! behaviours: the cap guardrail (a cap below the units
//! sold at the price being set is refused with both
//! figures; a cap equal to the sold count is allowed) and
//! the reprice cap-count restart (the outgoing count
//! survives in the set_items audit detail).
//!
//! Gated on `DATABASE_URL`: without it the test prints a skip
//! notice and passes, so a plain local `cargo test` (no
//! database) still passes. CI provides a Postgres 16 service
//! and sets `DATABASE_URL` for the rust job.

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

/// Format unix seconds as an RFC 3339 UTC timestamp (the
/// civil-from-days conversion), so the test can schedule
/// windows relative to the database clock without a date
/// library.
fn rfc3339_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let (hour, minute, second) = (
        secs_of_day / 3_600,
        (secs_of_day % 3_600) / 60,
        secs_of_day % 60,
    );
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The current unix time, read from the database itself (the
/// clock every stored window is compared against).
async fn db_now_unix(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
        .fetch_one(pool)
        .await
        .expect("read database clock")
}

/// GET one sale's admin detail; asserts success.
async fn get_detail(app: &Router, admin: &str, sale_id: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        &format!("/v1/admin/flash-sales/{sale_id}"),
        None,
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin detail: {body}");
    body
}

/// One item view of a detail body, found by product id.
fn item_of<'a>(detail: &'a Value, product_id: &str) -> &'a Value {
    detail["items"]
        .as_array()
        .expect("detail items")
        .iter()
        .find(|item| item["product_id"] == product_id)
        .expect("item present")
}

#[tokio::test]
async fn adminflashsalesc_money_cap_guardrail_and_reprice() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin flash sales test C");
            return;
        }
    };

    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");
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
    .execute(&pool)
    .await
    .expect("truncate tables");

    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(
        Some(pool.clone()),
        "adminflashsalesc-test-secret".to_string(),
        true,
    )
    .with_couriers_config(dev_couriers);
    let app = build_app(state);

    // The cast: login BEFORE the SQL promotion (the canon).
    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let seller = login(&app, "01799999999").await;
    let store = create_store(&app, &seller, "flashc-store").await;
    let buyer = login(&app, "01999999999").await;
    let buyer2 = login(&app, "01888888888").await;

    let jacket = create_product(&app, &seller, &store, "FlashC Jacket", 200_000, 20).await;
    let scarf = create_product(&app, &seller, &store, "FlashC Scarf", 60_000, 20).await;

    let t0 = db_now_unix(&pool).await;

    // A live sale through the remade handlers: jacket at
    // 150_000 with cap 10, scarf at 45_000 with cap 1.
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "FlashC Live",
            "starts_at": rfc3339_from_unix(t0 - 60),
            "ends_at": rfc3339_from_unix(t0 + 7_200),
            "is_active": true
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create sale: {body}");
    let sale_id = body["id"].as_str().expect("sale id").to_string();
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{sale_id}/items"),
        Some(json!({ "items": [
            { "product_id": jacket, "sale_price_poisha": 150_000, "stock_cap": 10 },
            { "product_id": scarf, "sale_price_poisha": 45_000, "stock_cap": 1 }
        ] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set items: {body}");
    // The set-items response is the admin detail shape now.
    assert_eq!(item_of(&body, &jacket)["sold_at_sale"], 0);
    assert_eq!(item_of(&body, &scarf)["cap_remaining"], 1);

    // ------------------------------------------------------------------
    // 1. The money pin: the flash price reaches a real
    //    checkout through the remade handlers.
    // ------------------------------------------------------------------
    add_to_cart(&app, &buyer, &jacket, 1).await;
    let order = checkout_cod(&app, &buyer).await;
    assert_eq!(
        order["sub_orders"][0]["goods_subtotal_poisha"], 150_000,
        "checkout at the flash price: {order}"
    );
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{jacket}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "product view: {body}");
    assert_eq!(body["flash_price_poisha"], 150_000, "product flash price: {body}");

    // A second jacket for the same buyer: sold at the sale
    // price is now 2 (the aggregate counts PLACED orders).
    add_to_cart(&app, &buyer, &jacket, 1).await;
    let order = checkout_cod(&app, &buyer).await;
    assert_eq!(order["sub_orders"][0]["goods_subtotal_poisha"], 150_000);

    // ------------------------------------------------------------------
    // 2. OVERSHOOT (settled W52 law, unchanged): cap 1, one
    //    order of 2 — both units price at the sale price.
    // ------------------------------------------------------------------
    add_to_cart(&app, &buyer2, &scarf, 2).await;
    let order = checkout_cod(&app, &buyer2).await;
    assert_eq!(
        order["sub_orders"][0]["goods_subtotal_poisha"], 90_000,
        "overshoot order prices both units at the sale price: {order}"
    );

    // The detail's sold counts are the aggregate's ground
    // truth after real orders; the summary total agrees.
    let detail = get_detail(&app, &admin, &sale_id).await;
    assert_eq!(item_of(&detail, &jacket)["sold_at_sale"], 2);
    assert_eq!(item_of(&detail, &jacket)["cap_remaining"], 8);
    assert_eq!(item_of(&detail, &scarf)["sold_at_sale"], 2);
    assert_eq!(item_of(&detail, &scarf)["cap_remaining"], 0);
    assert_eq!(detail["units_sold_total"], 4);
    let (status, list) = call(&app, Method::GET, "/v1/admin/flash-sales", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "list: {list}");
    assert_eq!(list["summary"]["units_sold_total"], 4, "summary sold: {list}");
    // The scarf's cap is spent: its flash price is gone.
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{scarf}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "scarf view: {body}");
    assert_eq!(body["flash_price_poisha"], Value::Null, "cap spent: {body}");

    // ------------------------------------------------------------------
    // 3. THE CAP GUARDRAIL: shrinking the jacket's cap to 1
    //    — below the 2 units already sold at 150_000 — is a
    //    400 naming both figures; a cap EQUAL to the sold
    //    count is allowed and exhausts the item.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{sale_id}/items"),
        Some(json!({ "items": [
            { "product_id": jacket, "sale_price_poisha": 150_000, "stock_cap": 1 },
            { "product_id": scarf, "sale_price_poisha": 45_000, "stock_cap": 1 }
        ] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "cap below sold refused: {body}");
    let message = body["error"].as_str().expect("error message");
    assert!(message.contains('2'), "the sold figure is named: {message}");
    // The refused replace wrote nothing.
    let detail = get_detail(&app, &admin, &sale_id).await;
    assert_eq!(item_of(&detail, &jacket)["stock_cap"], 10);

    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{sale_id}/items"),
        Some(json!({ "items": [
            { "product_id": jacket, "sale_price_poisha": 150_000, "stock_cap": 2 },
            { "product_id": scarf, "sale_price_poisha": 45_000, "stock_cap": 1 }
        ] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "cap equal to sold allowed: {body}");
    assert_eq!(item_of(&body, &jacket)["cap_remaining"], 0);
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{jacket}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "jacket view: {body}");
    assert_eq!(body["flash_price_poisha"], Value::Null, "cap exhausted: {body}");

    // ------------------------------------------------------------------
    // 4. THE REPRICE RESTART (the settled aggregate
    //    definition, surfaced — not changed): repricing the
    //    jacket to 140_000 restarts its count at the new
    //    price, and the outgoing count (2) survives in the
    //    set_items audit detail.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{sale_id}/items"),
        Some(json!({ "items": [
            { "product_id": jacket, "sale_price_poisha": 140_000, "stock_cap": 10 },
            { "product_id": scarf, "sale_price_poisha": 45_000, "stock_cap": 1 }
        ] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reprice: {body}");
    assert_eq!(item_of(&body, &jacket)["sold_at_sale"], 0, "count restarts: {body}");
    assert_eq!(item_of(&body, &jacket)["cap_remaining"], 10);
    let detail_text: String = sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE action = 'flash_sale.set_items' AND target_id = $1 \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(&sale_id)
    .fetch_one(&pool)
    .await
    .expect("read set_items audit detail");
    assert!(
        detail_text.contains("\"sold_at_sale_before\": 2"),
        "the outgoing count survives in the audit detail: {detail_text}"
    );
    // And the new price is the live price from the next read.
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{jacket}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "jacket view after reprice: {body}");
    assert_eq!(body["flash_price_poisha"], 140_000, "repriced live: {body}");
}
