//! Admin collections remake, file B: the audit discipline
//! — exactly ONE audit row per mutation, in the mutation's
//! own transaction, with the registered detail shapes —
//! plus the mutation canon around it: a no-op PATCH is a
//! 409 that writes nothing (no audit row, no `updated_at`
//! bump), a duplicate slug on create and a colliding slug
//! on rename are both 409s, and the delete snapshot
//! carries the member count and the lifetime view count
//! snapshotted before the row went away.
//!
//! Gated on `DATABASE_URL`: skips (passes) when unset/empty,
//! so a plain local `cargo test` (no database) still
//! passes. CI provides a Postgres 16 service and sets
//! `DATABASE_URL` for the rust job.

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

/// Create one store as the seller; returns the store id.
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

/// Create one active product; returns the product id.
async fn create_product(app: &Router, token: &str, store_id: &str, title: &str) -> String {
    let (status, body) = call(
        app,
        Method::POST,
        "/v1/products",
        Some(json!({
            "store_id": store_id,
            "title": title,
            "price_poisha": 50_000,
            "stock": 5,
            "status": "active"
        })),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create product {title}: {body}");
    body["id"].as_str().expect("product id").to_string()
}

/// How many audit rows exist for one collection + action.
async fn audit_count(pool: &PgPool, collection_id: &str, action: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE target_type = 'collection' AND target_id = $1 AND action = $2",
    )
    .bind(collection_id)
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("count audit rows")
}

