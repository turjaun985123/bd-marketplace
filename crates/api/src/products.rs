//! Products. Every query is scoped by store (tenancy), and every seller
//! mutation checks store ownership (403 when the caller is not the
//! store's owner).
//!
//! Listing is ONE service function — `list_products` — shared by the
//! marketplace endpoint and the storefront endpoint; they differ only in
//! parameters, never in duplicated query logic. Public listings show only
//! `active` products, except that a signed-in owner also sees their own
//! store's non-active products (drafts/archived) so sellers can manage
//! their catalogue.
//!
//! Wave 8: the product view also carries the review rating summary
//! (`rating_avg` / `rating_count`), produced by the single aggregate
//! join `PRODUCT_RATING_JOIN` shared by every product query here.
//!
//! Wave 33: products gain variants (the `variants` module). The
//! view's `stock` becomes the EFFECTIVE stock, computed in
//! `PRODUCT_COLUMNS` itself: while a product has at least one
//! ACTIVE variant, availability lives on the variants and the
//! field is the SUM of the active variants' stocks (and
//! `stock_status` derives from that sum, through the same
//! `with_stock_status`); with no active variants it is the
//! stored `products.stock`, exactly as before. The stored
//! column is never overwritten with the sum — write paths that
//! need the raw column read it themselves.

use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use chrono::{DateTime, Utc};
use domain::{
    stock_status, validate_category, validate_product_input, validate_product_list_sort,
    ProductInput, SearchSort,
};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::auth::{authenticate_optional, AuthUser};
use crate::stores::get_store_by_id;
use crate::variants::{load_public_variants, PublicVariant};
use crate::{ApiError, AppState};

/// Wave 32: the cache policy for public catalogue reads. Thirty
/// seconds is deliberately short — prices and stock change
/// without invalidating anything, so a shared cache may serve a
/// price that is at most half a minute stale; that tradeoff is
/// accepted for the catalogue (never for carts, orders or
/// balances) because it takes the hottest read traffic off
/// Postgres.
pub const PUBLIC_CACHE_CONTROL: &str = "public, max-age=30";

/// The response headers for a catalogue read: the public cache
/// header when the read is ANONYMOUS, and no cache header at
/// all when a viewer is signed in. The catalogue payload is
/// viewer-dependent (a signed-in owner also sees their own
/// non-active products), so an authenticated response must
/// never land in a shared cache — the rule is "no token, no
/// public cache entry", enforced here at the handler, not by
/// path-matching middleware.
pub fn public_cache_headers(anonymous: bool) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if anonymous {
        headers.insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static(PUBLIC_CACHE_CONTROL),
        );
    }
    headers
}

