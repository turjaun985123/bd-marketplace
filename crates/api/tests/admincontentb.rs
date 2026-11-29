//! Admin content remake integration test (b): the
//! takedown flag's semantics on a blog post. Before
//! the remake the only admin "takedown" overwrote the
//! seller-owned status — drafting erased the publish
//! stamp and the seller could undo it in one click.
//! This file pins the products-precedent flag instead:
//! the reason is validated FIRST (missing, blank and
//! over-long notes are 400s that write nothing), the
//! takedown leaves the seller's status and
//! `published_at` untouched while sealing EVERY
//! public read (detail, blog list, Atom feed, recent
//! rail, view beacon), the seller still sees the post
//! in their own surfaces WITH the reason, a repeated
//! takedown is a 409, restore demands its own note,
//! preserves the outgoing reason in its audit detail,
//! notifies the owner, and returns the post to public
//! view with its ORIGINAL publish stamp — and no
//! seller status flip can clear the flag.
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
/// the Atom feed is XML, not JSON.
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
    (status, String::from_utf8(bytes.to_vec()).expect("feed is utf-8"))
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
    let state = AppState::new(Some(pool.clone()), "admincontentb-test-secret".to_string(), true)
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
async fn create_post(app: &Router, token: &str, slug: &str, title: &str, status: &str) -> Value {
    let (code, body) = call(
        app,
        Method::POST,
        "/v1/seller/store/posts",
        Some(json!({
            "slug": slug,
            "title": title,
            "body": "লেখার মূল অংশ।",
            "status": status
        })),
        Some(token),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED, "create post {slug}: {body}");
    body
}

