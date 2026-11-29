//! Admin settings remake: the gates on GET/PUT
//! /v1/admin/settings (anonymous 401, buyer/seller 403, an
//! admin-minted API key 403), the effective defaults for
//! all 24 tunable keys with every source "default", the
//! no-op rules (an empty patch and a patch whose values
//! equal the values in force are both 409, write no row
//! and no audit row), the diff rule (a provided-but-equal
//! field is neither saved nor audited), the audit detail's
//! old-to-new `changes` contract, the newly exposed keys
//! (fulfillment SLA, shipment aged thresholds, gift-card
//! validity) being writable and validated, and the bounds
//! (every out-of-range value is a 400 with nothing stored,
//! including a mixed valid/invalid patch).
//!
//! Gated on `DATABASE_URL`: without it the test returns
//! early, so a plain local `cargo test` (no database)
//! still passes. CI provides a Postgres 16 service and
//! sets `DATABASE_URL` for the rust job.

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
        Some(json!({ "name": "settings-test", "scopes": ["read", "write"], "expires_in_days": null })),
        Some(jwt),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create api key: {body}");
    let key = body["key"].as_str().expect("full key once").to_string();
    assert!(key.starts_with("bdm_live_"), "key shape: {key}");
    key
}

/// GET the settings.update audit rows; asserts 200.
async fn get_settings_log(app: &Router, admin: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        "/v1/admin/audit-log?action=settings.update",
        None,
        Some(admin),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "settings audit log: {body}");
    body
}

/// PUT a settings patch; returns (status, body).
async fn put_settings(app: &Router, token: &str, patch: Value) -> (StatusCode, Value) {
    call(
        app,
        Method::PUT,
        "/v1/admin/settings",
        Some(patch),
        Some(token),
    )
    .await
}

/// GET the settings as the admin; asserts 200.
async fn get_settings(app: &Router, admin: &str) -> Value {
    let (status, body) = call(app, Method::GET, "/v1/admin/settings", None, Some(admin)).await;
    assert_eq!(status, StatusCode::OK, "get settings: {body}");
    body
}