/// A product row joined with its store's slug; the public product shape.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Product {
    pub id: Uuid,
    pub store_id: Uuid,
    pub store_slug: String,
    pub title: String,
    pub title_bn: Option<String>,
    pub description: Option<String>,
    /// Free-text category label (Wave 15); null when the seller
    /// did not set one. Search filters on it (case-insensitive
    /// exact match). Since Wave 56 this is the DENORMALISED
    /// display name of the taxonomy link below: setting
    /// `category_id` writes the node's English name here, and
    /// a label typed without a link stays exactly as typed.
    pub category: Option<String>,
    /// The product's link into the managed category taxonomy
    /// (Wave 56); null when the label matched no node (or no
    /// label was set) — free-text products remain possible
    /// by design. A real column, selected by
    /// `PRODUCT_COLUMNS`.
    pub category_id: Option<Uuid>,
    /// The breadcrumb path of the taxonomy link (Wave 56):
    /// root-first `CategoryPathEntry`s, filled after load by
    /// `categories::attach_category_paths` on the reads that
    /// render breadcrumbs (product list/detail, faceted
    /// browse, the admin category drill-in); empty for
    /// unlinked products and on card rails that never render
    /// a breadcrumb.
    #[sqlx(skip)]
    pub category_path: Vec<crate::categories::CategoryPathEntry>,
    pub price_poisha: i64,
    pub compare_at_poisha: Option<i64>,
    /// The EFFECTIVE stock (Wave 33): the sum of the active
    /// variants' stocks while the product has active variants,
    /// otherwise the stored `products.stock`. Computed by
    /// `PRODUCT_COLUMNS` — see the module doc.
    pub stock: i32,
    /// Whether the product has at least one ACTIVE variant
    /// (Wave 33). List views carry only this flag (never the
    /// variant rows — payload size); the detail view adds the
    /// variants themselves (see `ProductDetail`).
    pub has_variants: bool,
    /// The seller's per-product low-stock warning level
    /// (Wave 23); null means the platform default applies.
    pub low_stock_threshold: Option<i32>,
    /// Stock health from the domain rule (`in_stock`, `low`,
    /// `out_of_stock`), computed in Rust by
    /// `with_stock_status` after the row loads — it is not a
    /// stored column, so it can never drift from the rule.
    #[sqlx(default)]
    pub stock_status: String,
    pub status: String,
    /// When the platform took this product down (admin
    /// products remake, migration 0078); null while the
    /// product stands. The takedown is a platform flag
    /// ORTHOGONAL to the seller's `status`: restore
    /// clears it and returns the product to exactly its
    /// seller-chosen state, and no seller write path can
    /// set or clear it. A real column, selected by
    /// `PRODUCT_COLUMNS`. The acting admin is NOT carried
    /// here — admin identity lives in the audit log only.
    pub admin_hidden_at: Option<DateTime<Utc>>,
    /// The admin's takedown reason (admin products
    /// remake), stored on the row so the seller sees why
    /// on their own product list; null while the product
    /// stands. Only insider and admin reads can ever
    /// receive a non-null value: every public surface
    /// filters taken-down rows out before serialization.
    pub admin_hidden_reason: Option<String>,
    /// Weight of one unit in grams (Wave 4 — drives delivery charges).
    pub weight_grams: i32,
    /// Where the product came from (Wave 12): `manual` for the
    /// seller form, `facebook` for a post import.
    pub source: String,
    /// The origin's own id (Wave 12): for Facebook imports, the
    /// post id the seller supplied — the key that makes
    /// re-importing the same post a no-op. Null for manual rows.
    pub source_ref: Option<String>,
    /// Mean review rating rounded to one decimal (Wave 8); null when
    /// the product has no reviews. Computed live by the aggregate in
    /// `PRODUCT_RATING_JOIN` — there is no cached counter to drift.
    pub rating_avg: Option<f64>,
    /// Number of reviews (Wave 8); 0 when there are none.
    pub rating_count: i64,
    /// Whether the product is inside a live sponsored-promotion
    /// window right now (Wave 26). Computed by the EXISTS in
    /// `PRODUCT_COLUMNS` — the same rule as the domain's
    /// `promotion_is_active` (status still `active`, now inside
    /// [starts_at, ends_at)) evaluated by the database clock, so
    /// every product surface agrees and the flag can never be a
    /// stale stored value.
    pub is_promoted: bool,
    /// The primary image's stored base key (Wave 51) — an
    /// intermediate for computing `image_url`, selected by
    /// `PRODUCT_COLUMNS`; never serialized.
    #[sqlx(default)]
    #[serde(skip)]
    pub primary_image_key: Option<String>,
    /// The primary image's external URL (Wave 51) when it
    /// is a hotlink rather than an upload; never serialized
    /// (it reaches clients as `image_url` itself).
    #[sqlx(default)]
    #[serde(skip)]
    pub primary_image_external_url: Option<String>,
    /// The primary image's original width (Wave 51); null
    /// for external images and image-less products. Never
    /// serialized.
    #[sqlx(default)]
    #[serde(skip)]
    pub primary_image_width: Option<i32>,
    /// The primary image's gallery display URL (Wave 51),
    /// computed by `with_stock_status` from the three
    /// `primary_image_*` facts via the media module's one
    /// URL rule; null when the product has no image.
    #[sqlx(default)]
    pub image_url: Option<String>,
    /// The SECOND image's stored base key (Wave 51
    /// extension) — the hover-swap image on cards; never
    /// serialized.
    #[sqlx(default)]
    #[serde(skip)]
    pub hover_image_key: Option<String>,
    /// The second image's external URL when hotlinked;
    /// never serialized.
    #[sqlx(default)]
    #[serde(skip)]
    pub hover_image_external_url: Option<String>,
    /// The second image's original width; never serialized.
    #[sqlx(default)]
    #[serde(skip)]
    pub hover_image_width: Option<i32>,
    /// The second image's gallery URL (Wave 51 extension),
    /// computed like `image_url`; cards swap to it on
    /// hover. Null when the product has fewer than 2 images.
    #[sqlx(default)]
    pub hover_image_url: Option<String>,
    /// Units actually sold (Wave 52): the SUM of order-item
    /// quantities over this product's DELIVERED sub-orders —
    /// the platform's one definition of a completed sale,
    /// computed by the aggregate at the tail of
    /// `PRODUCT_COLUMNS`. Placed/confirmed/shipped orders do
    /// not count; a product nobody has received yet shows 0.
    /// Never an estimate, never seeded — the number is the
    /// ledger's.
    pub sold_count: i64,
    /// The live flash sale price for this product (Wave 52),
    /// when a flash sale is running, this product is in it,
    /// and its stock cap is not exhausted — the price the
    /// cart and checkout will actually charge. Filled after
    /// load by `merch::attach_flash_prices` (the resolution
    /// needs the cap aggregate, so it cannot be a column);
    /// null whenever the product sells at its base price.
    #[sqlx(default)]
    pub flash_price_poisha: Option<i64>,
    /// When the live flash sale ends (Wave 52); set exactly
    /// when `flash_price_poisha` is set. Drives the card's
    /// countdown chip.
    #[sqlx(default)]
    pub flash_ends_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// The effective-stock expression (Wave 33), aliased `stock`
/// in `PRODUCT_COLUMNS`: the SUM of the active variants'
/// stocks (cast to int — the variants' own column is int)
/// while the product has at least one active variant, else
/// the stored `products.stock`. The inventory overview in
/// the `inventory` module runs the same expression over its
/// own `p` alias; this string is the canonical text.
pub(crate) const EFFECTIVE_STOCK_SQL: &str = "CASE WHEN EXISTS (\
    SELECT 1 FROM product_variants pv \
    WHERE pv.product_id = p.id AND pv.is_active) \
    THEN (SELECT COALESCE(SUM(pv2.stock), 0)::int FROM product_variants pv2 \
          WHERE pv2.product_id = p.id AND pv2.is_active) \
    ELSE p.stock END";

