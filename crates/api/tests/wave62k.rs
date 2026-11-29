//! Wave 62 integration test: the media REAPER learns
//! the new reference shapes — an image a GALLERY item
//! points at, and a video banner's POSTER, are live
//! references: the reaper leaves both objects alone
//! while the layout references them, and collects them
//! once the layout row is gone. (The banner's video
//! itself is deliberately not a reference: the media
//! pipeline has no video upload path, so a video URL is
//! never one of this store's objects.)
//!
//! The fixture follows the admin-Media precedent: the
//! layout references the uploaded object by its
//! absolute own-host URL (`http://test/media/…`), the
//! spelling the layout validators admit and the reaper
//! parses.
//!
//! Gated on `DATABASE_URL`: when it is unset the test
//! returns early and passes, so a plain local
//! `cargo test` (no database) still passes. CI provides
//! a Postgres 16 service and sets `DATABASE_URL` for
//! the rust job.

use std::sync::Arc;

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use courier::CouriersConfig;
use api::media::LocalDiskStore;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const PNG_4X4: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82,
    0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0, 0, 38, 147, 9,
    41, 0, 0, 0, 16, 73, 68, 65, 84, 120, 218, 99, 56, 33, 39, 7,
    71, 12, 196, 113, 0, 177, 99, 16, 65, 211, 74, 204, 13, 0, 0, 0,
    0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const PNG_700X60: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82,
    0, 0, 2, 188, 0, 0, 0, 60, 8, 2, 0, 0, 0, 11, 247, 254,
    229, 0, 0, 0, 236, 73, 68, 65, 84, 120, 218, 237, 214, 49, 13, 0,
    0, 8, 4, 177, 87, 196, 128, 63, 188, 35, 129, 145, 165, 73, 21, 220,
    116, 169, 105, 0, 128, 83, 36, 0, 0, 76, 3, 0, 96, 26, 0, 0,
    211, 0, 0, 152, 6, 0, 192, 52, 0, 0, 166, 1, 0, 192, 52, 0,
    0, 166, 1, 0, 48, 13, 0, 128, 105, 0, 0, 76, 3, 0, 96, 26,
    0, 0, 211, 0, 0, 96, 26, 0, 0, 211, 0, 0, 152, 6, 0, 192,
    52, 0, 0, 166, 1, 0, 48, 13, 0, 128, 105, 0, 0, 48, 13, 0,
    128, 105, 0, 0, 76, 3, 0, 96, 26, 0, 0, 211, 0, 0, 152, 6,
    0, 192, 52, 0, 0, 152, 6, 0, 192, 52, 0, 0, 166, 1, 0, 48,
    13, 0, 128, 105, 0, 0, 76, 3, 0, 96, 26, 0, 0, 76, 3, 0,
    96, 26, 0, 0, 211, 0, 0, 152, 6, 0, 192, 52, 0, 0, 166, 1,
    0, 48, 13, 0, 0, 166, 1, 0, 48, 13, 0, 128, 105, 0, 0, 76,
    3, 0, 96, 26, 0, 0, 211, 0, 0, 152, 6, 0, 0, 211, 0, 0,
    152, 6, 0, 192, 52, 0, 0, 166, 1, 0, 48, 13, 0, 128, 105, 0,
    0, 76, 3, 0, 128, 105, 0, 0, 76, 3, 0, 96, 26, 0, 128, 31,
    11, 20, 67, 170, 20, 254, 97, 73, 71, 0, 0, 0, 0, 73, 69, 78,
    68, 174, 66, 96, 130,
];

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

/// GET a media path and return just the status — the
/// serve route answers bytes, not JSON.
async fn media_status(app: &Router, uri: &str) -> StatusCode {
    let request = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(Body::empty())
        .expect("request builds");
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router responds");
    response.status()
}

/// One part of a hand-built multipart body.
struct Part<'a> {
    name: &'a str,
    filename: Option<&'a str>,
    content_type: Option<&'a str>,
    data: &'a [u8],
}

