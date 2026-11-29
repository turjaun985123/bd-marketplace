//! Admin media remake, file C: the orphan reaper's
//! COMPLETE reference census, pinned arm by arm. The
//! reaper has twice deleted live images every worker
//! cycle because `known_media_keys` missed a reference
//! family (home_banners at the banners remake,
//! store_posts covers at the content remake). This
//! file seeds a live object for EVERY reference class
//! the census found, runs the reaper, and asserts
//! survival — then removes references one class at a
//! time and asserts collection:
//!
//! - product image (column arm)
//! - review photo (column arm — the stored key, not a
//!   reconstruction)
//! - store branding logo (URL arm)
//! - home banner image (column arm)
//! - blog post cover (URL arm, derived-size URL)
//! - storefront layout image (the arm this remake
//!   ADDS: a layout section's `image_url` in the
//!   absolute own-host form the validators admit)
//! - branding in the absolute own-host form (the URL
//!   arm hardening)
//! - a true orphan (row deleted) — collected, while
//!   everything referenced still serves.
//!
//! The small helpers are copied from the Wave 51 test
//! on purpose, since integration test files stay
//! self-contained.
//!
//! Gated on `DATABASE_URL`: without it the test skips
//! cleanly so a plain local `cargo test` (no database)
//! still passes. CI provides a Postgres 16 service and
//! sets `DATABASE_URL` for the rust job.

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

/// A real 700x60 PNG (solid green) — copied verbatim
/// from the Wave 51 test.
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

/// A real 4x4 PNG (solid red) — copied verbatim from
/// the Wave 51 test.
const PNG_4X4: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82,
    0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0, 0, 38, 147, 9,
    41, 0, 0, 0, 16, 73, 68, 65, 84, 120, 218, 99, 56, 33, 39, 7,
    71, 12, 196, 113, 0, 177, 99, 16, 65, 211, 74, 204, 13, 0, 0, 0,
    0, 73, 69, 78, 68, 174, 66, 96, 130,
];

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
        let mut disposition =
            format!("Content-Disposition: form-data; name=\"{}\"", part.name);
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
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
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