/// The detail text of the LATEST audit row for a
/// collection+action (jsonb renders with a space after
/// each colon).
async fn audit_detail(pool: &PgPool, collection_id: &str, action: &str) -> String {
    sqlx::query_scalar(
        "SELECT detail::text FROM admin_audit_log \
         WHERE target_type = 'collection' AND target_id = $1 AND action = $2 \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(collection_id)
    .bind(action)
    .fetch_one(pool)
    .await
    .expect("read audit detail")
}

#[tokio::test]
async fn admincollections_audit_discipline_and_noop_conflict() {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin collections test B");
            return;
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
         gift_card_ledger, gift_cards, \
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
    let state = AppState::new(Some(pool.clone()), "admincollectionsb-test-secret".to_string(), true)
        .with_couriers_config(dev_couriers);
    let app = build_app(state);

    // The cast: login BEFORE the SQL promotion (the canon).
    let admin = login(&app, "01711111111").await;
    sqlx::query("UPDATE users SET is_admin = true WHERE phone = '+8801711111111'")
        .execute(&pool)
        .await
        .expect("promote admin");
    let buyer = login(&app, "01999999999").await;
    let seller = login(&app, "01799999999").await;

    // ------------------------------------------------------------------
    // 1. Create: exactly one collection.create row with the
    //    identity snapshot.
    // ------------------------------------------------------------------
    let (status, created) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "audit-shelf", "title": "Audit Shelf", "position": 3 })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create: {created}");
    let id = created["id"].as_str().expect("collection id").to_string();
    assert_eq!(audit_count(&pool, &id, "collection.create").await, 1, "one create row");
    let detail = audit_detail(&pool, &id, "collection.create").await;
    assert!(detail.contains("\"slug\": \"audit-shelf\""), "create snapshot slug: {detail}");
    assert!(detail.contains("\"position\": 3"), "create snapshot position: {detail}");

    // A duplicate slug is a 409 and writes no second row
    // for anyone.
    let (status, _) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "audit-shelf", "title": "Copycat" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "duplicate slug refused");
    let create_rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log WHERE action = 'collection.create'",
    )
    .fetch_one(&pool)
    .await
    .expect("count create rows");
    assert_eq!(create_rows, 1, "the refused create wrote no audit row");

    // A missing title reaches validation as a JSON 400
    // (the Option-typed input), not an extractor rejection.
    let (status, body) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "no-title-shelf" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "missing title is a 400: {body}");
    assert!(body["error"].is_string(), "the 400 is the JSON error shape: {body}");

    // ------------------------------------------------------------------
    // 2. Update: one collection.update row naming the
    //    changed keys; a no-op patch is a 409 that writes
    //    NOTHING; a colliding rename is a 409 too.
    // ------------------------------------------------------------------
    let (status, before) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail before: {before}");
    let updated_at_before = before["updated_at"].as_str().expect("updated_at").to_string();

    let (status, updated) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/collections/{id}"),
        Some(json!({ "title": "Audit Shelf Renamed" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch title: {updated}");
    assert_eq!(updated["title"], "Audit Shelf Renamed", "the patch landed");
    assert_eq!(audit_count(&pool, &id, "collection.update").await, 1, "one update row");
    let detail = audit_detail(&pool, &id, "collection.update").await;
    assert!(
        detail.contains("\"changed_keys\": [\"title\"]"),
        "update detail names the key: {detail}"
    );

    // The identical patch again: a no-op — 409, no new
    // audit row, no updated_at bump.
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/collections/{id}"),
        Some(json!({ "title": "Audit Shelf Renamed" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "no-op patch refused");
    assert_eq!(
        audit_count(&pool, &id, "collection.update").await,
        1,
        "the no-op wrote no audit row"
    );
    let (status, after) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after: {after}");
    assert_ne!(
        after["updated_at"].as_str().expect("updated_at"),
        updated_at_before,
        "the real patch DID bump updated_at (control)"
    );
    let updated_at_after_real = after["updated_at"].as_str().expect("updated_at").to_string();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/collections/{id}"),
        Some(json!({ "title": "  Audit Shelf Renamed  " })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "a padding-only resend is also a no-op");
    let (status, after2) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail after2: {after2}");
    assert_eq!(
        after2["updated_at"].as_str().expect("updated_at"),
        updated_at_after_real,
        "the no-op did not bump updated_at"
    );

    // A second collection, then a rename into its slug:
    // the same 409 as a colliding create, no audit row.
    let (status, other) = call(
        &app,
        Method::POST,
        "/v1/admin/collections",
        Some(json!({ "slug": "other-shelf", "title": "Other Shelf" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create other: {other}");
    let other_id = other["id"].as_str().expect("other id").to_string();
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/collections/{id}"),
        Some(json!({ "slug": "other-shelf" })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "colliding rename refused");
    assert_eq!(
        audit_count(&pool, &id, "collection.update").await,
        1,
        "the refused rename wrote no audit row"
    );

    // A refused caller writes nothing either.
    let (status, _) = call(
        &app,
        Method::PATCH,
        &format!("/v1/admin/collections/{other_id}"),
        Some(json!({ "title": "Buyer Rename" })),
        Some(&buyer),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer patch refused");
    assert_eq!(
        audit_count(&pool, &other_id, "collection.update").await,
        0,
        "the refused patch wrote no audit row"
    );

    // ------------------------------------------------------------------
    // 3. Membership writes: one collection.set_products row
    //    per replace, carrying both counts.
    // ------------------------------------------------------------------
    let store_id = create_store(&app, &seller, "audit-store").await;
    let p1 = create_product(&app, &seller, &store_id, "Audit Product One").await;
    let p2 = create_product(&app, &seller, &store_id, "Audit Product Two").await;

    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": [p1] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "first membership write");
    assert_eq!(
        audit_count(&pool, &id, "collection.set_products").await,
        1,
        "one set_products row"
    );
    let detail = audit_detail(&pool, &id, "collection.set_products").await;
    assert!(detail.contains("\"product_count\": 1"), "new count: {detail}");
    assert!(
        detail.contains("\"previous_product_count\": 0"),
        "previous count: {detail}"
    );

    let (status, _) = call(
        &app,
        Method::PUT,
        &format!("/v1/admin/collections/{id}/products"),
        Some(json!({ "product_ids": [p1, p2] })),
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "second membership write");
    assert_eq!(
        audit_count(&pool, &id, "collection.set_products").await,
        2,
        "one row per replace"
    );
    let detail = audit_detail(&pool, &id, "collection.set_products").await;
    assert!(detail.contains("\"product_count\": 2"), "new count: {detail}");
    assert!(
        detail.contains("\"previous_product_count\": 1"),
        "previous count: {detail}"
    );

    // ------------------------------------------------------------------
    // 4. Views, then the delete: the snapshot carries the
    //    member count and the lifetime view count.
    // ------------------------------------------------------------------
    for _ in 0..2 {
        let (status, body) = call(
            &app,
            Method::POST,
            "/v1/merch/events",
            Some(json!({ "kind": "collection_view", "target_id": id })),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "record view: {body}");
    }
    let (status, detail) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "detail with views: {detail}");
    assert_eq!(detail["views_total"], 2, "both view events counted: {detail}");
    assert_eq!(detail["views_today"], 2, "both are today's: {detail}");

    let (status, _) = call(
        &app,
        Method::DELETE,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "delete");
    assert_eq!(audit_count(&pool, &id, "collection.delete").await, 1, "one delete row");
    let detail = audit_detail(&pool, &id, "collection.delete").await;
    assert!(detail.contains("\"slug\": \"audit-shelf\""), "delete snapshot slug: {detail}");
    assert!(detail.contains("\"product_count\": 2"), "delete snapshot members: {detail}");
    assert!(
        detail.contains("\"collection_views_total\": 2"),
        "delete snapshot views: {detail}"
    );

    let (status, _) = call(
        &app,
        Method::GET,
        &format!("/v1/admin/collections/{id}"),
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the deleted collection is gone");
    let (status, _) = call(
        &app,
        Method::GET,
        "/v1/collections/audit-shelf",
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the public landing is gone too");
    // The events survive (append-only): the summary's
    // lifetime count still includes the deleted collection.
    let (status, list) = call(
        &app,
        Method::GET,
        "/v1/admin/collections",
        None,
        Some(&admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "list after delete: {list}");
    assert_eq!(
        list["summary"]["collection_views_total"], 2,
        "deleted collections' views stay in the lifetime total: {list}"
    );
}
