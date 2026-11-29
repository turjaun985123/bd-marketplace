//! Merchandising (Wave 52): home banners, curated collections,
//! flash sales, the home feed that assembles them, and the
//! append-only merchandising event counters.
//!
//! The storefront-parity program's data layer. Until this wave
//! the platform had no merchandising objects at all — the home
//! page could only list products — and no product price could
//! ever differ from the product's base price. This module adds
//! the three admin-curated objects (migrations 0044–0046) and
//! the one public aggregate the home page renders from.
//!
//! FLASH PRICES ARE MONEY. A flash sale item's price is not a
//! display sticker: it is the price the cart shows, the price
//! checkout snapshots into the order, and therefore the price
//! commission, seller payout, coupon allocation and COD
//! collection all derive from (they already derive from the
//! snapshot — this module makes the snapshot carry the sale
//! price). The resolution lives here, in exactly one place:
//!
//! - [`active_flash_price`] / [`active_flash_price_tx`]: the
//!   price for one product at one instant, pool and
//!   in-transaction forms. Checkout calls the tx form with the
//!   checkout transaction's own clock reading, AFTER the
//!   product rows are locked, so a sale ending mid-checkout
//!   resolves at the price in force when the order is placed
//!   and concurrent checkouts of the same product serialise
//!   on the product-row lock before either reads the cap.
//! - [`attach_flash_prices`]: the batch form that fills the
//!   shared product view's `flash_price_poisha` /
//!   `flash_ends_at` fields for lists and rails.
//!
//! Both run the same three facts through the domain rule
//! `resolve_flash_price`: the live sale (active flag +
//! half-open window — at most one sale can be live at an
//! instant, enforced at write time), the item's sale price,
//! and the units already sold at that price. "Sold at the
//! sale price" is ONE aggregate ([`FLASH_UNITS_SOLD_SQL`]):
//! order items in non-cancelled sub-orders, placed inside the
//! sale window, whose snapshot unit price equals the price
//! the resolution produced for that line — the sale price
//! itself, plus the variant's price delta for variant lines
//! (the flash price replaces the product's BASE price; a
//! variant's delta still applies on top, exactly as it does
//! over the base price). When the count reaches the item's
//! `stock_cap`, the flash price stops resolving and the
//! product sells at base everywhere. The definition is
//! deliberate and auditable: it can be recomputed from the
//! order ledger at any time, and the README states it.
//!
//! SOLD COUNTS follow the same philosophy (the aggregate
//! at the tail of `products::PRODUCT_COLUMNS`): units in
//! DELIVERED sub-orders, nothing else — a placed order is
//! not a sale.
//!
//! Admin writes sit behind the one `require_admin` guard
//! (and API keys are refused on the whole `/v1/admin/*`
//! prefix by the Wave 37 route exclusions, so merchandising
//! is JWT-admin only). Validation is the domain crate's;
//! handlers stay thin.

use std::collections::HashMap;

use axum::{
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, StatusCode},
    Json,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection, PgPool, Transaction};
use uuid::Uuid;

use crate::admin::require_admin;
use crate::audit::{list_audit_for_target, record_admin_action, AdminAuditEntry};
use crate::auth::AuthUser;
use crate::media;
use crate::product_images;
use crate::products::{
    clamp_pagination, public_cache_headers, with_stock_status, Product, PRODUCT_COLUMNS,
    PRODUCT_RATING_JOIN,
};
use crate::{ApiError, AppState};

// ---------------------------------------------------------------------------
// Flash price resolution — the money-critical core
// ---------------------------------------------------------------------------

/// A resolved flash price: the sale it came from, the price
/// itself, and when the sale ends (the views' countdown).
#[derive(Debug, Clone, Copy)]
pub struct ResolvedFlashPrice {
    pub sale_id: Uuid,
    pub sale_price_poisha: i64,
    pub ends_at: DateTime<Utc>,
}

/// The live sale at an instant (at most one row can match —
/// overlapping active windows are refused at write time; the
/// ORDER BY keeps the answer deterministic even against rows
/// written outside the API).
#[derive(Debug, FromRow)]
struct LiveSaleRow {
    id: Uuid,
    ends_at: DateTime<Utc>,
}

/// One flash sale item's stored facts.
#[derive(Debug, FromRow)]
struct FlashItemRow {
    product_id: Uuid,
    sale_price_poisha: i64,
    stock_cap: Option<i32>,
}

/// THE cap-accounting aggregate (see the module doc for the
/// definition): units sold at the sale price, per product,
/// for one sale. $1 = sale id, $2 = product ids to count.
const FLASH_UNITS_SOLD_SQL: &str = "SELECT oi.product_id, \
    COALESCE(SUM(oi.quantity), 0)::bigint AS sold \
    FROM order_items oi \
    JOIN sub_orders so ON so.id = oi.sub_order_id \
    JOIN orders o ON o.id = so.order_id \
    JOIN flash_sale_items fsi \
      ON fsi.flash_sale_id = $1 AND fsi.product_id = oi.product_id \
    JOIN flash_sales fs ON fs.id = fsi.flash_sale_id \
    WHERE oi.product_id = ANY($2) AND so.status <> 'cancelled' \
      AND o.created_at >= fs.starts_at AND o.created_at < fs.ends_at \
      AND oi.unit_price_poisha = fsi.sale_price_poisha + COALESCE( \
          (SELECT pv.price_delta_poisha FROM product_variants pv \
            WHERE pv.id = oi.variant_id), 0) \
    GROUP BY oi.product_id";

/// The SQL twin of the flash resolution (Wave 53): a
/// lateral join that computes, for the product aliased `p`,
/// the flash price the Rust resolution
/// ([`resolve_flash_on`]) would produce at the database
/// clock — the live sale picked by the same rule
/// ([`live_sale_on`]: active, half-open window, earliest
/// ending first), the item's sale price, withheld when the
/// item's cap is already consumed by units sold at the sale
/// price (the [`FLASH_UNITS_SOLD_SQL`] aggregate in
/// per-product scalar form: non-cancelled sub-orders,
/// orders placed inside the window, snapshot price equal
/// to the sale price plus the variant delta).
///
/// Discovery queries (search/browse, the product list's
/// price sorts) filter and order by THIS expression, so a
/// facet or a price sort can never disagree with the
/// `flash_price_poisha` the Rust attach fills on the very
/// same rows. The alias is `fx`; the effective price is
/// [`EFFECTIVE_PRICE_SQL`]. The join carries no binds —
/// it reads the database clock, like the `is_promoted`
/// column in the shared product SELECT.
pub(crate) const FLASH_PRICE_JOIN: &str = "LEFT JOIN LATERAL (\
    SELECT fsi.sale_price_poisha AS flash_price_poisha \
    FROM (SELECT id, starts_at, ends_at, created_at FROM flash_sales \
          WHERE is_active AND starts_at <= now() AND now() < ends_at \
          ORDER BY ends_at ASC, created_at ASC LIMIT 1) fs \
    JOIN flash_sale_items fsi \
      ON fsi.flash_sale_id = fs.id AND fsi.product_id = p.id \
    WHERE (fsi.stock_cap IS NULL OR (\
          SELECT COALESCE(SUM(oi.quantity), 0)::bigint \
          FROM order_items oi \
          JOIN sub_orders so ON so.id = oi.sub_order_id \
          JOIN orders o ON o.id = so.order_id \
          WHERE oi.product_id = p.id AND so.status <> 'cancelled' \
            AND o.created_at >= fs.starts_at AND o.created_at < fs.ends_at \
            AND oi.unit_price_poisha = fsi.sale_price_poisha + COALESCE((\
                SELECT pv.price_delta_poisha FROM product_variants pv \
                WHERE pv.id = oi.variant_id), 0)) < fsi.stock_cap) \
    ORDER BY fs.ends_at ASC, fs.created_at ASC LIMIT 1) fx ON true";

/// The price a buyer pays for the product aliased `p`
/// under the [`FLASH_PRICE_JOIN`]: the resolved flash
/// price when one exists, else the base price. Every
/// price filter, price sort and price facet in the
/// discovery queries names this expression — never
/// `p.price_poisha` alone.
pub(crate) const EFFECTIVE_PRICE_SQL: &str = "COALESCE(fx.flash_price_poisha, p.price_poisha)";

/// The sale live at `now`, if any.
async fn live_sale_on(
    conn: &mut PgConnection,
    now: DateTime<Utc>,
) -> Result<Option<LiveSaleRow>, ApiError> {
    sqlx::query_as(
        "SELECT id, ends_at FROM flash_sales \
         WHERE is_active AND starts_at <= $1 AND $1 < ends_at \
         ORDER BY ends_at ASC, created_at ASC LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("find live flash sale", e))
}

/// The items of one sale among the given products.
async fn flash_items_on(
    conn: &mut PgConnection,
    sale_id: Uuid,
    product_ids: &[Uuid],
) -> Result<Vec<FlashItemRow>, ApiError> {
    sqlx::query_as(
        "SELECT product_id, sale_price_poisha, stock_cap FROM flash_sale_items \
         WHERE flash_sale_id = $1 AND product_id = ANY($2)",
    )
    .bind(sale_id)
    .bind(product_ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("load flash sale items", e))
}

/// Units sold at the sale price, per product (one aggregate —
/// see [`FLASH_UNITS_SOLD_SQL`]). Products with no matching
/// order items are absent from the map (their count is 0).
pub async fn flash_units_sold_on(
    conn: &mut PgConnection,
    sale_id: Uuid,
    product_ids: &[Uuid],
) -> Result<HashMap<Uuid, i64>, ApiError> {
    if product_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows: Vec<(Uuid, i64)> = sqlx::query_as(FLASH_UNITS_SOLD_SQL)
        .bind(sale_id)
        .bind(product_ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| ApiError::internal("count units sold at sale price", e))?;
    Ok(rows.into_iter().collect())
}

/// The pool form of [`flash_units_sold_on`] — the feed and
/// the admin item views read cap consumption through here.
pub async fn flash_units_sold(
    pool: &PgPool,
    sale_id: Uuid,
    product_ids: &[Uuid],
) -> Result<HashMap<Uuid, i64>, ApiError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| ApiError::internal("acquire connection for flash units", e))?;
    flash_units_sold_on(&mut conn, sale_id, product_ids).await
}

/// Resolve flash prices for a set of products at `now` over
/// one connection: the shared core of every public form
/// below. Only products whose price actually resolves (live
/// sale, item present, cap not exhausted) appear in the map.
async fn resolve_flash_on(
    conn: &mut PgConnection,
    product_ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<HashMap<Uuid, ResolvedFlashPrice>, ApiError> {
    if product_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let Some(sale) = live_sale_on(conn, now).await? else {
        return Ok(HashMap::new());
    };
    let items = flash_items_on(conn, sale.id, product_ids).await?;
    if items.is_empty() {
        return Ok(HashMap::new());
    }
    // The cap aggregate only has work to do for capped items.
    let capped_ids: Vec<Uuid> = items
        .iter()
        .filter(|item| item.stock_cap.is_some())
        .map(|item| item.product_id)
        .collect();
    let sold = flash_units_sold_on(conn, sale.id, &capped_ids).await?;
    let mut resolved = HashMap::new();
    for item in items {
        let sold_at_sale = sold.get(&item.product_id).copied().unwrap_or(0);
        if let Some(price) = domain::resolve_flash_price(
            item.sale_price_poisha,
            item.stock_cap.map(i64::from),
            sold_at_sale,
        ) {
            resolved.insert(
                item.product_id,
                ResolvedFlashPrice {
                    sale_id: sale.id,
                    sale_price_poisha: price,
                    ends_at: sale.ends_at,
                },
            );
        }
    }
    Ok(resolved)
}

/// THE single-product flash price resolution (pool form):
/// the price a buyer pays for this product right now, when a
/// flash sale governs it — `None` when the product sells at
/// its base price (no live sale, not an item, or the item's
/// cap is exhausted).
pub async fn active_flash_price(
    pool: &PgPool,
    product_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Option<ResolvedFlashPrice>, ApiError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| ApiError::internal("acquire connection for flash price", e))?;
    let mut resolved = resolve_flash_on(&mut conn, &[product_id], now).await?;
    Ok(resolved.remove(&product_id))
}

/// THE single-product flash price resolution (transaction
/// form): the form checkout calls, inside its own transaction
/// and under its product-row locks, so the cap it reads is
/// the cap as of this order's placement.
pub async fn active_flash_price_tx(
    tx: &mut Transaction<'_, sqlx::Postgres>,
    product_id: Uuid,
    now: DateTime<Utc>,
) -> Result<Option<ResolvedFlashPrice>, ApiError> {
    let mut resolved = resolve_flash_on(tx, &[product_id], now).await?;
    Ok(resolved.remove(&product_id))
}

/// The batch resolution as a plain map — the form the cart
/// uses (cart lines are not product views): product id →
/// resolved flash price, for every product in the set whose
/// price currently resolves.
pub async fn flash_price_map(
    pool: &PgPool,
    product_ids: &[Uuid],
    now: DateTime<Utc>,
) -> Result<HashMap<Uuid, ResolvedFlashPrice>, ApiError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| ApiError::internal("acquire connection for flash price map", e))?;
    resolve_flash_on(&mut conn, product_ids, now).await
}

/// Fill the flash fields of a batch of product views (the
/// batch form of the resolution): each product in a live
/// sale with cap headroom gains `flash_price_poisha` +
/// `flash_ends_at`; every other product keeps the nulls it
/// loaded with. One connection, three queries, any batch
/// size — never a per-product loop.
pub async fn attach_flash_prices(
    pool: &PgPool,
    products: &mut [Product],
    now: DateTime<Utc>,
) -> Result<(), ApiError> {
    let mut refs: Vec<&mut Product> = products.iter_mut().collect();
    attach_flash_prices_refs(pool, &mut refs, now).await
}

