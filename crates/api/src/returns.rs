//! Returns (Wave 16): buyer return requests for DELIVERED
//! sub-orders, the seller's approve / reject / received decisions,
//! and the admin refund queue.
//!
//! The flow, with every rule in the pure domain functions: a buyer
//! may request a return only for a sub-order that was `delivered`
//! (`can_request_return`) — one request per sub-order, enforced by
//! the UNIQUE constraint in migration 0018 and checked here first
//! so the buyer gets a clean 409. The seller who owns the store
//! approves or rejects (`can_transition_return`); when the goods
//! physically come back, the seller marks the request `received`,
//! which in ONE transaction snapshots the refund
//! (`compute_refund_poisha`: goods minus the sub-order's coupon
//! discount — the delivery charge is never refunded, the courier
//! trip was consumed), moves the refund to `pending`, moves the
//! sub-order to `returned` and restocks its items through the one
//! shared restock helper.
//!
//! The refund itself is an OFF-PLATFORM obligation: no payment
//! gateway refund API is wired (the Wave 5 TODO), so `pending`
//! means "the platform owes the buyer this amount" and an admin
//! marks it `done` after refunding by bKash / cash outside the
//! system. The `done` flag is a record of that fact, never a
//! claim that a gateway moved money.
//!
//! Wave 41 (audit HI-52): marking a refund `done` also settles
//! the amount against the order's payment record in the same
//! transaction (`settle_payment_refund` below): the payment's
//! `refund_amount_poisha` accumulates per return, and when
//! every sub-order of a fully online-paid order has its refund
//! done, the payment and the order's `payment_status` move to
//! `refunded` — the state Wave 5's schema always had but no
//! code ever reached.
//!
//! Courier-driven returns (RTO) are NOT return requests: they
//! restock through the shipment refresh path (see `shipments`)
//! and never create rows here or refunds anywhere.
//!
//! Wave 35: marking a return received also claws back the
//! loyalty points the sub-order earned when it was delivered
//! (the `loyalty` module's return hook), inside the same
//! transaction — goods that came back un-earn their points.
//! (An RTO parcel was never delivered, so it never earned
//! anything and needs no clawback.)
//!
//! Wave 60: the same receipt restores the sub-order's
//! gift-card redemption to the card (proportional to the
//! refund basis — the whole redemption for a whole-sub-order
//! return) and the stored cash refund drops by the restored
//! amount, so the buyer recovers the card-funded slice as
//! card balance instead of cash and is never paid twice.
//!
//! Admin returns remake: the admin side of this module is
//! rebuilt to the remake standard. The queue is a
//! purpose-built admin row (masked account phone, store
//! name, receipt/refund stamps from migration 0082)
//! assembled set-wise with a whole-queue summary — the
//! pre-remake list ran the per-row seller loader (an N+1)
//! and carried no summary at all. Refund-done now follows
//! the payouts mark-paid canon: it REQUIRES the
//! off-platform payment reference whenever cash moved
//! (refund amount > 0), stamps the acting admin and the
//! moment on the row, writes the reference into the audit
//! detail, and tells the buyer (`return_refund_done`, in
//! the same transaction). A zero-cash completion (the
//! whole refund was restored to a gift card at receipt)
//! needs no reference — no cash moves at done time — and
//! sends no notice. The Wave 41 settlement now runs
//! UNCONDITIONALLY with the (possibly zero) amount: the
//! pre-remake `refund > 0` gate meant a fully
//! gift-card-funded order's final refund-done never ran
//! the completion count, so its payment stayed `paid`
//! forever even though every sub-order's refund was done.
//! The stranded-RTO population (courier returns on
//! advance-paid orders) is surfaced read-only on this
//! surface via the shipments summary's own aggregate —
//! see `admin::stranded_advance_summary` and the README
//! open-decision note; creating that refund obligation
//! awaits the owner's ruling and is NOT implemented here.

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use domain::{
    bn_to_en_digits, can_request_return, can_transition_return, compute_refund_poisha, mask_phone,
    normalize_bd_phone, search_like_pattern, validate_payment_reference,
    validate_return_list_sort, validate_return_reason, ReturnSort,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::access::{accessible_store_ids, require_role, store_role_on};
use crate::admin::{require_admin, stranded_advance_summary, AdminShipmentAdvanceStranded};
use crate::audit::{list_audit_for_target, record_admin_action, AdminAuditEntry};
use crate::metrics::RefundsPending;
use crate::auth::AuthUser;
use crate::orders::restock_sub_order_items;
use crate::products::clamp_pagination;
use crate::{ApiError, AppState};

// ---------------------------------------------------------------------------
// Public shapes
// ---------------------------------------------------------------------------

/// One returned line, as summarised on the return views.
#[derive(Debug, Clone, Serialize)]
pub struct ReturnItemSummary {
    pub title_snapshot: String,
    pub quantity: i32,
    pub line_total_poisha: i64,
}

/// A return request as the BUYER sees it: their own request, its
/// status, and the refund snapshot once the goods were received.
#[derive(Debug, Clone, Serialize)]
pub struct ReturnRequest {
    pub id: Uuid,
    pub sub_order_id: Uuid,
    pub order_id: Uuid,
    pub buyer_id: Uuid,
    pub store_id: Uuid,
    pub store_slug: String,
    pub reason: String,
    /// requested | approved | rejected | received
    pub status: String,
    /// Goods minus the sub-order's coupon discount, snapshotted
    /// when the seller received the goods back; `None` before.
    pub refund_poisha: Option<i64>,
    /// none | pending | done — the refund's own lifecycle.
    pub refund_status: String,
    pub seller_note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub items: Vec<ReturnItemSummary>,
}

/// A return request as the SELLER (and the admin refund queue)
/// sees it: the buyer view plus the buyer's MASKED phone — enough
/// to contact the buyer about the return, never the full number.
#[derive(Debug, Clone, Serialize)]
pub struct SellerReturnRequest {
    pub id: Uuid,
    pub sub_order_id: Uuid,
    pub order_id: Uuid,
    pub buyer_id: Uuid,
    pub buyer_phone_masked: String,
    pub store_id: Uuid,
    pub store_slug: String,
    pub reason: String,
    /// requested | approved | rejected | received
    pub status: String,
    pub refund_poisha: Option<i64>,
    /// none | pending | done — the refund's own lifecycle.
    pub refund_status: String,
    pub seller_note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub items: Vec<ReturnItemSummary>,
}

/// A page of buyer return requests plus the total count.
#[derive(Debug, Serialize)]
pub struct ReturnRequestList {
    pub items: Vec<ReturnRequest>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
}

/// A page of seller/admin return requests plus the total count.
#[derive(Debug, Serialize)]
pub struct SellerReturnRequestList {
    pub items: Vec<SellerReturnRequest>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
}

// ---------------------------------------------------------------------------
// Row type + loaders (one loader per shape)
// ---------------------------------------------------------------------------

#[derive(FromRow)]
struct ReturnRequestRow {
    id: Uuid,
    sub_order_id: Uuid,
    order_id: Uuid,
    buyer_id: Uuid,
    buyer_phone: String,
    store_id: Uuid,
    store_slug: String,
    reason: String,
    status: String,
    refund_poisha: Option<i64>,
    refund_status: String,
    seller_note: Option<String>,
    created_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
}

const RETURN_COLUMNS: &str = "rr.id, rr.sub_order_id, rr.order_id, rr.buyer_id, \
    u.phone AS buyer_phone, rr.store_id, s.slug AS store_slug, rr.reason, rr.status, \
    rr.refund_poisha, rr.refund_status, rr.seller_note, rr.created_at, rr.decided_at";

const RETURN_FROM: &str = "FROM return_requests rr \
    JOIN stores s ON s.id = rr.store_id \
    JOIN users u ON u.id = rr.buyer_id";

async fn load_return_items(
    pool: &PgPool,
    sub_order_id: Uuid,
) -> Result<Vec<ReturnItemSummary>, ApiError> {
    let rows: Vec<(String, i32, i64)> = sqlx::query_as(
        "SELECT title_snapshot, quantity, line_total_poisha FROM order_items \
         WHERE sub_order_id = $1 ORDER BY id",
    )
    .bind(sub_order_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load return items", e))?;
    Ok(rows
        .into_iter()
        .map(|(title_snapshot, quantity, line_total_poisha)| ReturnItemSummary {
            title_snapshot,
            quantity,
            line_total_poisha,
        })
        .collect())
}

async fn buyer_view(pool: &PgPool, row: ReturnRequestRow) -> Result<ReturnRequest, ApiError> {
    let items = load_return_items(pool, row.sub_order_id).await?;
    Ok(ReturnRequest {
        id: row.id,
        sub_order_id: row.sub_order_id,
        order_id: row.order_id,
        buyer_id: row.buyer_id,
        store_id: row.store_id,
        store_slug: row.store_slug,
        reason: row.reason,
        status: row.status,
        refund_poisha: row.refund_poisha,
        refund_status: row.refund_status,
        seller_note: row.seller_note,
        created_at: row.created_at,
        decided_at: row.decided_at,
        items,
    })
}

async fn seller_view(
    pool: &PgPool,
    row: ReturnRequestRow,
) -> Result<SellerReturnRequest, ApiError> {
    let items = load_return_items(pool, row.sub_order_id).await?;
    Ok(SellerReturnRequest {
        id: row.id,
        sub_order_id: row.sub_order_id,
        order_id: row.order_id,
        buyer_id: row.buyer_id,
        buyer_phone_masked: mask_phone(&row.buyer_phone),
        store_id: row.store_id,
        store_slug: row.store_slug,
        reason: row.reason,
        status: row.status,
        refund_poisha: row.refund_poisha,
        refund_status: row.refund_status,
        seller_note: row.seller_note,
        created_at: row.created_at,
        decided_at: row.decided_at,
        items,
    })
}

/// Load one return request (buyer view) by id.
pub async fn load_return_request(
    pool: &PgPool,
    return_id: Uuid,
) -> Result<ReturnRequest, ApiError> {
    let row: ReturnRequestRow = sqlx::query_as(&format!(
        "SELECT {RETURN_COLUMNS} {RETURN_FROM} WHERE rr.id = $1"
    ))
    .bind(return_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load return request", e))?
    .ok_or_else(|| ApiError::not_found("return request not found"))?;
    buyer_view(pool, row).await
}

/// Load one return request (seller view) by id.
pub async fn load_seller_return_request(
    pool: &PgPool,
    return_id: Uuid,
) -> Result<SellerReturnRequest, ApiError> {
    let row: ReturnRequestRow = sqlx::query_as(&format!(
        "SELECT {RETURN_COLUMNS} {RETURN_FROM} WHERE rr.id = $1"
    ))
    .bind(return_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load return request", e))?
    .ok_or_else(|| ApiError::not_found("return request not found"))?;
    seller_view(pool, row).await
}

/// Is this SQLx error a Postgres unique-constraint violation (23505)?
fn is_unique_violation(err: &sqlx::Error) -> bool {
    match err.as_database_error() {
        Some(db) => db.code().is_some_and(|code| code.as_ref() == "23505"),
        None => false,
    }
}

// ---------------------------------------------------------------------------
// Buyer: create + list
// ---------------------------------------------------------------------------

/// Open a return request for one of the caller's DELIVERED
/// sub-orders. Ownership is checked through the parent order and
/// a sub-order that is not the buyer's is a 404 (the same no-leak
/// rule as the buyer order endpoints); a sub-order that has not
/// been delivered is a 409, and so is a second request for the
/// same sub-order (one return per sub-order — the UNIQUE
/// constraint is the backstop).
pub async fn create_return_request(
    pool: &PgPool,
    user: &AuthUser,
    sub_order_id: Uuid,
    reason: &str,
) -> Result<ReturnRequest, ApiError> {
    validate_return_reason(reason).map_err(ApiError::bad_request)?;
    let reason = reason.trim();

    let row: Option<(Uuid, Uuid, String, Uuid)> = sqlx::query_as(
        "SELECT so.order_id, so.store_id, so.status, o.buyer_user_id \
         FROM sub_orders so JOIN orders o ON o.id = so.order_id WHERE so.id = $1",
    )
    .bind(sub_order_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load sub-order for return", e))?;
    let (order_id, store_id, sub_status, buyer_user_id) =
        row.ok_or_else(|| ApiError::not_found("sub-order not found"))?;
    if buyer_user_id != user.user_id {
        return Err(ApiError::not_found("sub-order not found"));
    }
    if !can_request_return(&sub_status) {
        return Err(ApiError::conflict(format!(
            "only a delivered sub-order can be returned (currently '{sub_status}')"
        )));
    }

    let return_id: Uuid = sqlx::query_scalar(
        "INSERT INTO return_requests (sub_order_id, order_id, buyer_id, store_id, reason) \
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(sub_order_id)
    .bind(order_id)
    .bind(user.user_id)
    .bind(store_id)
    .bind(reason)
    .fetch_one(pool)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            ApiError::conflict("a return has already been requested for this sub-order")
        } else {
            ApiError::internal("insert return request", e)
        }
    })?;

    load_return_request(pool, return_id).await
}

/// The caller's own return requests, newest first, paginated.
pub async fn list_return_requests_for_buyer(
    pool: &PgPool,
    user: &AuthUser,
    page: Option<i64>,
    limit: Option<i64>,
) -> Result<ReturnRequestList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;

    let total: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM return_requests WHERE buyer_id = $1")
            .bind(user.user_id)
            .fetch_one(pool)
            .await
            .map_err(|e| ApiError::internal("count buyer return requests", e))?;

    let rows: Vec<ReturnRequestRow> = sqlx::query_as(&format!(
        "SELECT {RETURN_COLUMNS} {RETURN_FROM} WHERE rr.buyer_id = $1 \
         ORDER BY rr.created_at DESC, rr.id LIMIT $2 OFFSET $3"
    ))
    .bind(user.user_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list buyer return requests", e))?;

    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        items.push(buyer_view(pool, row).await?);
    }
    Ok(ReturnRequestList {
        items,
        total,
        page,
        limit,
    })
}

// ---------------------------------------------------------------------------
// Seller: list + decisions
// ---------------------------------------------------------------------------

/// Return requests for the stores the caller may work
/// orders in (Wave 34: their own stores plus member stores
/// whose role carries `manage_orders`), newest first.
pub async fn list_return_requests_for_seller(
    pool: &PgPool,
    user: &AuthUser,
    page: Option<i64>,
    limit: Option<i64>,
) -> Result<SellerReturnRequestList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;
    let store_ids =
        accessible_store_ids(pool, user.user_id, domain::STORE_ACTION_MANAGE_ORDERS).await?;

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM return_requests rr WHERE rr.store_id = ANY($1)",
    )
    .bind(&store_ids)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count seller return requests", e))?;

    let rows: Vec<ReturnRequestRow> = sqlx::query_as(&format!(
        "SELECT {RETURN_COLUMNS} {RETURN_FROM} WHERE rr.store_id = ANY($1) \
         ORDER BY rr.created_at DESC, rr.id LIMIT $2 OFFSET $3"
    ))
    .bind(&store_ids)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list seller return requests", e))?;

    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        items.push(seller_view(pool, row).await?);
    }
    Ok(SellerReturnRequestList {
        items,
        total,
        page,
        limit,
    })
}

