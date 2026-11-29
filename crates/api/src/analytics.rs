//! Analytics for sellers and for the platform (Wave 27;
//! admin side remade as admin-remake surface 19).
//!
//! Every number on this surface is computed per request from
//! the ledger tables (orders, sub_orders, order_items,
//! payouts, seller_charges, coupon_redemptions, users,
//! stores, shipments, store_follows, store_collections) by
//! SQL aggregates — no rollups, no cached counters, no
//! loading rows into Rust to sum. That is exact today and is
//! the documented scaling limit: at very large volumes the
//! daily series would move to rollup tables, behind these
//! same definitions.
//!
//! The window: the last N days INCLUDING today, normalised by
//! the pure domain function `analytics_days` (absent = 30,
//! clamped to 7..=90). All day boundaries are ASIA/DHAKA
//! calendar days — Bangladesh's own timezone — computed by
//! Postgres (`created_at AT TIME ZONE 'Asia/Dhaka'`), so a
//! sale at 11pm in Dhaka counts on that Dhaka day, not the
//! next UTC day. The window is CLOSED at both ends
//! (`WINDOW_START` <= t < `WINDOW_END`, the end being the
//! start of tomorrow's Dhaka day): a future-dated row can
//! never inflate the totals while missing the daily series,
//! so the totals and the series always reconcile. The final
//! day is today, still in progress — figures for it are
//! partial by construction.
//!
//! Attribution convention (the remake states it plainly
//! because the pre-remake docs implied otherwise): every
//! windowed figure is a CREATION cohort — rows are picked by
//! their creation time — while status filters read the
//! status as of the query instant. A past window's
//! delivered/returned mix can therefore restate when a
//! status moves (an in-window slice delivered next month
//! joins that window's delivered population when it lands);
//! the money SNAPSHOTS themselves never change. The one
//! exception is the admin payouts block, whose stage figures
//! are true event flows keyed on the stage stamps
//! (`approved_at` / `paid_at` / `rejected_at`) and never
//! restate. Sub-orders are the unit of almost every metric,
//! because fulfilment and money move per seller slice;
//! parent orders are counted only where the metric says so.
//!
//! Seller metric definitions (scope: the sub-orders of ALL
//! stores the caller owns, in the window):
//! - `totals.sub_orders`: sub-orders NOT in `cancelled` —
//!   the sales population every seller money figure below
//!   shares. Cancelled slices never moved goods or money.
//! - `totals.goods_poisha`: SUM of `goods_subtotal_poisha`
//!   over that same non-cancelled population (before coupon
//!   discounts — discounts are visible in earnings, because
//!   the payout snapshot already nets them out).
//! - `totals.earnings_poisha`: SUM of the
//!   `seller_payout_poisha` snapshots over DELIVERED
//!   sub-orders only — exactly the Wave 9 earnings rule.
//! - `totals.delivered` / `returned` / `cancelled`: counts
//!   per current sub-order status.
//! - `totals.return_rate_bps`: returned / (delivered +
//!   returned) * 10_000, integer-truncated; 0 when the
//!   denominator is 0 (nothing has come back OR been kept).
//! - `daily`: one row per Dhaka day in the window,
//!   zero-filled by `generate_series` — days without sales
//!   appear with zeros, so the series length is always the
//!   window length. Per day: non-cancelled sub-order count,
//!   their goods, and the delivered slices' earnings.
//! - `top_products`: order items of non-cancelled
//!   sub-orders, grouped by product: units = SUM(quantity),
//!   goods = SUM(line_total_poisha); top 10 by goods.
//! - `status_breakdown`: counts per status over ALL
//!   sub-orders in the window (cancelled included — this is
//!   the operations view, not the money view).
//! - `courier_breakdown`: shipments of the window's
//!   NON-CANCELLED sub-orders, counted per courier; manual
//!   bookings count under their counter name
//!   (`manual_courier_name`) rather than the shared
//!   `manual` marker. (The window keys on the SUB-ORDER's
//!   creation, not the booking's: a parcel booked today for
//!   a pre-window order is not counted, and the Shipments
//!   surface's all-time per-courier rollup is a different,
//!   deliberately separate count.)
//!
//! Admin metric definitions (platform-wide, same window):
//! - `totals.gmv_poisha`: SUM(goods − discount + delivery)
//!   over sub-orders NOT cancelled — the platform-canonical
//!   GMV (the identical formula in the Overview and in
//!   metrics' today/yesterday figures): the merchandise +
//!   carriage value of the window's non-cancelled orders.
//!   It is GROSS of the two payment-side reductions, which
//!   are published beside it as bridge figures so the
//!   buyer's payable can be closed on the page:
//!   `totals.gift_card_discount_poisha` (redemptions on the
//!   same population — seller-funded value the buyer did
//!   not pay in cash) and `totals.loyalty_discount_poisha`
//!   (points redeemed on the same population —
//!   platform-funded). Buyer payable over the population =
//!   GMV − gift card − loyalty. Returned slices stay IN
//!   GMV (canon: the Overview does the same) even though
//!   their commission drops out below and the buyer was
//!   refunded goods − discount; refunds themselves live on
//!   the Returns surface, and `status_breakdown` shows how
//!   much of the window's volume came back.
//! - `totals.orders`: parent orders CREATED in the window
//!   (the orders table itself, any state — a fully
//!   cancelled order counts here but in no daily bucket,
//!   so SUM(daily.orders) <= totals.orders, the difference
//!   being exactly the fully-cancelled orders).
//! - `totals.sub_orders`: ALL sub-orders created in the
//!   window, cancelled included (the operations volume;
//!   the money populations above say when they exclude —
//!   `top_stores` and the seller surface exclude them).
//! - `totals.commission_poisha`: SUM of the STORED
//!   `commission_poisha` snapshots over DELIVERED
//!   sub-orders — the Overview canon exactly. The pre-remake
//!   recompute (goods − discount − seller_payout) is NOT
//!   used: since Wave 60 the payout snapshot also nets out
//!   the gift-card redemption, so the recompute returned
//!   commission + gift-card value and overstated earned
//!   commission by SUM(gift_card_discount_poisha) over the
//!   delivered population.
//! - `totals.new_users` / `new_stores`: rows created in
//!   the window — GROSS registrations (a store suspended
//!   later in the window still counts; users have no
//!   deletion path at all). The same convention as
//!   metrics' growth_today.
//! - `totals.payouts`: EVENT FLOWS, not a created-cohort
//!   snapshot (the pre-remake block filtered a created
//!   cohort by CURRENT status, so decided requests
//!   vanished from `requested_*`, approved-but-unpaid money
//!   appeared nowhere, and a request filed last window and
//!   paid in this one was invisible in both).
//!   `requested_count` / `requested_poisha` = requests
//!   CREATED in the window, whatever their current state;
//!   `approved_poisha` / `paid_poisha` / `rejected_poisha`
//!   = amounts whose stage stamp (`approved_at` /
//!   `paid_at` / `rejected_at`, written by the one payout
//!   transition path) falls in the window. Caveat: the
//!   stamps exist since migration 0072, which backfilled
//!   them from `processed_at` / the audit log; any pre-W28
//!   row the backfill left unstamped falls out of the
//!   stage windows (its creation still counts).
//! - `totals.charges_poisha`: SUM of `seller_charges`
//!   created in the window — ALL kinds: Wave 26 promotion
//!   purchases AND Wave 36 subscription purchases and
//!   renewals, split out as `promotion_charges_poisha` /
//!   `subscription_charges_poisha`. Charges are deductions
//!   from sellers' earnings balances, never refunded by
//!   policy, so gross = net.
//! - `totals.coupons`: the Coupons surface's usage canon,
//!   windowed on the redemption's creation:
//!   `redemptions` / `discount_poisha` are GROSS (a
//!   redemption row is written at checkout and never
//!   reversed, even when its order is later cancelled);
//!   `cancelled_redemptions` / `cancelled_discount_poisha`
//!   are the share whose parent order is currently
//!   cancelled (order axis); `returned_discount_poisha` is
//!   the allocated share sitting on currently-returned
//!   sub-orders (sub-order axis — kept as a separate query,
//!   exactly as on the Coupons surface, so the join cannot
//!   fan out); `net_discount_poisha` = gross − cancelled −
//!   returned. Known shared limit (the Coupons surface has
//!   it too): the discount share of ONE seller-cancelled
//!   slice inside an otherwise-live split order is in
//!   neither subtraction, so the net is an upper bound by
//!   that share.
//! - `totals.community`: the Wave 54 community figures.
//!   `new_follows` is windowed like the rest of the block;
//!   `total_follows`, `muted_follows` and
//!   `store_collections` are CURRENT ALL-TIME STOCKS (rows
//!   present now — an unfollow deletes its row, so these
//!   are the graph's present size, not a cumulative count)
//!   and deliberately do not move with the window.
//! - `status_breakdown`: counts per CURRENT status over
//!   ALL sub-orders created in the window (cancelled
//!   included — the operations view, as on the seller
//!   side).
//! - `top_stores`: per store over non-cancelled
//!   sub-orders: GMV by the same formula as the platform
//!   GMV, plus the non-cancelled sub-order count; top 10
//!   by GMV. The store's CURRENT status rides along — a
//!   suspended store keeps its historical sales here
//!   (finance history is not rewritten) and is badged, not
//!   hidden.
//! - `daily`: per Dhaka day, zero-filled: `orders` =
//!   DISTINCT parent orders among that day's non-cancelled
//!   sub-orders, `gmv_poisha` by the GMV formula.
//! - `window_start` / `window_end`: the Dhaka dates of the
//!   first and last day of the window (the daily series'
//!   own bounds), so a client can state the exact period
//!   instead of only a day count.
//!
//! The CSV export carries the seller daily series through
//! the domain CSV builder. Its `orders` column counts
//! SUB-ORDERS (seller slices) for the day — the same value
//! as the JSON daily rows' `sub_orders` field; the column
//! keeps the short name because the file is a seller's own
//! sales ledger, where a slice is the unit of work.

