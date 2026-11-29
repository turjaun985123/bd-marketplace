//! Admin audit log (Wave 28): one row per consequential admin
//! action, written by the ONE writer in this module
//! ([`record_admin_action`]) inside the SAME transaction as the
//! action itself — so the log can never claim an action that
//! rolled back, and never misses one that committed.
//!
//! The action vocabulary (string literals at the call sites,
//! listed here so the vocabulary lives in exactly one place).
//! Since the admin audit remake the CANONICAL registry is
//! `domain::AUDIT_ACTIONS` — every string below appears
//! there with its family and bilingual labels, the admin
//! audit page's filters are fed from it through the API,
//! and a domain unit test pins the registry against the
//! full census list. This prose remains the per-action
//! detail documentation; the registry is the vocabulary.
//!
//! - `payout.approve`, `payout.reject`, `payout.mark_paid` —
//!   target `payout`, detail `{from, to}` (plus `note` on a
//!   rejection — the reason, required since the admin
//!   payouts remake — and `payment_reference` on a
//!   mark-paid: non-secret proof-of-payment context. Account
//!   numbers and phones are NEVER written here).
//!   `payout.transition` is the transition match's
//!   defensive fallback arm: no current caller can reach
//!   it (the domain transition gate admits only the three
//!   targets above), but it is registered in
//!   `domain::AUDIT_ACTIONS` so that if a future payout
//!   status ever lands there, its rows are documented
//!   and filterable instead of orphaned.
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
//!   `{changed_keys, changes}`: the names of the settings
//!   the patch ACTUALLY changed (a provided-but-unchanged
//!   field is not a change, admin settings remake) plus,
//!   per key, the old and new EFFECTIVE values
//!   (`{key: {from, to}}`). Settings values are platform
//!   policy numbers, not secrets; the upsert storage keeps
//!   no history, so this row is the only record of what a
//!   money lever was and became.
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
//!
//! The audit-LOG read side (`list_audit_log` only — the
//! per-target histories keep their owning surfaces' own
//! display rules) additionally MASKS detail values the
//! writers could not keep clean (admin audit remake):
//! a broadcast's `text` and a retry's
//! `previous_last_error` are replaced whole (the first
//! is a notification body — the gated-read rule — and
//! the second is uncontrolled gateway text); digit runs
//! of 7+ inside the free-text `note` / `reason` /
//! `previous_reason` fields and inside
//! `payment_reference` / `refund_reference` are masked
//! (those validators carry no digit-run guard, so a
//! pasted wallet or phone number must not republish
//! through this viewer); a media row's `storage_key`
//! collapses to its final segment and an `external_url`
//! loses its query string (a pasted signed URL must not
//! leak its signature). Masking is read-side only — the
//! stored rows are never rewritten.

use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{DateTime, NaiveDate, Utc};
use domain::{mask_phone, AuditSort};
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
/// leaves this module. The phone is an `Option` because the
/// audit-log list LEFT JOINs (see [`list_audit_log`]): a row
/// whose admin user is somehow gone must still list — the
/// log is the record, and a missing actor row must not make
/// history invisible.
#[derive(FromRow)]
struct AuditRow {
    id: Uuid,
    admin_user_id: Uuid,
    admin_phone: Option<String>,
    action: String,
    target_type: String,
    target_id: Option<String>,
    detail: Option<String>,
    created_at: DateTime<Utc>,
}

/// One audit entry as the admin UI sees it: the acting admin
/// identified by masked phone only, the action labelled from
/// the registry (`domain::AUDIT_ACTIONS`) with its family.
/// An unregistered (future) action falls back to its raw
/// value as both labels — never to a guess.
#[derive(Debug, Serialize)]
pub struct AdminAuditEntry {
    pub id: Uuid,
    pub admin_user_id: Uuid,
    pub admin_phone_masked: String,
    pub action: String,
    pub family: String,
    pub action_label_bn: String,
    pub action_label_en: String,
    pub target_type: String,
    pub target_id: Option<String>,
    pub detail: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
}

/// Whole-log counts for one family (admin audit remake):
/// the audit page's family filter chips.
#[derive(Debug, Serialize)]
pub struct AdminAuditFamilyCount {
    pub family: String,
    pub label_bn: String,
    pub label_en: String,
    pub total: i64,
}

/// Whole-log counts for one registered action (admin
/// audit remake): the audit page's action filter is fed
/// from this list — it comes from the domain registry
/// through the API, so the filter can never drift from
/// the vocabulary the writers use.
#[derive(Debug, Serialize)]
pub struct AdminAuditActionCount {
    pub action: String,
    pub family: String,
    pub label_bn: String,
    pub label_en: String,
    pub legacy: bool,
    pub total: i64,
}