/// Decide one of the caller's return requests: `approved` or
/// `rejected`, the only moves out of `requested`. Ownership first
/// (404 unknown id, 403 someone else's store — the seller
/// sub-order rule), then the domain transition table (409 on an
/// illegal move). An optional note is stored for the buyer; a
/// decision without a note keeps any note already there.
pub async fn decide_return_request(
    pool: &PgPool,
    user: &AuthUser,
    return_id: Uuid,
    target: &str,
    note: Option<&str>,
) -> Result<SellerReturnRequest, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin return decision transaction", e))?;

    let current: Option<(String, Uuid, Uuid)> = sqlx::query_as(
        "SELECT rr.status, s.owner_user_id, rr.store_id FROM return_requests rr \
         JOIN stores s ON s.id = rr.store_id WHERE rr.id = $1 FOR UPDATE OF rr",
    )
    .bind(return_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("load return request for decision", e))?;
    let (current_status, owner_user_id, store_id) =
        current.ok_or_else(|| ApiError::not_found("return request not found"))?;
    // Wave 34: the owner, or a member whose role carries
    // `manage_orders`; no relationship keeps the historical
    // 403 (the seller sub-order rule).
    if owner_user_id != user.user_id {
        match store_role_on(&mut *tx, user.user_id, store_id).await? {
            Some(role) => require_role(&role, domain::STORE_ACTION_MANAGE_ORDERS)?,
            None => {
                return Err(ApiError::forbidden(
                    "you do not own this return request's store",
                ))
            }
        }
    }
    if !can_transition_return(&current_status, target) {
        return Err(ApiError::conflict(format!(
            "cannot move return request from '{current_status}' to '{target}'"
        )));
    }

    let note = note.map(str::trim).filter(|note| !note.is_empty());
    sqlx::query(
        "UPDATE return_requests SET status = $2, \
         seller_note = COALESCE($3, seller_note), decided_at = now() WHERE id = $1",
    )
    .bind(return_id)
    .bind(target)
    .bind(note)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("decide return request", e))?;

    // Wave 29: the buyer's return_update notification, in
    // the same transaction (the helper reads the just-updated
    // row, so the body reports the decided status).
    crate::notices::enqueue_return_notice(&mut tx, return_id).await?;

    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit return decision", e))?;

    load_seller_return_request(pool, return_id).await
}