use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, HeaderValue},
    Json,
};
use chrono::NaiveDate;
use domain::{analytics_days, build_daily_csv};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::admin::require_admin;
use crate::auth::AuthUser;
use crate::stores::get_store_by_owner;
use crate::{ApiError, AppState};

/// The window start instant, as a SQL fragment: the start
/// (Asia/Dhaka) of the Dhaka day `days - 1` days before
/// today (Asia/Dhaka). `$1` is the clamped day count in
/// every query in this module.
const WINDOW_START: &str =
    "(((now() AT TIME ZONE 'Asia/Dhaka')::date - (($1 - 1)::int))::timestamp \
      AT TIME ZONE 'Asia/Dhaka')";

/// The window end instant, as a SQL fragment: the start
/// (Asia/Dhaka) of TOMORROW's Dhaka day. Every non-daily
/// query bounds its rows `>= WINDOW_START AND <
/// WINDOW_END` (remake): the daily series are bounded by
/// their `generate_series` range by construction, and
/// without the same upper bound here a future-dated row
/// would inflate the totals while appearing in no daily
/// bucket.
const WINDOW_END: &str =
    "(((now() AT TIME ZONE 'Asia/Dhaka')::date + 1)::timestamp \
      AT TIME ZONE 'Asia/Dhaka')";