/// The shared product SELECT list. Its tail carries the
/// sold-count aggregate (Wave 52): units in DELIVERED
/// sub-orders for the product aliased `p` — THE definition
/// of "sold" for every surface, so the number a card shows
/// can never disagree with the rail that ranked it.
pub(crate) const PRODUCT_COLUMNS: &str = "p.id, p.store_id, s.slug AS store_slug, p.title, p.title_bn, \
    p.description, p.category, p.category_id, p.price_poisha, p.compare_at_poisha, \
    CASE WHEN EXISTS (SELECT 1 FROM product_variants pv \
                      WHERE pv.product_id = p.id AND pv.is_active) \
         THEN (SELECT COALESCE(SUM(pv2.stock), 0)::int FROM product_variants pv2 \
               WHERE pv2.product_id = p.id AND pv2.is_active) \
         ELSE p.stock END AS stock, \
    EXISTS (SELECT 1 FROM product_variants pv \
            WHERE pv.product_id = p.id AND pv.is_active) AS has_variants, \
    p.low_stock_threshold, p.status, \
    p.admin_hidden_at, p.admin_hidden_reason, \
    p.weight_grams, p.source, p.source_ref, rv.rating_avg, rv.rating_count, \
    p.created_at, p.updated_at, \
    EXISTS (SELECT 1 FROM promotions pr \
            WHERE pr.product_id = p.id AND pr.status = 'active' \
              AND pr.starts_at <= now() AND pr.ends_at > now()) AS is_promoted, \
    (SELECT pi.storage_key FROM product_images pi \
      WHERE pi.product_id = p.id \
      ORDER BY pi.is_primary DESC, pi.position ASC, pi.created_at ASC LIMIT 1) \
        AS primary_image_key, \
    (SELECT pi.external_url FROM product_images pi \
      WHERE pi.product_id = p.id \
      ORDER BY pi.is_primary DESC, pi.position ASC, pi.created_at ASC LIMIT 1) \
        AS primary_image_external_url, \
    (SELECT pi.width FROM product_images pi \
      WHERE pi.product_id = p.id \
      ORDER BY pi.is_primary DESC, pi.position ASC, pi.created_at ASC LIMIT 1) \
        AS primary_image_width, \
    (SELECT pi.storage_key FROM product_images pi \
      WHERE pi.product_id = p.id \
      ORDER BY pi.is_primary DESC, pi.position ASC, pi.created_at ASC LIMIT 1 OFFSET 1) \
        AS hover_image_key, \
    (SELECT pi.external_url FROM product_images pi \
      WHERE pi.product_id = p.id \
      ORDER BY pi.is_primary DESC, pi.position ASC, pi.created_at ASC LIMIT 1 OFFSET 1) \
        AS hover_image_external_url, \
    (SELECT pi.width FROM product_images pi \
      WHERE pi.product_id = p.id \
      ORDER BY pi.is_primary DESC, pi.position ASC, pi.created_at ASC LIMIT 1 OFFSET 1) \
        AS hover_image_width, \
    (SELECT COALESCE(SUM(oi.quantity), 0)::bigint \
      FROM order_items oi \
      JOIN sub_orders so ON so.id = oi.sub_order_id \
      WHERE oi.product_id = p.id AND so.status = 'delivered') AS sold_count";

/// The product DETAIL shape (Wave 33): the shared product
/// view flattened, plus the ACTIVE variants a buyer can pick
/// (ordered by sort, then name — see the `variants` module).
/// Only the detail endpoint builds this; list views carry
/// `has_variants` and never the variant rows.
///
/// Wave 51: the detail also carries the full image gallery
/// (`images`, in display order) — list views carry only the
/// primary image's `image_url`, never the gallery rows.
#[derive(Debug, Serialize)]
pub struct ProductDetail {
    #[serde(flatten)]
    pub product: Product,
    pub variants: Vec<PublicVariant>,
    pub images: Vec<crate::product_images::GalleryImageView>,
}

/// Fill a loaded product's computed fields from their
/// rules: `stock_status` from the domain rule (Wave 23) and
/// `image_url` from the media module's URL rule over the
/// primary image's stored facts (Wave 51). Every query site
/// that materialises a `Product` runs its rows through
/// here, so the fields are always the rules' answers for
/// the row — a product surface can never disagree with
/// another about either.
pub(crate) fn with_stock_status(mut product: Product) -> Product {
    product.stock_status = stock_status(
        i64::from(product.stock),
        product.low_stock_threshold.map(i64::from),
    )
    .to_string();
    product.image_url = crate::media::product_image_url(
        product.primary_image_key.as_deref(),
        product.primary_image_external_url.as_deref(),
        product.primary_image_width,
    );
    product.hover_image_url = crate::media::product_image_url(
        product.hover_image_key.as_deref(),
        product.hover_image_external_url.as_deref(),
        product.hover_image_width,
    );
    product
}

/// Rating summary aggregate (Wave 8): THE one place ratings are
/// summarised. Every query that selects `PRODUCT_COLUMNS` joins this,
/// so the marketplace list, the storefront list and the product
/// detail can never disagree. The lateral subquery always yields one
/// row per product: `rating_avg` null and `rating_count` 0 when the
/// product has no reviews. The average is rounded in SQL to one
/// decimal and cast to float8 for JSON output.
pub(crate) const PRODUCT_RATING_JOIN: &str = "LEFT JOIN LATERAL (\
    SELECT CAST(ROUND(AVG(r.rating)::numeric, 1) AS float8) AS rating_avg, \
           COUNT(*)::bigint AS rating_count \
    FROM reviews r WHERE r.product_id = p.id\
    ) rv ON true";

