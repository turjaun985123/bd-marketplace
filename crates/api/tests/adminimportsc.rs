//! Admin bulk imports remake (surface 23), file C:
//! the Dhaka-day window, the Facebook blind spot, and
//! dry-run separation.
//! - from/to filter on Asia/Dhaka calendar days,
//!   half-open with `to` inclusive (the audit canon);
//! - the Facebook paste import writes NO bulk_imports
//!   row (the census's invisibility finding): the admin
//!   list's run total does not move, and the summary's
//!   facebook figures are the DERIVED product counts,
//!   labelled as products, never runs;
//! - a dry run joins runs_dry without moving the
//!   summary's created_count (real runs only).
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
            eprintln!("DATABASE_URL not set — skipping admin imports C tests");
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
    let state = AppState::new(Some(pool.clone()), "adminimportsc-test-secret".to_string(), true)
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

/// GET the admin list with a query string; asserts 200.
async fn get_list(app: &Router, admin: &str, query: &str) -> Value {
    let uri = if query.is_empty() {
        "/v1/admin/bulk-imports".to_string()
    } else {
        format!("/v1/admin/bulk-imports?{query}")
    };
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list ?{query}: {body}");
    body
}

const HEADER: &str = "sku,title,title_bn,description,price_poisha,compare_at_poisha,stock,weight_grams,status,category_slug,category_label,image_url";

/// One sheet row from its 12 cells (the domain's column
/// order) — no hand-counted commas.
fn row(cells: [&str; 12]) -> String {
    cells.join(",")
}

#[tokio::test]
async fn adminimportsc_window_facebook_derived_and_dry_separation() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let seller = login(&app, "01781111111").await;
    let store = create_store(&app, &seller, "cimp-store").await;
    let store_id = store["id"].as_str().expect("store id").to_string();
    let admin = login_admin(&app, &pool, "01785555555").await;

    // 1. A real CSV run, then a Facebook paste import of
    //    two drafts through the real seller endpoint.
    let sheet = [
        HEADER.to_string(),
        row(["C-1", "Csv Widget", "", "", "10000", "", "1", "", "active", "", "", ""]),
    ]
    .join("\n");
    let (status, report) = call_csv(
        &app,
        &format!("/v1/seller/products/bulk-import?store_id={store_id}"),
        &sheet,
        &seller,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "csv import: {report}");

    let (status, fb) = call(
        &app,
        Method::POST,
        "/v1/seller/products/import",
        Some(json!({ "drafts": [
            { "source_ref": "cimp-post-1", "title": "Facebook Saree",
              "price_poisha": 150_000, "weight_grams": 1000, "stock": 5 },
            { "source_ref": "cimp-post-2", "title": "Facebook Panjabi",
              "price_poisha": 120_000, "weight_grams": 1000, "stock": 3 }
        ] })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "facebook import: {fb}");
    assert_eq!(
        fb["created"].as_array().expect("created").len(),
        2,
        "two facebook products: {fb}"
    );

    // 2. The Facebook import is invisible as a RUN (it
    //    writes no bulk_imports row): the list total is
    //    still 1 — and the summary's facebook figures
    //    are the derived product counts.
    let list = get_list(&app, &admin, "").await;
    assert_eq!(list["total"], json!(1), "fb writes no run row: {list}");
    assert_eq!(list["summary"]["runs_total"], json!(1), "summary: {list}");
    assert_eq!(list["summary"]["created_count"], json!(1), "summary: {list}");
    assert_eq!(list["summary"]["facebook_products"], json!(2), "summary: {list}");
    assert_eq!(list["summary"]["facebook_stores"], json!(1), "summary: {list}");

    // 3. A dry run: runs_dry moves, created_count does
    //    not (its would-create is not a product).
    let dry_sheet = [
        HEADER.to_string(),
        row(["C-2", "Preview Widget", "", "", "12000", "", "1", "", "active", "", "", ""]),
    ]
    .join("\n");
    let (status, report) = call_csv(
        &app,
        &format!("/v1/seller/products/bulk-import?store_id={store_id}&dry_run=true"),
        &dry_sheet,
        &seller,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "dry import: {report}");
    let list = get_list(&app, &admin, "").await;
    assert_eq!(list["summary"]["runs_total"], json!(2), "summary: {list}");
    assert_eq!(list["summary"]["runs_dry"], json!(1), "summary: {list}");
    assert_eq!(
        list["summary"]["created_count"],
        json!(1),
        "a dry run creates nothing in the summary: {list}"
    );

    // 4. The Dhaka-day window: backdate the REAL run by
    //    one day (the dry run stays today), then the
    //    from/to arms must separate them exactly.
    sqlx::query("UPDATE bulk_imports SET created_at = created_at - interval '1 day' WHERE dry_run = false")
        .execute(&pool)
        .await
        .expect("backdate real run");
    let today: String = sqlx::query_scalar(
        "SELECT to_char((now() AT TIME ZONE 'Asia/Dhaka')::date, 'YYYY-MM-DD')",
    )
    .fetch_one(&pool)
    .await
    .expect("today in Dhaka");
    let yesterday: String = sqlx::query_scalar(
        "SELECT to_char(((now() AT TIME ZONE 'Asia/Dhaka')::date - 1), 'YYYY-MM-DD')",
    )
    .fetch_one(&pool)
    .await
    .expect("yesterday in Dhaka");

    let from_today = get_list(&app, &admin, &format!("from={today}")).await;
    assert_eq!(from_today["total"], json!(1), "from today: {from_today}");
    assert_eq!(
        from_today["items"][0]["dry_run"],
        json!(true),
        "only the dry run is today's: {from_today}"
    );
    let yesterday_only = get_list(
        &app,
        &admin,
        &format!("from={yesterday}&to={yesterday}"),
    )
    .await;
    assert_eq!(yesterday_only["total"], json!(1), "yesterday only: {yesterday_only}");
    assert_eq!(
        yesterday_only["items"][0]["dry_run"],
        json!(false),
        "the backdated real run: {yesterday_only}"
    );
    let to_yesterday = get_list(&app, &admin, &format!("to={yesterday}")).await;
    assert_eq!(to_yesterday["total"], json!(1), "to is inclusive: {to_yesterday}");
    let whole_span = get_list(
        &app,
        &admin,
        &format!("from={yesterday}&to={today}"),
    )
    .await;
    assert_eq!(whole_span["total"], json!(2), "the span covers both: {whole_span}");
}
