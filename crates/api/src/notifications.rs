//! Admin notifications (Wave 29, remade by the admin
//! notifications remake): the operator's side of the
//! outbox. The remake brought the surface to the admin
//! canon — a paginated list with fail-closed filters and
//! a whole-queue summary, a detail view, a gated read of
//! the stored body, a retry for failed rows, and a
//! platform broadcast — under three disciplines the
//! census settled:
//!
//! - Delivery state is DERIVED ONE WAY: the summary
//!   counts read the stored `status` exactly as the
//!   worker's claim / write-back / reaper passes maintain
//!   it (the same derivation the overview metrics use).
//!   Nothing here re-derives a state from attempts or
//!   ages; `stale_sending` on the detail is the metrics'
//!   predicate, not a new one.
//! - The body is the RENDERED text stored at enqueue —
//!   the exact string the recipient's SMS and inbox show.
//!   It is never re-rendered from `payload` (templates
//!   evolve; a re-render could differ from what was
//!   sent), and `payload` itself is never exposed: it
//!   holds the untruncated template variables. The list
//!   carries no body at all; the detail carries none
//!   either; the body is behind a POST + reason + audit
//!   gate (`notification.view_body`), the verifications
//!   pattern, because bodies quote amounts, payment
//!   references and admin free-text reasons.
//! - Phones stay MASKED everywhere (`domain::mask_phone`):
//!   an operator diagnosing a failed delivery needs the
//!   kind, the error and the shape of the number, not the
//!   number itself. The recipient's identity (user id,
//!   name, role) joins from `users` — every row is
//!   user-linked by construction.

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue},
    Json,
};
use chrono::{DateTime, Utc};
use domain::{mask_phone, NotificationSort};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::admin::require_admin;
use crate::audit::{list_audit_for_target, record_admin_action, AdminAuditEntry};
use crate::auth::AuthUser;
use crate::{ApiError, AppState};

/// One outbox row as the admin sees it (phone masked,
/// recipient joined, kind labelled from the domain
/// registry — an unregistered kind falls back to its raw
/// value as its own label, never to a guessed label).
#[derive(Debug, Serialize)]
pub struct AdminNotification {
    pub id: Uuid,
    pub kind: String,
    pub kind_label_bn: String,
    pub kind_label_en: String,
    pub recipient_user_id: Uuid,
    pub recipient_name: Option<String>,
    /// buyer | seller | admin (the recipient's account role)
    pub recipient_role: String,
    pub phone_masked: String,
    /// The store the notice concerns, from the payload —
    /// present on most kinds, absent where the funnel had
    /// no store context (order_placed, payout_*,
    /// verification_*).
    pub store_name: Option<String>,
    /// pending | sending | sent | failed
    pub status: String,
    pub attempts: i32,
    /// The most recent delivery error. NOT a state: a
    /// pending row keeps the error of its last failed
    /// attempt (and a retried row keeps it until the next
    /// outcome overwrites it).
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub sent_at: Option<DateTime<Utc>>,
    /// The recipient's inbox read state (migration 0054);
    /// delivery never consults it.
    pub read_at: Option<DateTime<Utc>>,
}

/// How many queued notifications sit in each status, over
/// the WHOLE queue (never the filtered page).
#[derive(Debug, Serialize, FromRow)]
pub struct AdminNotificationCounts {
    pub pending: i64,
    pub sending: i64,
    pub sent: i64,
    pub failed: i64,
}

/// One registered kind with its whole-queue count: the
/// list's kind filter is fed from this, so the filter can
/// never drift from the domain registry.
#[derive(Debug, Serialize)]
pub struct AdminNotificationKindCount {
    pub kind: String,
    pub label_bn: String,
    pub label_en: String,
    pub total: i64,
}

/// Recipient counts per broadcast audience (whole
/// platform): the broadcast dialog's pre-flight numbers.
#[derive(Debug, Serialize)]
pub struct AdminNotificationAudiences {
    pub all: i64,
    pub buyers: i64,
    /// Distinct store owners — seller-hood is store
    /// ownership, not a role value.
    pub sellers: i64,
}