/// Mark an APPROVED return as received back: the goods are in the
/// seller's hands again. ONE transaction snapshots the refund
/// (goods minus the sub-order's coupon discount, via the domain
/// function), opens the refund as `pending`, moves the sub-order
/// to `returned` and restocks its items through the shared
/// restock helper — the goods, the money obligation and the stock
/// can never disagree. Any other starting status is a 409.
pub async fn mark_return_received(
    pool: &PgPool,
    user: &AuthUser,
    return_id: Uuid,
) -> Result<SellerReturnRequest, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin return receipt transaction", e))?;

    let current: Option<(String, Uuid, Uuid, Uuid, i64, i64)> = sqlx::query_as(
        "SELECT rr.status, s.owner_user_id, rr.store_id, rr.sub_order_id, \
         so.goods_subtotal_poisha, so.discount_poisha \
         FROM return_requests rr \
         JOIN stores s ON s.id = rr.store_id \
         JOIN sub_orders so ON so.id = rr.sub_order_id \
         WHERE rr.id = $1 FOR UPDATE OF rr",
    )
    .bind(return_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("load return request for receipt", e))?;
    let (current_status, owner_user_id, store_id, sub_order_id, goods_poisha, discount_poisha) =
        current.ok_or_else(|| ApiError::not_found("return request not found"))?;
    // Wave 34: same access rule as the decision above.
    if owner_user_id != user.user_id {
        match store_role_on(&mut *tx, user.user_id, store_id).await? {
            Some(role) => require_role(&role, domain::STORE_ACTION_MANAGE_ORDERS)?,
            None => {
                return Err(ApiError::forbidden(
                    "you do not own this return request's store",
                ))
            }
        }
    }
    if !can_transition_return(&current_status, "received") {
        return Err(ApiError::conflict(format!(
            "only an approved return can be marked received (currently '{current_status}')"
        )));
    }

    let refund_poisha = compute_refund_poisha(goods_poisha, discount_poisha);
    // Wave 60: the gift-card-funded share of this refund is
    // restored to the CARD, not owed in cash — the hook
    // returns how much it restored (proportional to the
    // refund basis; whole-sub-order returns restore the
    // full redemption), and the stored refund drops by
    // exactly that. The buyer's total recovery is
    // unchanged — cash here plus card balance there — and
    // the Wave 41 payment-refund settlement below folds in
    // the cash figure only, which is all the gateway ever
    // collected. Restoring never extends the card's life:
    // an expired card's balance returns but stays expired
    // (the `gift_cards` module doc).
    let gift_card_restored = crate::gift_cards::restore_for_returned_sub_order(
        &mut tx,
        sub_order_id,
        refund_poisha,
        refund_poisha,
    )
    .await?;
    let refund_poisha = refund_poisha - gift_card_restored;
    // Admin returns remake (migration 0082): stamp the
    // receipt moment and the ACTING user — the owner, or a
    // member with `manage_orders`; never assumed to be the
    // owner. `received_at` is the honest start of the
    // refund-pending age the admin queue reports (the
    // request's creation time would count the buyer's
    // shipping time as platform delay). `decided_at` keeps
    // its meaning: the approve/reject moment only.
    sqlx::query(
        "UPDATE return_requests SET status = 'received', refund_poisha = $2, \
         refund_status = 'pending', received_at = now(), received_by_user_id = $3 \
         WHERE id = $1",
    )
    .bind(return_id)
    .bind(refund_poisha)
    .bind(user.user_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("mark return received", e))?;

    sqlx::query("UPDATE sub_orders SET status = 'returned' WHERE id = $1")
        .bind(sub_order_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("mark sub-order returned", e))?;

    restock_sub_order_items(&mut tx, sub_order_id, "return_restock").await?;

    // Wave 35: goods that came back un-earn their loyalty
    // points — the clawback mirrors the sub-order's earn row,
    // in this transaction (the `loyalty` module's return hook).
    let buyer_id: Uuid =
        sqlx::query_scalar("SELECT buyer_id FROM return_requests WHERE id = $1")
            .bind(return_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| ApiError::internal("load return buyer for loyalty clawback", e))?;
    crate::loyalty::clawback_for_returned_sub_order(&mut tx, buyer_id, sub_order_id).await?;

    // Wave 29: the buyer's return_update notification
    // (received — with the refund snapshot the helper reads
    // from the just-updated row), in the same transaction.
    crate::notices::enqueue_return_notice(&mut tx, return_id).await?;

    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit return receipt", e))?;

    load_seller_return_request(pool, return_id).await
}

// ---------------------------------------------------------------------------
// Admin: the returns queue (admin returns remake)
// ---------------------------------------------------------------------------

/// A return request as the ADMIN queue sees it: the seller
/// view's fields, plus the store's name, and the receipt /
/// refund-completion stamps of migration 0082. A
/// PURPOSE-BUILT shape, not the seller struct reused: the
/// admin-only fields (the refund reference, the admin
/// actor) must never leak into seller or buyer payloads,
/// and the pre-remake admin list paid a per-row loader
/// (an N+1) for a view that was never designed for it.
#[derive(Debug, Clone, Serialize)]
pub struct AdminReturnRequest {
    pub id: Uuid,
    pub sub_order_id: Uuid,
    pub order_id: Uuid,
    pub buyer_id: Uuid,
    /// The buyer's ACCOUNT phone, masked — the list canon.
    /// The full delivery phone exists only in the detail.
    pub buyer_phone_masked: String,
    pub store_id: Uuid,
    pub store_slug: String,
    pub store_name: String,
    pub reason: String,
    /// requested | approved | rejected | received
    pub status: String,
    pub refund_poisha: Option<i64>,
    /// none | pending | done — the refund's own lifecycle.
    pub refund_status: String,
    pub seller_note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    /// When the seller received the goods back, and the
    /// user who marked it (owner or a `manage_orders`
    /// member). NULL on pre-remake receipts — no honest
    /// source exists (migration 0082) — and the queue's
    /// age block reports those as unknown-age, never
    /// guessed from `created_at`.
    pub received_at: Option<DateTime<Utc>>,
    pub received_by_user_id: Option<Uuid>,
    /// When an admin recorded the refund done, which
    /// admin, and the off-platform reference recorded.
    pub refund_done_at: Option<DateTime<Utc>>,
    pub refund_done_by_user_id: Option<Uuid>,
    pub refund_reference: Option<String>,
    pub items: Vec<ReturnItemSummary>,
}

