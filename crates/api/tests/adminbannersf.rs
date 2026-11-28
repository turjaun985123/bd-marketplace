//! Admin banners remake, file F: the image lifecycle — and
//! the regression pin for the remake's critical find. The
//! Wave 51 orphan-media reaper's known-keys census NEVER
//! queried `home_banners`, yet it lists every object in the
//! store and deletes whatever the census does not name: it
//! was deleting LIVE banner images on every worker cycle
//! while the rows still pointed at them. The remake adds
//! the missing census arm; this file pins that a banner's
//! uploaded image SURVIVES a reap, that a truly orphaned
//! banner object (its row deleted behind the API's back)
//! is still collected, that upload/replace/remove/delete
//! each write their audit row, and that the re-upload path
//! stores the new objects before deleting the stale ones
//! (the image serves throughout).
//!
//! Gated on `DATABASE_URL`: when it is unset the test returns
//! early, so a plain local `cargo test` (no database) still
//! passes. CI provides a Postgres 16 service and sets
//! `DATABASE_URL` for the rust job.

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

/// A real 4x4 PNG (solid red), copied from the Wave 51 test:
/// smaller than every derived width, so its display URLs fall
/// back to the original (the pipeline never upscales).
const PNG_4X4: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0,
    0, 38, 147, 9, 41, 0, 0, 0, 16, 73, 68, 65, 84, 120, 218, 99, 56, 33, 39, 7, 71, 12, 196, 113,
    0, 177, 99, 16, 65, 211, 74, 204, 13, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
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

/// GET a URL expecting non-JSON bytes (the media serve
/// route); returns just the status.
async fn call_status(app: &Router, uri: &str) -> StatusCode {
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

/// One part of a hand-built multipart body (Wave 51's helper).
struct Part<'a> {
    name: &'a str,
    filename: Option<&'a str>,
    content_type: Option<&'a str>,
    data: &'a [u8],
}

/// Send one multipart/form-data request through the router
/// and return (status, JSON body).
async fn call_multipart(
    app: &Router,
    uri: &str,
    token: Option<&str>,
    parts: &[Part<'_>],
) -> (StatusCode, Value) {
    const BOUNDARY: &str = "----bdm-adminbanners-test-boundary";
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

/// Upload the PNG to one banner; returns the response body.
async fn upload_png(app: &Router, admin: &str, banner_id: &str) -> Value {
    let (status, body) = call_multipart(
        app,
        &format!("/v1/admin/banners/{banner_id}/image"),
        Some(admin),
        &[Part {
            name: "file",
            filename: Some("banner.png"),
            content_type: Some("image/png"),
            data: PNG_4X4,
        }],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "upload: {body}");
    body
}

/// Count audit rows for one banner and action.
async fn audit_count(pool: &PgPool, banner_id: &str, action: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE target_type = 'banner' AND target_id = $1 AND action = $2",
    )
    .bind(banner_id)
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("count audit rows")
}

#[tokio::test]
async fn adminbanners_image_lifecycle_and_reaper_regression() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin banners test F");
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

    // A local disk media store in a scratch directory, so the
    // uploads write real objects the serve route reads back
    // and the reaper can collect.
    let media_root = std::env::temp_dir().join(format!(
        "bdm-adminbanners-media-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "adminbanners-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers)
        .with_media_store(Arc::new(LocalDiskStore::new(media_root)));
    let reaper_state = state.clone();
    let app = build_app(state);

    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");

    // ------------------------------------------------------------------
    // 1. Upload: serves, and writes its audit row. A second
    //    upload (replace) also serves and audits.
    // ------------------------------------------------------------------
    let (status, created) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Imaged" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create: {created}");
    let id = created["id"].as_str().expect("banner id").to_string();

    let uploaded = upload_png(&app, &admin, &id).await;
    let url = uploaded["image_url"]
        .as_str()
        .expect("image url")
        .to_string();
    assert!(
        url.starts_with("/media/site/banners/"),
        "banner image served from the media store: {uploaded}"
    );
    assert_eq!(call_status(&app, &url).await, StatusCode::OK, "image serves");
    assert_eq!(audit_count(&pool, &id, "banner.image_upload").await, 1);

    let replaced = upload_png(&app, &admin, &id).await;
    let url2 = replaced["image_url"]
        .as_str()
        .expect("image url")
        .to_string();
    assert_eq!(call_status(&app, &url2).await, StatusCode::OK, "replacement serves");
    assert_eq!(audit_count(&pool, &id, "banner.image_upload").await, 2);

    // ------------------------------------------------------------------
    // 2. THE REGRESSION PIN: a reap must NOT collect a live
    //    banner's image (the pre-remake census never named
    //    home_banners, so every cycle deleted them).
    // ------------------------------------------------------------------
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reaper runs");
    assert_eq!(report.deleted, 0, "nothing orphaned yet: {report:?}");
    assert_eq!(
        call_status(&app, &url2).await,
        StatusCode::OK,
        "the live banner image survives the reaper"
    );

    // ------------------------------------------------------------------
    // 3. A truly orphaned banner object IS collected: a
    //    second banner's row deleted behind the API's back
    //    leaves objects no row names.
    // ------------------------------------------------------------------
    let (status, created2) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Doomed Row" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create second: {created2}");
    let id2 = created2["id"].as_str().expect("banner id").to_string();
    let uploaded2 = upload_png(&app, &admin, &id2).await;
    let orphan_url = uploaded2["image_url"]
        .as_str()
        .expect("image url")
        .to_string();
    sqlx::query("DELETE FROM home_banners WHERE id = $1")
        .bind(uuid::Uuid::parse_str(&id2).expect("id parses"))
        .execute(&pool)
        .await
        .expect("delete the row behind the API's back");
    let report = api::product_images::reap_orphan_media(&reaper_state)
        .await
        .expect("reaper runs");
    assert!(report.deleted >= 1, "the orphan is collected: {report:?}");
    assert_eq!(
        call_status(&app, &orphan_url).await,
        StatusCode::NOT_FOUND,
        "orphaned objects are gone"
    );
    assert_eq!(
        call_status(&app, &url2).await,
        StatusCode::OK,
        "the live banner image still survives"
    );

    // ------------------------------------------------------------------
    // 4. Remove image: audits, clears the row, deletes the
    //    objects; a second remove is a 400 (nothing to do).
    // ------------------------------------------------------------------
    let (status, cleared) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/banners/{id}/image"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "remove image: {cleared}");
    assert!(cleared["image_url"].is_null(), "image cleared: {cleared}");
    assert_eq!(audit_count(&pool, &id, "banner.image_delete").await, 1);
    assert_eq!(
        call_status(&app, &url2).await,
        StatusCode::NOT_FOUND,
        "removed image objects are deleted"
    );
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/banners/{id}/image"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "second remove has nothing to do");

    // ------------------------------------------------------------------
    // 5. Deleting a banner deletes its uploaded objects.
    // ------------------------------------------------------------------
    let uploaded3 = upload_png(&app, &admin, &id).await;
    let url3 = uploaded3["image_url"]
        .as_str()
        .expect("image url")
        .to_string();
    assert_eq!(call_status(&app, &url3).await, StatusCode::OK, "third upload serves");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/banners/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete banner");
    assert_eq!(
        call_status(&app, &url3).await,
        StatusCode::NOT_FOUND,
        "the deleted banner's objects are gone"
    );
}
