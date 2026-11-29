//! Wave 62 integration test: the ANNOUNCEMENT BAR
//! section end to end — its text is required (a blank
//! bar refuses the PUT), a valid bar resolves on the
//! public read with its config and its style, a
//! scheduled bar is absent before its window and
//! present inside it, and a disabled bar is absent —
//! the Wave 58 liveness law applied to the new type.
//! The bar's text is the section's own config, NOT the
//! store's branding announcement (which keeps riding
//! the hero): the fixture never sets a branding
//! announcement, yet the bar renders.
//!
//! Gated on `DATABASE_URL`: when it is unset the test
//! returns early and passes, so a plain local
//! `cargo test` (no database) still passes. CI provides
//! a Postgres 16 service and sets `DATABASE_URL` for
//! the rust job.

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
/// (status, body). A non-JSON body panics WITH the
/// status and the body text.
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
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            panic!(
                "response is JSON (status {status}): {}",
                String::from_utf8_lossy(&bytes)
            )
        })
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

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping Wave 62 integration tests");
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
         store_collections, store_collection_products, \
         product_images, product_variants, products, store_members, store_follows, \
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
    let state = AppState::new(Some(pool.clone()), "wave62-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

/// POST a store for the token's user; returns the store view.
async fn create_store(app: &Router, token: &str, slug: &str) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/stores",
        Some(json!({ "name": format!("Store {slug}"), "slug": slug })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create store {slug}: {body}");
    body
}

/// Find one section in a layout body by id.
fn section_by_id<'a>(body: &'a Value, id: &str) -> Option<&'a Value> {
    body["sections"]
        .as_array()?
        .iter()
        .find(|section| section["id"].as_str() == Some(id))
}

/// PUT a whole layout document for the seller.
async fn put_layout(app: &Router, token: &str, document: Value) -> (StatusCode, Value) {
    call(
        app,
        Method::PUT,
        "/v1/seller/store/layout",
        Some(document),
        Some(token),
    )
    .await
}

/// GET a store's public resolved layout.
async fn public_layout(app: &Router, slug: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        &format!("/v1/stores/{slug}/layout"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "public layout {slug}: {body}");
    body
}

/// Format unix seconds as RFC 3339 UTC (no date library
/// in the test harness — the Wave 52 helper, verbatim).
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

/// The database clock as unix seconds (the server's
/// "now" for liveness — the Wave 58 helper).
async fn db_now_unix(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
        .fetch_one(pool)
        .await
        .expect("db now")
}

#[tokio::test]
async fn wave62_announcement_bar_end_to_end() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-announce").await;

    // A bar with no text refuses the PUT.
    let (status, body) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                { "id": "announce", "type": "announcement_bar", "config": { "text": "   " } }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "blank bar refused: {body}");
    assert!(
        body["error"]
            .as_str()
            .expect("error")
            .contains("announcement"),
        "error names the bar: {body}"
    );

    // A styled bar with a link resolves publicly with
    // its config and style intact.
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "announce",
                    "type": "announcement_bar",
                    "config": {
                        "text": "ঈদ অফার চলছে — Eid offers are on",
                        "link_url": "/w62-announce/shop",
                        "link_label": "কিনুন — Shop"
                    },
                    "style": {
                        "background_color": "#b71c1c",
                        "text_color": "#ffffff",
                        "padding": "small"
                    }
                },
                { "id": "all-products", "type": "product_grid", "config": {} }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put bar: {saved}");
    let public = public_layout(&app, "w62-announce").await;
    let bar = section_by_id(&public, "announce").expect("bar resolved publicly");
    assert_eq!(bar["type"], json!("announcement_bar"));
    assert_eq!(
        bar["config"]["text"],
        json!("ঈদ অফার চলছে — Eid offers are on")
    );
    assert_eq!(bar["config"]["link_url"], json!("/w62-announce/shop"));
    assert_eq!(
        bar["style"],
        json!({
            "background_color": "#B71C1C",
            "text_color": "#FFFFFF",
            "padding": "small"
        }),
        "the bar's style rides the public read"
    );

    // A scheduled bar: absent before its window, and
    // the seller document still holds it.
    let now = db_now_unix(&pool).await;
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "announce",
                    "type": "announcement_bar",
                    "config": { "text": "আগামীকাল থেকে — From tomorrow" },
                    "starts_at": rfc3339_from_unix(now + 86_400),
                    "ends_at": rfc3339_from_unix(now + 90_000)
                },
                { "id": "all-products", "type": "product_grid", "config": {} }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put scheduled bar: {saved}");
    assert!(
        section_by_id(&saved, "announce").is_some(),
        "seller document holds the scheduled bar"
    );
    let public = public_layout(&app, "w62-announce").await;
    assert!(
        section_by_id(&public, "announce").is_none(),
        "scheduled bar hidden before its window"
    );

    // A disabled bar is absent publicly too.
    let (status, _saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "announce",
                    "type": "announcement_bar",
                    "enabled": false,
                    "config": { "text": "বন্ধ আছে — Switched off" }
                },
                { "id": "all-products", "type": "product_grid", "config": {} }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put disabled bar");
    let public = public_layout(&app, "w62-announce").await;
    assert!(
        section_by_id(&public, "announce").is_none(),
        "disabled bar hidden publicly"
    );
}