/// Return counts by lifecycle status (whole queue).
#[derive(Debug, Serialize)]
pub struct AdminReturnStatusCounts {
    pub requested: i64,
    pub approved: i64,
    pub rejected: i64,
    pub received: i64,
}

/// Return counts by refund lifecycle (whole queue).
#[derive(Debug, Serialize)]
pub struct AdminReturnRefundStatusCounts {
    pub none: i64,
    pub pending: i64,
    pub done: i64,
}

/// How long received-but-unrefunded returns have been
/// waiting, aged from `received_at` (migration 0082) —
/// the platform's own delay only. Pre-remake receipts
/// have no `received_at`; they are counted in
/// `unknown_age_count` and excluded from the age figures
/// rather than aged from the request's creation (which
/// would bill the buyer's shipping time to the platform).
#[derive(Debug, Serialize)]
pub struct AdminReturnPendingAge {
    /// Seconds since the oldest KNOWN receipt in the
    /// pending population; `None` when the population is
    /// empty or every age is unknown.
    pub oldest_age_secs: Option<i64>,
    /// Pending longer than 24 hours (known ages only).
    pub over_24h: i64,
    /// Pending longer than 72 hours (known ages only).
    pub over_72h: i64,
    /// Pending rows whose age cannot be known (no
    /// `received_at` — received before the remake).
    pub unknown_age_count: i64,
}

/// The whole-queue summary for the admin returns list.
/// Takes only the pool — filters are never parameters, so
/// the summary structurally cannot become filter-shaped
/// (the payouts/orders canon). `refunds_pending` and
/// `open_returns` deliberately reuse the OVERVIEW metrics
/// definitions (and the metrics struct), so the queue and
/// the overview can never disagree about who is waiting;
/// `advance_stranded` is the shipments summary's own
/// aggregate, shared — one definition, two views.
#[derive(Debug, Serialize)]
pub struct AdminReturnSummary {
    pub total: i64,
    pub by_status: AdminReturnStatusCounts,
    pub by_refund_status: AdminReturnRefundStatusCounts,
    /// requested + approved (the metrics `open_returns`
    /// population): decisions still owed by sellers.
    pub open_returns: i64,
    /// status = 'received' AND refund_status = 'pending'
    /// (the metrics `refunds_pending` population, struct
    /// included): refunds the platform owes buyers.
    pub refunds_pending: RefundsPending,
    /// SUM of the stored refund snapshots over
    /// refund_status = 'done' — gross recorded refunds
    /// (coupon redemptions are never reversed, so this is
    /// a gross figure by construction).
    pub refunds_done_amount_poisha: i64,
    pub pending_age: AdminReturnPendingAge,
    pub advance_stranded: AdminShipmentAdvanceStranded,
}

/// The admin returns list envelope: `total` is the
/// FILTERED count; `summary` describes the whole queue.
#[derive(Debug, Serialize)]
pub struct AdminReturnList {
    pub items: Vec<AdminReturnRequest>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
    pub summary: AdminReturnSummary,
}

/// The sub-order's money, from its stored snapshots ONLY
/// (the returns canon: never recomputed from current
/// product or coupon terms).
#[derive(Debug, Serialize)]
pub struct AdminReturnMoney {
    pub goods_subtotal_poisha: i64,
    pub discount_poisha: i64,
    pub gift_card_discount_poisha: i64,
    /// What receipt restored to the gift card, read from
    /// the card's ledger (`return_restore` rows for this
    /// sub-order) — the authoritative stored fact, not
    /// inferred as basis minus stored refund.
    pub gift_card_restored_poisha: i64,
    pub loyalty_discount_poisha: i64,
    /// The sub-order's delivery charge. Never refunded —
    /// shown so the admin can see exactly what the refund
    /// basis excludes.
    pub delivery_charge_poisha: i64,
    /// The commission snapshot (labelled a snapshot: a
    /// received return drops the sub-order out of the
    /// delivered-only earnings aggregates, it does not
    /// rewrite this figure).
    pub commission_poisha: i64,
    pub seller_payout_poisha: i64,
}

/// The order's payment row as the refund bookkeeping sees
/// it: the LATEST `paid`/`refunded` payment (the Wave 41
/// settlement's own selection). `None` for a pure COD
/// order — COD creates no payment row, and the detail
/// says so by absence rather than inventing one.
#[derive(Debug, Serialize)]
pub struct AdminReturnPayment {
    pub method: String,
    /// paid | refunded
    pub status: String,
    pub amount_poisha: i64,
    /// Accumulated recorded refunds (Wave 41 HI-52).
    pub refund_amount_poisha: i64,
    pub refunded_at: Option<DateTime<Utc>>,
}

/// The shipment linked to the return's sub-order, if one
/// was booked (shipments.sub_order_id is unique).
#[derive(Debug, Serialize)]
pub struct AdminReturnShipmentRef {
    pub id: Uuid,
    pub courier: String,
    pub manual_courier_name: Option<String>,
    pub status: String,
}

/// The admin return detail: the queue row plus everything
/// a refund decision needs that a list must not carry —
/// the FULL delivery block (the orders-detail precedent;
/// the account phone stays masked even here), the money
/// breakdown from snapshots, the payment bookkeeping, the
/// linked shipment, and the audit history. Store earnings
/// context is deliberately NOT here: a buyer refund has
/// no earnings gate, and showing a seller balance would
/// imply a coverage check that does not exist.
#[derive(Debug, Serialize)]
pub struct AdminReturnDetail {
    #[serde(flatten)]
    pub request: AdminReturnRequest,
    pub delivery_name: String,
    /// The order's delivery phone IN FULL — detail only.
    pub delivery_phone: String,
    pub delivery_district: Option<String>,
    pub order_note: Option<String>,
    /// The parent order's payment status (placed orders:
    /// pay_on_delivery | advance_pending | advance_paid |
    /// paid | refunded …).
    pub order_payment_status: String,
    pub advance_paid_poisha: i64,
    pub money: AdminReturnMoney,
    pub payment: Option<AdminReturnPayment>,
    pub shipment: Option<AdminReturnShipmentRef>,
    pub audit_entries: Vec<AdminAuditEntry>,
}

#[derive(FromRow)]
struct AdminReturnRequestRow {
    id: Uuid,
    sub_order_id: Uuid,
    order_id: Uuid,
    buyer_id: Uuid,
    buyer_phone: String,
    store_id: Uuid,
    store_slug: String,
    store_name: String,
    reason: String,
    status: String,
    refund_poisha: Option<i64>,
    refund_status: String,
    seller_note: Option<String>,
    created_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
    received_at: Option<DateTime<Utc>>,
    received_by_user_id: Option<Uuid>,
    refund_done_at: Option<DateTime<Utc>>,
    refund_done_by_user_id: Option<Uuid>,
    refund_reference: Option<String>,
}

const ADMIN_RETURN_COLUMNS: &str = "rr.id, rr.sub_order_id, rr.order_id, rr.buyer_id, \
    u.phone AS buyer_phone, rr.store_id, s.slug AS store_slug, s.name AS store_name, \
    rr.reason, rr.status, rr.refund_poisha, rr.refund_status, rr.seller_note, \
    rr.created_at, rr.decided_at, rr.received_at, rr.received_by_user_id, \
    rr.refund_done_at, rr.refund_done_by_user_id, rr.refund_reference";