/// The list envelope's summary block: whole-queue counts
/// by status (the Wave 29 `counts`, renamed to the canon
/// `summary`), every registered kind with its count, and
/// the broadcast audience sizes.
#[derive(Debug, Serialize)]
pub struct AdminNotificationSummary {
    pub pending: i64,
    pub sending: i64,
    pub sent: i64,
    pub failed: i64,
    pub total: i64,
    pub by_kind: Vec<AdminNotificationKindCount>,
    pub audiences: AdminNotificationAudiences,
}

/// The admin notifications list response (canon envelope).
#[derive(Debug, Serialize)]
pub struct AdminNotificationList {
    pub items: Vec<AdminNotification>,
    pub total: i64,
    pub page: i64,
    pub limit: i64,
    pub summary: AdminNotificationSummary,
}

/// The validated admin-list filters (admin notifications
/// remake). Every filter fails closed: an unknown status,
/// kind, recipient type or sort is a 400 naming the
/// allowed set, never a silently empty page.
pub struct AdminNotificationFilters {
    pub status: Option<String>,
    pub kind: Option<String>,
    pub recipient: Option<String>,
    pub pattern: Option<String>,
    pub sort: NotificationSort,
}

fn admin_notification_filters(
    status: Option<&str>,
    kind: Option<&str>,
    recipient: Option<&str>,
    q: Option<&str>,
    sort: Option<&str>,
) -> Result<AdminNotificationFilters, ApiError> {
    let status = match status.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(value @ ("pending" | "sending" | "sent" | "failed")) => Some(value.to_string()),
        Some(_) => {
            return Err(ApiError::bad_request(
                "status must be one of: pending, sending, sent, failed",
            ))
        }
    };
    let kind = match kind.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(value) if domain::is_notification_kind(value) => Some(value.to_string()),
        Some(_) => {
            return Err(ApiError::bad_request(
                "kind must be a registered notification kind",
            ))
        }
    };
    let recipient = match recipient.map(str::trim).filter(|s| !s.is_empty()) {
        None => None,
        Some(value @ ("buyer" | "seller" | "admin")) => Some(value.to_string()),
        Some(_) => {
            return Err(ApiError::bad_request(
                "recipient must be one of: buyer, seller, admin",
            ))
        }
    };
    let pattern = q
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(domain::search_like_pattern);
    let sort = domain::validate_notification_list_sort(sort).map_err(ApiError::bad_request)?;
    Ok(AdminNotificationFilters {
        status,
        kind,
        recipient,
        pattern,
        sort,
    })
}

/// The fixed ORDER BY fragment for one sort. Every arm
/// ends in an id tiebreaker so pages never overlap or
/// skip a row between requests.
fn notification_order_by(sort: NotificationSort) -> &'static str {
    match sort {
        NotificationSort::Newest => "n.created_at DESC, n.id DESC",
        NotificationSort::Oldest => "n.created_at ASC, n.id ASC",
        NotificationSort::MostAttempts => "n.attempts DESC, n.created_at DESC, n.id DESC",
        NotificationSort::RecentlySent => "n.sent_at DESC NULLS LAST, n.id DESC",
    }
}

#[derive(FromRow)]
struct NotificationRow {
    id: Uuid,
    kind: String,
    user_id: Uuid,
    recipient_name: Option<String>,
    recipient_role: String,
    phone: String,
    store_name: Option<String>,
    status: String,
    attempts: i32,
    last_error: Option<String>,
    created_at: DateTime<Utc>,
    sent_at: Option<DateTime<Utc>>,
    read_at: Option<DateTime<Utc>>,
}

const NOTIFICATION_COLUMNS: &str = "n.id, n.kind, n.user_id, \
    u.name AS recipient_name, u.role AS recipient_role, n.phone, \
    n.payload->>'store_name' AS store_name, n.status, n.attempts, \
    n.last_error, n.created_at, n.sent_at, n.read_at";

