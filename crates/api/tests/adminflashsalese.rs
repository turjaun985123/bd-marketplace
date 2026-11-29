//! Admin flash sales remake, file E: item admission and
//! the detail's honesty. Admission stays existence-only
//! (the collections rule): a draft product, an
//! admin-taken-down product and a suspended store's
//! product all JOIN a sale with a 200 — and the admin
//! detail then says, per item, exactly why buyers cannot
//! reach three of the four (product status, takedown
//! flag, store status, and the derived publicly_visible).
//! The detail also carries the sale's audit history.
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

/// Create one product with the given status; returns the id.
async fn create_product(
    app: &Router,
    token: &str,
    store_id: &str,
    title: &str,
    status: &str,
) -> String {
    let (status_code, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": 50_000,
            "stock": 5,
            "status": status
        })),
        Some(token),
    )
    .await;
    assert_eq!(status_code, StatusCode::CREATED, "create product {title}: {body}");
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
async fn adminflashsalese_detail_visibility_and_admission() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin flash sales test E");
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
        "adminflashsalese-test-secret".to_string(),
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
    let store = create_store(&app, &seller, "flashe-store").await;
    let visible = create_product(&app, &seller, &store, "FlashE Visible", "active").await;
    let draft = create_product(&app, &seller, &store, "FlashE Draft", "draft").await;
    let hidden = create_product(&app, &seller, &store, "FlashE Hidden", "active").await;
    let seller2 = login(&app, "01666666666").await;
    let store2 = create_store(&app, &seller2, "flashe-store-two").await;
    let suspended_product = create_product(&app, &seller2, &store2, "FlashE Suspended", "active").await;

    // Fixture states the API has no test-facing writer for:
    // the takedown flag and the store suspension, set by SQL
    // (the same way the admin promotion is).
    sqlx::query(
        "UPDATE products SET admin_hidden_at = now(), \
         admin_hidden_reason = 'fixture takedown' WHERE id = $1::uuid",
    )
        .bind(&hidden)
        .execute(&pool)
        .await
        .expect("take down product");
    sqlx::query("UPDATE stores SET status = 'suspended' WHERE id = $1::uuid")
        .bind(&store2)
        .execute(&pool)
        .await
        .expect("suspend store");

    let t0 = db_now_unix(&pool).await;
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "FlashE Scheduled",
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
    // 1. Admission is existence-only: all four products —
    //    draft, taken-down and suspended-store included —
    //    join with a 200. A product that does not exist is
    //    the only refusal.
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{sale_id}/items"),
        Some(json!({ "items": [
            { "product_id": visible, "sale_price_poisha": 40_000, "stock_cap": null },
            { "product_id": draft, "sale_price_poisha": 40_000, "stock_cap": null },
            { "product_id": hidden, "sale_price_poisha": 40_000, "stock_cap": null },
            { "product_id": suspended_product, "sale_price_poisha": 40_000, "stock_cap": null }
        ] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "existence-only admission: {body}");
    let ghost = uuid::Uuid::new_v4();
    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{sale_id}/items"),
        Some(json!({ "items": [
            { "product_id": ghost, "sale_price_poisha": 40_000, "stock_cap": null }
        ] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "a missing product is refused");

    // ------------------------------------------------------------------
    // 2. The detail tells the truth per item: the visible
    //    product is publicly visible; each other item names
    //    its own reason.
    // ------------------------------------------------------------------
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/flash-sales/{sale_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail: {detail}");
    assert_eq!(detail["status"], "scheduled", "detail lifecycle: {detail}");
    assert_eq!(detail["units_sold_total"], 0);

    let item = item_of(&detail, &visible);
    assert_eq!(item["publicly_visible"], true, "visible item: {item}");
    assert_eq!(item["store_slug"], "flashe-store");
    assert_eq!(item["product_status"], "active");
    assert_eq!(item["store_status"], "active");
    assert_eq!(item["admin_hidden_at"], Value::Null);

    let item = item_of(&detail, &draft);
    assert_eq!(item["publicly_visible"], false, "draft item: {item}");
    assert_eq!(item["product_status"], "draft");

    let item = item_of(&detail, &hidden);
    assert_eq!(item["publicly_visible"], false, "hidden item: {item}");
    assert!(item["admin_hidden_at"].is_string(), "takedown stamped: {item}");

    let item = item_of(&detail, &suspended_product);
    assert_eq!(item["publicly_visible"], false, "suspended item: {item}");
    assert_eq!(item["store_status"], "suspended");
    assert_eq!(item["store_slug"], "flashe-store-two");

    // ------------------------------------------------------------------
    // 3. The detail carries the sale's audit history: the
    //    create and the successful set_items (the refused
    //    one wrote nothing).
    // ------------------------------------------------------------------
    let actions: Vec<&str> = detail["audit_entries"]
        .as_array()
        .expect("audit entries")
        .iter()
        .map(|entry| entry["action"].as_str().expect("action"))
        .collect();
    assert!(actions.contains(&"flash_sale.create"), "history: {actions:?}");
    assert!(actions.contains(&"flash_sale.set_items"), "history: {actions:?}");
    assert_eq!(actions.len(), 2, "exactly the two committed writes: {actions:?}");
}