/// The reference-slice form of [`attach_flash_prices`] — for
/// views that wrap a `Product` (also-bought items, flash
/// cards) and cannot hand over a contiguous slice.
pub async fn attach_flash_prices_refs(
    pool: &PgPool,
    products: &mut [&mut Product],
    now: DateTime<Utc>,
) -> Result<(), ApiError> {
    if products.is_empty() {
        return Ok(());
    }
    let ids: Vec<Uuid> = products.iter().map(|product| product.id).collect();
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| ApiError::internal("acquire connection for flash prices", e))?;
    let resolved = resolve_flash_on(&mut conn, &ids, now).await?;
    for product in products.iter_mut() {
        if let Some(flash) = resolved.get(&product.id) {
            product.flash_price_poisha = Some(flash.sale_price_poisha);
            product.flash_ends_at = Some(flash.ends_at);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Home banners (admin)
// ---------------------------------------------------------------------------

/// One home banner as the API serves it: the stored row plus
/// the computed `image_url` (the media module's URL rule over
/// whichever image source the banner carries — an uploaded
/// object under `site/banners/<id>` or an external hotlink).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct HomeBanner {
    pub id: Uuid,
    pub title: String,
    pub subtitle: Option<String>,
    pub link_url: Option<String>,
    /// The uploaded image's base key; never serialized (it
    /// reaches clients as `image_url`).
    #[sqlx(default)]
    #[serde(skip)]
    pub storage_key: Option<String>,
    /// The uploaded image's original width; never serialized.
    #[sqlx(default)]
    #[serde(skip)]
    pub storage_width: Option<i32>,
    /// The hotlinked image URL when the banner hotlinks;
    /// never serialized (it reaches clients as `image_url`).
    #[sqlx(default)]
    #[serde(skip)]
    pub external_image_url: Option<String>,
    /// The display URL: the sized upload URL or the hotlink,
    /// verbatim; null for a text-only banner.
    #[sqlx(default)]
    pub image_url: Option<String>,
    pub position: i32,
    pub starts_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const BANNER_COLUMNS: &str = "id, title, subtitle, link_url, storage_key, \
    width AS storage_width, external_image_url, position, starts_at, ends_at, \
    is_active, created_at, updated_at";

/// Fill a banner's `image_url` from its stored image facts:
/// the hotlink verbatim, else the upload's 1200px display URL
/// (hero slots are wide — the largest derived size the media
/// pipeline plans), else null.
fn with_banner_image(mut banner: HomeBanner) -> HomeBanner {
    banner.image_url = match banner.external_image_url.as_deref() {
        Some(url) => Some(url.to_string()),
        None => banner
            .storage_key
            .as_deref()
            .map(|key| media::sized_url(key, banner.storage_width, 1200)),
    };
    banner
}

/// The banner lifecycle as SQL (admin banners remake): the
/// one CASE every admin banner read shares — the status
/// filter, the per-row derivation's cross-check and the
/// summary buckets all speak it, and it mirrors
/// `domain::banner_lifecycle` term for term (inactive
/// dominates; expiry is `ends_at <= now()` — a banner is
/// gone AT its end second, the half-open rule; the coupon
/// status CASE, which stays live at its end instant, must
/// NOT be copied here). `b` is the `home_banners` alias.
const BANNER_STATUS_SQL: &str = "CASE WHEN NOT b.is_active THEN 'inactive' \
    WHEN b.ends_at IS NOT NULL AND b.ends_at <= now() THEN 'expired' \
    WHEN b.starts_at IS NOT NULL AND b.starts_at > now() THEN 'scheduled' \
    ELSE 'live' END";

/// One banner as the ADMIN surface serves it: the shared
/// [`HomeBanner`] facts plus the derived lifecycle
/// (`domain::banner_lifecycle` over the server clock — the
/// admin list no longer re-derives it in the browser), the
/// image-source kind, and the stored hotlink itself. The
/// hotlink is exposed here (never on the public feed shape)
/// because the admin editor must be able to show and clear
/// the current value; it is no secret — a hotlinked banner's
/// `image_url` already serves it to anonymous visitors.
#[derive(Debug, Serialize)]
pub struct AdminBanner {
    #[serde(flatten)]
    pub banner: HomeBanner,
    /// `live` | `scheduled` | `expired` | `inactive`.
    pub status: String,
    /// `upload` | `external` | `none`.
    pub image_source: String,
    pub external_image_url: Option<String>,
}

/// Build the admin view of one banner row at `now`.
fn admin_banner(banner: HomeBanner, now: DateTime<Utc>) -> AdminBanner {
    let status = domain::banner_lifecycle(
        banner.is_active,
        banner.starts_at.map(|t| t.timestamp()),
        banner.ends_at.map(|t| t.timestamp()),
        now.timestamp(),
    )
    .to_string();
    let image_source = if banner.storage_key.is_some() {
        "upload"
    } else if banner.external_image_url.is_some() {
        "external"
    } else {
        "none"
    }
    .to_string();
    let external_image_url = banner.external_image_url.clone();
    AdminBanner {
        banner: with_banner_image(banner),
        status,
        image_source,
        external_image_url,
    }
}

/// The admin banner queue's whole-queue summary (admin
/// banners remake): computed over EVERY banner, never the
/// filtered page, in one aggregate statement on the DB
/// clock. The four lifecycle buckets partition the queue
/// (`total = live + scheduled + expired + inactive`); the
/// image split partitions it too; `ending_within_24h` /
/// `ending_within_7d` are live-subsets, never buckets.
/// `in_feed` / `overflow` state the feed cap honestly: the
/// home feed carries at most [`HOME_BANNER_LIMIT`] live
/// banners, so a live banner ranked past the cap is live
/// here and carried nowhere — a displayed fact, not a
/// hidden one.
#[derive(Debug, Serialize)]
pub struct AdminBannerSummary {
    pub total: i64,
    pub live: i64,
    pub scheduled: i64,
    pub expired: i64,
    pub inactive: i64,
    pub with_upload: i64,
    pub with_external_image: i64,
    pub text_only: i64,
    pub ending_within_24h: i64,
    pub ending_within_7d: i64,
    pub in_feed: i64,
    pub overflow: i64,
}

/// The summary row as stored (one aggregate SELECT).
#[derive(Debug, FromRow)]
struct BannerSummaryRow {
    total: i64,
    live: i64,
    scheduled: i64,
    expired: i64,
    inactive: i64,
    with_upload: i64,
    with_external_image: i64,
    text_only: i64,
    ending_within_24h: i64,
    ending_within_7d: i64,
}

/// Compute the whole-queue banner summary.
pub async fn banner_summary(pool: &PgPool) -> Result<AdminBannerSummary, ApiError> {
    let row: BannerSummaryRow = sqlx::query_as(&format!(
        "SELECT COUNT(*)::bigint AS total, \
         COUNT(*) FILTER (WHERE ({BANNER_STATUS_SQL}) = 'live')::bigint AS live, \
         COUNT(*) FILTER (WHERE ({BANNER_STATUS_SQL}) = 'scheduled')::bigint AS scheduled, \
         COUNT(*) FILTER (WHERE ({BANNER_STATUS_SQL}) = 'expired')::bigint AS expired, \
         COUNT(*) FILTER (WHERE ({BANNER_STATUS_SQL}) = 'inactive')::bigint AS inactive, \
         COUNT(*) FILTER (WHERE b.storage_key IS NOT NULL)::bigint AS with_upload, \
         COUNT(*) FILTER (WHERE b.external_image_url IS NOT NULL)::bigint \
             AS with_external_image, \
         COUNT(*) FILTER (WHERE b.storage_key IS NULL \
             AND b.external_image_url IS NULL)::bigint AS text_only, \
         COUNT(*) FILTER (WHERE ({BANNER_STATUS_SQL}) = 'live' \
             AND b.ends_at IS NOT NULL \
             AND b.ends_at <= now() + interval '24 hours')::bigint AS ending_within_24h, \
         COUNT(*) FILTER (WHERE ({BANNER_STATUS_SQL}) = 'live' \
             AND b.ends_at IS NOT NULL \
             AND b.ends_at <= now() + interval '7 days')::bigint AS ending_within_7d \
         FROM home_banners b"
    ))
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("banner summary", e))?;
    let in_feed = row.live.min(HOME_BANNER_LIMIT);
    Ok(AdminBannerSummary {
        total: row.total,
        live: row.live,
        scheduled: row.scheduled,
        expired: row.expired,
        inactive: row.inactive,
        with_upload: row.with_upload,
        with_external_image: row.with_external_image,
        text_only: row.text_only,
        ending_within_24h: row.ending_within_24h,
        ending_within_7d: row.ending_within_7d,
        in_feed,
        overflow: row.live - in_feed,
    })
}

/// One page of the admin banner queue plus the total count
/// of the FILTERED set and the whole-queue summary.
#[derive(Debug, Serialize)]
pub struct AdminBannerList {
    pub items: Vec<AdminBanner>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
    pub summary: AdminBannerSummary,
}

/// The validated admin banner-list filters.
pub struct BannerListFilters {
    /// One lifecycle value, already validated.
    pub status: Option<String>,
    /// LIKE-escaped search text (title / subtitle / link).
    pub q: Option<String>,
    pub sort: domain::BannerSort,
}

/// The admin banner queue (admin banners remake): every
/// banner on the platform (windows and the active flag are
/// shown, not applied — the lifecycle rides each row as
/// `status`), filtered by lifecycle and search text, in a
/// validated sort. Every sort ends in the `id` tiebreaker
/// the pre-remake order lacked: `position` defaults to 0
/// and `created_at` is transaction-time, so ties are the
/// normal case, and a non-total order can repeat or skip a
/// row across pages and disagree between this list and the
/// home feed.
pub async fn list_banners(
    pool: &PgPool,
    page: Option<i64>,
    limit: Option<i64>,
    filters: BannerListFilters,
) -> Result<AdminBannerList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;
    let order_by = match filters.sort {
        domain::BannerSort::Carousel => "b.position ASC, b.created_at ASC, b.id ASC",
        domain::BannerSort::Newest => "b.created_at DESC, b.id DESC",
        domain::BannerSort::Oldest => "b.created_at ASC, b.id ASC",
        domain::BannerSort::EndingSoon => {
            "b.ends_at ASC NULLS LAST, b.position ASC, b.created_at ASC, b.id ASC"
        }
    };
    let like = filters
        .q
        .as_deref()
        .map(domain::search_like_pattern);
    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM home_banners b \
         WHERE ($1::text IS NULL OR ({BANNER_STATUS_SQL}) = $1) \
           AND ($2::text IS NULL OR b.title ILIKE $2 \
             OR b.subtitle ILIKE $2 OR b.link_url ILIKE $2)"
    ))
    .bind(filters.status.as_deref())
    .bind(like.as_deref())
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count banners", e))?;
    let rows: Vec<HomeBanner> = sqlx::query_as(&format!(
        "SELECT {BANNER_COLUMNS} FROM home_banners b \
         WHERE ($1::text IS NULL OR ({BANNER_STATUS_SQL}) = $1) \
           AND ($2::text IS NULL OR b.title ILIKE $2 \
             OR b.subtitle ILIKE $2 OR b.link_url ILIKE $2) \
         ORDER BY {order_by} LIMIT $3 OFFSET $4"
    ))
    .bind(filters.status.as_deref())
    .bind(like.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list banners", e))?;
    let now = Utc::now();
    let items = rows
        .into_iter()
        .map(|row| admin_banner(row, now))
        .collect();
    Ok(AdminBannerList {
        items,
        total,
        page,
        limit,
        summary: banner_summary(pool).await?,
    })
}

/// One banner's admin detail: the admin list row plus its
/// audit history and its raw click counts. The counts come
/// from the append-only `merch_events` beacon — public,
/// unauthenticated, un-deduplicated — so they are click
/// EVENTS (bots and repeats included), never people or a
/// rate; there are no impressions, so there is no CTR.
#[derive(Debug, Serialize)]
pub struct AdminBannerDetail {
    #[serde(flatten)]
    pub banner: AdminBanner,
    pub clicks_total: i64,
    pub clicks_today: i64,
    pub audit_entries: Vec<AdminAuditEntry>,
}

/// Load one banner's admin detail (404 when absent).
pub async fn get_admin_banner(pool: &PgPool, id: Uuid) -> Result<AdminBannerDetail, ApiError> {
    let banner = get_banner(pool, id).await?;
    let (clicks_total, clicks_today): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*)::bigint, \
         COUNT(*) FILTER (WHERE (created_at AT TIME ZONE 'Asia/Dhaka')::date \
             = (now() AT TIME ZONE 'Asia/Dhaka')::date)::bigint \
         FROM merch_events WHERE kind = 'banner_click' AND target_id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count banner clicks", e))?;
    Ok(AdminBannerDetail {
        banner: admin_banner(banner, Utc::now()),
        clicks_total,
        clicks_today,
        audit_entries: list_audit_for_target(pool, "banner", &id.to_string(), 20).await?,
    })
}

/// Load one banner by id (404 when absent).
pub async fn get_banner(pool: &PgPool, id: Uuid) -> Result<HomeBanner, ApiError> {
    let banner = sqlx::query_as(&format!(
        "SELECT {BANNER_COLUMNS} FROM home_banners WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load banner", e))?
    .ok_or_else(|| ApiError::not_found("banner not found"))?;
    Ok(with_banner_image(banner))
}

/// The validated, storable form of a banner write (create or
/// merged update) — domain validation happens once, here, so
/// the create and update paths can never disagree.
struct BannerFields {
    title: String,
    subtitle: Option<String>,
    link_url: Option<String>,
    external_image_url: Option<String>,
    position: i32,
    starts_at: Option<DateTime<Utc>>,
    ends_at: Option<DateTime<Utc>>,
    is_active: bool,
}

/// The raw, unvalidated banner field set a write carries
/// (create: the request itself; update: the request merged
/// over the stored row). Bundled so validation takes the set
/// as one argument.
struct BannerFieldInput<'a> {
    title: &'a str,
    subtitle: Option<&'a str>,
    link_url: Option<&'a str>,
    external_image_url: Option<&'a str>,
    position: i32,
    starts_at: Option<DateTime<Utc>>,
    ends_at: Option<DateTime<Utc>>,
    is_active: bool,
}

fn validate_banner_fields(input: BannerFieldInput<'_>) -> Result<BannerFields, ApiError> {
    let title = domain::validate_merch_title(input.title).map_err(ApiError::bad_request)?;
    let subtitle =
        domain::validate_merch_subtitle(input.subtitle, domain::MAX_BANNER_SUBTITLE_CHARS)
            .map_err(ApiError::bad_request)?;
    let link_url = match input.link_url {
        Some(raw) if !raw.trim().is_empty() => {
            Some(domain::validate_banner_link(raw).map_err(ApiError::bad_request)?)
        }
        _ => None,
    };
    let external_image_url = match input.external_image_url {
        Some(raw) if !raw.trim().is_empty() => Some(
            domain::validate_banner_external_image_url(raw).map_err(ApiError::bad_request)?,
        ),
        _ => None,
    };
    domain::validate_optional_window(
        input.starts_at.map(|t| t.timestamp()),
        input.ends_at.map(|t| t.timestamp()),
    )
    .map_err(ApiError::bad_request)?;
    Ok(BannerFields {
        title,
        subtitle,
        link_url,
        external_image_url,
        position: input.position,
        starts_at: input.starts_at,
        ends_at: input.ends_at,
        is_active: input.is_active,
    })
}

/// The image-source kind a banner row carries, as the
/// audit details and admin views name it.
fn banner_image_source(banner: &HomeBanner) -> &'static str {
    if banner.storage_key.is_some() {
        "upload"
    } else if banner.external_image_url.is_some() {
        "external"
    } else {
        "none"
    }
}

/// Create a banner (admin banners remake: the insert and
/// its `banner.create` audit row commit in ONE transaction
/// — before the remake, no banner mutation wrote an audit
/// row at all). A banner created WITH an external image
/// URL starts hotlinked; one created without any image is
/// a text slot until the upload endpoint gives it one (an
/// upload clears the hotlink — one image source, always).
pub async fn create_banner(
    pool: &PgPool,
    admin_id: Uuid,
    input: CreateBannerInput,
) -> Result<HomeBanner, ApiError> {
    // The title stays an Option in the input so a missing
    // one reaches this validation as a JSON 400 instead of
    // dying in the body extractor as a plain-text rejection
    // (the remade surfaces' pattern).
    let title = input.title.as_deref().unwrap_or("");
    let fields = validate_banner_fields(BannerFieldInput {
        title,
        subtitle: input.subtitle.as_deref(),
        link_url: input.link_url.as_deref(),
        external_image_url: input.external_image_url.as_deref(),
        position: input.position.unwrap_or(0),
        starts_at: input.starts_at,
        ends_at: input.ends_at,
        is_active: input.is_active.unwrap_or(true),
    })?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin create banner", e))?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO home_banners (title, subtitle, link_url, external_image_url, \
         position, starts_at, ends_at, is_active) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
    )
    .bind(&fields.title)
    .bind(&fields.subtitle)
    .bind(&fields.link_url)
    .bind(&fields.external_image_url)
    .bind(fields.position)
    .bind(fields.starts_at)
    .bind(fields.ends_at)
    .bind(fields.is_active)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("create banner", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "banner.create",
        "banner",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "title": fields.title,
            "position": fields.position,
            "is_active": fields.is_active,
            "image_source": if fields.external_image_url.is_some() {
                "external"
            } else {
                "none"
            },
            "starts_at": fields.starts_at.map(|t| t.to_rfc3339()),
            "ends_at": fields.ends_at.map(|t| t.to_rfc3339()),
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit create banner", e))?;
    get_banner(pool, id).await
}

