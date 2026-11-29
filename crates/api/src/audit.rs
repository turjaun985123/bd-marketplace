//! Admin audit log (Wave 28): one row per consequential admin
//! action, written by the ONE writer in this module
//! ([`record_admin_action`]) inside the SAME transaction as the
//! action itself — so the log can never claim an action that
//! rolled back, and never misses one that committed.
//!
//! The action vocabulary (string literals at the call sites,
//! listed here so the vocabulary lives in exactly one place):
//!
//! - `payout.approve`, `payout.reject`, `payout.mark_paid` —
//!   target `payout`, detail `{from, to}` (plus `note` on a
//!   rejection — the reason, required since the admin
//!   payouts remake — and `payment_reference` on a
//!   mark-paid: non-secret proof-of-payment context. Account
//!   numbers and phones are NEVER written here).
//! - `store.suspend`, `store.reactivate` — target `store`,
//!   detail `{status}` (plus `note` on a suspension — the
//!   reason, required since the admin stores remake).
//! - `product.takedown` — target `product`, detail
//!   `{reason, store_id, previous_status}` (admin products
//!   remake: the reason is REQUIRED and is copied here
//!   contractually, because restore clears it from the
//!   product row — this detail is the surviving record),
//!   `product.restore` — detail `{note,
//!   previous_reason, previous_hidden_by}` (the restore
//!   note is required too, and the outgoing takedown's
//!   reason and actor are preserved alongside it).
//! - `settings.update` — target `platform_settings`, detail
//!   `{changed_keys}`: the NAMES of the settings the patch
//!   changed, never their values.
//! - `verification.approve` (detail `{tier}` plus, since the
//!   admin verifications remake, `document_present`,
//!   `no_document_override` and the `version` decided at),
//!   `verification.reject` (detail `{note}` — the reviewer note
//!   the seller themselves will read — plus `version`),
//!   `verification.view_full_nid` (detail `{reason, nid_last4,
//!   status}` — the stated reason for the reveal and the
//!   number's last four; the full number itself is NEVER a
//!   detail value) — target `store`.
//! - `qna.hide`, `qna.unhide` — target `question`, no detail.
//!   Only the ADMIN moderation endpoints are audited; a seller
//!   hiding a question on their own product is routine
//!   moderation, not a platform action.
//! - `return.refund_done` — target `return_request`,
//!   detail `{from, to, refund_reference, refund_poisha}`
//!   (admin returns remake: the reference the admin
//!   recorded for the off-platform refund — null when a
//!   zero-cash completion needed none — and the exact
//!   cash figure marked done).
//! - `shipment.refresh` — target `shipment`, detail
//!   `{from, to, raw_status, courier, sub_order_id}`
//!   (admin shipments remake): written ONLY when an
//!   admin-triggered refresh ADVANCES the shipment,
//!   inside the refresh's own transaction. Unchanged
//!   refreshes, worker polls and participant refreshes
//!   are never audited — the `refresh` event row is
//!   their record.
//! - `category.create` (detail `{slug}`), `category.update`
//!   (detail `{changed_keys}` — key NAMES only, the settings
//!   pattern; since the admin categories remake also
//!   `slug_from`/`slug_to` when the slug moved, and a
//!   no-op patch writes no row at all), `category.delete`
//!   (detail `{slug}`), `category.reorder` (detail
//!   `{count}`, no target), `category.merge` (target = the
//!   deleted source, detail `{source_slug, target_slug,
//!   products_moved, children_moved}` — the source slug
//!   joined the detail in the remake; the merge destroys
//!   the source row, so the log is its only surviving
//!   record), `category.import` (detail `{created,
//!   updated, slugs}`, no target — one row per import, the
//!   slug list naming every node it wrote) — target
//!   `category` (Wave 56; details completed by the admin
//!   categories remake).
//! - `coupon.create` — target `coupon`, detail `{code,
//!   store_id, discount_type, discount_value}` (admin
//!   coupons remake; admin creates are platform coupons,
//!   so `store_id` is null). `coupon.deactivate` — detail
//!   `{code, store_id, reason}` (the reason is REQUIRED
//!   and also stands on the coupon row until
//!   reactivation). `coupon.reactivate` — detail `{code,
//!   store_id, previous_reason, previous_deactivated_by}`
//!   (the outgoing deactivation's reason and actor,
//!   preserved here because reactivation clears them from
//!   the row — the product-restore rule).
//!   `coupon.update_terms` — detail `{code, before,
//!   after}` (full term snapshots; terms edits are gated
//!   to never-redeemed platform coupons). Only the ADMIN
//!   coupon endpoints are audited; a seller's own coupon
//!   management is routine self-management, not a
//!   platform action (the `qna.hide` rule).
//! - `gift_card.disable` — target `gift_card`, detail
//!   `{store_id, reason}` (admin gift cards remake: the
//!   reason is REQUIRED — it is also quoted in the notice
//!   to the store's owner), `gift_card.enable` — detail
//!   `{store_id, previous_reason}` (the outgoing disable's
//!   reason, preserved here because the disable state
//!   itself is a bare timestamp — the product-restore
//!   rule), `gift_card.adjust` — detail `{delta_poisha,
//!   balance_before_poisha, balance_after_poisha, note}`
//!   (the note was in the ledger row's note from Wave 60;
//!   the remake adds it here too, so the audit page tells
//!   the whole story without a second lookup). The card's
//!   code and its hash are NEVER detail values — the
//!   target id and last4-free context only.
//! - `banner.create` — target `banner`, detail `{title,
//!   position, is_active, image_source, starts_at,
//!   ends_at}` (the created row's identity snapshot),
//!   `banner.update` — detail `{changed_keys}` (the
//!   settings pattern: key NAMES only, never values),
//!   `banner.delete` — detail `{title, link_url, position,
//!   is_active, image_source, starts_at, ends_at,
//!   banner_clicks_total}` (a full snapshot: the row is
//!   gone afterwards, so this detail is the surviving
//!   record — the category-delete rule), `banner.reorder`
//!   — detail `{count}`, no target (the category-reorder
//!   shape), `banner.image_upload` — detail
//!   `{image_source, width, height}`, `banner.image_delete`
//!   — detail `{image_source}` (admin banners remake:
//!   before it, NO merch mutation wrote an audit row at
//!   all — banners are the family's first members).
//! - `collection.create` — target `collection`, detail
//!   `{slug, title, position, is_active}` (the created
//!   row's identity snapshot), `collection.update` —
//!   detail `{changed_keys}` (the settings pattern: key
//!   NAMES only, never values), `collection.delete` —
//!   detail `{slug, title, position, is_active,
//!   product_count, collection_views_total}` (a full
//!   snapshot: the row is gone afterwards, so this detail
//!   is the surviving record — the category-delete rule;
//!   the view count is snapshotted because the append-only
//!   `merch_events` rows outlive the collection but lose
//!   their title join), `collection.reorder` — detail
//!   `{count}`, no target (the category-reorder shape),
//!   `collection.set_products` — detail `{product_count,
//!   previous_product_count}` (counts only: the member ids
//!   themselves are the collection detail's business, not
//!   the log's) (admin collections remake: before it, NO
//!   collection mutation wrote an audit row at all).
//! - `flash_sale.create` — target `flash_sale`, detail
//!   `{title, is_active, starts_at, ends_at}` (the created
//!   row's identity snapshot), `flash_sale.update` —
//!   detail `{changed_keys, before, after}` (the changed
//!   key NAMES plus the full before/after field sets: a
//!   window or flag edit on a live sale is a money event
//!   — it reprices unsold units or ends the sale — so the
//!   log carries the values, the coupon-terms shape, not
//!   keys alone), `flash_sale.delete` — detail `{title,
//!   is_active, starts_at, ends_at, item_count, items}`
//!   (a full snapshot incl. each item's terms and its
//!   units sold at the sale price: the rows are gone
//!   afterwards and the sold aggregate joins them, so
//!   this detail is the ONLY surviving record of what
//!   the sale sold — the category-delete rule),
//!   `flash_sale.set_items` — detail `{item_count,
//!   previous_item_count, items}` where `items` lists
//!   ONLY the changed entries, each `{product_id,
//!   product_title, change, before, after,
//!   sold_at_sale_before}` (`change` is `added` /
//!   `removed` / `changed`; `before` / `after` are the
//!   item's `{sale_price_poisha, stock_cap}` or null on
//!   the absent side; `sold_at_sale_before` is the units
//!   the outgoing terms had sold — a reprice restarts
//!   the cap count at the new price by the aggregate's
//!   settled definition, so the old count is preserved
//!   here) (admin flash sales remake: before it, NO
//!   flash-sale mutation wrote an audit row at all — the
//!   merch family's last gap, flagged by both the
//!   banners and collections remakes).
//! - `user.set_admin`, `user.unset_admin` — target `user`,
//!   detail `{is_admin}` (admin users remake): the admin-flag
//!   toggle is the platform's most privileged write, and
//!   until this remake it was the ONLY consequential admin
//!   write with no audit row (audit finding HI-81). The
//!   detail carries the flag's new value only — never the
//!   target's phone.
//! - `content.takedown` — targets `store_post` /
//!   `store_page`, detail `{reason, store_id,
//!   previous_status, kind}` (admin content remake: the
//!   reason is REQUIRED and is copied here contractually,
//!   because restore clears it from the content row —
//!   this detail is the surviving record), `content.restore`
//!   — detail `{note, previous_reason, previous_hidden_by,
//!   kind}` (the restore note is required too, and the
//!   outgoing takedown's reason and actor are preserved
//!   alongside it). The Wave 59 status writes predate the
//!   dotted family convention and keep their original
//!   action strings — `content_post_status` (target
//!   `store_post`) and `content_page_status` (target
//!   `store_page`), both with detail `{from, to,
//!   store_id}`; they are documented here so the
//!   vocabulary still lives in exactly one place, and
//!   they are NOT renamed: the string is pinned by the
//!   Wave 59 tests and by every row already written.
//! - `media_delete` — target `product_image`, detail
//!   `{product_id, store_id, reason, forced, references,
//!   source, storage_key, external_url, content_hash,
//!   original_filename, is_primary, variant_id,
//!   size_bytes}` (admin media remake) —
//!   `product_images::delete_admin_media`. The Wave 51
//!   action predates the dotted family convention (its
//!   detail was only `{product_id}`) and keeps its
//!   legacy underscore string, the content rule: it is
//!   pinned by the Wave 51 tests and by every row
//!   already written. The remake's detail is a full
//!   snapshot — the row and its objects are gone
//!   afterwards, so the detail is the surviving record
//!   of what was removed and why.
//! - `notification.view_body` — target `notification`,
//!   detail `{reason, kind, status}` (admin notifications
//!   remake): the gated read of one row's stored body —
//!   the reason is REQUIRED and validated like the NID
//!   reveal's; the body itself, the recipient's phone
//!   and the payload are NEVER detail values.
//!   `notification.retry` — target `notification`, detail
//!   `{kind, previous_attempts, previous_last_error}` (a
//!   failed row returned to `pending` with a fresh
//!   attempt budget; the preserved `last_error` is a
//!   delivery diagnostic string — `sms_not_configured…`
//!   or the reaper's line — never a secret).
//!   `notification.broadcast` — NO target (the action
//!   creates rows, it does not act on one), detail
//!   `{audience, recipients, text}`: the text is
//!   admin-authored announcement copy recorded so the
//!   log can answer what was queued to whom.
//!
//! What is NEVER logged: secrets of any kind (passwords do not
//! exist here, but JWT secrets, gateway credentials, OTP codes
//! and full NID numbers are equally excluded) — detail payloads
//! carry identifiers and non-secret context only. The read side
//! shows the acting admin as a MASKED phone (`domain::mask_phone`),
//! matching how buyers are displayed in reviews and Q&A.