/// Visibility + search predicate shared by the listing SELECT and COUNT
/// queries (static fragments only — all values stay bound parameters).
/// $1 = ILIKE pattern (or NULL), $2 = store slug (or NULL),
/// $3 = viewer user id (or NULL; owners additionally see own non-active).
/// Wave 10: a SUSPENDED store's products are hidden from everyone
/// except the store's owner (who still manages their catalogue).
/// Admin products remake: a TAKEN-DOWN product follows the
/// same rule — hidden from everyone except the store's
/// owner, who still sees it in their catalogue (with its
/// takedown reason on the row) so they can fix it.
const PRODUCT_WHERE: &str = "($1::text IS NULL OR p.title ILIKE $1 OR p.title_bn ILIKE $1) \
    AND ($2::text IS NULL OR s.slug = $2) \
    AND (p.status = 'active' OR s.owner_user_id = $3) \
    AND (s.status = 'active' OR s.owner_user_id = $3) \
    AND (p.admin_hidden_at IS NULL OR s.owner_user_id = $3)";

/// One page of products plus the total match count.
#[derive(Debug, Serialize)]
pub struct ProductList {
    pub items: Vec<Product>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
}

/// Clamp pagination inputs to sane bounds (page >= 1, 1 <= limit <= 100).
/// Shared with the orders module — one pagination rule for the whole API.
pub(crate) fn clamp_pagination(page: Option<i64>, limit: Option<i64>) -> (i64, i64) {
    let page = page.unwrap_or(1).max(1);
    let limit = limit.unwrap_or(20).clamp(1, 100);
    (page, limit)
}

/// THE listing function: marketplace search, storefront listing and any
/// future client all call this. `q` matches title / title_bn (ILIKE,
/// backed by the pg_trgm GIN indexes); `store_slug` restricts to one
/// store; `viewer_user_id` is the optional signed-in caller.
///
/// Wave 53: `sort` joins the parameters (the domain's
/// `validate_product_list_sort` judges it). The default —
/// newest — keeps the Wave 26 rule below; the explicit
/// sorts are pure, and the price sorts price by the
/// EFFECTIVE price (the merch module's SQL flash twin),
/// so the list orders by the price its own cards show.
///
/// Wave 56: `category_ids` (the taxonomy subtree filter)
/// is the eighth parameter — the list's filters are one
/// flat, greppable signature by design (the payments
/// module's wide-service precedent), so the lint is
/// allowed here rather than hiding them in a struct.
#[allow(clippy::too_many_arguments)]
pub async fn list_products(
    pool: &PgPool,
    q: Option<&str>,
    store_slug: Option<&str>,
    page: Option<i64>,
    limit: Option<i64>,
    viewer_user_id: Option<Uuid>,
    sort: Option<&str>,
    category_ids: Option<Vec<Uuid>>,
) -> Result<ProductList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;
    let sort = validate_product_list_sort(sort).map_err(ApiError::bad_request)?;
    let pattern: Option<String> = q
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{s}%"));

    // Wave 56: the taxonomy subtree filter. `None` = no
    // taxonomy scoping; `Some(ids)` (possibly empty, for an
    // unknown slug) scopes to products linked into the set.
    // Bound as one uuid[] parameter in a fixed position in
    // both queries, like the static fragments above.
    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM products p JOIN stores s ON s.id = p.store_id \
         WHERE {PRODUCT_WHERE} \
         AND ($4::uuid[] IS NULL OR p.category_id = ANY($4))"
    ))
    .bind(&pattern)
    .bind(store_slug)
    .bind(viewer_user_id)
    .bind(&category_ids)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count products", e))?;

    // Wave 26: the DEFAULT ordering (newest first) puts
    // live sponsored promotions ahead of it — the same
    // promoted-first rule search applies to its default
    // and relevance orderings. The flag is an output
    // column of PRODUCT_COLUMNS, so ORDER BY can name it
    // directly. Sponsored placement is always labelled in
    // the UI (the স্পন্সরড badge), never disguised as
    // organic. Wave 53's explicit sorts stay pure, like
    // search's: price (by the effective price — the flash
    // lateral rides this query for exactly that), rating
    // and sold order by their key alone.
    let order_by = match sort {
        SearchSort::Newest | SearchSort::Relevance => {
            "ORDER BY is_promoted DESC, p.created_at DESC".to_string()
        }
        SearchSort::PriceAsc => {
            format!("ORDER BY {} ASC, p.created_at DESC", crate::merch::EFFECTIVE_PRICE_SQL)
        }
        SearchSort::PriceDesc => {
            format!("ORDER BY {} DESC, p.created_at DESC", crate::merch::EFFECTIVE_PRICE_SQL)
        }
        SearchSort::Rating => "ORDER BY rv.rating_avg DESC NULLS LAST, rv.rating_count DESC, \
             p.created_at DESC"
            .to_string(),
        SearchSort::Sold => "ORDER BY sold_count DESC, p.created_at DESC".to_string(),
    };
    let mut items: Vec<Product> = sqlx::query_as(&format!(
        "SELECT {PRODUCT_COLUMNS} FROM products p JOIN stores s ON s.id = p.store_id \
         {PRODUCT_RATING_JOIN} {} \
         WHERE {PRODUCT_WHERE} \
         AND ($4::uuid[] IS NULL OR p.category_id = ANY($4)) \
         {order_by} LIMIT $5 OFFSET $6",
        crate::merch::FLASH_PRICE_JOIN
    ))
    .bind(&pattern)
    .bind(store_slug)
    .bind(viewer_user_id)
    .bind(&category_ids)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list products", e))?
    .into_iter()
    .map(with_stock_status)
    .collect();
    // Wave 52: live flash prices ride the shared view (see
    // the field doc on `Product`).
    crate::merch::attach_flash_prices(pool, &mut items, Utc::now()).await?;
    // Wave 56: breadcrumb paths for the linked products.
    crate::categories::attach_category_paths(pool, &mut items).await?;

    Ok(ProductList {
        items,
        total,
        page,
        limit,
    })
}