fn notification_from_row(row: NotificationRow) -> AdminNotification {
    let (label_bn, label_en) = match domain::notification_kind_labels(&row.kind) {
        Some((bn, en)) => (bn.to_string(), en.to_string()),
        None => (row.kind.clone(), row.kind.clone()),
    };
    AdminNotification {
        id: row.id,
        kind: row.kind,
        kind_label_bn: label_bn,
        kind_label_en: label_en,
        recipient_user_id: row.user_id,
        recipient_name: row.recipient_name,
        recipient_role: row.recipient_role,
        phone_masked: mask_phone(&row.phone),
        store_name: row.store_name,
        status: row.status,
        attempts: row.attempts,
        last_error: row.last_error,
        created_at: row.created_at,
        sent_at: row.sent_at,
        read_at: row.read_at,
    }
}

/// The whole-queue summary (shared by the list; every
/// number derives from the stored rows the ONE way the
/// worker maintains them).
async fn notification_summary(pool: &PgPool) -> Result<AdminNotificationSummary, ApiError> {
    let counts: AdminNotificationCounts = sqlx::query_as(
        "SELECT \
         (COUNT(*) FILTER (WHERE status = 'pending'))::bigint AS pending, \
         (COUNT(*) FILTER (WHERE status = 'sending'))::bigint AS sending, \
         (COUNT(*) FILTER (WHERE status = 'sent'))::bigint AS sent, \
         (COUNT(*) FILTER (WHERE status = 'failed'))::bigint AS failed \
         FROM notifications",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count notifications", e))?;

    let kind_rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT kind, COUNT(*)::bigint FROM notifications GROUP BY kind",
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("count notifications by kind", e))?;
    let by_kind = domain::NOTIFICATION_KINDS
        .iter()
        .map(|(kind, bn, en)| AdminNotificationKindCount {
            kind: kind.to_string(),
            label_bn: bn.to_string(),
            label_en: en.to_string(),
            total: kind_rows
                .iter()
                .find(|(value, _)| value == kind)
                .map(|(_, total)| *total)
                .unwrap_or(0),
        })
        .collect();

    let audiences: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM users)::bigint, \
         (SELECT COUNT(*) FROM users WHERE role = 'buyer')::bigint, \
         (SELECT COUNT(DISTINCT owner_user_id) FROM stores)::bigint",
    )
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count notification audiences", e))?;

    Ok(AdminNotificationSummary {
        pending: counts.pending,
        sending: counts.sending,
        sent: counts.sent,
        failed: counts.failed,
        total: counts.pending + counts.sending + counts.sent + counts.failed,
        by_kind,
        audiences: AdminNotificationAudiences {
            all: audiences.0,
            buyers: audiences.1,
            sellers: audiences.2,
        },
    })
}

