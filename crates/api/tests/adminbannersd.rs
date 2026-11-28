//! Admin banners remake, file D: link and hotlink
//! validation. A banner's link is rendered to every home
//! visitor and its hotlink is loaded by every visitor's
//! browser, so what can be STORED matters: the shared link
//! validator already refused `javascript:`/`data:` schemes
//! and protocol-relative shapes, but the census found it
//! was case-sensitive on the scheme, accepted host-less
//! absolute URLs and userinfo, and let a backslash smuggle
//! a protocol-relative shape past the slash check
//! (`/\host` — browsers treat `\` as `/` in URL paths).
//! The hotlink additionally had NO local/private-shape
//! refusal at all. The remake tightens the shared validator
//! and gives the hotlink its own stricter one (no userinfo,
//! no localhost names, no loopback/private/link-local
//! literal IPs). Every refusal is a 400 that writes
//! nothing; the two legitimate shapes still store.
//!
//! Gated on `DATABASE_URL`: when it is unset the test returns
//! early, so a plain local `cargo test` (no database) still
//! passes. CI provides a Postgres 16 service and sets
//! `DATABASE_URL` for the rust job.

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

/// Count rows in the banners table.
async fn banner_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM home_banners")
        .fetch_one(pool)
        .await
        .expect("count banners")
}

#[tokio::test]
async fn adminbanners_link_and_hotlink_validation() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin banners test D");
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
    let state = AppState::new(Some(pool.clone()), "adminbanners-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");

    // ------------------------------------------------------------------
    // 1. Link refusals: each is a 400 and writes nothing.
    // ------------------------------------------------------------------
    let bad_links = [
        // The pre-existing script-scheme refusal.
        "javascript:alert(1)",
        // Protocol-relative (pre-existing).
        "//evil.example/x",
        // The backslash smuggle: browsers read /\ as //.
        "/\\evil.example/x",
        // Host-less absolute URL.
        "https://",
        // Userinfo: the displayed host is not the real one.
        "https://user@evil.example/x",
    ];
    for link in bad_links {
        let (status, body) = call(
            &app,
            Method::POST,
            "/v1/admin/banners",
            Some(json!({ "title": "Bad Link", "link_url": link })),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "link {link:?} refused: {body}");
    }
    assert_eq!(banner_count(&pool).await, 0, "refused links wrote nothing");

    // ------------------------------------------------------------------
    // 2. Link acceptances: an internal path, and an
    //    uppercase-scheme absolute URL (schemes are
    //    case-insensitive; the value stores as sent).
    // ------------------------------------------------------------------
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Internal", "link_url": "/browse?c=fashion" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "internal path: {body}");
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Upper Scheme", "link_url": "HTTPS://example.com/x" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "uppercase scheme: {body}");
    assert_eq!(body["link_url"], "HTTPS://example.com/x", "stored as sent: {body}");
    let upper_id = body["id"].as_str().expect("banner id").to_string();

    // The tightened validator guards PATCH too.
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{upper_id}"),
        Some(json!({ "link_url": "/\\evil.example/x" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "patch backslash link refused");

    // ------------------------------------------------------------------
    // 3. Hotlink refusals: local/private shapes and
    //    userinfo never store; a public partner URL does.
    // ------------------------------------------------------------------
    let bad_images = [
        "http://localhost/x.png",
        "https://127.0.0.1/x.png",
        "http://192.168.1.5/x.png",
        "https://user@cdn.example.com/x.png",
        "https://cdn.example.com@evil.example/x.png",
    ];
    for image in bad_images {
        let (status, body) = call(
            &app,
            Method::POST,
            "/v1/admin/banners",
            Some(json!({ "title": "Bad Image", "external_image_url": image })),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "image {image:?} refused: {body}");
    }
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({
            "title": "Partner Image",
            "external_image_url": "https://cdn.example.com/banner.png",
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "partner hotlink: {body}");
    assert_eq!(
        body["image_url"], "https://cdn.example.com/banner.png",
        "the hotlink is the display URL: {body}"
    );
    assert_eq!(banner_count(&pool).await, 3, "only the valid creates stored");
}