/// Load one banner row inside a transaction, locked
/// `FOR UPDATE` (404 when absent): the read every banner
/// mutation merges and compares against, so a concurrent
/// write can no longer be silently overwritten by a merge
/// over a stale snapshot (the pre-remake update path's
/// whole-row lost-update race).
async fn load_banner_for_update(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<HomeBanner, ApiError> {
    let banner = sqlx::query_as(&format!(
        "SELECT {BANNER_COLUMNS} FROM home_banners WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("load banner for update", e))?
    .ok_or_else(|| ApiError::not_found("ব্যানার পাওয়া যায়নি — banner not found"))?;
    Ok(with_banner_image(banner))
}

/// Update a banner (admin banners remake): provided fields
/// override, absent fields keep their stored values, and
/// the MERGED row must pass the same validation as a create
/// (a patch that moves only `ends_at` still cannot invert
/// the window). Text fields clear by sending an empty
/// string (validation normalises blank to null). The window
/// bounds are tri-state (the categories / product-images
/// double-Option dialect): absent keeps the stored bound,
/// an explicit `null` CLEARS it back to unbounded, a value
/// sets it — before the remake the bounds carried no
/// present-but-null distinction, so a bound set by mistake
/// could never be removed short of delete-and-recreate.
///
/// The mutation canon applies: the row is locked
/// `FOR UPDATE` inside one transaction; a patch whose
/// merged, validated result equals the stored row in every
/// field is a no-op — a 409 that writes NOTHING (no
/// `updated_at` bump, no audit row; the coupon-terms
/// precedent); a real change writes the row and ONE
/// `banner.update` audit row naming the changed keys (the
/// settings pattern) in the same transaction. The media
/// cleanup for a source switch runs after the commit —
/// object deletion is irreversible and non-transactional,
/// and the row already renders the hotlink by then.
pub async fn update_banner(
    state: &AppState,
    admin_id: Uuid,
    id: Uuid,
    patch: UpdateBannerInput,
) -> Result<HomeBanner, ApiError> {
    let pool = state.require_pool()?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin update banner", e))?;
    let existing = load_banner_for_update(&mut tx, id).await?;
    let fields = validate_banner_fields(BannerFieldInput {
        title: patch.title.as_deref().unwrap_or(&existing.title),
        subtitle: patch.subtitle.as_deref().or(existing.subtitle.as_deref()),
        link_url: patch.link_url.as_deref().or(existing.link_url.as_deref()),
        external_image_url: patch
            .external_image_url
            .as_deref()
            .or(existing.external_image_url.as_deref()),
        position: patch.position.unwrap_or(existing.position),
        starts_at: match patch.starts_at {
            Some(bound) => bound,
            None => existing.starts_at,
        },
        ends_at: match patch.ends_at {
            Some(bound) => bound,
            None => existing.ends_at,
        },
        is_active: patch.is_active.unwrap_or(existing.is_active),
    })?;
    // The no-op check sits AFTER validation, against the
    // locked row: validation normalises (trims, blank →
    // null), so a re-sent title with different padding or
    // the same instant in another offset form is correctly
    // a no-op too.
    let mut changed_keys: Vec<&str> = Vec::new();
    if fields.title != existing.title {
        changed_keys.push("title");
    }
    if fields.subtitle != existing.subtitle {
        changed_keys.push("subtitle");
    }
    if fields.link_url != existing.link_url {
        changed_keys.push("link_url");
    }
    if fields.external_image_url != existing.external_image_url {
        changed_keys.push("external_image_url");
    }
    if fields.position != existing.position {
        changed_keys.push("position");
    }
    if fields.starts_at != existing.starts_at {
        changed_keys.push("starts_at");
    }
    if fields.ends_at != existing.ends_at {
        changed_keys.push("ends_at");
    }
    if fields.is_active != existing.is_active {
        changed_keys.push("is_active");
    }
    if changed_keys.is_empty() {
        return Err(ApiError::conflict(
            "ব্যানারটি ইতিমধ্যে এমনই আছে — কোনো পরিবর্তন হয়নি \
             (the banner already has these values — nothing changed)",
        ));
    }
    // Setting a hotlink replaces an upload as the image
    // source (the CHECK allows only one); the uploaded
    // objects are deleted with the source switch so a
    // replaced upload never lingers unreferenced.
    let switching_to_external = fields.external_image_url.is_some()
        && existing.external_image_url.as_deref() != fields.external_image_url.as_deref();
    sqlx::query(
        "UPDATE home_banners SET title = $2, subtitle = $3, link_url = $4, \
         external_image_url = $5, \
         storage_key = CASE WHEN $6 THEN NULL ELSE storage_key END, \
         width = CASE WHEN $6 THEN NULL ELSE width END, \
         height = CASE WHEN $6 THEN NULL ELSE height END, \
         position = $7, starts_at = $8, ends_at = $9, is_active = $10, \
         updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&fields.title)
    .bind(&fields.subtitle)
    .bind(&fields.link_url)
    .bind(&fields.external_image_url)
    .bind(switching_to_external)
    .bind(fields.position)
    .bind(fields.starts_at)
    .bind(fields.ends_at)
    .bind(fields.is_active)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("update banner", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "banner.update",
        "banner",
        Some(&id.to_string()),
        Some(serde_json::json!({ "changed_keys": changed_keys })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit update banner", e))?;
    if switching_to_external {
        if let Some(key) = &existing.storage_key {
            media::delete_stored_image(state.media_store.as_ref(), key, existing.storage_width)
                .await;
        }
    }
    get_banner(pool, id).await
}

/// The reorder acknowledgement: the new order itself is
/// read back through the list, so the response carries
/// only the fact and the count.
#[derive(Debug, Serialize)]
pub struct ReorderBannersResult {
    pub reordered: bool,
    pub count: i64,
}

/// Reorder the whole carousel (admin banners remake): the
/// request names EVERY banner id in its new order (the
/// store-pages exact-set rule) and the positions are
/// restamped `0..n` in one transaction — which also heals
/// the duplicate and negative positions free-form position
/// editing accumulates. A set that is not exactly the
/// platform's banners (missing, unknown or duplicated id)
/// is a 400 that writes nothing. Audited as
/// `banner.reorder` with no single target (the
/// category-reorder precedent).
pub async fn reorder_banners(
    pool: &PgPool,
    admin_id: Uuid,
    ids: &[Uuid],
) -> Result<ReorderBannersResult, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin reorder banners", e))?;
    let stored: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM home_banners FOR UPDATE")
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("lock banners for reorder", e))?;
    let mut sorted_stored = stored.clone();
    sorted_stored.sort();
    let mut sorted_ids = ids.to_vec();
    sorted_ids.sort();
    if sorted_stored != sorted_ids {
        return Err(ApiError::bad_request(
            "তালিকাটি সব ব্যানারের হুবহু সেট নয় — কোনোটি বাদ, অচেনা বা দুবার আছে \
             (the list must name every banner exactly once)",
        ));
    }
    for (index, banner_id) in ids.iter().enumerate() {
        sqlx::query("UPDATE home_banners SET position = $2, updated_at = now() WHERE id = $1")
            .bind(banner_id)
            .bind(index as i32)
            .execute(&mut *tx)
            .await
            .map_err(|e| ApiError::internal("restamp banner position", e))?;
    }
    record_admin_action(
        &mut *tx,
        admin_id,
        "banner.reorder",
        "banner",
        None,
        Some(serde_json::json!({ "count": ids.len() })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit reorder banners", e))?;
    Ok(ReorderBannersResult {
        reordered: true,
        count: ids.len() as i64,
    })
}

/// Delete a banner and its uploaded objects (a hotlink has
/// nothing to delete — the URL was never ours). Hard delete
/// stays (admin banners remake): a banner is platform-owned
/// ephemeral copy — no seller, no balance, no transactional
/// history references it — and deactivation (`is_active`)
/// is the reversible removal the UI offers first. What the
/// remake changes is the accountability: the delete and its
/// `banner.delete` audit row commit in ONE transaction,
/// and the audit detail is a SNAPSHOT (title, link, window,
/// image source, lifetime click count) — the audit log is
/// the surviving record once the row is gone (the
/// category-delete precedent; the banner's `merch_events`
/// counts themselves survive but lose their title). The
/// uploaded objects are deleted after the commit.
pub async fn delete_banner(state: &AppState, admin_id: Uuid, id: Uuid) -> Result<(), ApiError> {
    let pool = state.require_pool()?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin delete banner", e))?;
    let existing = load_banner_for_update(&mut tx, id).await?;
    let clicks_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM merch_events \
         WHERE kind = 'banner_click' AND target_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("count banner clicks for delete", e))?;
    sqlx::query("DELETE FROM home_banners WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("delete banner", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "banner.delete",
        "banner",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "title": existing.title,
            "link_url": existing.link_url,
            "position": existing.position,
            "is_active": existing.is_active,
            "image_source": banner_image_source(&existing),
            "starts_at": existing.starts_at.map(|t| t.to_rfc3339()),
            "ends_at": existing.ends_at.map(|t| t.to_rfc3339()),
            "banner_clicks_total": clicks_total,
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit delete banner", e))?;
    if let Some(key) = &existing.storage_key {
        media::delete_stored_image(state.media_store.as_ref(), key, existing.storage_width).await;
    }
    Ok(())
}

/// Upload a banner's image through the Wave 51 pipeline
/// (sniff → decode → EXIF → derived sizes), under the
/// deterministic base key `site/banners/<id>`. The upload
/// becomes the banner's one image source: any hotlink is
/// cleared. Audited as `banner.image_upload` in the same
/// transaction as the row update (admin banners remake).
///
/// Ordering (remake fix): the pre-remake path deleted the
/// old objects BEFORE storing the new set — a store failure
/// mid-re-upload left the row pointing at a key whose
/// objects were gone (a plausible URL that 404s). Now the
/// new set is stored FIRST (same-named objects overwrite in
/// place), and only the STALE objects — sizes the old width
/// planned that the new image does not produce — are
/// deleted afterwards. A failure before the row update
/// leaves inert orphans the reaper collects, never a
/// dangling reference.
pub async fn upload_banner_image(
    state: &AppState,
    admin_id: Uuid,
    id: Uuid,
    bytes: &[u8],
    declared_content_type: Option<&str>,
) -> Result<HomeBanner, ApiError> {
    let pool = state.require_pool()?;
    let existing = get_banner(pool, id).await?;
    let base_key = format!("site/banners/{id}");
    let processed = media::process_upload(&base_key, bytes, declared_content_type)?;
    media::store_processed(state.media_store.as_ref(), &processed).await?;
    if existing.storage_key.is_some() {
        let new_keys: std::collections::HashSet<&str> =
            processed.objects.iter().map(|object| object.key.as_str()).collect();
        for stale_key in media::all_object_keys(&base_key, existing.storage_width) {
            if !new_keys.contains(stale_key.as_str()) {
                if let Err(err) = state.media_store.delete(&stale_key).await {
                    eprintln!(
                        "banner stale-object delete of {stale_key} failed ({}): {}",
                        err.code, err.message
                    );
                }
            }
        }
    }
    let width = i32::try_from(processed.width)
        .map_err(|_| ApiError::internal_any("banner image width", "width out of range"))?;
    let height = i32::try_from(processed.height)
        .map_err(|_| ApiError::internal_any("banner image height", "height out of range"))?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin banner image upload", e))?;
    // The row may have been deleted while the objects were
    // being stored: the locked load is the existence check,
    // and its 404 leaves the stored objects as orphans for
    // the reaper instead of resurrecting the banner.
    load_banner_for_update(&mut tx, id).await?;
    sqlx::query(
        "UPDATE home_banners SET storage_key = $2, width = $3, height = $4, \
         external_image_url = NULL, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&base_key)
    .bind(width)
    .bind(height)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("store banner image", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "banner.image_upload",
        "banner",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "image_source": "upload",
            "width": width,
            "height": height,
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit banner image upload", e))?;
    get_banner(pool, id).await
}

/// Remove a banner's UPLOADED image (objects + row fields).
/// A hotlinked banner has no upload to remove — clearing a
/// hotlink is an update (PATCH with an empty
/// `external_image_url`, which validation normalises to
/// null), so this is a 400 there, not a silent no-op. The
/// row clear and its `banner.image_delete` audit row commit
/// in one transaction (admin banners remake); the objects
/// are deleted after the commit.
pub async fn delete_banner_image(
    state: &AppState,
    admin_id: Uuid,
    id: Uuid,
) -> Result<HomeBanner, ApiError> {
    let pool = state.require_pool()?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin delete banner image", e))?;
    let existing = load_banner_for_update(&mut tx, id).await?;
    let Some(key) = existing.storage_key.clone() else {
        return Err(ApiError::bad_request(
            "this banner has no uploaded image to remove — \
             এই ব্যানারে আপলোড করা কোনো ছবি নেই",
        ));
    };
    sqlx::query(
        "UPDATE home_banners SET storage_key = NULL, width = NULL, height = NULL, \
         updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("clear banner image", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "banner.image_delete",
        "banner",
        Some(&id.to_string()),
        Some(serde_json::json!({ "image_source": "upload" })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit delete banner image", e))?;
    media::delete_stored_image(state.media_store.as_ref(), &key, existing.storage_width).await;
    get_banner(pool, id).await
}

// Banner request shapes

#[derive(Deserialize)]
pub struct CreateBannerInput {
    /// An Option on purpose: a missing title must reach the
    /// service's validation as a JSON 400, not die in the
    /// body extractor as a plain-text rejection (the remade
    /// surfaces' pattern).
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub link_url: Option<String>,
    pub external_image_url: Option<String>,
    pub position: Option<i32>,
    pub starts_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
    pub is_active: Option<bool>,
}

#[derive(Deserialize)]
pub struct UpdateBannerInput {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub link_url: Option<String>,
    pub external_image_url: Option<String>,
    pub position: Option<i32>,
    /// Tri-state (admin banners remake): absent keeps the
    /// stored bound, an explicit `null` clears it back to
    /// unbounded, a value sets it. A plain
    /// `Option<Option<DateTime>>` can NOT express this —
    /// serde maps an explicit `null` to the OUTER `None`,
    /// indistinguishable from absent (CI round 1 of this
    /// remake: a null clear read as "keep" and the no-op
    /// guard 409'd) — so both bounds go through
    /// [`double_option`], which wraps any present value,
    /// null included.
    #[serde(default, deserialize_with = "double_option")]
    pub starts_at: Option<Option<DateTime<Utc>>>,
    #[serde(default, deserialize_with = "double_option")]
    pub ends_at: Option<Option<DateTime<Utc>>>,
    pub is_active: Option<bool>,
}

/// Tri-state field deserializer (admin banners remake):
/// with `#[serde(default)]`, an ABSENT field stays `None`
/// (keep), while any PRESENT field is wrapped in `Some` —
/// so a present `null` arrives as `Some(None)` (clear) and
/// a present value as `Some(Some(v))` (set). Plain nested
/// `Option` deserialization collapses the first two cases.
fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Option::deserialize(deserializer).map(Some)
}

/// The admin banner-list query (admin banners remake): the
/// filters are Strings parsed and validated inside the
/// handler, so a malformed value is the handler's JSON 400,
/// never a plain-text extractor rejection.
#[derive(Deserialize)]
pub struct BannerListQuery {
    pub page: Option<i64>,
    pub limit: Option<i64>,
    pub status: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
}

/// The reorder request: every banner id, in its new
/// carousel order (the exact-set rule lives in
/// [`reorder_banners`]).
#[derive(Deserialize)]
pub struct ReorderBannersInput {
    pub ids: Vec<Uuid>,
}

#[derive(Deserialize)]
pub struct MerchListQuery {
    pub page: Option<i64>,
    pub limit: Option<i64>,
}

// Banner handlers (thin; every one behind the admin guard)

pub async fn list_banners_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<BannerListQuery>,
) -> Result<Json<AdminBannerList>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    // Fail-closed filters: an unknown lifecycle or sort is
    // a 400 naming the allowed set, never a silent ignore.
    let status = match query.status.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(value @ ("live" | "scheduled" | "expired" | "inactive")) => {
            Some(value.to_string())
        }
        Some(_) => {
            return Err(ApiError::bad_request(
                "status must be one of: live, scheduled, expired, inactive",
            ))
        }
    };
    let sort = domain::validate_banner_list_sort(query.sort.as_deref())
        .map_err(ApiError::bad_request)?;
    let q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok(Json(
        list_banners(pool, query.page, query.limit, BannerListFilters { status, q, sort })
            .await?,
    ))
}

pub async fn get_banner_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<AdminBannerDetail>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(get_admin_banner(pool, id).await?))
}

pub async fn create_banner_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<CreateBannerInput>,
) -> Result<(StatusCode, Json<HomeBanner>), ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let banner = create_banner(pool, admin.id, input).await?;
    Ok((StatusCode::CREATED, Json(banner)))
}

pub async fn update_banner_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(patch): Json<UpdateBannerInput>,
) -> Result<Json<HomeBanner>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    Ok(Json(update_banner(&state, admin.id, id, patch).await?))
}

pub async fn delete_banner_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    delete_banner(&state, admin.id, id).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}

pub async fn reorder_banners_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<ReorderBannersInput>,
) -> Result<Json<ReorderBannersResult>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(reorder_banners(pool, admin.id, &input.ids).await?))
}

pub async fn upload_banner_image_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    multipart: Multipart,
) -> Result<Json<HomeBanner>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let form = product_images::read_upload_form(multipart).await?;
    let banner = upload_banner_image(
        &state,
        admin.id,
        id,
        &form.bytes,
        form.content_type.as_deref(),
    )
    .await?;
    Ok(Json(banner))
}

pub async fn delete_banner_image_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<HomeBanner>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    Ok(Json(delete_banner_image(&state, admin.id, id).await?))
}

// ---------------------------------------------------------------------------
// Collections (admin + public landing data)
// ---------------------------------------------------------------------------

/// One curated collection (the membership lives in
/// `collection_products`; the views that carry products are
/// [`CollectionDetail`] and the home feed's sections).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Collection {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub is_active: bool,
    pub position: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const COLLECTION_COLUMNS: &str = "id, slug, title, subtitle, is_active, position, \
    created_at, updated_at";

/// A collection plus its products, in the admin's chosen
/// membership order.
#[derive(Debug, Serialize)]
pub struct CollectionDetail {
    #[serde(flatten)]
    pub collection: Collection,
    pub products: Vec<Product>,
}

/// One collection as the ADMIN surface serves it (admin
/// collections remake): the stored row plus its membership
/// counts — every member, and the members the public
/// surfaces would show right now (active product in an
/// active store, not taken down). The gap between the two
/// counts is the members an admin has curated in that
/// visitors cannot see; before the remake no payload
/// carried either count, so an empty collection and a
/// fully-hidden one were indistinguishable from the list.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct AdminCollection {
    pub id: Uuid,
    pub slug: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub is_active: bool,
    pub position: i32,
    pub product_count: i64,
    pub visible_product_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const ADMIN_COLLECTION_COLUMNS: &str = "c.id, c.slug, c.title, c.subtitle, \
    c.is_active, c.position, \
    (SELECT COUNT(*)::bigint FROM collection_products cp \
      WHERE cp.collection_id = c.id) AS product_count, \
    (SELECT COUNT(*)::bigint FROM collection_products cp \
       JOIN products p ON p.id = cp.product_id \
       JOIN stores s ON s.id = p.store_id \
      WHERE cp.collection_id = c.id AND p.status = 'active' \
        AND s.status = 'active' AND p.admin_hidden_at IS NULL) \
        AS visible_product_count, \
    c.created_at, c.updated_at";

/// One member of an admin collection detail: the full
/// product view plus whether the public surfaces would
/// show it right now — the flag the membership editor
/// labels honestly instead of letting a draft, a taken-down
/// product or a suspended store's product sit in the list
/// indistinguishable from a live one.
#[derive(Debug, Serialize)]
pub struct AdminCollectionMember {
    #[serde(flatten)]
    pub product: Product,
    pub publicly_visible: bool,
}

/// One collection's admin detail (admin collections
/// remake): the admin list row, the COMPLETE membership
/// (never the truncated display load — the membership
/// editor replaces the whole set, so a truncated starting
/// state would delete the tail on save), its raw view
/// counts and its audit history. The view counts come from
/// the append-only `merch_events` beacon — public,
/// unauthenticated, un-deduplicated — so they are view
/// EVENTS (bots and repeats included), never people.
#[derive(Debug, Serialize)]
pub struct AdminCollectionDetail {
    #[serde(flatten)]
    pub collection: AdminCollection,
    pub products: Vec<AdminCollectionMember>,
    pub views_total: i64,
    pub views_today: i64,
    pub audit_entries: Vec<AdminAuditEntry>,
}

/// The admin collection queue's whole-queue summary
/// (admin collections remake): computed over EVERY
/// collection, never the filtered page. `total = active +
/// inactive`; `empty` (no members at all) and
/// `with_hidden_members` (at least one member the public
/// cannot see) overlap the buckets on purpose — they are
/// triage signals, not a partition. `collection_views_total`
/// is the lifetime beacon count from
/// [`merchandising_stats`] — it includes views of
/// since-deleted collections (the events are append-only),
/// so it can exceed the sum over the collections that
/// still exist. `in_feed` / `overflow` state the home-feed
/// cap honestly, as the banner summary does: the feed
/// carries at most [`HOME_COLLECTION_LIMIT`] active
/// collections.
#[derive(Debug, Serialize)]
pub struct AdminCollectionSummary {
    pub total: i64,
    pub active: i64,
    pub inactive: i64,
    pub empty: i64,
    pub with_hidden_members: i64,
    pub collection_views_total: i64,
    pub in_feed: i64,
    pub overflow: i64,
}

/// The summary row as stored (one aggregate SELECT).
#[derive(Debug, FromRow)]
struct CollectionSummaryRow {
    total: i64,
    active: i64,
    inactive: i64,
    empty: i64,
    with_hidden_members: i64,
}

/// Compute the whole-queue collection summary.
pub async fn collection_summary(pool: &PgPool) -> Result<AdminCollectionSummary, ApiError> {
    let row: CollectionSummaryRow = sqlx::query_as(
        "SELECT COUNT(*)::bigint AS total, \
         COUNT(*) FILTER (WHERE c.is_active)::bigint AS active, \
         COUNT(*) FILTER (WHERE NOT c.is_active)::bigint AS inactive, \
         COUNT(*) FILTER (WHERE NOT EXISTS \
             (SELECT 1 FROM collection_products cp \
               WHERE cp.collection_id = c.id))::bigint AS empty, \
         COUNT(*) FILTER (WHERE EXISTS \
             (SELECT 1 FROM collection_products cp \
                JOIN products p ON p.id = cp.product_id \
                JOIN stores s ON s.id = p.store_id \
               WHERE cp.collection_id = c.id \
                 AND NOT (p.status = 'active' AND s.status = 'active' \
                     AND p.admin_hidden_at IS NULL)))::bigint \
             AS with_hidden_members \
         FROM collections c",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("collection summary", e))?;
    let views_total = merchandising_stats(pool).await?.collection_views_total;
    let in_feed = row.active.min(HOME_COLLECTION_LIMIT);
    Ok(AdminCollectionSummary {
        total: row.total,
        active: row.active,
        inactive: row.inactive,
        empty: row.empty,
        with_hidden_members: row.with_hidden_members,
        collection_views_total: views_total,
        in_feed,
        overflow: row.active - in_feed,
    })
}

/// One page of the admin collection queue plus the total
/// count of the FILTERED set and the whole-queue summary.
#[derive(Debug, Serialize)]
pub struct AdminCollectionList {
    pub items: Vec<AdminCollection>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
    pub summary: AdminCollectionSummary,
}

/// The validated admin collection-list filters.
pub struct CollectionListFilters {
    /// `is_active` to match, already validated.
    pub status: Option<bool>,
    /// LIKE-escaped search text (title / subtitle / slug).
    pub q: Option<String>,
    pub sort: domain::CollectionSort,
}

/// Is this database error a unique-violation (SQLSTATE
/// 23505)? The slug and membership uniqueness rules surface
/// through it.
fn is_unique_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .and_then(|db| db.code())
        .is_some_and(|code| code == "23505")
}

/// The admin collection queue (admin collections remake):
/// every collection on the platform (inactive included —
/// the active flag is shown, not applied), filtered by
/// status and search text, in a validated sort, each row
/// carrying its membership counts. Every sort ends in the
/// `id` tiebreaker the pre-remake order lacked: `position`
/// defaults to 0 and `created_at` is transaction-time, so
/// ties are the normal case, and a non-total order can
/// repeat or skip a row across pages and disagree between
/// this list and the home feed (the banner queue's defect,
/// fixed there and here).
pub async fn list_collections(
    pool: &PgPool,
    page: Option<i64>,
    limit: Option<i64>,
    filters: CollectionListFilters,
) -> Result<AdminCollectionList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;
    let order_by = match filters.sort {
        domain::CollectionSort::HomeOrder => "c.position ASC, c.created_at ASC, c.id ASC",
        domain::CollectionSort::Newest => "c.created_at DESC, c.id DESC",
        domain::CollectionSort::Oldest => "c.created_at ASC, c.id ASC",
        domain::CollectionSort::TitleAsc => "c.title ASC, c.id ASC",
    };
    let like = filters.q.as_deref().map(domain::search_like_pattern);
    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM collections c \
         WHERE ($1::boolean IS NULL OR c.is_active = $1) \
           AND ($2::text IS NULL OR c.title ILIKE $2 \
             OR c.subtitle ILIKE $2 OR c.slug ILIKE $2)",
    )
    .bind(filters.status)
    .bind(like.as_deref())
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count collections", e))?;
    let items: Vec<AdminCollection> = sqlx::query_as(&format!(
        "SELECT {ADMIN_COLLECTION_COLUMNS} FROM collections c \
         WHERE ($1::boolean IS NULL OR c.is_active = $1) \
           AND ($2::text IS NULL OR c.title ILIKE $2 \
             OR c.subtitle ILIKE $2 OR c.slug ILIKE $2) \
         ORDER BY {order_by} LIMIT $3 OFFSET $4"
    ))
    .bind(filters.status)
    .bind(like.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list collections", e))?;
    Ok(AdminCollectionList {
        items,
        total,
        page,
        limit,
        summary: collection_summary(pool).await?,
    })
}

/// Load one collection as the admin surface serves it
/// (404 when absent).
pub async fn load_admin_collection(
    pool: &PgPool,
    id: Uuid,
) -> Result<AdminCollection, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {ADMIN_COLLECTION_COLUMNS} FROM collections c WHERE c.id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load admin collection", e))?
    .ok_or_else(|| ApiError::not_found("collection not found"))
}

