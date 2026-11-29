//! Admin audit remake, part A: the read gates (anonymous,
//! non-admin, and — for the first time — an admin-minted API
//! key, which the /v1/admin/* blanket refuses), the canonical
//! registry the list now serves (54 actions in 18 families,
//! with `product.takedown` and `shipment.refresh` present —
//! the registry debt five surfaces flagged, closed), the
//! summary over the filtered set, FAIL-CLOSED filter
//! validation (a bogus action/family/target_type/sort, a
//! malformed admin id or date, a backwards range and a
//! non-numeric page are all JSON 400s — never a silent empty
//! or full list), and pagination whose totals agree with the
//! seeded count and whose pages are disjoint.
//!
//! Rows are seeded by REAL admin actions (category creates
//! and a notification broadcast), never hand-inserted.
//!
//! All phone numbers are FRESH to this surface: the OTP
//! throttle counts requests per phone across the whole
//! shared test database.
//!
//! Helpers are copied from the Wave 9 / admin notifications
//! tests on purpose, since integration test files stay
//! self-contained. Gated on `DATABASE_URL`: without it the
//! test skips cleanly so a plain local `cargo test` (no
//! database) still passes. CI provides a Postgres 16 service
//! and sets `DATABASE_URL` for the rust job.

use api::{build_app, run_migrations, AppState};
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