/// The admin notifications list: one page of the outbox
/// under the validated filters, plus the whole-queue
/// summary. The search pattern matches the kind, the last
/// error, the recipient's name and the payload's store /
/// order ids — never the body (bodies are gated, below).
pub async fn list_notifications(
    pool: &PgPool,
    filters: &AdminNotificationFilters,
    page: Option<i64>,
    limit: Option<i64>,
) -> Result<AdminNotificationList, ApiError> {
    let (page, limit) = crate::products::clamp_pagination(page, limit);
    let offset = (page - 1) * limit;

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications n \
         JOIN users u ON u.id = n.user_id \
         WHERE ($1::text IS NULL OR n.status = $1) \
         AND ($2::text IS NULL OR n.kind = $2) \
         AND ($3::text IS NULL OR u.role = $3) \
         AND ($4::text IS NULL OR n.kind ILIKE $4 ESCAPE '\\' \
              OR n.last_error ILIKE $4 ESCAPE '\\' \
              OR u.name ILIKE $4 ESCAPE '\\' \
              OR n.payload->>'store_name' ILIKE $4 ESCAPE '\\' \
              OR n.payload->>'order_id' ILIKE $4 ESCAPE '\\')",
    )
    .bind(filters.status.as_deref())
    .bind(filters.kind.as_deref())
    .bind(filters.recipient.as_deref())
    .bind(filters.pattern.as_deref())
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count filtered notifications", e))?;

    let rows: Vec<NotificationRow> = sqlx::query_as(&format!(
        "SELECT {NOTIFICATION_COLUMNS} FROM notifications n \
         JOIN users u ON u.id = n.user_id \
         WHERE ($1::text IS NULL OR n.status = $1) \
         AND ($2::text IS NULL OR n.kind = $2) \
         AND ($3::text IS NULL OR u.role = $3) \
         AND ($4::text IS NULL OR n.kind ILIKE $4 ESCAPE '\\' \
              OR n.last_error ILIKE $4 ESCAPE '\\' \
              OR u.name ILIKE $4 ESCAPE '\\' \
              OR n.payload->>'store_name' ILIKE $4 ESCAPE '\\' \
              OR n.payload->>'order_id' ILIKE $4 ESCAPE '\\') \
         ORDER BY {} LIMIT $5 OFFSET $6",
        notification_order_by(filters.sort)
    ))
    .bind(filters.status.as_deref())
    .bind(filters.kind.as_deref())
    .bind(filters.recipient.as_deref())
    .bind(filters.pattern.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list notifications", e))?;

    let summary = notification_summary(pool).await?;
    Ok(AdminNotificationList {
        items: rows.into_iter().map(notification_from_row).collect(),
        total,
        page,
        limit,
        summary,
    })
}

/// One notification's detail (admin notifications
/// remake): the list fields plus the delivery claim
/// state, the payload's SAFE identifiers (store / order /
/// sub-order ids — never the payload itself), and the
/// audit history recorded against this row. Still no
/// body: that read is gated (`view_notification_body`).
#[derive(Debug, Serialize)]
pub struct AdminNotificationDetail {
    #[serde(flatten)]
    pub item: AdminNotification,
    pub claimed_at: Option<DateTime<Utc>>,
    /// A `sending` row whose claim is missing or older
    /// than the reaper threshold — derived with the
    /// metrics' predicate and the notify crate's
    /// threshold constant (the worker's env override is
    /// NOT visible here; the overview carries the same
    /// caveat).
    pub stale_sending: bool,
    pub store_id: Option<String>,
    pub order_id: Option<String>,
    pub sub_order_id: Option<String>,
    pub audit_entries: Vec<AdminAuditEntry>,
}

#[derive(FromRow)]
struct NotificationDetailRow {
    #[sqlx(flatten)]
    row: NotificationRow,
    claimed_at: Option<DateTime<Utc>>,
    store_id: Option<String>,
    order_id: Option<String>,
    sub_order_id: Option<String>,
}

async fn load_admin_notification(
    pool: &PgPool,
    notification_id: Uuid,
) -> Result<Option<AdminNotificationDetail>, ApiError> {
    let row: Option<NotificationDetailRow> = sqlx::query_as(&format!(
        "SELECT {NOTIFICATION_COLUMNS}, n.claimed_at, \
         n.payload->>'store_id' AS store_id, \
         n.payload->>'order_id' AS order_id, \
         n.payload->>'sub_order_id' AS sub_order_id \
         FROM notifications n JOIN users u ON u.id = n.user_id \
         WHERE n.id = $1"
    ))
    .bind(notification_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("load notification", e))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let stale_sending = row.row.status == "sending"
        && match row.claimed_at {
            None => true,
            Some(claimed_at) => {
                claimed_at
                    < Utc::now()
                        - chrono::Duration::minutes(notify::DEFAULT_SENDING_STALE_MINUTES)
            }
        };
    let audit_entries =
        list_audit_for_target(pool, "notification", &notification_id.to_string(), 20).await?;
    Ok(Some(AdminNotificationDetail {
        item: notification_from_row(row.row),
        claimed_at: row.claimed_at,
        stale_sending,
        store_id: row.store_id,
        order_id: row.order_id,
        sub_order_id: row.sub_order_id,
        audit_entries,
    }))
}

