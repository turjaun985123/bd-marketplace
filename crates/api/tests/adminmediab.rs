//! Admin media remake, file B: the detail read and
//! the delete canon. The detail returns the item plus
//! its REFERENCES — computed by the one function the
//! delete guard also uses — and the delete follows
//! the gate order: reason validated FIRST (required),
//! in-use images (primary / sole / variant-pinned)
//! refused 409 with the uses named unless the admin
//! states force, and a successful delete writes ONE
//! `media_delete` audit row with a full snapshot and
//! notifies the store owner with the reason, in the
//! same transaction.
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
        match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => panic!(
                "response is JSON ({error}); status {status}; body: {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
    };
    (status, parsed)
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
        match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => panic!(
                "response is JSON ({error}); status {status}; body: {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
    };
    (status, parsed)
}

/// Upload one image to a product; returns the image view.
async fn upload_image(app: &Router, token: &str, product_id: &str, bytes: &[u8]) -> Value {
    let (status, body) = call_multipart(
        app,
        &format!("/v1/seller/products/{product_id}/images"),
        Some(token),
        &[Part {
            name: "file",
            filename: Some("photo.png"),
            content_type: Some("image/png"),
            data: bytes,
        }],
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "upload: {body}");
    body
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

/// DELETE one admin media image; returns (status, body).
async fn admin_delete(
    app: &Router,
    admin: &str,
    image_id: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    call(
        app,
        Method::DELETE,
        &format!("/v1/admin/media/{image_id}"),
        body,
        Some(admin),
    )
    .await
}

/// GET one admin media detail; returns (status, body).
async fn admin_detail(app: &Router, admin: &str, image_id: &str) -> (StatusCode, Value) {
    call(
        app,
        Method::GET,
        &format!("/v1/admin/media/{image_id}"),
        None,
        Some(admin),
    )
    .await
}

/// The seller's own gallery for a product (ids only).
async fn seller_image_ids(app: &Router, seller: &str, product_id: &str) -> Vec<String> {
    let (status, body) = call(
        app,
        Method::GET,
        &format!("/v1/seller/products/{product_id}/images"),
        None,
        Some(seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller gallery: {body}");
    body.as_array()
        .expect("gallery array")
        .iter()
        .map(|image| image["id"].as_str().expect("image id").to_string())
        .collect()
}

#[tokio::test]
async fn adminmediab_detail_and_delete_canon() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin media test B");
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
        "bdm-adminmedia-b-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let state = AppState::new(Some(pool.clone()), "adminmediab-test-secret".to_string(), true)
        .with_media_store(Arc::new(LocalDiskStore::new(media_root.clone())));
    let app = build_app(state);

    // Fixtures: product P with two images — a primary
    // and a gallery image the seller pins to a variant
    // — and product Q with a single (sole + primary)
    // image.
    let seller = login(&app, "01762000001").await;
    let store = create_store(&app, &seller, "am-delete").await;
    let product = create_product(&app, &seller, &store, "Delete Shoe", 100_000, 10).await;
    let img_primary = upload_image(&app, &seller, &product, PNG_700X60).await;
    let primary_id = img_primary["id"].as_str().expect("primary id").to_string();
    let img_gallery = upload_image(&app, &seller, &product, PNG_4X4).await;
    let gallery_id = img_gallery["id"].as_str().expect("gallery id").to_string();
    let (status, variant) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/products/{product}/variants"),
        Some(json!({ "name": "লাল / Red", "sku": "DEL-RED", "stock": 5 })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create variant: {variant}");
    let variant_id = variant["id"].as_str().expect("variant id").to_string();
    let (status, updated) = call(
        &app,
        Method::PATCH,
        &format!("/v1/seller/products/{product}/images"),
        Some(json!({ "items": [
            { "id": primary_id, "position": 0, "is_primary": true },
            { "id": gallery_id, "position": 1, "is_primary": false, "variant_id": variant_id }
        ] })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "pin gallery image to variant: {updated}");

    let solo_product = create_product(&app, &seller, &store, "Solo Cup", 50_000, 3).await;
    let img_solo = upload_image(&app, &seller, &solo_product, PNG_700X60).await;
    let solo_id = img_solo["id"].as_str().expect("solo id").to_string();

    let admin = login_admin(&app, &pool, "01762000009").await;

    // --------------------------------------------------
    // 1. Detail: references name the uses — the primary
    // is the primary; the variant-pinned gallery image
    // names its variant (with SKU); a missing image is
    // a 404.
    // --------------------------------------------------
    let (status, detail) = admin_detail(&app, &admin, &primary_id).await;
    assert_eq!(status, StatusCode::OK, "primary detail: {detail}");
    assert_eq!(detail["references"]["product_title"], "Delete Shoe");
    assert_eq!(detail["references"]["product_image_count"], 2);
    let usages = detail["references"]["usages"]
        .as_array()
        .expect("primary usages")
        .iter()
        .map(|usage| usage.as_str().expect("usage").to_string())
        .collect::<Vec<String>>();
    assert_eq!(usages, ["primary"], "primary usages: {detail}");

    let (status, detail) = admin_detail(&app, &admin, &gallery_id).await;
    assert_eq!(status, StatusCode::OK, "gallery detail: {detail}");
    let usages = detail["references"]["usages"]
        .as_array()
        .expect("gallery usages")
        .iter()
        .map(|usage| usage.as_str().expect("usage").to_string())
        .collect::<Vec<String>>();
    assert_eq!(usages, ["variant"], "gallery usages: {detail}");
    assert_eq!(detail["references"]["variant"]["name"], "লাল / Red");
    assert_eq!(detail["references"]["variant"]["sku"], "DEL-RED");
    assert_eq!(
        detail["audit_entries"].as_array().expect("audit entries").len(),
        0,
        "a live image's audit history is empty by construction: {detail}"
    );

    let ghost = uuid::Uuid::new_v4().to_string();
    let (status, _) = admin_detail(&app, &admin, &ghost).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing image detail 404s");

    // --------------------------------------------------
    // 2. The reason gate comes FIRST: no body and a
    // blank reason are both 400s, and nothing is
    // deleted by either attempt.
    // --------------------------------------------------
    let (status, _) = admin_delete(&app, &admin, &gallery_id, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no body, no delete");
    let (status, _) = admin_delete(
        &app,
        &admin,
        &gallery_id,
        Some(json!({ "reason": "   " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "blank reason refused");
    assert!(
        seller_image_ids(&app, &seller, &product)
            .await
            .contains(&gallery_id),
        "the gallery image survives the refused deletes"
    );

    // --------------------------------------------------
    // 3. The usage guard: the variant-pinned image is
    // refused 409 with the use NAMED (kind + references
    // in details) — then the stated force override
    // deletes it, writes the snapshot audit row and
    // notifies the owner with the reason.
    // --------------------------------------------------
    let (status, conflict) = admin_delete(
        &app,
        &admin,
        &gallery_id,
        Some(json!({ "reason": "ভ্যারিয়েন্টের ভুল ছবি — wrong variant photo" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "in-use delete refused: {conflict}");
    assert_eq!(conflict["details"]["kind"], "media_in_use");
    let named = conflict["details"]["references"]
        .as_array()
        .expect("named references")
        .iter()
        .map(|usage| usage.as_str().expect("usage").to_string())
        .collect::<Vec<String>>();
    assert_eq!(named, ["variant"], "the use is named: {conflict}");
    assert!(
        seller_image_ids(&app, &seller, &product)
            .await
            .contains(&gallery_id),
        "the refused delete removed nothing"
    );

    let (status, _) = admin_delete(
        &app,
        &admin,
        &gallery_id,
        Some(json!({
            "reason": "ভ্যারিয়েন্টের ভুল ছবি — wrong variant photo",
            "force": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "forced delete lands");
    assert!(
        !seller_image_ids(&app, &seller, &product)
            .await
            .contains(&gallery_id),
        "the gallery image is gone from the seller's own list"
    );

    let (audit_count, audit_detail): (i64, String) = sqlx::query_as(
        "SELECT COUNT(*)::bigint, COALESCE(MAX(detail::text), '') \
         FROM admin_audit_log WHERE action = 'media_delete' AND target_id = $1",
    )
    .bind(&gallery_id)
    .fetch_one(&pool)
    .await
    .expect("audit row reads");
    assert_eq!(audit_count, 1, "exactly one media_delete audit row");
    assert!(
        audit_detail.contains("\"reason\": \"ভ্যারিয়েন্টের ভুল ছবি — wrong variant photo\""),
        "audit detail carries the reason: {audit_detail}"
    );
    assert!(
        audit_detail.contains("\"forced\": true"),
        "audit detail carries the force flag: {audit_detail}"
    );
    assert!(
        audit_detail.contains("\"storage_key\": \"products/"),
        "audit detail carries the storage key snapshot: {audit_detail}"
    );
    assert!(
        audit_detail.contains("\"references\": [\"variant\"]"),
        "audit detail carries the references: {audit_detail}"
    );

    let (notice_count, notice_body): (i64, String) = sqlx::query_as(
        "SELECT COUNT(*)::bigint, COALESCE(MAX(body), '') FROM notifications \
         WHERE kind = 'product_image_removed'",
    )
    .fetch_one(&pool)
    .await
    .expect("notice reads");
    assert_eq!(notice_count, 1, "exactly one owner notice");
    assert!(
        notice_body.contains("Delete Shoe"),
        "the notice names the product: {notice_body}"
    );
    assert!(
        notice_body.contains("ভ্যারিয়েন্টের ভুল ছবি"),
        "the notice carries the reason: {notice_body}"
    );

    // A second delete of the same image is a 404.
    let (status, _) = admin_delete(
        &app,
        &admin,
        &gallery_id,
        Some(json!({ "reason": "again", "force": true })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "second delete 404s");

    // --------------------------------------------------
    // 4. The primary guard + promotion: the primary is
    // refused without force; with force the product is
    // left imageless (it had no other image left), and
    // the audit snapshot says it was the primary.
    // --------------------------------------------------
    let (status, conflict) = admin_delete(
        &app,
        &admin,
        &primary_id,
        Some(json!({ "reason": "নিষিদ্ধ ছবি — prohibited photo" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "primary refused: {conflict}");
    assert_eq!(conflict["details"]["kind"], "media_in_use");
    let (status, _) = admin_delete(
        &app,
        &admin,
        &primary_id,
        Some(json!({ "reason": "নিষিদ্ধ ছবি — prohibited photo", "force": true })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "forced primary delete lands");
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{product}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "product detail: {detail}");
    assert!(detail["image_url"].is_null(), "product left imageless: {detail}");
    assert_eq!(detail["images"].as_array().map(Vec::len), Some(0));

    // --------------------------------------------------
    // 5. The sole image: both uses are named (sole AND
    // primary); force deletes; and the SELLER's own
    // delete of a referenced image is NOT guarded —
    // the guard is an admin-moderation gate only.
    // --------------------------------------------------
    let (status, detail) = admin_detail(&app, &admin, &solo_id).await;
    assert_eq!(status, StatusCode::OK, "solo detail: {detail}");
    let usages = detail["references"]["usages"]
        .as_array()
        .expect("solo usages")
        .iter()
        .map(|usage| usage.as_str().expect("usage").to_string())
        .collect::<Vec<String>>();
    assert_eq!(
        usages,
        ["primary", "sole_image"],
        "both uses named: {detail}"
    );
    let (status, _) = admin_delete(
        &app,
        &admin,
        &solo_id,
        Some(json!({ "reason": "একমাত্র ছবিটিও নিষিদ্ধ — sole photo prohibited" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "sole image refused without force");

    let (status, remaining) = call(
        &app,
        Method::DELETE,
        &format!("/v1/seller/products/{solo_product}/images/{solo_id}"),
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller deletes own primary: {remaining}");
    assert_eq!(remaining.as_array().map(Vec::len), Some(0));
}
