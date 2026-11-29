//! Wave 62 integration test: ALL THIRTEEN section
//! types in one layout — the editor's full palette
//! saves as one document (the seller read holds all
//! thirteen in the saved order), and the public read
//! resolves every type that has something to show, in
//! the same relative order, each carrying the payload
//! its renderer needs. A catalogue-driven fixture: the
//! thirteen ids are asserted against the catalogue the
//! editor itself reads, so a future type added to the
//! catalogue without a fixture here fails loudly.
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

/// POST one active product into a store; returns the
/// (flat) product view.
async fn create_product(
    app: &Router,
    token: &str,
    store_id: &str,
    title: &str,
    price_poisha: i64,
) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": price_poisha,
            "stock": 10,
            "status": "active",
            "category": "Saree"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create product {title}: {body}");
    body
}

/// The ids of a layout body's sections, in order.
fn section_ids(body: &Value) -> Vec<String> {
    body["sections"]
        .as_array()
        .expect("sections array")
        .iter()
        .map(|section| section["id"].as_str().expect("section id").to_string())
        .collect()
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

/// GET the layout catalogue.
async fn catalogue(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        "/v1/seller/store/layout/catalogue",
        None,
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "catalogue: {body}");
    body
}

#[tokio::test]
async fn wave62_all_thirteen_types_in_one_layout() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    let store = create_store(&app, &seller, "w62-all").await;
    let store_id = store["id"].as_str().expect("store id").to_string();
    let product = create_product(&app, &seller, &store_id, "শাড়ি — Saree", 150_000).await;
    let product_id = product["id"].as_str().expect("product id").to_string();

    // store_info resolves only when the store has an
    // about text — set it through the branding surface.
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/seller/store/branding",
        Some(json!({ "about": "তেরো ধরনের সেকশনের দোকান।" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set about: {body}");

    // The catalogue itself must list thirteen types —
    // the fixture below is written against exactly that
    // palette.
    let cat = catalogue(&app, &seller).await;
    let catalogue_types: Vec<&str> = cat["types"]
        .as_array()
        .expect("catalogue types")
        .iter()
        .map(|entry| entry["section_type"].as_str().expect("type name"))
        .collect();
    assert_eq!(catalogue_types.len(), 13, "thirteen types in the catalogue");

    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                { "id": "announce", "type": "announcement_bar",
                  "config": { "text": "সব ধরন একসাথে — All types together" } },
                { "id": "hero", "type": "hero", "config": {} },
                { "id": "note", "type": "rich_text",
                  "config": { "body": "স্বাগতম" } },
                { "id": "clip", "type": "video_banner",
                  "config": { "video_url": "https://cdn.example.com/v.mp4" } },
                { "id": "rail", "type": "product_rail",
                  "config": { "source": "manual", "product_ids": [product_id] } },
                { "id": "shelf", "type": "collection_shelf", "config": {} },
                { "id": "words", "type": "testimonials",
                  "config": { "items": [{ "quote": "খুব ভালো।" }] } },
                { "id": "cats", "type": "category_grid", "config": {} },
                { "id": "pics", "type": "gallery",
                  "config": { "items": [{ "image_url": "https://cdn.example.com/a.jpg" }] } },
                { "id": "all-products", "type": "product_grid", "config": {} },
                { "id": "banner", "type": "image_banner",
                  "config": { "image_url": "https://cdn.example.com/b.jpg" } },
                { "id": "info", "type": "store_info", "config": {} },
                { "id": "faq", "type": "faq",
                  "config": { "items": [{ "question": "ডেলিভারি?", "answer": "সারা দেশে।" }] } }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put thirteen-type layout: {saved}");

    // The seller document holds all thirteen, in order,
    // and its type sequence is exactly the catalogue's
    // palette (in fixture order).
    let doc = seller_layout(&app, &seller).await;
    assert_eq!(
        section_ids(&doc),
        vec![
            "announce", "hero", "note", "clip", "rail", "shelf", "words", "cats",
            "pics", "all-products", "banner", "info", "faq"
        ]
    );
    let doc_types: Vec<&str> = doc["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .map(|section| section["type"].as_str().expect("section type"))
        .collect();
    for kind in &doc_types {
        assert!(
            catalogue_types.contains(kind),
            "fixture type {kind} is in the catalogue"
        );
    }

    // The public read resolves the types that have
    // something to show, in the same relative order.
    // (The collection shelf is empty — no collections
    // exist — so it drops, as Wave 58 law requires.)
    let public = public_layout(&app, "w62-all").await;
    let public_ids = section_ids(&public);
    let expected = [
        "announce", "hero", "note", "clip", "rail", "words", "cats", "pics",
        "all-products", "banner", "info", "faq",
    ];
    assert_eq!(public_ids, expected, "resolved order and membership");

    // Each new type carries its renderer's payload.
    let words = section_by_id(&public, "words").expect("words resolved");
    assert_eq!(words["testimonials"][0]["quote"], json!("খুব ভালো।"));
    let pics = section_by_id(&public, "pics").expect("pics resolved");
    assert_eq!(pics["gallery_items"][0]["image_url"], json!("https://cdn.example.com/a.jpg"));
    let clip = section_by_id(&public, "clip").expect("clip resolved");
    assert_eq!(
        clip["config"]["video_url"],
        json!("https://cdn.example.com/v.mp4")
    );
    let announce = section_by_id(&public, "announce").expect("announce resolved");
    assert_eq!(
        announce["config"]["text"],
        json!("সব ধরন একসাথে — All types together")
    );
    let rail = section_by_id(&public, "rail").expect("rail resolved");
    assert_eq!(
        rail["products"]
            .as_array()
            .expect("rail products")
            .len(),
        1,
        "the manual rail resolves its one product"
    );
}