pub async fn get_admin_notification(
    pool: &PgPool,
    notification_id: Uuid,
) -> Result<AdminNotificationDetail, ApiError> {
    load_admin_notification(pool, notification_id)
        .await?
        .ok_or_else(|| ApiError::not_found("notification not found"))
}

/// The gated body read's response: the STORED body, the
/// exact string the recipient's SMS and inbox carry.
#[derive(Debug, Serialize)]
pub struct AdminNotificationBody {
    pub id: Uuid,
    pub kind: String,
    pub body: String,
}

/// Read one notification's stored body under a stated,
/// validated reason (admin notifications remake — the
/// verifications gated-read pattern): the row is locked,
/// the `notification.view_body` audit row is written and
/// COMMITTED before the body is returned, and the audit
/// detail carries only `{reason, kind, status}` — never
/// the body, the phone or the payload.
pub async fn view_notification_body(
    pool: &PgPool,
    admin_id: Uuid,
    notification_id: Uuid,
    reason_raw: &str,
) -> Result<AdminNotificationBody, ApiError> {
    let reason = domain::validate_body_view_reason(reason_raw).map_err(ApiError::bad_request)?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin view notification body", e))?;
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT kind, status, body FROM notifications WHERE id = $1 FOR UPDATE",
    )
    .bind(notification_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("load notification for body view", e))?;
    let (kind, status, body) =
        row.ok_or_else(|| ApiError::not_found("notification not found"))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "notification.view_body",
        "notification",
        Some(&notification_id.to_string()),
        Some(json!({ "reason": reason, "kind": kind.as_str(), "status": status.as_str() })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit view notification body", e))?;
    Ok(AdminNotificationBody {
        id: notification_id,
        kind,
        body,
    })
}

