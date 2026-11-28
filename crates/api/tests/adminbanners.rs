//! Admin banners remake, file A: the gates (anonymous 401,
//! buyer/seller 403, an admin-owned API key 403 on the whole
//! /v1/admin/* surface), the rebuilt list (envelope +
//! whole-queue summary whose lifecycle buckets partition the
//! queue), the summary ≡ home-feed cross-pin (the feed's
//! 10-banner cap shows up as in_feed/overflow), the
//! fail-closed status filter, escaped search, the
//! domain-validated sorts, and the detail composition
//! (server-derived status, audit history, raw click counts).
//!
//! Gated on `DATABASE_URL`: when it is unset the test returns
//! early, so a plain local `cargo test` (no database) still
//! passes. CI provides a Postgres 16 service and sets
//! `DATABASE_URL` for the rust job.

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

/// Mint an API key with a JWT; returns the full key (shown once).
async fn create_key(app: &Router, jwt: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "banners-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// Format unix seconds as an RFC 3339 UTC timestamp (the
/// civil-from-days conversion), so the test can schedule
/// banner windows relative to the database clock without a
/// date library.
fn rfc3339_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let (hour, minute, second) = (
        secs_of_day / 3_600,
        (secs_of_day % 3_600) / 60,
        secs_of_day % 60,
    );
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The current unix time, read from the database itself (the
/// clock every stored window is compared against).
async fn db_now_unix(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM now())::bigint")
        .fetch_one(pool)
        .await
        .expect("read database clock")
}

/// Create one banner as the admin; returns the response body.
async fn create_banner(app: &Router, admin: &str, input: Value) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/admin/banners",
        Some(input),
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create banner: {body}");
    body
}

