//! Wave 62 integration test: the BYTE-EQUIVALENCE law
//! at the document level — a store on the platform
//! default layout receives a seller document whose
//! top-level keys are exactly the Wave 58 set, and
//! every section object carries exactly the Wave 58
//! keys (`id`, `type`, `enabled`, `config` — no
//! `style`, no `starts_at`/`ends_at` husks). Wave 62's
//! fields exist only when a seller sets them; the
//! default document's shape is frozen.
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

/// The sorted key set of a JSON object.
fn key_set(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .expect("object")
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

#[tokio::test]
async fn wave62_default_document_shape_is_frozen() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-frozen").await;

    let doc = seller_layout(&app, &seller).await;
    assert_eq!(doc["is_custom"], json!(false));
    assert_eq!(
        key_set(&doc),
        vec![
            "is_custom",
            "sections",
            "store_id",
            "store_slug",
            "updated_at",
            "version"
        ],
        "the seller view's top-level keys are the Wave 58 set"
    );
    let sections = doc["sections"].as_array().expect("sections");
    assert_eq!(sections.len(), 9, "the default is still nine sections");
    for section in sections {
        assert_eq!(
            key_set(section),
            vec!["config", "enabled", "id", "type"],
            "default section {} carries exactly the Wave 58 keys",
            section["id"]
        );
    }

    // The catalogue's shape grew additively only: the
    // Wave 58 fields are all present, and the Wave 62
    // fields ride alongside them.
    let (status, cat) = call(
        &app,
        Method::GET,
        "/v1/seller/store/layout/catalogue",
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "catalogue: {cat}");
    for field in [
        "version",
        "max_sections",
        "types",
        "presets",
        "rail_sources",
        "category_grid_modes",
        "style_aligns",
        "style_paddings",
        "style_presets",
    ] {
        assert!(cat.get(field).is_some(), "catalogue carries {field}");
    }
    let style_presets = cat["style_presets"].as_array().expect("style presets");
    let preset_keys: Vec<&str> = style_presets
        .iter()
        .map(|preset| preset["key"].as_str().expect("preset key"))
        .collect();
    assert_eq!(preset_keys, vec!["dark-band", "soft-tint", "centred-roomy"]);
    let dark = &style_presets[0];
    assert_eq!(
        dark["style"],
        json!({
            "background_color": "#212121",
            "text_color": "#FFFFFF",
            "align": "center",
            "padding": "medium"
        }),
        "the dark-band bundle is served as data"
    );
}