/// Retry one FAILED notification (admin notifications
/// remake): the row returns to `pending` with a FRESH
/// attempt budget (attempts reset to 0 — one more try at
/// the old count would re-fail a still-broken gateway
/// instantly, and the count's diagnostic value survives
/// in the audit detail). `last_error` is PRESERVED until
/// the next delivery outcome overwrites it — clearing it
/// here would destroy the only failure diagnostic. Any
/// other status is a 409: a `sent` row must never be
/// re-queued (duplicate SMS), a `pending` row needs
/// nothing, and a `sending` row belongs to the worker /
/// reaper, not to an operator click.
pub async fn retry_notification(
    pool: &PgPool,
    admin_id: Uuid,
    notification_id: Uuid,
) -> Result<AdminNotificationDetail, ApiError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin retry notification", e))?;
    let row: Option<(String, String, i32, Option<String>)> = sqlx::query_as(
        "SELECT kind, status, attempts, last_error FROM notifications \
         WHERE id = $1 FOR UPDATE",
    )
    .bind(notification_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| ApiError::internal("load notification for retry", e))?;
    let (kind, status, attempts, last_error) =
        row.ok_or_else(|| ApiError::not_found("notification not found"))?;
    if status != "failed" {
        return Err(ApiError::conflict(format!(
            "শুধু ব্যর্থ (failed) বার্তা আবার পাঠানো যায় — এই বার্তার অবস্থা '{status}' (only a failed notification can be retried)"
        ))
        .with_details(json!({ "status": status })));
    }
    sqlx::query("UPDATE notifications SET status = 'pending', attempts = 0 WHERE id = $1")
        .bind(notification_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("requeue notification", e))?;
    record_admin_action(
        &mut *tx,
        admin_id,
        "notification.retry",
        "notification",
        Some(&notification_id.to_string()),
        Some(json!({
            "kind": kind,
            "previous_attempts": attempts,
            "previous_last_error": last_error,
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit retry notification", e))?;
    get_admin_notification(pool, notification_id).await
}

/// A broadcast's outcome: how many recipient rows were
/// QUEUED. Queued is not delivered — the rows enter the
/// outbox as `pending` and the worker's write-back is
/// the only `sent`, exactly like every other kind.
#[derive(Debug, Serialize)]
pub struct AdminBroadcastResult {
    pub kind: String,
    pub audience: String,
    pub queued: i64,
}

/// Broadcast a platform announcement (admin notifications
/// remake): the body is rendered ONCE from the validated
/// text and fanned out as one row per recipient in ONE
/// transaction (`INSERT ... SELECT` — the outbox's
/// enqueue is per-row, but a platform-scale fan-out in a
/// per-row loop would hold one transaction open for
/// thousands of round-trips; the stored rows are
/// identical in shape to any enqueued row). Audiences:
/// `all` (every user), `buyers` (role = buyer), `sellers`
/// (distinct store owners). An empty audience is a 400 —
/// a broadcast to nobody is a mistake, not a success.
/// One `notification.broadcast` audit row records the
/// audience, the exact queued count and the text.
pub async fn broadcast_notification(
    pool: &PgPool,
    admin_id: Uuid,
    audience_raw: Option<&str>,
    text_raw: Option<&str>,
) -> Result<AdminBroadcastResult, ApiError> {
    let audience = match audience_raw.map(str::trim) {
        Some(value @ ("all" | "buyers" | "sellers")) => value,
        _ => {
            return Err(ApiError::bad_request(
                "audience must be one of: all, buyers, sellers",
            ))
        }
    };
    let text = domain::validate_platform_announcement(text_raw.unwrap_or(""))
        .map_err(ApiError::bad_request)?;
    let vars = domain::NotificationVars {
        note: text.clone(),
        ..Default::default()
    };
    let body = domain::render_body(domain::NOTIFICATION_PLATFORM_ANNOUNCEMENT, &vars);
    let payload = json!({ "note": text, "audience": audience }).to_string();

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ApiError::internal("begin broadcast", e))?;
    let insert_sql = match audience {
        "buyers" => {
            "INSERT INTO notifications (user_id, phone, kind, body, payload) \
             SELECT id, phone, $1, $2, $3::jsonb FROM users WHERE role = 'buyer'"
        }
        "sellers" => {
            "INSERT INTO notifications (user_id, phone, kind, body, payload) \
             SELECT id, phone, $1, $2, $3::jsonb FROM users \
             WHERE id IN (SELECT owner_user_id FROM stores)"
        }
        _ => {
            "INSERT INTO notifications (user_id, phone, kind, body, payload) \
             SELECT id, phone, $1, $2, $3::jsonb FROM users"
        }
    };
    let result = sqlx::query(insert_sql)
        .bind(domain::NOTIFICATION_PLATFORM_ANNOUNCEMENT)
        .bind(&body)
        .bind(&payload)
        .execute(&mut *tx)
        .await
        .map_err(|e| ApiError::internal("queue broadcast", e))?;
    let queued = result.rows_affected() as i64;
    if queued == 0 {
        return Err(ApiError::bad_request(
            "এই শ্রোতাদের মধ্যে কোনো প্রাপক নেই (this audience has no recipients)",
        ));
    }
    record_admin_action(
        &mut *tx,
        admin_id,
        "notification.broadcast",
        "notification",
        None,
        Some(json!({
            "audience": audience,
            "recipients": queued,
            "text": text,
        })),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| ApiError::internal("commit broadcast", e))?;
    Ok(AdminBroadcastResult {
        kind: domain::NOTIFICATION_PLATFORM_ANNOUNCEMENT.to_string(),
        audience: audience.to_string(),
        queued,
    })
}

// ---------------------------------------------------------------------------
// Handlers (thin: guard -> call one service function -> respond)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AdminNotificationsQuery {
    pub status: Option<String>,
    pub kind: Option<String>,
    pub recipient: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,
    pub page: Option<String>,
    pub limit: Option<String>,
}

/// Parse one pagination parameter as a number in the
/// handler, so a malformed value is a JSON 400 (the
/// canon), not an extractor's plain-text rejection.
fn parse_page_param(raw: Option<&str>, name: &str) -> Result<Option<i64>, ApiError> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(value) => value
            .parse::<i64>()
            .map(Some)
            .map_err(|_| ApiError::bad_request(format!("{name} must be a number"))),
    }
}

