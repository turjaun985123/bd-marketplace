//! Wave 62 integration test: the ACCESS RULE on the
//! styled surface — the layout PUT with styles and new
//! types obeys the Wave 58 branding rule unchanged: an
//! anonymous caller is a 401, a signed-in stranger is a
//! 404 (the store's existence does not leak), a staff
//! member (no manage_marketing) is a 403, and a manager
//! (manage_marketing) CAN save a styled layout. Wave 62
//! widened what a layout can say; it did not widen who
//! may say it.
//!
//! Gated on `DATABASE_URL`: when it is unset the test
//! returns early and passes, so a plain local
//! `cargo test` (no database) still passes. CI provides
//! a Postgres 16 service and sets `DATABASE_URL` for
//! the rust job.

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
use uuid::Uuid;

/// Send one JSON request through the router and return
/// (status, body). A non-JSON body panics WITH the
/// status and the body text.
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
        serde_json::from_slice(&bytes).unwrap_or_else(|_| {
            panic!(
                "response is JSON (status {status}): {}",
                String::from_utf8_lossy(&bytes)
            )
        })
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
            eprintln!("DATABASE_URL not set — skipping Wave 62 integration tests");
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
         buyer_addresses, bulk_imports, store_layouts, storefront_events, \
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
    let state = AppState::new(Some(pool.clone()), "wave62-test-secret".to_string(), true)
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

/// The user id behind a phone number (canonical form),
/// for direct membership fixtures.
async fn user_id(pool: &PgPool, canonical_phone: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE phone = $1")
        .bind(canonical_phone)
        .fetch_one(pool)
        .await
        .expect("user exists")
}

/// Add a team member to a store with a role, directly
/// in SQL (the Wave 58 fixture shape).
async fn add_member(pool: &PgPool, store_id: Uuid, member_id: Uuid, role: &str) {
    sqlx::query("INSERT INTO store_members (store_id, user_id, role) VALUES ($1, $2, $3)")
        .bind(store_id)
        .bind(member_id)
        .bind(role)
        .execute(pool)
        .await
        .expect("member inserted");
}

/// PUT a styled layout for a store via the explicit
/// store scope (the member path).
async fn put_layout_scoped(
    app: &Router,
    token: &str,
    store_id: &str,
    document: Value,
) -> (StatusCode, Value) {
    call(
        app,
        Method::PUT,
        &format!("/v1/seller/store/layout?store_id={store_id}"),
        Some(document),
        Some(token),
    )
    .await
}

/// A small styled layout document.
fn styled_doc() -> Value {
    json!({
        "version": 1,
        "sections": [
            {
                "id": "announce",
                "type": "announcement_bar",
                "config": { "text": "অফার — Offer" },
                "style": { "background_color": "#212121", "text_color": "#ffffff" }
            },
            { "id": "all-products", "type": "product_grid", "config": {} }
        ]
    })
}

#[tokio::test]
async fn wave62_styled_layout_access_rule() {
    let Some((app, pool)) = test_app().await else {
        return;
    };
    let owner = login(&app, "01711111111").await;
    let store = create_store(&app, &owner, "w62-access").await;
    let store_id = store["id"].as_str().expect("store id").to_string();
    let store_uuid = Uuid::parse_str(&store_id).expect("store id is a uuid");

    // Anonymous: 401.
    let (status, _body) = call(
        &app,
        Method::PUT,
        "/v1/seller/store/layout",
        Some(styled_doc()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous PUT refused");

    // A signed-in stranger scoped at the store: 404 —
    // the store does not exist for them.
    let stranger = login(&app, "01799999999").await;
    let (status, _body) = put_layout_scoped(&app, &stranger, &store_id, styled_doc()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "stranger PUT is a 404");

    // Staff (no manage_marketing): 403.
    let staff = login(&app, "01733333333").await;
    let staff_id = user_id(&pool, "+8801733333333").await;
    add_member(&pool, store_uuid, staff_id, "staff").await;
    let (status, _body) = put_layout_scoped(&app, &staff, &store_id, styled_doc()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "staff PUT is a 403");

    // A manager (manage_marketing): the styled layout
    // saves.
    let manager = login(&app, "01744444444").await;
    let manager_id = user_id(&pool, "+8801744444444").await;
    add_member(&pool, store_uuid, manager_id, "manager").await;
    let (status, body) = put_layout_scoped(&app, &manager, &store_id, styled_doc()).await;
    assert_eq!(status, StatusCode::OK, "manager PUT saves: {body}");
    let announce = body["sections"]
        .as_array()
        .expect("sections")
        .iter()
        .find(|section| section["id"] == json!("announce"))
        .expect("announce saved");
    assert_eq!(
        announce["style"]["background_color"],
        json!("#212121"),
        "the manager's style landed, normalised"
    );
}