/// Whole-log counts for one target type (admin audit
/// remake): feeds the audit page's target-type filter.
#[derive(Debug, Serialize)]
pub struct AdminAuditTargetTypeCount {
    pub target_type: String,
    pub total: i64,
}

/// The audit list envelope's summary block: counts over
/// the WHOLE log (never the filtered page), derived one
/// way — a single GROUP BY action / target_type read,
/// with the per-action and per-family lists driven by
/// the registry (zero-filled), so a registered action
/// with no rows still appears in the filter.
#[derive(Debug, Serialize)]
pub struct AdminAuditSummary {
    pub total: i64,
    pub by_family: Vec<AdminAuditFamilyCount>,
    pub by_action: Vec<AdminAuditActionCount>,
    pub by_target_type: Vec<AdminAuditTargetTypeCount>,
}

/// A page of audit entries plus the total count and the
/// whole-log summary.
#[derive(Debug, Serialize)]
pub struct AdminAuditList {
    pub items: Vec<AdminAuditEntry>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
    pub summary: AdminAuditSummary,
}

/// Map one stored row to its API entry. `mask_detail`
/// applies the audit-log viewer's read-side masking
/// (see the module doc): only the audit-log list passes
/// `true`; the per-target histories embedded in other
/// surfaces' detail views pass `false`, because those
/// surfaces already made their own display decisions
/// for the same data (the payout detail shows the
/// reference the admin recorded; the media detail
/// shows the storage key).
fn entry_from_row(row: AuditRow, mask_detail: bool) -> AdminAuditEntry {
    let (family, label_bn, label_en) = match domain::audit_action_info(&row.action) {
        Some(info) => (
            info.family.to_string(),
            info.label_bn.to_string(),
            info.label_en.to_string(),
        ),
        None => (
            domain::audit_action_family(&row.action),
            row.action.clone(),
            row.action.clone(),
        ),
    };
    let detail = row
        .detail
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .map(|value| {
            if mask_detail {
                mask_audit_detail(value)
            } else {
                value
            }
        });
    AdminAuditEntry {
        id: row.id,
        admin_user_id: row.admin_user_id,
        admin_phone_masked: row
            .admin_phone
            .as_deref()
            .map(mask_phone)
            .unwrap_or_else(|| "—".to_string()),
        action: row.action,
        family,
        action_label_bn: label_bn,
        action_label_en: label_en,
        target_type: row.target_type,
        target_id: row.target_id,
        detail,
        created_at: row.created_at,
    }
}

/// The marker a fully-masked detail value is replaced
/// with on the audit-log read side.
const AUDIT_DETAIL_MASKED: &str = "[masked]";

/// Mask digit runs of 7 or more (Latin or Bengali
/// digits) inside a free-text detail value, keeping
/// the first and last three digits — the
/// `domain::mask_phone` reveal shape. A wallet or
/// phone number pasted into a note, reason or
/// payment reference must not republish through the
/// audit viewer; shorter runs (amounts, counts, short
/// references) pass through untouched.
fn mask_digit_runs(text: &str) -> String {
    fn is_digit(c: char) -> bool {
        c.is_ascii_digit() || ('\u{09E6}'..='\u{09EF}').contains(&c)
    }
    let mut out = String::with_capacity(text.len());
    let mut run: Vec<char> = Vec::new();
    let flush = |run: &Vec<char>, out: &mut String| {
        if run.len() >= 7 {
            out.extend(run.iter().take(3));
            out.push_str("****");
            out.extend(run.iter().skip(run.len() - 3));
        } else {
            out.extend(run.iter());
        }
    };
    for c in text.chars() {
        if is_digit(c) {
            run.push(c);
        } else {
            flush(&run, &mut out);
            run.clear();
            out.push(c);
        }
    }
    flush(&run, &mut out);
    out
}

