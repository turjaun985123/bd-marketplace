//! Admin notifications remake, file B: the detail and
//! the gated body read. The detail carries the list
//! fields plus the delivery claim state (with the
//! `stale_sending` flag derived by the metrics'
//! predicate), the payload's safe identifiers and the
//! row's audit history — but never the body and never
//! the payload. The body itself is behind the
//! verifications pattern: POST + a validated reason,
//! the audit row committed BEFORE the body is
//! released, and the audit detail carrying
//! `{reason, kind, status}` only.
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
            eprintln!("DATABASE_URL not set — skipping admin notifications B test");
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
        "adminnotificationsb-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

const STORED_BODY: &str = "GATED BODY TEXT — taka 500, ref PAY-998877";
const SMS_ERROR: &str = "sms_not_configured: no SMS gateway is configured and SMS dev mode is off";

#[tokio::test]
async fn adminnotifications_detail_and_body_gate() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    let admin = login(&app, "01513111111").await;
    promote_admin(&pool, "+8801513111111").await;
    let buyer = login(&app, "01913111111").await;
    let buyer_id = user_id(&pool, "+8801913111111").await;

    // A failed row whose stored body quotes an amount
    // and a reference — the sensitive shape the gate
    // exists for.
    let failed_id = seed_notification(
        &pool, buyer_id, "+8801913111111", "return_refund_done", STORED_BODY,
        json!({ "store_name": "Refund Store", "order_id": "order-b-1", "sub_order_id": "sub-b-1" }),
        "failed", 3, Some(SMS_ERROR), None, false, 30,
    )
    .await;
    // A sending row claimed 30 minutes ago (stale) and
    // one claimed just now (live).
    let stale_id = seed_notification(
        &pool, buyer_id, "+8801913111111", "order_placed", "STALE BODY",
        json!({}), "sending", 1, None, Some(30), false, 20,
    )
    .await;
    let fresh_id = seed_notification(
        &pool, buyer_id, "+8801913111111", "order_placed", "FRESH BODY",
        json!({}), "sending", 1, None, Some(0), false, 10,
    )
    .await;

    // --- Detail: identity, safe payload identifiers,
    // claim state, empty audit history — and no body,
    // no payload, no full phone.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/notifications/{failed_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail: {detail}");
    assert_eq!(detail["kind"], "return_refund_done");
    assert_eq!(detail["recipient_user_id"], buyer_id.to_string());
    assert_eq!(detail["store_name"], "Refund Store");
    assert_eq!(detail["order_id"], "order-b-1");
    assert_eq!(detail["sub_order_id"], "sub-b-1");
    assert_eq!(detail["store_id"], Value::Null);
    assert_eq!(detail["stale_sending"], false);
    assert_eq!(detail["claimed_at"], Value::Null);
    assert_eq!(
        detail["audit_entries"].as_array().map(Vec::len),
        Some(0),
        "no audit history yet: {detail}"
    );
    let raw = detail.to_string();
    assert!(!raw.contains("GATED BODY TEXT"), "no body in detail: {raw}");
    assert!(!raw.contains("PAY-998877"), "no reference in detail: {raw}");
    assert!(!raw.contains("+8801913111111"), "no full phone: {raw}");

    // Stale derivation matches the metrics predicate:
    // old claim = stale, fresh claim = not.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/notifications/{stale_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "stale detail: {detail}");
    assert_eq!(detail["stale_sending"], true, "old claim is stale: {detail}");
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/notifications/{fresh_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "fresh detail: {detail}");
    assert_eq!(detail["stale_sending"], false, "fresh claim is live: {detail}");

    // Missing row 404; non-admin 403.
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/notifications/{}", Uuid::new_v4()),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing detail: {body}");
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/notifications/{failed_id}"),
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer detail: {body}");

    // --- The gated body read.
    // No reason, a too-short reason, and a reason
    // carrying a phone-number run are all 400s — and
    // none of them writes an audit row.
    for input in [
        json!({}),
        json!({ "reason": "ab" }),
        json!({ "reason": "call 01712345678 about this" }),
    ] {
        let (status, body) = call(
            &app,
            Method::POST,
            &format!("/v1/admin/notifications/{failed_id}/body"),
            Some(input.clone()),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{input}: {body}");
        assert!(
            !body.to_string().contains("GATED BODY TEXT"),
            "no body on a refused read: {body}"
        );
    }
    let audit_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log WHERE action = 'notification.view_body'",
    )
    .fetch_one(&pool)
    .await
    .expect("count body-view audit rows");
    assert_eq!(audit_count, 0, "refused reads write no audit");

    // A missing row with a valid reason is a 404 (the
    // lock comes before the audit write).
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{}/body", Uuid::new_v4()),
        Some(json!({ "reason": "buyer dispute over the refund text" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "missing body read: {body}");

    // A valid reason releases the EXACT stored body.
    let (status, view) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{failed_id}/body"),
        Some(json!({ "reason": "buyer dispute over the refund text" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "gated body: {view}");
    assert_eq!(view["body"], STORED_BODY, "the stored body verbatim: {view}");
    assert_eq!(view["kind"], "return_refund_done");

    // The audit row: right action/target, reason and
    // kind/status in the detail — the body and its
    // reference NEVER in the detail.
    let detail_text: String = sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE action = 'notification.view_body' AND target_id = $1",
    )
    .bind(failed_id.to_string())
    .fetch_one(&pool)
    .await
    .expect("body-view audit row exists");
    assert!(
        detail_text.contains("\"kind\": \"return_refund_done\""),
        "audit detail: {detail_text}"
    );
    assert!(
        detail_text.contains("buyer dispute over the refund text"),
        "audit detail carries the reason: {detail_text}"
    );
    assert!(
        !detail_text.contains("GATED BODY TEXT"),
        "audit detail never carries the body: {detail_text}"
    );
    assert!(
        !detail_text.contains("PAY-998877"),
        "audit detail never carries the reference: {detail_text}"
    );

    // And the read now shows in the detail's history.
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/notifications/{failed_id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after read: {detail}");
    let entries = detail["audit_entries"].as_array().expect("audit entries");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["action"], "notification.view_body");
}
