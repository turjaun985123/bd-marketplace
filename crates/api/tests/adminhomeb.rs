//! Admin home preview remake (surface 24), second file: the
//! two clock leaks the remake closed, the takedown seal
//! inside the preview, and the empty-sale contract the
//! rebuilt page annotates.
//!
//! Before the remake, `build_home_feed`'s instant did not
//! reach two places: collection sections attached flash
//! prices through the shared loader reading the REAL clock,
//! and the promoted rail's membership EXISTS read the
//! DATABASE clock (`now()` in SQL). A preview at a future
//! instant therefore showed collection badges and a promoted
//! rail for the wrong moment. These pins fail on the old
//! code in both directions (a future promotion missing from
//! a future preview; a live promotion still present in a
//! past preview) and pass on the threaded instant.
//!
//! The helpers are copied from the Wave 52 test on purpose
//! (integration test files stay self-contained).
//!
//! Gated on `DATABASE_URL`: when it is unset the test prints
//! a notice and passes, so a plain local `cargo test` (no
//! database) still passes. CI provides a Postgres 16 service
//! and sets `DATABASE_URL` for the rust job.

use std::sync::Arc;

use api::media::LocalDiskStore;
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

/// Create one active product; returns its id.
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

/// Render a unix timestamp (seconds) as an RFC 3339 string
/// in UTC — copied from the Wave 52 test.
fn rfc3339_from_unix(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    let hour = secs / 3_600;
    let minute = (secs % 3_600) / 60;
    let second = secs % 60;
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

/// Percent-encode the characters an RFC 3339 instant carries
/// that a query string cannot hold raw.
fn urlencode(value: &str) -> String {
    value
        .replace(':', "%3A")
        .replace('+', "%2B")
        .replace(' ', "%20")
}

/// GET the admin preview at an instant; asserts 200.
async fn preview_at(app: &Router, admin: &str, instant: i64) -> Value {
    let uri = format!(
        "/v1/admin/home-preview?at={}",
        urlencode(&rfc3339_from_unix(instant))
    );
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "preview at {instant}: {body}");
    body
}

/// GET the public home feed anonymously; asserts 200.
async fn public_feed(app: &Router) -> Value {
    let (status, body) = call(app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "public feed: {body}");
    body
}

/// The product ids of one feed section, in feed order.
fn section_ids<'a>(feed: &'a Value, section: &str) -> Vec<&'a str> {
    feed[section]
        .as_array()
        .expect("feed section is an array")
        .iter()
        .map(|p| p["id"].as_str().expect("product id"))
        .collect()
}

/// The products of the feed's single collection section.
fn collection_products<'a>(feed: &'a Value, collection_id: &str) -> &'a Vec<Value> {
    let section = feed["collections"]
        .as_array()
        .expect("collections array")
        .iter()
        .find(|c| c["id"] == collection_id)
        .expect("collection section present");
    section["products"].as_array().expect("collection products")
}

/// Insert a promotion row directly. The API cannot create
/// one: the seller purchase flow fixes the window at
/// purchase time (starts at the database now, ends `days`
/// later), so a scheduled-future promotion exists only as a
/// stored row — which is exactly what the preview must
/// resolve.
async fn insert_promotion(
    pool: &PgPool,
    product_id: &str,
    store_id: &str,
    seller_user_id: &str,
    starts_unix: i64,
    ends_unix: i64,
) {
    sqlx::query(
        "INSERT INTO promotions \
         (product_id, store_id, seller_user_id, starts_at, ends_at, days, cost_poisha, status) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::timestamptz, $5::timestamptz, 1, 1000, 'active')",
    )
    .bind(product_id)
    .bind(store_id)
    .bind(seller_user_id)
    .bind(rfc3339_from_unix(starts_unix))
    .bind(rfc3339_from_unix(ends_unix))
    .execute(pool)
    .await
    .expect("insert promotion");
}

/// Take a product down by SQL, setting the flag pair
/// together (the schema's consistency rule).
async fn take_down(pool: &PgPool, product_id: &str) {
    sqlx::query(
        "UPDATE products SET admin_hidden_at = now(), \
         admin_hidden_reason = 'home preview test' WHERE id = $1::uuid",
    )
    .bind(product_id)
    .execute(pool)
    .await
    .expect("take product down");
}