/// Load one collection row inside a transaction, locked
/// `FOR UPDATE` (404 when absent): the read every
/// collection mutation merges and compares against, so a
/// concurrent write can no longer be silently overwritten
/// by a merge over a stale snapshot (the pre-remake update
/// path's whole-row lost-update race — the banner helper's
/// twin).
async fn load_collection_for_update(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<Collection, ApiError> {
    let collection = sqlx::query_as(&format!(
        "SELECT {COLLECTION_COLUMNS} FROM collections WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("load collection for update", e))?
    .ok_or_else(|| ApiError::not_found("কালেকশন পাওয়া যায়নি — collection not found"))?;
    Ok(collection)
}

/// The member-load ceiling (admin collections remake):
/// display callers pass small explicit limits (the home
/// feed's 8) or the 200 default, but the ADMIN DETAIL
/// passes [`COLLECTION_DETAIL_PRODUCT_LIMIT`] because the
/// membership editor replaces the whole set — a truncated
/// starting state would silently delete the tail on save
/// (the pre-remake editor's data-loss bug: the detail
/// clamped at 200 while membership itself was uncapped).
const COLLECTION_PRODUCT_LOAD_MAX: i64 = 10_000;

/// The explicit limit the admin collection detail loads
/// its membership with: effectively unbounded (membership
/// is capped at 100 on write), never the display default.
const COLLECTION_DETAIL_PRODUCT_LIMIT: i64 = COLLECTION_PRODUCT_LOAD_MAX;

/// Load one collection by id (404 when absent).
pub async fn get_collection(pool: &PgPool, id: Uuid) -> Result<Collection, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {COLLECTION_COLUMNS} FROM collections WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load collection", e))?
    .ok_or_else(|| ApiError::not_found("collection not found"))
}

/// Load one collection by slug (404 when absent).
pub async fn get_collection_by_slug(pool: &PgPool, slug: &str) -> Result<Collection, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {COLLECTION_COLUMNS} FROM collections WHERE slug = $1"
    ))
    .bind(slug)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load collection by slug", e))?
    .ok_or_else(|| ApiError::not_found("collection not found"))
}

/// A collection's products in membership order. `public_only`
/// applies the storefront visibility rule (active product in
/// an active store, not taken down by the platform); the
/// admin form passes false so the picker shows exactly what
/// was picked, drafts included. `now` is the instant flash
/// prices resolve against: every present-time caller passes
/// the real clock; the home feed builder passes its own
/// instant, so an admin preview at a scheduled instant sees
/// the collection badges that instant will carry (admin home
/// preview remake — before, this loader read the real clock
/// itself and the preview's collection badges leaked it).
pub async fn load_collection_products(
    pool: &PgPool,
    collection_id: Uuid,
    public_only: bool,
    limit: Option<i64>,
    now: DateTime<Utc>,
) -> Result<Vec<Product>, ApiError> {
    let visibility = if public_only {
        "AND p.status = 'active' AND s.status = 'active' AND p.admin_hidden_at IS NULL"
    } else {
        ""
    };
    let limit = limit.unwrap_or(200).clamp(1, COLLECTION_PRODUCT_LOAD_MAX);
    let mut products: Vec<Product> = sqlx::query_as(&format!(
        "SELECT {PRODUCT_COLUMNS} FROM collection_products cp \
         JOIN products p ON p.id = cp.product_id \
         JOIN stores s ON s.id = p.store_id \
         {PRODUCT_RATING_JOIN} \
         WHERE cp.collection_id = $1 {visibility} \
         ORDER BY cp.position ASC, cp.product_id ASC LIMIT $2"
    ))
    .bind(collection_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load collection products", e))?
    .into_iter()
    .map(with_stock_status)
    .collect();
    attach_flash_prices(pool, &mut products, now).await?;
    Ok(products)
}

/// The full detail view of one collection (admin visibility
/// for the products — see [`load_collection_products`]).
pub async fn collection_detail(
    pool: &PgPool,
    collection: Collection,
) -> Result<CollectionDetail, ApiError> {
    let products =
        load_collection_products(pool, collection.id, false, None, Utc::now()).await?;
    Ok(CollectionDetail {
        collection,
        products,
    })
}

/// One collection's admin detail (admin collections
/// remake): the admin list row, the complete membership
/// with a per-member public-visibility flag, its raw view
/// counts and its audit history (404 when absent).
pub async fn get_admin_collection(
    pool: &PgPool,
    id: Uuid,
) -> Result<AdminCollectionDetail, ApiError> {
    let collection = load_admin_collection(pool, id).await?;
    let products = load_collection_products(
        pool,
        id,
        false,
        Some(COLLECTION_DETAIL_PRODUCT_LIMIT),
        Utc::now(),
    )
    .await?;
    // The per-member visibility flag: the same triple the
    // public loader filters on, evaluated per member so the
    // editor can label the ones visitors cannot see. The
    // product view itself carries the product and takedown
    // state but not the store's status — hence this probe.
    let flags: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT cp.product_id, \
         (p.status = 'active' AND s.status = 'active' \
             AND p.admin_hidden_at IS NULL) \
         FROM collection_products cp \
         JOIN products p ON p.id = cp.product_id \
         JOIN stores s ON s.id = p.store_id \
         WHERE cp.collection_id = $1",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("collection member visibility", e))?;
    let visible: std::collections::HashMap<Uuid, bool> = flags.into_iter().collect();
    let members = products
        .into_iter()
        .map(|product| {
            let publicly_visible = visible.get(&product.id).copied().unwrap_or(false);
            AdminCollectionMember {
                product,
                publicly_visible,
            }
        })
        .collect();
    let (views_total, views_today): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*)::bigint, \
         COUNT(*) FILTER (WHERE (created_at AT TIME ZONE 'Asia/Dhaka')::date \
             = (now() AT TIME ZONE 'Asia/Dhaka')::date)::bigint \
         FROM merch_events WHERE kind = 'collection_view' AND target_id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count collection views", e))?;
    Ok(AdminCollectionDetail {
        collection,
        products: members,
        views_total,
        views_today,
        audit_entries: list_audit_for_target(pool, "collection", &id.to_string(), 20).await?,
    })
}

/// The PUBLIC landing view of one collection, by slug: an
/// inactive collection is a 404 (it is not a page the
/// platform currently publishes), and the products are the
/// publicly visible ones in membership order.
pub async fn public_collection_by_slug(
    pool: &PgPool,
    slug: &str,
) -> Result<CollectionDetail, ApiError> {
    let collection = get_collection_by_slug(pool, slug).await?;
    if !collection.is_active {
        return Err(ApiError::not_found("collection not found"));
    }
    let products =
        load_collection_products(pool, collection.id, true, None, Utc::now()).await?;
    Ok(CollectionDetail {
        collection,
        products,
    })
}

/// Create a collection (admin collections remake: the
/// insert and its `collection.create` audit row commit in
/// ONE transaction — before the remake, no collection
/// mutation wrote an audit row at all). The slug is unique
/// across the platform (it is a URL namespace) — a
/// collision is a 409.
pub async fn create_collection(
    pool: &PgPool,
    admin_id: Uuid,
    input: CreateCollectionInput,
) -> Result<Collection, ApiError> {
    // Slug and title stay Options in the input so a missing
    // one reaches this validation as a JSON 400 instead of
    // dying in the body extractor as a plain-text rejection
    // (the remade surfaces' pattern).
    let slug = domain::validate_collection_slug(input.slug.as_deref().unwrap_or("").trim())
        .map_err(ApiError::bad_request)?
        .to_string();
    let title = domain::validate_merch_title(input.title.as_deref().unwrap_or(""))
        .map_err(ApiError::bad_request)?;
    let subtitle =
        domain::validate_merch_subtitle(input.subtitle.as_deref(), domain::MAX_COLLECTION_SUBTITLE_CHARS)
            .map_err(ApiError::bad_request)?;
    let is_active = input.is_active.unwrap_or(true);
    let position = input.position.unwrap_or(0);
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin create collection", e))?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO collections (slug, title, subtitle, is_active, position) \
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(&slug)
    .bind(&title)
    .bind(&subtitle)
    .bind(is_active)
    .bind(position)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            ApiError::conflict(format!(
                "a collection with the slug '{slug}' already exists — \
                 '{slug}' স্লাগের একটি কালেকশন ইতিমধ্যে আছে"
            ))
        } else {
            ApiError::internal("create collection", e)
        }
    })?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "collection.create",
        "collection",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "slug": slug,
            "title": title,
            "position": position,
            "is_active": is_active,
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit create collection", e))?;
    get_collection(pool, id).await
}

/// Update a collection (admin collections remake):
/// provided fields override, absent fields keep their
/// stored values, and the MERGED row passes create's
/// validation. The subtitle follows the platform's
/// text-field convention (the Wave 18 branding rule): an
/// empty or whitespace-only string CLEARS it; absent (or
/// JSON `null`, which deserializes identically) keeps it.
///
/// The mutation canon applies: the row is locked
/// `FOR UPDATE` inside one transaction (the pre-remake
/// path merged over an unlocked read and wrote the whole
/// row, so two admins editing different fields silently
/// reverted each other — including reactivating a
/// deactivated collection); a patch whose merged,
/// validated result equals the stored row is a no-op — a
/// 409 that writes NOTHING (no `updated_at` bump, no
/// audit row); a real change writes the row and ONE
/// `collection.update` audit row naming the changed keys
/// in the same transaction. A slug change into another
/// collection's slug is the same 409 as a colliding
/// create. NOTE the slug is the public URL: renaming one
/// 404s the old landing address — there is no redirect.
pub async fn update_collection(
    pool: &PgPool,
    admin_id: Uuid,
    id: Uuid,
    patch: UpdateCollectionInput,
) -> Result<Collection, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin update collection", e))?;
    let existing = load_collection_for_update(&mut tx, id).await?;
    let slug = match patch.slug.as_deref() {
        Some(raw) => domain::validate_collection_slug(raw.trim())
            .map_err(ApiError::bad_request)?
            .to_string(),
        None => existing.slug.clone(),
    };
    let title = match patch.title.as_deref() {
        Some(raw) => domain::validate_merch_title(raw).map_err(ApiError::bad_request)?,
        None => existing.title.clone(),
    };
    let subtitle = match patch.subtitle.as_deref() {
        Some(raw) => domain::validate_merch_subtitle(
            Some(raw),
            domain::MAX_COLLECTION_SUBTITLE_CHARS,
        )
        .map_err(ApiError::bad_request)?,
        None => existing.subtitle.clone(),
    };
    let is_active = patch.is_active.unwrap_or(existing.is_active);
    let position = patch.position.unwrap_or(existing.position);
    // The no-op check sits AFTER validation, against the
    // locked row: validation normalises (trims, blank →
    // null), so a re-sent title with different padding is
    // correctly a no-op too.
    let mut changed_keys: Vec<&str> = Vec::new();
    if slug != existing.slug {
        changed_keys.push("slug");
    }
    if title != existing.title {
        changed_keys.push("title");
    }
    if subtitle != existing.subtitle {
        changed_keys.push("subtitle");
    }
    if is_active != existing.is_active {
        changed_keys.push("is_active");
    }
    if position != existing.position {
        changed_keys.push("position");
    }
    if changed_keys.is_empty() {
        return Err(ApiError::conflict(
            "কালেকশনটি ইতিমধ্যে এমনই আছে — কোনো পরিবর্তন হয়নি \
             (the collection already has these values — nothing changed)",
        ));
    }
    sqlx::query(
        "UPDATE collections SET slug = $2, title = $3, subtitle = $4, \
         is_active = $5, position = $6, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&slug)
    .bind(&title)
    .bind(&subtitle)
    .bind(is_active)
    .bind(position)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            ApiError::conflict(format!(
                "a collection with the slug '{slug}' already exists — \
                 '{slug}' স্লাগের একটি কালেকশন ইতিমধ্যে আছে"
            ))
        } else {
            ApiError::internal("update collection", e)
        }
    })?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "collection.update",
        "collection",
        Some(&id.to_string()),
        Some(serde_json::json!({ "changed_keys": changed_keys })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit update collection", e))?;
    get_collection(pool, id).await
}

/// Delete a collection (admin collections remake): a
/// hard delete, kept from the banner precedent — a
/// collection is platform-owned ephemeral merchandising
/// with no transactional history; its membership rows
/// cascade (they mean nothing without it) and the
/// products themselves are untouched. Deactivation
/// (`is_active`) is the reversible removal the UI offers
/// first. The delete and its `collection.delete` audit
/// row commit in ONE transaction, the row locked
/// `FOR UPDATE`, and the audit detail is a full snapshot
/// — including the member count and the lifetime view
/// count, because the append-only `merch_events` rows
/// survive the delete but lose their title join, so this
/// detail is the surviving record (the category-delete
/// rule).
pub async fn delete_collection(
    pool: &PgPool,
    admin_id: Uuid,
    id: Uuid,
) -> Result<(), ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin delete collection", e))?;
    let existing = load_collection_for_update(&mut tx, id).await?;
    let product_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM collection_products WHERE collection_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("count collection members for delete", e))?;
    let views_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM merch_events \
         WHERE kind = 'collection_view' AND target_id = $1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("count collection views for delete", e))?;
    sqlx::query("DELETE FROM collections WHERE id = $1")
        .bind(existing.id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("delete collection", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "collection.delete",
        "collection",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "slug": existing.slug,
            "title": existing.title,
            "position": existing.position,
            "is_active": existing.is_active,
            "product_count": product_count,
            "collection_views_total": views_total,
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit delete collection", e))?;
    Ok(())
}

/// The reorder acknowledgement: the new order itself is
/// read back through the list, so the response carries
/// only the fact and the count.
#[derive(Debug, Serialize)]
pub struct ReorderCollectionsResult {
    pub reordered: bool,
    pub count: i64,
}

/// Reorder all collections (admin collections remake):
/// the request names EVERY collection id in its new order
/// (the store-pages exact-set rule) and the positions are
/// restamped `0..n` in one transaction — which also heals
/// the duplicate and negative positions free-form position
/// editing accumulates. A set that is not exactly the
/// platform's collections (missing, unknown or duplicated
/// id) is a 400 that writes nothing. Audited as
/// `collection.reorder` with no single target (the
/// category-reorder precedent).
pub async fn reorder_collections(
    pool: &PgPool,
    admin_id: Uuid,
    ids: &[Uuid],
) -> Result<ReorderCollectionsResult, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin reorder collections", e))?;
    let stored: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM collections FOR UPDATE")
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("lock collections for reorder", e))?;
    let mut sorted_stored = stored.clone();
    sorted_stored.sort();
    let mut sorted_ids = ids.to_vec();
    sorted_ids.sort();
    if sorted_stored != sorted_ids {
        return Err(ApiError::bad_request(
            "তালিকাটি সব কালেকশনের হুবহু সেট নয় — কোনোটি বাদ, অচেনা বা দুবার আছে \
             (the list must name every collection exactly once)",
        ));
    }
    for (index, collection_id) in ids.iter().enumerate() {
        sqlx::query("UPDATE collections SET position = $2, updated_at = now() WHERE id = $1")
            .bind(collection_id)
            .bind(index as i32)
            .execute(&mut *tx)
            .await
            .map_err(|e| ApiError::internal("restamp collection position", e))?;
    }
    record_admin_action(
        &mut *tx,
        admin_id,
        "collection.reorder",
        "collection",
        None,
        Some(serde_json::json!({ "count": ids.len() })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit reorder collections", e))?;
    Ok(ReorderCollectionsResult {
        reordered: true,
        count: ids.len() as i64,
    })
}

/// Replace a collection's membership with the given ordered
/// product list, in ONE transaction: the list IS the order
/// (position = index). Every named product must exist (a
/// picker typo must not silently drop a slot), and a product
/// named twice is a 400 — the membership's primary key would
/// refuse it anyway, but the admin deserves the reason, not
/// a constraint name. An empty list clears the collection.
///
/// Membership admission is existence-only BY DESIGN (admin
/// collections remake, confirming the pre-remake rule and
/// the flash-sale precedent): a draft, archived, taken-down
/// or suspended-store product may be a member — the public
/// reads filter it out while it is non-public and it
/// reappears if it becomes public again; the admin detail
/// labels each member's current visibility instead of the
/// write refusing it. The size is capped by the shared
/// domain rule ([`domain::MAX_COLLECTION_PRODUCTS`]) the
/// store collections already obey — before the remake the
/// platform path was uncapped, which is also what made the
/// old detail truncation destructive.
///
/// The mutation canon applies (admin collections remake):
/// the collection row is locked `FOR UPDATE` as the
/// transaction's first statement — serializing concurrent
/// replaces (which previously merged into a UNION of both
/// lists) and turning a racing delete into a clean 404
/// instead of an FK-violation 500 or a phantom success —
/// and ONE `collection.set_products` audit row commits
/// with the replace.
pub async fn set_collection_products(
    pool: &PgPool,
    admin_id: Uuid,
    collection_id: Uuid,
    product_ids: Vec<Uuid>,
) -> Result<CollectionDetail, ApiError> {
    let mut seen = std::collections::HashSet::new();
    for product_id in &product_ids {
        if !seen.insert(*product_id) {
            return Err(ApiError::bad_request(format!(
                "product {product_id} appears twice in the list — \
                 পণ্যটি তালিকায় দুবার আছে"
            )));
        }
    }
    domain::validate_collection_product_count(product_ids.len() as i64)
        .map_err(ApiError::bad_request)?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin collection membership transaction", e))?;
    let collection = load_collection_for_update(&mut tx, collection_id).await?;
    let previous_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM collection_products WHERE collection_id = $1",
    )
    .bind(collection_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("count previous collection membership", e))?;
    for product_id in &product_ids {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM products WHERE id = $1)")
                .bind(product_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| ApiError::internal("check collection product exists", e))?;
        if !exists {
            return Err(ApiError::bad_request(format!(
                "product {product_id} does not exist — পণ্যটি পাওয়া যায়নি"
            )));
        }
    }
    sqlx::query("DELETE FROM collection_products WHERE collection_id = $1")
        .bind(collection_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("clear collection membership", e))?;
    for (position, product_id) in product_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO collection_products (collection_id, product_id, position) \
             VALUES ($1, $2, $3)",
        )
        .bind(collection_id)
        .bind(product_id)
        .bind(i32::try_from(position).unwrap_or(i32::MAX))
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("insert collection membership", e))?;
    }
    record_admin_action(
        &mut *tx,
        admin_id,
        "collection.set_products",
        "collection",
        Some(&collection_id.to_string()),
        Some(serde_json::json!({
            "product_count": product_ids.len(),
            "previous_product_count": previous_count,
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit collection membership", e))?;
    collection_detail(pool, collection).await
}

// Collection request shapes

#[derive(Deserialize)]
pub struct CreateCollectionInput {
    // Options so a missing slug/title reaches the domain
    // validation as a JSON 400 instead of dying in the
    // body extractor (the remade surfaces' pattern).
    pub slug: Option<String>,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub is_active: Option<bool>,
    pub position: Option<i32>,
}

#[derive(Deserialize)]
pub struct UpdateCollectionInput {
    pub slug: Option<String>,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub is_active: Option<bool>,
    pub position: Option<i32>,
}

#[derive(Deserialize)]
pub struct SetCollectionProductsInput {
    pub product_ids: Vec<Uuid>,
}

/// The admin collection-list query (admin collections
/// remake): the filters are Strings parsed and validated
/// inside the handler, so a malformed value is the
/// handler's JSON 400, never a plain-text extractor
/// rejection.
#[derive(Deserialize)]
pub struct CollectionListQuery {
    pub page: Option<i64>,
    pub limit: Option<i64>,
    pub status: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
}

/// The reorder request: every collection id, in its new
/// home-page order (the exact-set rule lives in
/// [`reorder_collections`]).
#[derive(Deserialize)]
pub struct ReorderCollectionsInput {
    pub ids: Vec<Uuid>,
}

// Collection handlers (thin; admin writes behind the guard)

pub async fn list_collections_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<CollectionListQuery>,
) -> Result<Json<AdminCollectionList>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    // Fail-closed filters: an unknown status or sort is a
    // 400 naming the allowed set, never a silent ignore.
    let status = match query.status.as_deref().map(str::trim) {
        None | Some("") => None,
        Some("active") => Some(true),
        Some("inactive") => Some(false),
        Some(_) => {
            return Err(ApiError::bad_request(
                "status must be one of: active, inactive",
            ))
        }
    };
    let sort = domain::validate_collection_list_sort(query.sort.as_deref())
        .map_err(ApiError::bad_request)?;
    let q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok(Json(
        list_collections(
            pool,
            query.page,
            query.limit,
            CollectionListFilters { status, q, sort },
        )
        .await?,
    ))
}

pub async fn create_collection_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<CreateCollectionInput>,
) -> Result<(StatusCode, Json<Collection>), ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let collection = create_collection(pool, admin.id, input).await?;
    Ok((StatusCode::CREATED, Json(collection)))
}

