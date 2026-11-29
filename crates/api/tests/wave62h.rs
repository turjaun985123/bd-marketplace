//! Wave 62 integration test: the CATALOGUE gains the
//! style vocabularies and the two new layout presets —
//! and a preset actually applies: choosing `showcase`
//! (and then `campaign`) returns a document whose
//! sections carry the preset's styles, and that
//! document resolves publicly WITH the styles intact.
//! The pre-existing presets (default/classic/compact)
//! stay style-free — applying one of them must not
//! restyle an existing storefront.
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

/// Find one section in a layout body by id.
fn section_by_id<'a>(body: &'a Value, id: &str) -> Option<&'a Value> {
    body["sections"]
        .as_array()?
        .iter()
        .find(|section| section["id"].as_str() == Some(id))
}

/// GET the layout catalogue.
async fn catalogue(app: &Router, token: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        "/v1/seller/store/layout/catalogue",
        None,
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "catalogue: {body}");
    body
}

/// PUT a whole layout document for the seller.
async fn put_layout(app: &Router, token: &str, document: Value) -> (StatusCode, Value) {
    call(
        app,
        Method::PUT,
        "/v1/seller/store/layout",
        Some(document),
        Some(token),
    )
    .await
}

/// Apply a catalogue preset the way the editor does:
/// the preset's sections become the draft, and the
/// draft is saved with the ordinary whole-document PUT.
/// Returns the saved layout view.
async fn apply_preset(app: &Router, token: &str, cat: &Value, key: &str) -> Value {
    let preset = cat["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .find(|entry| entry["key"] == json!(key))
        .unwrap_or_else(|| panic!("preset {key} in the catalogue"));
    let (status, saved) = put_layout(
        app,
        token,
        json!({ "version": 1, "sections": preset["sections"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "apply preset {key}: {saved}");
    saved
}

/// GET a store's public resolved layout.
async fn public_layout(app: &Router, slug: &str) -> Value {
    let (status, body) = call(
        app,
        Method::GET,
        &format!("/v1/stores/{slug}/layout"),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "public layout {slug}: {body}");
    body
}

#[tokio::test]
async fn wave62_catalogue_style_vocabularies_and_styled_presets() {
    let Some((app, _pool)) = test_app().await else {
        return;
    };
    let seller = login(&app, "01711111111").await;
    create_store(&app, &seller, "w62-presets").await;

    // The catalogue serves the closed style
    // vocabularies — the editor's selects are built
    // from these, never from literals.
    let cat = catalogue(&app, &seller).await;
    assert_eq!(
        cat["style_aligns"],
        json!(["left", "center", "right"]),
        "alignment vocabulary"
    );
    assert_eq!(
        cat["style_paddings"],
        json!(["none", "small", "medium", "large"]),
        "padding vocabulary"
    );
    let preset_keys: Vec<&str> = cat["presets"]
        .as_array()
        .expect("presets")
        .iter()
        .map(|preset| preset["key"].as_str().expect("preset key"))
        .collect();
    assert_eq!(
        preset_keys,
        vec!["default", "minimal", "merchandising", "showcase", "campaign"]
    );
    for preset in cat["presets"].as_array().expect("presets") {
        let label = preset["label_en"].as_str().expect("preset label");
        assert!(!label.is_empty(), "every preset is labelled");
    }

    // Showcase applies: seven sections, and the styled
    // ones carry their preset styles on the document.
    let applied = apply_preset(&app, &seller, &cat, "showcase").await;
    assert_eq!(applied["is_custom"], json!(true));
    assert_eq!(
        applied["sections"].as_array().expect("sections").len(),
        7,
        "showcase is a seven-section layout"
    );
    let announce = section_by_id(&applied, "announce").expect("showcase bar");
    assert_eq!(announce["type"], json!("announcement_bar"));
    assert_eq!(
        announce["style"],
        json!({
            "background_color": "#1B5E20",
            "text_color": "#FFFFFF",
            "padding": "small"
        }),
        "the showcase bar carries its band style"
    );
    let words = section_by_id(&applied, "buyer-words").expect("showcase quotes");
    assert_eq!(words["type"], json!("testimonials"));
    assert_eq!(words["style"]["background_color"], json!("#FFF8E1"));
    assert_eq!(words["style"]["align"], json!("center"));
    assert_eq!(words["style"]["padding"], json!("large"));
    let hero = section_by_id(&applied, "hero").expect("showcase hero");
    assert!(
        hero.get("style").is_none(),
        "even in a styled preset, plain sections stay unstyled"
    );
    let grid = section_by_id(&applied, "all-products").expect("showcase grid");
    assert!(grid.get("style").is_none());

    // The applied document resolves publicly WITH the
    // styles (the public layout is now the preset's).
    let public = public_layout(&app, "w62-presets").await;
    let public_announce = section_by_id(&public, "announce").expect("bar resolved");
    assert_eq!(
        public_announce["style"]["background_color"],
        json!("#1B5E20")
    );
    let public_words = section_by_id(&public, "buyer-words").expect("quotes resolved");
    assert_eq!(public_words["style"]["align"], json!("center"));
    let public_hero = section_by_id(&public, "hero").expect("hero resolved");
    assert!(public_hero.get("style").is_none());

    // Campaign applies: the announcement bar leads,
    // carrying its band style, and the hero is centred.
    let applied = apply_preset(&app, &seller, &cat, "campaign").await;
    let first = &applied["sections"][0];
    assert_eq!(first["type"], json!("announcement_bar"));
    assert_eq!(first["id"], json!("announce"));
    assert_eq!(first["style"]["background_color"], json!("#B71C1C"));
    assert_eq!(first["style"]["text_color"], json!("#FFFFFF"));
    let hero = section_by_id(&applied, "hero").expect("campaign hero");
    assert_eq!(hero["style"]["align"], json!("center"));
    assert_eq!(hero["style"]["padding"], json!("medium"));

    // The Wave 58 presets stay style-free: applying an
    // old preset never restyles a store.
    let applied = apply_preset(&app, &seller, &cat, "minimal").await;
    for section in applied["sections"].as_array().expect("minimal sections") {
        assert!(
            section.get("style").is_none(),
            "minimal section {} carries no style",
            section["id"]
        );
    }
}