#[tokio::test]
async fn adminbanners_gates_list_summary_and_detail() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin banners test A");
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

    let dev_couriers = CouriersConfig {
        dev_mode: true,
        ..CouriersConfig::default()
    };
    let state = AppState::new(Some(pool.clone()), "adminbanners-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    // The cast: login BEFORE the SQL promotion (the canon).
    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let buyer = login(&app, "01999999999").await;
    let seller = login(&app, "01799999999").await;

    // ------------------------------------------------------------------
    // 1. The gates: anonymous 401, non-admin 403 on reads and
    //    writes, and an admin-owned API key 403 everywhere on
    //    /v1/admin/* — with nothing written by refused calls.
    // ------------------------------------------------------------------
    let (status, _) = call(&app, Method::GET, "/v1/admin/banners", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous list");
    let (status, _) = call(&app, Method::GET, "/v1/admin/banners", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer list");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Seller Banner" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller create");
    let ghost = uuid::Uuid::new_v4();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/banners/{ghost}"),
        Some(json!({ "title": "Nope" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer patch");
    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/banners/{ghost}"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer delete");
    let (status, _) = call(
        &app,
        Method::PUT,
        "/v1/admin/banners",
        Some(json!({ "ids": [] })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer reorder");

    let key = create_key(&app, &admin).await;
    let (status, _) = call(&app, Method::GET, "/v1/admin/banners", None, Some(&key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key list");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/banners",
        Some(json!({ "title": "Key Banner" })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key create");
    let banner_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM home_banners")
        .fetch_one(&pool)
        .await
        .expect("count banners");
    assert_eq!(banner_rows, 0, "refused calls wrote no banners");
    let audit_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log WHERE target_type = 'banner'",
    )
    .fetch_one(&pool)
    .await
    .expect("count banner audit rows");
    assert_eq!(audit_rows, 0, "refused calls wrote no audit rows");

    // ------------------------------------------------------------------
    // 2. Fixtures: 12 live (past the feed cap), 1 scheduled,
    //    1 expired, 1 inactive.
    // ------------------------------------------------------------------
    let t0 = db_now_unix(&pool).await;
    let mut live_ids: Vec<String> = Vec::new();
    for i in 0..12 {
        let body = create_banner(
            &app,
            &admin,
            json!({ "title": format!("Live {i:02}"), "position": i }),
        )
        .await;
        live_ids.push(body["id"].as_str().expect("banner id").to_string());
    }
    let scheduled = create_banner(
        &app,
        &admin,
        json!({
            "title": "Scheduled One",
            "starts_at": rfc3339_from_unix(t0 + 7_200),
            "ends_at": rfc3339_from_unix(t0 + 10_800),
        }),
    )
    .await;
    let scheduled_id = scheduled["id"].as_str().expect("id").to_string();
    let expired = create_banner(
        &app,
        &admin,
        json!({
            "title": "Expired One",
            "starts_at": rfc3339_from_unix(t0 - 7_200),
            "ends_at": rfc3339_from_unix(t0 - 3_600),
        }),
    )
    .await;
    let expired_id = expired["id"].as_str().expect("id").to_string();
    create_banner(
        &app,
        &admin,
        json!({ "title": "Inactive One", "is_active": false }),
    )
    .await;

    // ------------------------------------------------------------------
    // 3. The list: envelope + the partition summary.
    // ------------------------------------------------------------------
    let (status, list) = call(
        &app,
        Method::GET,
        "/v1/admin/banners?limit=100",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin list: {list}");
    assert_eq!(list["total"], 15, "list total: {list}");
    let summary = &list["summary"];
    assert_eq!(summary["total"], 15, "summary total: {summary}");
    assert_eq!(summary["live"], 12, "summary live: {summary}");
    assert_eq!(summary["scheduled"], 1, "summary scheduled: {summary}");
    assert_eq!(summary["expired"], 1, "summary expired: {summary}");
    assert_eq!(summary["inactive"], 1, "summary inactive: {summary}");
    let partition = summary["live"].as_i64().expect("live")
        + summary["scheduled"].as_i64().expect("scheduled")
        + summary["expired"].as_i64().expect("expired")
        + summary["inactive"].as_i64().expect("inactive");
    assert_eq!(partition, 15, "lifecycle buckets partition the queue");
    assert_eq!(summary["in_feed"], 10, "the feed cap: {summary}");
    assert_eq!(summary["overflow"], 2, "live past the cap: {summary}");
    assert_eq!(summary["text_only"], 15, "image split: {summary}");
    // Every row carries the server-derived status.
    for item in list["items"].as_array().expect("items") {
        let expected = if item["id"] == scheduled_id {
            "scheduled"
        } else if item["id"] == expired_id {
            "expired"
        } else if item["title"] == "Inactive One" {
            "inactive"
        } else {
            "live"
        };
        assert_eq!(item["status"], expected, "row status: {item}");
        assert_eq!(item["image_source"], "none", "row image source: {item}");
    }

    // ------------------------------------------------------------------
    // 4. The summary ≡ feed cross-pin: /v1/home carries
    //    exactly in_feed banners, the first ten live ones in
    //    carousel order; the scheduled/expired/inactive ones
    //    are absent.
    // ------------------------------------------------------------------
    let (status, feed) = call(&app, Method::GET, "/v1/home", None, None).await;
    assert_eq!(status, StatusCode::OK, "home feed: {feed}");
    let feed_ids: Vec<&str> = feed["banners"]
        .as_array()
        .expect("feed banners")
        .iter()
        .map(|b| b["id"].as_str().expect("feed banner id"))
        .collect();
    let expected_feed: Vec<&str> = live_ids[..10].iter().map(String::as_str).collect();
    assert_eq!(feed_ids, expected_feed, "feed carries the first ten live banners");
    assert_eq!(
        feed_ids.len() as i64,
        summary["in_feed"].as_i64().expect("in_feed"),
        "summary in_feed equals the feed length"
    );

    // ------------------------------------------------------------------
    // 5. Filters: status is fail-closed, search matches the
    //    title text, sorts are domain-validated.
    // ------------------------------------------------------------------
    let (status, filtered) = call(
        &app,
        Method::GET,
        "/v1/admin/banners?status=scheduled",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "status filter: {filtered}");
    assert_eq!(filtered["total"], 1, "one scheduled: {filtered}");
    assert_eq!(filtered["items"][0]["id"], scheduled_id, "the scheduled one");
    // The summary ignores the filter (whole-queue canon).
    assert_eq!(filtered["summary"]["total"], 15, "summary is filter-independent");

    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/banners?status=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown status refused");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/banners?sort=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unknown sort refused");

    let (status, found) = call(
        &app,
        Method::GET,
        "/v1/admin/banners?q=Live%2003",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "search: {found}");
    assert_eq!(found["total"], 1, "one title matches: {found}");
    assert_eq!(found["items"][0]["title"], "Live 03", "the matching banner");

    // ending_soon: the expired banner's end is the smallest
    // non-null ends_at, so it leads; null ends go last.
    let (status, sorted) = call(
        &app,
        Method::GET,
        "/v1/admin/banners?sort=ending_soon&limit=100",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ending_soon: {sorted}");
    assert_eq!(sorted["items"][0]["id"], expired_id, "earliest end first");

    // ------------------------------------------------------------------
    // 6. The detail: status + audit history + raw clicks.
    // ------------------------------------------------------------------
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{scheduled_id}"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer detail");
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{}", uuid::Uuid::new_v4()),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown detail");

    // Three raw clicks: two today, one two days ago (Dhaka
    // bucketing is the API's; two days ago is never today).
    for days_ago in [0_i64, 0, 2] {
        sqlx::query(
            "INSERT INTO merch_events (kind, target_id, created_at) \
             VALUES ('banner_click', $1, now() - make_interval(days => $2))",
        )
        .bind(uuid::Uuid::parse_str(&scheduled_id).expect("id parses"))
        .bind(days_ago as i32)
        .execute(&pool)
        .await
        .expect("insert click event");
    }
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/banners/{scheduled_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin detail: {detail}");
    assert_eq!(detail["status"], "scheduled", "detail status: {detail}");
    assert_eq!(detail["clicks_total"], 3, "all clicks: {detail}");
    assert_eq!(detail["clicks_today"], 2, "today's clicks: {detail}");
    let actions: Vec<&str> = detail["audit_entries"]
        .as_array()
        .expect("audit entries")
        .iter()
        .map(|e| e["action"].as_str().expect("action"))
        .collect();
    assert_eq!(actions, ["banner.create"], "the create was audited: {detail}");
}