/// Upload one image file (the PNG bytes) through a
/// multipart endpoint; returns (status, body).
async fn upload_png(
    app: &Router,
    uri: &str,
    token: &str,
    bytes: &[u8],
) -> (StatusCode, Value) {
    call_multipart(
        app,
        uri,
        Some(token),
        &[Part {
            name: "file",
            filename: Some("photo.png"),
            content_type: Some("image/png"),
            data: bytes,
        }],
    )
    .await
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

/// Login, then promote the new user to admin by id
/// (login BEFORE promotion — the Wave 51 §19 order).
async fn login_admin(app: &Router, pool: &PgPool, phone: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/auth/request-otp",
        Some(json!({ "phone": phone })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin request-otp: {body}");
    let dev_otp = body["dev_otp"].as_str().expect("dev otp").to_string();
    let (status, verified) = call(
        app,
        Method::POST,
        "/v1/auth/verify-otp",
        Some(json!({ "phone": phone, "code": dev_otp })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin verify-otp: {verified}");
    let admin_id = verified["user"]["id"].as_str().expect("admin id").to_string();
    sqlx::query("UPDATE users SET is_admin = true WHERE id = $1")
        .bind(uuid::Uuid::parse_str(&admin_id).expect("admin id parses"))
        .execute(pool)
        .await
        .expect("promote admin");
    verified["token"].as_str().expect("token issued").to_string()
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

/// Create an active product; returns the product id.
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

/// Add a variant-less product to the buyer's cart.
async fn add_to_cart(app: &Router, token: &str, product_id: &str, quantity: i64) {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/cart/items",
        Some(json!({
            "product_id": product_id,
            "variant_id": null,
            "quantity": quantity
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "add to cart: {body}");
}

/// Checkout the buyer's current cart with COD; returns the order.
async fn checkout_cod(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/orders",
        Some(json!({
            "delivery_name": "Test Buyer",
            "delivery_phone": "01999999999",
            "delivery_address": "House 9, Road 3, Khulna",
            "delivery_zone": "inside_dhaka",
            "payment_method": "cod"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "cod checkout: {body}");
    body
}

/// Move one sub-order to a new status as its seller.
async fn set_sub_order_status(
    app: &Router,
    token: &str,
    sub_order_id: &str,
    status: &str,
) -> (StatusCode, Value) {
    let uri = format!("/v1/seller/sub-orders/{sub_order_id}/status");
    call(
        app,
        Method::PATCH,
        &uri,
        Some(json!({ "status": status })),
        Some(token),
    )
    .await
}

/// Buy a variant-less product and walk it to delivered
/// through the DEV courier (the Wave 51 helper,
/// specialised to no-variant products).
async fn buy_and_deliver(app: &Router, buyer: &str, seller: &str, product_id: &str) {
    add_to_cart(app, buyer, product_id, 1).await;
    let order = checkout_cod(app, buyer).await;
    let sub_order_id = order["sub_orders"][0]["id"]
        .as_str()
        .expect("sub-order id")
        .to_string();

    let (status, body) = set_sub_order_status(app, seller, &sub_order_id, "confirmed").await;
    assert_eq!(status, StatusCode::OK, "confirm: {body}");

    let uri = format!("/v1/seller/sub-orders/{sub_order_id}/shipment");
    let (status, shipment) = call(app, Method::POST, &uri, Some(json!({})), Some(seller)).await;
    assert_eq!(status, StatusCode::CREATED, "book shipment: {shipment}");
    let shipment_id = shipment["id"].as_str().expect("shipment id").to_string();

    // Four polls walk the DEV courier created -> delivered.
    for _ in 0..4 {
        let uri = format!("/v1/shipments/{shipment_id}/refresh");
        let (status, _) = call(app, Method::POST, &uri, None, Some(seller)).await;
        assert_eq!(status, StatusCode::OK, "refresh");
    }
}

#[tokio::test]
async fn adminmediac_reaper_census() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin media test C");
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

    let media_root = std::env::temp_dir().join(format!(
        "bdm-adminmedia-c-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "adminmediac-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers)
        .with_media_store(Arc::new(LocalDiskStore::new(media_root.clone())));
    // A clone for the direct reaper calls (the reaper is
    // a worker job — the test drives the service
    // function the worker calls, there is no HTTP route).
    let reaper_state = state.clone();
    let app = build_app(state);

    let seller = login(&app, "01763000001").await;
    let store = create_store(&app, &seller, "am-reap").await;
    let store_uuid = uuid::Uuid::parse_str(&store).expect("store id parses");
    let product = create_product(&app, &seller, &store, "Reap Shoe", 100_000, 10).await;

    // Arm 1 — product image.
    let (status, uploaded) = upload_png(
        &app,
        &format!("/v1/seller/products/{product}/images"),
        &seller,
        PNG_700X60,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "product upload: {uploaded}");
    let product_url = uploaded["url_original"]
        .as_str()
        .expect("product original url")
        .to_string();

    // Arm 2 — branding logo.
    let (status, branded) = upload_png(
        &app,
        "/v1/seller/store/branding-image?kind=logo",
        &seller,
        PNG_700X60,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "branding upload: {branded}");
    let logo_url = branded["logo_url"].as_str().expect("logo url").to_string();

    // Arm 3 — review photo (real purchase flow).
    let buyer = login(&app, "01763000003").await;
    buy_and_deliver(&app, &buyer, &seller, &product).await;
    let (status, review) = call(
        &app,
        Method::POST,
        &format!("/v1/products/{product}/reviews"),
        Some(json!({ "rating": 5, "body": "খুব ভালো জুতা।" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "review: {review}");
    let review_id = review["id"].as_str().expect("review id").to_string();
    let (status, with_photo) = upload_png(
        &app,
        &format!("/v1/reviews/{review_id}/image"),
        &buyer,
        PNG_700X60,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "review photo: {with_photo}");
    let review_url = with_photo["image_url"]
        .as_str()
        .expect("review photo url")
        .to_string();

    // Arm 4 — blog post cover.
    let (status, post) = call(
        &app,
        Method::POST,
        "/v1/seller/store/posts",
        Some(json!({
            "slug": "reap-post",
            "title": "রিপ পোস্ট",
            "body": "কভারসহ পোস্ট।",
            "status": "published"
        })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "post: {post}");
    let post_id = post["id"].as_str().expect("post id").to_string();
    let (status, covered) = upload_png(
        &app,
        &format!("/v1/seller/store/posts/{post_id}/cover-image"),
        &seller,
        PNG_4X4,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "cover upload: {covered}");
    let cover_url = covered["cover_image_url"]
        .as_str()
        .expect("cover url")
        .to_string();

    // Arm 5 — home banner image.
    let admin = login_admin(&app, &pool, "01763000009").await;
    let (status, banner) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Reap Banner" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "banner: {banner}");
    let banner_id = banner["id"].as_str().expect("banner id").to_string();
    let (status, imaged) = upload_png(
        &app,
        &format!("/v1/admin/banners/{banner_id}/image"),
        &admin,
        PNG_700X60,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "banner image: {imaged}");
    let banner_url = imaged["image_url"].as_str().expect("banner url").to_string();

    // --------------------------------------------------
    // Reap 1: every arm referenced — nothing is
    // collected, nothing fails, everything serves.
    // --------------------------------------------------
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reap 1");
    assert_eq!(report.deleted, 0, "reap 1 collects nothing: {report:?}");
    assert_eq!(report.failed, 0, "reap 1 fails nothing: {report:?}");
    for url in [&product_url, &logo_url, &review_url, &cover_url, &banner_url] {
        assert_eq!(
            media_status(&app, url).await,
            StatusCode::OK,
            "referenced object serves after reap: {url}"
        );
    }

    // --------------------------------------------------
    // Arm 6 — the storefront LAYOUT arm (new in this
    // remake): the layout's image_banner points at the
    // logo in the ABSOLUTE own-host form; the branding
    // column is then cleared, so the layout is the
    // logo's ONLY remaining reference. It must survive.
    // --------------------------------------------------
    let absolute_logo = format!("http://test{logo_url}");
    let (status, saved) = call(
        &app,
        Method::PUT,
        "/v1/seller/store/layout",
        Some(json!({
            "sections": [
                {
                    "id": "campaign",
                    "type": "image_banner",
                    "config": {
                        "image_url": absolute_logo,
                        "link_url": "/browse",
                        "caption": "ক্যাম্পেইন"
                    }
                }
            ]
        })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put layout: {saved}");
    sqlx::query("UPDATE stores SET logo_url = NULL WHERE id = $1")
        .bind(store_uuid)
        .execute(&pool)
        .await
        .expect("clear branding logo column");
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reap 2");
    assert_eq!(
        report.deleted, 0,
        "the layout reference alone protects the logo: {report:?}"
    );
    assert_eq!(
        media_status(&app, &logo_url).await,
        StatusCode::OK,
        "logo survives on the layout arm"
    );

    // Remove the layout — the logo's last reference —
    // and it IS collected.
    sqlx::query("DELETE FROM store_layouts WHERE store_id = $1")
        .bind(store_uuid)
        .execute(&pool)
        .await
        .expect("delete layout");
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reap 3");
    assert!(
        report.deleted >= 1,
        "the unreferenced logo is collected: {report:?}"
    );
    assert_eq!(
        media_status(&app, &logo_url).await,
        StatusCode::NOT_FOUND,
        "logo is gone once nothing references it"
    );

    // --------------------------------------------------
    // Arm 7 — branding in the ABSOLUTE own-host form:
    // re-upload the logo, then point the branding
    // column at the absolute URL (the form the
    // branding validator admits). The URL arm must
    // still protect the objects.
    // --------------------------------------------------
    let (status, branded) = upload_png(
        &app,
        "/v1/seller/store/branding-image?kind=logo",
        &seller,
        PNG_700X60,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "logo re-upload: {branded}");
    let absolute_logo = format!(
        "http://test{}",
        branded["logo_url"].as_str().expect("logo url")
    );
    let (status, branding) = call(
        &app,
        Method::PUT,
        "/v1/seller/store/branding",
        Some(json!({ "logo_url": absolute_logo })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "branding put: {branding}");
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reap 4");
    assert_eq!(
        report.deleted, 0,
        "the absolute own-host branding URL protects the logo: {report:?}"
    );
    assert_eq!(
        media_status(&app, &logo_url).await,
        StatusCode::OK,
        "logo survives the absolute-form reap"
    );

    // --------------------------------------------------
    // The true orphan: a product image whose ROW is
    // deleted out from under its objects is collected,
    // while every referenced object keeps serving.
    // --------------------------------------------------
    let (status, orphan) = upload_png(
        &app,
        &format!("/v1/seller/products/{product}/images"),
        &seller,
        PNG_4X4,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "orphan upload: {orphan}");
    let orphan_id = orphan["id"].as_str().expect("orphan id").to_string();
    let orphan_url = orphan["url_original"]
        .as_str()
        .expect("orphan url")
        .to_string();
    sqlx::query("DELETE FROM product_images WHERE id = $1")
        .bind(uuid::Uuid::parse_str(&orphan_id).expect("orphan id parses"))
        .execute(&pool)
        .await
        .expect("delete orphan row");
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reap 5");
    assert!(
        report.deleted >= 1,
        "the true orphan is collected: {report:?}"
    );
    assert_eq!(report.failed, 0, "reap 5 fails nothing: {report:?}");
    assert_eq!(
        media_status(&app, &orphan_url).await,
        StatusCode::NOT_FOUND,
        "orphan object is gone"
    );
    for url in [&product_url, &logo_url, &review_url, &cover_url, &banner_url] {
        assert_eq!(
            media_status(&app, url).await,
            StatusCode::OK,
            "referenced object still serves: {url}"
        );
    }
}