use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{DateTime, Utc};
use domain::mask_phone;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::admin::require_admin;
use crate::auth::AuthUser;
use crate::products::clamp_pagination;
use crate::{ApiError, AppState};

/// Record one admin action in the audit log. Takes any sqlx
/// executor so callers pass their TRANSACTION (`&mut *tx`) and
/// the row commits or rolls back together with the action it
/// describes — that same-transaction property is the point of
/// the log. `detail` is serialised to JSON text and cast to
/// jsonb in SQL (the workspace's sqlx build has no `json`
/// feature; the cast keeps the column a real jsonb).
pub async fn record_admin_action(
    executor: impl sqlx::Executor<'_, Database = sqlx::Postgres>,
    admin_user_id: Uuid,
    action: &str,
    target_type: &str,
    target_id: Option<&str>,
    detail: Option<serde_json::Value>,
) -> Result<(), ApiError> {
    let detail_text = detail.map(|value| value.to_string());
    sqlx::query(
        "INSERT INTO admin_audit_log (admin_user_id, action, target_type, target_id, detail) \
         VALUES ($1, $2, $3, $4, $5::jsonb)",
    )
    .bind(admin_user_id)
    .bind(action)
    .bind(target_type)
    .bind(target_id)
    .bind(detail_text)
    .execute(executor)
    .await
    .map_err(|e| ApiError::internal("record admin audit action", e))?;
    Ok(())
}