/// Format a Dhaka date for the wire: `YYYY-MM-DD`.
fn date_string(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

// ---------------------------------------------------------------------------
// Public shapes — seller
// ---------------------------------------------------------------------------

/// The seller totals block; populations are defined in the
/// module doc.
#[derive(Debug, Serialize)]
pub struct SellerAnalyticsTotals {
    pub sub_orders: i64,
    pub goods_poisha: i64,
    pub earnings_poisha: i64,
    pub delivered: i64,
    pub returned: i64,
    pub cancelled: i64,
    pub return_rate_bps: i64,
}

/// One day of the seller series (Dhaka calendar day).
#[derive(Debug, Serialize)]
pub struct SellerDailyRow {
    pub date: String,
    pub sub_orders: i64,
    pub goods_poisha: i64,
    pub earnings_poisha: i64,
}

/// One top-selling product of the window.
#[derive(Debug, Serialize, FromRow)]
pub struct TopProduct {
    pub product_id: Uuid,
    pub title: String,
    pub units: i64,
    pub goods_poisha: i64,
}

/// One status bucket of the breakdown.
#[derive(Debug, Serialize, FromRow)]
pub struct StatusCount {
    pub status: String,
    pub count: i64,
}

/// One courier bucket of the breakdown. Shared by the
/// seller and admin responses.
#[derive(Debug, Serialize, FromRow)]
pub struct CourierCount {
    pub courier: String,
    pub count: i64,
}

/// Everything the seller analytics page needs in one
/// response.
#[derive(Debug, Serialize)]
pub struct SellerAnalytics {
    pub days: i64,
    pub totals: SellerAnalyticsTotals,
    pub daily: Vec<SellerDailyRow>,
    pub top_products: Vec<TopProduct>,
    pub status_breakdown: Vec<StatusCount>,
    pub courier_breakdown: Vec<CourierCount>,
}

// ---------------------------------------------------------------------------
// Public shapes — admin
// ---------------------------------------------------------------------------

/// The admin payouts block: EVENT FLOWS over the window
/// (remake — definitions in the module doc). Requests are
/// counted at creation; approvals, payments and rejections
/// at their stage stamps.
#[derive(Debug, Serialize)]
pub struct AdminPayoutTotals {
    pub requested_count: i64,
    pub requested_poisha: i64,
    pub approved_poisha: i64,
    pub paid_poisha: i64,
    pub rejected_poisha: i64,
}

/// The admin coupons block: the Coupons surface's usage
/// canon, windowed (remake — definitions in the module
/// doc). `redemptions` / `discount_poisha` are the gross
/// figures; the net is what survived cancellation and
/// returns.
#[derive(Debug, Serialize)]
pub struct AdminCouponTotals {
    pub redemptions: i64,
    pub discount_poisha: i64,
    pub cancelled_redemptions: i64,
    pub cancelled_discount_poisha: i64,
    pub returned_discount_poisha: i64,
    pub net_discount_poisha: i64,
}

/// The platform totals block; definitions in the module
/// doc.
#[derive(Debug, Serialize)]
pub struct AdminAnalyticsTotals {
    pub gmv_poisha: i64,
    pub orders: i64,
    pub sub_orders: i64,
    pub commission_poisha: i64,
    pub new_users: i64,
    pub new_stores: i64,
    /// The payment-side reductions on the GMV population
    /// (bridge figures — the buyer's payable over the
    /// population is GMV minus these two).
    pub gift_card_discount_poisha: i64,
    pub loyalty_discount_poisha: i64,
    pub payouts: AdminPayoutTotals,
    pub charges_poisha: i64,
    /// The `seller_charges` split by kind (their sum is
    /// `charges_poisha`).
    pub promotion_charges_poisha: i64,
    pub subscription_charges_poisha: i64,
    pub coupons: AdminCouponTotals,
    /// Wave 54's community surfaces. NOT counted in the
    /// same window style as the rest of the block: only
    /// `new_follows` is windowed; the other three are
    /// current all-time stocks (see the module doc).
    pub community: AdminCommunityTotals,
}

/// The Wave 54 community totals (admin analytics):
/// `new_follows` is counted in the window; the rest are
/// CURRENT all-time stocks — follows are counted as rows
/// present now (an unfollow deletes its row) AND in the
/// window (the graph's present size vs its growth), muted
/// follows are the present count of follows with notices
/// off, and store collections are the present shelf
/// count.
#[derive(Debug, Serialize)]
pub struct AdminCommunityTotals {
    pub total_follows: i64,
    pub new_follows: i64,
    pub muted_follows: i64,
    pub store_collections: i64,
}

/// One top store of the window, by GMV. `status` is the
/// store's CURRENT status (`active` / `suspended`): a
/// suspended store's historical sales stay in the chart
/// and are badged, never silently dropped (remake).
#[derive(Debug, Serialize, FromRow)]
pub struct TopStore {
    pub store_id: Uuid,
    pub slug: String,
    pub name: String,
    pub status: String,
    pub gmv_poisha: i64,
    pub sub_orders: i64,
}

/// One day of the platform series (Dhaka calendar day).
#[derive(Debug, Serialize)]
pub struct AdminDailyRow {
    pub date: String,
    pub orders: i64,
    pub gmv_poisha: i64,
}

/// Everything the admin analytics page needs in one
/// response. `window_start` / `window_end` are the Dhaka
/// dates bounding the window (the daily series' first and
/// last days), so clients state the exact period.
#[derive(Debug, Serialize)]
pub struct AdminAnalytics {
    pub days: i64,
    pub window_start: String,
    pub window_end: String,
    pub totals: AdminAnalyticsTotals,
    pub status_breakdown: Vec<StatusCount>,
    pub top_stores: Vec<TopStore>,
    pub courier_breakdown: Vec<CourierCount>,
    pub daily: Vec<AdminDailyRow>,
}

// ---------------------------------------------------------------------------
// Service functions — seller
// ---------------------------------------------------------------------------

/// The seller daily series for the window, zero-filled.
/// Shared by the JSON response and the CSV export so the
/// two can never disagree.
async fn seller_daily(
    pool: &PgPool,
    store_ids: &[Uuid],
    days: i64,
) -> Result<Vec<SellerDailyRow>, ApiError> {
    #[derive(FromRow)]
    struct DailyRow {
        day: NaiveDate,
        sub_orders: i64,
        goods_poisha: i64,
        earnings_poisha: i64,
    }

    let rows: Vec<DailyRow> = sqlx::query_as(
        "SELECT gs::date AS day, \
                COUNT(so.id) AS sub_orders, \
                COALESCE(SUM(so.goods_subtotal_poisha), 0)::bigint AS goods_poisha, \
                COALESCE(SUM(so.seller_payout_poisha) \
                    FILTER (WHERE so.status = 'delivered'), 0)::bigint AS earnings_poisha \
           FROM generate_series( \
                    (now() AT TIME ZONE 'Asia/Dhaka')::date - (($1 - 1)::int), \
                    (now() AT TIME ZONE 'Asia/Dhaka')::date, \
                    interval '1 day') AS gs \
           LEFT JOIN sub_orders so \
             ON (so.created_at AT TIME ZONE 'Asia/Dhaka')::date = gs::date \
            AND so.status <> 'cancelled' \
            AND so.store_id = ANY($2) \
          GROUP BY gs \
          ORDER BY gs",
    )
    .bind(days)
    .bind(store_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("seller analytics daily series", e))?;

    Ok(rows
        .into_iter()
        .map(|row| SellerDailyRow {
            date: date_string(row.day),
            sub_orders: row.sub_orders,
            goods_poisha: row.goods_poisha,
            earnings_poisha: row.earnings_poisha,
        })
        .collect())
}

/// Shipments per courier over the window's NON-CANCELLED
/// sub-orders (remake: a cancelled slice's shipment — a
/// raced or legacy row, since booking requires a confirmed
/// slice and cancellation only runs from placed/confirmed
/// — is not fulfilment activity; returned slices' trips
/// DID happen and stay counted). `store_ids` scopes to one
/// seller's store set; `None` is the platform-wide admin
/// view. Manual bookings count under their counter name.
async fn courier_breakdown(
    pool: &PgPool,
    store_ids: Option<&[Uuid]>,
    days: i64,
) -> Result<Vec<CourierCount>, ApiError> {
    sqlx::query_as(&format!(
        "SELECT COALESCE(sh.manual_courier_name, sh.courier) AS courier, \
                COUNT(*) AS count \
           FROM shipments sh \
           JOIN sub_orders so ON so.id = sh.sub_order_id \
          WHERE so.created_at >= {WINDOW_START} \
            AND so.created_at < {WINDOW_END} \
            AND so.status <> 'cancelled' \
            AND ($2::uuid[] IS NULL \
                 OR so.store_id = ANY($2)) \
          GROUP BY 1 \
          ORDER BY count DESC, courier"
    ))
    .bind(days)
    .bind(store_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("analytics courier breakdown", e))
}

/// The seller analytics for the caller's stores. A caller
/// without a store gets the same 404 as the dashboard —
/// analytics describe a selling business.
pub async fn seller_analytics(
    pool: &PgPool,
    user: &AuthUser,
    days: i64,
) -> Result<SellerAnalytics, ApiError> {
    get_store_by_owner(pool, user.user_id).await?;
    let store_ids = crate::access::owned_store_ids(pool, user.user_id).await?;
    seller_analytics_scoped(pool, &store_ids, days).await
}

/// The seller analytics over an explicit store scope — the
/// shared body behind [`seller_analytics`] and the Wave 34
/// scoped read (one store, resolved under `view_finances`).
pub async fn seller_analytics_scoped(
    pool: &PgPool,
    store_ids: &[Uuid],
    days: i64,
) -> Result<SellerAnalytics, ApiError> {
    #[derive(FromRow)]
    struct TotalsRow {
        sub_orders: i64,
        goods_poisha: i64,
        earnings_poisha: i64,
        delivered: i64,
        returned: i64,
        cancelled: i64,
    }

    let totals: TotalsRow = sqlx::query_as(&format!(
        "SELECT COUNT(*) FILTER (WHERE so.status <> 'cancelled') AS sub_orders, \
                COALESCE(SUM(so.goods_subtotal_poisha) \
                    FILTER (WHERE so.status <> 'cancelled'), 0)::bigint AS goods_poisha, \
                COALESCE(SUM(so.seller_payout_poisha) \
                    FILTER (WHERE so.status = 'delivered'), 0)::bigint AS earnings_poisha, \
                COUNT(*) FILTER (WHERE so.status = 'delivered') AS delivered, \
                COUNT(*) FILTER (WHERE so.status = 'returned') AS returned, \
                COUNT(*) FILTER (WHERE so.status = 'cancelled') AS cancelled \
           FROM sub_orders so \
          WHERE so.store_id = ANY($2) AND so.created_at >= {WINDOW_START} \
            AND so.created_at < {WINDOW_END}"
    ))
    .bind(days)
    .bind(store_ids)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("seller analytics totals", e))?;

    let settled = totals.delivered + totals.returned;
    let return_rate_bps = if settled > 0 {
        totals.returned * 10_000 / settled
    } else {
        0
    };

    let daily = seller_daily(pool, store_ids, days).await?;

    let top_products: Vec<TopProduct> = sqlx::query_as(&format!(
        "SELECT oi.product_id AS product_id, p.title AS title, \
                COALESCE(SUM(oi.quantity), 0)::bigint AS units, \
                COALESCE(SUM(oi.line_total_poisha), 0)::bigint AS goods_poisha \
           FROM order_items oi \
           JOIN sub_orders so ON so.id = oi.sub_order_id \
           JOIN products p ON p.id = oi.product_id \
          WHERE so.status <> 'cancelled' \
            AND so.store_id = ANY($2) \
            AND so.created_at >= {WINDOW_START} \
            AND so.created_at < {WINDOW_END} \
          GROUP BY oi.product_id, p.title \
          ORDER BY goods_poisha DESC, oi.product_id \
          LIMIT 10"
    ))
    .bind(days)
    .bind(store_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("seller analytics top products", e))?;

    let status_breakdown: Vec<StatusCount> = sqlx::query_as(&format!(
        "SELECT so.status AS status, COUNT(*) AS count \
           FROM sub_orders so \
          WHERE so.store_id = ANY($2) \
            AND so.created_at >= {WINDOW_START} \
            AND so.created_at < {WINDOW_END} \
          GROUP BY so.status \
          ORDER BY so.status"
    ))
    .bind(days)
    .bind(store_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("seller analytics status breakdown", e))?;

    let courier_breakdown = courier_breakdown(pool, Some(store_ids), days).await?;

    Ok(SellerAnalytics {
        days,
        totals: SellerAnalyticsTotals {
            sub_orders: totals.sub_orders,
            goods_poisha: totals.goods_poisha,
            earnings_poisha: totals.earnings_poisha,
            delivered: totals.delivered,
            returned: totals.returned,
            cancelled: totals.cancelled,
            return_rate_bps,
        },
        daily,
        top_products,
        status_breakdown,
        courier_breakdown,
    })
}

