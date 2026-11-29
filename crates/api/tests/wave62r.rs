//! Wave 62 integration test: STORAGE BACKWARD
//! COMPATIBILITY — a layout row written by a Wave 58
//! build (its JSON knows nothing of `style`) reads and
//! resolves exactly as it did before Wave 62, with no
//! style key appearing anywhere; and a row carrying a
//! FUTURE type with a style this build does not know
//! (written directly in SQL, as a newer build would)
//! comes back through the seller read verbatim and is
//! skipped — not mangled — on the public read. The
//! JSONB document needed no migration precisely
//! because both directions are tolerant like this.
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
use uuid::Uuid;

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

/// Write a layout row directly in SQL — the storage
/// shape a different build would have left behind.
async fn write_layout_row(pool: &PgPool, store_id: &str, document: Value) {
    sqlx::query(
        "INSERT INTO store_layouts (store_id, layout, updated_by) \
         VALUES ($1, $2, NULL) \
         ON CONFLICT (store_id) DO UPDATE SET layout = EXCLUDED.layout",
    )
    .bind(Uuid::parse_str(store_id).expect("store uuid"))
    .bind(document)
    .execute(pool)
    .await
    .expect("layout row written");
}

#[tokio::test]
async fn wave62_layout_rows_from_other_builds_read_cleanly() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    let store = create_store(&app, &seller, "w62-legacy").await;
    let store_id = store["id"].as_str().expect("store id").to_string();

    // A Wave 58-shaped document: no style key anywhere.
    write_layout_row(
        &pool,
        &store_id,
        json!({
            "version": 1,
            "sections": [
                { "id": "hero", "type": "hero", "enabled": true, "config": {} },
                {
                    "id": "note",
                    "type": "rich_text",
                    "enabled": true,
                    "config": { "body": "পুরনো লেখা — Written by Wave 58" }
                }
            ]
        }),
    )
    .await;
    let doc = seller_layout(&app, &seller).await;
    assert_eq!(doc["is_custom"], json!(true));
    for section in doc["sections"].as_array().expect("sections") {
        assert!(
            section.get("style").is_none(),
            "legacy section {} gains no style key on read",
            section["id"]
        );
    }
    let public = public_layout(&app, "w62-legacy").await;
    let note = section_by_id(&public, "note").expect("legacy note resolves");
    assert_eq!(note["config"]["body"], json!("পুরনো লেখা — Written by Wave 58"));
    assert!(note.get("style").is_none());

    // A future build's document: an unknown type whose
    // style carries values this build would refuse for
    // its own types.
    write_layout_row(
        &pool,
        &store_id,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "try-on",
                    "type": "ar_try_on",
                    "enabled": true,
                    "config": { "model": "v3" },
                    "style": { "align": "sideways", "background_color": "not-a-colour" }
                },
                { "id": "all-products", "type": "product_grid", "enabled": true, "config": {} }
            ]
        }),
    )
    .await;
    let doc = seller_layout(&app, &seller).await;
    let future = section_by_id(&doc, "try-on").expect("future section read back");
    assert_eq!(
        future["style"],
        json!({ "align": "sideways", "background_color": "not-a-colour" }),
        "the future style comes back verbatim — never validated, never stripped"
    );
    assert_eq!(future["config"], json!({ "model": "v3" }));
    let public = public_layout(&app, "w62-legacy").await;
    assert!(
        section_by_id(&public, "try-on").is_none(),
        "the future type is skipped publicly, not mangled"
    );
    assert!(
        section_by_id(&public, "all-products").is_some(),
        "the known sections still resolve around it"
    );
}