pub async fn get_collection_admin_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<AdminCollectionDetail>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(get_admin_collection(pool, id).await?))
}

pub async fn update_collection_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(patch): Json<UpdateCollectionInput>,
) -> Result<Json<Collection>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(update_collection(pool, admin.id, id, patch).await?))
}

pub async fn delete_collection_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    delete_collection(pool, admin.id, id).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}

pub async fn reorder_collections_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<ReorderCollectionsInput>,
) -> Result<Json<ReorderCollectionsResult>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(
        reorder_collections(pool, admin.id, &input.ids).await?,
    ))
}

pub async fn set_collection_products_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(input): Json<SetCollectionProductsInput>,
) -> Result<Json<CollectionDetail>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(
        set_collection_products(pool, admin.id, id, input.product_ids).await?,
    ))
}

/// The public collection landing data (see
/// [`public_collection_by_slug`]).
pub async fn get_collection_public_handler(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> Result<(HeaderMap, Json<CollectionDetail>), ApiError> {
    let pool = state.require_pool()?;
    let detail = public_collection_by_slug(pool, &slug).await?;
    Ok((public_cache_headers(true), Json(detail)))
}

// ---------------------------------------------------------------------------
// Flash sales (admin)
// ---------------------------------------------------------------------------

/// One flash sale as the admin lists serve it, with its item
/// count folded in.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct FlashSale {
    pub id: Uuid,
    pub title: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub is_active: bool,
    /// How many products the sale carries (0 until items are
    /// set — a sale with no items is a window, not an event).
    #[sqlx(default)]
    pub item_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

const FLASH_SALE_COLUMNS: &str = "fs.id, fs.title, fs.starts_at, fs.ends_at, fs.is_active, \
    (SELECT COUNT(*)::bigint FROM flash_sale_items fsi WHERE fsi.flash_sale_id = fs.id) \
        AS item_count, \
    fs.created_at, fs.updated_at";

/// The flash-sale lifecycle as SQL (admin flash sales
/// remake): the one CASE every admin flash read shares —
/// the status filter and the summary buckets both speak
/// it, and it mirrors `domain::flash_lifecycle` term for
/// term (inactive dominates; expiry is `ends_at <= now()`
/// — a sale is gone AT its end second, the half-open rule;
/// the coupon status CASE, which stays live at its end
/// instant, must NOT be copied here). `fs` is the
/// `flash_sales` alias.
const FLASH_SALE_STATUS_SQL: &str = "CASE WHEN NOT fs.is_active THEN 'inactive' \
    WHEN fs.ends_at <= now() THEN 'expired' \
    WHEN fs.starts_at > now() THEN 'scheduled' \
    ELSE 'live' END";

/// One flash sale as the ADMIN surface serves it: the
/// shared [`FlashSale`] facts plus the derived lifecycle
/// (`domain::flash_lifecycle` over the server clock — the
/// admin list no longer re-derives it in the browser, and
/// an inactive sale now carries its state too: the
/// pre-remake page showed a lifecycle badge only for
/// active sales, computed on the browser's clock).
#[derive(Debug, Serialize)]
pub struct AdminFlashSale {
    #[serde(flatten)]
    pub sale: FlashSale,
    /// `live` | `scheduled` | `expired` | `inactive`.
    pub status: String,
}

/// Build the admin view of one flash sale row at `now`.
fn admin_flash_sale(sale: FlashSale, now: DateTime<Utc>) -> AdminFlashSale {
    let status = domain::flash_lifecycle(
        sale.is_active,
        sale.starts_at.timestamp(),
        sale.ends_at.timestamp(),
        now.timestamp(),
    )
    .to_string();
    AdminFlashSale { sale, status }
}

/// The admin flash-sale queue's whole-queue summary
/// (admin flash sales remake): computed over EVERY sale,
/// never the filtered page, in aggregate statements on
/// the DB clock. The four lifecycle buckets partition the
/// queue (`total = live + scheduled + expired +
/// inactive`); `empty` (no items at all — a window, not
/// an event) overlaps the buckets on purpose, a triage
/// signal. `units_sold_total` is the platform lifetime
/// of the ONE cap aggregate ([`FLASH_UNITS_SOLD_SQL`]
/// without its per-sale filter): units sold at a sale
/// price, across every sale that still exists — deleting
/// a sale removes its units from this total (the
/// aggregate joins the sale's rows), which is exactly
/// why the delete audit snapshots each item's count.
/// `ending_within_24h` / `ending_within_7d` are
/// live-subsets, never buckets.
#[derive(Debug, Serialize)]
pub struct AdminFlashSaleSummary {
    pub total: i64,
    pub live: i64,
    pub scheduled: i64,
    pub expired: i64,
    pub inactive: i64,
    pub empty: i64,
    pub items_total: i64,
    pub units_sold_total: i64,
    pub ending_within_24h: i64,
    pub ending_within_7d: i64,
}

/// The summary row as stored (one aggregate SELECT).
#[derive(Debug, FromRow)]
struct FlashSaleSummaryRow {
    total: i64,
    live: i64,
    scheduled: i64,
    expired: i64,
    inactive: i64,
    empty: i64,
    items_total: i64,
    ending_within_24h: i64,
    ending_within_7d: i64,
}

/// Compute the whole-queue flash-sale summary.
pub async fn flash_sale_summary(pool: &PgPool) -> Result<AdminFlashSaleSummary, ApiError> {
    let row: FlashSaleSummaryRow = sqlx::query_as(&format!(
        "SELECT COUNT(*)::bigint AS total, \
         COUNT(*) FILTER (WHERE ({FLASH_SALE_STATUS_SQL}) = 'live')::bigint AS live, \
         COUNT(*) FILTER (WHERE ({FLASH_SALE_STATUS_SQL}) = 'scheduled')::bigint \
             AS scheduled, \
         COUNT(*) FILTER (WHERE ({FLASH_SALE_STATUS_SQL}) = 'expired')::bigint AS expired, \
         COUNT(*) FILTER (WHERE ({FLASH_SALE_STATUS_SQL}) = 'inactive')::bigint \
             AS inactive, \
         COUNT(*) FILTER (WHERE NOT EXISTS \
             (SELECT 1 FROM flash_sale_items fsi \
               WHERE fsi.flash_sale_id = fs.id))::bigint AS empty, \
         (SELECT COUNT(*)::bigint FROM flash_sale_items)::bigint AS items_total, \
         COUNT(*) FILTER (WHERE ({FLASH_SALE_STATUS_SQL}) = 'live' \
             AND fs.ends_at <= now() + interval '24 hours')::bigint \
             AS ending_within_24h, \
         COUNT(*) FILTER (WHERE ({FLASH_SALE_STATUS_SQL}) = 'live' \
             AND fs.ends_at <= now() + interval '7 days')::bigint AS ending_within_7d \
         FROM flash_sales fs"
    ))
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("flash sale summary", e))?;
    // The cap aggregate over every sale at once: the same
    // joins and the same price-equality as
    // FLASH_UNITS_SOLD_SQL, minus the per-sale binds.
    let units_sold_total: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(oi.quantity), 0)::bigint \
         FROM order_items oi \
         JOIN sub_orders so ON so.id = oi.sub_order_id \
         JOIN orders o ON o.id = so.order_id \
         JOIN flash_sale_items fsi \
           ON fsi.product_id = oi.product_id \
         JOIN flash_sales fs ON fs.id = fsi.flash_sale_id \
         WHERE so.status <> 'cancelled' \
           AND o.created_at >= fs.starts_at AND o.created_at < fs.ends_at \
           AND oi.unit_price_poisha = fsi.sale_price_poisha + COALESCE( \
               (SELECT pv.price_delta_poisha FROM product_variants pv \
                 WHERE pv.id = oi.variant_id), 0)",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("flash sale units sold total", e))?;
    Ok(AdminFlashSaleSummary {
        total: row.total,
        live: row.live,
        scheduled: row.scheduled,
        expired: row.expired,
        inactive: row.inactive,
        empty: row.empty,
        items_total: row.items_total,
        units_sold_total,
        ending_within_24h: row.ending_within_24h,
        ending_within_7d: row.ending_within_7d,
    })
}

/// One page of the admin flash-sale queue plus the total
/// count of the FILTERED set and the whole-queue summary.
#[derive(Debug, Serialize)]
pub struct AdminFlashSaleList {
    pub items: Vec<AdminFlashSale>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
    pub summary: AdminFlashSaleSummary,
}

/// The validated admin flash-sale-list filters.
pub struct FlashSaleListFilters {
    /// One lifecycle value, already validated.
    pub status: Option<String>,
    /// LIKE-escaped search text (title).
    pub q: Option<String>,
    pub sort: domain::FlashSort,
}

/// One flash sale item as the admin editor shows it: the
/// product's identity and CURRENT base price next to the
/// sale terms, plus the live cap accounting (units already
/// sold at the sale price, and what remains of the cap).
#[derive(Debug, Serialize)]
pub struct FlashSaleItemView {
    pub product_id: Uuid,
    pub product_title: String,
    pub base_price_poisha: i64,
    pub sale_price_poisha: i64,
    pub stock_cap: Option<i32>,
    pub sold_at_sale: i64,
    /// Units still sellable at the sale price; null when the
    /// item is uncapped.
    pub cap_remaining: Option<i64>,
}

/// One flash sale item as the ADMIN detail serves it
/// (admin flash sales remake): the editor's item view
/// plus the facts the write path deliberately does NOT
/// filter on — the owning store, the product's own
/// status, the store's status, the admin takedown flag —
/// and the derived `publicly_visible`: whether a buyer
/// can actually reach this product right now (the read
/// triple: product active + store active + not taken
/// down). Item admission is existence-only (the
/// collections rule), and price resolution is
/// visibility-blind by design — the cart and checkout
/// gates are what stop a hidden product's sale — so a
/// live sale CAN carry an item nobody can buy, and the
/// admin surface must say so on the item, not discover
/// it from a seller's complaint.
#[derive(Debug, Serialize)]
pub struct AdminFlashSaleItemView {
    #[serde(flatten)]
    pub item: FlashSaleItemView,
    pub store_id: Uuid,
    pub store_slug: String,
    pub store_name: String,
    /// The product's own lifecycle: `draft` | `active` |
    /// `archived`.
    pub product_status: String,
    /// The owning store's status: `active` | `suspended`.
    pub store_status: String,
    /// When an admin took the product down, if ever.
    pub admin_hidden_at: Option<DateTime<Utc>>,
    pub publicly_visible: bool,
}

/// A flash sale's admin detail: the admin list row, every
/// item with its product facts, visibility flags and cap
/// accounting, the sale's total units sold at sale prices,
/// and its audit history.
#[derive(Debug, Serialize)]
pub struct AdminFlashSaleDetail {
    #[serde(flatten)]
    pub sale: AdminFlashSale,
    pub items: Vec<AdminFlashSaleItemView>,
    /// Sum of the items' `sold_at_sale` — the sale's own
    /// total under the one cap aggregate.
    pub units_sold_total: i64,
    pub audit_entries: Vec<AdminAuditEntry>,
}

/// The admin flash-sale queue (admin flash sales remake):
/// every sale on the platform (windows and the active flag
/// are shown, not applied — the lifecycle rides each row
/// as `status`), filtered by lifecycle and search text, in
/// a validated sort. Every sort ends in the `id`
/// tiebreaker the pre-remake order lacked: `created_at` is
/// transaction-time, so sales created in one request batch
/// tie, and a non-total order can repeat or skip a row
/// across pages (the banner queue's defect, fixed there
/// and here). The default keeps the pre-remake order —
/// newest window first.
pub async fn list_flash_sales(
    pool: &PgPool,
    page: Option<i64>,
    limit: Option<i64>,
    filters: FlashSaleListFilters,
) -> Result<AdminFlashSaleList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;
    let order_by = match filters.sort {
        domain::FlashSort::WindowStart => "fs.starts_at DESC, fs.created_at DESC, fs.id DESC",
        domain::FlashSort::Newest => "fs.created_at DESC, fs.id DESC",
        domain::FlashSort::Oldest => "fs.created_at ASC, fs.id ASC",
        domain::FlashSort::EndingSoon => "fs.ends_at ASC, fs.id ASC",
    };
    let like = filters.q.as_deref().map(domain::search_like_pattern);
    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM flash_sales fs \
         WHERE ($1::text IS NULL OR ({FLASH_SALE_STATUS_SQL}) = $1) \
           AND ($2::text IS NULL OR fs.title ILIKE $2)"
    ))
    .bind(filters.status.as_deref())
    .bind(like.as_deref())
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count flash sales", e))?;
    let rows: Vec<FlashSale> = sqlx::query_as(&format!(
        "SELECT {FLASH_SALE_COLUMNS} FROM flash_sales fs \
         WHERE ($1::text IS NULL OR ({FLASH_SALE_STATUS_SQL}) = $1) \
           AND ($2::text IS NULL OR fs.title ILIKE $2) \
         ORDER BY {order_by} LIMIT $3 OFFSET $4"
    ))
    .bind(filters.status.as_deref())
    .bind(like.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list flash sales", e))?;
    let now = Utc::now();
    let items = rows
        .into_iter()
        .map(|row| admin_flash_sale(row, now))
        .collect();
    Ok(AdminFlashSaleList {
        items,
        total,
        page,
        limit,
        summary: flash_sale_summary(pool).await?,
    })
}

/// Load one flash sale by id (404 when absent).
pub async fn get_flash_sale(pool: &PgPool, id: Uuid) -> Result<FlashSale, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {FLASH_SALE_COLUMNS} FROM flash_sales fs WHERE fs.id = $1"
    ))
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load flash sale", e))?
    .ok_or_else(|| ApiError::not_found("flash sale not found"))
}

/// One item row of the admin detail, as stored (the
/// editor's facts plus the visibility facts).
#[derive(Debug, FromRow)]
struct AdminFlashItemRow {
    product_id: Uuid,
    product_title: String,
    base_price_poisha: i64,
    sale_price_poisha: i64,
    stock_cap: Option<i32>,
    store_id: Uuid,
    store_slug: String,
    store_name: String,
    product_status: String,
    store_status: String,
    admin_hidden_at: Option<DateTime<Utc>>,
}

/// A flash sale's admin detail (admin flash sales remake):
/// the sale plus every item with its product facts, its
/// visibility flags and the cap accounting from the ONE
/// aggregate the price resolution itself uses — the sold
/// numbers here are the resolution's numbers, never a
/// second definition.
pub async fn admin_flash_sale_detail(
    pool: &PgPool,
    id: Uuid,
) -> Result<AdminFlashSaleDetail, ApiError> {
    let sale = get_flash_sale(pool, id).await?;
    let rows: Vec<AdminFlashItemRow> = sqlx::query_as(
        "SELECT fsi.product_id, p.title AS product_title, \
         p.price_poisha AS base_price_poisha, fsi.sale_price_poisha, fsi.stock_cap, \
         p.store_id, s.slug AS store_slug, s.name AS store_name, \
         p.status AS product_status, s.status AS store_status, p.admin_hidden_at \
         FROM flash_sale_items fsi \
         JOIN products p ON p.id = fsi.product_id \
         JOIN stores s ON s.id = p.store_id \
         WHERE fsi.flash_sale_id = $1 \
         ORDER BY (p.price_poisha - fsi.sale_price_poisha) DESC, p.title ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load flash sale item views", e))?;
    let product_ids: Vec<Uuid> = rows.iter().map(|row| row.product_id).collect();
    let sold = flash_units_sold(pool, id, &product_ids).await?;
    let mut units_sold_total: i64 = 0;
    let items = rows
        .into_iter()
        .map(|row| {
            let sold_at_sale = sold.get(&row.product_id).copied().unwrap_or(0);
            units_sold_total += sold_at_sale;
            AdminFlashSaleItemView {
                publicly_visible: row.product_status == "active"
                    && row.store_status == "active"
                    && row.admin_hidden_at.is_none(),
                item: FlashSaleItemView {
                    product_id: row.product_id,
                    product_title: row.product_title,
                    base_price_poisha: row.base_price_poisha,
                    sale_price_poisha: row.sale_price_poisha,
                    stock_cap: row.stock_cap,
                    sold_at_sale,
                    cap_remaining: row
                        .stock_cap
                        .map(|cap| (i64::from(cap) - sold_at_sale).max(0)),
                },
                store_id: row.store_id,
                store_slug: row.store_slug,
                store_name: row.store_name,
                product_status: row.product_status,
                store_status: row.store_status,
                admin_hidden_at: row.admin_hidden_at,
            }
        })
        .collect();
    Ok(AdminFlashSaleDetail {
        sale: admin_flash_sale(sale, Utc::now()),
        items,
        units_sold_total,
        audit_entries: list_audit_for_target(pool, "flash_sale", &id.to_string(), 20).await?,
    })
}

