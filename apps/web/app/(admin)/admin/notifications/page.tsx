"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import AdminShell from "@/components/AdminShell";
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import {
  ApiCallError,
  broadcastAdminNotification,
  getAdminNotification,
  getAdminNotifications,
  retryAdminNotification,
  viewAdminNotificationBody,
  type AdminNotification,
  type AdminNotificationDetail,
  type AdminNotificationSummary,
} from "@/lib/api";
import { formatCount, formatDhakaDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "pending", label: "অপেক্ষমাণ — Pending" },
  { value: "sending", label: "পাঠানো হচ্ছে — Sending" },
  { value: "sent", label: "পাঠানো হয়েছে — Sent" },
  { value: "failed", label: "ব্যর্থ — Failed" },
];

const RECIPIENT_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব প্রাপক — All recipients" },
  { value: "buyer", label: "ক্রেতা — Buyers" },
  { value: "seller", label: "বিক্রেতা — Sellers" },
  { value: "admin", label: "অ্যাডমিন — Admins" },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "newest", label: "সবচেয়ে নতুন — Newest" },
  { value: "oldest", label: "সবচেয়ে পুরনো — Oldest" },
  { value: "most_attempts", label: "সবচেয়ে বেশি চেষ্টা — Most attempts" },
  { value: "recently_sent", label: "সাম্প্রতিক পাঠানো — Recently sent" },
];

const AUDIENCE_OPTIONS: { value: string; label: string }[] = [
  { value: "all", label: "সব ব্যবহারকারী — All users" },
  { value: "buyers", label: "ক্রেতা — Buyers" },
  { value: "sellers", label: "স্টোর মালিক — Sellers (store owners)" },
];

/**
 * Admin notifications, remade (eighteenth surface of
 * the admin remake program). Before the remake this
 * page was a Wave 29 glance: the newest 50 rows, a
 * status-only filter, raw kind strings, and no way to
 * see a failure's story, retry it, or reach a row past
 * the first 50. The census behind the remake found
 * exactly ONE admin power over the outbox (that read)
 * and no audit family for any of it.
 *
 * What the surface does now, under the census's
 * disciplines: the list derives delivery state ONE
 * way — the stored status the worker's claim /
 * write-back / reaper passes maintain, the same
 * derivation the overview metrics use. The kind
 * filter and labels come from the domain registry
 * through the API summary, never a hand-copied list
 * (the web inbox's hand list is how the gift-card
 * kinds shipped unlabelled). The stored body — the
 * exact text the recipient saw — is behind a gated
 * read (reason required, audited before release),
 * because bodies quote amounts, payment references
 * and admin reasons; the payload is never exposed.
 * A failed row can be retried (fresh attempt budget,
 * last error preserved); any other status is refused.
 * And an admin can broadcast a platform announcement
 * — queued rows, honestly counted, never claimed as
 * delivered: without a configured SMS gateway the
 * rows will fail visibly, like every other kind.
 */
export default function AdminNotificationsPage() {
  return (
    <AdminShell>
      <NotificationsAdmin />
    </AdminShell>
  );
}

function statusTone(status: string): "brand" | "accent" | "danger" | "muted" {
  switch (status) {
    case "sent":
      return "brand";
    case "sending":
      return "accent";
    case "failed":
      return "danger";
    default:
      return "muted";
  }
}

function statusLabel(status: string): string {
  switch (status) {
    case "pending":
      return "অপেক্ষমাণ — Pending";
    case "sending":
      return "পাঠানো হচ্ছে — Sending";
    case "sent":
      return "পাঠানো হয়েছে — Sent";
    case "failed":
      return "ব্যর্থ — Failed";
    default:
      return status;
  }
}

function roleLabel(role: string): string {
  switch (role) {
    case "buyer":
      return "ক্রেতা — Buyer";
    case "seller":
      return "বিক্রেতা — Seller";
    case "admin":
      return "অ্যাডমিন — Admin";
    default:
      return role;
  }
}

type BodyDialogState = {
  id: string;
  kindLabel: string;
  body: string | null;
} | null;

type RetryDialogState = { id: string; kindLabel: string } | null;

