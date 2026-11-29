//! Admin notifications remake, file A: the gates and
//! the list canon. The pre-remake surface was ONE
//! read-only route (status filter + a hard limit); the
//! remake's list is the canon envelope with fail-closed
//! filters and a whole-queue summary, and every admin
//! notification route — reads and the new mutations
//! alike — sits behind the same two gates: a non-admin
//! JWT is a 403, and an API key is a blanket 403 on
//! `/v1/admin/*` even when its owner is an admin.
//!
//! The small helpers are copied from the Wave 9 /
//! Wave 29 tests on purpose, since integration test
//! files stay self-contained. The `call` helper is
//! instrumented (media-remake lesson): a non-JSON
//! response panics with the status and the raw body —
//! extractor rejections are plain text and must be
//! diagnosable, not a bare "response is JSON" failure.
//!
//! Gated on `DATABASE_URL`: skipped (with a printed
//! note) when no database is configured, so a plain
//! local `cargo test` still passes. CI provides a
//! Postgres 16 service and sets `DATABASE_URL`.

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

/// Promote a user to admin by SQL (the platform's only
/// promotion path) — AFTER their first login created
/// the row. The phone is the canonical stored form.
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

/// Mint an API key with a JWT; returns the full key (shown once).
async fn create_key(app: &Router, jwt: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "notifications-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// The id of the user with this canonical phone.
async fn user_id(pool: &PgPool, canonical_phone: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE phone = $1")
        .bind(canonical_phone)
        .fetch_one(pool)
        .await
        .expect("user exists")
}

/// Seed one outbox row directly (the funnels are pinned
/// by their own waves; this surface reads rows). The
/// stored body is a fixture string — the admin list
/// must never contain it.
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
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin notifications test");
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
        "adminnotifications-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

const SMS_ERROR: &str = "sms_not_configured: no SMS gateway is configured and SMS dev mode is off";

#[tokio::test]
async fn adminnotifications_list_and_gates() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: an admin (login BEFORE the SQL promotion),
    // one buyer, one seller (store creation flips the
    // role to seller).
    let admin = login(&app, "01512111111").await;
    promote_admin(&pool, "+8801512111111").await;
    let buyer = login(&app, "01912111111").await;
    let seller = login(&app, "01712111111").await;
    create_store(&app, &seller, "an-store").await;

    let buyer_id = user_id(&pool, "+8801912111111").await;
    let seller_id = user_id(&pool, "+8801712111111").await;

    // Fixtures: five rows across three kinds, four
    // states, two recipients. Bodies are fixture strings
    // the list must never expose.
    seed_notification(
        &pool, buyer_id, "+8801912111111", "order_placed", "FIXTURE-BODY-1",
        json!({ "order_id": "order-xyz-123" }), "pending", 0, None, None, false, 50,
    )
    .await;
    seed_notification(
        &pool, buyer_id, "+8801912111111", "sub_order_delivered", "FIXTURE-BODY-2",
        json!({ "store_name": "Dhaka Gadget" }), "sent", 1, None, None, true, 40,
    )
    .await;
    let failed_id = seed_notification(
        &pool, buyer_id, "+8801912111111", "product_image_removed", "FIXTURE-BODY-3",
        json!({ "store_name": "Dhaka Gadget" }), "failed", 3, Some(SMS_ERROR), None, false, 30,
    )
    .await;
    seed_notification(
        &pool, seller_id, "+8801712111111", "payout_paid", "FIXTURE-BODY-4",
        json!({}), "sent", 1, None, None, false, 20,
    )
    .await;
    seed_notification(
        &pool, seller_id, "+8801712111111", "store_suspended", "FIXTURE-BODY-5",
        json!({ "store_name": "Seller Store" }), "pending", 1, Some(SMS_ERROR), None, false, 10,
    )
    .await;

    // --- Gates: anonymous 401, non-admin 403, API key 403.
    let (status, _) = call(&app, Method::GET, "/v1/admin/notifications", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anon list");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications",
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer list: {body}");
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications",
        None,
        Some(&seller),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller list: {body}");

    let key = create_key(&app, &admin).await;
    let (status, body) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications",
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key list: {body}");
    let (status, body) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/notifications/{failed_id}"),
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key detail: {body}");
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{failed_id}/body"),
        Some(json!({ "reason": "key must never reach the handler" })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key body read: {body}");
    let (status, body) = call(
        &app,
        Method::POST,
        &format!("/v1/admin/notifications/{failed_id}/retry"),
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key retry: {body}");
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/notifications",
        Some(json!({ "audience": "all", "text": "key must never broadcast" })),
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api key broadcast: {body}");

    // --- The list canon.
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "admin list: {view}");
    assert_eq!(view["total"], 5, "total: {view}");
    assert_eq!(view["page"], 1);
    assert_eq!(view["limit"], 20);
    assert_eq!(view["summary"]["pending"], 2, "summary: {view}");
    assert_eq!(view["summary"]["sending"], 0);
    assert_eq!(view["summary"]["sent"], 2);
    assert_eq!(view["summary"]["failed"], 1);
    assert_eq!(view["summary"]["total"], 5);
    // Audiences: 3 users; the admin's own role stays
    // buyer (promotion is is_admin, not role), the
    // seller flipped on store creation.
    assert_eq!(view["summary"]["audiences"]["all"], 3, "audiences: {view}");
    assert_eq!(view["summary"]["audiences"]["buyers"], 2);
    assert_eq!(view["summary"]["audiences"]["sellers"], 1);
    // The kind registry feeds the summary: a recently
    // added kind is present with its label and count.
    let by_kind = view["summary"]["by_kind"].as_array().expect("by_kind list");
    assert_eq!(by_kind.len(), 30, "every registered kind: {view}");
    let image_removed = by_kind
        .iter()
        .find(|entry| entry["kind"] == "product_image_removed")
        .expect("product_image_removed registered");
    assert_eq!(image_removed["total"], 1);
    assert_eq!(image_removed["label_en"], "Product image removed");

    let items = view["items"].as_array().expect("items");
    assert_eq!(items.len(), 5);
    // No body and no full phone anywhere in the list.
    let raw = view.to_string();
    assert!(!raw.contains("FIXTURE-BODY"), "no body in list: {raw}");
    assert!(!raw.contains("+8801912111111"), "no full phone: {raw}");
    assert!(!raw.contains("+8801712111111"), "no full phone: {raw}");
    let failed_item = items
        .iter()
        .find(|item| item["id"] == failed_id.to_string())
        .expect("failed row listed");
    assert_eq!(failed_item["kind_label_en"], "Product image removed");
    assert_eq!(failed_item["recipient_user_id"], buyer_id.to_string());
    assert_eq!(failed_item["recipient_role"], "buyer");
    assert_eq!(failed_item["recipient_name"], Value::Null);
    assert_eq!(failed_item["store_name"], "Dhaka Gadget");
    assert_eq!(failed_item["attempts"], 3);
    assert!(
        failed_item["phone_masked"]
            .as_str()
            .expect("masked")
            .contains('*'),
        "phone masked: {failed_item}"
    );

    // Status filter narrows items/total; the summary
    // stays global (the Wave 29 pin's discipline).
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications?status=failed",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "failed filter: {view}");
    assert_eq!(view["total"], 1);
    assert_eq!(view["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(view["summary"]["pending"], 2, "summary stays global: {view}");

    // Fail-closed filters: unknown values are 400s,
    // never silent empty pages.
    for uri in [
        "/v1/admin/notifications?status=bogus",
        "/v1/admin/notifications?kind=bogus_kind",
        "/v1/admin/notifications?recipient=everybody",
        "/v1/admin/notifications?sort=bogus",
        "/v1/admin/notifications?page=abc",
    ] {
        let (status, body) = call(&app, Method::GET, uri, None, Some(&admin)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
    }

    // The kind filter covers a recently added kind.
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications?kind=product_image_removed",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "kind filter: {view}");
    assert_eq!(view["total"], 1);
    assert_eq!(view["items"][0]["id"], failed_id.to_string());

    // Recipient filter by account role.
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications?recipient=seller",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "recipient filter: {view}");
    assert_eq!(view["total"], 2);

    // Search: the payload's store name, and the LIKE
    // escaping (a bare % must match a literal %, i.e.
    // nothing here — unescaped it would match all 5).
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications?q=dhaka",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "store search: {view}");
    assert_eq!(view["total"], 2);
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications?q=%25",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "escaped search: {view}");
    assert_eq!(view["total"], 0, "% is escaped, not a wildcard: {view}");

    // Sort: most_attempts puts the 3-attempt failure first.
    let (status, view) = call(
        &app,
        Method::GET,
        "/v1/admin/notifications?sort=most_attempts",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "sort: {view}");
    assert_eq!(view["items"][0]["id"], failed_id.to_string());

    // Pagination: three pages, disjoint.
    let mut seen: Vec<String> = Vec::new();
    for page in 1..=3 {
        let (status, view) = call(
            &app,
            Method::GET,
            &format!("/v1/admin/notifications?limit=2&page={page}"),
            None,
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "page {page}: {view}");
        assert_eq!(view["total"], 5);
        for item in view["items"].as_array().expect("page items") {
            let id = item["id"].as_str().expect("id").to_string();
            assert!(!seen.contains(&id), "pages are disjoint: {id}");
            seen.push(id);
        }
    }
    assert_eq!(seen.len(), 5, "all rows across pages");
}