/// Load one flash sale row inside a transaction, locked
/// `FOR UPDATE` (404 when absent): the read every flash
/// mutation merges and compares against, so a concurrent
/// write can no longer be silently overwritten by a merge
/// over a stale snapshot, and a write racing a delete can
/// no longer write into a sale that is already gone (the
/// pre-remake update merged over an unlocked pool read,
/// and set-items loaded the sale the same way — the
/// collections race class, present here in full).
async fn load_flash_sale_for_update(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<FlashSale, ApiError> {
    sqlx::query_as(&format!(
        "SELECT {FLASH_SALE_COLUMNS} FROM flash_sales fs WHERE fs.id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("load flash sale for update", e))?
    .ok_or_else(|| ApiError::not_found("ফ্ল্যাশ সেল পাওয়া যায়নি — flash sale not found"))
}

/// Serialise every flash-sale write that asserts the
/// one-live-sale invariant (admin flash sales remake):
/// the overlap gate is a COUNT under READ COMMITTED, so
/// two concurrent creates could both count zero and both
/// commit — two live sales. There is no pre-existing row
/// to lock on a create (the first sale ever has nothing
/// to lock), so the anchor is a transaction-scoped
/// advisory lock on a constant key — the OTP throttle's
/// pattern (Wave 41), with a constant instead of a phone:
/// the invariant is table-wide, so every writer contends
/// on the same key. Taken as the first statement of the
/// create and update transactions; it releases at
/// commit/rollback and never leaks across requests.
async fn lock_flash_sale_writes(tx: &mut Transaction<'_, sqlx::Postgres>) -> Result<(), ApiError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1))")
        .bind("flash_sales")
        .execute(&mut **tx)
        .await
        .map_err(|e| ApiError::internal("lock flash sale writes", e))?;
    Ok(())
}

/// Units sold at ONE GIVEN price for one product inside
/// one window (admin flash sales remake): the cap
/// aggregate ([`FLASH_UNITS_SOLD_SQL`]) with the price as
/// a parameter instead of read from the item row. The
/// cap guardrail in `set_flash_sale_items` counts at the
/// NEW price — the count the resolution will see the
/// moment the replace commits — so a cap can be refused
/// against the very number that will govern it. For an
/// unchanged price this equals the item's `sold_at_sale`
/// exactly (the same joins, the same equality).
async fn flash_units_sold_at_price_on(
    conn: &mut PgConnection,
    product_id: Uuid,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    sale_price_poisha: i64,
) -> Result<i64, ApiError> {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(oi.quantity), 0)::bigint \
         FROM order_items oi \
         JOIN sub_orders so ON so.id = oi.sub_order_id \
         JOIN orders o ON o.id = so.order_id \
         WHERE oi.product_id = $1 AND so.status <> 'cancelled' \
           AND o.created_at >= $2 AND o.created_at < $3 \
           AND oi.unit_price_poisha = $4 + COALESCE( \
               (SELECT pv.price_delta_poisha FROM product_variants pv \
                 WHERE pv.id = oi.variant_id), 0)",
    )
    .bind(product_id)
    .bind(starts_at)
    .bind(ends_at)
    .bind(sale_price_poisha)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("count units sold at a given price", e))
}

/// The "at most one live flash sale" gate, run inside the
/// caller's transaction: refuse (409, bilingual) when another
/// ACTIVE sale's window overlaps the candidate window.
/// Windows that merely touch do not overlap (the domain's
/// half-open rule), so back-to-back sales schedule cleanly.
async fn refuse_overlapping_flash_sale(
    tx: &mut Transaction<'_, sqlx::Postgres>,
    exclude_id: Option<Uuid>,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
) -> Result<(), ApiError> {
    let overlapping: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM flash_sales \
         WHERE is_active AND ($3::uuid IS NULL OR id <> $3) \
           AND starts_at < $2 AND $1 < ends_at",
    )
    .bind(starts_at)
    .bind(ends_at)
    .bind(exclude_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(|e| ApiError::internal("check flash sale overlap", e))?;
    if overlapping > 0 {
        return Err(ApiError::conflict(
            "another active flash sale already overlaps this window — \
             only one flash sale can run at a time — \
             এই সময়ে আরেকটি সক্রিয় ফ্ল্যাশ সেল চলছে, একসঙ্গে একটির বেশি ফ্ল্যাশ সেল চলতে পারে না",
        ));
    }
    Ok(())
}

/// Create a flash sale (admin flash sales remake). The
/// window is domain-validated, and an ACTIVE sale whose
/// window overlaps another active sale is refused inside
/// the same transaction that inserts it. The remake adds
/// the two things the write lacked: the advisory lock
/// that makes the overlap gate hold under concurrency
/// ([`lock_flash_sale_writes`] — before it, two
/// simultaneous creates could both pass the COUNT), and
/// the `flash_sale.create` audit row in the same
/// transaction — before it, no flash-sale mutation was
/// audited at all.
pub async fn create_flash_sale(
    pool: &PgPool,
    admin_id: Uuid,
    input: CreateFlashSaleInput,
) -> Result<FlashSale, ApiError> {
    // The title stays an Option in the input so a missing
    // one reaches this validation as a JSON 400 instead of
    // dying in the body extractor as a plain-text rejection
    // (the remade surfaces' pattern).
    let title = domain::validate_merch_title(input.title.as_deref().unwrap_or(""))
        .map_err(ApiError::bad_request)?;
    let starts_at = input.starts_at.ok_or_else(|| {
        ApiError::bad_request("the flash sale needs a start time — শুরুর সময় আবশ্যক")
    })?;
    let ends_at = input.ends_at.ok_or_else(|| {
        ApiError::bad_request("the flash sale needs an end time — শেষের সময় আবশ্যক")
    })?;
    domain::validate_flash_window(starts_at.timestamp(), ends_at.timestamp())
        .map_err(ApiError::bad_request)?;
    let is_active = input.is_active.unwrap_or(true);
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin flash sale transaction", e))?;
    lock_flash_sale_writes(&mut tx).await?;
    if is_active {
        refuse_overlapping_flash_sale(&mut tx, None, starts_at, ends_at).await?;
    }
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO flash_sales (title, starts_at, ends_at, is_active) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(&title)
    .bind(starts_at)
    .bind(ends_at)
    .bind(is_active)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("create flash sale", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "flash_sale.create",
        "flash_sale",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "title": title,
            "is_active": is_active,
            "starts_at": starts_at.to_rfc3339(),
            "ends_at": ends_at.to_rfc3339(),
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit flash sale", e))?;
    get_flash_sale(pool, id).await
}

/// The audit + notice snapshot of one flash sale's stored
/// fields (the `flash_sale.update` before/after shape).
fn flash_sale_fields_json(sale: &FlashSale) -> serde_json::Value {
    serde_json::json!({
        "title": sale.title,
        "starts_at": sale.starts_at.to_rfc3339(),
        "ends_at": sale.ends_at.to_rfc3339(),
        "is_active": sale.is_active,
    })
}

/// Update a flash sale (admin flash sales remake):
/// provided fields override, absent fields keep their
/// stored values, and the MERGED row must pass the same
/// validation as a create. The mutation canon applies:
/// the write serialises on the advisory lock (the overlap
/// gate's anchor) and merges over the row locked
/// `FOR UPDATE` — before the remake the merge read an
/// unlocked snapshot on the pool, so two concurrent
/// updates silently overwrote each other whole-row
/// (including a silent reactivation) and an update racing
/// a delete committed into a sale that no longer existed.
/// A patch whose merged, validated result equals the
/// stored row in every field is a no-op — a 409 that
/// writes NOTHING (no `updated_at` bump, no audit row;
/// the coupon-terms precedent). A real change writes the
/// row and ONE `flash_sale.update` audit row with the
/// changed keys AND the full before/after in the same
/// transaction: a window or flag edit on a live sale is a
/// money event (it reprices unsold units, or ends the
/// sale outright), so the log carries the values.
///
/// Switching a sale OFF is the kill switch: prices revert
/// to base from the next request, the home flash block
/// and the overview's live-sale line go dark, and every
/// affected seller is told in this same transaction (the
/// `flash_sale_update` notice) — before the remake the
/// seller learned nothing and their read-only view simply
/// went blank. Deactivation keeps the items, and
/// reactivation restores the sale exactly (subject to the
/// overlap gate).
pub async fn update_flash_sale(
    pool: &PgPool,
    admin_id: Uuid,
    id: Uuid,
    patch: UpdateFlashSaleInput,
) -> Result<FlashSale, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin flash sale update transaction", e))?;
    lock_flash_sale_writes(&mut tx).await?;
    let existing = load_flash_sale_for_update(&mut tx, id).await?;
    let title = match patch.title.as_deref() {
        Some(raw) => domain::validate_merch_title(raw).map_err(ApiError::bad_request)?,
        None => existing.title.clone(),
    };
    let starts_at = patch.starts_at.unwrap_or(existing.starts_at);
    let ends_at = patch.ends_at.unwrap_or(existing.ends_at);
    let is_active = patch.is_active.unwrap_or(existing.is_active);
    domain::validate_flash_window(starts_at.timestamp(), ends_at.timestamp())
        .map_err(ApiError::bad_request)?;
    let mut changed_keys: Vec<&str> = Vec::new();
    if title != existing.title {
        changed_keys.push("title");
    }
    if starts_at != existing.starts_at {
        changed_keys.push("starts_at");
    }
    if ends_at != existing.ends_at {
        changed_keys.push("ends_at");
    }
    if is_active != existing.is_active {
        changed_keys.push("is_active");
    }
    if changed_keys.is_empty() {
        return Err(ApiError::conflict(
            "ফ্ল্যাশ সেলটি ইতিমধ্যে এমনই আছে — কোনো পরিবর্তন হয়নি \
             (the flash sale already has these values — nothing changed)",
        ));
    }
    if is_active {
        refuse_overlapping_flash_sale(&mut tx, Some(id), starts_at, ends_at).await?;
    }
    sqlx::query(
        "UPDATE flash_sales SET title = $2, starts_at = $3, ends_at = $4, \
         is_active = $5, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&title)
    .bind(starts_at)
    .bind(ends_at)
    .bind(is_active)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("update flash sale", e))?;
    let after = FlashSale {
        title: title.clone(),
        starts_at,
        ends_at,
        is_active,
        ..existing.clone()
    };
    record_admin_action(
        &mut *tx,
        admin_id,
        "flash_sale.update",
        "flash_sale",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "changed_keys": changed_keys,
            "before": flash_sale_fields_json(&existing),
            "after": flash_sale_fields_json(&after),
        })),
    )
    .await?;
    // The kill switch announces itself: switching OFF a
    // sale whose window has not yet ended removes a live
    // or upcoming price from every item's product, and
    // each affected owner hears about each of their
    // products in this transaction. (An already-expired
    // sale's flag flip changes no price, present or
    // future, and notifies nobody.)
    if existing.is_active && !is_active && ends_at > Utc::now() {
        let rows: Vec<FlashItemOwnerRow> = sqlx::query_as(
            "SELECT fsi.product_id, p.title AS product_title, p.store_id, \
             s.name AS store_name \
             FROM flash_sale_items fsi \
             JOIN products p ON p.id = fsi.product_id \
             JOIN stores s ON s.id = p.store_id \
             WHERE fsi.flash_sale_id = $1 ORDER BY p.title ASC",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("load flash items for deactivation notice", e))?;
        for row in &rows {
            crate::notices::enqueue_flash_sale_update_notice(
                &mut tx,
                row.store_id,
                &row.store_name,
                row.product_id,
                &row.product_title,
                &title,
                "সেলটি প্ল্যাটফর্ম বন্ধ করে দিয়েছে — পণ্যটি এখন থেকে স্বাভাবিক মূল্যে বিক্রি হবে। \
                 (The platform has switched this sale off — the product sells at its normal price now.)",
            )
            .await?;
        }
    }
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit flash sale update", e))?;
    get_flash_sale(pool, id).await
}

/// One flash item's product + owning-store facts, as the
/// seller-notice call sites load them.
#[derive(Debug, FromRow)]
struct FlashItemOwnerRow {
    product_id: Uuid,
    product_title: String,
    store_id: Uuid,
    store_name: String,
}

/// Delete a flash sale (admin flash sales remake). Hard
/// delete stays: a sale is platform-owned merchandising —
/// no order references it (order items are value
/// snapshots with no flash foreign key) — and switching
/// off (`is_active`) is the reversible removal the UI
/// offers first. What the remake changes is the
/// accountability, and one real loss the old path hid:
/// the sold aggregate JOINS the sale and item rows, so
/// the moment they are deleted the sale's sold history
/// becomes unrecoverable — nobody could ever again say
/// what the sale sold. The delete therefore runs in ONE
/// transaction under the row lock (before the remake it
/// had no transaction at all, and two concurrent deletes
/// both reported success), computes each item's sold
/// count BEFORE the rows go, and writes it all into the
/// `flash_sale.delete` audit snapshot — the audit log is
/// the surviving record. Every affected seller is told
/// in the same transaction. Deleting the live sale ends
/// it immediately — resolution simply finds no sale from
/// the next request on; placed orders keep their
/// snapshot prices, untouched.
pub async fn delete_flash_sale(pool: &PgPool, admin_id: Uuid, id: Uuid) -> Result<(), ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin flash sale delete transaction", e))?;
    let existing = load_flash_sale_for_update(&mut tx, id).await?;
    #[derive(FromRow)]
    struct DeleteItemRow {
        product_id: Uuid,
        product_title: String,
        sale_price_poisha: i64,
        stock_cap: Option<i32>,
        store_id: Uuid,
        store_name: String,
    }
    let rows: Vec<DeleteItemRow> = sqlx::query_as(
        "SELECT fsi.product_id, p.title AS product_title, \
         fsi.sale_price_poisha, fsi.stock_cap, p.store_id, s.name AS store_name \
         FROM flash_sale_items fsi \
         JOIN products p ON p.id = fsi.product_id \
         JOIN stores s ON s.id = p.store_id \
         WHERE fsi.flash_sale_id = $1 ORDER BY p.title ASC",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("load flash items for delete", e))?;
    let product_ids: Vec<Uuid> = rows.iter().map(|row| row.product_id).collect();
    let sold = flash_units_sold_on(&mut tx, id, &product_ids).await?;
    let items_json: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            serde_json::json!({
                "product_id": row.product_id,
                "product_title": row.product_title,
                "sale_price_poisha": row.sale_price_poisha,
                "stock_cap": row.stock_cap,
                "sold_at_sale": sold.get(&row.product_id).copied().unwrap_or(0),
            })
        })
        .collect();
    // Sellers are told only when the delete removes a
    // live or upcoming price (the deactivation rule): an
    // inactive or already-expired sale's deletion changes
    // no price, present or future, and notifies nobody.
    if existing.is_active && existing.ends_at > Utc::now() {
        for row in &rows {
            crate::notices::enqueue_flash_sale_update_notice(
                &mut tx,
                row.store_id,
                &row.store_name,
                row.product_id,
                &row.product_title,
                &existing.title,
                "সেলটি প্ল্যাটফর্ম মুছে দিয়েছে — পণ্যটি এখন থেকে স্বাভাবিক মূল্যে বিক্রি হবে। \
                 (The platform has deleted this sale — the product sells at its normal price now.)",
            )
            .await?;
        }
    }
    record_admin_action(
        &mut *tx,
        admin_id,
        "flash_sale.delete",
        "flash_sale",
        Some(&id.to_string()),
        Some(serde_json::json!({
            "title": existing.title,
            "is_active": existing.is_active,
            "starts_at": existing.starts_at.to_rfc3339(),
            "ends_at": existing.ends_at.to_rfc3339(),
            "item_count": rows.len(),
            "items": items_json,
        })),
    )
    .await?;
    sqlx::query("DELETE FROM flash_sales WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("delete flash sale", e))?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit flash sale delete", e))?;
    Ok(())
}

/// One outgoing flash item's stored terms plus its
/// product + owning-store facts, as the item-set diff
/// loads them.
#[derive(Debug, FromRow)]
struct OutgoingFlashItem {
    product_id: Uuid,
    product_title: String,
    store_id: Uuid,
    store_name: String,
    sale_price_poisha: i64,
    stock_cap: Option<i32>,
}

/// One validated incoming flash item, with its product's
/// facts (the facts ride along so the diff, the audit
/// detail and the seller notices never re-read them).
struct ValidatedFlashItem {
    product_id: Uuid,
    product_title: String,
    store_id: Uuid,
    store_name: String,
    sale_price_poisha: i64,
    stock_cap: Option<i32>,
}

/// One entry of the item-set diff: a product whose sale
/// terms this replace actually changes. Unchanged items
/// produce no entry — no audit noise, no seller notice.
struct FlashItemChange {
    product_id: Uuid,
    product_title: String,
    store_id: Uuid,
    store_name: String,
    /// `added` | `removed` | `changed`.
    change: &'static str,
    before: Option<(i64, Option<i32>)>,
    after: Option<(i64, Option<i32>)>,
    /// Units the OUTGOING terms had sold (at the old
    /// price; 0 for an addition — counted at the new
    /// price, the count the resolution will see).
    sold_at_sale_before: i64,
    /// The seller-notice text describing this change.
    note: String,
}

/// The cap as notice text: the number, or "uncapped".
fn flash_cap_text(cap: Option<i32>) -> String {
    match cap {
        Some(value) => value.to_string(),
        None => "সীমাহীন (uncapped)".to_string(),
    }
}