/// One audit row as stored, plus the acting admin's phone
/// (joined from `users`); the phone is masked before the row
/// leaves this module.
#[derive(FromRow)]
struct AuditRow {
    id: Uuid,
    admin_user_id: Uuid,
    admin_phone: String,
    action: String,
    target_type: String,
    target_id: Option<String>,
    detail: Option<String>,
    created_at: DateTime<Utc>,
}

/// One audit entry as the admin UI sees it: the acting admin
/// identified by masked phone only.
#[derive(Debug, Serialize)]
pub struct AdminAuditEntry {
    pub id: Uuid,
    pub admin_user_id: Uuid,
    pub admin_phone_masked: String,
    pub action: String,
    pub target_type: String,
    pub target_id: Option<String>,
    pub detail: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
}

/// A page of audit entries plus the total count.
#[derive(Debug, Serialize)]
pub struct AdminAuditList {
    pub items: Vec<AdminAuditEntry>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
}

/// Read the audit log, newest first, optionally filtered to
/// one action. The detail column comes back as text and is
/// parsed here (see [`record_admin_action`] for why).
pub async fn list_audit_log(
    pool: &PgPool,
    action: Option<&str>,
    page: Option<i64>,
    limit: Option<i64>,
) -> Result<AdminAuditList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;
    let action = action.map(str::trim).filter(|s| !s.is_empty());

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM admin_audit_log \
         WHERE ($1::text IS NULL OR action = $1)",
    )
    .bind(action)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count admin audit log", e))?;

    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT a.id, a.admin_user_id, u.phone AS admin_phone, a.action, \
         a.target_type, a.target_id, a.detail::text AS detail, a.created_at \
         FROM admin_audit_log a \
         JOIN users u ON u.id = a.admin_user_id \
         WHERE ($1::text IS NULL OR a.action = $1) \
         ORDER BY a.created_at DESC, a.id DESC LIMIT $2 OFFSET $3",
    )
    .bind(action)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list admin audit log", e))?;

    let items = rows
        .into_iter()
        .map(|row| AdminAuditEntry {
            id: row.id,
            admin_user_id: row.admin_user_id,
            admin_phone_masked: mask_phone(&row.admin_phone),
            action: row.action,
            target_type: row.target_type,
            target_id: row.target_id,
            detail: row
                .detail
                .and_then(|text| serde_json::from_str(&text).ok()),
            created_at: row.created_at,
        })
        .collect();

    Ok(AdminAuditList {
        items,
        total,
        page,
        limit,
    })
}

