//! Admin notifications remake, file D: the platform
//! broadcast. `POST /v1/admin/notifications` queues a
//! `platform_announcement` — the text validated
//! (required, ≤ 480 chars), rendered ONCE, and fanned
//! out as one row per recipient in one transaction.
//! The answer counts QUEUED rows, never delivered
//! ones; one `notification.broadcast` audit row
//! records the audience, the exact count and the
//! text; an empty or invalid request queues nothing.
//! A recipient sees the announcement in their own
//! inbox (`GET /v1/notifications`) — the inbox copy is
//! the part that is real at commit; the SMS is the
//! worker's step.
//!
//! Helpers copied from the Wave 9 / Wave 29 tests;
//! `call` is instrumented (non-JSON responses panic
//! with status + raw body). Gated on `DATABASE_URL`.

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
/// login created the row. Canonical stored phone form.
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

/// How many announcement rows exist.
async fn announcement_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE kind = 'platform_announcement'",
    )
    .fetch_one(pool)
    .await
    .expect("count announcements")
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin notifications D test");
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
         payments, order_items, sub_orders, orders, cart_items, carts, products, \
         stores, otp_codes, users CASCADE",
    )
    .execute(&pool)
    .await
    .expect("truncate tables");
    let state = AppState::new(
        Some(pool.clone()),
        "adminnotificationsd-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminnotifications_broadcast() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: the admin (role stays buyer — promotion is
    // is_admin only), two buyers, one seller with a
    // store. Audiences: all = 4, buyers = 3, sellers = 1.
    let admin = login(&app, "01515111111").await;
    promote_admin(&pool, "+8801515111111").await;
    let buyer_one = login(&app, "01915111111").await;
    login(&app, "01915222222").await;
    let seller = login(&app, "01715111111").await;
    create_store(&app, &seller, "an-d-store").await;

    // The list summary's audience pre-flight agrees.
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list: {view}");
    assert_eq!(view["summary"]["audiences"]["all"], 4, "audiences: {view}");
    assert_eq!(view["summary"]["audiences"]["buyers"], 3);
    assert_eq!(view["summary"]["audiences"]["sellers"], 1);

    // Non-admins cannot broadcast.
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/notifications",
        Some(json!({ "audience": "all", "text": "buyer must not broadcast" })),
        Some(&buyer_one),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer broadcast: {body}");
    assert_eq!(announcement_count(&pool).await, 0);

    // Invalid requests queue nothing: empty text, an
    // over-long text, a bogus audience, a missing
    // audience.
    let too_long = "a".repeat(481);
    for input in [
        json!({ "audience": "all", "text": "" }),
        json!({ "audience": "all", "text": "   " }),
        json!({ "audience": "all", "text": too_long }),
        json!({ "audience": "everybody", "text": "hello" }),
        json!({ "text": "hello" }),
    ] {
        let (status, body) = call(
            &app,
            Method::POST,
            "/v1/admin/notifications",
            Some(input.clone()),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}: {body}");
    }
    assert_eq!(announcement_count(&pool).await, 0, "failures queue nothing");

    // Broadcast to buyers: 3 queued (the admin's own
    // account is role buyer too), each row pending with
    // the rendered body and the audience in its payload.
    let (status, result) = call(
        &app,
        Method::POST,
        "/v1/admin/notifications",
        Some(json!({
            "audience": "buyers",
            "text": "ঈদের ছুটিতে ডেলিভারি বন্ধ থাকবে — Eid holiday delivery pause"
        })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "buyers broadcast: {result}");
    assert_eq!(result["queued"], 3, "queued count: {result}");
    assert_eq!(result["kind"], "platform_announcement");
    assert_eq!(result["audience"], "buyers");
    assert_eq!(announcement_count(&pool).await, 3);
    let bodies: Vec<String> = sqlx::query_scalar(
        "SELECT body FROM notifications WHERE kind = 'platform_announcement'",
    )
    .fetch_all(&pool)
    .await
    .expect("announcement bodies");
    for body in &bodies {
        assert!(body.contains("ঘোষণা"), "announcement marker: {body}");
        assert!(
            body.contains("ঈদের ছুটিতে ডেলিভারি বন্ধ থাকবে"),
            "the exact text: {body}"
        );
    }
    let audiences: Vec<String> = sqlx::query_scalar(
        "SELECT payload->>'audience' FROM notifications \
         WHERE kind = 'platform_announcement'",
    )
    .fetch_all(&pool)
    .await
    .expect("announcement audiences");
    assert!(audiences.iter().all(|a| a == "buyers"), "payloads: {audiences:?}");
    let statuses: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT status FROM notifications \
         WHERE kind = 'platform_announcement'",
    )
    .fetch_all(&pool)
    .await
    .expect("announcement statuses");
    assert_eq!(statuses, vec!["pending".to_string()], "queued, not sent");

    // The audit row records audience, count and text.
    let detail_text: String = sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE action = 'notification.broadcast'",
    )
    .fetch_one(&pool)
    .await
    .expect("broadcast audit row exists");
    assert!(
        detail_text.contains("\"audience\": \"buyers\""),
        "audit detail: {detail_text}"
    );
    assert!(
        detail_text.contains("\"recipients\": 3"),
        "audit detail: {detail_text}"
    );

    // Sellers (store owners only) and everyone.
    let (status, result) = call(
        &app,
        Method::POST,
        "/v1/admin/notifications",
        Some(json!({ "audience": "sellers", "text": "Seller policy update" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "sellers broadcast: {result}");
    assert_eq!(result["queued"], 1);
    let (status, result) = call(
        &app,
        Method::POST,
        "/v1/admin/notifications",
        Some(json!({ "audience": "all", "text": "Platform maintenance tonight" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "all broadcast: {result}");
    assert_eq!(result["queued"], 4);
    assert_eq!(announcement_count(&pool).await, 8);

    // A recipient sees the announcements in their own
    // inbox — buyer one was in the buyers and all
    // audiences (2 rows), with the text in the body.
    let (status, inbox) = call(
        &app,
        Method::GET,
        "/v1/notifications",
        None,
        Some(&buyer_one),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "buyer inbox: {inbox}");
    let announcements: Vec<&Value> = inbox["items"]
        .as_array()
        .expect("inbox items")
        .iter()
        .filter(|item| item["kind"] == "platform_announcement")
        .collect();
    assert_eq!(announcements.len(), 2, "inbox announcements: {inbox}");
    assert!(
        announcements.iter().any(|item| item["body"]
            .as_str()
            .expect("body")
            .contains("ঈদের ছুটিতে ডেলিভারি বন্ধ থাকবে")),
        "the buyers text reached the inbox: {inbox}"
    );

    // The admin kind filter and the summary agree on
    // the new kind.
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications?kind=platform_announcement",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "kind filter: {view}");
    assert_eq!(view["total"], 8);
    let entry = view["summary"]["by_kind"]
        .as_array()
        .expect("by_kind")
        .iter()
        .find(|entry| entry["kind"] == "platform_announcement")
        .expect("announcement kind registered")
        .clone();
    assert_eq!(entry["total"], 8);
    assert_eq!(entry["label_en"], "Platform announcement");
}
