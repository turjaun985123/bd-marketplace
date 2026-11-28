//! Admin gift cards remake, test A: the list canon and
//! the SEARCH ORACLE discipline. Wave 60 matched the
//! stored `code_prefix` by unescaped substring — a stored
//! fragment of the bearer credential acting as a
//! fuzzy-search column. The remake removes it: search is
//! store slug (LIKE-escaped), last4 (exact), or a FULL
//! code (normalised + hash-compared). These pins hold the
//! line: prefixes, partial codes and LIKE wildcards match
//! NOTHING; a full code finds exactly its card. Also
//! pinned: the whole-platform summary ≡ the admin metrics
//! gift-card stats (same fixture, same split), the summary
//! is filter-independent, sorts are domain-validated, a
//! malformed store filter is a JSON 400, and the admin
//! list row carries neither the issuer note nor the
//! recipient label (the detail carries both, plus the
//! issuer masked).
//!
//! Gated on `DATABASE_URL`: skips cleanly without one.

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

/// Full dev-mode OTP login; returns (JWT, user id).
async fn login_with_id(app: &Router, phone: &str) -> (String, String) {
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
    let token = body["token"].as_str().expect("token issued").to_string();
    let user_id = body["user"]["id"]
        .as_str()
        .expect("user id")
        .to_string();
    (token, user_id)
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin gift cards tests");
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
    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "admingiftcards-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    Some((build_app(state), pool))
}

/// POST a store for the token's user; returns the store id.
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

/// Issue one card as the seller; returns the issue body.
async fn issue_card(app: &Router, token: &str, input: Value) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/seller/gift-cards",
        Some(input),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "issue card: {body}");
    body
}

/// GET the admin list with a raw query string; returns the body.
async fn admin_list(app: &Router, admin: &str, qs: &str) -> Value {
    let uri = format!("/v1/admin/gift-cards?{qs}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list {qs}: {body}");
    body
}

