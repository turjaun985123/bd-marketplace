//! Admin content remake integration test (d):
//! suspension interaction and the discovery sealing.
//! The suspension census found the public side already
//! coherent (every public read gates on the store
//! being active) but the ADMIN list blind — no store
//! status on any row, so a suspended store's content
//! looked normal in the moderation queue. And the
//! sealing map had three surfaces the shared
//! `LIVE_POST_WHERE` fragment does NOT cover: the
//! prev/next neighbours (which inline their own copy
//! of the predicate), the related rail, and the
//! followed-posts list — plus the follower-notice
//! funnel, which would happily announce a hidden post
//! if an admin status-published it. This file pins
//! all of it: rows carry `store_status`, suspension
//! hides everything publicly while the admin still
//! sees the queue, a hidden post drops out of its
//! neighbours' navigation, the related rail and the
//! follower's list, and neither an admin
//! status-publish of a hidden post nor its restore
//! re-fires the follower `store_new_post` notices.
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
    let state = AppState::new(Some(pool.clone()), "admincontentd-test-secret".to_string(), true)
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

/// Create one tagged post at an explicit publish
/// moment (distinct stamps make the prev/next order
/// deterministic); returns the post view.
async fn create_post(
    app: &Router,
    token: &str,
    slug: &str,
    published_at: &str,
) -> Value {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/seller/store/posts",
        Some(json!({
            "slug": slug,
            "title": format!("পোস্ট {slug}"),
            "body": "গল্পের লেখা।",
            "tags": ["golpo"],
            "status": "published",
            "published_at": published_at
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create post {slug}: {body}");
    body
}

/// Format unix seconds as an RFC 3339 UTC timestamp (the
/// civil-from-days conversion), so the test can place
/// publish moments relative to the wall clock without a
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

/// Current unix time in seconds.
fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_secs() as i64
}

/// How many follower `store_new_post` notices exist.
async fn new_post_notices(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE kind = 'store_new_post'")
        .fetch_one(pool)
        .await
        .expect("count new-post notices")
}

#[tokio::test]
async fn admincontentd_suspension_and_discovery_sealing() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01738999999").await;
    create_store(&app, &seller, "ac-disc").await;
    let now = now_unix();
    create_post(&app, &seller, "post-a", &rfc3339_from_unix(now - 300)).await;
    let post_b = create_post(&app, &seller, "post-b", &rfc3339_from_unix(now - 200)).await;
    create_post(&app, &seller, "post-c", &rfc3339_from_unix(now - 100)).await;
    let post_b_id = post_b["id"].as_str().expect("post b id").to_string();
    let admin = login(&app, "01738121212").await;
    promote_admin(&pool, "+8801738121212").await;

    // The buyer follows AFTER the posts exist, so no
    // follower notices have fired yet.
    let buyer = login(&app, "01738000000").await;
    let (status, _) = call(&app, Method::POST, "/v1/stores/ac-disc/follow", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::OK, "buyer follows the store");
    assert_eq!(new_post_notices(&pool).await, 0, "no notices before the action");

    // 1. Baseline discovery: A's next neighbour is B,
    // A's related rail carries B, and the follower's
    // list carries all three.
    let (status, body) = call(&app, Method::GET, "/v1/stores/ac-disc/posts/post-a", None, None).await;
    assert_eq!(status, StatusCode::OK, "post A detail: {body}");
    assert_eq!(body["next"]["slug"], "post-b", "B is A's next neighbour");
    let related = body["related"].as_array().expect("related rail");
    assert!(
        related.iter().any(|item| item["slug"] == "post-b"),
        "B is on A's related rail: {body}"
    );
    let (status, body) = call(&app, Method::GET, "/v1/follows/posts", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::OK, "followed posts: {body}");
    assert_eq!(body["total"], 3, "the follower sees all three");

    // 2. Take B down: it drops out of the neighbours
    // (A's next is now C), the related rail and the
    // follower's list — the three surfaces the shared
    // fragment does not cover by itself.
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/posts/{post_b_id}/takedown"),
        Some(json!({ "note": "নীতিমালা ভঙ্গ" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "takedown B");
    let (status, body) = call(&app, Method::GET, "/v1/stores/ac-disc/posts/post-a", None, None).await;
    assert_eq!(status, StatusCode::OK, "post A detail after: {body}");
    assert_eq!(body["next"]["slug"], "post-c", "the neighbour chain skips the hidden post");
    let related = body["related"].as_array().expect("related rail after");
    assert!(
        related.iter().all(|item| item["slug"] != "post-b"),
        "the hidden post leaves the related rail: {body}"
    );
    let (status, body) = call(&app, Method::GET, "/v1/follows/posts", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::OK, "followed posts after: {body}");
    assert_eq!(body["total"], 2, "the follower's list drops the hidden post");

    // 3. The funnel defence: the seller drafts B, an
    // admin status-publishes it (the legacy lane) —
    // the post is STILL publicly 404 (the flag holds)
    // and NO follower notice fires for a hidden post.
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/store/posts/{post_b_id}/status"),
        Some(json!({ "status": "draft" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller drafts B");
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/posts/{post_b_id}/status"),
        Some(json!({ "status": "published" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin status-publishes B");
    assert_eq!(
        new_post_notices(&pool).await,
        0,
        "no follower notice for a platform-hidden post"
    );
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-disc/posts/post-b", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the flag still seals B publicly");

    // 4. Suspension: publicly everything 404s (the
    // settled behaviour), and the admin queue now
    // SHOWS the store status on its rows.
    sqlx::query("UPDATE stores SET status = 'suspended' WHERE slug = 'ac-disc'")
        .execute(&pool)
        .await
        .expect("suspend the store");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-disc/posts/post-a", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "suspension hides the store's posts");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/content/posts?store=ac-disc",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin list under suspension: {body}");
    assert_eq!(body["total"], 3, "the admin still sees the whole queue");
    assert_eq!(
        body["items"][0]["store_status"], "suspended",
        "the row names the suspension: {body}"
    );

    // 5. Reactivation + restore: B returns publicly,
    // and the restore fires NO follower notice (it is
    // not a new post — the owner notice is a different
    // kind).
    sqlx::query("UPDATE stores SET status = 'active' WHERE slug = 'ac-disc'")
        .execute(&pool)
        .await
        .expect("reactivate the store");
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/posts/{post_b_id}/restore"),
        Some(json!({ "note": "স্থগিতাদেশ শেষে ফেরত" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "restore B");
    assert_eq!(
        new_post_notices(&pool).await,
        0,
        "a restore never re-announces the post to followers"
    );
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-disc/posts/post-b", None, None).await;
    assert_eq!(status, StatusCode::OK, "B is public again after reactivation + restore");
    let (status, body) = call(&app, Method::GET, "/v1/follows/posts", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::OK, "followed posts final: {body}");
    assert_eq!(body["total"], 3, "the follower's list is whole again");
}
