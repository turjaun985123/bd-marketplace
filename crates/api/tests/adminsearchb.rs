//! Admin search analytics remake (surface 20), file B:
//! the figures against a seeded log whose expected
//! values are computed BY HAND here.
//!
//! Seeded world (all inside 30 days unless noted):
//! - "Shirt" x4 in three casings (result counts 5, 2, 4,
//!   3): matching is case-insensitive, so the remade
//!   grouping counts ONE demand — searches 4, mean
//!   results 3.5, shown in the most recent spelling.
//! - "জুতা" x2, both zero-result and bare.
//! - "GhostItem" x3 zero-result: two bare, one under a
//!   category filter — the bare split (2 of 3) is the
//!   catalogue-gap signal; the filtered run may be a
//!   filter artefact.
//! - "01712345678" x2 zero-result: a phone number typed
//!   into the search box. It must reach NO read path
//!   verbatim — admin lists, combinations and the PUBLIC
//!   popular list all show the masked form.
//! - One text-less browse (counts toward the total
//!   only), one row 8 days old (outside 7 days, inside
//!   30), one FUTURE-dated row (the closed window top
//!   excludes it everywhere — the pre-remake predicate
//!   had no upper bound).
//! - A clothing filter combination x2, and a corrupt
//!   combination x12 whose stored shape fails to decode:
//!   it would rank first, and the pre-remake read 500'd
//!   on it; the remade read skips it and answers.
//!
//! Hand totals for 30 days: total_searches 27 (the
//! future row excluded), text_searches 12,
//! zero_result_total 8. For 7 days (the 8-day-old row
//! falls out): 26 / 11 / 7.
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

/// The stored filters shape of a bare term search (the
/// serialised SavedSearchFilters: all nine keys always
/// present, sort spelled out).
fn bare_json(q: &str) -> Value {
    json!({
        "q": q,
        "categories": [],
        "store_slugs": [],
        "min_price_poisha": null,
        "max_price_poisha": null,
        "min_rating": null,
        "in_stock": false,
        "on_sale": false,
        "sort": "relevance"
    })
}

/// The stored shape of a term search under a category
/// filter — NOT bare.
fn filtered_json(q: &str) -> Value {
    json!({
        "q": q,
        "categories": ["clothing"],
        "store_slugs": [],
        "min_price_poisha": null,
        "max_price_poisha": null,
        "min_rating": null,
        "in_stock": false,
        "on_sale": false,
        "sort": "relevance"
    })
}

/// The stored shape of a text-less category browse.
fn browse_json(category: &str) -> Value {
    json!({
        "q": null,
        "categories": [category],
        "store_slugs": [],
        "min_price_poisha": null,
        "max_price_poisha": null,
        "min_rating": null,
        "in_stock": false,
        "on_sale": false,
        "sort": "newest"
    })
}