/// Send one multipart/form-data request through the
/// router and return (status, JSON body) — the Wave 51
/// helper, verbatim.
async fn call_multipart(
    app: &Router,
    uri: &str,
    token: Option<&str>,
    parts: &[Part<'_>],
) -> (StatusCode, Value) {
    const BOUNDARY: &str = "----bdm-wave51-test-boundary";
    let mut body: Vec<u8> = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{BOUNDARY}\r\n").as_bytes());
        let mut disposition = format!("Content-Disposition: form-data; name=\"{}\"", part.name);
        if let Some(filename) = part.filename {
            disposition.push_str(&format!("; filename=\"{filename}\""));
        }
        body.extend_from_slice(disposition.as_bytes());
        body.extend_from_slice(b"\r\n");
        if let Some(content_type) = part.content_type {
            body.extend_from_slice(format!("Content-Type: {content_type}\r\n").as_bytes());
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(part.data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());

    let mut builder = Request::builder().method(Method::POST).uri(uri);
    if let Some(token) = token {
        builder = builder.header("Authorization", format!("Bearer {token}"));
    }
    let request = builder
        .header("Content-Type", format!("multipart/form-data; boundary={BOUNDARY}"))
        .body(Body::from(body))
        .expect("request builds");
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

/// Build the test app with a REAL temp-dir media store
/// (the reaper deletes files), plus a second handle on
/// the same state for driving the reaper directly.
/// Returns None when no database is configured.
async fn test_app() -> Option<(Router, AppState, PgPool)> {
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
    let media_dir = std::env::temp_dir().join(format!("bdm-wave62k-media-{}", Uuid::new_v4()));
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "wave62k-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers)
        .with_media_store(Arc::new(LocalDiskStore::new(media_dir)));
    let reaper_state = state.clone();
    Some((build_app(state), reaper_state, pool))
}

/// POST a store for the token's user; returns its id.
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

/// POST one active product into a store; returns its id.
async fn create_product(app: &Router, token: &str, store_id: &str, title: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": 100_000,
            "stock": 5,
            "status": "active"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create product {title}: {body}");
    body["id"].as_str().expect("product id").to_string()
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

/// Upload one product image; returns its relative
/// `/media/…` URL.
async fn upload_image(app: &Router, token: &str, product_id: &str, data: &[u8]) -> String {
    let (status, uploaded) = call_multipart(
        app,
        &format!("/v1/seller/products/{product_id}/images"),
        Some(token),
        &[Part {
            name: "file",
            filename: Some("photo.png"),
            content_type: Some("image/png"),
            data,
        }],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "upload image: {uploaded}");
    uploaded["url_original"]
        .as_str()
        .expect("original url")
        .to_string()
}

#[tokio::test]
async fn wave62_reaper_protects_gallery_and_poster_references() {
    let Some((app, reaper_state, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    let store_id = create_store(&app, &seller, "w62-reaper").await;
    let product_id = create_product(&app, &seller, &store_id, "Photo Product").await;

    // Two uploads: one will be the gallery's image, one
    // the video banner's poster. Both are ALSO product
    // images (an upload always is), so detach them from
    // the product afterwards — from then on, only the
    // layout references them.
    let gallery_url = upload_image(&app, &seller, &product_id, PNG_700X60).await;
    let poster_url = upload_image(&app, &seller, &product_id, PNG_4X4).await;
    assert_ne!(gallery_url, poster_url, "distinct uploads");
    sqlx::query("DELETE FROM product_images WHERE product_id = $1")
        .bind(Uuid::parse_str(&product_id).expect("product uuid"))
        .execute(&pool)
        .await
        .expect("detach product images");

    // The layout references both, in the absolute
    // own-host spelling the validators admit.
    let (status, saved) = put_layout(
        &app,
        &seller,
        json!({
            "version": 1,
            "sections": [
                {
                    "id": "pics",
                    "type": "gallery",
                    "config": {
                        "items": [{ "image_url": format!("http://test{gallery_url}") }]
                    }
                },
                {
                    "id": "clip",
                    "type": "video_banner",
                    "config": {
                        "video_url": "https://cdn.example.com/intro.mp4",
                        "poster_url": format!("http://test{poster_url}")
                    }
                }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put referencing layout: {saved}");

    // The reaper runs: both objects survive — they are
    // referenced by the layout's new shapes.
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reap runs");
    assert_eq!(report.failed, 0, "reap has no failures: {report:?}");
    assert_eq!(
        media_status(&app, &gallery_url).await,
        StatusCode::OK,
        "gallery image survives the reaper"
    );
    assert_eq!(
        media_status(&app, &poster_url).await,
        StatusCode::OK,
        "poster image survives the reaper"
    );

    // Remove the layout (a reset deletes the row): now
    // both are orphans and the next reap collects them.
    sqlx::query("DELETE FROM store_layouts WHERE store_id = $1")
        .bind(Uuid::parse_str(&store_id).expect("store uuid"))
        .execute(&pool)
        .await
        .expect("layout removed");
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reap runs again");
    assert!(
        report.deleted >= 2,
        "both orphans collected: {report:?}"
    );
    assert_eq!(
        media_status(&app, &gallery_url).await,
        StatusCode::NOT_FOUND,
        "gallery image collected once unreferenced"
    );
    assert_eq!(
        media_status(&app, &poster_url).await,
        StatusCode::NOT_FOUND,
        "poster collected once unreferenced"
    );
}
