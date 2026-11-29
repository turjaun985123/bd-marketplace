//! Admin media remake, file A: the gates and the list
//! canon. The Wave 51 surface was a bare array capped
//! at 200 rows with one optional store filter; the
//! remake's list is the canon envelope — whole-library
//! summary, fail-closed source filter, LIKE-escaped
//! search, validated sorts, honest pagination — and
//! every route sits behind require_admin with the
//! API-key blanket 403 the extractor enforces on all
//! of /v1/admin/*.
//!
//! The small helpers are copied from the Wave 51 test
//! on purpose, since integration test files stay
//! self-contained. ONE helper is adapted —
//! `upload_named` — because the search pins need
//! distinct original filenames (the Wave 51 helper
//! always sends "photo.png").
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
        serde_json::from_slice(&bytes).expect("response is JSON")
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
        serde_json::from_slice(&bytes).expect("response is JSON")
    };
    (status, parsed)
}

/// Upload one image to a product under a CHOSEN
/// original filename; returns (status, body).
async fn upload_named(
    app: &Router,
    token: &str,
    product_id: &str,
    bytes: &[u8],
    filename: &str,
) -> (StatusCode, Value) {
    call_multipart(
        app,
        &format!("/v1/seller/products/{product_id}/images"),
        Some(token),
        &[Part {
            name: "file",
            filename: Some(filename),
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

/// Create a read API key for the token's user; returns
/// the full key (shown once, Wave 37).
async fn create_key(app: &Router, token: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "Media Test Key", "scopes": ["read"] })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    body["key"].as_str().expect("full key shown once").to_string()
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

/// GET the admin media list with a raw query string.
async fn admin_list(app: &Router, admin: &str, qs: &str) -> (StatusCode, Value) {
    let uri = if qs.is_empty() {
        "/v1/admin/media".to_string()
    } else {
        format!("/v1/admin/media?{qs}")
    };
    call(app, Method::GET, &uri, None, Some(admin)).await
}

#[tokio::test]
async fn adminmedia_gates_and_list_canon() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin media test A");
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
        "bdm-adminmedia-a-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let state = AppState::new(Some(pool.clone()), "adminmedia-test-secret".to_string(), true)
        .with_media_store(Arc::new(LocalDiskStore::new(media_root.clone())));
    let app = build_app(state);

    // Fixtures: two stores, four product images — store
    // A: an upload (primary), a second upload whose
    // filename carries a literal %, an external attach;
    // store B: one upload (primary).
    let seller_a = login(&app, "01761000001").await;
    let store_a = create_store(&app, &seller_a, "am-alpha").await;
    let product_a = create_product(&app, &seller_a, &store_a, "Alpha Shoe", 100_000, 10).await;
    let (status, up1) = upload_named(&app, &seller_a, &product_a, PNG_700X60, "alpha front.png").await;
    assert_eq!(status, StatusCode::CREATED, "upload a1: {up1}");
    let image_a1 = up1["id"].as_str().expect("a1 id").to_string();
    let (status, up2) = upload_named(&app, &seller_a, &product_a, PNG_4X4, "100% cotton.png").await;
    assert_eq!(status, StatusCode::CREATED, "upload a2: {up2}");
    let image_a2 = up2["id"].as_str().expect("a2 id").to_string();
    let (status, attached) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/products/{product_a}/images/from-url"),
        Some(json!({ "url": "https://cdn.example.com/alpha-side.jpg" })),
        Some(&seller_a),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "attach a3: {attached}");
    let image_a3 = attached["id"].as_str().expect("a3 id").to_string();

    let seller_b = login(&app, "01761000002").await;
    let store_b = create_store(&app, &seller_b, "am-beta").await;
    let product_b = create_product(&app, &seller_b, &store_b, "Beta Hat", 90_000, 5).await;
    let (status, upb) = upload_named(&app, &seller_b, &product_b, PNG_4X4, "beta.png").await;
    assert_eq!(status, StatusCode::CREATED, "upload b1: {upb}");
    let image_b1 = upb["id"].as_str().expect("b1 id").to_string();

    let admin = login_admin(&app, &pool, "01761000009").await;

    // --------------------------------------------------
    // 1. Gates: anonymous 401, seller 403 on all three
    // routes, and an admin-minted API key is blanket
    // 403 on /v1/admin/* (extractor-level, Wave 37).
    // --------------------------------------------------
    let (status, _) = call(&app, Method::GET, "/v1/admin/media", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous list");
    let (status, _) = call(&app, Method::GET, "/v1/admin/media", None, Some(&seller_a)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller list");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/media/{image_a1}"),
        None,
        Some(&seller_a),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller detail");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/media/{image_a1}"),
        Some(json!({ "reason": "seller attempt", "force": true })),
        Some(&seller_a),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller delete");

    let key = create_key(&app, &admin).await;
    let (status, _) = call(&app, Method::GET, "/v1/admin/media", None, Some(&key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key list");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/media/{image_a1}"),
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key detail");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/media/{image_a1}"),
        Some(json!({ "reason": "key attempt", "force": true })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key delete");

    // --------------------------------------------------
    // 2. The envelope + the whole-library summary: the
    // counts agree with the fixtures, and the byte
    // figure is the original upload bytes (the metrics
    // definition, reused verbatim).
    // --------------------------------------------------
    let (status, list) = admin_list(&app, &admin, "").await;
    assert_eq!(status, StatusCode::OK, "admin list: {list}");
    assert_eq!(list["total"], 4, "total: {list}");
    assert_eq!(list["page"], 1);
    assert_eq!(list["limit"], 20);
    let summary = &list["summary"];
    assert_eq!(summary["product_images_total"], 4, "summary: {summary}");
    assert_eq!(summary["product_images_stored"], 3);
    assert_eq!(summary["product_images_external"], 1);
    assert_eq!(summary["product_images_primary"], 2);
    let expected_bytes = (PNG_700X60.len() + PNG_4X4.len() + PNG_4X4.len()) as i64;
    assert_eq!(
        summary["original_upload_bytes"], expected_bytes,
        "original upload bytes: {summary}"
    );
    assert_eq!(summary["banner_images"], 0);
    assert_eq!(summary["review_photos"], 0);
    assert_eq!(
        summary["orphaned_objects"], 0,
        "every stored object is referenced: {summary}"
    );

    // --------------------------------------------------
    // 3. Item fields: the remake's provenance columns
    // ride the list (store name/status, storage key,
    // content hash) — externals carry neither key nor
    // size.
    // --------------------------------------------------
    let items = list["items"].as_array().expect("items array");
    let item_a1 = items
        .iter()
        .find(|item| item["id"] == image_a1)
        .expect("a1 listed");
    assert_eq!(item_a1["store_slug"], "am-alpha");
    assert_eq!(item_a1["store_name"], "Store am-alpha");
    assert_eq!(item_a1["store_status"], "active");
    assert_eq!(item_a1["source"], "upload");
    assert_eq!(item_a1["is_primary"], true);
    let storage_key = item_a1["storage_key"].as_str().expect("a1 storage key");
    assert!(storage_key.starts_with("products/"), "key: {storage_key}");
    let hash = item_a1["content_hash"].as_str().expect("a1 hash");
    assert_eq!(hash.len(), 64, "sha-256 hex: {hash}");
    let item_a3 = items
        .iter()
        .find(|item| item["id"] == image_a3)
        .expect("a3 listed");
    assert_eq!(item_a3["source"], "external");
    assert!(item_a3["storage_key"].is_null(), "external has no key: {item_a3}");
    assert!(item_a3["size_bytes"].is_null(), "external has no size: {item_a3}");

    // --------------------------------------------------
    // 4. Fail-closed filters + validated sorts.
    // --------------------------------------------------
    let (status, filtered) = admin_list(&app, &admin, "source=upload").await;
    assert_eq!(status, StatusCode::OK, "source=upload: {filtered}");
    assert_eq!(filtered["total"], 3);
    assert!(
        filtered["items"]
            .as_array()
            .expect("upload items")
            .iter()
            .all(|item| item["source"] == "upload"),
        "all uploads: {filtered}"
    );
    let (status, filtered) = admin_list(&app, &admin, "source=external").await;
    assert_eq!(status, StatusCode::OK, "source=external: {filtered}");
    assert_eq!(filtered["total"], 1);
    assert_eq!(filtered["items"][0]["id"], image_a3);
    let (status, _) = admin_list(&app, &admin, "source=bogus").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus source refused");
    let (status, _) = admin_list(&app, &admin, "sort=bogus").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus sort refused");
    let (status, oldest) = admin_list(&app, &admin, "sort=oldest").await;
    assert_eq!(status, StatusCode::OK, "oldest: {oldest}");
    assert_eq!(oldest["items"][0]["id"], image_a1, "oldest first: {oldest}");
    assert_eq!(list["items"][0]["id"], image_b1, "newest first: {list}");

    // --------------------------------------------------
    // 5. Search: product title, and the LIKE-escape
    // pin — a literal % in a filename is findable and
    // does NOT act as a wildcard.
    // --------------------------------------------------
    let (status, found) = admin_list(&app, &admin, "q=Alpha").await;
    assert_eq!(status, StatusCode::OK, "q=Alpha: {found}");
    assert_eq!(found["total"], 3, "alpha items: {found}");
    let (status, found) = admin_list(&app, &admin, "q=100%25").await;
    assert_eq!(status, StatusCode::OK, "q=100%: {found}");
    assert_eq!(found["total"], 1, "literal % matches one file: {found}");
    assert_eq!(found["items"][0]["id"], image_a2);
    let (status, found) = admin_list(&app, &admin, "q=Beta").await;
    assert_eq!(status, StatusCode::OK, "q=Beta: {found}");
    assert_eq!(found["total"], 1);
    assert_eq!(found["items"][0]["id"], image_b1);

    // --------------------------------------------------
    // 6. Store filter: known slug narrows, unknown slug
    // is an honest empty page (never a 404, never the
    // whole library).
    // --------------------------------------------------
    let (status, filtered) = admin_list(&app, &admin, "store=am-alpha").await;
    assert_eq!(status, StatusCode::OK, "store filter: {filtered}");
    assert_eq!(filtered["total"], 3);
    let (status, empty) = admin_list(&app, &admin, "store=ghost-store").await;
    assert_eq!(status, StatusCode::OK, "unknown store: {empty}");
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["items"].as_array().expect("empty items").len(), 0);

    // --------------------------------------------------
    // 7. Pagination: total is the whole filtered set;
    // pages slice it without overlap.
    // --------------------------------------------------
    let (status, page1) = admin_list(&app, &admin, "limit=2&page=1").await;
    assert_eq!(status, StatusCode::OK, "page 1: {page1}");
    assert_eq!(page1["total"], 4);
    assert_eq!(page1["items"].as_array().expect("page 1 items").len(), 2);
    let (status, page2) = admin_list(&app, &admin, "limit=2&page=2").await;
    assert_eq!(status, StatusCode::OK, "page 2: {page2}");
    assert_eq!(page2["items"].as_array().expect("page 2 items").len(), 2);
    let page1_ids: Vec<&str> = page1["items"]
        .as_array()
        .expect("page 1 ids")
        .iter()
        .map(|item| item["id"].as_str().expect("id"))
        .collect();
    assert!(
        page2["items"]
            .as_array()
            .expect("page 2 ids")
            .iter()
            .all(|item| !page1_ids.contains(&item["id"].as_str().expect("id"))),
        "pages do not overlap: {page1} vs {page2}"
    );
    let (status, page3) = admin_list(&app, &admin, "limit=2&page=3").await;
    assert_eq!(status, StatusCode::OK, "page 3: {page3}");
    assert_eq!(page3["items"].as_array().expect("page 3 items").len(), 0);
    assert_eq!(page3["total"], 4);
}