/// The seller daily series as a CSV download, through the
/// domain CSV builder.
pub async fn seller_analytics_csv(
    pool: &PgPool,
    user: &AuthUser,
    days: i64,
) -> Result<String, ApiError> {
    get_store_by_owner(pool, user.user_id).await?;
    let store_ids = crate::access::owned_store_ids(pool, user.user_id).await?;
    seller_analytics_csv_scoped(pool, &store_ids, days).await
}

/// The CSV export over an explicit store scope — the
/// shared body behind [`seller_analytics_csv`] and the
/// Wave 34 scoped export (one store, `view_finances`).
pub async fn seller_analytics_csv_scoped(
    pool: &PgPool,
    store_ids: &[Uuid],
    days: i64,
) -> Result<String, ApiError> {
    let daily = seller_daily(pool, store_ids, days).await?;
    let rows: Vec<(String, i64, i64, i64)> = daily
        .into_iter()
        .map(|row| (row.date, row.sub_orders, row.goods_poisha, row.earnings_poisha))
        .collect();
    Ok(build_daily_csv(&rows))
}

// ---------------------------------------------------------------------------
// Service functions — admin
// ---------------------------------------------------------------------------

/// The platform analytics. The caller is authorised by the
/// handler through the one `require_admin` guard before
/// this runs.
pub async fn admin_analytics(pool: &PgPool, days: i64) -> Result<AdminAnalytics, ApiError> {
    #[derive(FromRow)]
    struct TotalsRow {
        gmv_poisha: i64,
        orders: i64,
        sub_orders: i64,
        commission_poisha: i64,
        gift_card_discount_poisha: i64,
        loyalty_discount_poisha: i64,
        new_users: i64,
        new_stores: i64,
        payouts_requested_count: i64,
        payouts_requested_poisha: i64,
        payouts_approved_poisha: i64,
        payouts_paid_poisha: i64,
        payouts_rejected_poisha: i64,
        charges_poisha: i64,
        promotion_charges_poisha: i64,
        subscription_charges_poisha: i64,
        total_follows: i64,
        new_follows: i64,
        muted_follows: i64,
        store_collections: i64,
    }

    let totals: TotalsRow = sqlx::query_as(&format!(
        "SELECT \
           (SELECT COALESCE(SUM(goods_subtotal_poisha - discount_poisha \
                                + delivery_charge_poisha), 0)::bigint \
              FROM sub_orders \
             WHERE status <> 'cancelled' AND created_at >= {WINDOW_START} \
               AND created_at < {WINDOW_END}) \
             AS gmv_poisha, \
           (SELECT COUNT(*) FROM orders \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS orders, \
           (SELECT COUNT(*) FROM sub_orders \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS sub_orders, \
           (SELECT COALESCE(SUM(commission_poisha), 0)::bigint \
              FROM sub_orders \
             WHERE status = 'delivered' AND created_at >= {WINDOW_START} \
               AND created_at < {WINDOW_END}) \
             AS commission_poisha, \
           (SELECT COALESCE(SUM(gift_card_discount_poisha), 0)::bigint \
              FROM sub_orders \
             WHERE status <> 'cancelled' AND created_at >= {WINDOW_START} \
               AND created_at < {WINDOW_END}) \
             AS gift_card_discount_poisha, \
           (SELECT COALESCE(SUM(loyalty_discount_poisha), 0)::bigint \
              FROM sub_orders \
             WHERE status <> 'cancelled' AND created_at >= {WINDOW_START} \
               AND created_at < {WINDOW_END}) \
             AS loyalty_discount_poisha, \
           (SELECT COUNT(*) FROM users \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS new_users, \
           (SELECT COUNT(*) FROM stores \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS new_stores, \
           (SELECT COUNT(*) FROM payouts \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS payouts_requested_count, \
           (SELECT COALESCE(SUM(amount_poisha), 0)::bigint FROM payouts \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS payouts_requested_poisha, \
           (SELECT COALESCE(SUM(amount_poisha), 0)::bigint FROM payouts \
             WHERE approved_at >= {WINDOW_START} AND approved_at < {WINDOW_END}) \
             AS payouts_approved_poisha, \
           (SELECT COALESCE(SUM(amount_poisha), 0)::bigint FROM payouts \
             WHERE paid_at >= {WINDOW_START} AND paid_at < {WINDOW_END}) \
             AS payouts_paid_poisha, \
           (SELECT COALESCE(SUM(amount_poisha), 0)::bigint FROM payouts \
             WHERE rejected_at >= {WINDOW_START} AND rejected_at < {WINDOW_END}) \
             AS payouts_rejected_poisha, \
           (SELECT COALESCE(SUM(amount_poisha), 0)::bigint \
              FROM seller_charges \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS charges_poisha, \
           (SELECT COALESCE(SUM(amount_poisha), 0)::bigint \
              FROM seller_charges \
             WHERE kind = 'promotion' \
               AND created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS promotion_charges_poisha, \
           (SELECT COALESCE(SUM(amount_poisha), 0)::bigint \
              FROM seller_charges \
             WHERE kind = 'subscription' \
               AND created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS subscription_charges_poisha, \
           (SELECT COUNT(*) FROM store_follows) \
             AS total_follows, \
           (SELECT COUNT(*) FROM store_follows \
             WHERE created_at >= {WINDOW_START} AND created_at < {WINDOW_END}) \
             AS new_follows, \
           (SELECT COUNT(*) FROM store_follows \
             WHERE NOT notify_new_products) \
             AS muted_follows, \
           (SELECT COUNT(*) FROM store_collections) \
             AS store_collections"
    ))
    .bind(days)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("admin analytics totals", e))?;

    // The coupons block: the Coupons surface's usage canon,
    // windowed on the redemption's creation. Query A is the
    // redemption/order axis (coupon_redemptions is one row
    // per order, so the join cannot fan out); Query B is
    // the returned share on the sub-order axis, kept
    // separate exactly as there — joining sub_orders into
    // Query A would multiply each redemption's discount
    // once per sub-order.
    #[derive(FromRow)]
    struct CouponUsageRow {
        gross_redemptions: i64,
        gross_discount_poisha: i64,
        cancelled_redemptions: i64,
        cancelled_discount_poisha: i64,
    }

    let coupon_usage: CouponUsageRow = sqlx::query_as(&format!(
        "SELECT COUNT(*)::bigint AS gross_redemptions, \
                COALESCE(SUM(cr.discount_poisha), 0)::bigint \
                    AS gross_discount_poisha, \
                (COUNT(*) FILTER (WHERE o.status = 'cancelled'))::bigint \
                    AS cancelled_redemptions, \
                COALESCE(SUM(cr.discount_poisha) \
                    FILTER (WHERE o.status = 'cancelled'), 0)::bigint \
                    AS cancelled_discount_poisha \
           FROM coupon_redemptions cr \
           JOIN orders o ON o.id = cr.order_id \
          WHERE cr.created_at >= {WINDOW_START} \
            AND cr.created_at < {WINDOW_END}"
    ))
    .bind(days)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("admin analytics coupon usage", e))?;

    let returned_discount_poisha: i64 = sqlx::query_scalar(&format!(
        "SELECT COALESCE(SUM(so.discount_poisha), 0)::bigint \
           FROM sub_orders so \
           JOIN coupon_redemptions cr ON cr.order_id = so.order_id \
          WHERE so.status = 'returned' \
            AND cr.created_at >= {WINDOW_START} \
            AND cr.created_at < {WINDOW_END}"
    ))
    .bind(days)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("admin analytics coupon returned share", e))?;

    let status_breakdown: Vec<StatusCount> = sqlx::query_as(&format!(
        "SELECT so.status AS status, COUNT(*) AS count \
           FROM sub_orders so \
          WHERE so.created_at >= {WINDOW_START} \
            AND so.created_at < {WINDOW_END} \
          GROUP BY so.status \
          ORDER BY so.status"
    ))
    .bind(days)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("admin analytics status breakdown", e))?;

    let top_stores: Vec<TopStore> = sqlx::query_as(&format!(
        "SELECT so.store_id AS store_id, s.slug AS slug, s.name AS name, \
                s.status AS status, \
                COALESCE(SUM(so.goods_subtotal_poisha - so.discount_poisha \
                             + so.delivery_charge_poisha), 0)::bigint AS gmv_poisha, \
                COUNT(*) AS sub_orders \
           FROM sub_orders so \
           JOIN stores s ON s.id = so.store_id \
          WHERE so.status <> 'cancelled' AND so.created_at >= {WINDOW_START} \
            AND so.created_at < {WINDOW_END} \
          GROUP BY so.store_id, s.slug, s.name, s.status \
          ORDER BY gmv_poisha DESC, s.slug \
          LIMIT 10"
    ))
    .bind(days)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("admin analytics top stores", e))?;

    #[derive(FromRow)]
    struct DailyRow {
        day: NaiveDate,
        orders: i64,
        gmv_poisha: i64,
    }

    let daily_rows: Vec<DailyRow> = sqlx::query_as(
        "SELECT gs::date AS day, \
                COUNT(DISTINCT so.order_id) AS orders, \
                COALESCE(SUM(so.goods_subtotal_poisha - so.discount_poisha \
                             + so.delivery_charge_poisha), 0)::bigint AS gmv_poisha \
           FROM generate_series( \
                    (now() AT TIME ZONE 'Asia/Dhaka')::date - (($1 - 1)::int), \
                    (now() AT TIME ZONE 'Asia/Dhaka')::date, \
                    interval '1 day') AS gs \
           LEFT JOIN sub_orders so \
             ON (so.created_at AT TIME ZONE 'Asia/Dhaka')::date = gs::date \
            AND so.status <> 'cancelled' \
          GROUP BY gs \
          ORDER BY gs",
    )
    .bind(days)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("admin analytics daily series", e))?;

    let courier_breakdown = courier_breakdown(pool, None, days).await?;

    // The window's Dhaka dates are the daily series' own
    // bounds (the series is zero-filled, so it always has
    // exactly `days` rows).
    let daily: Vec<AdminDailyRow> = daily_rows
        .into_iter()
        .map(|row| AdminDailyRow {
            date: date_string(row.day),
            orders: row.orders,
            gmv_poisha: row.gmv_poisha,
        })
        .collect();
    let window_start = daily
        .first()
        .map(|row| row.date.clone())
        .unwrap_or_default();
    let window_end = daily
        .last()
        .map(|row| row.date.clone())
        .unwrap_or_default();

    Ok(AdminAnalytics {
        days,
        window_start,
        window_end,
        totals: AdminAnalyticsTotals {
            gmv_poisha: totals.gmv_poisha,
            orders: totals.orders,
            sub_orders: totals.sub_orders,
            commission_poisha: totals.commission_poisha,
            gift_card_discount_poisha: totals.gift_card_discount_poisha,
            loyalty_discount_poisha: totals.loyalty_discount_poisha,
            new_users: totals.new_users,
            new_stores: totals.new_stores,
            payouts: AdminPayoutTotals {
                requested_count: totals.payouts_requested_count,
                requested_poisha: totals.payouts_requested_poisha,
                approved_poisha: totals.payouts_approved_poisha,
                paid_poisha: totals.payouts_paid_poisha,
                rejected_poisha: totals.payouts_rejected_poisha,
            },
            charges_poisha: totals.charges_poisha,
            promotion_charges_poisha: totals.promotion_charges_poisha,
            subscription_charges_poisha: totals.subscription_charges_poisha,
            coupons: AdminCouponTotals {
                redemptions: coupon_usage.gross_redemptions,
                discount_poisha: coupon_usage.gross_discount_poisha,
                cancelled_redemptions: coupon_usage.cancelled_redemptions,
                cancelled_discount_poisha: coupon_usage.cancelled_discount_poisha,
                returned_discount_poisha,
                net_discount_poisha: coupon_usage.gross_discount_poisha
                    - coupon_usage.cancelled_discount_poisha
                    - returned_discount_poisha,
            },
            community: AdminCommunityTotals {
                total_follows: totals.total_follows,
                new_follows: totals.new_follows,
                muted_follows: totals.muted_follows,
                store_collections: totals.store_collections,
            },
        },
        status_breakdown,
        top_stores,
        courier_breakdown,
        daily,
    })
}