#[tokio::test]
async fn adminhomeb_clock_leaks_takedown_and_empty_sale() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin home preview clock test");
            return;
        }
    };

    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");

    // Clean slate (the Wave 52 truncate canon).
    sqlx::query(
        "TRUNCATE notifications, admin_audit_log, otp_request_log, \
         promotions, seller_charges, product_questions, wishlist_items, \
         stock_adjustments, invoices, store_invoice_counters, store_verifications, \
         return_requests, sidra_suggestions, messages, conversations, \
         coupon_redemptions, coupons, platform_settings, payouts, payout_accounts, \
         review_replies, reviews, shipment_events, shipments, payment_events, \
         payments, order_items, sub_orders, orders, cart_items, carts, \
         product_images, product_variants, products, store_members, stores, \
         otp_codes, users, home_banners, collections, collection_products, \
         flash_sales, flash_sale_items, merch_events CASCADE",
    )
    .execute(&pool)
    .await
    .expect("truncate tables");

    let media_root = std::env::temp_dir().join(format!(
        "bdm-adminhomeb-media-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "adminhomeb-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers)
        .with_media_store(Arc::new(LocalDiskStore::new(media_root)));
    let app = build_app(state);

    let admin = login(&app, "01724120001").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801724120001'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let seller = login(&app, "01724120002").await;
    let store = create_store(&app, &seller, "adminhomeb-store").await;
    let seller_id: String =
        sqlx::query_scalar("SELECT id::text FROM users WHERE phone = '+8801724120002'")
            .fetch_one(&pool)
            .await
            .expect("seller user id");

    let t0 = db_now_unix(&pool).await;

    // Five products: a live promotion, a future promotion, a
    // collection member in tomorrow's sale, the live sale's
    // only item, and a takedown target (created last, so it
    // leads new arrivals until it is taken down).
    let promo_live = create_product(&app, &seller, &store, "Promo Live", 150_000, 10).await;
    let promo_future = create_product(&app, &seller, &store, "Promo Future", 120_000, 10).await;
    let coll_product = create_product(&app, &seller, &store, "Collection Pick", 100_000, 10).await;
    let sale_only = create_product(&app, &seller, &store, "Sale Only", 90_000, 10).await;
    let down_product = create_product(&app, &seller, &store, "Taken Down", 80_000, 10).await;

    insert_promotion(&pool, &promo_live, &store, &seller_id, t0 - 60, t0 + 3_600).await;
    insert_promotion(
        &pool,
        &promo_future,
        &store,
        &seller_id,
        t0 + 86_400,
        t0 + 172_800,
    )
    .await;

    // One collection holding the badge target and the
    // takedown target.
    let (status, collection) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "preview-clock-picks", "title": "Clock Picks" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create collection: {collection}");
    let collection_id = collection["id"].as_str().expect("collection id").to_string();
    let (status, detail) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{collection_id}/products"),
        Some(json!({ "product_ids": [coll_product, down_product] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set membership: {detail}");

    // A sale live now whose only item is `sale_only`, and a
    // sale tomorrow whose only item is the collection member.
    let (status, sale) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Live Sale",
            "starts_at": rfc3339_from_unix(t0 - 60),
            "ends_at": rfc3339_from_unix(t0 + 3_600)
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create live sale: {sale}");
    let live_sale_id = sale["id"].as_str().expect("sale id").to_string();
    let (status, detail) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{live_sale_id}/items"),
        Some(json!({ "items": [{ "product_id": sale_only, "sale_price_poisha": 70_000 }] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set live sale items: {detail}");

    let (status, sale) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Future Sale",
            "starts_at": rfc3339_from_unix(t0 + 86_400),
            "ends_at": rfc3339_from_unix(t0 + 172_800)
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create future sale: {sale}");
    let future_sale_id = sale["id"].as_str().expect("sale id").to_string();
    let (status, detail) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{future_sale_id}/items"),
        Some(json!({ "items": [{ "product_id": coll_product, "sale_price_poisha": 60_000 }] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set future sale items: {detail}");

    // ---------------------------------------------------------------
    // Clock leak B: the promoted rail resolves its window at
    // the previewed instant, in both directions.
    // ---------------------------------------------------------------
    let feed_now = public_feed(&app).await;
    let promoted_now = section_ids(&feed_now, "promoted");
    assert!(
        promoted_now.contains(&promo_live.as_str()),
        "live promotion on the public rail now: {feed_now}"
    );
    assert!(
        !promoted_now.contains(&promo_future.as_str()),
        "future promotion not on the public rail now: {feed_now}"
    );

    let preview_future = preview_at(&app, &admin, t0 + 90_000).await;
    let promoted_future = section_ids(&preview_future, "promoted");
    assert!(
        promoted_future.contains(&promo_future.as_str()),
        "future preview promotes the future promotion: {preview_future}"
    );
    assert!(
        !promoted_future.contains(&promo_live.as_str()),
        "future preview drops the expired promotion: {preview_future}"
    );

    let preview_past = preview_at(&app, &admin, t0 - 3_600).await;
    let promoted_past = section_ids(&preview_past, "promoted");
    assert!(
        !promoted_past.contains(&promo_live.as_str()),
        "past preview predates the live promotion's window: {preview_past}"
    );

    // ---------------------------------------------------------------
    // Clock leak A: collection badges resolve flash prices at
    // the previewed instant.
    // ---------------------------------------------------------------
    let preview_now = preview_at(&app, &admin, t0).await;
    let members_now = collection_products(&preview_now, &collection_id);
    let member_now = members_now
        .iter()
        .find(|p| p["id"] == coll_product.as_str())
        .expect("collection member present now");
    assert!(
        member_now["flash_price_poisha"].is_null(),
        "no flash badge before the sale: {member_now}"
    );

    let members_future = collection_products(&preview_future, &collection_id);
    let member_future = members_future
        .iter()
        .find(|p| p["id"] == coll_product.as_str())
        .expect("collection member present in the future preview");
    assert_eq!(
        member_future["flash_price_poisha"], 60_000,
        "future preview badges the future sale price: {member_future}"
    );

    // ---------------------------------------------------------------
    // The takedown seal holds inside the preview: the taken-
    // down product leaves the collection section and the
    // rails at every instant; its collection mate stays.
    // ---------------------------------------------------------------
    take_down(&pool, &down_product).await;
    for (label, feed) in [
        ("now", preview_at(&app, &admin, t0).await),
        ("future", preview_at(&app, &admin, t0 + 90_000).await),
    ] {
        let members = collection_products(&feed, &collection_id);
        assert!(
            members.iter().all(|p| p["id"] != down_product.as_str()),
            "taken-down product out of the {label} preview collection: {feed}"
        );
        assert!(
            members.iter().any(|p| p["id"] == coll_product.as_str()),
            "collection mate stays in the {label} preview: {feed}"
        );
        assert!(
            !section_ids(&feed, "new_arrivals").contains(&down_product.as_str()),
            "taken-down product out of the {label} preview new arrivals: {feed}"
        );
    }

    // ---------------------------------------------------------------
    // The empty-sale contract the rebuilt page annotates: a
    // live sale whose every item is taken down still resolves
    // as the live sale, with zero items — the API does not
    // hide it; the buyer page (and the preview's annotation)
    // hide the section.
    // ---------------------------------------------------------------
    take_down(&pool, &sale_only).await;
    let preview_now = preview_at(&app, &admin, t0).await;
    assert!(
        !preview_now["flash_sale"].is_null(),
        "the live sale still resolves: {preview_now}"
    );
    assert_eq!(
        preview_now["flash_sale"]["items"]
            .as_array()
            .expect("sale items")
            .len(),
        0,
        "with no visible items: {preview_now}"
    );
    let feed_now = public_feed(&app).await;
    assert_eq!(
        feed_now["flash_sale"], preview_now["flash_sale"],
        "public feed agrees on the empty sale: {feed_now}"
    );
}
