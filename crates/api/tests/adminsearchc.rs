//! Admin search analytics remake (surface 20), file C:
//! the real flow — searches driven through the public
//! handler, read back through the remade analytics.
//!
//! File B seeds rows by hand; this file proves the
//! figures against rows the REAL `log_search` wrote, in
//! particular the bare split: a bare zero produced by an
//! actual unfiltered search must read `bare_searches =
//! 1` against the genuinely stored `filters_json`, and a
//! zero produced under a price filter must read 0. It
//! also pins the capture boundary end-to-end: suggest
//! calls never log, and each submitted browse call logs
//! exactly once (two casings of one term land in ONE
//! normalized group with the combined count).
//!
//! Helpers copied from the Wave 9 / admin analytics
//! tests; `call` is instrumented like file A's.
//!
//! Gated on `DATABASE_URL`: skipped (not failed) when no
//! database is configured. CI provides Postgres 16.

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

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
            Err(_) => panic!(
                "non-JSON response (status {status}): {}",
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

/// Promote a user to admin by SQL — AFTER their first
/// login created the row. Canonical phone form.
async fn promote_admin(pool: &PgPool, canonical_phone: &str) {
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(canonical_phone)
        .execute(pool)
        .await
        .expect("admin promotion lands");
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

/// Run one public browse search (no token — the surface
/// is public); returns the result total.
async fn search(app: &Router, uri: &str) -> i64 {
    let (status, body) = call(app, Method::GET, uri, None, None).await;
    assert_eq!(status, StatusCode::OK, "search {uri}: {body}");
    body["total"].as_i64().expect("result total")
}

/// Find a row of a term list by its displayed text.
fn find_row<'a>(list: &'a Value, query_text: &str) -> Option<&'a Value> {
    list.as_array()?
        .iter()
        .find(|row| row["query_text"].as_str() == Some(query_text))
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin search test");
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
    let state = AppState::new(
        Some(pool.clone()),
        "adminsearchc-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminsearchc_real_flow_bare_split_and_capture_boundary() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let admin = login(&app, "01514333333").await;
    promote_admin(&pool, "+8801514333333").await;
    let seller = login(&app, "01714333333").await;
    let store_id = create_store(&app, &seller, "admsearch-flow-store").await;
    create_product(&app, &seller, &store_id, "Adminsearch Shoe", 50_000, 10).await;

    // Two casings of one matching term: each call logs,
    // and matching itself is case-insensitive (both find
    // the one product).
    assert_eq!(search(&app, "/v1/search?q=Adminsearch").await, 1);
    assert_eq!(search(&app, "/v1/search?q=adminsearch").await, 1);
    // The same term under a 1-poisha price ceiling: the
    // product exists but the filter zeroes it.
    assert_eq!(
        search(&app, "/v1/search?q=Adminsearch&max_price_poisha=1").await,
        0
    );
    // A bare term nothing matches.
    assert_eq!(search(&app, "/v1/search?q=NothingHereZzz").await, 0);
    // Suggest (typeahead) is never logged.
    for _ in 0..2 {
        let (status, body) = call(
            &app,
            Method::GET,
            "/v1/search/suggest?q=Admin",
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "suggest: {body}");
    }

    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/search-analytics?days=30",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "analytics: {body}");

    // Exactly the four submitted browse calls logged —
    // the two suggest calls added nothing.
    assert_eq!(body["total_searches"], 4, "total: {body}");
    assert_eq!(body["text_searches"], 4, "text: {body}");
    assert_eq!(body["zero_result_total"], 2, "zero total: {body}");

    // The casings are ONE top group — and the group
    // counts EVERY call with the term, including the
    // price-filtered zero below: 3 calls, results 1+1+0,
    // mean 0.7 (the API's one-decimal rounding).
    let group = find_row(&body["top_searches"], "adminsearch")
        .or_else(|| find_row(&body["top_searches"], "Adminsearch"))
        .expect("merged term group");
    assert_eq!(group["searches"], 3, "group: {group}");
    assert_eq!(group["avg_results"].as_f64(), Some(0.7), "group: {group}");

    // The zero list splits bare from filtered against the
    // REAL stored shapes: the price-filtered zero is not
    // bare; the unfiltered miss is.
    let filtered = find_row(&body["zero_result_searches"], "Adminsearch")
        .expect("filtered zero row");
    assert_eq!(filtered["searches"], 1, "filtered: {filtered}");
    assert_eq!(filtered["bare_searches"], 0, "filtered bare: {filtered}");
    let bare = find_row(&body["zero_result_searches"], "NothingHereZzz")
        .expect("bare zero row");
    assert_eq!(bare["searches"], 1, "bare: {bare}");
    assert_eq!(bare["bare_searches"], 1, "bare split: {bare}");
}
