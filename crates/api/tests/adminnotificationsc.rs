//! Admin notifications remake, file C: the failed-row
//! retry. A `failed` row is terminal in the worker by
//! design (never re-claimed — the W43/W48 pins); the
//! retry is the operator's explicit, audited way back:
//! the row returns to `pending` with a FRESH attempt
//! budget, its `last_error` PRESERVED until the next
//! delivery outcome overwrites it, and one
//! `notification.retry` audit row recording the
//! previous attempts and error. Any other status is a
//! 409 — a sent row must never be re-queued, a pending
//! row needs nothing, a sending row belongs to the
//! worker / reaper.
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
use uuid::Uuid;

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

/// The id of the user with this canonical phone.
async fn user_id(pool: &PgPool, canonical_phone: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE phone = $1")
        .bind(canonical_phone)
        .fetch_one(pool)
        .await
        .expect("user exists")
}

/// Seed one outbox row directly.
#[allow(clippy::too_many_arguments)]
async fn seed_notification(
    pool: &PgPool,
    user_id: Uuid,
    phone: &str,
    kind: &str,
    body: &str,
    payload: Value,
    status: &str,
    attempts: i32,
    last_error: Option<&str>,
    claimed_mins_ago: Option<i64>,
    read: bool,
    created_secs_ago: i64,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO notifications (user_id, phone, kind, body, payload, status, \
         attempts, last_error, sent_at, claimed_at, read_at, created_at) \
         VALUES ($1, $2, $3, $4, $5::jsonb, $6, $7, $8, \
         CASE WHEN $6 = 'sent' THEN now() ELSE NULL END, \
         CASE WHEN $9::bigint IS NULL THEN NULL \
              ELSE now() - ($9::bigint * interval '1 minute') END, \
         CASE WHEN $10::bool THEN now() ELSE NULL END, \
         now() - ($11::bigint * interval '1 second')) \
         RETURNING id",
    )
    .bind(user_id)
    .bind(phone)
    .bind(kind)
    .bind(body)
    .bind(payload.to_string())
    .bind(status)
    .bind(attempts)
    .bind(last_error)
    .bind(claimed_mins_ago)
    .bind(read)
    .bind(created_secs_ago)
    .fetch_one(pool)
    .await
    .expect("seed notification")
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin notifications C test");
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
        "adminnotificationsc-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

const SMS_ERROR: &str = "sms_not_configured: no SMS gateway is configured and SMS dev mode is off";

#[tokio::test]
async fn adminnotifications_retry() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let admin = login(&app, "01514111111").await;
    promote_admin(&pool, "+8801514111111").await;
    let buyer = login(&app, "01914111111").await;
    let buyer_id = user_id(&pool, "+8801914111111").await;

    let failed_id = seed_notification(
        &pool, buyer_id, "+8801914111111", "order_placed", "FAILED BODY",
        json!({}), "failed", 3, Some(SMS_ERROR), None, false, 40,
    )
    .await;
    let pending_id = seed_notification(
        &pool, buyer_id, "+8801914111111", "order_placed", "PENDING BODY",
        json!({}), "pending", 1, Some(SMS_ERROR), None, false, 30,
    )
    .await;
    let sent_id = seed_notification(
        &pool, buyer_id, "+8801914111111", "order_placed", "SENT BODY",
        json!({}), "sent", 1, None, None, false, 20,
    )
    .await;
    let sending_id = seed_notification(
        &pool, buyer_id, "+8801914111111", "order_placed", "SENDING BODY",
        json!({}), "sending", 1, None, Some(0), false, 10,
    )
    .await;

    // Non-admin and anonymous callers never reach it.
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{failed_id}/retry"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer retry: {body}");
    let (status, _) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{failed_id}/retry"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anon retry");

    // Every non-failed status is a 409, and a missing
    // row is a 404.
    for (id, label) in [
        (pending_id, "pending"),
        (sent_id, "sent"),
        (sending_id, "sending"),
    ] {
        let (status, body) = call(
            &app,
            Method::POST,
            &format!("/v1/admin/notifications/{id}/retry"),
            None,
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "retry {label}: {body}");
    }
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{}/retry", Uuid::new_v4()),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "retry missing: {body}");

    // The failed row retries: pending again, attempts
    // reset to 0, last_error PRESERVED.
    let (status, detail) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{failed_id}/retry"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "retry failed: {detail}");
    assert_eq!(detail["status"], "pending", "requeued: {detail}");
    assert_eq!(detail["attempts"], 0, "fresh budget: {detail}");
    assert_eq!(
        detail["last_error"], SMS_ERROR,
        "the diagnostic survives the retry: {detail}"
    );

    // The row in the database agrees, and the audit row
    // recorded the previous attempts and error.
    let row: (String, i32, Option<String>) = sqlx::query_as(
        "SELECT status, attempts, last_error FROM notifications WHERE id = $1",
    )
    .bind(failed_id)
    .fetch_one(&pool)
    .await
    .expect("retried row");
    assert_eq!(row.0, "pending");
    assert_eq!(row.1, 0);
    assert_eq!(row.2.as_deref(), Some(SMS_ERROR));
    let detail_text: String = sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE action = 'notification.retry' AND target_id = $1",
    )
    .bind(failed_id.to_string())
    .fetch_one(&pool)
    .await
    .expect("retry audit row exists");
    assert!(
        detail_text.contains("\"previous_attempts\": 3"),
        "audit detail: {detail_text}"
    );
    assert!(
        detail_text.contains("sms_not_configured"),
        "audit detail keeps the previous error: {detail_text}"
    );

    // A second retry is now a 409 (the row is pending),
    // and the list summary reflects the move.
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{failed_id}/retry"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "second retry: {body}");
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list after retry: {view}");
    assert_eq!(view["summary"]["failed"], 0, "summary: {view}");
    assert_eq!(view["summary"]["pending"], 2, "summary: {view}");
}