const ADMIN_RETURN_FROM: &str = "FROM return_requests rr \
    JOIN stores s ON s.id = rr.store_id \
    JOIN users u ON u.id = rr.buyer_id \
    JOIN orders o ON o.id = rr.order_id";

fn admin_view(row: AdminReturnRequestRow, items: Vec<ReturnItemSummary>) -> AdminReturnRequest {
    AdminReturnRequest {
        id: row.id,
        sub_order_id: row.sub_order_id,
        order_id: row.order_id,
        buyer_id: row.buyer_id,
        buyer_phone_masked: mask_phone(&row.buyer_phone),
        store_id: row.store_id,
        store_slug: row.store_slug,
        store_name: row.store_name,
        reason: row.reason,
        status: row.status,
        refund_poisha: row.refund_poisha,
        refund_status: row.refund_status,
        seller_note: row.seller_note,
        created_at: row.created_at,
        decided_at: row.decided_at,
        received_at: row.received_at,
        received_by_user_id: row.received_by_user_id,
        refund_done_at: row.refund_done_at,
        refund_done_by_user_id: row.refund_done_by_user_id,
        refund_reference: row.refund_reference,
        items,
    }
}

/// Load one return request (admin view) by id.
async fn load_admin_return_request(
    pool: &PgPool,
    return_id: Uuid,
) -> Result<AdminReturnRequest, ApiError> {
    let row: AdminReturnRequestRow = sqlx::query_as(&format!(
        "SELECT {ADMIN_RETURN_COLUMNS} {ADMIN_RETURN_FROM} WHERE rr.id = $1"
    ))
    .bind(return_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load admin return request", e))?
    .ok_or_else(|| ApiError::not_found("return request not found"))?;
    let items = load_return_items(pool, row.sub_order_id).await?;
    Ok(admin_view(row, items))
}

/// The line items for a whole PAGE of returns in ONE
/// query, grouped per sub-order (the orders-list
/// precedent) — this is what kills the pre-remake list's
/// per-row loader loop. `ORDER BY id` keeps each return's
/// lines in their order-line order.
async fn load_return_items_set(
    pool: &PgPool,
    sub_order_ids: &[Uuid],
) -> Result<HashMap<Uuid, Vec<ReturnItemSummary>>, ApiError> {
    let rows: Vec<(Uuid, String, i32, i64)> = sqlx::query_as(
        "SELECT sub_order_id, title_snapshot, quantity, line_total_poisha \
         FROM order_items WHERE sub_order_id = ANY($1) ORDER BY id",
    )
    .bind(sub_order_ids)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("load admin return items", e))?;
    let mut items: HashMap<Uuid, Vec<ReturnItemSummary>> = HashMap::new();
    for (sub_order_id, title_snapshot, quantity, line_total_poisha) in rows {
        items.entry(sub_order_id).or_default().push(ReturnItemSummary {
            title_snapshot,
            quantity,
            line_total_poisha,
        });
    }
    Ok(items)
}

/// The filter predicates shared by the count and the page
/// query (they must never drift — the stores remake's
/// count/items lesson). Parameters, in order: status,
/// refund_status, store_id, queue, canonical phone, raw
/// search text, id prefix pattern, text pattern.
const ADMIN_RETURN_FILTERS: &str = "($1::text IS NULL OR rr.status = $1) \
    AND ($2::text IS NULL OR rr.refund_status = $2) \
    AND ($3::uuid IS NULL OR rr.store_id = $3) \
    AND ($4::text IS NULL \
          OR ($4 = 'awaiting_decision' AND rr.status IN ('requested', 'approved')) \
          OR ($4 = 'awaiting_refund' AND rr.status = 'received' \
              AND rr.refund_status = 'pending')) \
    AND ($6::text IS NULL OR u.phone = $5 OR o.delivery_phone = $5 \
          OR o.delivery_phone = $6 \
          OR rr.id::text LIKE $7 OR rr.order_id::text LIKE $7 \
          OR rr.sub_order_id::text LIKE $7 \
          OR s.name ILIKE $8 OR s.slug ILIKE $8 OR rr.reason ILIKE $8 \
          OR o.delivery_name ILIKE $8)";

fn return_order_by(sort: ReturnSort) -> &'static str {
    match sort {
        ReturnSort::Newest => "ORDER BY rr.created_at DESC, rr.id DESC",
        ReturnSort::Oldest => "ORDER BY rr.created_at ASC, rr.id ASC",
        // refund_poisha is NULL until receipt — NULLS LAST
        // is required, or un-refunded rows would outrank
        // real refunds on a money sort.
        ReturnSort::RefundDesc => "ORDER BY rr.refund_poisha DESC NULLS LAST, rr.id DESC",
        ReturnSort::RefundAsc => "ORDER BY rr.refund_poisha ASC NULLS LAST, rr.id DESC",
    }
}

#[derive(FromRow)]
struct AdminReturnSummaryRow {
    total: i64,
    st_requested: i64,
    st_approved: i64,
    st_rejected: i64,
    st_received: i64,
    rf_none: i64,
    rf_pending: i64,
    rf_done: i64,
    open_returns: i64,
    rp_count: i64,
    rp_amount: i64,
    done_amount: i64,
    age_oldest_secs: Option<i64>,
    age_over_24h: i64,
    age_over_72h: i64,
    age_unknown: i64,
}

/// The whole-queue summary in ONE filter pass over
/// `return_requests`, plus the shared stranded aggregate.
async fn admin_return_summary(pool: &PgPool) -> Result<AdminReturnSummary, ApiError> {
    let row: AdminReturnSummaryRow = sqlx::query_as(
        "SELECT COUNT(*) AS total, \
           COUNT(*) FILTER (WHERE status = 'requested') AS st_requested, \
           COUNT(*) FILTER (WHERE status = 'approved') AS st_approved, \
           COUNT(*) FILTER (WHERE status = 'rejected') AS st_rejected, \
           COUNT(*) FILTER (WHERE status = 'received') AS st_received, \
           COUNT(*) FILTER (WHERE refund_status = 'none') AS rf_none, \
           COUNT(*) FILTER (WHERE refund_status = 'pending') AS rf_pending, \
           COUNT(*) FILTER (WHERE refund_status = 'done') AS rf_done, \
           COUNT(*) FILTER (WHERE status IN ('requested', 'approved')) AS open_returns, \
           COUNT(*) FILTER (WHERE status = 'received' AND refund_status = 'pending') \
             AS rp_count, \
           COALESCE(SUM(refund_poisha) FILTER \
             (WHERE status = 'received' AND refund_status = 'pending'), 0)::bigint \
             AS rp_amount, \
           COALESCE(SUM(refund_poisha) FILTER (WHERE refund_status = 'done'), 0)::bigint \
             AS done_amount, \
           (SELECT EXTRACT(EPOCH FROM (now() - MIN(received_at)))::bigint \
              FROM return_requests \
             WHERE status = 'received' AND refund_status = 'pending' \
               AND received_at IS NOT NULL) AS age_oldest_secs, \
           COUNT(*) FILTER (WHERE status = 'received' AND refund_status = 'pending' \
             AND received_at < now() - interval '24 hours') AS age_over_24h, \
           COUNT(*) FILTER (WHERE status = 'received' AND refund_status = 'pending' \
             AND received_at < now() - interval '72 hours') AS age_over_72h, \
           COUNT(*) FILTER (WHERE status = 'received' AND refund_status = 'pending' \
             AND received_at IS NULL) AS age_unknown \
         FROM return_requests",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("summarise admin returns", e))?;
    let advance_stranded = stranded_advance_summary(pool).await?;
    Ok(AdminReturnSummary {
        total: row.total,
        by_status: AdminReturnStatusCounts {
            requested: row.st_requested,
            approved: row.st_approved,
            rejected: row.st_rejected,
            received: row.st_received,
        },
        by_refund_status: AdminReturnRefundStatusCounts {
            none: row.rf_none,
            pending: row.rf_pending,
            done: row.rf_done,
        },
        open_returns: row.open_returns,
        refunds_pending: RefundsPending {
            count: row.rp_count,
            amount_poisha: row.rp_amount,
        },
        refunds_done_amount_poisha: row.done_amount,
        pending_age: AdminReturnPendingAge {
            oldest_age_secs: row.age_oldest_secs,
            over_24h: row.age_over_24h,
            over_72h: row.age_over_72h,
            unknown_age_count: row.age_unknown,
        },
        advance_stranded,
    })
}

