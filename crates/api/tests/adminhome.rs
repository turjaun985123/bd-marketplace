//! Admin home preview remake (surface 24): the gates on
//! `GET /v1/admin/home-preview` and the surface's core
//! fidelity contract — the preview consumes the SAME feed
//! builder as the public home, so for the same fixture world
//! the preview (with no `at`) returns a payload identical to
//! `GET /v1/home`, banner cap and order included; and the
//! look-ahead (`?at=`) resolves banner windows and the live
//! sale at the chosen instant through that same builder.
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

/// Mint an API key with a JWT; returns the full key (shown once).
async fn create_key(app: &Router, jwt: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "home-preview-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    body["key"].as_str().expect("full key once").to_string()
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

/// GET the admin preview; asserts 200 and returns the feed.
async fn preview(app: &Router, admin: &str, at: Option<i64>) -> Value {
    let uri = match at {
        Some(instant) => format!(
            "/v1/admin/home-preview?at={}",
            urlencode(&rfc3339_from_unix(instant))
        ),
        None => "/v1/admin/home-preview".to_string(),
    };
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "preview: {body}");
    body
}

/// GET the public home feed anonymously; asserts 200.
async fn public_feed(app: &Router) -> Value {
    let (status, body) = call(app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "public feed: {body}");
    body
}

/// Percent-encode the few characters an RFC 3339 instant
/// carries that a query string cannot hold raw.
fn urlencode(value: &str) -> String {
    value
        .replace(':', "%3A")
        .replace('+', "%2B")
        .replace(' ', "%20")
}

