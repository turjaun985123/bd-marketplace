//! Admin bulk imports remake (surface 23), file B:
//! the detail route, read-side masking, and the
//! takedown seal.
//! - GET /v1/admin/bulk-imports/:id serves the run's
//!   full report to a platform admin (the seller detail
//!   is judged by store membership and 404s for them);
//! - the report is masked on the ADMIN read only: a
//!   phone number pasted into a numeric cell rides the
//!   parser's error echo verbatim in storage, so the
//!   admin copy shows it digit-masked while the
//!   seller's own detail keeps the raw report, and the
//!   sku stays verbatim as the correlation key;
//! - the Products-remake takedown seal holds through
//!   this surface's own flow: re-importing a taken-down
//!   product's sku errors per-row in the run the admin
//!   opens, and the product stays publicly invisible.
//!
//! Gated on `DATABASE_URL`: with no database the test
//! returns early so a plain local `cargo test` still
//! passes. CI provides a Postgres 16 service.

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
/// (status, body). A non-JSON response panics with the
/// status and the raw body, so the failure names itself.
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
            Err(_) => panic!(
                "non-JSON response ({status}): {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
    };
    (status, parsed)
}

/// Send one raw CSV body to the bulk-import endpoint
/// (the Wave 57 helper, instrumented like `call`).
async fn call_csv(
    app: &Router,
    uri: &str,
    csv: &str,
    token: &str,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "text/csv")
        .body(Body::from(csv.to_string()))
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
            Err(_) => panic!(
                "non-JSON response ({status}): {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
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

/// Login, THEN promote by SQL (login creates the user row).
async fn login_admin(app: &Router, pool: &PgPool, phone: &str) -> String {
    let token = login(app, phone).await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(format!("+880{}", &phone[1..]))
        .execute(pool)
        .await
        .expect("promote admin");
    token
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin imports B tests");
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
         buyer_addresses, bulk_imports, \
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
    let state = AppState::new(Some(pool.clone()), "adminimportsb-test-secret".to_string(), true)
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

const HEADER: &str = "sku,title,title_bn,description,price_poisha,compare_at_poisha,stock,weight_grams,status,category_slug,category_label,image_url";

/// One sheet row from its 12 cells (the domain's column
/// order) — no hand-counted commas.
fn row(cells: [&str; 12]) -> String {
    cells.join(",")
}

#[tokio::test]
async fn adminimportsb_detail_masking_and_takedown_seal() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let seller = login(&app, "01771111111").await;
    let store = create_store(&app, &seller, "bimp-store").await;
    let store_id = store["id"].as_str().expect("store id").to_string();
    let admin = login_admin(&app, &pool, "01775555555").await;

    // 1. One import: a good row and a row whose PRICE
    //    cell is a phone number — the domain parser's
    //    error echoes the raw cell, so the stored report
    //    carries the number verbatim.
    let sheet = [
        HEADER.to_string(),
        row(["B-1", "Good Widget", "", "", "10000", "", "1", "", "active", "", "", ""]),
        row(["B-2", "Phone Price Widget", "", "", "call-01712345678", "", "1", "", "active", "", "", ""]),
    ]
    .join("\n");
    let (status, report) = call_csv(
        &app,
        &format!("/v1/seller/products/bulk-import?store_id={store_id}"),
        &sheet,
        &seller,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "import: {report}");
    assert_eq!(report["created"], json!(1), "import: {report}");
    let import_id = report["import_id"].as_str().expect("import id").to_string();
    let product_id = report["outcomes"]
        .as_array()
        .expect("outcomes")
        .iter()
        .find(|outcome| outcome["action"] == json!("created"))
        .and_then(|outcome| outcome["product_id"].as_str())
        .expect("created product id")
        .to_string();

    // 2. The seller's own detail serves the report
    //    verbatim — the raw number is in it (it is the
    //    seller's own sheet echo).
    let (status, seller_detail) = call(
        &app,
        Method::GET,
        &format!("/v1/seller/products/import-history/{import_id}"),
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller detail: {seller_detail}");
    assert!(
        seller_detail.to_string().contains("01712345678"),
        "seller copy is verbatim: {seller_detail}"
    );

    // 3. The admin detail: same run, full report, but
    //    the number is digit-masked everywhere and the
    //    raw run of digits appears NOWHERE in the body.
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/bulk-imports/{import_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous detail");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/bulk-imports/{import_id}"),
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller on admin detail");
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/bulk-imports/{import_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin detail: {detail}");
    assert_eq!(detail["id"], json!(import_id), "detail entry: {detail}");
    assert_eq!(detail["store_slug"], json!("bimp-store"), "detail entry: {detail}");
    assert_eq!(detail["image_error_count"], json!(0), "detail: {detail}");
    let outcomes = detail["report"]["outcomes"].as_array().expect("outcomes");
    assert_eq!(outcomes.len(), 2, "outcomes: {detail}");
    let detail_text = detail.to_string();
    assert!(
        !detail_text.contains("01712345678"),
        "the raw number never republishes: {detail_text}"
    );
    assert!(
        detail_text.contains("017****678"),
        "the masked echo is shown: {detail_text}"
    );
    assert!(
        detail_text.contains("B-1"),
        "skus stay verbatim as the correlation key: {detail_text}"
    );
    let error_outcome = outcomes
        .iter()
        .find(|outcome| outcome["action"] == json!("error"))
        .expect("the phone-price row errored");
    let message = error_outcome["errors"][0]["message"]
        .as_str()
        .expect("row error message");
    assert!(message.contains("017****678"), "masked message: {message}");

    // An unknown id is a JSON 404 for the admin.
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/bulk-imports/00000000-0000-0000-0000-000000000000",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown detail: {body}");

    // 4. The takedown seal, exercised end-to-end from
    //    this surface: take the imported product down,
    //    re-import its sku, and the refusal lands in the
    //    run the admin opens — while the product stays
    //    publicly invisible.
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/products/{product_id}/takedown"),
        Some(json!({ "note": "বর্ণনায় ভুল দাবি" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "takedown: {body}");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{product_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "taken-down product is public-404");

    let sheet_again = [
        HEADER.to_string(),
        row(["B-1", "Good Widget Repriced", "", "", "11000", "", "3", "", "active", "", "", ""]),
    ]
    .join("\n");
    let (status, report2) = call_csv(
        &app,
        &format!("/v1/seller/products/bulk-import?store_id={store_id}"),
        &sheet_again,
        &seller,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "re-import: {report2}");
    assert_eq!(report2["created"], json!(0), "re-import creates nothing: {report2}");
    assert_eq!(report2["updated"], json!(0), "re-import updates nothing: {report2}");
    let import2_id = report2["import_id"].as_str().expect("import 2 id").to_string();

    let (status, detail2) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/bulk-imports/{import2_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin detail 2: {detail2}");
    assert!(
        detail2.to_string().contains("removed by the platform"),
        "the refusal is visible in the admin's run: {detail2}"
    );
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/products/{product_id}"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "still public-404 after re-import");

    // The first run's history is untouched by all of it.
    let (status, detail_again) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/bulk-imports/{import_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "first run still readable: {detail_again}");
    assert_eq!(
        detail_again["report"]["outcomes"]
            .as_array()
            .expect("outcomes")
            .len(),
        2,
        "first run unchanged: {detail_again}"
    );
}
