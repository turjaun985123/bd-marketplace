//! Wave 62 integration test: the section STYLE
//! round-trip — a styled section's style is validated,
//! normalised (hex colours to uppercase), stored, and
//! served identically on the seller read and the public
//! resolved read, as a sibling of `config`; a section
//! with NO style serialises with no `style` key at all,
//! on both reads, for a customised store AND for a store
//! still on the platform default layout (the
//! byte-equivalence law: Wave 62 changes nothing for a
//! store that never styles a section).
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
/// status and the body text — extractor rejections are
/// plain text, and a bare "response is JSON" panic
/// hides exactly the evidence a failure needs.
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

/// GET the seller's layout document.
async fn seller_layout(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        "/v1/seller/store/layout",
        None,
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller layout: {body}");
    body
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

#[tokio::test]
async fn wave62_style_round_trip_and_unstyled_byte_shape() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-style").await;

    // A layout with three sections: an unstyled hero, a
    // fully styled rich text (lowercase hex on the way
    // in), and a grid with a partial style.
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                { "id": "hero", "type": "hero", "config": {} },
                {
                    "id": "note",
                    "type": "rich_text",
                    "config": { "heading": "আমাদের কথা", "body": "স্বাগতম" },
                    "style": {
                        "background_color": "#e8f5e9",
                        "text_color": "#1a1a1a",
                        "align": "center",
                        "padding": "large"
                    }
                },
                {
                    "id": "all-products",
                    "type": "product_grid",
                    "config": {},
                    "style": { "align": "right" }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put styled layout: {saved}");

    // The PUT response itself carries the normalised
    // style: hex colours are stored uppercase.
    let note = section_by_id(&saved, "note").expect("note in saved");
    assert_eq!(
        note["style"],
        json!({
            "background_color": "#E8F5E9",
            "text_color": "#1A1A1A",
            "align": "center",
            "padding": "large"
        }),
        "style normalised on the saved document"
    );
    // The unstyled hero has NO style key — not null, not
    // an empty object: no key at all.
    let hero = section_by_id(&saved, "hero").expect("hero in saved");
    assert!(
        hero.get("style").is_none(),
        "unstyled section serialises without a style key: {hero}"
    );
    // A partial style carries only its set fields.
    let grid = section_by_id(&saved, "all-products").expect("grid in saved");
    assert_eq!(grid["style"], json!({ "align": "right" }));

    // The seller re-read agrees, field for field.
    let fetched = seller_layout(&app, &seller).await;
    assert_eq!(fetched, saved, "seller re-read equals the saved document");

    // The public resolved read carries the same style on
    // the same sections (the renderer reads it from
    // here), and the hero resolves with no style key.
    let public = public_layout(&app, "w62-style").await;
    let public_note = section_by_id(&public, "note").expect("note resolved");
    assert_eq!(
        public_note["style"],
        json!({
            "background_color": "#E8F5E9",
            "text_color": "#1A1A1A",
            "align": "center",
            "padding": "large"
        }),
        "public read carries the style"
    );
    let public_hero = section_by_id(&public, "hero").expect("hero resolved");
    assert!(public_hero.get("style").is_none());
    let public_grid = section_by_id(&public, "all-products").expect("grid resolved");
    assert_eq!(public_grid["style"], json!({ "align": "right" }));

    // A second store that never opens the editor: the
    // default layout's nine sections carry no style key
    // on either read — Wave 62 is invisible to it.
    let other = login(&app, "01722222222").await;
    create_store(&app, &other, "w62-untouched").await;
    let default_doc = seller_layout(&app, &other).await;
    assert_eq!(default_doc["is_custom"], json!(false));
    for section in default_doc["sections"].as_array().expect("default sections") {
        assert!(
            section.get("style").is_none(),
            "default section {} has no style key",
            section["id"]
        );
    }
    let default_public = public_layout(&app, "w62-untouched").await;
    for section in default_public["sections"].as_array().expect("resolved sections") {
        assert!(
            section.get("style").is_none(),
            "resolved default section {} has no style key",
            section["id"]
        );
    }
}
