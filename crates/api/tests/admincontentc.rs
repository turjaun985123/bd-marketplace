//! Admin content remake integration test (c): page
//! sealing, the rebuilt admin list canon, scheduling
//! honesty, and the admin detail read. Before the
//! remake the admin lists had no summary, no store
//! filter, no sort, and a raw unescaped ILIKE search
//! (a `%` query matched everything — a wildcard
//! oracle); a scheduled post masqueraded as plain
//! `published`; and there was NO admin detail endpoint
//! at all — the body a moderator acted on could not be
//! read. This file pins: a taken-down page leaves the
//! public nav list and 404s directly, then returns on
//! restore; the summary partitions the whole queue;
//! lifecycle filters fail closed (a post-only value on
//! the pages list is a 400, as are bogus filters and
//! sorts); search matches a literal `%`; a scheduled
//! post reads as `scheduled` to the admin and is
//! invisible on every public read; and the detail
//! endpoint returns the body plus the audit history.
//!
//! Gated on `DATABASE_URL`: without it the test skips
//! cleanly so a plain local `cargo test` (no database)
//! still passes. CI provides a Postgres 16 service and
//! sets `DATABASE_URL` for the rust job.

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

/// Send one request and return (status, raw text) —
/// for surfaces whose envelope shape is not the point
/// (the public nav list, the Atom feed).
async fn call_text(
    app: &Router,
    method: Method,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header("Authorization", format!("Bearer {token}"));
    }
    let request = builder.body(Body::empty()).expect("request builds");
    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router responds");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body reads");
    (status, String::from_utf8(bytes.to_vec()).expect("response is utf-8"))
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

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin content tests");
            return None;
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
    let state = AppState::new(Some(pool.clone()), "admincontentc-test-secret".to_string(), true)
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

/// Promote a user to admin by SQL (the platform's only
/// promotion path) — AFTER their first login created
/// the row.
async fn promote_admin(pool: &PgPool, phone: &str) {
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(phone)
        .execute(pool)
        .await
        .expect("admin promotion lands");
}

/// Create a post on the seller's store; returns the post view.
async fn create_post(app: &Router, token: &str, body: Value) -> Value {
    let (status, created) = call(app, Method::POST, "/v1/seller/store/posts", Some(body), Some(token)).await;
    assert_eq!(status, StatusCode::CREATED, "create post: {created}");
    created
}

/// Format unix seconds as an RFC 3339 UTC timestamp (the
/// civil-from-days conversion), so the test can schedule
/// a post relative to the wall clock without a date
/// library.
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

/// Current unix time in seconds.
fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs() as i64
}

