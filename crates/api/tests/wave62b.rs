//! Wave 62 integration test: style VALIDATION — a bad
//! colour, a bad alignment, or a bad padding refuses
//! the whole PUT with a bilingual error naming the
//! section, and stores nothing; an emptied style
//! normalises away (no `style` key survives); an
//! UNKNOWN (future) type's style is carried verbatim,
//! unvalidated, exactly like its config (the
//! forward-tolerance rule), and the section is skipped
//! on the public read.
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

/// One styled rich-text section document with the given
/// style value, for the refusal cases.
fn styled_doc(style: Value) -> Value {
    json!({
        "version": 1,
        "sections": [
            { "id": "hero", "type": "hero", "config": {} },
            {
                "id": "note",
                "type": "rich_text",
                "config": { "body": "Hello" },
                "style": style
            }
        ]
    })
}

#[tokio::test]
async fn wave62_style_refusals_empty_style_and_unknown_type_carry() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-refusals").await;

    // Each bad style refuses the whole PUT, naming the
    // section (position 2, rich_text) and the field.
    for (style, needle) in [
        (json!({ "background_color": "red" }), "background colour"),
        (json!({ "background_color": "1234567" }), "background colour"),
        (json!({ "text_color": "#12345" }), "text colour"),
        (json!({ "align": "justified" }), "alignment"),
        (json!({ "align": "CENTER" }), "alignment"),
        (json!({ "padding": "10px" }), "padding"),
    ] {
        let (status, body) = put_layout(&app, &seller, styled_doc(style)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "bad style refused: {body}");
        let message = body["error"].as_str().expect("error message");
        assert!(
            message.contains("section 2"),
            "error names the section: {message}"
        );
        assert!(
            message.contains(needle),
            "error names the field ({needle}): {message}"
        );
    }
    // Nothing was stored by any refusal: the store is
    // still on the platform default.
    let doc = seller_layout(&app, &seller).await;
    assert_eq!(doc["is_custom"], json!(false), "refusals store nothing");

    // An emptied style normalises away entirely.
    let (status, saved) = put_layout(
        &app,
        &seller,
        styled_doc(json!({
            "background_color": "  ",
            "align": "",
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "empty style accepted: {saved}");
    let note = section_by_id(&saved, "note").expect("note saved");
    assert!(
        note.get("style").is_none(),
        "emptied style leaves no key: {note}"
    );

    // An explicitly empty style object does the same.
    let (status, saved) = put_layout(&app, &seller, styled_doc(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "empty style object accepted: {saved}");
    let note = section_by_id(&saved, "note").expect("note saved");
    assert!(note.get("style").is_none(), "no style key: {note}");

    // A future type's style is carried verbatim — this
    // build does not judge a shape that is not its own,
    // exactly like the type's config.
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "future",
                    "type": "ar_try_on",
                    "config": { "model": "v2" },
                    "style": { "align": "justified", "background_color": "not-a-colour" }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "future type accepted: {saved}");
    let future = section_by_id(&saved, "future").expect("future saved");
    assert_eq!(
        future["style"],
        json!({ "align": "justified", "background_color": "not-a-colour" }),
        "future style carried verbatim"
    );
    assert_eq!(future["config"], json!({ "model": "v2" }));
    // And it is skipped on the public read, style and
    // all — the renderer never sees it.
    let public = public_layout(&app, "w62-refusals").await;
    assert!(
        section_by_id(&public, "future").is_none(),
        "future type skipped publicly"
    );
}