/// Fetch one product by id (joined with its store slug).
pub async fn get_product_by_id(pool: &PgPool, id: Uuid) -> Result<Product, ApiError> {
    let product = sqlx::query_as(&format!(
        "SELECT {PRODUCT_COLUMNS} FROM products p JOIN stores s ON s.id = p.store_id \
         {PRODUCT_RATING_JOIN} \
         WHERE p.id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load product", e))?
    .ok_or_else(|| ApiError::not_found("product not found"))?;
    // Wave 52: the detail view carries the live flash price
    // like every other product surface.
    let mut single = vec![with_stock_status(product)];
    crate::merch::attach_flash_prices(pool, &mut single, Utc::now()).await?;
    // Wave 56: and its taxonomy breadcrumb path.
    crate::categories::attach_category_paths(pool, &mut single).await?;
    Ok(single.pop().expect("one product in, one product out"))
}

/// Fetch one product under the PUBLIC visibility rule — the
/// stricter rule the discovery surfaces use (Wave 15 search,
/// Wave 24 wishlist / recommendations): the product must be
/// `active` and its store must be `active`, with no owner
/// exception. Anything else — missing, draft, archived, a
/// suspended store's product, or a product the platform has
/// taken down (admin products remake) — is the same 404, so
/// a caller cannot probe for hidden products through these
/// endpoints.
pub async fn get_public_product(pool: &PgPool, id: Uuid) -> Result<Product, ApiError> {
    let product = get_product_by_id(pool, id).await?;
    if product.status != "active" || product.admin_hidden_at.is_some() {
        return Err(ApiError::not_found("product not found"));
    }
    let store = get_store_by_id(pool, product.store_id).await?;
    if store.status != "active" {
        return Err(ApiError::not_found("product not found"));
    }
    Ok(product)
}

/// Assert the caller may work the store's catalogue (Wave
/// 34): the owner, or a member whose role carries
/// `manage_catalog` — which every member role does, so in
/// practice this separates the store's team from strangers.
/// 404 if the store does not exist, 403 if the caller has no
/// relationship with it (this module's historical answer).
async fn require_store_catalog_access(
    pool: &PgPool,
    store_id: Uuid,
    user: &AuthUser,
) -> Result<(), ApiError> {
    let _store = get_store_by_id(pool, store_id).await?;
    match crate::access::store_role(pool, user.user_id, store_id).await? {
        Some(role) => crate::access::require_role(&role, domain::STORE_ACTION_MANAGE_CATALOG),
        None => Err(ApiError::forbidden("you do not own this store")),
    }
}

/// Every field of a new product row, including its provenance
/// (Wave 12): `source` is `manual` for the seller form or
/// `facebook` for a post import, and `source_ref` is the origin's
/// own id (for Facebook, the post id the seller supplied) or null.
#[derive(Debug, Clone)]
pub struct NewProduct {
    pub store_id: Uuid,
    pub title: String,
    pub title_bn: Option<String>,
    pub description: Option<String>,
    /// Category label (Wave 15); the Facebook import passes None.
    pub category: Option<String>,
    /// Taxonomy link (Wave 56), already resolved by the
    /// caller through `categories::resolve_product_category`;
    /// the Facebook import passes None (its posts carry no
    /// taxonomy pick — the label resolution there stays the
    /// seller's later edit).
    pub category_id: Option<Uuid>,
    pub price_poisha: i64,
    pub compare_at_poisha: Option<i64>,
    pub stock: i32,
    pub status: String,
    pub weight_grams: i32,
    pub source: String,
    pub source_ref: Option<String>,
}

/// Insert one product row and return its id. THE insert path: the
/// create endpoint and the Facebook import both write product rows
/// through here, so a row is built in exactly one way. Takes any
/// sqlx executor — the pool for a single create, a transaction for
/// the import batch. Callers validate first (the domain validator
/// plus their own rules); this function only writes.
pub async fn insert_product<'e, E>(executor: E, input: &NewProduct) -> Result<Uuid, ApiError>
where
    E: sqlx::Executor<'e, Database = sqlx::Postgres>,
{
    sqlx::query_scalar(
        "INSERT INTO products (store_id, title, title_bn, description, category, \
         price_poisha, compare_at_poisha, stock, status, weight_grams, \
         source, source_ref, category_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) RETURNING id",
    )
    .bind(input.store_id)
    .bind(input.title.trim())
    .bind(&input.title_bn)
    .bind(&input.description)
    .bind(&input.category)
    .bind(input.price_poisha)
    .bind(input.compare_at_poisha)
    .bind(input.stock)
    .bind(&input.status)
    .bind(input.weight_grams)
    .bind(&input.source)
    .bind(&input.source_ref)
    .bind(input.category_id)
    .fetch_one(executor)
    .await
    .map_err(|e| {
        // The one unique constraint this INSERT can hit
        // is the (store_id, source_ref) partial index:
        // a concurrent import (bulk or Facebook) claimed
        // the same reference after the caller's preload.
        // Surface it as a distinguishable conflict, not
        // an opaque 500, so the bulk import can reload
        // the claim and re-dispatch (admin bulk imports
        // remake); a single create never reaches it (its
        // source_ref is always None, outside the index).
        if is_unique_violation(&e) {
            ApiError::conflict(
                "a product with this source reference already exists — \
                 এই রেফারেন্সে একটি পণ্য ইতিমধ্যে আছে",
            )
        } else {
            ApiError::internal("create product", e)
        }
    })
}