/// Mask one detail value under its key, recursively.
/// The key rules (admin audit remake, from the
/// surface-21 sensitivity census):
///
/// - `text` (a broadcast's announcement body) and
///   `previous_last_error` (uncontrolled gateway
///   text) are replaced whole — a notification body
///   is gated content everywhere else on the
///   platform, and this viewer does not ungate it.
/// - `note`, `reason`, `previous_reason`,
///   `payment_reference` and `refund_reference`
///   carry digit-run masking: their validators have
///   no digit-run guard, so a pasted number is
///   masked here instead.
/// - `storage_key` collapses to its final segment
///   and `external_url` loses its query/fragment —
///   a pasted signed URL must not leak its
///   signature, and the raw object path is the
///   media surface's to show, not this viewer's.
///
/// Everything else renders as stored.
fn mask_audit_detail_value(key: &str, value: serde_json::Value) -> serde_json::Value {
    match (key, value) {
        ("text" | "previous_last_error", serde_json::Value::String(_)) => {
            serde_json::Value::String(AUDIT_DETAIL_MASKED.to_string())
        }
        (
            "note" | "reason" | "previous_reason" | "payment_reference" | "refund_reference",
            serde_json::Value::String(text),
        ) => serde_json::Value::String(mask_digit_runs(&text)),
        ("storage_key", serde_json::Value::String(key_text)) => {
            let tail = key_text.rsplit('/').next().unwrap_or(&key_text);
            serde_json::Value::String(format!("…/{tail}"))
        }
        ("external_url", serde_json::Value::String(url)) => {
            let end = url.find(['?', '#']).unwrap_or(url.len());
            serde_json::Value::String(url[..end].to_string())
        }
        (_, serde_json::Value::Object(map)) => serde_json::Value::Object(
            map.into_iter()
                .map(|(k, v)| {
                    let masked = mask_audit_detail_value(&k, v);
                    (k, masked)
                })
                .collect(),
        ),
        (_, serde_json::Value::Array(items)) => serde_json::Value::Array(
            items
                .into_iter()
                .map(|item| match item {
                    serde_json::Value::Object(_) => mask_audit_detail_value("", item),
                    other => other,
                })
                .collect(),
        ),
        (_, other) => other,
    }
}

/// Apply the audit-log viewer's read-side masking to
/// one row's parsed detail.
fn mask_audit_detail(detail: serde_json::Value) -> serde_json::Value {
    mask_audit_detail_value("", detail)
}

/// The target types an audit row can name (admin
/// audit remake): every `target_type` literal the
/// writers pass. The list filter validates against
/// this set — a typo'd target type is a 400, never a
/// silent empty page.
const AUDIT_TARGET_TYPES: &[&str] = &[
    "payout",
    "store",
    "product",
    "platform_settings",
    "question",
    "return_request",
    "shipment",
    "category",
    "coupon",
    "gift_card",
    "banner",
    "collection",
    "flash_sale",
    "user",
    "store_post",
    "store_page",
    "product_image",
    "notification",
];

/// The validated admin audit-log filters (admin audit
/// remake). Every filter fails closed: an unregistered
/// action or family, an unknown target type, a
/// malformed admin id or a malformed date is a 400
/// naming the allowed set, never a silently empty
/// page. Free-form identifiers (`target_id`) are NOT
/// validated — an unknown id is an honest empty list,
/// the media store-filter rule.
pub struct AdminAuditFilters {
    pub action: Option<String>,
    pub family_actions: Option<Vec<String>>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub admin_id: Option<Uuid>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub sort: AuditSort,
}

fn admin_audit_filters(query: &AdminAuditQuery) -> Result<AdminAuditFilters, ApiError> {
    let action = match query.action.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(value) if domain::is_audit_action(value) => Some(value.to_string()),
        Some(_) => {
            return Err(ApiError::bad_request(
                "action must be a registered audit action",
            ))
        }
    };
    let family_actions = match query.family.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(family) if domain::is_audit_action_family(family) => Some(
            domain::AUDIT_ACTIONS
                .iter()
                .filter(|entry| entry.family == family)
                .map(|entry| entry.value.to_string())
                .collect::<Vec<String>>(),
        ),
        Some(_) => {
            return Err(ApiError::bad_request(
                "family must be a registered audit action family",
            ))
        }
    };
    let target_type = match query
        .target_type
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(value) if AUDIT_TARGET_TYPES.contains(&value) => Some(value.to_string()),
        Some(_) => {
            return Err(ApiError::bad_request(format!(
                "target_type must be one of: {}",
                AUDIT_TARGET_TYPES.join(", ")
            )))
        }
    };
    let target_id = query
        .target_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let admin_id = match query
        .admin_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        None => None,
        Some(value) => Some(Uuid::parse_str(value).map_err(|_| {
            ApiError::bad_request("admin_id must be a user id (uuid)")
        })?),
    };
    let from = parse_audit_date(query.from.as_deref(), "from")?;
    let to = parse_audit_date(query.to.as_deref(), "to")?;
    if let (Some(from), Some(to)) = (from, to) {
        if from > to {
            return Err(ApiError::bad_request("from must not be after to"));
        }
    }
    let sort = domain::validate_audit_list_sort(query.sort.as_deref())
        .map_err(ApiError::bad_request)?;
    Ok(AdminAuditFilters {
        action,
        family_actions,
        target_type,
        target_id,
        admin_id,
        from,
        to,
        sort,
    })
}