/// Replace a flash sale's items, in ONE transaction
/// (admin flash sales remake). Every item is validated
/// against its product's CURRENT base price (the domain
/// rule: a genuine reduction only) and its cap against
/// the domain cap rule; a product named twice, a missing
/// product, or a non-reduction price fails the whole
/// replace with the reason — a half-applied item list
/// would be a price event nobody approved.
///
/// The remake's changes, on top of the settled W52/W54
/// behaviour (which is untouched: admission stays
/// existence-only, the follower alert fires only for
/// products NEWLY joining a sale live at set time):
///
/// - The sale row is locked `FOR UPDATE` as the first
///   read — before the remake the sale was loaded on the
///   pool, unlocked, so an item-set racing a delete wrote
///   its items into a sale that was already gone (an FK
///   500) and two racing item-sets could interleave into
///   a union neither admin sent.
/// - THE CAP GUARDRAIL: an item whose terms change (or a
///   new item) may not carry a cap below the units
///   already sold AT THE PRICE BEING SET — counted by
///   the cap aggregate with the price as a parameter, the
///   exact count the resolution will see the moment the
///   replace commits. Before the remake a cap could be
///   shrunk below the sold count and the sale silently
///   exhausted itself; a contradiction is now a 400
///   naming both figures. A cap EQUAL to the sold count
///   is allowed (exhausted, but not contradictory), and
///   an UNCHANGED item is never refused — the overshoot
///   rule means sold can legitimately exceed an untouched
///   cap, and re-saving the same set must stay possible.
/// - The replace is audited (`flash_sale.set_items`, the
///   changed entries with before/after terms and the
///   outgoing sold count) and every affected seller is
///   told in the same transaction (`flash_sale_update`):
///   on a live sale this write reprices unsold units the
///   instant it commits — checkout resolves at placement
///   — so the seller whose price just moved hears about
///   it from the platform, not from a buyer. A reprice
///   also restarts the item's cap count at the new price
///   (the aggregate counts units sold AT the item's
///   current price — the settled W52 definition, NOT
///   changed here); the outgoing count survives in the
///   audit detail, and the admin page says it plainly.
pub async fn set_flash_sale_items(
    pool: &PgPool,
    admin_id: Uuid,
    sale_id: Uuid,
    items: Vec<FlashSaleItemInput>,
) -> Result<AdminFlashSaleDetail, ApiError> {
    let mut seen = std::collections::HashSet::new();
    for item in &items {
        if !seen.insert(item.product_id) {
            return Err(ApiError::bad_request(format!(
                "product {} appears twice in the item list — \
                 পণ্যটি তালিকায় দুবার আছে",
                item.product_id
            )));
        }
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin flash items transaction", e))?;
    let sale = load_flash_sale_for_update(&mut tx, sale_id).await?;
    // The outgoing set, with the facts the diff needs.
    let outgoing: Vec<OutgoingFlashItem> = sqlx::query_as(
        "SELECT fsi.product_id, p.title AS product_title, p.store_id, \
         s.name AS store_name, fsi.sale_price_poisha, fsi.stock_cap \
         FROM flash_sale_items fsi \
         JOIN products p ON p.id = fsi.product_id \
         JOIN stores s ON s.id = p.store_id \
         WHERE fsi.flash_sale_id = $1",
    )
    .bind(sale_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("load outgoing flash sale items", e))?;
    let outgoing_ids: Vec<Uuid> = outgoing.iter().map(|row| row.product_id).collect();
    let sold_outgoing = flash_units_sold_on(&mut tx, sale_id, &outgoing_ids).await?;
    // Validate everything before writing anything.
    let mut validated: Vec<ValidatedFlashItem> = Vec::with_capacity(items.len());
    for item in &items {
        let product: Option<(String, Uuid, String, i64)> = sqlx::query_as(
            "SELECT p.title, p.store_id, s.name, p.price_poisha \
             FROM products p JOIN stores s ON s.id = p.store_id WHERE p.id = $1",
        )
        .bind(item.product_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("load product for flash item", e))?;
        let Some((product_title, store_id, store_name, base_price)) = product else {
            return Err(ApiError::bad_request(format!(
                "product {} does not exist — পণ্যটি পাওয়া যায়নি",
                item.product_id
            )));
        };
        let sale_price = domain::validate_flash_sale_price(item.sale_price_poisha, base_price)
            .map_err(|reason| {
                ApiError::bad_request(format!(
                    "{reason} (product {}, base price {base_price} poisha) — \
                     বিক্রয়মূল্য পণ্যের বর্তমান দামের চেয়ে কম হতে হবে",
                    item.product_id
                ))
            })?;
        let cap = domain::validate_flash_stock_cap(item.stock_cap).map_err(ApiError::bad_request)?;
        let cap = match cap {
            Some(value) => Some(
                i32::try_from(value).map_err(|_| {
                    ApiError::bad_request(
                        "the stock cap is too large — স্টক ক্যাপটি অতিরিক্ত বড়",
                    )
                })?,
            ),
            None => None,
        };
        validated.push(ValidatedFlashItem {
            product_id: item.product_id,
            product_title,
            store_id,
            store_name,
            sale_price_poisha: sale_price,
            stock_cap: cap,
        });
    }
    // The diff, the cap guardrail, and the notice texts —
    // all computed against the locked, outgoing state.
    let mut changes: Vec<FlashItemChange> = Vec::new();
    for item in &validated {
        let old = outgoing.iter().find(|row| row.product_id == item.product_id);
        let terms_changed = match old {
            Some(row) => {
                row.sale_price_poisha != item.sale_price_poisha || row.stock_cap != item.stock_cap
            }
            None => true,
        };
        if !terms_changed {
            continue;
        }
        let sold_at_new_price = flash_units_sold_at_price_on(
            &mut tx,
            item.product_id,
            sale.starts_at,
            sale.ends_at,
            item.sale_price_poisha,
        )
        .await?;
        if let Some(cap) = item.stock_cap {
            if i64::from(cap) < sold_at_new_price {
                return Err(ApiError::bad_request(format!(
                    "the stock cap {cap} for \"{}\" is below the {sold_at_new_price} units \
                     already sold at this price — \
                     \"{}\"-এর স্টক ক্যাপ {cap} এই দামে ইতিমধ্যে বিক্রি হওয়া \
                     {sold_at_new_price}টির চেয়ে কম হতে পারে না",
                    item.product_title, item.product_title
                )));
            }
        }
        let (change, before, sold_before, note) = match old {
            None => (
                "added",
                None,
                sold_at_new_price,
                format!(
                    "পণ্যটি সেলে যোগ করা হয়েছে। সেল মূল্য: {}। \
                     (Added to the sale at {}.)",
                    domain::format_taka(item.sale_price_poisha),
                    domain::format_taka(item.sale_price_poisha)
                ),
            ),
            Some(row) => {
                let mut parts: Vec<String> = Vec::new();
                if row.sale_price_poisha != item.sale_price_poisha {
                    parts.push(format!(
                        "সেল মূল্য বদলেছে: {} → {}।",
                        domain::format_taka(row.sale_price_poisha),
                        domain::format_taka(item.sale_price_poisha)
                    ));
                }
                if row.stock_cap != item.stock_cap {
                    parts.push(format!(
                        "স্টক ক্যাপ বদলেছে: {} → {}।",
                        flash_cap_text(row.stock_cap),
                        flash_cap_text(item.stock_cap)
                    ));
                }
                (
                    "changed",
                    Some((row.sale_price_poisha, row.stock_cap)),
                    sold_outgoing.get(&item.product_id).copied().unwrap_or(0),
                    parts.join(" "),
                )
            }
        };
        changes.push(FlashItemChange {
            product_id: item.product_id,
            product_title: item.product_title.clone(),
            store_id: item.store_id,
            store_name: item.store_name.clone(),
            change,
            before,
            after: Some((item.sale_price_poisha, item.stock_cap)),
            sold_at_sale_before: sold_before,
            note,
        });
    }
    for row in &outgoing {
        if !validated.iter().any(|item| item.product_id == row.product_id) {
            changes.push(FlashItemChange {
                product_id: row.product_id,
                product_title: row.product_title.clone(),
                store_id: row.store_id,
                store_name: row.store_name.clone(),
                change: "removed",
                before: Some((row.sale_price_poisha, row.stock_cap)),
                after: None,
                sold_at_sale_before: sold_outgoing
                    .get(&row.product_id)
                    .copied()
                    .unwrap_or(0),
                note: "পণ্যটি সেল থেকে সরানো হয়েছে — এখন থেকে স্বাভাবিক মূল্যে বিক্রি হবে। \
                       (Removed from the sale — the product sells at its normal price now.)"
                    .to_string(),
            });
        }
    }
    // The replace itself (the settled shape: clear, then
    // insert the validated set).
    sqlx::query("DELETE FROM flash_sale_items WHERE flash_sale_id = $1")
        .bind(sale_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("clear flash sale items", e))?;
    for item in &validated {
        sqlx::query(
            "INSERT INTO flash_sale_items (flash_sale_id, product_id, sale_price_poisha, stock_cap) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(sale_id)
        .bind(item.product_id)
        .bind(item.sale_price_poisha)
        .bind(item.stock_cap)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("insert flash sale item", e))?;
    }
    let change_json: Vec<serde_json::Value> = changes
        .iter()
        .map(|change| {
            let terms = |terms: &Option<(i64, Option<i32>)>| match terms {
                Some((price, cap)) => serde_json::json!({
                    "sale_price_poisha": price,
                    "stock_cap": cap,
                }),
                None => serde_json::Value::Null,
            };
            serde_json::json!({
                "product_id": change.product_id,
                "product_title": change.product_title,
                "change": change.change,
                "before": terms(&change.before),
                "after": terms(&change.after),
                "sold_at_sale_before": change.sold_at_sale_before,
            })
        })
        .collect();
    record_admin_action(
        &mut *tx,
        admin_id,
        "flash_sale.set_items",
        "flash_sale",
        Some(&sale_id.to_string()),
        Some(serde_json::json!({
            "item_count": validated.len(),
            "previous_item_count": outgoing.len(),
            "items": change_json,
        })),
    )
    .await?;
    // Every affected seller hears about their own product's
    // change in this same transaction.
    for change in &changes {
        crate::notices::enqueue_flash_sale_update_notice(
            &mut tx,
            change.store_id,
            &change.store_name,
            change.product_id,
            &change.product_title,
            &sale.title,
            &change.note,
        )
        .await?;
    }
    // Wave 54 extension: when the sale is LIVE right now,
    // followers of the newly-added products' stores get
    // the `store_flash_sale` notice inside this same
    // transaction. A sale scheduled for later alerts
    // nobody at item-set time — the honest limit,
    // documented in the README.
    let now = chrono::Utc::now();
    if sale.is_active && sale.starts_at <= now && now < sale.ends_at {
        let new_ids: Vec<Uuid> = validated
            .iter()
            .map(|item| item.product_id)
            .filter(|product_id| !outgoing_ids.contains(product_id))
            .collect();
        if !new_ids.is_empty() {
            crate::notices::enqueue_store_flash_sale_notices(
                &mut tx,
                sale_id,
                &sale.title,
                &new_ids,
            )
            .await?;
        }
    }
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit flash sale items", e))?;
    admin_flash_sale_detail(pool, sale_id).await
}

// Flash sale request shapes

#[derive(Deserialize)]
pub struct CreateFlashSaleInput {
    // Options so a missing title or bound reaches the
    // service validation as a JSON 400 instead of dying
    // in the body extractor as a plain-text rejection
    // (the remade surfaces' pattern). Both bounds stay
    // REQUIRED — a flash sale with no end is not a flash
    // sale; the requirement is just enforced in the
    // service now, with a bilingual reason.
    pub title: Option<String>,
    pub starts_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
    pub is_active: Option<bool>,
}

#[derive(Deserialize)]
pub struct UpdateFlashSaleInput {
    pub title: Option<String>,
    pub starts_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
    pub is_active: Option<bool>,
}

#[derive(Deserialize)]
pub struct FlashSaleItemInput {
    pub product_id: Uuid,
    pub sale_price_poisha: i64,
    pub stock_cap: Option<i64>,
}

#[derive(Deserialize)]
pub struct SetFlashSaleItemsInput {
    pub items: Vec<FlashSaleItemInput>,
}

/// The admin flash-sale-list query (admin flash sales
/// remake): the filters are Strings parsed and validated
/// inside the handler, so a malformed value is the
/// handler's JSON 400, never a plain-text extractor
/// rejection.
#[derive(Deserialize)]
pub struct FlashSaleListQuery {
    pub page: Option<i64>,
    pub limit: Option<i64>,
    pub status: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
}

// Flash sale handlers (thin; every one behind the admin guard)

pub async fn list_flash_sales_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<FlashSaleListQuery>,
) -> Result<Json<AdminFlashSaleList>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    // Fail-closed filters: an unknown status or sort is a
    // 400 naming the allowed set, never a silent ignore.
    let status = match query.status.as_deref().map(str::trim) {
        None | Some("") => None,
        Some("live") => Some("live".to_string()),
        Some("scheduled") => Some("scheduled".to_string()),
        Some("expired") => Some("expired".to_string()),
        Some("inactive") => Some("inactive".to_string()),
        Some(_) => {
            return Err(ApiError::bad_request(
                "status must be one of: live, scheduled, expired, inactive",
            ))
        }
    };
    let sort = domain::validate_flash_list_sort(query.sort.as_deref())
        .map_err(ApiError::bad_request)?;
    let q = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok(Json(
        list_flash_sales(
            pool,
            query.page,
            query.limit,
            FlashSaleListFilters { status, q, sort },
        )
        .await?,
    ))
}

pub async fn get_flash_sale_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<AdminFlashSaleDetail>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(admin_flash_sale_detail(pool, id).await?))
}

pub async fn create_flash_sale_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<CreateFlashSaleInput>,
) -> Result<(StatusCode, Json<FlashSale>), ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let sale = create_flash_sale(pool, admin.id, input).await?;
    Ok((StatusCode::CREATED, Json(sale)))
}

pub async fn update_flash_sale_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(patch): Json<UpdateFlashSaleInput>,
) -> Result<Json<FlashSale>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(update_flash_sale(pool, admin.id, id, patch).await?))
}

pub async fn delete_flash_sale_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    delete_flash_sale(pool, admin.id, id).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}

pub async fn set_flash_sale_items_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(input): Json<SetFlashSaleItemsInput>,
) -> Result<Json<AdminFlashSaleDetail>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(set_flash_sale_items(pool, admin.id, id, input.items).await?))
}

// ---------------------------------------------------------------------------
// The home feed
// ---------------------------------------------------------------------------

/// Section size caps for the home feed — named constants so
/// the feed's shape is a decision in one place, not a scatter
/// of magic numbers across queries.
pub const HOME_BANNER_LIMIT: i64 = 10;
/// See [`HOME_BANNER_LIMIT`].
pub const HOME_CATEGORY_LIMIT: i64 = 12;
/// See [`HOME_BANNER_LIMIT`].
pub const HOME_FLASH_ITEM_LIMIT: i64 = 12;
/// See [`HOME_BANNER_LIMIT`].
pub const HOME_COLLECTION_LIMIT: i64 = 4;
/// See [`HOME_BANNER_LIMIT`].
pub const HOME_COLLECTION_PRODUCT_LIMIT: i64 = 8;
/// See [`HOME_BANNER_LIMIT`].
pub const HOME_RAIL_LIMIT: i64 = 10;
/// See [`HOME_BANNER_LIMIT`].
pub const HOME_FEATURED_STORE_LIMIT: i64 = 8;

/// One category tile: the category label (categories are
/// still free-text product labels — there is no categories
/// table), how many active products carry it, and a cover
/// image: the primary image of the category's best-selling
/// product that has one (the sold-count definition again —
/// the aggregate at the tail of
/// [`crate::products::PRODUCT_COLUMNS`]).
#[derive(Debug, Serialize)]
pub struct HomeCategory {
    pub category: String,
    pub product_count: i64,
    pub image_url: Option<String>,
}

/// The category aggregate's raw row (image facts folded into
/// `image_url` by [`load_categories`]).
#[derive(Debug, FromRow)]
struct HomeCategoryRow {
    category: String,
    product_count: i64,
    storage_key: Option<String>,
    external_url: Option<String>,
    width: Option<i32>,
}

/// One flash sale card in the feed: the shared product view
/// (its `flash_price_poisha` already cap-checked by the
/// attach) plus the sale terms the section renders — the
/// listed sale price, the cap, and the units already sold at
/// the sale price (the "sold X of Y" bar's numerator).
#[derive(Debug, Serialize)]
pub struct HomeFlashItem {
    #[serde(flatten)]
    pub product: Product,
    pub sale_price_poisha: i64,
    pub stock_cap: Option<i32>,
    pub sold_at_sale: i64,
}

/// The feed's flash sale block: the live sale and its cards,
/// biggest discount first. Null in the feed when no sale is
/// live at the feed's instant.
#[derive(Debug, Serialize)]
pub struct HomeFlashSale {
    pub id: Uuid,
    pub title: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub items: Vec<HomeFlashItem>,
}

/// One collection section of the feed: the collection plus
/// its first products in membership order.
#[derive(Debug, Serialize)]
pub struct HomeCollectionSection {
    #[serde(flatten)]
    pub collection: Collection,
    pub products: Vec<Product>,
}

/// One featured store tile: a VERIFIED store (basic or
/// verified tier — an unverified store is never spotlighted)
/// with its Wave 18 branding and its active product count.
#[derive(Debug, Serialize, FromRow)]
pub struct FeaturedStore {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub logo_url: Option<String>,
    pub banner_url: Option<String>,
    pub brand_color: Option<String>,
    pub verified_tier: String,
    pub product_count: i64,
}

/// THE home feed: everything the marketplace home page
/// renders, in one response, assembled from the same shared
/// product materialisation as every other surface. Sections
/// with nothing honest to show are empty (or null, for the
/// flash sale) and the page hides them.
#[derive(Debug, Serialize)]
pub struct HomeFeed {
    pub banners: Vec<HomeBanner>,
    pub categories: Vec<HomeCategory>,
    /// The taxonomy strip (Wave 56): the top-level nodes of
    /// the managed category tree, featured first, then in
    /// display order, capped like the legacy tiles. ADDITIVE
    /// — the `categories` tiles above are the Wave 52/53
    /// free-text aggregate, byte-identical to before; this
    /// field is the curated tree the storefront now leads
    /// with.
    pub taxonomy: Vec<crate::categories::CategoryTreeNode>,
    pub flash_sale: Option<HomeFlashSale>,
    pub collections: Vec<HomeCollectionSection>,
    pub new_arrivals: Vec<Product>,
    pub top_rated: Vec<Product>,
    pub best_sellers: Vec<Product>,
    pub promoted: Vec<Product>,
    pub featured_stores: Vec<FeaturedStore>,
}

/// Load one rail of public products through the shared
/// materialisation and attach flash prices. The SQL is a
/// complete SELECT over the shared columns; callers supply
/// their ordering (and any WHERE) as part of it. `now` is
/// the instant flash prices resolve against. `bind_now` is
/// the same instant bound as `$1` for a rail whose WHERE
/// evaluates a window (the promoted rail): the other rails
/// pass None, because Postgres refuses a bind parameter
/// their SQL never references.
async fn load_rail(
    pool: &PgPool,
    sql: &str,
    now: DateTime<Utc>,
    bind_now: Option<DateTime<Utc>>,
) -> Result<Vec<Product>, ApiError> {
    let rows = if let Some(instant) = bind_now {
        sqlx::query_as(sql).bind(instant).fetch_all(pool).await
    } else {
        sqlx::query_as(sql).fetch_all(pool).await
    };
    let mut products: Vec<Product> = rows
        .map_err(|e| ApiError::internal("load home rail", e))?
        .into_iter()
        .map(with_stock_status)
        .collect();
    attach_flash_prices(pool, &mut products, now).await?;
    Ok(products)
}

/// The category aggregate (Wave 52, extracted in Wave 53):
/// counts over active products in active stores, each
/// tile's cover from the category's best-selling product
/// that has an image (newest with an image when nothing
/// has sold — the lateral's sold-count order falls through
/// to recency). Sorted by count descending, label
/// ascending, capped at `limit`.
///
/// This is THE category list: the home feed's tiles and
/// the public `GET /v1/categories` both read it, so the
/// two surfaces can never publish different vocabularies
/// or counts.
pub async fn load_categories(pool: &PgPool, limit: i64) -> Result<Vec<HomeCategory>, ApiError> {
    let category_rows: Vec<HomeCategoryRow> = sqlx::query_as(
        "SELECT cat.category, cat.product_count, \
                img.storage_key, img.external_url, img.width \
         FROM ( \
             SELECT p.category AS category, COUNT(*)::bigint AS product_count \
             FROM products p JOIN stores s ON s.id = p.store_id \
             WHERE p.status = 'active' AND s.status = 'active' AND p.admin_hidden_at IS NULL \
               AND p.category IS NOT NULL AND btrim(p.category) <> '' \
             GROUP BY p.category \
         ) cat \
         LEFT JOIN LATERAL ( \
             SELECT pi.storage_key, pi.external_url, pi.width \
             FROM products p2 \
             JOIN stores s2 ON s2.id = p2.store_id \
             JOIN product_images pi ON pi.product_id = p2.id \
             WHERE p2.category = cat.category \
               AND p2.status = 'active' AND s2.status = 'active' AND p2.admin_hidden_at IS NULL \
             ORDER BY (SELECT COALESCE(SUM(oi.quantity), 0)::bigint \
                       FROM order_items oi \
                       JOIN sub_orders so ON so.id = oi.sub_order_id \
                       WHERE oi.product_id = p2.id AND so.status = 'delivered') DESC, \
                      p2.created_at DESC \
             LIMIT 1 \
         ) img ON true \
         ORDER BY cat.product_count DESC, cat.category ASC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load categories", e))?;
    Ok(category_rows
        .into_iter()
        .map(|row| HomeCategory {
            image_url: media::product_image_url(
                row.storage_key.as_deref(),
                row.external_url.as_deref(),
                row.width,
            ),
            category: row.category,
            product_count: row.product_count,
        })
        .collect())
}