/// True when a SQLx error is a Postgres unique
/// violation (23505) — the reviews.rs local-helper
/// pattern.
fn is_unique_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .map(|db_err| db_err.code().as_deref() == Some("23505"))
        .unwrap_or(false)
}

/// Normalize a category label for storage: trimmed, with a blank
/// label becoming `None` (uncategorised). Validation is the domain
/// crate's `validate_category`, called by both write paths before
/// this helper stores anything.
fn normalize_category(category: Option<&str>) -> Option<String> {
    category
        .map(str::trim)
        .filter(|trimmed| !trimmed.is_empty())
        .map(str::to_string)
}

/// Create a product in a store the caller owns. Input rules come from
/// the pure domain validator — the same function the update path uses.
///
/// Wave 36: the store's subscription plan caps its catalogue.
/// The count is EVERY product row the store holds — products
/// are never hard-deleted (the lifecycle is draft / active /
/// archived), so each row keeps its slot until... forever;
/// archiving does not free a slot. The cap itself is the live
/// plan's (see the `subscriptions` module): the free cap is
/// tunable, the paid caps are part of what the plans sell.
/// The check is a count-then-insert on the pool, so two
/// creates racing in the same instant can overshoot the cap
/// by the number in flight — the cap is a plan boundary, not
/// a money rule, and the overshoot is bounded by concurrency.
pub async fn create_product_for_owner(
    state: &AppState,
    pool: &PgPool,
    user: &AuthUser,
    input: CreateProductInput,
) -> Result<Product, ApiError> {
    require_store_catalog_access(pool, input.store_id, user).await?;
    let validated = ProductInput {
        title: input.title.clone(),
        price_poisha: input.price_poisha,
        stock: input.stock,
        status: input.status.clone(),
        weight_grams: input.weight_grams,
    };
    validate_product_input(&validated).map_err(ApiError::bad_request)?;
    validate_category(input.category.as_deref()).map_err(ApiError::bad_request)?;
    if let Some(compare_at) = input.compare_at_poisha {
        if compare_at < 0 {
            return Err(ApiError::bad_request("compare_at_poisha must be >= 0"));
        }
    }

    // The domain validator has already proven 1..=50,000, so this fits.
    let weight_grams = i32::try_from(validated.weight_grams)
        .map_err(|_| ApiError::bad_request("weight_grams out of range"))?;

    // Wave 36: the plan cap gate (see the function doc). At
    // the cap the create is refused with the plan's numbers
    // named, in both languages, so the seller hears the one
    // thing that fixes it: upgrade the store's plan.
    let cap = crate::subscriptions::product_cap_for_store(state, input.store_id).await?;
    let product_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM products WHERE store_id = $1")
            .bind(input.store_id)
            .fetch_one(pool)
            .await
            .map_err(|e| ApiError::internal("count store products for plan cap", e))?;
    if product_count >= cap {
        return Err(ApiError::forbidden(format!(
            "your store's current plan allows at most {cap} products — \
             upgrade the store's subscription to add more — \
             আপনার স্টোরের বর্তমান প্ল্যানে সর্বোচ্চ {cap}টি পণ্য রাখা যাবে, \
             আরও যোগ করতে সাবস্ক্রিপশন আপগ্রেড করুন"
        )));
    }

    // Wave 56: resolve the taxonomy link BEFORE the write,
    // through the one resolver — an explicit `category_id`
    // is validated (exists + active) and syncs the stored
    // label to the node's English name; a label alone links
    // only on the domain's exact-match rule and is stored
    // exactly as typed.
    let (category_id, category) = crate::categories::resolve_product_category(
        pool,
        input.category_id,
        normalize_category(input.category.as_deref()).as_deref(),
    )
    .await?;

    // Wave 54: the insert runs in a transaction so a
    // product born `active` announces itself to the
    // store's followers in the SAME commit (the
    // `store_new_product` outbox funnel) — a follower can
    // never be notified of a product that rolled back,
    // and a published product's notice can never be lost
    // to a crash between the two writes.
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin create product", e))?;
    let id = insert_product(
        &mut *tx,
        &NewProduct {
            store_id: input.store_id,
            title: input.title.clone(),
            title_bn: input.title_bn.clone(),
            description: input.description.clone(),
            category,
            category_id,
            price_poisha: input.price_poisha,
            compare_at_poisha: input.compare_at_poisha,
            stock: input.stock,
            status: input.status.clone(),
            weight_grams,
            source: "manual".to_string(),
            source_ref: None,
        },
    )
    .await?;
    if input.status == "active" {
        crate::notices::enqueue_store_new_product_notices(&mut tx, id).await?;
    }
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit create product", e))?;

    get_product_by_id(pool, id).await
}