/// List return requests for the admin queue (admin returns
/// remake): a purpose-built masked row assembled set-wise,
/// plus the whole-queue summary.
///
/// Filters, all validated fail-closed (an unknown value is
/// a 400, never a silently empty page): `status` (the four
/// return statuses), `refund_status` (none | pending |
/// done), `store_id`, and `queue` — `awaiting_decision`
/// (the metrics open-returns population) or
/// `awaiting_refund` (the metrics refunds-pending
/// population). `q` searches with the platform's phone
/// discipline: a BD phone in any typed form (Bengali digits
/// transliterated first) matches the buyer's account phone
/// or the order's delivery phone EXACTLY — phones are never
/// substring-searched; a return / order / sub-order id
/// prefix (4+ hex/dash characters) matches by prefix; other
/// text matches the store name/slug, the return reason and
/// the delivery name, LIKE-escaped. Sorts are
/// domain-validated; with no explicit sort, the
/// `awaiting_refund` queue works oldest-first (a FIFO money
/// queue — the shipments stale-first precedent) and every
/// other view is newest-first.
#[allow(clippy::too_many_arguments)]
pub async fn list_return_requests_for_admin(
    pool: &PgPool,
    status: Option<&str>,
    refund_status: Option<&str>,
    store_id: Option<&str>,
    queue: Option<&str>,
    q: Option<&str>,
    sort: Option<&str>,
    page: Option<i64>,
    limit: Option<i64>,
) -> Result<AdminReturnList, ApiError> {
    if let Some(status) = status {
        if !matches!(status, "requested" | "approved" | "rejected" | "received") {
            return Err(ApiError::bad_request(format!(
                "status must be one of: requested, approved, rejected, received \
                 (got '{status}')"
            )));
        }
    }
    if let Some(refund_status) = refund_status {
        if !matches!(refund_status, "none" | "pending" | "done") {
            return Err(ApiError::bad_request(format!(
                "refund_status must be one of: none, pending, done \
                 (got '{refund_status}')"
            )));
        }
    }
    let store_id: Option<Uuid> = match store_id {
        Some(raw) => Some(Uuid::parse_str(raw.trim()).map_err(|_| {
            ApiError::bad_request(format!("store_id must be a store id (got '{raw}')"))
        })?),
        None => None,
    };
    if let Some(queue) = queue {
        if !matches!(queue, "awaiting_decision" | "awaiting_refund") {
            return Err(ApiError::bad_request(format!(
                "queue must be one of: awaiting_decision, awaiting_refund \
                 (got '{queue}')"
            )));
        }
    }
    let sort = match sort {
        Some(raw) => validate_return_list_sort(Some(raw)).map_err(ApiError::bad_request)?,
        None if queue == Some("awaiting_refund") => ReturnSort::Oldest,
        None => ReturnSort::Newest,
    };
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;

    let q_trim: Option<String> = q
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(bn_to_en_digits);
    let phone_exact: Option<String> = q_trim.as_deref().and_then(normalize_bd_phone);
    let id_prefix: Option<String> = q_trim.as_deref().and_then(|text| {
        let lowered = text.to_lowercase();
        if lowered.len() >= 4 && lowered.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            // Hex digits and dashes carry no LIKE wildcards,
            // so the prefix pattern needs no escaping.
            Some(format!("{lowered}%"))
        } else {
            None
        }
    });
    let text_pattern: Option<String> = q_trim.as_deref().map(search_like_pattern);

    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) {ADMIN_RETURN_FROM} WHERE {ADMIN_RETURN_FILTERS}"
    ))
    .bind(status)
    .bind(refund_status)
    .bind(store_id)
    .bind(queue)
    .bind(&phone_exact)
    .bind(&q_trim)
    .bind(&id_prefix)
    .bind(&text_pattern)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count admin return requests", e))?;

    let rows: Vec<AdminReturnRequestRow> = sqlx::query_as(&format!(
        "SELECT {ADMIN_RETURN_COLUMNS} {ADMIN_RETURN_FROM} \
         WHERE {ADMIN_RETURN_FILTERS} {} LIMIT $9 OFFSET $10",
        return_order_by(sort)
    ))
    .bind(status)
    .bind(refund_status)
    .bind(store_id)
    .bind(queue)
    .bind(&phone_exact)
    .bind(&q_trim)
    .bind(&id_prefix)
    .bind(&text_pattern)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list admin return requests", e))?;

    let sub_order_ids: Vec<Uuid> = rows.iter().map(|row| row.sub_order_id).collect();
    let items_by_sub_order = load_return_items_set(pool, &sub_order_ids).await?;
    let items = rows
        .into_iter()
        .map(|row| {
            let items = items_by_sub_order
                .get(&row.sub_order_id)
                .cloned()
                .unwrap_or_default();
            admin_view(row, items)
        })
        .collect();

    let summary = admin_return_summary(pool).await?;
    Ok(AdminReturnList {
        items,
        total,
        page,
        limit,
        summary,
    })
}