function NotificationsAdmin() {
  const { ready, token } = useAuth();
  const searchParams = useSearchParams();
  const [items, setItems] = useState<AdminNotification[] | null>(null);
  const [summary, setSummary] = useState<AdminNotificationSummary | null>(null);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [statusFilter, setStatusFilter] = useState(
    () => searchParams.get("status") ?? ""
  );
  const [kindFilter, setKindFilter] = useState("");
  const [recipientFilter, setRecipientFilter] = useState("");
  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [sort, setSort] = useState("newest");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [detail, setDetail] = useState<AdminNotificationDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState<string | null>(null);
  const [bodyDialog, setBodyDialog] = useState<BodyDialogState>(null);
  const [bodyReason, setBodyReason] = useState("");
  const [bodyError, setBodyError] = useState<string | null>(null);
  const [retryDialog, setRetryDialog] = useState<RetryDialogState>(null);
  const [retryError, setRetryError] = useState<string | null>(null);
  const [broadcastOpen, setBroadcastOpen] = useState(false);
  const [audience, setAudience] = useState("all");
  const [broadcastText, setBroadcastText] = useState("");
  const [broadcastError, setBroadcastError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const searchTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (searchTimer.current) clearTimeout(searchTimer.current);
    searchTimer.current = setTimeout(() => {
      setDebouncedSearch(search.trim());
      setPage(1);
    }, 300);
    return () => {
      if (searchTimer.current) clearTimeout(searchTimer.current);
    };
  }, [search]);

  const reload = useCallback(async () => {
    if (!token) return;
    setError(null);
    try {
      const list = await getAdminNotifications(token, {
        status: statusFilter === "" ? undefined : statusFilter,
        kind: kindFilter === "" ? undefined : kindFilter,
        recipient: recipientFilter === "" ? undefined : recipientFilter,
        q: debouncedSearch === "" ? undefined : debouncedSearch,
        sort,
        page,
        limit: PAGE_LIMIT,
      });
      setItems(list.items);
      setSummary(list.summary);
      setTotal(list.total);
    } catch (err) {
      setError(err instanceof Error ? err.message : "লোড হয়নি — Load failed");
    }
  }, [token, statusFilter, kindFilter, recipientFilter, debouncedSearch, sort, page]);

  useEffect(() => {
    void reload();
  }, [reload]);

  async function toggleDetail(id: string) {
    if (!token) return;
    if (detail?.id === id) {
      setDetail(null);
      return;
    }
    setDetailLoading(id);
    setError(null);
    try {
      setDetail(await getAdminNotification(token, id));
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "বিস্তারিত লোড হয়নি — Detail failed"
      );
    } finally {
      setDetailLoading(null);
    }
  }

  function openBodyDialog(item: AdminNotification) {
    setBodyDialog({
      id: item.id,
      kindLabel: `${item.kind_label_bn} — ${item.kind_label_en}`,
      body: null,
    });
    setBodyReason("");
    setBodyError(null);
  }

  async function confirmBodyDialog() {
    if (!token || !bodyDialog) return;
    setBusy(true);
    setBodyError(null);
    try {
      const view = await viewAdminNotificationBody(
        token,
        bodyDialog.id,
        bodyReason
      );
      // The body is shown in this dialog only — it is
      // never put into the list, and the read is already
      // in the audit log.
      setBodyDialog({ ...bodyDialog, body: view.body });
      if (detail?.id === bodyDialog.id) {
        setDetail(await getAdminNotification(token, bodyDialog.id));
      }
    } catch (err) {
      if (err instanceof ApiCallError && err.status === 404) {
        setBodyDialog(null);
        setError(
          "বার্তাটি আর নেই — তালিকা নতুন করে লোড হয়েছে। — The notification no longer exists; the list has been reloaded."
        );
        await reload();
      } else {
        setBodyError(err instanceof Error ? err.message : "দেখা যায়নি — Failed");
      }
    } finally {
      setBusy(false);
    }
  }

  async function confirmRetry() {
    if (!token || !retryDialog) return;
    setBusy(true);
    setRetryError(null);
    try {
      await retryAdminNotification(token, retryDialog.id);
      setNotice(
        "বার্তাটি আবার সারিতে ফিরেছে — চেষ্টার সংখ্যা শূন্য থেকে শুরু হবে, আর আগের ত্রুটিটি পরের ফলাফল না আসা পর্যন্ত থেকে যাবে। — The notification is queued again with a fresh attempt budget; its last error stays until the next outcome."
      );
      setRetryDialog(null);
      setDetail(null);
      await reload();
    } catch (err) {
      if (err instanceof ApiCallError && err.status === 409) {
        // The row moved on (the worker or another admin
        // got there first): freeze and reload rather
        // than pretend.
        setRetryDialog(null);
        setError(
          "বার্তাটির অবস্থা এর মধ্যেই বদলে গেছে — তালিকা নতুন করে লোড হয়েছে। — The notification's status already changed; the list has been reloaded."
        );
        await reload();
      } else if (err instanceof ApiCallError && err.status === 404) {
        setRetryDialog(null);
        setError(
          "বার্তাটি আর নেই — তালিকা নতুন করে লোড হয়েছে। — The notification no longer exists; the list has been reloaded."
        );
        await reload();
      } else {
        setRetryError(err instanceof Error ? err.message : "পাঠানো যায়নি — Failed");
      }
    } finally {
      setBusy(false);
    }
  }

  async function confirmBroadcast() {
    if (!token) return;
    setBusy(true);
    setBroadcastError(null);
    try {
      const result = await broadcastAdminNotification(
        token,
        audience,
        broadcastText
      );
      setNotice(
        `${formatCount(result.queued)}টি বার্তা সারিতে যোগ হয়েছে — এগুলো এখন অপেক্ষমাণ; ডেলিভারি ওয়ার্কারের কাজ, আর SMS গেটওয়ে কনফিগার করা না থাকলে সারিগুলো দৃশ্যমানভাবে ব্যর্থ হবে। — ${formatCount(result.queued)} notifications queued (pending). Delivery is the worker's step; without a configured SMS gateway the rows will fail visibly.`
      );
      setBroadcastOpen(false);
      setBroadcastText("");
      setPage(1);
      await reload();
    } catch (err) {
      setBroadcastError(
        err instanceof Error ? err.message : "ঘোষণা পাঠানো যায়নি — Failed"
      );
    } finally {
      setBusy(false);
    }
  }

  if (!ready) {
    return (
      <main>
        <Skeleton />
      </main>
    );
  }
  if (!token) {
    return (
      <main>
        <p>
          নোটিফিকেশন দেখতে <Link href="/login">সাইন ইন করুন — Sign in</Link>।
        </p>
      </main>
    );
  }

  const pageCount = Math.max(1, Math.ceil(total / PAGE_LIMIT));

  function statusCount(value: string): number | null {
    if (!summary) return null;
    switch (value) {
      case "":
        return summary.total;
      case "pending":
        return summary.pending;
      case "sending":
        return summary.sending;
      case "sent":
        return summary.sent;
      case "failed":
        return summary.failed;
      default:
        return null;
    }
  }

  function audienceCount(value: string): number | null {
    if (!summary) return null;
    switch (value) {
      case "all":
        return summary.audiences.all;
      case "buyers":
        return summary.audiences.buyers;
      case "sellers":
        return summary.audiences.sellers;
      default:
        return null;
    }
  }

  return (
    <main>
      <h1>নোটিফিকেশন — Notifications</h1>
      {error && (
        <p role="alert">
          {error}{" "}
          <Button size="sm" onClick={() => void reload()}>
            আবার চেষ্টা — Retry
          </Button>
        </p>
      )}
      {notice && <p role="status">{notice}</p>}

      <p className="content-summary-chips">
        {STATUS_FILTERS.map((filter) => {
          const count = statusCount(filter.value);
          const active = statusFilter === filter.value;
          return (
            <button
              key={filter.value || "all"}
              type="button"
              className={active ? "chip chip-active" : "chip"}
              aria-pressed={active}
              onClick={() => {
                setStatusFilter(filter.value);
                setPage(1);
              }}
            >
              {filter.label}
              {count !== null ? ` · ${formatCount(count)}` : ""}
            </button>
          );
        })}
      </p>

      <p>
        <small>
          অবস্থা মানেই সংরক্ষিত ডেলিভারি অবস্থা — ওয়ার্কারের ক্লেইম,
          ফলাফল-লেখা ও রিপার যেভাবে রাখে, ঠিক সেভাবেই গোনা হয়।{" "}
          <em>last_error</em> কোনো অবস্থা নয়: অপেক্ষমাণ সারিও তার শেষ
          ব্যর্থ চেষ্টার ত্রুটি ধরে রাখে। SMS গেটওয়ে কনফিগার করা না থাকলে
          প্রতিটি সারি শেষ পর্যন্ত <em>sms_not_configured</em> ত্রুটিসহ
          ব্যর্থ হয় — সেটাই সত্য, লুকানো হয় না। (Status is the stored
          delivery state, counted exactly as the worker maintains it.
          A last error is not a state. Without a configured SMS gateway
          every row eventually fails with sms_not_configured — shown,
          not hidden.)
        </small>
      </p>

      <p>
        <label>
          খুঁজুন — Search{" "}
          <input
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="ধরন, ত্রুটি, প্রাপক বা স্টোর — kind, error, recipient or store"
          />
        </label>{" "}
        <label>
          ধরন — Kind{" "}
          <select
            value={kindFilter}
            onChange={(e) => {
              setKindFilter(e.target.value);
              setPage(1);
            }}
          >
            <option value="">সব ধরন — All kinds</option>
            {(summary?.by_kind ?? []).map((entry) => (
              <option key={entry.kind} value={entry.kind}>
                {entry.label_bn} — {entry.label_en} · {formatCount(entry.total)}
              </option>
            ))}
          </select>
        </label>{" "}
        <label>
          প্রাপক — Recipient{" "}
          <select
            value={recipientFilter}
            onChange={(e) => {
              setRecipientFilter(e.target.value);
              setPage(1);
            }}
          >
            {RECIPIENT_FILTERS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>{" "}
        <label>
          ক্রম — Sort{" "}
          <select
            value={sort}
            onChange={(e) => {
              setSort(e.target.value);
              setPage(1);
            }}
          >
            {SORT_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>{" "}
        <Button
          size="sm"
          onClick={() => {
            setBroadcastOpen(true);
            setBroadcastError(null);
          }}
        >
          ঘোষণা পাঠান — Broadcast
        </Button>
      </p>

      {items === null ? (
        <div aria-label="লোড হচ্ছে — Loading">
          <Skeleton height={28} />
          <Skeleton height={28} />
          <Skeleton height={28} />
        </div>
      ) : items.length === 0 ? (
        <EmptyState title="কিছু পাওয়া যায়নি — Nothing here">
          <p>এই ফিল্টারে কোনো নোটিফিকেশন নেই। (No notifications match this filter.)</p>
        </EmptyState>
      ) : (
        <ul className="content-list">
          {items.map((item) => {
            const isDetail = detail?.id === item.id;
            return (
              <li key={item.id}>
                <strong>
                  {item.kind_label_bn} — {item.kind_label_en}
                </strong>{" "}
                <Badge tone={statusTone(item.status)}>
                  {statusLabel(item.status)}
                </Badge>{" "}
                {item.read_at ? (
                  <Badge tone="muted">পড়া হয়েছে — Read</Badge>
                ) : (
                  <Badge tone="muted">অপঠিত — Unread</Badge>
                )}
                <br />
                <small>
                  {item.recipient_name ?? roleLabel(item.recipient_role)} ·{" "}
                  {item.phone_masked}
                  {item.store_name && ` · ${item.store_name}`}
                  {" · "}চেষ্টা — Attempts: {formatCount(item.attempts)}
                  {" · "}
                  {formatDhakaDateTime(item.created_at)}
                  {item.sent_at &&
                    ` · পাঠানো — Sent: ${formatDhakaDateTime(item.sent_at)}`}
                </small>
                {item.last_error && (
                  <>
                    <br />
                    <small>ত্রুটি — Error: {item.last_error}</small>
                  </>
                )}
                <br />
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => void toggleDetail(item.id)}
                >
                  {detailLoading === item.id
                    ? "লোড হচ্ছে…"
                    : isDetail
                      ? "বন্ধ করুন — Close"
                      : "বিস্তারিত — Detail"}
                </Button>{" "}
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => openBodyDialog(item)}
                >
                  মূল লেখা — View body
                </Button>{" "}
                {item.status === "failed" && (
                  <Button
                    size="sm"
                    onClick={() => {
                      setRetryDialog({
                        id: item.id,
                        kindLabel: `${item.kind_label_bn} — ${item.kind_label_en}`,
                      });
                      setRetryError(null);
                    }}
                  >
                    আবার পাঠান — Retry
                  </Button>
                )}
                {isDetail && detail && (
                  <div className="content-detail">
                    <h3>বিতরণ — Delivery</h3>
                    <p>
                      <small>
                        প্রাপক — Recipient:{" "}
                        {detail.recipient_name ??
                          roleLabel(detail.recipient_role)}{" "}
                        ({roleLabel(detail.recipient_role)}) ·{" "}
                        {detail.phone_masked} · ব্যবহারকারী আইডি — User id:{" "}
                        {detail.recipient_user_id}
                        {detail.store_name &&
                          ` · স্টোর — Store: ${detail.store_name}`}
                        {detail.store_id && ` (${detail.store_id})`}
                        {detail.order_id &&
                          ` · অর্ডার — Order: ${detail.order_id}`}
                        {detail.sub_order_id &&
                          ` · সাব-অর্ডার — Sub-order: ${detail.sub_order_id}`}
                      </small>
                    </p>
                    <p>
                      <small>
                        চেষ্টা — Attempts: {formatCount(detail.attempts)}
                        {detail.claimed_at &&
                          ` · ক্লেইম — Claimed: ${formatDhakaDateTime(detail.claimed_at)}`}
                        {detail.read_at &&
                          ` · পড়া — Read: ${formatDhakaDateTime(detail.read_at)}`}
                        {!detail.read_at && " · অপঠিত — Unread"}
                      </small>
                    </p>
                    {detail.stale_sending && (
                      <p>
                        <small>
                          এই পাঠানোটি আটকে আছে — ক্লেইমটি পুরনো বা অনুপস্থিত।
                          ওয়ার্কারের রিপার পরের চক্রে এটিকে ফিরিয়ে আনবে
                          (অপেক্ষমাণ বা ব্যর্থ)। (This send is stuck — its
                          claim is stale or missing. The worker&apos;s
                          reaper will recover it on the next cycle.)
                        </small>
                      </p>
                    )}
                    {detail.last_error && (
                      <p>
                        <small>
                          শেষ ত্রুটি — Last error: {detail.last_error}
                        </small>
                      </p>
                    )}
                    <h3>অডিট ইতিহাস — Audit history</h3>
                    {detail.audit_entries.length === 0 ? (
                      <p>
                        <small>
                          এই বার্তায় কোনো অ্যাডমিন কাজের রেকর্ড নেই। (No
                          admin actions recorded for this notification.)
                        </small>
                      </p>
                    ) : (
                      <ul>
                        {detail.audit_entries.map((entry) => (
                          <li key={entry.id}>
                            <small>
                              {formatDhakaDateTime(entry.created_at)} ·{" "}
                              {entry.action} · {entry.admin_phone_masked}
                              {entry.detail
                                ? ` · ${JSON.stringify(entry.detail)}`
                                : ""}
                            </small>
                          </li>
                        ))}
                      </ul>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}

      <p>
        <Button
          size="sm"
          disabled={page <= 1}
          onClick={() => setPage((value) => Math.max(1, value - 1))}
        >
          ← আগের — Previous
        </Button>{" "}
        পৃষ্ঠা {formatCount(page)} / {formatCount(pageCount)} · মোট{" "}
        {formatCount(total)}{" "}
        <Button
          size="sm"
          disabled={page >= pageCount}
          onClick={() => setPage((value) => Math.min(pageCount, value + 1))}
        >
          পরের — Next →
        </Button>
      </p>

      <Dialog
        open={bodyDialog !== null}
        onClose={() => setBodyDialog(null)}
        title="মূল লেখা — Message body"
        busy={busy}
        error={bodyError}
        onConfirm={
          bodyDialog?.body === null ? () => void confirmBodyDialog() : undefined
        }
        confirmLabel="লেখা দেখুন — Reveal body"
        confirmDisabled={bodyReason.trim().length < 4}
      >
        <p>
          <strong>{bodyDialog?.kindLabel}</strong>
        </p>
        {bodyDialog?.body === null ? (
          <>
            <p>
              <small>
                এই লেখাটিই প্রাপকের SMS ও ইনবক্সে গেছে — এতে টাকার অঙ্ক,
                পেমেন্ট রেফারেন্স বা অ্যাডমিনের কারণ থাকতে পারে। তাই কারণ
                লেখা বাধ্যতামূলক, আর এই পড়াটি অডিট লগে আগেই লেখা হয় —
                লেখা দেখানোর আগেই। (This is the exact text the recipient
                received; it can quote amounts, payment references and
                admin reasons. A reason is required, and the read is
                written to the audit log before the body is shown.)
              </small>
            </p>
            <label>
              দেখার কারণ (আবশ্যক) — Reason (required){" "}
              <textarea
                value={bodyReason}
                onChange={(e) => setBodyReason(e.target.value)}
                rows={3}
                maxLength={500}
                placeholder="কেন এই লেখাটি দেখা দরকার — why this body must be seen"
              />
            </label>
          </>
        ) : (
          <p>{bodyDialog?.body}</p>
        )}
      </Dialog>

      <Dialog
        open={retryDialog !== null}
        onClose={() => setRetryDialog(null)}
        title="আবার পাঠান — Retry notification"
        busy={busy}
        error={retryError}
        onConfirm={() => void confirmRetry()}
        confirmLabel="সারিতে ফেরান — Requeue"
      >
        <p>
          <strong>{retryDialog?.kindLabel}</strong> — এই ব্যর্থ বার্তাটি
          অপেক্ষমাণ অবস্থায় ফিরবে, চেষ্টার সংখ্যা শূন্য থেকে আবার গোনা
          হবে। আগের ত্রুটিটি মুছে যাবে না — পরের ডেলিভারি ফলাফল না আসা
          পর্যন্ত তা থেকে যাবে। SMS গেটওয়ে এখনো কনফিগার করা না থাকলে
          বার্তাটি আবার ব্যর্থই হবে। (The failed notification returns to
          pending with a fresh attempt budget; its last error is kept
          until the next outcome. If the SMS gateway is still
          unconfigured, it will fail again.)
        </p>
      </Dialog>

      <Dialog
        open={broadcastOpen}
        onClose={() => setBroadcastOpen(false)}
        title="প্ল্যাটফর্ম ঘোষণা — Platform announcement"
        busy={busy}
        error={broadcastError}
        onConfirm={() => void confirmBroadcast()}
        confirmLabel="সারিতে যোগ করুন — Queue announcement"
        confirmDisabled={broadcastText.trim() === ""}
      >
        <p>
          <small>
            ঘোষণাটি প্রতিটি প্রাপকের জন্য একটি করে সারিতে যোগ হয় —
            ইনবক্সে সঙ্গে সঙ্গে দেখা যাবে, কিন্তু SMS ডেলিভারি
            ওয়ার্কারের কাজ: সারিতে যোগ হওয়া মানেই পাঠানো নয়। SMS
            গেটওয়ে কনফিগার করা না থাকলে সারিগুলো দৃশ্যমানভাবে ব্যর্থ
            হবে। (One row is queued per recipient — visible in their
            inbox at once, but SMS delivery is the worker&apos;s step:
            queued is not sent, and without a configured gateway the
            rows will fail visibly.)
          </small>
        </p>
        <label>
          শ্রোতা — Audience{" "}
          <select
            value={audience}
            onChange={(e) => setAudience(e.target.value)}
          >
            {AUDIENCE_OPTIONS.map((option) => {
              const count = audienceCount(option.value);
              return (
                <option key={option.value} value={option.value}>
                  {option.label}
                  {count !== null ? ` · ${formatCount(count)}` : ""}
                </option>
              );
            })}
          </select>
        </label>
        <label>
          ঘোষণার লেখা — Announcement text{" "}
          <textarea
            value={broadcastText}
            onChange={(e) => setBroadcastText(e.target.value)}
            rows={4}
            maxLength={480}
            placeholder="সবাই এই লেখাটিই পাবেন — everyone receives this exact text"
          />
        </label>
        <p>
          <small>
            {formatCount(broadcastText.trim().length)} / 480
          </small>
        </p>
      </Dialog>
    </main>
  );
}
