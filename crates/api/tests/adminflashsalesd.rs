//! Admin flash sales remake, file D: the seller-notice
//! behaviour and the delete. Two sellers' products join a
//! sale — each owner is told about their OWN product only;
//! an identical re-save notifies nobody (but still writes
//! its audit row, the collections pattern); a price change
//! and a removal notify the affected owner; deactivating
//! the sale notifies the owners still on it; deleting it
//! notifies them again, writes the snapshot audit row
//! (with each item's sold count), answers 404 afterwards,
//! and a second delete is a 404, never a phantom success.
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

/// How many `flash_sale_update` notices one account holds.
async fn notice_count(pool: &PgPool, canonical_phone: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications n \
         JOIN users u ON u.id = n.user_id \
         WHERE u.phone = $1 AND n.kind = 'flash_sale_update'",
    )
    .bind(canonical_phone)
    .fetch_one(pool)
    .await
    .expect("count flash notices")
}

/// Replace one sale's items; asserts success.
async fn set_items(app: &Router, admin: &str, sale_id: &str, items: Value) {
    let (status, body) = call(
        app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{sale_id}/items"),
        Some(json!({ "items": items })),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set items: {body}");
}

#[tokio::test]
async fn adminflashsalesd_seller_notices_and_delete() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin flash sales test D");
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
        "adminflashsalesd-test-secret".to_string(),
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
    let seller_a = login(&app, "01799999999").await;
    let store_a = create_store(&app, &seller_a, "flashd-store-a").await;
    let product_a = create_product(&app, &seller_a, &store_a, "FlashD Kurti", 120_000, 10).await;
    let seller_b = login(&app, "01666666666").await;
    let store_b = create_store(&app, &seller_b, "flashd-store-b").await;
    let product_b = create_product(&app, &seller_b, &store_b, "FlashD Shawl", 80_000, 10).await;
    // A plain buyer account exists so the silence assertions
    // below have someone to be silent TO.
    login(&app, "01999999999").await;

    let t0 = db_now_unix(&pool).await;

    // A scheduled sale (the seller notices fire on the
    // item-set write itself — the terms changed hands
    // whether or not the window has opened).
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "FlashD Scheduled",
            "starts_at": rfc3339_from_unix(t0 + 7_200),
            "ends_at": rfc3339_from_unix(t0 + 10_800),
            "is_active": true
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create sale: {body}");
    let sale_id = body["id"].as_str().expect("sale id").to_string();

    // ------------------------------------------------------------------
    // 1. Both products join: each owner hears about their
    //    OWN product; the buyer hears nothing.
    // ------------------------------------------------------------------
    set_items(
        &app,
        &admin,
        &sale_id,
        json!([
            { "product_id": product_a, "sale_price_poisha": 90_000, "stock_cap": null },
            { "product_id": product_b, "sale_price_poisha": 60_000, "stock_cap": null }
        ]),
    )
    .await;
    assert_eq!(notice_count(&pool, "+8801799999999").await, 1, "seller A added");
    assert_eq!(notice_count(&pool, "+8801666666666").await, 1, "seller B added");
    assert_eq!(notice_count(&pool, "+8801999999999").await, 0, "buyer silent");
    // The rendered body names the seller's own product.
    let body_text: String = sqlx::query_scalar(
        "SELECT n.body FROM notifications n \
         JOIN users u ON u.id = n.user_id \
         WHERE u.phone = '+8801799999999' AND n.kind = 'flash_sale_update' \
         ORDER BY n.created_at DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .expect("read notice body");
    assert!(body_text.contains("FlashD Kurti"), "notice body: {body_text}");
    assert!(body_text.contains("FlashD Scheduled"), "notice body: {body_text}");

    // ------------------------------------------------------------------
    // 2. An identical re-save notifies nobody — but the
    //    audit row is still written (the collections
    //    pattern: the log records the write, the notice
    //    records the CHANGE).
    // ------------------------------------------------------------------
    set_items(
        &app,
        &admin,
        &sale_id,
        json!([
            { "product_id": product_a, "sale_price_poisha": 90_000, "stock_cap": null },
            { "product_id": product_b, "sale_price_poisha": 60_000, "stock_cap": null }
        ]),
    )
    .await;
    assert_eq!(notice_count(&pool, "+8801799999999").await, 1, "re-save silent for A");
    assert_eq!(notice_count(&pool, "+8801666666666").await, 1, "re-save silent for B");
    let set_items_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE action = 'flash_sale.set_items' AND target_id = $1",
    )
    .bind(&sale_id)
    .fetch_one(&pool)
    .await
    .expect("count set_items audit rows");
    assert_eq!(set_items_rows, 2, "both writes audited");

    // ------------------------------------------------------------------
    // 3. A price change notifies only that product's owner;
    //    a removal notifies the removed product's owner.
    // ------------------------------------------------------------------
    set_items(
        &app,
        &admin,
        &sale_id,
        json!([
            { "product_id": product_a, "sale_price_poisha": 85_000, "stock_cap": null },
            { "product_id": product_b, "sale_price_poisha": 60_000, "stock_cap": null }
        ]),
    )
    .await;
    assert_eq!(notice_count(&pool, "+8801799999999").await, 2, "A repriced");
    assert_eq!(notice_count(&pool, "+8801666666666").await, 1, "B untouched");

    set_items(
        &app,
        &admin,
        &sale_id,
        json!([{ "product_id": product_a, "sale_price_poisha": 85_000, "stock_cap": null }]),
    )
    .await;
    assert_eq!(notice_count(&pool, "+8801799999999").await, 2, "A still on the sale");
    assert_eq!(notice_count(&pool, "+8801666666666").await, 2, "B removed");

    // ------------------------------------------------------------------
    // 4. Deactivation notifies the owners still on the
    //    sale (A), not the one already removed (B).
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{sale_id}"),
        Some(json!({ "is_active": false })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "deactivate: {body}");
    assert_eq!(notice_count(&pool, "+8801799999999").await, 3, "A told of the kill switch");
    assert_eq!(notice_count(&pool, "+8801666666666").await, 2, "B not on the sale");

    // ------------------------------------------------------------------
    // 5. Delete: the remaining owner is told, the snapshot
    //    audit row carries the item and its sold count, the
    //    sale is gone, and a second delete is a 404.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/flash-sales/{sale_id}"),
        Some(json!({ "is_active": true })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "reactivate: {body}");
    let (status, body) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/flash-sales/{sale_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete: {body}");
    assert_eq!(body["deleted"], true);
    // The sale is active again after the reactivation, so
    // the delete removed an upcoming price — A hears
    // about it.
    assert_eq!(notice_count(&pool, "+8801799999999").await, 4, "A told of the delete");
    let delete_detail: String = sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE action = 'flash_sale.delete' AND target_id = $1",
    )
    .bind(&sale_id)
    .fetch_one(&pool)
    .await
    .expect("read delete audit detail");
    assert!(
        delete_detail.contains("\"item_count\": 1"),
        "delete snapshot count: {delete_detail}"
    );
    assert!(
        delete_detail.contains(&product_a),
        "delete snapshot names the item: {delete_detail}"
    );
    assert!(
        delete_detail.contains("\"sold_at_sale\": 0"),
        "delete snapshot carries the sold count: {delete_detail}"
    );
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/flash-sales/{sale_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "detail after delete");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/flash-sales/{sale_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "second delete is not a phantom success");

    // The buyer never heard anything through the whole flow.
    assert_eq!(notice_count(&pool, "+8801999999999").await, 0, "buyer silent throughout");
}
