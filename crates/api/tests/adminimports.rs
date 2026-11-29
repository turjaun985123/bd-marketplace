//! Admin bulk imports remake (surface 23), file A:
//! gates and the list canon.
//! - anonymous 401, buyer/seller 403, and an API key
//!   minted BY an admin refused (403) on BOTH the list
//!   and the detail route (the /v1/admin/* blanket);
//! - the list is the envelope {items, total, page,
//!   limit, summary}: the summary is computed over the
//!   whole queue, with created/updated summed over
//!   REAL runs only (a dry run's would-creates never
//!   count as products) and errors over all runs;
//! - filters fail closed (bogus dry_run / has_errors /
//!   sort / store_id / dates are JSON 400s), the store
//!   filter and the LIKE-escaped search behave, and
//!   pages are disjoint with an agreeing total.
//!
//! Gated on `DATABASE_URL`: with no database the test
//! returns early so a plain local `cargo test` still
//! passes. CI provides a Postgres 16 service.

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

/// Send one JSON request through the router and return
/// (status, body). A non-JSON response (an extractor
/// rejection is plain text) panics with the status and
/// the raw body, so the failure names itself.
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
                "non-JSON response ({status}): {}",
                String::from_utf8_lossy(&bytes)
            ),
        }
    };
    (status, parsed)
}

/// Send one raw CSV body to the bulk-import endpoint
/// (the Wave 57 helper, instrumented like `call`).
async fn call_csv(
    app: &Router,
    uri: &str,
    csv: &str,
    token: &str,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "text/csv")
        .body(Body::from(csv.to_string()))
        .expect("request builds");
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
                "non-JSON response ({status}): {}",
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

/// Login, THEN promote by SQL (login creates the user row).
async fn login_admin(app: &Router, pool: &PgPool, phone: &str) -> String {
    let token = login(app, phone).await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = $1")
        .bind(format!("+880{}", &phone[1..]))
        .execute(pool)
        .await
        .expect("promote admin");
    token
}

