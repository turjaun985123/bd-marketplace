//! Admin users remake, file B: the rebuilt list's filters,
//! sorts, pagination and search discipline over a five-user
//! platform (two admins, one seller with a store, two plain
//! buyers).
//!
//! Pins: every filter (role / is_admin / has_store / risk)
//! and its fail-closed 400 for an unknown value; the sort
//! pair as exact reverses of each other (the id tiebreaker
//! makes both orders total, so the pin holds regardless of
//! timestamp ties) plus the unknown-sort 400; pagination as
//! a partition of the whole set; the summary's byte-identity
//! under a filter (whole-queue canon: a summary is never
//! filter-shaped); and the phone-discipline search — an
//! exact phone hits in the local, canonical and
//! Bengali-digit forms, a substring MISSES, `q=%` matches
//! nothing (never an oracle), and a user-id prefix hits.
//!
//! The small helpers are copied from the Wave 9 / admin
//! returns tests on purpose. Gated on `DATABASE_URL`.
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

/// Login, then promote to admin by SQL (the only way) —
/// promotion always AFTER login, matched on the canonical
/// +880 phone form stored on the user row.
async fn make_admin(
    app: &Router,
    pool: &PgPool,
    phone_local: &str,
    phone_canonical: &str,
) -> String {
    let token = login(app, phone_local).await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(phone_canonical)
        .execute(pool)
        .await
        .expect("promote admin");
    token
}

/// The caller's own user id, via /v1/auth/me.
async fn me_id(app: &Router, token: &str) -> String {
    let (status, body) = call(app, Method::GET, "/v1/auth/me", None, Some(token)).await;
    assert_eq!(status, StatusCode::OK, "me: {body}");
    body["id"].as_str().expect("user id").to_string()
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

/// GET the admin user list with a raw query string; returns the body.
async fn admin_list(app: &Router, admin: &str, qs: &str) -> Value {
    let uri = format!("/v1/admin/users?{qs}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list {qs}: {body}");
    body
}

/// GET the admin user list expecting a 400.
async fn admin_list_400(app: &Router, admin: &str, qs: &str) {
    let uri = format!("/v1/admin/users?{qs}");
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "admin list {qs}: {body}");
}

/// The ids of a list body, in response order.
fn list_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_string())
        .collect()
}

/// The ids of a list body as a sorted set (order-free compare).
fn list_id_set(body: &Value) -> Vec<String> {
    let mut ids = list_ids(body);
    ids.sort();
    ids
}

/// Clean slate so the test is re-runnable against the same
/// database (the admin returns superset list — it MUST
/// include `otp_request_log`: the Wave 28 OTP throttle
/// counts from that table across the shared test DB).
async fn truncate(pool: &PgPool) {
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
    .execute(pool)
    .await
    .expect("truncate tables");
}

/// Connect + migrate, or `None` when DATABASE_URL is unset
/// (a plain local run still passes; CI provides Postgres).
async fn test_pool() -> Option<PgPool> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin users test");
            return None;
        }
    };
    let pool = PgPool::connect(&database_url)
        .await
        .expect("connect to test database");
    run_migrations(&pool).await.expect("migrations run");
    Some(pool)
}

/// The dev app: SMS dev mode (OTP login) and courier dev
/// mode on, NO payments config.
fn dev_app(pool: &PgPool, secret: &str) -> Router {
    let state = AppState::new(Some(pool.clone()), secret.to_string(), true)
        .with_couriers_config(CouriersConfig {
            dev_mode: true,
            ..CouriersConfig::default()
        });
    build_app(state)
}