// ---------------------------------------------------------------------------
// Request shapes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AnalyticsQuery {
    pub days: Option<i64>,
}

// ---------------------------------------------------------------------------
// Handlers (thin)
// ---------------------------------------------------------------------------

pub async fn seller_analytics_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<AnalyticsQuery>,
    Query(scope): Query<crate::access::StoreScopeQuery>,
) -> Result<Json<SellerAnalytics>, ApiError> {
    let pool = state.require_pool()?;
    let days = analytics_days(query.days);
    // Wave 34: `?store_id=` scopes the analytics to one
    // store under `view_finances` (owner or manager);
    // without it, the caller's own stores, as before.
    match scope.store_id {
        Some(_) => {
            let (store, _role) = crate::access::resolve_scoped_store(
                pool,
                user.user_id,
                scope.store_id,
                domain::STORE_ACTION_VIEW_FINANCES,
            )
            .await?;
            Ok(Json(
                seller_analytics_scoped(pool, &[store.id], days).await?,
            ))
        }
        None => Ok(Json(seller_analytics(pool, &user, days).await?)),
    }
}

pub async fn seller_analytics_csv_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<AnalyticsQuery>,
    Query(scope): Query<crate::access::StoreScopeQuery>,
) -> Result<(HeaderMap, String), ApiError> {
    let pool = state.require_pool()?;
    let days = analytics_days(query.days);
    // Wave 34: the CSV honours the same `?store_id=` scope
    // as the JSON analytics (it is built from the same
    // daily series, so the two can never disagree).
    let csv = match scope.store_id {
        Some(_) => {
            let (store, _role) = crate::access::resolve_scoped_store(
                pool,
                user.user_id,
                scope.store_id,
                domain::STORE_ACTION_VIEW_FINANCES,
            )
            .await?;
            seller_analytics_csv_scoped(pool, &[store.id], days).await?
        }
        None => seller_analytics_csv(pool, &user, days).await?,
    };
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"seller-analytics-{days}d.csv\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok((headers, csv))
}

pub async fn admin_analytics_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<AnalyticsQuery>,
) -> Result<Json<AdminAnalytics>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let days = analytics_days(query.days);
    Ok(Json(admin_analytics(pool, days).await?))
}