/// Send one JSON request through the router and return
/// (status, body). A non-JSON response (an extractor
/// rejection is plain text) fails with the status and body
/// printed, so the failure names what actually came back.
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
            Err(error) => panic!(
                "response is JSON ({error}); status {status}; body: {}",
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
/// login (login-before-promote; the phone is canonical).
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
        Some(json!({ "name": "audit-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// GET the audit log with a query string; asserts 200.
async fn get_log(app: &Router, admin: &str, query: &str) -> Value {
    let uri = format!("/v1/admin/audit-log?{query}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "audit log ?{query}: {body}");
    body
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin audit test");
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
        "adminaudit-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminaudit_gates_registry_summary_and_fail_closed_filters() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: an admin (login BEFORE the SQL promotion), a
    // plain buyer, and a seller with a store.
    let admin = login(&app, "01317111111").await;
    promote_admin(&pool, "+8801317111111").await;
    let buyer = login(&app, "01417111111").await;
    let seller = login(&app, "01617111111").await;
    create_store(&app, &seller, "aaudit-store").await;

    // 1. Gates: anonymous 401, buyer 403, seller 403 — and
    //    an API key minted BY the admin is refused too (the
    //    /v1/admin/* blanket), the first pin of that gate on
    //    this route.
    let (status, _) = call(&app, Method::GET, "/v1/admin/audit-log", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous audit log");
    let (status, _) = call(&app, Method::GET, "/v1/admin/audit-log", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer audit log");
    let (status, _) = call(&app, Method::GET, "/v1/admin/audit-log", None, Some(&seller)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller audit log");
    let key = create_key(&app, &admin).await;
    let (status, _) = call(&app, Method::GET, "/v1/admin/audit-log", None, Some(&key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key audit log");

    // 2. Seed four rows with REAL admin actions: three
    //    category creates and one notification broadcast.
    for slug in ["aaudit-a", "aaudit-b", "aaudit-c"] {
        let (status, body) = call(
            &app,
            Method::POST,
            "/v1/admin/categories",
            Some(json!({ "slug": slug, "name_en": format!("Audit {slug}") })),
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "create category {slug}: {body}");
    }
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/notifications",
        Some(json!({ "audience": "all", "text": "Audit registry probe" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "broadcast: {body}");

    // 3. The unfiltered list: total agrees with the seeded
    //    count, and the summary serves the WHOLE registry —
    //    54 actions across 18 families, zero-filled — with
    //    the previously unregistered debt actions present.
    let log = get_log(&app, &admin, "").await;
    assert_eq!(log["total"], 4, "seeded total: {log}");
    assert_eq!(log["summary"]["total"], 4, "summary total: {log}");
    let by_action = log["summary"]["by_action"].as_array().expect("by_action");
    assert_eq!(by_action.len(), 54, "registry size: {log}");
    let by_family = log["summary"]["by_family"].as_array().expect("by_family");
    assert_eq!(by_family.len(), 18, "family count: {log}");

    let action_entry = |action: &str| {
        by_action
            .iter()
            .find(|entry| entry["action"] == action)
            .unwrap_or_else(|| panic!("action {action} in the summary"))
            .clone()
    };
    // The debt, closed: both actions are registered now.
    let takedown = action_entry("product.takedown");
    assert_eq!(takedown["family"], "product");
    assert_eq!(takedown["total"], 0);
    assert_eq!(takedown["legacy"], false);
    let refresh = action_entry("shipment.refresh");
    assert_eq!(refresh["family"], "shipment");
    assert_eq!(refresh["total"], 0);
    // Legacy strings are registered AS legacy, never renamed.
    let media_delete = action_entry("media_delete");
    assert_eq!(media_delete["legacy"], true);
    assert_eq!(media_delete["family"], "media");
    // Seeded counts land on the right registry entries.
    assert_eq!(action_entry("category.create")["total"], 3);
    assert_eq!(action_entry("notification.broadcast")["total"], 1);
    let family_total = |family: &str| {
        by_family
            .iter()
            .find(|entry| entry["family"] == family)
            .unwrap_or_else(|| panic!("family {family} in the summary"))["total"]
            .clone()
    };
    assert_eq!(family_total("category"), 3);
    assert_eq!(family_total("notification"), 1);
    assert_eq!(family_total("payout"), 0);
    let by_target = log["summary"]["by_target_type"].as_array().expect("by_target_type");
    let target_total = |target_type: &str| {
        by_target
            .iter()
            .find(|entry| entry["target_type"] == target_type)
            .map(|entry| entry["total"].as_i64().expect("target total"))
    };
    assert_eq!(target_total("category"), Some(3));
    assert_eq!(target_total("notification"), Some(1));

    // 4. Fail-closed filters: every malformed or unknown
    //    value is a JSON 400 with an error message — never a
    //    silent empty page, never the full list.
    for query in [
        "action=bogus.action",
        "action=category.create.extra",
        "family=bogus",
        "target_type=bogus",
        "sort=sideways",
        "admin_id=not-a-uuid",
        "from=2026-13-40",
        "to=not-a-date",
        "from=2026-02-01&to=2026-01-01",
        "page=abc",
        "limit=xyz",
    ] {
        let uri = format!("/v1/admin/audit-log?{query}");
        let (status, body) = call(&app, Method::GET, &uri, None, Some(&admin)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "?{query}: {body}");
        assert!(
            body["error"].as_str().is_some_and(|e| !e.is_empty()),
            "?{query} carries a JSON error: {body}"
        );
    }

    // 5. Pagination: totals agree with the seeded count on
    //    every page, and the two pages are disjoint.
    let page1 = get_log(&app, &admin, "limit=2&page=1").await;
    assert_eq!(page1["total"], 4);
    assert_eq!(page1["page"], 1);
    let ids1: Vec<String> = page1["items"]
        .as_array()
        .expect("page 1 items")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_string())
        .collect();
    assert_eq!(ids1.len(), 2, "page 1 size: {page1}");
    let page2 = get_log(&app, &admin, "limit=2&page=2").await;
    assert_eq!(page2["total"], 4);
    let ids2: Vec<String> = page2["items"]
        .as_array()
        .expect("page 2 items")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_string())
        .collect();
    assert_eq!(ids2.len(), 2, "page 2 size: {page2}");
    assert!(
        ids1.iter().all(|id| !ids2.contains(id)),
        "pages are disjoint: {ids1:?} vs {ids2:?}"
    );

    // 6. The action filter: exactly the three category rows,
    //    each carrying its registry family and labels.
    let filtered = get_log(&app, &admin, "action=category.create").await;
    assert_eq!(filtered["total"], 3, "filtered total: {filtered}");
    // The summary is the WHOLE log's, never the filtered
    // page's (the notifications by-kind rule): under the
    // filter it still totals 4, with the registry counts
    // unchanged.
    assert_eq!(filtered["summary"]["total"], 4);
    for item in filtered["items"].as_array().expect("filtered items") {
        assert_eq!(item["action"], "category.create");
        assert_eq!(item["family"], "category");
        assert_eq!(item["action_label_en"], "Category created");
        assert!(
            item["action_label_bn"].as_str().is_some_and(|s| !s.is_empty()),
            "bangla label present: {item}"
        );
        assert_eq!(item["target_type"], "category");
    }
}