/// The ids of one admin-list page, as strings.
fn item_ids(list: &Value) -> Vec<String> {
    list["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_string())
        .collect()
}

#[tokio::test]
async fn admingiftcards_search_oracle_and_summary() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let (seller, seller_id) = login_with_id(&app, "01711111111").await;
    // Admin: login FIRST (creates the user row), then the
    // SQL promotion — the standing convention.
    let (admin, admin_id) = login_with_id(&app, "01744444444").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE id = $1")
        .bind(sqlx::types::Uuid::parse_str(&admin_id).expect("uuid"))
        .execute(&pool)
        .await
        .expect("promote admin");

    let store_id = create_store(&app, &seller, "agc-store").await;
    let issued_a = issue_card(
        &app,
        &seller,
        json!({
            "amount_poisha": 40_000,
            "note": "Eid gift",
            "recipient_name": "Rahim"
        }),
    )
    .await;
    let card_a = issued_a["cards"][0]["id"].as_str().expect("card a id").to_string();
    let code_a = issued_a["cards"][0]["code"].as_str().expect("code a").to_string();
    let prefix_a = issued_a["cards"][0]["code_prefix"]
        .as_str()
        .expect("prefix a")
        .to_string();
    let last4_a = issued_a["cards"][0]["last4"].as_str().expect("last4 a").to_string();
    let issued_b = issue_card(&app, &seller, json!({ "amount_poisha": 10_000 })).await;
    let card_b = issued_b["cards"][0]["id"].as_str().expect("card b id").to_string();

    // 1. THE ORACLE PINS: no fragment of the code searches.
    // The full stored prefix — the exact value Wave 60's
    // substring match would have found — now matches
    // nothing.
    let list = admin_list(&app, &admin, &format!("q={prefix_a}")).await;
    assert_eq!(list["total"], 0, "prefix must not search: {list}");
    // A positional wildcard probe (the prefix-recovery
    // shape) matches nothing.
    let probe = format!("bdgc__{}", &prefix_a[6..]);
    let list = admin_list(&app, &admin, &format!("q={probe}")).await;
    assert_eq!(list["total"], 0, "wildcard probe must not search: {list}");
    // A partial code (the first 20 of 29 chars) matches
    // nothing.
    let list = admin_list(&app, &admin, &format!("q={}", &code_a[..20])).await;
    assert_eq!(list["total"], 0, "partial code must not search: {list}");
    // A bare LIKE wildcard matches nothing (the slug match
    // is escaped; no slug contains a literal %).
    let list = admin_list(&app, &admin, "q=%25").await;
    assert_eq!(list["total"], 0, "wildcard q must not search: {list}");

    // 2. The honest searches still work.
    // last4, exact: card A is among the hits (another
    // card's last4 could collide by chance, so membership,
    // not a total, is the pin).
    let list = admin_list(&app, &admin, &format!("q={last4_a}")).await;
    assert!(item_ids(&list).contains(&card_a), "last4 search: {list}");
    // The FULL code, typed the way a holder reads it out —
    // lowercase, hyphen-grouped — finds exactly its card.
    let spoken = code_a.to_lowercase();
    let spoken = format!("{}-{}", &spoken[..15], &spoken[15..]);
    let list = admin_list(&app, &admin, &format!("q={spoken}")).await;
    assert_eq!(list["total"], 1, "full-code search: {list}");
    assert_eq!(list["items"][0]["id"], card_a);
    // A well-shaped but unknown code is an empty list, not
    // an error (the collection-endpoint contract).
    let unknown = if code_a == "bdgc_ZZZZZZZZZZZZZZZZZZZZZZZZ" {
        "bdgc_YYYYYYYYYYYYYYYYYYYYYYYY".to_string()
    } else {
        "bdgc_ZZZZZZZZZZZZZZZZZZZZZZZZ".to_string()
    };
    let list = admin_list(&app, &admin, &format!("q={unknown}")).await;
    assert_eq!(list["total"], 0, "unknown code: {list}");
    // The store slug finds the store's cards.
    let list = admin_list(&app, &admin, "q=agc-store").await;
    assert_eq!(list["total"], 2, "slug search: {list}");

    // 3. Filters: store scope works; malformed values are
    // JSON 400s (never the extractor's plain-text 400, and
    // never a silent empty list).
    let list = admin_list(&app, &admin, &format!("store_id={store_id}")).await;
    assert_eq!(list["total"], 2, "store filter: {list}");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/gift-cards?store_id=not-a-uuid",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "malformed store filter");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/gift-cards?status=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus status filter");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/gift-cards?sort=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus sort");

    // 4. Sorts: balance_desc puts the 40_000 card first;
    // oldest puts the first-issued card first.
    let list = admin_list(&app, &admin, "sort=balance_desc").await;
    assert_eq!(list["items"][0]["id"], card_a, "balance_desc: {list}");
    let list = admin_list(&app, &admin, "sort=oldest").await;
    assert_eq!(list["items"][0]["id"], card_a, "oldest: {list}");
    assert_eq!(list["items"][1]["id"], card_b, "oldest: {list}");

    // 5. The list row is the purpose-built admin shape: no
    // issuer note, no recipient label, no code, no hash.
    let row = &list["items"][0];
    assert!(row.get("note").is_none(), "list row note: {row}");
    assert!(row.get("recipient_name").is_none(), "list row recipient: {row}");
    assert!(row.get("code").is_none(), "list row code: {row}");
    assert!(row.get("code_hash").is_none(), "list row hash: {row}");

    // 6. SUMMARY ≡ METRICS: the list's whole-platform
    // summary is the same split the admin metrics endpoint
    // reports, on the same fixture — and it does NOT
    // shrink under a filter.
    let list = admin_list(&app, &admin, "").await;
    let summary = &list["summary"];
    assert_eq!(summary["cards_total"], 2, "summary: {summary}");
    assert_eq!(summary["active_cards"], 2);
    assert_eq!(summary["initial_total_poisha"], 50_000);
    assert_eq!(summary["outstanding_poisha"], 50_000);
    assert_eq!(summary["frozen_disabled_poisha"], 0);
    assert_eq!(summary["expired_unredeemed_poisha"], 0);
    let (status, metrics) = call(&app, Method::GET, "/v1/admin/metrics", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "metrics: {metrics}");
    for field in [
        "cards_total",
        "active_cards",
        "disabled_cards",
        "expired_cards",
        "depleted_cards",
        "initial_total_poisha",
        "outstanding_poisha",
        "frozen_disabled_poisha",
        "expired_unredeemed_poisha",
        "redeemed_total_poisha",
        "restored_total_poisha",
        "adjusted_net_poisha",
    ] {
        assert_eq!(summary[field], metrics["gift_cards"][field], "summary ≡ metrics on {field}");
    }
    let filtered = admin_list(&app, &admin, "status=disabled").await;
    assert_eq!(filtered["total"], 0, "no disabled cards: {filtered}");
    assert_eq!(filtered["summary"]["cards_total"], 2, "summary is filter-independent");

    // 7. The DETAIL carries what the list row withholds:
    // the issuer (id + masked phone), the issuance
    // context, the ledger and the (empty) audit history.
    let uri = format!("/v1/admin/gift-cards/{card_a}");
    let (status, detail) = call(&app, Method::GET, &uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "admin detail: {detail}");
    assert_eq!(detail["issued_by_user_id"], seller_id);
    assert_eq!(detail["issuer_phone_masked"], "017****111");
    assert_eq!(detail["note"], "Eid gift");
    assert_eq!(detail["recipient_name"], "Rahim");
    assert_eq!(detail["ledger_total"], 1);
    assert_eq!(detail["ledger"][0]["kind"], "issue");
    assert_eq!(detail["audit_entries"], json!([]));
    assert!(detail.get("code").is_none(), "detail code: {detail}");
    assert!(detail.get("code_hash").is_none(), "detail hash: {detail}");
}