/// Assemble the home feed as of `now`. The instant is a
/// parameter — not read from the clock inside — so the admin
/// preview (`GET /v1/admin/home-preview?at=`) renders exactly
/// what the public feed will show at a scheduled instant,
/// through this same builder: banner visibility, the live
/// sale, the promoted rail's membership and every flash
/// price (the rails', the flash section's and the collection
/// sections', through the shared loader's threaded instant)
/// all resolve against `now`. (Admin home preview remake:
/// collection badges and the promoted rail's window used to
/// read the real/database clock instead — both leaks are
/// closed. What still does not move with the instant is
/// ledger state, by nature: sold counts and ratings are
/// current aggregates, collection/rail membership is the
/// current catalogue, and the `is_promoted` flag inside the
/// shared product columns reads the database clock, as it
/// does on every surface — only the promoted rail's
/// membership is the feed's own window to resolve.)
pub async fn build_home_feed(pool: &PgPool, now: DateTime<Utc>) -> Result<HomeFeed, ApiError> {
    // Banners visible at `now`: the domain's
    // `banner_is_visible` rule in SQL form.
    let banners: Vec<HomeBanner> = sqlx::query_as(&format!(
        "SELECT {BANNER_COLUMNS} FROM home_banners \
         WHERE is_active AND (starts_at IS NULL OR starts_at <= $1) \
           AND (ends_at IS NULL OR $1 < ends_at) \
         ORDER BY position ASC, created_at ASC, id ASC LIMIT $2"
    ))
    .bind(now)
    .bind(HOME_BANNER_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load home banners", e))?
    .into_iter()
    .map(with_banner_image)
    .collect();

    // Category tiles: the shared aggregate (Wave 53
    // extracted it for `GET /v1/categories`).
    let categories = load_categories(pool, HOME_CATEGORY_LIMIT).await?;

    // The taxonomy strip (Wave 56): top-level nodes of the
    // managed tree, featured first. The legacy tiles above
    // are untouched — this is an additive field.
    let mut taxonomy = crate::categories::load_public_tree(pool).await?;
    taxonomy.sort_by_key(|node| !node.is_featured);
    taxonomy.truncate(HOME_CATEGORY_LIMIT as usize);

    // The flash sale live at `now`, with its cards.
    let flash_sale = load_home_flash_sale(pool, now).await?;

    // Collection sections: active collections in position
    // order, each with its first products (public visibility,
    // membership order).
    let feed_collections: Vec<Collection> = sqlx::query_as(&format!(
        "SELECT {COLLECTION_COLUMNS} FROM collections \
         WHERE is_active ORDER BY position ASC, created_at ASC, id ASC LIMIT $1"
    ))
    .bind(HOME_COLLECTION_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load home collections", e))?;
    let mut collections = Vec::with_capacity(feed_collections.len());
    for collection in feed_collections {
        let products = load_collection_products(
            pool,
            collection.id,
            true,
            Some(HOME_COLLECTION_PRODUCT_LIMIT),
            now,
        )
        .await?;
        collections.push(HomeCollectionSection {
            collection,
            products,
        });
    }

    // The rails — all over the shared columns, all publicly
    // visible products only.
    let new_arrivals = load_rail(
        pool,
        &format!(
            "SELECT {PRODUCT_COLUMNS} FROM products p JOIN stores s ON s.id = p.store_id \
             {PRODUCT_RATING_JOIN} \
             WHERE p.status = 'active' AND s.status = 'active' AND p.admin_hidden_at IS NULL \
             ORDER BY p.created_at DESC LIMIT {HOME_RAIL_LIMIT}"
        ),
        now,
        None,
    )
    .await?;
    let top_rated = load_rail(
        pool,
        &format!(
            "SELECT {PRODUCT_COLUMNS} FROM products p JOIN stores s ON s.id = p.store_id \
             {PRODUCT_RATING_JOIN} \
             WHERE p.status = 'active' AND s.status = 'active' AND p.admin_hidden_at IS NULL AND rv.rating_count > 0 \
             ORDER BY rv.rating_avg DESC NULLS LAST, rv.rating_count DESC, \
             p.created_at DESC LIMIT {HOME_RAIL_LIMIT}"
        ),
        now,
        None,
    )
    .await?;
    let mut best_sellers = load_rail(
        pool,
        &format!(
            "SELECT {PRODUCT_COLUMNS} FROM products p JOIN stores s ON s.id = p.store_id \
             {PRODUCT_RATING_JOIN} \
             WHERE p.status = 'active' AND s.status = 'active' AND p.admin_hidden_at IS NULL \
             ORDER BY sold_count DESC, p.created_at DESC LIMIT {HOME_RAIL_LIMIT}"
        ),
        now,
        None,
    )
    .await?;
    // A best-sellers rail of products nobody has bought is a
    // lie of framing: only products with real delivered sales
    // belong on it.
    best_sellers.retain(|product| product.sold_count > 0);
    let promoted = load_rail(
        pool,
        &format!(
            "SELECT {PRODUCT_COLUMNS} FROM products p JOIN stores s ON s.id = p.store_id \
             {PRODUCT_RATING_JOIN} \
             WHERE p.status = 'active' AND s.status = 'active' AND p.admin_hidden_at IS NULL \
               AND EXISTS (SELECT 1 FROM promotions pr \
                           WHERE pr.product_id = p.id AND pr.status = 'active' \
                             AND pr.starts_at <= $1 AND pr.ends_at > $1) \
             ORDER BY p.created_at DESC LIMIT {HOME_RAIL_LIMIT}"
        ),
        now,
        Some(now),
    )
    .await?;

    // Featured stores: verified tiers only, most-stocked
    // first.
    let featured_stores: Vec<FeaturedStore> = sqlx::query_as(
        "SELECT s.id, s.slug, s.name, s.logo_url, s.banner_url, s.brand_color, \
                s.verified_tier, COUNT(p.id)::bigint AS product_count \
         FROM stores s \
         LEFT JOIN products p ON p.store_id = s.id AND p.status = 'active' AND p.admin_hidden_at IS NULL \
         WHERE s.status = 'active' AND s.verified_tier <> 'unverified' \
         GROUP BY s.id \
         ORDER BY product_count DESC, s.created_at ASC LIMIT $1",
    )
    .bind(HOME_FEATURED_STORE_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load featured stores", e))?;

    Ok(HomeFeed {
        banners,
        categories,
        taxonomy,
        flash_sale,
        collections,
        new_arrivals,
        top_rated,
        best_sellers,
        promoted,
        featured_stores,
    })
}

/// The feed's flash sale block: the sale live at `now` plus
/// its publicly visible items as cards (biggest discount
/// first), each card's flash fields cap-checked by the
/// shared attach and its `sold_at_sale` read from the one
/// cap aggregate.
async fn load_home_flash_sale(
    pool: &PgPool,
    now: DateTime<Utc>,
) -> Result<Option<HomeFlashSale>, ApiError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| ApiError::internal("acquire connection for home flash sale", e))?;
    let Some(sale) = live_sale_on(&mut conn, now).await? else {
        return Ok(None);
    };
    let sale_row: (String, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
        "SELECT title, starts_at, ends_at FROM flash_sales WHERE id = $1",
    )
    .bind(sale.id)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("load home flash sale", e))?;

    #[derive(FromRow)]
    struct FlashCardRow {
        #[sqlx(flatten)]
        product: Product,
        sale_price_poisha: i64,
        stock_cap: Option<i32>,
    }
    let rows: Vec<FlashCardRow> = sqlx::query_as(&format!(
        "SELECT {PRODUCT_COLUMNS}, fsi.sale_price_poisha, fsi.stock_cap \
         FROM flash_sale_items fsi \
         JOIN products p ON p.id = fsi.product_id \
         JOIN stores s ON s.id = p.store_id \
         {PRODUCT_RATING_JOIN} \
         WHERE fsi.flash_sale_id = $1 AND p.status = 'active' AND s.status = 'active' AND p.admin_hidden_at IS NULL \
         ORDER BY (p.price_poisha - fsi.sale_price_poisha) DESC, p.created_at DESC \
         LIMIT $2"
    ))
    .bind(sale.id)
    .bind(HOME_FLASH_ITEM_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load home flash items", e))?;
    let product_ids: Vec<Uuid> = rows.iter().map(|row| row.product.id).collect();
    let sold = flash_units_sold(pool, sale.id, &product_ids).await?;
    let mut items: Vec<HomeFlashItem> = rows
        .into_iter()
        .map(|row| HomeFlashItem {
            sold_at_sale: sold.get(&row.product.id).copied().unwrap_or(0),
            product: with_stock_status(row.product),
            sale_price_poisha: row.sale_price_poisha,
            stock_cap: row.stock_cap,
        })
        .collect();
    let mut refs: Vec<&mut Product> = items.iter_mut().map(|item| &mut item.product).collect();
    attach_flash_prices_refs(pool, &mut refs, now).await?;
    Ok(Some(HomeFlashSale {
        id: sale.id,
        title: sale_row.0,
        starts_at: sale_row.1,
        ends_at: sale_row.2,
        items,
    }))
}

// Home feed handlers

/// `GET /v1/home` — the public feed, assembled at the
/// request instant. Anonymous by construction (nothing in
/// the feed varies by viewer), so it carries the catalogue
/// cache header like the other public catalogue reads.
pub async fn home_feed_handler(
    State(state): State<AppState>,
) -> Result<(HeaderMap, Json<HomeFeed>), ApiError> {
    let pool = state.require_pool()?;
    let feed = build_home_feed(pool, Utc::now()).await?;
    Ok((public_cache_headers(true), Json(feed)))
}

/// How many categories `GET /v1/categories` serves at
/// most (Wave 53). The home feed caps its tiles at
/// [`HOME_CATEGORY_LIMIT`]; the standalone list is the
/// full vocabulary page, so its cap is a safety bound,
/// not a display choice.
pub const CATEGORIES_LIST_LIMIT: i64 = 200;

// The public category list payload (Wave 53) lived here
// until Wave 56: `GET /v1/categories` is now served by
// `categories::list_categories_handler`, which returns
// this same aggregate in its `categories` field (from
// `load_categories`, byte-identical) plus the taxonomy
// tree as an additive `tree` field.

/// The admin preview query: `at` is an RFC 3339 timestamp.
#[derive(Deserialize)]
pub struct HomePreviewQuery {
    pub at: Option<String>,
}

/// `GET /v1/admin/home-preview?at=` — the feed as of a
/// scheduled instant, through the SAME builder the public
/// endpoint uses, so an admin can verify a campaign (banner
/// windows, a flash sale's start) before it goes live. A
/// malformed `at` is a 400 with the expected format named.
pub async fn admin_home_preview_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<HomePreviewQuery>,
) -> Result<Json<HomeFeed>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let now = match query.at.as_deref() {
        None => Utc::now(),
        Some(raw) => DateTime::parse_from_rfc3339(raw.trim())
            .map(|parsed| parsed.with_timezone(&Utc))
            .map_err(|_| {
                ApiError::bad_request(
                    "at must be an RFC 3339 timestamp, e.g. 2026-12-01T10:00:00Z — \
                     at হতে হবে RFC 3339 ফরম্যাটের সময়, যেমন 2026-12-01T10:00:00Z",
                )
            })?,
    };
    Ok(Json(build_home_feed(pool, now).await?))
}

// ---------------------------------------------------------------------------
// Seller flash participation
// ---------------------------------------------------------------------------

/// One of the seller's own products inside the live flash
/// sale, with the sale terms and the live cap accounting —
/// the seller's answer to "my product is being sold at what,
/// and how much of the cap is gone?". A seller whose price is
/// being discounted by a platform event must never have to
/// guess at either number.
#[derive(Debug, Serialize)]
pub struct SellerFlashItem {
    pub product_id: Uuid,
    pub product_title: String,
    pub store_slug: String,
    pub base_price_poisha: i64,
    pub sale_price_poisha: i64,
    pub stock_cap: Option<i32>,
    pub sold_at_sale: i64,
    /// Units still sellable at the sale price; null when the
    /// item is uncapped.
    pub cap_remaining: Option<i64>,
}

/// The live flash sale from one seller's seat: the sale
/// itself plus the seller's items in it (empty when the sale
/// carries none of their products).
#[derive(Debug, Serialize)]
pub struct SellerFlashSale {
    pub sale_id: Uuid,
    pub title: String,
    pub starts_at: DateTime<Utc>,
    pub ends_at: DateTime<Utc>,
    pub items: Vec<SellerFlashItem>,
}

/// The seller's view of the flash sale live right now:
/// `None` when no sale is live at all (the page renders its
/// honest "no sale running" state), otherwise the sale with
/// the caller's items in it — resolved through the same live
/// sale lookup and the same cap aggregate as every other
/// surface, so the seller sees the numbers the price
/// resolution itself is using.
pub async fn seller_flash_sale(
    pool: &PgPool,
    owner_user_id: Uuid,
) -> Result<Option<SellerFlashSale>, ApiError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| ApiError::internal("acquire connection for seller flash sale", e))?;
    let Some(sale) = live_sale_on(&mut conn, Utc::now()).await? else {
        return Ok(None);
    };
    let sale_row: (String, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
        "SELECT title, starts_at, ends_at FROM flash_sales WHERE id = $1",
    )
    .bind(sale.id)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("load seller flash sale", e))?;
    let rows: Vec<(Uuid, String, String, i64, i64, Option<i32>)> = sqlx::query_as(
        "SELECT p.id, p.title, s.slug, p.price_poisha, fsi.sale_price_poisha, fsi.stock_cap \
         FROM flash_sale_items fsi \
         JOIN products p ON p.id = fsi.product_id \
         JOIN stores s ON s.id = p.store_id \
         WHERE fsi.flash_sale_id = $1 AND s.owner_user_id = $2 \
         ORDER BY (p.price_poisha - fsi.sale_price_poisha) DESC, p.title ASC",
    )
    .bind(sale.id)
    .bind(owner_user_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load seller flash items", e))?;
    let product_ids: Vec<Uuid> = rows.iter().map(|row| row.0).collect();
    let sold = flash_units_sold(pool, sale.id, &product_ids).await?;
    let items = rows
        .into_iter()
        .map(
            |(product_id, product_title, store_slug, base_price, sale_price, stock_cap)| {
                let sold_at_sale = sold.get(&product_id).copied().unwrap_or(0);
                SellerFlashItem {
                    product_id,
                    product_title,
                    store_slug,
                    base_price_poisha: base_price,
                    sale_price_poisha: sale_price,
                    stock_cap,
                    sold_at_sale,
                    cap_remaining: stock_cap.map(|cap| (i64::from(cap) - sold_at_sale).max(0)),
                }
            },
        )
        .collect();
    Ok(Some(SellerFlashSale {
        sale_id: sale.id,
        title: sale_row.0,
        starts_at: sale_row.1,
        ends_at: sale_row.2,
        items,
    }))
}

/// `GET /v1/seller/flash-sale` — the caller's participation
/// in the live flash sale (see [`seller_flash_sale`]). Any
/// signed-in user may ask; a user with no store simply has
/// no items. Answers `null` when no sale is live.
pub async fn seller_flash_sale_handler(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<Option<SellerFlashSale>>, ApiError> {
    let pool = state.require_pool()?;
    Ok(Json(seller_flash_sale(pool, user.user_id).await?))
}

// ---------------------------------------------------------------------------
// Merchandising events + stats
// ---------------------------------------------------------------------------

/// The two countable merchandising interactions.
pub const MERCH_EVENT_BANNER_CLICK: &str = "banner_click";
/// See [`MERCH_EVENT_BANNER_CLICK`].
pub const MERCH_EVENT_COLLECTION_VIEW: &str = "collection_view";

/// Record one merchandising event (the public beacon): a
/// banner click or a collection landing view. Append-only —
/// the row is the count's raw material and nothing else is
/// stored (no user, no session: see migration 0047).
pub async fn record_merch_event(pool: &PgPool, kind: &str, target_id: Uuid) -> Result<(), ApiError> {
    if kind != MERCH_EVENT_BANNER_CLICK && kind != MERCH_EVENT_COLLECTION_VIEW {
        return Err(ApiError::bad_request(format!(
            "kind must be '{MERCH_EVENT_BANNER_CLICK}' or '{MERCH_EVENT_COLLECTION_VIEW}' — \
             kind হতে হবে '{MERCH_EVENT_BANNER_CLICK}' অথবা '{MERCH_EVENT_COLLECTION_VIEW}'"
        )));
    }
    sqlx::query("INSERT INTO merch_events (kind, target_id) VALUES ($1, $2)")
        .bind(kind)
        .bind(target_id)
        .execute(pool)
        .await
        .map_err(|e| ApiError::internal("record merchandising event", e))?;
    Ok(())
}

#[derive(Deserialize)]
pub struct RecordMerchEventInput {
    pub kind: String,
    pub target_id: Uuid,
}

/// `POST /v1/merch/events` — the fire-and-forget beacon the
/// home page and collection pages call. Public by design
/// (clicks mostly come from anonymous visitors); the only
/// payload is a kind and a target id.
pub async fn record_merch_event_handler(
    State(state): State<AppState>,
    Json(input): Json<RecordMerchEventInput>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let pool = state.require_pool()?;
    record_merch_event(pool, &input.kind, input.target_id).await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "recorded": true, "kind": input.kind })),
    ))
}

/// The admin merchandising stats block (the metrics
/// endpoint folds this in): event counts per kind, all-time
/// and for the current Asia/Dhaka day (the Wave 27/43
/// day-boundary convention the rest of the metrics use).
#[derive(Debug, Serialize)]
pub struct MerchandisingStats {
    pub banner_clicks_total: i64,
    pub collection_views_total: i64,
    pub banner_clicks_today: i64,
    pub collection_views_today: i64,
}

/// One recorded merchandising event, as the admin overview's
/// recent-activity list serves it. `target_title` resolves
/// the event's target to the banner's or collection's
/// CURRENT title (null when the target has been deleted —
/// the event outlives its target by design, since the log is
/// append-only).
#[derive(Debug, Serialize, FromRow)]
pub struct MerchEventView {
    pub id: i64,
    pub kind: String,
    pub target_id: Uuid,
    pub target_title: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// The most recent merchandising events, newest first — the
/// overview's "is the beacon alive, and what is being
/// clicked" check. One query: the title resolution is a pair
/// of LEFT JOINs over the two possible target tables.
pub async fn list_recent_merch_events(
    pool: &PgPool,
    limit: Option<i64>,
) -> Result<Vec<MerchEventView>, ApiError> {
    let limit = limit.unwrap_or(20).clamp(1, 100);
    sqlx::query_as(
        "SELECT e.id, e.kind, e.target_id, \
                COALESCE(b.title, c.title) AS target_title, e.created_at \
         FROM merch_events e \
         LEFT JOIN home_banners b ON b.id = e.target_id AND e.kind = 'banner_click' \
         LEFT JOIN collections c ON c.id = e.target_id AND e.kind = 'collection_view' \
         ORDER BY e.id DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list merchandising events", e))
}

/// `GET /v1/admin/merch-events` — the recent-events list
/// (admin only; see [`list_recent_merch_events`]).
pub async fn list_merch_events_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<MerchListQuery>,
) -> Result<Json<Vec<MerchEventView>>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(list_recent_merch_events(pool, query.limit).await?))
}

/// Read the merchandising stats in ONE aggregate.
pub async fn merchandising_stats(pool: &PgPool) -> Result<MerchandisingStats, ApiError> {
    let row: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT \
           COUNT(*) FILTER (WHERE kind = 'banner_click'), \
           COUNT(*) FILTER (WHERE kind = 'collection_view'), \
           COUNT(*) FILTER (WHERE kind = 'banner_click' \
               AND (created_at AT TIME ZONE 'Asia/Dhaka')::date \
                   = (now() AT TIME ZONE 'Asia/Dhaka')::date), \
           COUNT(*) FILTER (WHERE kind = 'collection_view' \
               AND (created_at AT TIME ZONE 'Asia/Dhaka')::date \
                   = (now() AT TIME ZONE 'Asia/Dhaka')::date) \
         FROM merch_events",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("merchandising stats", e))?;
    Ok(MerchandisingStats {
        banner_clicks_total: row.0,
        collection_views_total: row.1,
        banner_clicks_today: row.2,
        collection_views_today: row.3,
    })
}