pub async fn list_notifications_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<AdminNotificationsQuery>,
) -> Result<Json<AdminNotificationList>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let filters = admin_notification_filters(
        query.status.as_deref(),
        query.kind.as_deref(),
        query.recipient.as_deref(),
        query.q.as_deref(),
        query.sort.as_deref(),
    )?;
    let page = parse_page_param(query.page.as_deref(), "page")?;
    let limit = parse_page_param(query.limit.as_deref(), "limit")?;
    Ok(Json(list_notifications(pool, &filters, page, limit).await?))
}

pub async fn get_notification_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(notification_id): Path<Uuid>,
) -> Result<Json<AdminNotificationDetail>, ApiError> {
    require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(get_admin_notification(pool, notification_id).await?))
}

#[derive(Deserialize)]
pub struct ViewNotificationBodyInput {
    pub reason: Option<String>,
}

pub async fn view_notification_body_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(notification_id): Path<Uuid>,
    Json(input): Json<ViewNotificationBodyInput>,
) -> Result<(HeaderMap, Json<AdminNotificationBody>), ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let view = view_notification_body(
        pool,
        admin.id,
        notification_id,
        input.reason.as_deref().unwrap_or(""),
    )
    .await?;
    // The body must never be cached — by browsers, shared
    // caches, or a service worker (the global security
    // headers set no Cache-Control, so this response sets
    // its own; the verifications gated read's pattern).
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, private"),
    );
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    Ok((headers, Json(view)))
}

pub async fn retry_notification_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Path(notification_id): Path<Uuid>,
) -> Result<Json<AdminNotificationDetail>, ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    Ok(Json(
        retry_notification(pool, admin.id, notification_id).await?,
    ))
}

#[derive(Deserialize)]
pub struct BroadcastNotificationInput {
    pub audience: Option<String>,
    pub text: Option<String>,
}

pub async fn broadcast_notification_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Json(input): Json<BroadcastNotificationInput>,
) -> Result<(axum::http::StatusCode, Json<AdminBroadcastResult>), ApiError> {
    let admin = require_admin(&state, &user).await?;
    let pool = state.require_pool()?;
    let result = broadcast_notification(
        pool,
        admin.id,
        input.audience.as_deref(),
        input.text.as_deref(),
    )
    .await?;
    Ok((axum::http::StatusCode::CREATED, Json(result)))
}

// ---------------------------------------------------------------------------
// The user's own inbox (Wave 54 extension)
// ---------------------------------------------------------------------------
//
// The admin view above watches the QUEUE; this is the
// other side of the same table — the signed-in user's
// own notifications as an in-app inbox (the follow
// feature's new-product notices land here, alongside
// order and payout notices). A row is the user's copy:
// they see its rendered body in full (it was written for
// them) and mark it read; `read_at` (migration 0054) is
// their state and never touches delivery.

/// One notification in the owner's inbox: the rendered
/// body, its delivery status, and the owner's read state.
#[derive(Debug, Serialize, FromRow)]
pub struct UserNotification {
    pub id: Uuid,
    pub kind: String,
    pub body: String,
    /// pending | sending | sent | failed (delivery, not read state)
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub sent_at: Option<DateTime<Utc>>,
    pub read_at: Option<DateTime<Utc>>,
}

/// One page of the owner's inbox plus their unread total
/// (over ALL their rows, not just this page — the badge
/// number).
#[derive(Debug, Serialize)]
pub struct UserNotificationList {
    pub items: Vec<UserNotification>,
    pub total: i64,
    pub unread_count: i64,
    pub page: i64,
    pub limit: i64,
}