#[tokio::test]
async fn adminhome_gates_agreement_cap_and_lookahead() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin home preview test");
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
        "bdm-adminhome-media-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "adminhome-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers)
        .with_media_store(Arc::new(LocalDiskStore::new(media_root)));
    let app = build_app(state);

    // The cast: an admin (login first, then SQL promotion —
    // the only way in), one seller, one plain buyer.
    let admin = login(&app, "01724110001").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801724110001'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let seller = login(&app, "01724110002").await;
    let store = create_store(&app, &seller, "adminhome-store").await;
    let buyer = login(&app, "01724110003").await;

    let t0 = db_now_unix(&pool).await;

    // ---------------------------------------------------------------
    // Gates: the preview is admin-JWT only.
    // ---------------------------------------------------------------
    let (status, body) = call(&app, Method::GET, "/v1/admin/home-preview", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anon preview: {body}");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/home-preview",
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer preview: {body}");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/home-preview",
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller preview: {body}");
    let api_key = create_key(&app, &admin).await;
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/home-preview",
        None,
        Some(&api_key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key preview: {body}");

    // ---------------------------------------------------------------
    // The fixture world: two products, one collection holding
    // both, one sale live now, twelve always-visible banners
    // (two over the feed cap of 10).
    // ---------------------------------------------------------------
    let product_a = create_product(&app, &seller, &store, "Preview Jacket", 200_000, 10).await;
    let product_b = create_product(&app, &seller, &store, "Preview Shoes", 100_000, 10).await;

    let (status, collection) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "preview-picks", "title": "Preview Picks" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create collection: {collection}");
    let collection_id = collection["id"].as_str().expect("collection id").to_string();
    let (status, detail) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{collection_id}/products"),
        Some(json!({ "product_ids": [product_b, product_a] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set membership: {detail}");

    let (status, sale) = call(
        &app,
        Method::POST,
        "/v1/admin/flash-sales",
        Some(json!({
            "title": "Live Sale",
            "starts_at": rfc3339_from_unix(t0 - 3_600),
            "ends_at": rfc3339_from_unix(t0 + 7_200)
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
        Some(json!({ "items": [{ "product_id": product_a, "sale_price_poisha": 150_000 }] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set live sale items: {detail}");

    let mut banner_ids: Vec<String> = Vec::new();
    for position in 0..12 {
        let (status, banner) = call(
            &app,
            Method::POST,
            "/v1/admin/banners",
            Some(json!({ "title": format!("Cap Banner {position}"), "position": position })),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "create banner {position}: {banner}");
        banner_ids.push(banner["id"].as_str().expect("banner id").to_string());
    }

    // ---------------------------------------------------------------
    // Fidelity: the preview with no `at` IS the public feed —
    // the whole payload, not a section-by-section resemblance.
    // ---------------------------------------------------------------
    let feed_now = public_feed(&app).await;
    let preview_now = preview(&app, &admin, None).await;
    assert_eq!(
        preview_now, feed_now,
        "preview (no at) must equal the public feed payload"
    );

    // The banner cap agrees through the preview: first ten by
    // position, in order; banners 11 and 12 overflow.
    let feed_banner_ids: Vec<&str> = feed_now["banners"]
        .as_array()
        .expect("feed banners")
        .iter()
        .map(|b| b["id"].as_str().expect("banner id"))
        .collect();
    let expected: Vec<&str> = banner_ids[..10].iter().map(String::as_str).collect();
    assert_eq!(feed_banner_ids, expected, "feed banner cap/order");
    let preview_banner_ids: Vec<&str> = preview_now["banners"]
        .as_array()
        .expect("preview banners")
        .iter()
        .map(|b| b["id"].as_str().expect("banner id"))
        .collect();
    assert_eq!(preview_banner_ids, expected, "preview banner cap/order");

    // ---------------------------------------------------------------
    // Look-ahead: a banner scheduled for tomorrow is absent
    // now (preview and public feed agree) and present in the
    // preview at its start instant.
    // ---------------------------------------------------------------
    let (status, future_banner) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({
            "title": "Future Banner",
            "position": 99,
            "starts_at": rfc3339_from_unix(t0 + 86_400),
            "ends_at": rfc3339_from_unix(t0 + 90_000)
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create future banner: {future_banner}");
    let future_banner_id = future_banner["id"].as_str().expect("banner id").to_string();

    let contains = |feed: &Value, id: &str| {
        feed["banners"]
            .as_array()
            .expect("banners")
            .iter()
            .any(|b| b["id"] == id)
    };
    assert!(
        !contains(&preview_now, &future_banner_id),
        "future banner absent from the now preview"
    );
    let feed_now = public_feed(&app).await;
    assert!(
        !contains(&feed_now, &future_banner_id),
        "future banner absent from the public feed"
    );
    let preview_future = preview(&app, &admin, Some(t0 + 86_400)).await;
    assert!(
        contains(&preview_future, &future_banner_id),
        "future banner present at its start instant: {preview_future}"
    );

    // ---------------------------------------------------------------
    // Look-ahead for the sale: a sale scheduled tomorrow is
    // not the live sale now, and IS the live sale — with its
    // effective flash price — at its own instant.
    // ---------------------------------------------------------------
    let (status, future_sale) = call(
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
    assert_eq!(status, StatusCode::CREATED, "create future sale: {future_sale}");
    let future_sale_id = future_sale["id"].as_str().expect("sale id").to_string();
    let (status, detail) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/flash-sales/{future_sale_id}/items"),
        Some(json!({ "items": [{ "product_id": product_b, "sale_price_poisha": 80_000 }] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set future sale items: {detail}");

    let preview_now = preview(&app, &admin, None).await;
    assert_eq!(
        preview_now["flash_sale"]["id"], live_sale_id,
        "now preview shows the live sale: {preview_now}"
    );
    let preview_future = preview(&app, &admin, Some(t0 + 90_000)).await;
    assert_eq!(
        preview_future["flash_sale"]["id"], future_sale_id,
        "future preview shows the scheduled sale: {preview_future}"
    );
    assert_eq!(
        preview_future["flash_sale"]["items"][0]["flash_price_poisha"], 80_000,
        "future sale item carries its effective price: {preview_future}"
    );
}