/// Parse one `YYYY-MM-DD` date filter in the handler:
/// absent or blank is `None`; a malformed value is a
/// JSON 400, never an extractor rejection. Dates are
/// Asia/Dhaka calendar days (see the WHERE fragment):
/// `from` is that Dhaka day's start, `to` is
/// inclusive — the predicate runs to the start of
/// the NEXT Dhaka day.
fn parse_audit_date(raw: Option<&str>, name: &str) -> Result<Option<NaiveDate>, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(value) => NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .map(Some)
            .map_err(|_| ApiError::bad_request(format!("{name} must be a YYYY-MM-DD date"))),
    }
}

/// The fixed ORDER BY fragment for one sort. Every
/// arm ends in an id tiebreaker so pages never
/// overlap or skip a row between requests.
fn audit_order_by(sort: AuditSort) -> &'static str {
    match sort {
        AuditSort::Newest => "a.created_at DESC, a.id DESC",
        AuditSort::Oldest => "a.created_at ASC, a.id ASC",
    }
}

/// The filter predicate shared by the count and page
/// queries — identical by construction, so `total`
/// always counts exactly the set the pages walk.
/// `$1` action, `$2` family action set, `$3` target
/// type, `$4` target id, `$5` acting admin, `$6`
/// from-date, `$7` to-date (Dhaka calendar days,
/// half-open).
const AUDIT_FILTER_WHERE: &str = "($1::text IS NULL OR a.action = $1) \
    AND ($2::text[] IS NULL OR a.action = ANY($2)) \
    AND ($3::text IS NULL OR a.target_type = $3) \
    AND ($4::text IS NULL OR a.target_id = $4) \
    AND ($5::uuid IS NULL OR a.admin_user_id = $5) \
    AND ($6::date IS NULL OR a.created_at >= ($6::date AT TIME ZONE 'Asia/Dhaka')) \
    AND ($7::date IS NULL OR a.created_at < (($7::date + 1) AT TIME ZONE 'Asia/Dhaka'))";

/// The whole-log summary: one GROUP BY read for
/// actions and one for target types, assembled
/// against the registry (zero-filled, registry
/// order). Unregistered actions present in the log
/// count toward `total` but appear in neither list —
/// the notifications by-kind rule — so a registry
/// drift is visible as `total` exceeding the sum of
/// `by_action`.
async fn audit_summary(pool: &PgPool) -> Result<AdminAuditSummary, ApiError> {
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM admin_audit_log")
        .fetch_one(pool)
        .await
        .map_err(|e| ApiError::internal("count admin audit log for summary", e))?;

    let action_rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT action, COUNT(*) FROM admin_audit_log GROUP BY action",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("count admin audit log by action", e))?;
    let count_of = |action: &str| -> i64 {
        action_rows
            .iter()
            .find(|(name, _)| name == action)
            .map(|(_, count)| *count)
            .unwrap_or(0)
    };

    let by_action: Vec<AdminAuditActionCount> = domain::AUDIT_ACTIONS
        .iter()
        .map(|info| AdminAuditActionCount {
            action: info.value.to_string(),
            family: info.family.to_string(),
            label_bn: info.label_bn.to_string(),
            label_en: info.label_en.to_string(),
            legacy: info.legacy,
            total: count_of(info.value),
        })
        .collect();
    let by_family: Vec<AdminAuditFamilyCount> = domain::AUDIT_ACTION_FAMILIES
        .iter()
        .map(|(family, label_bn, label_en)| AdminAuditFamilyCount {
            family: family.to_string(),
            label_bn: label_bn.to_string(),
            label_en: label_en.to_string(),
            total: by_action
                .iter()
                .filter(|entry| entry.family == *family)
                .map(|entry| entry.total)
                .sum(),
        })
        .collect();

    let target_rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT target_type, COUNT(*) FROM admin_audit_log \
         GROUP BY target_type ORDER BY COUNT(*) DESC, target_type ASC",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("count admin audit log by target type", e))?;
    let by_target_type = target_rows
        .into_iter()
        .map(|(target_type, total)| AdminAuditTargetTypeCount { target_type, total })
        .collect();

    Ok(AdminAuditSummary {
        total,
        by_family,
        by_action,
        by_target_type,
    })
}