/// The owner's inbox, newest first. Ownership is the
/// WHERE clause: a user can only ever read their own
/// rows, so there is no per-row check to forget.
pub async fn list_user_notifications(
    pool: &PgPool,
    user: &AuthUser,
    page: Option<i64>,
    limit: Option<i64>,
) -> Result<UserNotificationList, ApiError> {
    let (page, limit) = crate::products::clamp_pagination(page, limit);
    let offset = (page - 1) * limit;
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notifications WHERE user_id = $1")
        .bind(user.user_id)
        .fetch_one(pool)
        .await
        .map_err(|e| ApiError::internal("count user notifications", e))?;
    let unread_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM notifications WHERE user_id = $1 AND read_at IS NULL",
    )
    .bind(user.user_id)
    .fetch_one(pool)
    .await
    .map_err(|e| ApiError::internal("count unread notifications", e))?;
    let items: Vec<UserNotification> = sqlx::query_as(
        "SELECT id, kind, body, status, created_at, sent_at, read_at \
         FROM notifications WHERE user_id = $1 \
         ORDER BY created_at DESC, id DESC LIMIT $2 OFFSET $3",
    )
    .bind(user.user_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| ApiError::internal("list user notifications", e))?;
    Ok(UserNotificationList {
        items,
        total,
        unread_count,
        page,
        limit,
    })
}

/// Mark ONE of the owner's notifications read. Idempotent:
/// the first read time stands (COALESCE), and marking a
/// row that is not the owner's (or does not exist) is a
/// 404 — the row is simply not in their inbox.
pub async fn mark_notification_read(
    pool: &PgPool,
    user: &AuthUser,
    notification_id: Uuid,
) -> Result<UserNotification, ApiError> {
    sqlx::query_as::<_, UserNotification>(
        "UPDATE notifications SET read_at = COALESCE(read_at, now()) \
         WHERE id = $1 AND user_id = $2 \
         RETURNING id, kind, body, status, created_at, sent_at, read_at",
    )
    .bind(notification_id)
    .bind(user.user_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ApiError::internal("mark notification read", e))?
    .ok_or_else(|| ApiError::not_found("notification not found"))
}

/// Mark every unread notification of the owner's read;
/// returns how many rows changed.
pub async fn mark_all_notifications_read(
    pool: &PgPool,
    user: &AuthUser,
) -> Result<i64, ApiError> {
    let result = sqlx::query(
        "UPDATE notifications SET read_at = now() \
         WHERE user_id = $1 AND read_at IS NULL",
    )
    .bind(user.user_id)
    .execute(pool)
    .await
    .map_err(|e| ApiError::internal("mark all notifications read", e))?;
    Ok(result.rows_affected() as i64)
}

#[derive(Deserialize)]
pub struct UserNotificationsQuery {
    pub page: Option<i64>,
    pub limit: Option<i64>,
}

pub async fn list_user_notifications_handler(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<UserNotificationsQuery>,
) -> Result<Json<UserNotificationList>, ApiError> {
    let pool = state.require_pool()?;
    Ok(Json(
        list_user_notifications(pool, &user, query.page, query.limit).await?,
    ))
}

pub async fn mark_notification_read_handler(
    State(state): State<AppState>,
    user: AuthUser,
    axum::extract::Path(notification_id): axum::extract::Path<Uuid>,
) -> Result<Json<UserNotification>, ApiError> {
    let pool = state.require_pool()?;
    Ok(Json(
        mark_notification_read(pool, &user, notification_id).await?,
    ))
}

/// The mark-all response: how many rows were newly read.
#[derive(Debug, Serialize)]
pub struct MarkAllReadResult {
    pub marked_read: i64,
}

pub async fn mark_all_notifications_read_handler(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<MarkAllReadResult>, ApiError> {
    let pool = state.require_pool()?;
    let marked_read = mark_all_notifications_read(pool, &user).await?;
    Ok(Json(MarkAllReadResult { marked_read }))
}