#[tokio::test]
async fn admincontentb_takedown_restore_semantics() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01738444444").await;
    create_store(&app, &seller, "ac-flag").await;
    let post = create_post(&app, &seller, "flag-post", "বিতর্কিত পোস্ট", "published").await;
    let post_id = post["id"].as_str().expect("post id").to_string();
    let original_stamp = post["published_at"].clone();
    assert!(original_stamp.is_string(), "published post is stamped: {post}");
    let admin = login(&app, "01738555555").await;
    promote_admin(&pool, "+8801738555555").await;
    let takedown_uri = format!("/v1/admin/content/posts/{post_id}/takedown");
    let restore_uri = format!("/v1/admin/content/posts/{post_id}/restore");

    // 0. Baseline: the post is publicly live
    // everywhere.
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-flag/posts/flag-post", None, None).await;
    assert_eq!(status, StatusCode::OK, "baseline detail");
    let (status, body) = call(&app, Method::GET, "/v1/posts/recent", None, None).await;
    assert_eq!(status, StatusCode::OK, "baseline recent: {body}");
    assert_eq!(body["total"], 1, "baseline recent carries the post");
    let (status, xml) = call_text(&app, Method::GET, "/v1/stores/ac-flag/feed", None).await;
    assert_eq!(status, StatusCode::OK, "baseline feed");
    assert!(xml.contains("বিতর্কিত পোস্ট"), "baseline feed names the post");

    // 1. The reason is validated FIRST: no body, an
    // empty object, a blank note and a 501-char note
    // are all 400s — and none of them writes a flag,
    // an audit row or a notification.
    let (status, _) = call(&app, Method::POST, &takedown_uri, None, Some(&admin)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing body refused");
    let (status, _) = call(&app, Method::POST, &takedown_uri, Some(json!({})), Some(&admin)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing note refused");
    let (status, _) = call(
        &app,
        Method::POST,
        &takedown_uri,
        Some(json!({ "note": "   " })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "blank note refused");
    let long_note = "x".repeat(501);
    let (status, _) = call(
        &app,
        Method::POST,
        &takedown_uri,
        Some(json!({ "note": long_note })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "over-long note refused");
    let flagged: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM store_posts WHERE admin_hidden_at IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .expect("count flagged posts");
    assert_eq!(flagged, 0, "refused takedowns set no flag");
    let audit_rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM admin_audit_log")
        .fetch_one(&pool)
        .await
        .expect("count audit rows");
    assert_eq!(audit_rows, 0, "refused takedowns wrote no audit rows");
    let notices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notifications")
        .fetch_one(&pool)
        .await
        .expect("count notifications");
    assert_eq!(notices, 0, "refused takedowns sent no notifications");

    // 2. The takedown itself: 200, the flag and reason
    // land, the seller's status and stamp are
    // UNTOUCHED, the audit row carries the reason,
    // and the owner is notified WITH the reason.
    let (status, body) = call(
        &app,
        Method::POST,
        &takedown_uri,
        Some(json!({ "note": "আপত্তিকর দাবি" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "takedown: {body}");
    assert_eq!(body["status"], "published", "seller lifecycle untouched");
    assert_eq!(body["lifecycle"], "taken_down");
    assert_eq!(body["admin_hidden_reason"], "আপত্তিকর দাবি");
    assert_eq!(body["published_at"], original_stamp, "publish stamp untouched");
    assert_eq!(body["body"], "লেখার মূল অংশ।", "detail carries the body");
    let (action, detail): (String, String) = sqlx::query_as(
        "SELECT action, detail::text FROM admin_audit_log \
         WHERE target_id = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&post_id)
    .fetch_one(&pool)
    .await
    .expect("takedown audit row exists");
    assert_eq!(action, "content.takedown");
    assert!(
        detail.contains("\"reason\": \"আপত্তিকর দাবি\""),
        "audit detail carries the reason: {detail}"
    );
    assert!(
        detail.contains("\"previous_status\": \"published\""),
        "audit detail names the untouched status: {detail}"
    );
    let notice_body: String = sqlx::query_scalar(
        "SELECT body FROM notifications WHERE kind = 'content_taken_down' LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .expect("owner notice exists");
    assert!(
        notice_body.contains("আপত্তিকর দাবি"),
        "the owner learns the reason: {notice_body}"
    );

    // 3. EVERY public read is sealed: detail, blog
    // list, Atom feed, recent rail, and the view
    // beacon (which must record nothing).
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-flag/posts/flag-post", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "hidden from post detail");
    let (status, body) = call(&app, Method::GET, "/v1/stores/ac-flag/posts", None, None).await;
    assert_eq!(status, StatusCode::OK, "blog list: {body}");
    assert_eq!(body["total"], 0, "hidden from the blog list");
    let (status, xml) = call_text(&app, Method::GET, "/v1/stores/ac-flag/feed", None).await;
    assert_eq!(status, StatusCode::OK, "feed still serves");
    assert!(!xml.contains("বিতর্কিত পোস্ট"), "hidden from the Atom feed");
    let (status, body) = call(&app, Method::GET, "/v1/posts/recent", None, None).await;
    assert_eq!(status, StatusCode::OK, "recent: {body}");
    assert_eq!(body["total"], 0, "hidden from the recent rail");
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/stores/ac-flag/posts/flag-post/view",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "view beacon refuses a hidden post");
    let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM store_post_events")
        .fetch_one(&pool)
        .await
        .expect("count view events");
    assert_eq!(events, 0, "the refused beacon recorded nothing");

    // 4. The seller still sees their post — in the
    // single read AND the list — marked, with the
    // reason, status untouched.
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/seller/store/posts/{post_id}"),
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller read: {body}");
    assert_eq!(body["status"], "published");
    assert!(body["admin_hidden_at"].is_string(), "seller sees the flag: {body}");
    assert_eq!(body["admin_hidden_reason"], "আপত্তিকর দাবি");
    let (status, body) = call(&app, Method::GET, "/v1/seller/store/posts", None, Some(&seller)).await;
    assert_eq!(status, StatusCode::OK, "seller list: {body}");
    assert!(
        body["items"][0]["admin_hidden_at"].is_string(),
        "seller list marks the post: {body}"
    );

    // 5. A repeated takedown is a no-op 409; a
    // restore without its note is a 400 and the flag
    // stands.
    let (status, _) = call(
        &app,
        Method::POST,
        &takedown_uri,
        Some(json!({ "note": "আবার" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "second takedown is a no-op");
    let (status, _) = call(&app, Method::POST, &restore_uri, Some(json!({})), Some(&admin)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "restore needs its note");
    let still_flagged: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM store_posts WHERE id = $1::uuid AND admin_hidden_at IS NOT NULL",
    )
    .bind(&post_id)
    .fetch_one(&pool)
    .await
    .expect("flag still stands");
    assert_eq!(still_flagged, 1, "the refused restore left the flag standing");

    // 6. The restore: flag cleared, audit preserves
    // the outgoing reason, the owner is notified,
    // and the post is public again with its ORIGINAL
    // publish stamp.
    let (status, body) = call(
        &app,
        Method::POST,
        &restore_uri,
        Some(json!({ "note": "আপিলে যাচাই হয়েছে" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "restore: {body}");
    assert_eq!(body["admin_hidden_at"], Value::Null, "flag cleared");
    assert_eq!(body["admin_hidden_reason"], Value::Null, "reason cleared with it");
    assert_eq!(body["lifecycle"], "live");
    let (action, detail): (String, String) = sqlx::query_as(
        "SELECT action, detail::text FROM admin_audit_log \
         WHERE target_id = $1 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(&post_id)
    .fetch_one(&pool)
    .await
    .expect("restore audit row exists");
    assert_eq!(action, "content.restore");
    assert!(
        detail.contains("\"previous_reason\": \"আপত্তিকর দাবি\""),
        "restore preserves the outgoing reason: {detail}"
    );
    assert!(
        detail.contains("\"note\": \"আপিলে যাচাই হয়েছে\""),
        "restore records its own note: {detail}"
    );
    let restored_notices: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE kind = 'content_restored'",
    )
    .fetch_one(&pool)
    .await
    .expect("count restore notices");
    assert_eq!(restored_notices, 1, "the owner is told about the restore");
    let (status, body) = call(&app, Method::GET, "/v1/stores/ac-flag/posts/flag-post", None, None).await;
    assert_eq!(status, StatusCode::OK, "public again: {body}");
    assert_eq!(
        body["published_at"], original_stamp,
        "restore is byte-identical: the original stamp"
    );
    let (status, _) = call(
        &app,
        Method::POST,
        &restore_uri,
        Some(json!({ "note": "আবার" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "second restore is a no-op");

    // 7. A DRAFT post can be held and released too —
    // it returns to draft, never published.
    let draft = create_post(&app, &seller, "draft-post", "খসড়া পোস্ট", "draft").await;
    let draft_id = draft["id"].as_str().expect("draft id").to_string();
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/posts/{draft_id}/takedown"),
        Some(json!({ "note": "খসড়াতেই আপত্তি" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "draft takedown: {body}");
    assert_eq!(body["status"], "draft");
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/content/posts/{draft_id}/restore"),
        Some(json!({ "note": "ঠিক আছে" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "draft restore: {body}");
    assert_eq!(body["status"], "draft", "restored to draft, not published");
    assert_eq!(body["published_at"], Value::Null, "never stamped");

    // 8. No seller status flip clears the flag:
    // retake the live post down, let the seller
    // archive and republish it — it stays publicly
    // 404 until the ADMIN restores it.
    let (status, _) = call(
        &app,
        Method::POST,
        &takedown_uri,
        Some(json!({ "note": "দ্বিতীয়বার" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "second takedown lands");
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/store/posts/{post_id}/status"),
        Some(json!({ "status": "archived" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller archives");
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/seller/store/posts/{post_id}/status"),
        Some(json!({ "status": "published" })),
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "seller republishes");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-flag/posts/flag-post", None, None).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "the seller's republish does NOT lift the platform hold"
    );
    let (status, _) = call(
        &app,
        Method::POST,
        &restore_uri,
        Some(json!({ "note": "চূড়ান্ত ফেরত" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin restore lifts it");
    let (status, _) = call(&app, Method::GET, "/v1/stores/ac-flag/posts/flag-post", None, None).await;
    assert_eq!(status, StatusCode::OK, "public once the admin restores");
}