/// Mint an API key with a JWT; returns the full key (shown once).
async fn create_key(app: &Router, jwt: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/api-keys",
        Some(json!({ "name": "imports-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    body["key"].as_str().expect("full key once").to_string()
}

/// Build the test app (dev couriers on), or None when no
/// database is configured. Truncates every table EXCEPT
/// `categories` (shared seed — see wave56.rs).
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin imports tests");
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
         payments, order_items, sub_orders, orders, cart_items, carts, \
         buyer_addresses, bulk_imports, \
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
    let state = AppState::new(Some(pool.clone()), "adminimports-test-secret".to_string(), true)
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

/// GET the admin list with a query string; asserts 200.
async fn get_list(app: &Router, admin: &str, query: &str) -> Value {
    let uri = if query.is_empty() {
        "/v1/admin/bulk-imports".to_string()
    } else {
        format!("/v1/admin/bulk-imports?{query}")
    };
    let (status, body) = call(app, Method::GET, &uri, None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "admin list ?{query}: {body}");
    body
}

const HEADER: &str = "sku,title,title_bn,description,price_poisha,compare_at_poisha,stock,weight_grams,status,category_slug,category_label,image_url";

/// One sheet row from its 12 cells (the domain's column
/// order) — no hand-counted commas.
fn row(cells: [&str; 12]) -> String {
    cells.join(",")
}

#[tokio::test]
async fn adminimports_gates_envelope_summary_and_filters() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: two sellers with stores, a plain buyer, an
    // admin (login BEFORE the SQL promotion).
    let seller_a = login(&app, "01761111111").await;
    let store_a = create_store(&app, &seller_a, "aimp-store-a").await;
    let store_a_id = store_a["id"].as_str().expect("store a id").to_string();
    let seller_b = login(&app, "01762222222").await;
    let store_b = create_store(&app, &seller_b, "aimp-store-b").await;
    let store_b_id = store_b["id"].as_str().expect("store b id").to_string();
    let buyer = login(&app, "01763333333").await;
    let admin = login_admin(&app, &pool, "01765555555").await;

    // 1. Gates: anonymous 401, buyer 403, seller 403 —
    //    and an API key minted BY the admin is refused on
    //    both routes (the /v1/admin/* blanket).
    let (status, _) = call(&app, Method::GET, "/v1/admin/bulk-imports", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous list");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/bulk-imports",
        None,
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer list");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/bulk-imports",
        None,
        Some(&seller_a),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller list");
    let key = create_key(&app, &admin).await;
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/bulk-imports",
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key list");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/bulk-imports/00000000-0000-0000-0000-000000000000",
        None,
        Some(&key),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key detail");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/admin/bulk-imports/00000000-0000-0000-0000-000000000000",
        None,
        Some(&seller_a),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller detail");

    // 2. Seed three runs through the real seller
    //    endpoint: store A real (1 created + 1 bad-price
    //    row error), store A dry (1 would-create), store
    //    B real (1 created).
    let sheet_a = [
        HEADER.to_string(),
        row(["A-1", "Alpha Widget", "", "", "10000", "", "1", "", "active", "", "", ""]),
        row(["A-2", "Broken Widget", "", "", "not-a-price", "", "1", "", "active", "", "", ""]),
    ]
    .join("\n");
    let (status, report) = call_csv(
        &app,
        &format!("/v1/seller/products/bulk-import?store_id={store_a_id}"),
        &sheet_a,
        &seller_a,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "store A import: {report}");
    let sheet_a_dry = [
        HEADER.to_string(),
        row(["A-3", "Preview Widget", "", "", "12000", "", "1", "", "active", "", "", ""]),
    ]
    .join("\n");
    let (status, report) = call_csv(
        &app,
        &format!("/v1/seller/products/bulk-import?store_id={store_a_id}&dry_run=true"),
        &sheet_a_dry,
        &seller_a,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "store A dry import: {report}");
    let sheet_b = [
        HEADER.to_string(),
        row(["B-1", "Beta Widget", "", "", "9000", "", "2", "", "active", "", "", ""]),
    ]
    .join("\n");
    let (status, report) = call_csv(
        &app,
        &format!("/v1/seller/products/bulk-import?store_id={store_b_id}"),
        &sheet_b,
        &seller_b,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "store B import: {report}");

    // 3. The envelope and the whole-queue summary,
    //    hand-computed: 3 runs (2 real, 1 dry), 4 rows,
    //    created 2 (REAL runs only — the dry run's
    //    would-create must not count), updated 0,
    //    errors 1, 2 stores, no facebook products.
    let list = get_list(&app, &admin, "").await;
    assert_eq!(list["total"], json!(3), "total: {list}");
    assert_eq!(list["page"], json!(1), "page: {list}");
    let items = list["items"].as_array().expect("items");
    assert_eq!(items.len(), 3, "items: {list}");
    let summary = &list["summary"];
    assert_eq!(summary["runs_total"], json!(3), "summary: {summary}");
    assert_eq!(summary["runs_real"], json!(2), "summary: {summary}");
    assert_eq!(summary["runs_dry"], json!(1), "summary: {summary}");
    assert_eq!(summary["total_rows"], json!(4), "summary: {summary}");
    assert_eq!(summary["created_count"], json!(2), "summary: {summary}");
    assert_eq!(summary["updated_count"], json!(0), "summary: {summary}");
    assert_eq!(summary["error_count"], json!(1), "summary: {summary}");
    assert_eq!(summary["stores_count"], json!(2), "summary: {summary}");
    assert_eq!(summary["facebook_products"], json!(0), "summary: {summary}");
    assert_eq!(summary["facebook_stores"], json!(0), "summary: {summary}");

    // Entry identity: the store A real run carries the
    // actor's user id, an active store status and a
    // masked phone.
    let seller_a_id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM users WHERE phone = $1")
        .bind("+8801761111111")
        .fetch_one(&pool)
        .await
        .expect("seller a id");
    let entry_a = items
        .iter()
        .find(|entry| {
            entry["store_id"].as_str() == Some(store_a_id.as_str())
                && entry["dry_run"] == json!(false)
        })
        .expect("store A real run listed");
    assert_eq!(entry_a["actor_user_id"], json!(seller_a_id.to_string()), "entry: {entry_a}");
    assert_eq!(entry_a["store_status"], json!("active"), "entry: {entry_a}");
    assert_eq!(entry_a["created_count"], json!(1), "entry: {entry_a}");
    assert_eq!(entry_a["error_count"], json!(1), "entry: {entry_a}");
    let masked = entry_a["actor_phone_masked"].as_str().expect("masked phone");
    assert!(masked.contains('*'), "phone masked: {masked}");
    assert!(!masked.contains("01761111111"), "full number never: {masked}");

    // 4. Filters: kind, errors, store, search.
    let dry = get_list(&app, &admin, "dry_run=true").await;
    assert_eq!(dry["total"], json!(1), "dry only: {dry}");
    assert_eq!(dry["items"][0]["dry_run"], json!(true), "dry only: {dry}");
    // The summary never follows the filter.
    assert_eq!(dry["summary"]["runs_total"], json!(3), "summary unfiltered: {dry}");
    let real = get_list(&app, &admin, "dry_run=false").await;
    assert_eq!(real["total"], json!(2), "real only: {real}");
    let with_errors = get_list(&app, &admin, "has_errors=true").await;
    assert_eq!(with_errors["total"], json!(1), "has errors: {with_errors}");
    let no_errors = get_list(&app, &admin, "has_errors=false").await;
    assert_eq!(no_errors["total"], json!(2), "no errors: {no_errors}");
    let by_store = get_list(&app, &admin, &format!("store_id={store_a_id}")).await;
    assert_eq!(by_store["total"], json!(2), "store A runs: {by_store}");
    let unknown_store = get_list(
        &app,
        &admin,
        "store_id=00000000-0000-0000-0000-000000000000",
    )
    .await;
    assert_eq!(unknown_store["total"], json!(0), "unknown store: {unknown_store}");
    let searched = get_list(&app, &admin, "q=aimp-store-b").await;
    assert_eq!(searched["total"], json!(1), "search slug: {searched}");
    // A bare % in the search text is literal, not a
    // wildcard: no store name contains one, so the
    // escaped search finds nothing (an unescaped LIKE
    // would match every store).
    let literal = get_list(&app, &admin, "q=%25").await;
    assert_eq!(literal["total"], json!(0), "literal percent: {literal}");

    // 5. Sort + pagination: oldest first reverses the
    //    walk; pages of 2 are disjoint and cover the 3.
    let oldest = get_list(&app, &admin, "sort=oldest").await;
    let newest_ids: Vec<&str> = items
        .iter()
        .map(|entry| entry["id"].as_str().expect("id"))
        .collect();
    let oldest_ids: Vec<&str> = oldest["items"]
        .as_array()
        .expect("oldest items")
        .iter()
        .map(|entry| entry["id"].as_str().expect("id"))
        .collect();
    let mut reversed = newest_ids.clone();
    reversed.reverse();
    assert_eq!(oldest_ids, reversed, "oldest is newest reversed");
    let page1 = get_list(&app, &admin, "limit=2&page=1").await;
    let page2 = get_list(&app, &admin, "limit=2&page=2").await;
    assert_eq!(page1["items"].as_array().expect("p1").len(), 2, "page 1: {page1}");
    assert_eq!(page2["items"].as_array().expect("p2").len(), 1, "page 2: {page2}");
    assert_eq!(page2["total"], json!(3), "page 2 total: {page2}");
    assert_ne!(
        page1["items"][0]["id"], page2["items"][0]["id"],
        "pages are disjoint"
    );

    // 6. Fail-closed filters: every malformed value is
    //    a JSON 400 with the standard error body, never
    //    a plain-text extractor rejection (the
    //    instrumented `call` panics on non-JSON) and
    //    never a silently wider list.
    for query in [
        "dry_run=maybe",
        "has_errors=yes",
        "sort=random",
        "store_id=not-a-uuid",
        "from=2026-13-40",
        "from=2026-02-01&to=2026-01-01",
        "page=abc",
        "limit=1.5",
    ] {
        let (status, body) = call(
            &app,
            Method::GET,
            &format!("/v1/admin/bulk-imports?{query}"),
            None,
            Some(&admin),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "?{query}: {body}");
        assert!(body["error"].is_string(), "?{query} error body: {body}");
    }
}