/// The admin return detail (see [`AdminReturnDetail`]).
pub async fn get_admin_return_request(
    pool: &PgPool,
    return_id: Uuid,
) -> Result<AdminReturnDetail, ApiError> {
    let request = load_admin_return_request(pool, return_id).await?;

    #[derive(FromRow)]
    struct ReturnDetailFactsRow {
        delivery_name: String,
        delivery_phone: String,
        delivery_district: Option<String>,
        order_note: Option<String>,
        order_payment_status: String,
        advance_paid_poisha: i64,
        goods_subtotal_poisha: i64,
        discount_poisha: i64,
        gift_card_discount_poisha: i64,
        loyalty_discount_poisha: i64,
        delivery_charge_poisha: i64,
        commission_poisha: i64,
        seller_payout_poisha: i64,
    }
    let facts: ReturnDetailFactsRow = sqlx::query_as(
        "SELECT o.delivery_name, o.delivery_phone, o.delivery_district, \
           o.order_note, o.payment_status AS order_payment_status, \
           o.advance_paid_poisha, so.goods_subtotal_poisha, so.discount_poisha, \
           so.gift_card_discount_poisha, so.loyalty_discount_poisha, \
           so.delivery_charge_poisha, so.commission_poisha, so.seller_payout_poisha \
         FROM orders o JOIN sub_orders so ON so.order_id = o.id \
         WHERE so.id = $1",
    )
    .bind(request.sub_order_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("load admin return detail facts", e))?;

    // The gift-card share restored at receipt, from the
    // ledger — the authoritative record of the restore.
    let gift_card_restored_poisha: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(delta_poisha), 0)::bigint FROM gift_card_ledger \
         WHERE sub_order_id = $1 AND kind = 'return_restore'",
    )
    .bind(request.sub_order_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("load gift-card restore for return detail", e))?;

    #[derive(FromRow)]
    struct ReturnPaymentRow {
        method: String,
        status: String,
        amount_poisha: i64,
        refund_amount_poisha: i64,
        refunded_at: Option<DateTime<Utc>>,
    }
    let payment: Option<ReturnPaymentRow> = sqlx::query_as(
        "SELECT method, status, amount_poisha, refund_amount_poisha, refunded_at \
         FROM payments WHERE order_id = $1 AND status IN ('paid', 'refunded') \
         ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(request.order_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load payment for return detail", e))?;

    #[derive(FromRow)]
    struct ReturnShipmentRow {
        id: Uuid,
        courier: String,
        manual_courier_name: Option<String>,
        status: String,
    }
    let shipment: Option<ReturnShipmentRow> = sqlx::query_as(
        "SELECT id, courier, manual_courier_name, status FROM shipments \
         WHERE sub_order_id = $1",
    )
    .bind(request.sub_order_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load shipment for return detail", e))?;

    let audit_entries =
        list_audit_for_target(pool, "return_request", &return_id.to_string(), 20).await?;

    Ok(AdminReturnDetail {
        delivery_name: facts.delivery_name,
        delivery_phone: facts.delivery_phone,
        delivery_district: facts.delivery_district,
        order_note: facts.order_note,
        order_payment_status: facts.order_payment_status,
        advance_paid_poisha: facts.advance_paid_poisha,
        money: AdminReturnMoney {
            goods_subtotal_poisha: facts.goods_subtotal_poisha,
            discount_poisha: facts.discount_poisha,
            gift_card_discount_poisha: facts.gift_card_discount_poisha,
            gift_card_restored_poisha,
            loyalty_discount_poisha: facts.loyalty_discount_poisha,
            delivery_charge_poisha: facts.delivery_charge_poisha,
            commission_poisha: facts.commission_poisha,
            seller_payout_poisha: facts.seller_payout_poisha,
        },
        payment: payment.map(|row| AdminReturnPayment {
            method: row.method,
            status: row.status,
            amount_poisha: row.amount_poisha,
            refund_amount_poisha: row.refund_amount_poisha,
            refunded_at: row.refunded_at,
        }),
        shipment: shipment.map(|row| AdminReturnShipmentRef {
            id: row.id,
            courier: row.courier,
            manual_courier_name: row.manual_courier_name,
            status: row.status,
        }),
        audit_entries,
        request,
    })
}

/// Record that the platform HAS refunded the buyer
/// off-platform (bKash / cash — no gateway refund API is
/// wired). Only a `pending` refund can be marked done;
/// anything else is a 409, so a refund can never be
/// recorded twice.
///
/// Admin returns remake — the payouts mark-paid canon,
/// applied to this surface's version of the same hole
/// (pre-remake, refund-done recorded NOTHING: no
/// reference, no actor, no timestamp of its own):
///
/// * A payment reference is REQUIRED whenever cash
///   actually moved (the stored refund is > 0): it is the
///   proof tying this record to a real transfer. A
///   provided reference is validated by the shared domain
///   validator BEFORE the transaction opens — an invalid
///   one is a 400 with nothing written. A zero-cash
///   completion (the whole refund was restored to a gift
///   card at receipt; no cash moves at done time) needs
///   none, and demanding one would force fabrication; a
///   reference provided anyway is stored.
/// * The row is stamped with the moment and the acting
///   admin (migration 0082), the audit detail carries the
///   reference and the exact amount, and the buyer is
///   told (`return_refund_done`) in the same transaction —
///   only when cash moved.
/// * The legality check runs BEFORE the missing-reference
///   check, under the row lock: a repeat call on a done
///   refund is a 409 whether or not it carries a
///   reference, never a 400.
pub async fn mark_refund_done(
    pool: &PgPool,
    admin_id: Uuid,
    return_id: Uuid,
    payment_reference: Option<&str>,
) -> Result<AdminReturnRequest, ApiError> {
    // A PROVIDED reference is validated up front (the
    // payouts canon): 400 before any write.
    let reference: Option<String> = match payment_reference {
        Some(raw) => Some(validate_payment_reference(raw).map_err(ApiError::bad_request)?),
        None => None,
    };

    // Wave 28: the status check, the update and the audit
    // row (`return.refund_done`) run in one transaction —
    // marking a refund done is the platform asserting money
    // moved off-platform, so it is exactly the kind of
    // claim the audit log exists to pin to an admin.
    //
    // Wave 41 (audit HI-52): the same transaction also
    // settles the refund against the PAYMENT that collected
    // the order's money (see `settle_payment_refund`
    // below). The status read takes the row lock, so two
    // admins marking the same refund done concurrently
    // cannot both pass the `pending` check and double-count
    // the payment bookkeeping.
    //
    // Admin returns remake: the settlement now runs
    // UNCONDITIONALLY with the collapsed amount (0 for a
    // fully gift-card-restored refund). The pre-remake
    // `refund > 0` gate skipped the completion count for
    // exactly the orders whose only refund was zero-cash,
    // leaving their payment `paid` forever; the count is
    // the Wave 41 rule ("every sub-order's refund recorded
    // done"), and a zero amount accumulates as zero.
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin mark refund done", e))?;
    let current: Option<(String, Uuid, Option<i64>)> = sqlx::query_as(
        "SELECT refund_status, sub_order_id, refund_poisha FROM return_requests \
         WHERE id = $1 FOR UPDATE",
    )
    .bind(return_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("load return refund status", e))?;
    let (refund_status, sub_order_id, refund_poisha) =
        current.ok_or_else(|| ApiError::not_found("return request not found"))?;
    if refund_status != "pending" {
        return Err(ApiError::conflict(format!(
            "refund is not pending (currently '{refund_status}')"
        )));
    }
    // Collapse the Option<i64> snapshot: a pending refund
    // always carries one in practice (receipt writes it),
    // and 0 is the only honest reading of its absence.
    let amount = refund_poisha.unwrap_or(0);
    if amount > 0 && reference.is_none() {
        return Err(ApiError::bad_request(
            "a payment reference is required to record a refund that moved cash",
        ));
    }

    sqlx::query(
        "UPDATE return_requests SET refund_status = 'done', refund_done_at = now(), \
         refund_done_by_user_id = $2, refund_reference = $3 WHERE id = $1",
    )
    .bind(return_id)
    .bind(admin_id)
    .bind(&reference)
    .execute(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("mark refund done", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "return.refund_done",
        "return_request",
        Some(&return_id.to_string()),
        Some(json!({
            "from": "pending",
            "to": "done",
            "refund_reference": reference,
            "refund_poisha": amount,
        })),
    )
    .await?;

    settle_payment_refund(&mut tx, sub_order_id, amount).await?;

    if amount > 0 {
        crate::notices::enqueue_return_refund_notice(&mut tx, return_id, reference.as_deref())
            .await?;
    }

    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit mark refund done", e))?;

    load_admin_return_request(pool, return_id).await
}

/// Wave 41 (security audit HI-52): fold ONE recorded return
/// refund into the payment record of the order it came from,
/// inside the refund-done transaction.
///
/// The audit's prescription has two halves. The gateway half —
/// an admin endpoint that calls the adapter's `refund()` and
/// transitions on gateway success — cannot exist honestly
/// today: every adapter's refund errors (real gateways
/// `NotConfigured`/`NotImplemented` without merchant accounts,
/// the DEV simulator and COD `Unsupported`), so such an
/// endpoint could only ever fail or pretend. The half that CAN
/// land is the audit's "until the live gateway refund exists"
/// rule, implemented here: the off-platform refund-done
/// updates both payment tables in the same transaction.
///
/// What "updates" means, precisely:
///
/// * Only an order whose money was actually collected online
///   (`orders.payment_status = 'paid'`) has anything to fold
///   into. COD orders collected cash through the courier and
///   advance-paid COD orders collected only their advance —
///   for those, the return's own refund record stays the
///   whole story, exactly as before this wave.
/// * The refund amount accumulates onto the payment's
///   `refund_amount_poisha` (migration 0037) — the exact
///   recorded figure per return, so a partial refund (one
///   sub-order of several) is visible as a partial amount on
///   a still-`paid` payment instead of forcing a false
///   all-or-nothing status.
/// * When EVERY sub-order of the order has a refund recorded
///   done (this one included — it was flipped above, in this
///   transaction), the order's refund obligation is fully
///   discharged: the payment moves `paid -> refunded` (the
///   domain transition table's refund move) with
///   `refunded_at` stamped, and `orders.payment_status`
///   follows it to `refunded`, so nothing downstream keeps
///   treating the money as collected. The accumulated
///   `refund_amount_poisha` keeps the exact taka figure —
///   which can legitimately differ from the payment amount
///   (the delivery charge is never refunded, Wave 16).
///
/// Both rows are locked (`FOR UPDATE`, order before payment —
/// the settlement path's lock order), so concurrent
/// refund-dones for different sub-orders of the same order
/// serialize instead of racing the accumulation.
async fn settle_payment_refund(
    conn: &mut sqlx::PgConnection,
    sub_order_id: Uuid,
    refund_poisha: i64,
) -> Result<(), ApiError> {
    let order: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT o.id, o.payment_status FROM orders o \
         JOIN sub_orders so ON so.order_id = o.id \
         WHERE so.id = $1 FOR UPDATE OF o",
    )
    .bind(sub_order_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("lock order for refund bookkeeping", e))?;
    let Some((order_id, order_payment_status)) = order else {
        // The return's sub-order is gone (the schema's foreign
        // keys make this unreachable in practice) — the return
        // record itself still stands; there is simply no
        // payment bookkeeping to fold into.
        return Ok(());
    };
    if order_payment_status != "paid" {
        return Ok(());
    }

    let payment: Option<(Uuid, i64)> = sqlx::query_as(
        "SELECT id, refund_amount_poisha FROM payments \
         WHERE order_id = $1 AND status = 'paid' \
         ORDER BY created_at DESC, id DESC LIMIT 1 FOR UPDATE",
    )
    .bind(order_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("lock payment for refund bookkeeping", e))?;
    let Some((payment_id, refunded_so_far)) = payment else {
        // The order says `paid` but no paid payment row exists
        // — a data inconsistency no code path produces today.
        // The return record stands; there is no payment row to
        // fold the refund into.
        return Ok(());
    };

    sqlx::query(
        "UPDATE payments SET refund_amount_poisha = $2, updated_at = now() WHERE id = $1",
    )
    .bind(payment_id)
    .bind(refunded_so_far + refund_poisha)
    .execute(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("accumulate payment refund", e))?;

    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM sub_orders WHERE order_id = $1), \
                (SELECT COUNT(DISTINCT rr.sub_order_id) FROM return_requests rr \
                 JOIN sub_orders so ON so.id = rr.sub_order_id \
                 WHERE so.order_id = $1 AND rr.refund_status = 'done')",
    )
    .bind(order_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| ApiError::internal("count refunded sub-orders", e))?;
    if counts.0 > 0 && counts.1 >= counts.0 {
        sqlx::query(
            "UPDATE payments SET status = 'refunded', refunded_at = now(), \
             updated_at = now() WHERE id = $1",
        )
        .bind(payment_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| ApiError::internal("mark payment refunded", e))?;
        sqlx::query("UPDATE orders SET payment_status = 'refunded' WHERE id = $1")
            .bind(order_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| ApiError::internal("mark order refunded", e))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Handlers (thin)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct CreateReturnRequest {
    pub reason: String,
}

#[derive(Deserialize)]
pub struct DecideReturnRequest {
    /// Optional note for the buyer (e.g. the rejection reason).
    pub note: Option<String>,
}

#[derive(Deserialize)]
pub struct ListReturnsQuery {
    pub page: Option<i64>,
    pub limit: Option<i64>,
    /// Legacy field, ignored by the buyer/seller lists
    /// (the admin list has its own query struct,
    /// `AdminListReturnsQuery`).
    pub refund_status: Option<String>,
}

pub async fn create_return_request_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    Json(input): Json<CreateReturnRequest>,
) -> Result<(StatusCode, Json<ReturnRequest>), ApiError> {
    let pool = state.require_pool()?;
    let created = create_return_request(pool, &user, id, &input.reason).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub async fn list_buyer_return_requests_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<ListReturnsQuery>,
) -> Result<Json<ReturnRequestList>, ApiError> {
    let pool = state.require_pool()?;
    Ok(Json(
        list_return_requests_for_buyer(pool, &user, query.page, query.limit).await?,
    ))
}