#[tokio::test]
async fn admin_users_filters_sorts_pagination_and_search() {
    let Some(pool) = test_pool().await else {
        return;
    };
    truncate(&pool).await;
    let app = dev_app(&pool, "admin-users-b-secret");

    // Fixtures: two admins, one seller with a store, two
    // plain buyers — five users in total.
    let admin = make_admin(&app, &pool, "01711111111", "+8801711111111").await;
    let admin2 = make_admin(&app, &pool, "01855555555", "+8801855555555").await;
    let seller = login(&app, "01722222222").await;
    let _store_id = create_store(&app, &seller, "users-beta").await;
    let buyer = login(&app, "01644444444").await;
    let buyer2 = login(&app, "01933333333").await;

    let admin_id = me_id(&app, &admin).await;
    let admin2_id = me_id(&app, &admin2).await;
    let seller_id = me_id(&app, &seller).await;
    let buyer_id = me_id(&app, &buyer).await;
    let buyer2_id = me_id(&app, &buyer2).await;
    let mut all_ids = vec![
        admin_id.clone(),
        admin2_id.clone(),
        seller_id.clone(),
        buyer_id.clone(),
        buyer2_id.clone(),
    ];
    all_ids.sort();

    // 1. Filters partition the population exactly.
    let by_role = admin_list(&app, &admin, "role=seller").await;
    assert_eq!(list_ids(&by_role), vec![seller_id.clone()], "role=seller: {by_role}");
    let by_role = admin_list(&app, &admin, "role=buyer").await;
    let mut expected = vec![
        admin_id.clone(),
        admin2_id.clone(),
        buyer_id.clone(),
        buyer2_id.clone(),
    ];
    expected.sort();
    assert_eq!(list_id_set(&by_role), expected, "role=buyer: {by_role}");
    let by_flag = admin_list(&app, &admin, "is_admin=true").await;
    let mut expected = vec![admin_id.clone(), admin2_id.clone()];
    expected.sort();
    assert_eq!(list_id_set(&by_flag), expected, "is_admin=true: {by_flag}");
    let by_flag = admin_list(&app, &admin, "is_admin=false").await;
    assert_eq!(by_flag["total"], 3, "is_admin=false: {by_flag}");
    let by_store = admin_list(&app, &admin, "has_store=true").await;
    assert_eq!(list_ids(&by_store), vec![seller_id.clone()], "has_store: {by_store}");
    let by_store = admin_list(&app, &admin, "has_store=false").await;
    assert_eq!(by_store["total"], 4, "has_store=false: {by_store}");
    let by_risk = admin_list(&app, &admin, "risk=requires_advance").await;
    assert_eq!(by_risk["total"], 0, "risk filter, empty population: {by_risk}");

    // Unknown filter values are fail-closed 400s.
    admin_list_400(&app, &admin, "role=admin").await;
    admin_list_400(&app, &admin, "is_admin=yes").await;
    admin_list_400(&app, &admin, "has_store=1").await;
    admin_list_400(&app, &admin, "risk=high").await;
    admin_list_400(&app, &admin, "sort=spend_desc").await;

    // 2. The summary is whole-queue: byte-identical under a
    // filter that shrinks the page to one row.
    let unfiltered = admin_list(&app, &admin, "").await;
    assert_eq!(unfiltered["total"], 5);
    let filtered = admin_list(&app, &admin, "role=seller").await;
    assert_eq!(filtered["total"], 1);
    assert_eq!(
        filtered["summary"], unfiltered["summary"],
        "summary must not be filter-shaped"
    );
    assert_eq!(unfiltered["summary"]["total_users"], 5);
    assert_eq!(unfiltered["summary"]["admins"], 2);
    assert_eq!(unfiltered["summary"]["store_owners"], 1);

    // 3. Sorts: newest and oldest are exact reverses (both
    // orders are total via the id tiebreaker).
    let newest = admin_list(&app, &admin, "sort=newest&limit=100").await;
    let oldest = admin_list(&app, &admin, "sort=oldest&limit=100").await;
    let newest_ids = list_ids(&newest);
    let mut reversed = list_ids(&oldest);
    reversed.reverse();
    assert_eq!(newest_ids, reversed, "sort reversal");
    assert_eq!(list_id_set(&newest), all_ids, "sort covers all");

    // 4. Pagination partitions the set: pages of 2 walk all
    // five users exactly once.
    let mut walked: Vec<String> = Vec::new();
    for page in 1..=3 {
        let body = admin_list(&app, &admin, &format!("limit=2&page={page}")).await;
        walked.extend(list_ids(&body));
    }
    walked.sort();
    assert_eq!(walked, all_ids, "pagination partition");

    // 5. Search discipline. The exact phone hits in every
    // typed form: local, canonical (+ percent-encoded), and
    // Bengali digits (percent-encoded UTF-8).
    let by_local = admin_list(&app, &admin, "q=01722222222").await;
    assert_eq!(list_ids(&by_local), vec![seller_id.clone()], "local: {by_local}");
    let by_canonical = admin_list(&app, &admin, "q=%2B8801722222222").await;
    assert_eq!(
        list_ids(&by_canonical),
        vec![seller_id.clone()],
        "canonical: {by_canonical}"
    );
    let by_bengali = admin_list(
        &app,
        &admin,
        "q=%E0%A7%A6%E0%A7%A7%E0%A7%AD%E0%A7%A8%E0%A7%A8%E0%A7%A8%E0%A7%A8%E0%A7%A8%E0%A7%A8%E0%A7%A8%E0%A7%A8",
    )
    .await;
    assert_eq!(
        list_ids(&by_bengali),
        vec![seller_id.clone()],
        "bengali digits: {by_bengali}"
    );

    // A substring of the phone MISSES (no oracle), a phone
    // prefix misses, and `q=%` matches nothing.
    let substring = admin_list(&app, &admin, "q=7222222").await;
    assert_eq!(substring["total"], 0, "substring must miss: {substring}");
    let prefix = admin_list(&app, &admin, "q=0172222222").await;
    assert_eq!(prefix["total"], 0, "phone prefix must miss: {prefix}");
    let wildcard = admin_list(&app, &admin, "q=%25").await;
    assert_eq!(wildcard["total"], 0, "q=% must match nothing: {wildcard}");
    let nonsense = admin_list(&app, &admin, "q=hello").await;
    assert_eq!(nonsense["total"], 0, "non-phone text: {nonsense}");

    // A user-id prefix of at least 4 hex chars hits.
    let id_prefix = &seller_id[..8];
    let by_id = admin_list(&app, &admin, &format!("q={id_prefix}")).await;
    assert_eq!(list_ids(&by_id), vec![seller_id.clone()], "id prefix: {by_id}");
}