/// The audit history of ONE target (admin payouts remake:
/// the payout detail shows every recorded decision on that
/// payout). Newest first, at most `limit` entries. The
/// masking and detail parsing are the shared read path's —
/// this reader exists so no other module re-implements them.
pub async fn list_audit_for_target(
    pool: &PgPool,
    target_type: &str,
    target_id: &str,
    limit: i64,
) -> Result<Vec<AdminAuditEntry>, ApiError> {
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT a.id, a.admin_user_id, u.phone AS admin_phone, a.action, \
         a.target_type, a.target_id, a.detail::text AS detail, a.created_at \
         FROM admin_audit_log a \
         JOIN users u ON u.id = a.admin_user_id \
         WHERE a.target_type = $1 AND a.target_id = $2 \
         ORDER BY a.created_at DESC, a.id DESC LIMIT $3",
    )
    .bind(target_type)
    .bind(target_id)
    .bind(limit)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list admin audit log for target", e))?;

    Ok(rows
        .into_iter()
        .map(|row| AdminAuditEntry {
            id: row.id,
            admin_user_id: row.admin_user_id,
            admin_phone_masked: mask_phone(&row.admin_phone),
            action: row.action,
            target_type: row.target_type,
            target_id: row.target_id,
            detail: row
                .detail
                .and_then(|text| serde_json::from_str(&text).ok()),
            created_at: row.created_at,
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Handlers (thin: guard -> call one service function -> respond)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AdminAuditQuery {
    pub page: Option<i64>,
    /// Page size; `per_page` is accepted as an alias of the
    /// codebase-wide `limit` parameter.
    pub limit: Option<i64>,
    pub per_page: Option<i64>,
    pub action: Option<String>,
}

pub async fn list_audit_log_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<AdminAuditQuery>,
) -> Result<Json<AdminAuditList>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let limit = query.per_page.or(query.limit);
    Ok(Json(
        list_audit_log(pool, query.action.as_deref(), query.page, limit).await?,
    ))
}