/// Update a product the caller owns. Provided fields override the stored
/// ones; the merged result must pass the same domain validator as create.
///
/// Wave 23: the PATCH payload no longer carries `stock`. Stock
/// only ever moves through the audited paths (checkout, the
/// restock helper, and the adjust-stock endpoint in the
/// `inventory` module), each writing its `stock_adjustments`
/// row in the same transaction; a silent PATCH write would be
/// an unaudited hole in that trail. The merged validator input
/// therefore always carries the stored stock, unchanged.
pub async fn update_product_for_owner(
    pool: &PgPool,
    user: &AuthUser,
    id: Uuid,
    patch: UpdateProductInput,
) -> Result<Product, ApiError> {
    let existing = get_product_by_id(pool, id).await?;
    require_store_catalog_access(pool, existing.store_id, user).await?;

    let merged = ProductInput {
        title: patch.title.clone().unwrap_or(existing.title.clone()),
        price_poisha: patch.price_poisha.unwrap_or(existing.price_poisha),
        stock: existing.stock,
        status: patch.status.clone().unwrap_or(existing.status.clone()),
        weight_grams: patch
            .weight_grams
            .unwrap_or(i64::from(existing.weight_grams)),
    };
    validate_product_input(&merged).map_err(ApiError::bad_request)?;
    validate_category(patch.category.as_deref()).map_err(ApiError::bad_request)?;
    // The domain validator has already proven 1..=50,000, so this fits.
    let merged_weight_grams = i32::try_from(merged.weight_grams)
        .map_err(|_| ApiError::bad_request("weight_grams out of range"))?;
    if let Some(compare_at) = patch.compare_at_poisha {
        if compare_at < 0 {
            return Err(ApiError::bad_request("compare_at_poisha must be >= 0"));
        }
    }
    // Like the other optional text fields, a PATCH can set the
    // category but not clear it back to NULL.
    let merged_category = normalize_category(patch.category.as_deref()).or(existing.category);
    // Wave 56: the taxonomy link follows the category inputs
    // through the one resolver, mirroring create —
    // * a `category_id` in the patch wins outright: it is
    //   validated and the label syncs to the node's name;
    // * a label-only patch re-resolves the merged label: a
    //   match (re)links, no match UNLINKS (the seller moved
    //   the product out of the taxonomy by renaming its
    //   label — leaving the old link would file it under a
    //   category its own label contradicts);
    // * a patch touching neither keeps the stored link.
    let category_patch_active = patch.category_id.is_some()
        || normalize_category(patch.category.as_deref()).is_some();
    let (merged_category_id, merged_category) = if category_patch_active {
        crate::categories::resolve_product_category(
            pool,
            patch.category_id,
            merged_category.as_deref(),
        )
        .await?
    } else {
        (existing.category_id, merged_category)
    };

    // Wave 33: a price change must not strand a variant at a
    // zero or negative final price (base + delta). The variant
    // write paths validate their own delta against the current
    // base; this is the mirror guard for the base moving under
    // existing deltas.
    if merged.price_poisha != existing.price_poisha {
        let stranded: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM product_variants \
             WHERE product_id = $1 AND is_active AND $2 + price_delta_poisha <= 0",
        )
        .bind(id)
        .bind(merged.price_poisha)
        .fetch_one(pool)
        .await
        .map_err(|e| ApiError::internal("check variant prices for product update", e))?;
        if stranded > 0 {
            return Err(ApiError::bad_request(format!(
                "the new price would leave {stranded} variant price(s) at zero or below — \
                 adjust the variant price differences first"
            )));
        }
    }

    // Wave 33: the UPDATE no longer writes `stock` at all.
    // Since Wave 23 the merged value was the stored stock
    // passed through unchanged (PATCH cannot move stock), but
    // the loaded view's stock is now the EFFECTIVE stock (the
    // variant sum for variant products) — writing it back
    // would corrupt the stored fallback. Stock moves only
    // through the audited paths, so the column is simply not
    // this statement's business.
    //
    // Wave 54: the UPDATE runs in a transaction so a PATCH
    // that moves the product INTO `active` (from draft or
    // archived) announces it to the store's followers in
    // the same commit. The comparison is against the
    // status loaded BEFORE the write: a product that was
    // already active and stays active is an edit, not a
    // publish, and never re-notifies.
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin update product", e))?;
    sqlx::query(
        "UPDATE products SET title = $2, title_bn = $3, description = $4, \
         price_poisha = $5, compare_at_poisha = $6, status = $7, \
         weight_grams = $8, category = $9, category_id = $10, \
         updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(merged.title.trim())
    .bind(patch.title_bn.or(existing.title_bn))
    .bind(patch.description.or(existing.description))
    .bind(merged.price_poisha)
    .bind(patch.compare_at_poisha.or(existing.compare_at_poisha))
    .bind(&merged.status)
    .bind(merged_weight_grams)
    .bind(&merged_category)
    .bind(merged_category_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("update product", e))?;
    if existing.status != "active" && merged.status == "active" {
        crate::notices::enqueue_store_new_product_notices(&mut tx, id).await?;
    }
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit update product", e))?;

    get_product_by_id(pool, id).await
}

// ---------------------------------------------------------------------------
// Request shapes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct CreateProductInput {
    pub store_id: Uuid,
    pub title: String,
    pub title_bn: Option<String>,
    pub description: Option<String>,
    /// Optional category label (Wave 15), validated by the domain.
    pub category: Option<String>,
    /// Optional taxonomy link (Wave 56): when present it
    /// wins over the label — validated (exists + active) and
    /// the stored label syncs to the node's English name.
    /// When absent, the label alone resolves a link on the
    /// exact-match rule (see `categories` module doc).
    pub category_id: Option<Uuid>,
    pub price_poisha: i64,
    pub compare_at_poisha: Option<i64>,
    #[serde(default)]
    pub stock: i32,
    #[serde(default = "default_status")]
    pub status: String,
    /// Weight of one unit in grams; 1,000 when the payload omits it.
    #[serde(default = "default_weight_grams")]
    pub weight_grams: i64,
}

fn default_status() -> String {
    "draft".to_string()
}

fn default_weight_grams() -> i64 {
    domain::DEFAULT_WEIGHT_GRAMS
}