/// Build the test app (SMS dev mode on), or None when no
/// database is configured. Truncates the shared tables.
async fn test_app() -> Option<(Router, PgPool)> {
    let database_url = match std::env::var("DATABASE_URL") {
        Ok(url) if !url.is_empty() => url,
        _ => {
            eprintln!("DATABASE_URL not set — skipping admin settings test");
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
        "adminsettings-test-secret".to_string(),
        true,
    );
    Some((build_app(state), pool))
}

#[tokio::test]
async fn adminsettings_gates_defaults_sources_noop_and_bounds() {
    let Some((app, pool)) = test_app().await else {
        return;
    };

    // Cast: an admin (login BEFORE the SQL promotion), a
    // plain buyer, and a seller with a store.
    let admin = login(&app, "01713000101").await;
    promote_admin(&pool, "+8801713000101").await;
    let buyer = login(&app, "01713000102").await;
    let seller = login(&app, "01713000103").await;
    create_store(&app, &seller, "asettings-store").await;

    // 1. Gates on both verbs: anonymous 401, buyer 403,
    //    seller 403, and an API key minted BY the admin is
    //    refused too (the /v1/admin/* blanket rule).
    let (status, _) = call(&app, Method::GET, "/v1/admin/settings", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "anonymous settings read");
    let (status, _) = call(&app, Method::GET, "/v1/admin/settings", None, Some(&buyer)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer settings read");
    let (status, _) = call(&app, Method::GET, "/v1/admin/settings", None, Some(&seller)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller settings read");
    let (status, _) = put_settings(&app, &buyer, json!({ "commission_bps": 900 })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "buyer settings write");
    let (status, _) = put_settings(&app, &seller, json!({ "commission_bps": 900 })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "seller settings write");
    let key = create_key(&app, &admin).await;
    let (status, _) = call(&app, Method::GET, "/v1/admin/settings", None, Some(&key)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key settings read");
    let (status, _) = put_settings(&app, &key, json!({ "commission_bps": 900 })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "api-key settings write");

    // 2. Defaults: all 24 keys at their built-in values,
    //    every source "default".
    let settings = get_settings(&app, &admin).await;
    assert_eq!(settings["commission_bps"], 800);
    assert_eq!(settings["min_payout_poisha"], 50_000);
    assert_eq!(settings["advance_percent_bps"], 2_000);
    assert_eq!(settings["advance_threshold_poisha"], 200_000);
    assert_eq!(settings["kyc_payout_gate"], false);
    assert_eq!(settings["promotion_price_per_day_poisha"], 10_000);
    assert_eq!(settings["subscription_price_pro_poisha"], 49_900);
    assert_eq!(settings["subscription_price_business_poisha"], 149_900);
    assert_eq!(settings["plan_free_product_cap"], 50);
    assert_eq!(settings["media_max_images_per_product"], 12);
    assert_eq!(settings["media_store_quota_mb"], 500);
    assert_eq!(settings["delivery_days_inside_dhaka"], json!([1, 2]));
    assert_eq!(settings["delivery_days_dhaka_suburb"], json!([2, 3]));
    assert_eq!(settings["delivery_days_outside_dhaka"], json!([3, 5]));
    assert_eq!(settings["fulfillment_confirm_sla_hours"], 24);
    assert_eq!(settings["fulfillment_ship_sla_hours"], 48);
    assert_eq!(settings["shipment_aged_created_hours"], 24);
    assert_eq!(settings["shipment_aged_picked_up_hours"], 48);
    assert_eq!(settings["shipment_aged_in_transit_hours"], 72);
    assert_eq!(settings["shipment_aged_out_for_delivery_hours"], 24);
    assert_eq!(settings["shipment_aged_partial_delivered_hours"], 48);
    assert_eq!(settings["shipment_aged_return_in_transit_hours"], 72);
    assert_eq!(settings["shipment_aged_unknown_hours"], 24);
    assert_eq!(settings["gift_card_default_validity_days"], 365);
    assert_eq!(settings["platform_name"], "BD Marketplace");
    for field in [
        "commission_bps",
        "min_payout_poisha",
        "kyc_payout_gate",
        "subscription_price_pro_poisha",
        "plan_free_product_cap",
        "delivery_days_inside_dhaka",
        "fulfillment_confirm_sla_hours",
        "shipment_aged_created_hours",
        "gift_card_default_validity_days",
    ] {
        assert_eq!(
            settings["sources"][field], "default",
            "source of {field} before any write"
        );
    }

    // 3. No-op rules: an empty patch and a patch equal to
    //    the value in force are both 409, insert no row
    //    and write no audit row.
    let (status, _) = put_settings(&app, &admin, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "empty patch is a no-op refusal");
    let (status, _) = put_settings(&app, &admin, json!({ "commission_bps": 800 })).await;
    assert_eq!(status, StatusCode::CONFLICT, "equal-to-default patch refused");
    let rows: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM platform_settings WHERE key = 'commission_bps'",
    )
    .fetch_one(&pool)
    .await
    .expect("count commission rows");
    assert_eq!(rows, 0, "a refused no-op inserts no settings row");
    let log = get_settings_log(&app, &admin).await;
    assert_eq!(log["total"], 0, "a refused no-op writes no audit row: {log}");

    // 4. The diff rule: commission changes, min_payout is
    //    provided but equal — only the real change is
    //    saved and audited, with old and new values.
    let (status, updated) = put_settings(
        &app,
        &admin,
        json!({ "commission_bps": 1000, "min_payout_poisha": 50_000 }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "real change saves: {updated}");
    assert_eq!(updated["commission_bps"], 1000);
    assert_eq!(updated["sources"]["commission_bps"], "stored");
    assert_eq!(updated["sources"]["min_payout_poisha"], "default");
    let log = get_settings_log(&app, &admin).await;
    assert_eq!(log["total"], 1, "one audit row for the save: {log}");
    let detail = &log["items"][0]["detail"];
    assert_eq!(
        detail["changed_keys"],
        json!(["commission_bps"]),
        "only the truly-changed key is named: {detail}"
    );
    assert_eq!(detail["changes"]["commission_bps"]["from"], 800);
    assert_eq!(detail["changes"]["commission_bps"]["to"], 1000);
    assert!(
        detail["changes"].get("min_payout_poisha").is_none(),
        "the equal field is not in the changes map: {detail}"
    );

    // 5. The formerly SQL-only keys are writable through
    //    the endpoint, audited under the same action.
    let (status, updated) = put_settings(
        &app,
        &admin,
        json!({
            "gift_card_default_validity_days": 30,
            "fulfillment_confirm_sla_hours": 12,
            "shipment_aged_in_transit_hours": 100
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "hidden keys save: {updated}");
    assert_eq!(updated["gift_card_default_validity_days"], 30);
    assert_eq!(updated["fulfillment_confirm_sla_hours"], 12);
    assert_eq!(updated["shipment_aged_in_transit_hours"], 100);
    assert_eq!(updated["sources"]["gift_card_default_validity_days"], "stored");
    assert_eq!(updated["sources"]["fulfillment_confirm_sla_hours"], "stored");
    let log = get_settings_log(&app, &admin).await;
    assert_eq!(log["total"], 2, "second audit row: {log}");
    let detail = &log["items"][0]["detail"];
    assert_eq!(
        detail["changed_keys"],
        json!([
            "fulfillment_confirm_sla_hours",
            "shipment_aged_in_transit_hours",
            "gift_card_default_validity_days"
        ]),
        "the hidden keys audit under settings.update: {detail}"
    );
    assert_eq!(detail["changes"]["gift_card_default_validity_days"]["from"], 365);
    assert_eq!(detail["changes"]["gift_card_default_validity_days"]["to"], 30);

    // 6. The KYC gate diffs as a boolean.
    let (status, updated) = put_settings(&app, &admin, json!({ "kyc_payout_gate": true })).await;
    assert_eq!(status, StatusCode::OK, "kyc flip saves: {updated}");
    assert_eq!(updated["kyc_payout_gate"], true);
    let log = get_settings_log(&app, &admin).await;
    assert_eq!(log["total"], 3, "third audit row: {log}");
    let detail = &log["items"][0]["detail"];
    assert_eq!(detail["changes"]["kyc_payout_gate"]["from"], false);
    assert_eq!(detail["changes"]["kyc_payout_gate"]["to"], true);
    let (status, _) = put_settings(&app, &admin, json!({ "kyc_payout_gate": true })).await;
    assert_eq!(status, StatusCode::CONFLICT, "re-saving the same gate state is a no-op");

    // 7. Bounds: every out-of-range value is a 400, and a
    //    mixed valid/invalid patch saves nothing at all.
    for (patch, label) in [
        (json!({ "commission_bps": 3001 }), "commission above the cap"),
        (json!({ "commission_bps": -1 }), "negative commission"),
        (json!({ "min_payout_poisha": -1 }), "negative min payout"),
        (json!({ "min_payout_poisha": 10_000_001 }), "min payout above the cap"),
        (json!({ "advance_percent_bps": 10_001 }), "advance above 100%"),
        (json!({ "advance_threshold_poisha": -1 }), "negative advance threshold"),
        (json!({ "promotion_price_per_day_poisha": 0 }), "zero promotion price"),
        (json!({ "subscription_price_pro_poisha": 0 }), "zero subscription price"),
        (json!({ "plan_free_product_cap": -1 }), "negative free cap"),
        (json!({ "media_max_images_per_product": 0 }), "zero image cap"),
        (json!({ "media_max_images_per_product": 51 }), "image cap above 50"),
        (json!({ "media_store_quota_mb": 9 }), "quota below 10 MB"),
        (json!({ "fulfillment_confirm_sla_hours": 0 }), "zero confirm SLA"),
        (json!({ "fulfillment_ship_sla_hours": 721 }), "ship SLA above 720"),
        (json!({ "shipment_aged_unknown_hours": 721 }), "aged threshold above 720"),
        (json!({ "gift_card_default_validity_days": 0 }), "zero gift validity"),
        (json!({ "gift_card_default_validity_days": 3651 }), "gift validity above 3650"),
        (json!({ "delivery_days_inside_dhaka": [9, 2] }), "inverted delivery range"),
        (json!({ "delivery_days_inside_dhaka": [0, 31] }), "delivery range above 30"),
    ] {
        let (status, body) = put_settings(&app, &admin, patch).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {body}");
    }
    let (status, _) = put_settings(
        &app,
        &admin,
        json!({ "advance_percent_bps": 2500, "commission_bps": 99_999 }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "mixed patch refused whole");
    let settings = get_settings(&app, &admin).await;
    assert_eq!(settings["commission_bps"], 1000, "commission unmoved by refused patches");
    assert_eq!(settings["advance_percent_bps"], 2_000, "the valid half of a refused patch is not saved");
    assert_eq!(settings["gift_card_default_validity_days"], 30);
    let log = get_settings_log(&app, &admin).await;
    assert_eq!(log["total"], 3, "refused patches write no audit rows: {log}");
}