/// Insert one log row at `offset_minutes` from now
/// (negative = past, positive = future).
async fn insert_row(
    pool: &PgPool,
    text: Option<&str>,
    result_count: i64,
    hash: &str,
    filters_json: Option<Value>,
    offset_minutes: i64,
) {
    sqlx::query(
        "INSERT INTO search_queries (query_text, result_count, filters_hash, filters_json, created_at) \
         VALUES ($1, $2, $3, $4, now() + make_interval(mins => $5::int))",
    )
    .bind(text)
    .bind(result_count)
    .bind(hash)
    .bind(filters_json)
    .bind(offset_minutes)
    .execute(pool)
    .await
    .expect("insert search row");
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
        "adminsearchb-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminsearchb_seeded_figures_grouping_masking_and_window() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let admin = login(&app, "01514222222").await;
    promote_admin(&pool, "+8801514222222").await;

    // ---- Seed the world described in the file doc. ----
    insert_row(&pool, Some("Shirt"), 5, "h-shirt-1", Some(bare_json("Shirt")), -50).await;
    insert_row(&pool, Some("SHIRT"), 2, "h-shirt-2", Some(bare_json("SHIRT")), -40).await;
    insert_row(&pool, Some("shirt"), 4, "h-shirt-3", Some(bare_json("shirt")), -30).await;
    insert_row(&pool, Some("Shirt"), 3, "h-shirt-4", Some(bare_json("Shirt")), -20).await;
    insert_row(&pool, Some("জুতা"), 0, "h-juta", Some(bare_json("জুতা")), -15).await;
    insert_row(&pool, Some("জুতা"), 0, "h-juta", Some(bare_json("জুতা")), -14).await;
    insert_row(&pool, Some("GhostItem"), 0, "h-ghost-bare", Some(bare_json("GhostItem")), -13).await;
    insert_row(&pool, Some("GhostItem"), 0, "h-ghost-bare", Some(bare_json("GhostItem")), -12).await;
    insert_row(&pool, Some("GhostItem"), 0, "h-ghost-filtered", Some(filtered_json("GhostItem")), -11).await;
    insert_row(&pool, Some("01712345678"), 0, "h-phone", Some(bare_json("01712345678")), -10).await;
    insert_row(&pool, Some("01712345678"), 0, "h-phone", Some(bare_json("01712345678")), -9).await;
    insert_row(&pool, None, 0, "h-electronics", Some(browse_json("electronics")), -8).await;
    insert_row(&pool, Some("OldTerm"), 0, "h-old", Some(bare_json("OldTerm")), -11_520).await;
    insert_row(&pool, Some("FutureTerm"), 7, "h-future", Some(bare_json("FutureTerm")), 1_440).await;
    insert_row(&pool, None, 12, "combo-clothing", Some(browse_json("clothing")), -7).await;
    insert_row(&pool, None, 12, "combo-clothing", Some(browse_json("clothing")), -6).await;
    for _ in 0..12 {
        insert_row(&pool, None, 5, "combo-corrupt", Some(json!({ "q": 123 })), -5).await;
    }

    // ---- The 30-day read. ----
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/search-analytics?days=30",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "analytics 30d: {body}");

    // Hand totals: the future row is out (closed top);
    // the text-less browses count only in the total.
    assert_eq!(body["total_searches"], 27, "total: {body}");
    assert_eq!(body["text_searches"], 12, "text: {body}");
    assert_eq!(body["zero_result_total"], 8, "zero total: {body}");

    // Grouping: three casings of one demand are one row —
    // count 4, mean 3.5, most recent spelling shown.
    let top = &body["top_searches"];
    assert_eq!(top[0]["query_text"], "Shirt", "top[0]: {top}");
    assert_eq!(top[0]["searches"], 4, "top[0]: {top}");
    assert_eq!(top[0]["avg_results"].as_f64(), Some(3.5), "top[0]: {top}");
    let ghost_top = find_row(top, "GhostItem").expect("ghost in top");
    assert_eq!(ghost_top["searches"], 3, "ghost top: {ghost_top}");

    // Zero list: the bare split separates the true gap
    // from the filter artefact, per group.
    let zero = &body["zero_result_searches"];
    let ghost = find_row(zero, "GhostItem").expect("ghost zero row");
    assert_eq!(ghost["searches"], 3, "ghost: {ghost}");
    assert_eq!(ghost["bare_searches"], 2, "ghost bare: {ghost}");
    let juta = find_row(zero, "জুতা").expect("juta zero row");
    assert_eq!(juta["searches"], 2, "juta: {juta}");
    assert_eq!(juta["bare_searches"], 2, "juta bare: {juta}");
    let old = find_row(zero, "OldTerm").expect("old zero row");
    assert_eq!(old["searches"], 1, "old: {old}");
    assert!(
        find_row(zero, "FutureTerm").is_none(),
        "future row leaks into zero list: {zero}"
    );
    assert!(
        find_row(top, "FutureTerm").is_none(),
        "future row leaks into top list: {top}"
    );

    // Privacy: the typed phone number appears NOWHERE in
    // the payload verbatim (term lists AND the
    // combination's embedded q); its masked form carries
    // the count instead.
    let raw = body.to_string();
    assert!(
        !raw.contains("01712345678"),
        "raw phone number in analytics payload: {raw}"
    );
    let phone = find_row(zero, "017****678").expect("masked phone zero row");
    assert_eq!(phone["searches"], 2, "phone: {phone}");

    // Combinations: the clothing pair reads back; the
    // corrupt group (12 runs, undecodable shape) is
    // skipped — no 500, no 12-count row.
    let combos = body["top_filter_combinations"].as_array().expect("combos");
    assert!(
        combos.iter().all(|row| row["searches"].as_i64() != Some(12)),
        "corrupt combination not skipped: {combos:?}"
    );
    let clothing = combos
        .iter()
        .find(|row| row["filters"]["categories"][0].as_str() == Some("clothing"))
        .expect("clothing combination");
    assert_eq!(clothing["searches"], 2, "clothing combo: {clothing}");

    // ---- The 7-day read: the 8-day-old row falls out. ----
    let (status, week) = call(
        &app,
        Method::GET,
        "/v1/admin/search-analytics?days=7",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "analytics 7d: {week}");
    assert_eq!(week["total_searches"], 26, "week total: {week}");
    assert_eq!(week["text_searches"], 11, "week text: {week}");
    assert_eq!(week["zero_result_total"], 7, "week zero: {week}");
    assert!(
        find_row(&week["zero_result_searches"], "OldTerm").is_none(),
        "old row inside 7 days: {week}"
    );

    // ---- The public popular list: same grouping, same
    // masking, same closed window, no auth. ----
    let (status, popular) = call(&app, Method::GET, "/v1/search/popular", None, None).await;
    assert_eq!(status, StatusCode::OK, "popular: {popular}");
    assert_eq!(popular["window_days"], 30, "popular: {popular}");
    let shirt = find_row(&popular["searches"], "Shirt").expect("shirt popular");
    assert_eq!(shirt["searches"], 4, "shirt popular: {shirt}");
    let masked = find_row(&popular["searches"], "017****678").expect("masked popular");
    assert_eq!(masked["searches"], 2, "masked popular: {masked}");
    assert!(
        find_row(&popular["searches"], "FutureTerm").is_none(),
        "future row in popular: {popular}"
    );
    assert!(
        !popular.to_string().contains("01712345678"),
        "raw phone number in popular payload: {popular}"
    );
}