#[derive(Deserialize)]
pub struct UpdateProductInput {
    pub title: Option<String>,
    pub title_bn: Option<String>,
    pub description: Option<String>,
    /// Optional category label (Wave 15); set-only, like title_bn.
    pub category: Option<String>,
    /// Optional taxonomy link (Wave 56); set-only like the
    /// label. Present → validated + the label syncs to the
    /// node's name. A label-only patch re-resolves the link
    /// (see `update_product_for_owner`).
    pub category_id: Option<Uuid>,
    pub price_poisha: Option<i64>,
    pub compare_at_poisha: Option<i64>,
    /// No `stock` field (Wave 23): stock changes go through
    /// the audited adjust-stock endpoint, never this PATCH.
    pub status: Option<String>,
    pub weight_grams: Option<i64>,
}

#[derive(Deserialize)]
pub struct ListProductsQuery {
    pub q: Option<String>,
    pub store_slug: Option<String>,
    pub page: Option<i64>,
    pub limit: Option<i64>,
    /// Wave 53: the list sort (`newest` default, or
    /// `price_asc` / `price_desc` / `rating` / `sold`).
    pub sort: Option<String>,
    /// Wave 56: scope the list to one taxonomy subtree by
    /// slug (the seller list's category filter rides this).
    /// An unknown or inactive slug scopes to nothing — the
    /// empty-result precedent, never an error.
    pub category_slug: Option<String>,
}

/// Resolve a list request's `category_slug` to the subtree
/// id set `list_products` filters by: `None` when the
/// request names no slug (unscoped), `Some` (possibly
/// empty) when it does.
async fn resolve_list_category_ids(
    pool: &PgPool,
    slug: Option<&str>,
) -> Result<Option<Vec<Uuid>>, ApiError> {
    match slug {
        None => Ok(None),
        Some(slug) => Ok(Some(
            crate::categories::resolve_category_subtree_ids(pool, slug)
                .await?
                .unwrap_or_default(),
        )),
    }
}

// ---------------------------------------------------------------------------
// Handlers (thin)
// ---------------------------------------------------------------------------

pub async fn create_product(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<CreateProductInput>,
) -> Result<(StatusCode, Json<Product>), ApiError> {
    let pool = state.require_pool()?;
    let product = create_product_for_owner(&state, pool, &user, input).await?;
    Ok((StatusCode::CREATED, Json(product)))
}

pub async fn list_products_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListProductsQuery>,
) -> Result<(HeaderMap, Json<ProductList>), ApiError> {
    let pool = state.require_pool()?;
    let viewer = authenticate_optional(&state, &headers).map(|u| u.user_id);
    let category_ids = resolve_list_category_ids(pool, query.category_slug.as_deref()).await?;
    let list = list_products(
        pool,
        query.q.as_deref(),
        query.store_slug.as_deref(),
        query.page,
        query.limit,
        viewer,
        query.sort.as_deref(),
        category_ids,
    )
    .await?;
    // Wave 32: publicly cacheable only for anonymous reads
    // (see `public_cache_headers`).
    Ok((public_cache_headers(viewer.is_none()), Json(list)))
}

pub async fn list_store_products(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Query(query): Query<ListProductsQuery>,
) -> Result<Json<ProductList>, ApiError> {
    let pool = state.require_pool()?;
    let viewer = authenticate_optional(&state, &headers).map(|u| u.user_id);
    let category_ids = resolve_list_category_ids(pool, query.category_slug.as_deref()).await?;
    let list = list_products(
        pool,
        query.q.as_deref(),
        Some(&slug),
        query.page,
        query.limit,
        viewer,
        query.sort.as_deref(),
        category_ids,
    )
    .await?;
    Ok(Json(list))
}

pub async fn get_product(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<(HeaderMap, Json<ProductDetail>), ApiError> {
    let pool = state.require_pool()?;
    let product = get_product_by_id(pool, id).await?;
    // Two visibility gates, both answered "404" so nothing leaks:
    // a non-active product is visible only to its store's owner,
    // and so is ANY product of a suspended store (Wave 10). The
    // owner always passes both gates (catalogue management).
    let store = get_store_by_id(pool, product.store_id).await?;
    let viewer = authenticate_optional(&state, &headers);
    // Wave 34: the "insider" who may see a non-active product
    // (or any product of a suspended store) is the store's
    // team — the owner or any member — not the owner alone:
    // staff manage the catalogue, drafts included.
    let is_owner = match viewer.as_ref() {
        Some(user) => crate::access::store_role(pool, user.user_id, store.id)
            .await?
            .is_some(),
        None => false,
    };
    // Admin products remake: a taken-down product joins
    // the same gate — visible only to the store's team,
    // who manage it; everyone else gets the same 404.
    if !is_owner
        && (product.status != "active"
            || store.status == "suspended"
            || product.admin_hidden_at.is_some())
    {
        return Err(ApiError::not_found("product not found"));
    }
    // Wave 33: the detail view carries the ACTIVE variants
    // (the list views never do — see `ProductDetail`).
    let variants = load_public_variants(pool, &product).await?;
    // Wave 51: and the full image gallery, in display order.
    let images = crate::product_images::load_product_gallery(pool, id).await?;
    let detail = ProductDetail {
        product,
        variants,
        images,
    };
    // Wave 32: an anonymous read that passed the gates is by
    // definition the public view, so it may be cached publicly;
    // a signed-in read (above all the owner's view of a draft)
    // gets no cache header (see `public_cache_headers`).
    Ok((public_cache_headers(viewer.is_none()), Json(detail)))
}

pub async fn update_product(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(patch): Json<UpdateProductInput>,
) -> Result<Json<Product>, ApiError> {
    let pool = state.require_pool()?;
    Ok(Json(update_product_for_owner(pool, &user, id, patch).await?))
}