/// Read the audit log, newest first (or oldest first
/// under `sort=oldest`), filtered by the validated
/// filters. The detail column comes back as text and
/// is parsed here (see [`record_admin_action`] for
/// why), then masked for this viewer (see the module
/// doc). The users join is a LEFT JOIN and the count
/// carries no join at all: both now describe the same
/// row set, so `total` can never promise rows the
/// pages cannot show.
pub async fn list_audit_log(
    pool: &PgPool,
    filters: &AdminAuditFilters,
    page: Option<i64>,
    limit: Option<i64>,
) -> Result<AdminAuditList, ApiError> {
    let (page, limit) = clamp_pagination(page, limit);
    let offset = (page - 1) * limit;

    let total: i64 = sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM admin_audit_log a WHERE {AUDIT_FILTER_WHERE}"
    ))
    .bind(filters.action.clone())
    .bind(filters.family_actions.clone())
    .bind(filters.target_type.clone())
    .bind(filters.target_id.clone())
    .bind(filters.admin_id)
    .bind(filters.from)
    .bind(filters.to)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count admin audit log", e))?;

    let rows: Vec<AuditRow> = sqlx::query_as(&format!(
        "SELECT a.id, a.admin_user_id, u.phone AS admin_phone, a.action, \
         a.target_type, a.target_id, a.detail::text AS detail, a.created_at \
         FROM admin_audit_log a \
         LEFT JOIN users u ON u.id = a.admin_user_id \
         WHERE {AUDIT_FILTER_WHERE} \
         ORDER BY {} LIMIT $8 OFFSET $9",
        audit_order_by(filters.sort)
    ))
    .bind(filters.action.clone())
    .bind(filters.family_actions.clone())
    .bind(filters.target_type.clone())
    .bind(filters.target_id.clone())
    .bind(filters.admin_id)
    .bind(filters.from)
    .bind(filters.to)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list admin audit log", e))?;

    let summary = audit_summary(pool).await?;

    Ok(AdminAuditList {
        items: rows
            .into_iter()
            .map(|row| entry_from_row(row, true))
            .collect(),
        total,
        page,
        limit,
        summary,
    })
}

/// The audit history of ONE target (admin payouts remake:
/// the payout detail shows every recorded decision on that
/// payout). Newest first, at most `limit` entries (clamped
/// to the shared 1..=100 page bound). The masking and
/// detail parsing are the shared read path's — this reader
/// exists so no other module re-implements them. Entries
/// here are NOT detail-masked: each embedding surface
/// shows this history under its own display rules.
pub async fn list_audit_for_target(
    pool: &PgPool,
    target_type: &str,
    target_id: &str,
    limit: i64,
) -> Result<Vec<AdminAuditEntry>, ApiError> {
    let limit = limit.clamp(1, 100);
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
        .map(|row| entry_from_row(row, false))
        .collect())
}

// ---------------------------------------------------------------------------
// Handlers (thin: guard -> call one service function -> respond)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AdminAuditQuery {
    /// Every value arrives as a string and is parsed
    /// in the handler, so a malformed page/limit is
    /// the standard JSON 400, never a plain-text
    /// extractor rejection (the notifications canon).
    pub page: Option<String>,
    /// Page size; `per_page` is accepted as an alias of
    /// the codebase-wide `limit` parameter and wins
    /// when both are sent (the pre-remake precedence).
    pub limit: Option<String>,
    pub per_page: Option<String>,
    pub action: Option<String>,
    pub family: Option<String>,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub admin_id: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub sort: Option<String>,
}

/// Parse one pagination parameter as a number in the
/// handler, so a malformed value is a JSON 400 (the
/// canon), not an extractor's plain-text rejection.
fn parse_audit_page_param(raw: Option<&str>, name: &str) -> Result<Option<i64>, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(value) => value
            .parse::<i64>()
            .map(Some)
            .map_err(|_| ApiError::bad_request(format!("{name} must be a number"))),
    }
}

pub async fn list_audit_log_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<AdminAuditQuery>,
) -> Result<Json<AdminAuditList>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let filters = admin_audit_filters(&query)?;
    let page = parse_audit_page_param(query.page.as_deref(), "page")?;
    let per_page = parse_audit_page_param(query.per_page.as_deref(), "per_page")?;
    let limit = parse_audit_page_param(query.limit.as_deref(), "limit")?;
    let limit = per_page.or(limit);
    Ok(Json(list_audit_log(pool, &filters, page, limit).await?))
}
