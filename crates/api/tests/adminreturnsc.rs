//! Admin returns remake, file C: the domain-validated
//! sorts and the phone-discipline search.
//!
//! Pins: newest/oldest creation order; the refund sorts by
//! the stored snapshot with NULL refunds LAST in both
//! directions (an un-refunded row must never outrank a
//! real refund on a money sort); search by exact account
//! phone in local, canonical and Bengali-digit forms; by
//! exact delivery phone; by return-id prefix; by store
//! slug; a phone SUBSTRING finds nothing (phones are never
//! substring-searched); a bare `%` finds nothing (the text
//! pattern is LIKE-escaped); and no full phone number —
//! account or delivery — appears anywhere in a list
//! response (masked only).
//!
//! Deviation from the Wave 9 helper set, noted per the
//! plan: this file's buyers have DISTINCT account and
//! delivery phones, so it uses the Wave 16 checkout
//! variant that takes the delivery phone explicitly.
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

/// Percent-encode a query value for a URI (test-local, so
/// Bengali digits and `+`/`%` travel safely).
fn pct_encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// GET the admin list with a search term; returns the body.
async fn search_list(app: &Router, admin: &str, q: &str) -> Value {
    let uri = format!("/v1/admin/return-requests?q={}", pct_encode(q));
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "search {q}: {body}");
    body
}

/// The ids of a list body, in response order.
fn list_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_string())
        .collect()
}

#[tokio::test]
async fn admin_returns_sorts_and_search() {
    let Some(pool) = test_pool().await else { return };
    truncate(&pool).await;
    let app = dev_app(&pool, "adminreturnsc-test-secret");

    let admin = make_admin(&app, &pool, "01711111113", "+8801711111113").await;
    let seller = login(&app, "01722222225").await;
    let store1 = create_store(&app, &seller, "returns-c-1").await;
    let product1 = create_product(&app, &seller, &store1, "Returns C Product 1", 100_000, 50).await;
    let store2 = create_store(&app, &seller, "returns-c-2").await;
    let product2 = create_product(&app, &seller, &store2, "Returns C Product 2", 245_000, 50).await;
    let store3 = create_store(&app, &seller, "returns-c-3").await;
    let product3 = create_product(&app, &seller, &store3, "Returns C Product 3", 200_000, 50).await;

    // X: received, refund 100_000. Account phone differs
    // from the delivery phone on purpose.
    let buyer_x = login(&app, "01911111111").await;
    let (_, _, rx) = buy_deliver_return(&app, &buyer_x, "01822222222", &seller, &product1).await;
    approve_return(&app, &seller, &rx).await;
    receive_return(&app, &seller, &rx).await;
    // Y: received, refund 245_000.
    let buyer_y = login(&app, "01933333333").await;
    let (_, _, ry) = buy_deliver_return(&app, &buyer_y, "01933333333", &seller, &product2).await;
    approve_return(&app, &seller, &ry).await;
    receive_return(&app, &seller, &ry).await;
    // Z: received, refund 200_000.
    let buyer_z = login(&app, "01944444444").await;
    let (_, _, rz) = buy_deliver_return(&app, &buyer_z, "01944444444", &seller, &product3).await;
    approve_return(&app, &seller, &rz).await;
    receive_return(&app, &seller, &rz).await;
    // W: still requested — its refund is NULL.
    let buyer_w = login(&app, "01955555555").await;
    let (_, _, rw) = buy_deliver_return(&app, &buyer_w, "01955555555", &seller, &product1).await;

    // Sorts.
    let (status, body) = call(&app, Method::GET, "/v1/admin/return-requests", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "default list: {body}");
    assert_eq!(list_ids(&body), vec![rw.clone(), rz.clone(), ry.clone(), rx.clone()], "newest first");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/return-requests?sort=oldest",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "oldest: {body}");
    assert_eq!(list_ids(&body), vec![rx.clone(), ry.clone(), rz.clone(), rw.clone()], "oldest first");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/return-requests?sort=refund_desc",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refund_desc: {body}");
    assert_eq!(
        list_ids(&body),
        vec![ry.clone(), rz.clone(), rx.clone(), rw.clone()],
        "refund high to low, NULL last"
    );
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/return-requests?sort=refund_asc",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "refund_asc: {body}");
    assert_eq!(
        list_ids(&body),
        vec![rx.clone(), rz.clone(), ry.clone(), rw.clone()],
        "refund low to high, NULL last"
    );
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/return-requests?sort=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus sort: {body}");
    assert!(
        body["error"].as_str().unwrap_or_default().contains("refund_desc"),
        "the error names the allowed set: {body}"
    );

    // Search: the account phone in every typed form.
    assert_eq!(list_ids(&search_list(&app, &admin, "01911111111").await), vec![rx.clone()]);
    assert_eq!(list_ids(&search_list(&app, &admin, "+8801911111111").await), vec![rx.clone()]);
    assert_eq!(list_ids(&search_list(&app, &admin, "০১৯১১১১১১১১").await), vec![rx.clone()]);
    // The delivery phone, exactly.
    assert_eq!(list_ids(&search_list(&app, &admin, "01822222222").await), vec![rx.clone()]);
    // A phone substring finds nothing.
    let hits = search_list(&app, &admin, "9111111").await;
    assert_eq!(hits["total"], 0, "phone substring: {hits}");
    // A bare % is literal text, not a wildcard.
    let hits = search_list(&app, &admin, "%").await;
    assert_eq!(hits["total"], 0, "bare percent: {hits}");
    // A return-id prefix finds its return.
    assert_eq!(list_ids(&search_list(&app, &admin, &ry[..8]).await), vec![ry.clone()]);
    // A store slug finds that store's returns.
    assert_eq!(list_ids(&search_list(&app, &admin, "returns-c-2").await), vec![ry.clone()]);

    // Masking: no full phone — account or delivery — leaks
    // into a list response.
    let (status, body) = call(&app, Method::GET, "/v1/admin/return-requests", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "masking list: {body}");
    let text = body.to_string();
    assert!(!text.contains("+8801911111111"), "canonical account phone leaked: {text}");
    assert!(!text.contains("01911111111"), "local account phone leaked: {text}");
    assert!(!text.contains("01822222222"), "delivery phone leaked: {text}");
    let x_row = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == rx.as_str())
        .expect("X row")
        .clone();
    assert_eq!(x_row["buyer_phone_masked"], "019****111");
}