#[tokio::test]
async fn admincontentc_pages_lists_and_scheduling() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01738666666").await;
    create_store(&app, &seller, "ac-list").await;
    create_post(
        &app,
        &seller,
        json!({ "slug": "percent-post", "title": "100% খাঁটি অফার", "body": "অফারের লেখা।", "status": "published" }),
    )
    .await;
    create_post(
        &app,
        &seller,
        json!({ "slug": "plain-post", "title": "সাধারণ পোস্ট", "body": "সাধারণ লেখা।", "status": "published" }),
    )
    .await;
    let future = rfc3339_from_unix(now_unix() + 86_400);
    let scheduled = create_post(
        &app,
        &seller,
        json!({ "slug": "future-post", "title": "আগামীর পোস্ট", "body": "আগামীর লেখা।", "status": "published", "published_at": future }),
    )
    .await;
    create_post(
        &app,
        &seller,
        json!({ "slug": "draft-post", "title": "খসড়া পোস্ট", "body": "খসড়া লেখা।", "status": "draft" }),
    )
    .await;
    // Pages are born draft (PageInput has no status
    // field) — the seller publishes through the status
    // endpoint.
    let (status, page) = call(
        &app,
        Method::POST,
        "/v1/seller/store/pages",
        Some(json!({
            "slug": "about-us",
            "title": "আমাদের কথা",
            "body": "আমাদের কথার লেখা।",
            "show_in_nav": true
        })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "page: {page}");
    let page_id = page["id"].as_str().expect("page id").to_string();
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/store/pages/{page_id}/status"),
        Some(json!({ "status": "published" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller publishes the page");
    let other = login(&app, "01738777777").await;
    create_store(&app, &other, "ac-other").await;
    create_post(
        &app,
        &other,
        json!({ "slug": "other-post", "title": "অন্য দোকানের পোস্ট", "body": "অন্য লেখা।", "status": "published" }),
    )
    .await;
    let admin = login(&app, "01738888888").await;
    promote_admin(&pool, "+8801738888888").await;

    // 1. The list canon: the whole-queue summary
    // partitions every post exactly once, and the
    // scheduled post carries its own lifecycle.
    let (status, body) = call(&app, Method::GET, "/v1/admin/content/posts", None, Some(&admin)).await;
    assert_eq!(status, StatusCode::OK, "admin posts: {body}");
    assert_eq!(body["total"], 5);
    let summary = &body["summary"];
    assert_eq!(summary["total"], 5);
    assert_eq!(summary["live"], 3, "three posts are live: {summary}");
    assert_eq!(summary["scheduled"], 1);
    assert_eq!(summary["draft"], 1);
    assert_eq!(summary["archived"], 0);
    assert_eq!(summary["taken_down"], 0);
    let partition = summary["draft"].as_i64().expect("draft count")
        + summary["live"].as_i64().expect("live count")
        + summary["scheduled"].as_i64().expect("scheduled count")
        + summary["archived"].as_i64().expect("archived count")
        + summary["taken_down"].as_i64().expect("taken-down count");
    assert_eq!(partition, 5, "the lifecycle partition covers the queue once");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?status=scheduled",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "scheduled filter: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["slug"], "future-post");
    assert_eq!(body["items"][0]["lifecycle"], "scheduled");
    assert_eq!(body["items"][0]["status"], "published", "the seller status stays raw");

    // 2. Fail-closed filters: bogus lifecycle, the
    // post-only `scheduled` value on the PAGES list,
    // and a bogus sort are all 400s — never silently
    // ignored.
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?status=bogus",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus post lifecycle refused");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/content/pages?status=scheduled",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "pages have no scheduled lifecycle");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?sort=random",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bogus sort refused");

    // 3. The store filter narrows by slug; an unknown
    // slug is an honest empty list, not an error.
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?store=ac-other",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "store filter: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["store_slug"], "ac-other");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?store=no-such-store",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "unknown store filter: {body}");
    assert_eq!(body["total"], 0);

    // 4. Search is LIKE-escaped: a bare `%` matches
    // ONLY the title containing a literal percent —
    // before the fix it matched every row.
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?q=%25",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "percent search: {body}");
    assert_eq!(body["total"], 1, "only the literal-% title matches: {body}");
    assert_eq!(body["items"][0]["slug"], "percent-post");
    // "খাঁটি" percent-encoded — a raw non-ASCII URI
    // would not even parse.
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?q=%E0%A6%96%E0%A6%BE%E0%A6%81%E0%A6%9F%E0%A6%BF",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "bangla search: {body}");
    assert_eq!(body["total"], 1);

    // 5. Scheduling honesty: the scheduled post is
    // invisible on EVERY public read before its time.
    let (status, body) = call(&app, Method::GET, "/v1/stores/ac-list/posts", None, None).await;
    assert_eq!(status, StatusCode::OK, "blog list: {body}");
    assert_eq!(body["total"], 2, "only the two live posts are public");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-list/posts/future-post", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "scheduled post detail is 404");
    let (status, xml) = call_text(&app, Method::GET, "/v1/stores/ac-list/feed", None).await;
    assert_eq!(status, StatusCode::OK, "feed serves");
    assert!(!xml.contains("আগামীর পোস্ট"), "scheduled post is not in the feed");
    assert!(xml.contains("100% খাঁটি অফার"), "live posts are in the feed");
    let (status, body) = call(&app, Method::GET, "/v1/posts/recent", None, None).await;
    assert_eq!(status, StatusCode::OK, "recent: {body}");
    assert_eq!(body["total"], 3, "recent carries the three live posts platform-wide");

    // 6. The admin detail read: body + audit history
    // (empty before any admin action), 404 for a
    // ghost id.
    let scheduled_id = scheduled["id"].as_str().expect("scheduled id").to_string();
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/content/posts/{scheduled_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin detail: {body}");
    assert_eq!(body["body"], "আগামীর লেখা।", "the moderator can finally READ the body");
    assert_eq!(body["lifecycle"], "scheduled");
    let history = body["audit_history"].as_array().expect("audit history array");
    assert_eq!(history.len(), 0, "no admin actions yet");
    let ghost = "00000000-0000-0000-0000-000000000000";
    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/content/posts/{ghost}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "ghost detail is 404");

    // 7. Page sealing: the published page is in the
    // public nav list and reads 200; takedown removes
    // it from both; the detail's audit history then
    // carries the takedown; restore brings it back.
    let (status, nav) = call_text(&app, Method::GET, "/v1/stores/ac-list/pages", None).await;
    assert_eq!(status, StatusCode::OK, "nav list serves");
    assert!(nav.contains("about-us"), "the page is in the nav list");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-list/pages/about-us", None, None).await;
    assert_eq!(status, StatusCode::OK, "the page reads publicly");
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/pages/{page_id}/takedown"),
        Some(json!({ "note": "ভুয়া দাবি" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "page takedown: {body}");
    assert_eq!(body["lifecycle"], "taken_down");
    assert_eq!(body["status"], "published", "the seller's page status is untouched");
    let (status, nav) = call_text(&app, Method::GET, "/v1/stores/ac-list/pages", None).await;
    assert_eq!(status, StatusCode::OK, "nav list still serves");
    assert!(!nav.contains("about-us"), "taken-down page leaves the nav list");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-list/pages/about-us", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "taken-down page 404s directly");
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/content/pages/{page_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "page detail: {body}");
    let history = body["audit_history"].as_array().expect("audit history array");
    assert_eq!(history.len(), 1, "the takedown is in the history");
    assert_eq!(history[0]["action"], "content.takedown");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/content/pages?status=taken_down",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "taken-down filter: {body}");
    assert_eq!(body["total"], 1);
    assert_eq!(body["summary"]["taken_down"], 1);
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/pages/{page_id}/restore"),
        Some(json!({ "note": "যাচাই শেষ" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "page restore");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-list/pages/about-us", None, None).await;
    assert_eq!(status, StatusCode::OK, "the restored page is public again");
}
