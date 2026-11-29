//! Wave 62 integration test: RE-SAVE FIDELITY — the
//! editor's whole-document save must not erode what it
//! did not touch: a styled section's style survives a
//! re-save that only changes ANOTHER section's config,
//! and a style-only re-save changes nothing else. The
//! document version stays 1 across every save (styles
//! did not bump it), and a PUT that omits `version`
//! entirely is accepted as the current version.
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

#[tokio::test]
async fn wave62_resave_fidelity_and_version_stability() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-fidelity").await;

    let document = json!({
        "version": 1,
        "sections": [
            {
                "id": "note",
                "type": "rich_text",
                "config": { "body": "আসল লেখা" },
                "style": {
                    "background_color": "#FFF8E1",
                    "align": "center",
                    "padding": "large"
                }
            },
            {
                "id": "words",
                "type": "testimonials",
                "config": { "items": [{ "quote": "ভালো" }] }
            }
        ]
    });
    let (status, saved) = put_layout(&app, &seller, document).await;
    assert_eq!(status, StatusCode::OK, "put original: {saved}");
    assert_eq!(saved["version"], json!(1));

    // Re-save changing ONLY the testimonials quote: the
    // styled note must come back untouched, field for
    // field.
    let mut edited = saved.clone();
    edited["sections"][1]["config"]["items"][0]["quote"] = json!("খুব ভালো");
    let (status, resaved) = put_layout(&app, &seller, edited).await;
    assert_eq!(status, StatusCode::OK, "re-save: {resaved}");
    let note = section_by_id(&resaved, "note").expect("note survives");
    assert_eq!(
        note["style"],
        json!({
            "background_color": "#FFF8E1",
            "align": "center",
            "padding": "large"
        }),
        "an unrelated edit leaves the style exactly as saved"
    );
    assert_eq!(note["config"]["body"], json!("আসল লেখা"));

    // A style-only re-save changes nothing else, and
    // the version is still 1.
    let mut restyled = resaved.clone();
    restyled["sections"][0]["style"]["align"] = json!("right");
    let (status, resaved) = put_layout(&app, &seller, restyled).await;
    assert_eq!(status, StatusCode::OK, "style-only re-save: {resaved}");
    assert_eq!(resaved["version"], json!(1), "styles never bumped the version");
    let words = section_by_id(&resaved, "words").expect("words survive");
    assert_eq!(
        words["config"]["items"][0]["quote"],
        json!("খুব ভালো"),
        "the earlier config edit survived the style-only save"
    );

    // A PUT with no version field at all is the current
    // version by assumption, and round-trips identically.
    let mut no_version = resaved.clone();
    no_version.as_object_mut().expect("object").remove("version");
    // The seller view carries read-model fields the PUT
    // body does not take; send just the document core.
    let body = json!({
        "sections": no_version["sections"]
    });
    let (status, resaved) = put_layout(&app, &seller, body).await;
    assert_eq!(status, StatusCode::OK, "versionless PUT: {resaved}");
    assert_eq!(resaved["version"], json!(1));
    let doc = seller_layout(&app, &seller).await;
    assert_eq!(doc, resaved, "the stored document is the last save");
}