pub async fn list_seller_return_requests_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<ListReturnsQuery>,
) -> Result<Json<SellerReturnRequestList>, ApiError> {
    let pool = state.require_pool()?;
    Ok(Json(
        list_return_requests_for_seller(pool, &user, query.page, query.limit).await?,
    ))
}

pub async fn approve_return_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    body: Option<Json<DecideReturnRequest>>,
) -> Result<Json<SellerReturnRequest>, ApiError> {
    let pool = state.require_pool()?;
    let note = body.and_then(|Json(input)| input.note);
    Ok(Json(
        decide_return_request(pool, &user, id, "approved", note.as_deref()).await?,
    ))
}

pub async fn reject_return_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    body: Option<Json<DecideReturnRequest>>,
) -> Result<Json<SellerReturnRequest>, ApiError> {
    let pool = state.require_pool()?;
    let note = body.and_then(|Json(input)| input.note);
    Ok(Json(
        decide_return_request(pool, &user, id, "rejected", note.as_deref()).await?,
    ))
}

pub async fn received_return_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<SellerReturnRequest>, ApiError> {
    let pool = state.require_pool()?;
    Ok(Json(mark_return_received(pool, &user, id).await?))
}

/// The admin list's query (admin returns remake): the
/// buyer/seller `ListReturnsQuery` keeps its two fields;
/// the admin queue's filters live here so the shared
/// struct never grows admin-only meanings.
#[derive(Deserialize)]
pub struct AdminListReturnsQuery {
    pub page: Option<i64>,
    pub limit: Option<i64>,
    pub status: Option<String>,
    pub refund_status: Option<String>,
    /// A string, not a `Uuid`: a malformed value must
    /// reach the handler's fail-closed validation and
    /// return the JSON 400, not die in the query
    /// extractor as a plain-text rejection (the other
    /// admin lists' precedent).
    pub store_id: Option<String>,
    /// awaiting_decision | awaiting_refund
    pub queue: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
}

pub async fn list_admin_return_requests_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<AdminListReturnsQuery>,
) -> Result<Json<AdminReturnList>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(
        list_return_requests_for_admin(
            pool,
            query.status.as_deref(),
            query.refund_status.as_deref(),
            query.store_id.as_deref(),
            query.queue.as_deref(),
            query.q.as_deref(),
            query.sort.as_deref(),
            query.page,
            query.limit,
        )
        .await?,
    ))
}

pub async fn get_admin_return_request_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
) -> Result<Json<AdminReturnDetail>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(get_admin_return_request(pool, id).await?))
}

#[derive(Deserialize)]
pub struct MarkRefundDoneInput {
    /// The off-platform payment reference (bKash/Nagad
    /// transaction id, bank reference) — required when the
    /// refund moved cash; see `mark_refund_done`.
    pub payment_reference: Option<String>,
}

pub async fn refund_done_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<Uuid>,
    // The body stays OPTIONAL at the extractor level: a
    // zero-cash completion legitimately sends none. The
    // service decides whether the absence is an error.
    body: Option<Json<MarkRefundDoneInput>>,
) -> Result<Json<AdminReturnRequest>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let reference = body.and_then(|Json(input)| input.payment_reference);
    Ok(Json(
        mark_refund_done(pool, admin.id, id, reference.as_deref()).await?,
    ))
}
