"use client";

import {
  Suspense,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import AdminShell from "@/components/AdminShell";
import PriceTag from "@/components/PriceTag";
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import {
  ApiCallError,
  getAdminReturnRequest,
  listAdminReturnRequests,
  listAdminStores,
  listStrandedAdvances,
  markRefundDone,
  refundStatusLabel,
  returnStatusLabel,
  type AdminReturnDetail,
  type AdminReturnList,
  type AdminReturnRequest,
  type AdminReturnSummary,
  type AdminStrandedAdvanceList,
  type AdminStore,
} from "@/lib/api";
import {
  formatAgeSeconds,
  formatCount,
  formatDhakaDateTime,
} from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব অবস্থা — All statuses" },
  { value: "requested", label: "আবেদন — Requested" },
  { value: "approved", label: "অনুমোদিত — Approved" },
  { value: "rejected", label: "প্রত্যাখ্যাত — Rejected" },
  { value: "received", label: "ফেরত পৌঁছেছে — Received" },
];

const REFUND_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব রিফান্ড — All refunds" },
  { value: "pending", label: "রিফান্ড বাকি — Pending" },
  { value: "done", label: "রিফান্ড দেওয়া হয়েছে — Done" },
  { value: "none", label: "রিফান্ড প্রযোজ্য নয় — None" },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "newest", label: "সবচেয়ে নতুন আগে — Newest first" },
  { value: "oldest", label: "সবচেয়ে পুরনো আগে — Oldest first" },
  { value: "refund_desc", label: "বড় রিফান্ড আগে — Refund: high to low" },
  { value: "refund_asc", label: "ছোট রিফান্ড আগে — Refund: low to high" },
];

const VALID_QUEUES = ["awaiting_decision", "awaiting_refund"];
const VALID_STATUSES = ["requested", "approved", "rejected", "received"];
const VALID_REFUND_STATUSES = ["none", "pending", "done"];

function statusTone(status: string): "brand" | "accent" | "muted" | "danger" {
  switch (status) {
    case "received":
      return "brand";
    case "approved":
      return "accent";
    case "rejected":
      return "danger";
    default:
      return "muted";
  }
}

function refundTone(
  refundStatus: string
): "brand" | "accent" | "muted" | "danger" {
  switch (refundStatus) {
    case "done":
      return "brand";
    case "pending":
      return "danger";
    default:
      return "muted";
  }
}

/** Age of a pending refund from its receipt instant, in seconds. */
function pendingAgeSecs(ret: AdminReturnRequest): number | null {
  if (!ret.received_at) return null;
  const ms = Date.now() - new Date(ret.received_at).getTime();
  if (Number.isNaN(ms)) return null;
  return Math.max(0, Math.floor(ms / 1000));
}

/**
 * Admin returns & refunds — the returns queue, remade after
 * the surface analysis of the admin remake program (ninth
 * surface). What an admin can do here, and what the API
 * guarantees behind it:
 *
 * - Work two queues: decisions sellers still owe
 *   (requested / approved) and refunds the platform owes
 *   buyers (received, refund pending — aged from the
 *   RECEIPT, so the buyer's shipping time is never billed
 *   to the platform). Bare links land on the refund queue,
 *   as the pre-remake page did.
 * - Record an off-platform refund as done, with the
 *   payment reference REQUIRED whenever cash moved — the
 *   reference is stored on the return, written to the
 *   audit log, and sent to the buyer in the completion
 *   notice. A zero-cash completion (the refund was fully
 *   restored to a gift card when the goods were received)
 *   needs no reference: no cash moves at done time. A
 *   second mark-done is a 409 — this page freezes the row
 *   and reloads.
 * - Open any return's detail: the full delivery block,
 *   the money breakdown from the order's stored snapshots
 *   (never recomputed), the payment bookkeeping, and the
 *   audit history.
 * - See the STRANDED queue: advance-paid orders whose
 *   parcels came back by courier RTO with no return
 *   request. Those buyers' money has NO refund path
 *   anywhere in the platform today — the section is
 *   read-only on purpose; creating that refund is the
 *   platform owner's decision, not an admin action.
 */
export default function AdminReturnsPage() {
  return (
    <AdminShell>
      <Suspense fallback={<p>লোড হচ্ছে…</p>}>
        <Returns />
      </Suspense>
    </AdminShell>
  );
}

type DialogState = { kind: "refund_done"; ret: AdminReturnRequest } | null;

function Returns() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const initial = (() => {
    const queueParam = searchParams.get("queue") ?? "";
    if (VALID_QUEUES.includes(queueParam)) {
      return { queue: queueParam, status: "", refundStatus: "" };
    }
    const statusParam = searchParams.get("status") ?? "";
    const refundParam = searchParams.get("refund_status") ?? "";
    if (statusParam || refundParam) {
      return {
        queue: "",
        status: VALID_STATUSES.includes(statusParam) ? statusParam : "",
        refundStatus: VALID_REFUND_STATUSES.includes(refundParam)
          ? refundParam
          : "",
      };
    }
    // No parameters: the refund queue — the pre-remake
    // page's default, so existing bare links (nav, orders,
    // shipments) keep their meaning.
    return { queue: "awaiting_refund", status: "", refundStatus: "" };
  })();

  const [queue, setQueue] = useState(initial.queue);
  const [status, setStatus] = useState(initial.status);
  const [refundStatus, setRefundStatus] = useState(initial.refundStatus);
  const [storeId, setStoreId] = useState("");
  const [sort, setSort] = useState("newest");
  const [qInput, setQInput] = useState("");
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);

  const [stores, setStores] = useState<AdminStore[] | null>(null);
  const [list, setList] = useState<AdminReturnList | null>(null);
  const [stranded, setStranded] = useState<AdminStrandedAdvanceList | null>(
    null
  );
  const [loadError, setLoadError] = useState(false);
  const [stale, setStale] = useState(false);
  const [asOf, setAsOf] = useState<string | null>(null);
  const [tick, setTick] = useState(0);

  const [notice, setNotice] = useState<string | null>(null);
  const [pageError, setPageError] = useState<string | null>(null);
  const [conflictedIds, setConflictedIds] = useState<ReadonlySet<string>>(
    new Set()
  );

  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [detail, setDetail] = useState<AdminReturnDetail | null>(null);
  const [detailError, setDetailError] = useState(false);
  const [loadingDetailId, setLoadingDetailId] = useState<string | null>(null);

  const [dialog, setDialog] = useState<DialogState>(null);
  const [reference, setReference] = useState("");
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [formBusy, setFormBusy] = useState(false);

  useEffect(() => {
    const timer = setTimeout(() => {
      setQ(qInput.trim());
      setPage(1);
    }, 300);
    return () => clearTimeout(timer);
  }, [qInput]);

  const hasDataRef = useRef(false);

  const load = useCallback(async () => {
    if (!token) return;
    try {
      const next = await listAdminReturnRequests(token, {
        status: status || undefined,
        refund_status: refundStatus || undefined,
        store_id: storeId || undefined,
        queue: queue || undefined,
        q: q || undefined,
        sort,
        page,
        limit: PAGE_LIMIT,
      });
      hasDataRef.current = true;
      setList(next);
      setLoadError(false);
      setStale(false);
      setConflictedIds(new Set());
      setAsOf(new Date().toISOString());
    } catch {
      if (hasDataRef.current) setStale(true);
      else setLoadError(true);
    }
  }, [token, status, refundStatus, storeId, queue, q, sort, page, tick]);

  useEffect(() => {
    void load();
  }, [load]);

  // The store picker and the stranded section are
  // independent fetches: either failing leaves the rest of
  // the page standing (the payouts settings posture).
  useEffect(() => {
    if (!token) return;
    let cancelled = false;
    listAdminStores(token, { limit: 100 })
      .then((result) => {
        if (!cancelled) setStores(result.items);
      })
      .catch(() => {
        if (!cancelled) setStores(null);
      });
    return () => {
      cancelled = true;
    };
  }, [token]);

  const loadStranded = useCallback(async () => {
    if (!token) return;
    try {
      setStranded(await listStrandedAdvances(token, { limit: 25 }));
    } catch {
      setStranded(null);
    }
  }, [token, tick]);

  useEffect(() => {
    void loadStranded();
  }, [loadStranded]);

  const reload = useCallback(() => setTick((value) => value + 1), []);

  function changeQueue(value: string) {
    setQueue(value);
    setPage(1);
  }

  function changeStatus(value: string) {
    setStatus(value);
    setPage(1);
  }

  function changeRefundStatus(value: string) {
    setRefundStatus(value);
    setPage(1);
  }

  function changeStore(value: string) {
    setStoreId(value);
    setPage(1);
  }

  function changeSort(value: string) {
    setSort(value);
    setPage(1);
  }

  async function loadDetail(id: string) {
    if (!token) return;
    setLoadingDetailId(id);
    setDetailError(false);
    try {
      setDetail(await getAdminReturnRequest(token, id));
    } catch {
      setDetailError(true);
    } finally {
      setLoadingDetailId(null);
    }
  }

  async function toggleDetail(ret: AdminReturnRequest) {
    if (expandedId === ret.id) {
      setExpandedId(null);
      setDetail(null);
      return;
    }
    setExpandedId(ret.id);
    setDetail(null);
    await loadDetail(ret.id);
  }

  async function refetchDetail(id: string) {
    if (!token || expandedId !== id) return;
    try {
      setDetail(await getAdminReturnRequest(token, id));
    } catch {
      setDetailError(true);
    }
  }

  function openRefundDialog(ret: AdminReturnRequest) {
    setDialog({ kind: "refund_done", ret });
    setReference("");
    setDialogError(null);
  }

  function closeDialog() {
    if (formBusy) return;
    setDialog(null);
    setDialogError(null);
  }

  async function confirmRefundDone() {
    if (!token || !dialog) return;
    const { ret } = dialog;
    const amount = ret.refund_poisha ?? 0;
    // Double-guard, mirroring the Dialog's confirmDisabled:
    // cash moved means a reference is non-negotiable here
    // too — the server stays the authority either way.
    if (amount > 0 && reference.trim() === "") return;
    setFormBusy(true);
    setDialogError(null);
    setPageError(null);
    try {
      await markRefundDone(
        token,
        ret.id,
        reference.trim() === "" ? undefined : reference.trim()
      );
      setDialog(null);
      setNotice(
        amount > 0
          ? "রিফান্ড সম্পন্ন হিসেবে রেকর্ড হয়েছে — ক্রেতাকে জানানো হয়েছে। (Refund recorded; the buyer has been notified.)"
          : "রিফান্ড সম্পন্ন হিসেবে রেকর্ড হয়েছে। (Refund recorded.)"
      );
      reload();
      void refetchDetail(ret.id);
    } catch (err) {
      if (err instanceof ApiCallError && err.status === 409) {
        // Someone (or a second tab) already recorded this
        // refund: freeze the row, close, reload.
        setConflictedIds((prev) => new Set(prev).add(ret.id));
        setDialog(null);
        setPageError(
          "এই রিফান্ডের অবস্থা এরই মধ্যে বদলে গেছে — তালিকা নতুন করে লোড হয়েছে। (This refund changed state; the list has been reloaded.)"
        );
        reload();
      } else {
        setDialogError(
          err instanceof Error
            ? err.message
            : "রিফান্ড রেকর্ড করা যায়নি। (Could not record the refund.)"
        );
      }
    } finally {
      setFormBusy(false);
    }
  }

  const summary = list?.summary ?? null;
  const totalPages =
    list !== null ? Math.max(1, Math.ceil(list.total / PAGE_LIMIT)) : 1;

  return (
    <>
      <h2>রিটার্ন ও রিফান্ড — Returns & refunds</h2>
      <p className="admin-muted">
        রিফান্ড অফ-প্ল্যাটফর্মে (বিকাশ / নগদ) দেওয়া হয় — এখানে
        শুধু সেই ঘটনাটি রেফারেন্সসহ রেকর্ড করা হয়; কোনো
        গেটওয়ে দিয়ে টাকা যায় না। (Refunds are paid
        off-platform; this page records that fact, with its
        reference. No gateway moves money here.)
        {asOf ? (
          <>
            {" "}
            · হালনাগাদ: {formatDhakaDateTime(asOf)}{" "}
            <Button size="sm" onClick={reload}>
              আবার লোড — Refresh
            </Button>
          </>
        ) : null}
      </p>

      {notice ? <p role="status">{notice}</p> : null}
      {pageError ? <p role="alert">{pageError}</p> : null}
      {stale ? (
        <p role="alert">
          নতুন তথ্য লোড করা যায়নি — আগের তথ্য দেখানো হচ্ছে। (Could
          not reload; showing the previous data.)
        </p>
      ) : null}

      {summary ? (
        <SummaryStrip
          summary={summary}
          activeQueue={queue}
          onPick={changeQueue}
        />
      ) : null}

      <div className="payout-controls">
        <label>
          খুঁজুন — Search
          <input
            type="search"
            value={qInput}
            onChange={(e) => setQInput(e.target.value)}
            placeholder="ফোন, অর্ডার আইডি, স্টোর, কারণ…"
          />
        </label>
        <label>
          রিটার্নের অবস্থা — Return status
          <select
            value={status}
            onChange={(e) => changeStatus(e.target.value)}
          >
            {STATUS_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          রিফান্ডের অবস্থা — Refund status
          <select
            value={refundStatus}
            onChange={(e) => changeRefundStatus(e.target.value)}
          >
            {REFUND_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
        {stores !== null ? (
          <label>
            স্টোর — Store
            <select
              value={storeId}
              onChange={(e) => changeStore(e.target.value)}
            >
              <option value="">সব স্টোর — All stores</option>
              {stores.map((store) => (
                <option key={store.id} value={store.id}>
                  {store.name} ({store.slug})
                </option>
              ))}
            </select>
          </label>
        ) : null}
        <label>
          সাজান — Sort
          <select value={sort} onChange={(e) => changeSort(e.target.value)}>
            {SORT_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>
      </div>

      {loadError ? (
        <EmptyState
          title="রিটার্ন লোড করা যায়নি — Returns could not be loaded"
          action={<Button onClick={reload}>আবার চেষ্টা — Retry</Button>}
        >
          নেটওয়ার্ক বা সার্ভারের সমস্যা হতে পারে। আবার চেষ্টা করুন।
          (A network or server problem; please retry.)
        </EmptyState>
      ) : list === null ? (
        <>
          <Skeleton width="100%" height={72} />
          <Skeleton width="100%" height={72} />
          <Skeleton width="100%" height={72} />
        </>
      ) : list.items.length === 0 ? (
        <EmptyState title={emptyTitle(queue, status, refundStatus, q)}>
          ফিল্টার বদলে আবার দেখুন। (Change the filters to see more.)
        </EmptyState>
      ) : (
        <>
          <p className="admin-muted">
            মোট {formatCount(list.total)}টি রিটার্ন — পৃষ্ঠা{" "}
            {formatCount(page)} / {formatCount(totalPages)} (Total{" "}
            {formatCount(list.total)}, page {formatCount(page)} of{" "}
            {formatCount(totalPages)})
          </p>
          <div className="queue-list">
          {list.items.map((ret) => (
            <ReturnCard
              key={ret.id}
              ret={ret}
              conflicted={conflictedIds.has(ret.id)}
              expanded={expandedId === ret.id}
              detail={expandedId === ret.id ? detail : null}
              detailError={expandedId === ret.id && detailError}
              detailLoading={loadingDetailId === ret.id}
              onToggleDetail={() => void toggleDetail(ret)}
              onRefundDone={() => openRefundDialog(ret)}
            />
          ))}
          </div>
          <div className="payout-controls">
            <Button
              size="sm"
              disabled={page <= 1}
              onClick={() => setPage((p) => Math.max(1, p - 1))}
            >
              ← আগের — Prev
            </Button>
            <Button
              size="sm"
              disabled={page >= totalPages}
              onClick={() => setPage((p) => Math.min(totalPages, p + 1))}
            >
              পরের — Next →
            </Button>
          </div>
        </>
      )}

      {stranded !== null && stranded.summary.orders > 0 ? (
        <StrandedSection stranded={stranded} />
      ) : null}

      <Dialog
        open={dialog !== null}
        onClose={closeDialog}
        title="রিফান্ড সম্পন্ন — Record refund done"
        onConfirm={() => void confirmRefundDone()}
        confirmLabel="রিফান্ড সম্পন্ন — Mark refund done"
        confirmDisabled={
          dialog !== null &&
          (dialog.ret.refund_poisha ?? 0) > 0 &&
          reference.trim() === ""
        }
        busy={formBusy}
        error={dialogError}
      >
        {dialog !== null ? (
          <RefundDoneDialogBody
            ret={dialog.ret}
            reference={reference}
            onReferenceChange={setReference}
          />
        ) : null}
      </Dialog>
    </>
  );
}

function emptyTitle(
  queue: string,
  status: string,
  refundStatus: string,
  q: string
): string {
  if (q) return "খোঁজে কোনো রিটার্ন মেলেনি — No returns match the search";
  if (queue === "awaiting_refund")
    return "রিফান্ড বাকি নেই — No refunds are waiting";
  if (queue === "awaiting_decision")
    return "সিদ্ধান্ত বাকি নেই — No return decisions are waiting";
  if (status || refundStatus)
    return "এই ফিল্টারে কোনো রিটার্ন নেই — No returns in this filter";
  return "কোনো রিটার্ন নেই — No returns yet";
}

// ---------------------------------------------------------------------------
// Summary strip: the two work queues + the whole platform
// ---------------------------------------------------------------------------

function SummaryStrip({
  summary,
  activeQueue,
  onPick,
}: {
  summary: AdminReturnSummary;
  activeQueue: string;
  onPick: (queue: string) => void;
}) {
  const pending = summary.refunds_pending;
  const age = summary.pending_age;
  return (
    <div className="pipeline-row">
      <span className="pipeline-chip">
        <Button
          size="sm"
          variant={activeQueue === "awaiting_refund" ? "primary" : "default"}
          onClick={() => onPick("awaiting_refund")}
        >
          রিফান্ড বাকি: {formatCount(pending.count)}টি ·{" "}
          <PriceTag amountPoisha={pending.amount_poisha} />
          {age.oldest_age_secs !== null
            ? ` · সবচেয়ে পুরনো: ${formatAgeSeconds(age.oldest_age_secs)} ধরে`
            : ""}
          {age.unknown_age_count > 0
            ? ` · বয়স অজানা: ${formatCount(age.unknown_age_count)}টি`
            : ""}
        </Button>
      </span>
      <span className="pipeline-chip">
        <Button
          size="sm"
          variant={activeQueue === "awaiting_decision" ? "primary" : "default"}
          onClick={() => onPick("awaiting_decision")}
        >
          সিদ্ধান্ত বাকি (বিক্রেতার): {formatCount(summary.open_returns)}টি
        </Button>
      </span>
      <span className="pipeline-chip">
        <Button
          size="sm"
          variant={activeQueue === "" ? "primary" : "default"}
          onClick={() => onPick("")}
        >
          সব রিটার্ন: {formatCount(summary.total)}টি
        </Button>
      </span>
      <span className="pipeline-chip">
        <Badge tone="muted">
          রিফান্ড দেওয়া হয়েছে মোট:{" "}
          <PriceTag amountPoisha={summary.refunds_done_amount_poisha} />
        </Badge>
      </span>
      {age.over_24h > 0 ? (
        <span className="pipeline-chip">
          <Badge tone="danger">
            ২৪ ঘণ্টার বেশি বাকি: {formatCount(age.over_24h)}টি
            {age.over_72h > 0
              ? ` · ৭২ ঘণ্টার বেশি: ${formatCount(age.over_72h)}টি`
              : ""}
          </Badge>
        </span>
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// One return card
// ---------------------------------------------------------------------------

function ReturnCard({
  ret,
  conflicted,
  expanded,
  detail,
  detailError,
  detailLoading,
  onToggleDetail,
  onRefundDone,
}: {
  ret: AdminReturnRequest;
  conflicted: boolean;
  expanded: boolean;
  detail: AdminReturnDetail | null;
  detailError: boolean;
  detailLoading: boolean;
  onToggleDetail: () => void;
  onRefundDone: () => void;
}) {
  const ageSecs = ret.refund_status === "pending" ? pendingAgeSecs(ret) : null;
  return (
    <article className="payout-card">
      <header>
        <strong>{ret.store_name}</strong>{" "}
        <span className="admin-muted">({ret.store_slug})</span>{" "}
        <Badge tone={statusTone(ret.status)}>
          {returnStatusLabel(ret.status)}
        </Badge>{" "}
        <Badge tone={refundTone(ret.refund_status)}>
          {refundStatusLabel(ret.refund_status)}
        </Badge>
        {ret.refund_poisha !== null ? (
          <>
            {" "}
            <PriceTag amountPoisha={ret.refund_poisha} />
          </>
        ) : null}
        {ageSecs !== null ? (
          <>
            {" "}
            <Badge tone="danger">
              রিফান্ড বাকি {formatAgeSeconds(ageSecs)} ধরে
            </Badge>
          </>
        ) : ret.refund_status === "pending" ? (
          <>
            {" "}
            <Badge tone="muted">বয়স অজানা — Age unknown</Badge>
          </>
        ) : null}
      </header>
      <p>
        ক্রেতা: {ret.buyer_phone_masked} · কারণ: {ret.reason}
        {ret.seller_note ? (
          <>
            <br />
            বিক্রেতার নোট: {ret.seller_note}
          </>
        ) : null}
      </p>
      <ul className="admin-muted">
        {ret.items.map((item, index) => (
          <li key={index}>
            {item.title_snapshot} × {formatCount(item.quantity)} —{" "}
            <PriceTag amountPoisha={item.line_total_poisha} />
          </li>
        ))}
      </ul>
      <p className="admin-muted">
        আবেদন: {formatDhakaDateTime(ret.created_at)}
        {ret.decided_at
          ? ` · সিদ্ধান্ত: ${formatDhakaDateTime(ret.decided_at)}`
          : ""}
        {ret.received_at
          ? ` · ফেরত পৌঁছেছে: ${formatDhakaDateTime(ret.received_at)}`
          : ""}
        {ret.refund_done_at
          ? ` · রিফান্ড সম্পন্ন: ${formatDhakaDateTime(ret.refund_done_at)}`
          : ""}
        {ret.refund_reference ? ` · রেফারেন্স: ${ret.refund_reference}` : ""}
      </p>
      {conflicted ? (
        <p role="alert">
          এই রিটার্নের অবস্থা বদলে গেছে — তালিকা নতুন করে লোড
          হয়েছে। (This return changed state; the list has been
          reloaded.)
        </p>
      ) : null}
      <div className="payout-controls">
        <Button size="sm" onClick={onToggleDetail}>
          {expanded ? "বিস্তারিত লুকান — Hide detail" : "বিস্তারিত — Detail"}
        </Button>
        {ret.refund_status === "pending" && !conflicted ? (
          <Button size="sm" variant="primary" onClick={onRefundDone}>
            রিফান্ড সম্পন্ন — Mark refund done
          </Button>
        ) : null}
      </div>
      {expanded ? (
        <ReturnDetail
          detail={detail}
          error={detailError}
          loading={detailLoading}
        />
      ) : null}
    </article>
  );
}

function ReturnDetail({
  detail,
  error,
  loading,
}: {
  detail: AdminReturnDetail | null;
  error: boolean;
  loading: boolean;
}) {
  if (loading) return <Skeleton width="100%" height={120} />;
  if (error || detail === null) {
    return (
      <p role="alert">
        বিস্তারিত লোড করা যায়নি। (The detail could not be loaded.)
      </p>
    );
  }
  const money = detail.money;
  return (
    <div className="payout-detail">
      <h4>ডেলিভারির তথ্য — Delivery</h4>
      <p>
        {detail.delivery_name} · {detail.delivery_phone}
        {detail.delivery_district ? ` · জেলা: ${detail.delivery_district}` : ""}
        {detail.order_note ? (
          <>
            <br />
            অর্ডার নোট: {detail.order_note}
          </>
        ) : null}
      </p>
      <h4>টাকার হিসাব — Money (সংরক্ষিত হিসাব থেকে — stored snapshots)</h4>
      <ul>
        <li>
          পণ্যের মূল্য: <PriceTag amountPoisha={money.goods_subtotal_poisha} />
        </li>
        <li>
          কুপন ছাড়: −<PriceTag amountPoisha={money.discount_poisha} />
        </li>
        {money.gift_card_discount_poisha > 0 ? (
          <li>
            গিফট কার্ডে কাটা: −
            <PriceTag amountPoisha={money.gift_card_discount_poisha} />
            {money.gift_card_restored_poisha > 0 ? (
              <>
                {" "}
                (ফেরতে কার্ডে ফিরেছে:{" "}
                <PriceTag amountPoisha={money.gift_card_restored_poisha} />)
              </>
            ) : null}
          </li>
        ) : null}
        {money.loyalty_discount_poisha > 0 ? (
          <li>
            লয়্যালটি ছাড়: −
            <PriceTag amountPoisha={money.loyalty_discount_poisha} />
          </li>
        ) : null}
        <li>
          ডেলিভারি চার্জ (রিফান্ডে ধরা হয় না):{" "}
          <PriceTag amountPoisha={money.delivery_charge_poisha} />
        </li>
        <li>
          কমিশন (সংরক্ষিত): <PriceTag amountPoisha={money.commission_poisha} />{" "}
          · বিক্রেতার পাওনা (সংরক্ষিত):{" "}
          <PriceTag amountPoisha={money.seller_payout_poisha} />
        </li>
        <li>
          নগদ রিফান্ড:{" "}
          {detail.refund_poisha !== null ? (
            <PriceTag amountPoisha={detail.refund_poisha} />
          ) : (
            "—"
          )}{" "}
          ({refundStatusLabel(detail.refund_status)})
        </li>
      </ul>
      <h4>পেমেন্ট — Payment</h4>
      <p>
        অর্ডারের পেমেন্ট অবস্থা: {detail.order_payment_status}
        {detail.advance_paid_poisha > 0 ? (
          <>
            {" "}
            · অগ্রিম দেওয়া:{" "}
            <PriceTag amountPoisha={detail.advance_paid_poisha} />
          </>
        ) : null}
        <br />
        {detail.payment ? (
          <>
            {detail.payment.method} · {detail.payment.status} ·{" "}
            <PriceTag amountPoisha={detail.payment.amount_poisha} /> ·
            রিফান্ড জমা:{" "}
            <PriceTag amountPoisha={detail.payment.refund_amount_poisha} />
            {detail.payment.refunded_at
              ? ` · রিফান্ডেড: ${formatDhakaDateTime(detail.payment.refunded_at)}`
              : ""}
          </>
        ) : (
          "কোনো অনলাইন পেমেন্ট রেকর্ড নেই — COD অর্ডার। (No online payment record — a COD order.)"
        )}
      </p>
      {detail.shipment ? (
        <p className="admin-muted">
          শিপমেন্ট: {detail.shipment.courier}
          {detail.shipment.manual_courier_name
            ? ` (${detail.shipment.manual_courier_name})`
            : ""}{" "}
          · {detail.shipment.status} ·{" "}
          <Link href="/admin/shipments">শিপমেন্টে দেখুন</Link>
        </p>
      ) : null}
      {detail.audit_entries.length > 0 ? (
        <>
          <h4>অডিট — Audit history</h4>
          <ul className="admin-muted">
            {detail.audit_entries.map((entry) => (
              <li key={entry.id}>
                {formatDhakaDateTime(entry.created_at)} · {entry.action} ·{" "}
                {entry.admin_phone_masked}
              </li>
            ))}
          </ul>
        </>
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Refund-done dialog body
// ---------------------------------------------------------------------------

function RefundDoneDialogBody({
  ret,
  reference,
  onReferenceChange,
}: {
  ret: AdminReturnRequest;
  reference: string;
  onReferenceChange: (value: string) => void;
}) {
  const amount = ret.refund_poisha ?? 0;
  if (amount <= 0) {
    return (
      <>
        <p>
          এই রিফান্ডে কোনো নগদ টাকা ফেরত দেওয়ার নেই — পুরো
          টাকাটি ফেরত পৌঁছানোর সময়েই ক্রেতার গিফট কার্ডে
          ফিরিয়ে দেওয়া হয়েছে। এখানে শুধু সম্পন্ন হওয়ার
          ঘটনাটি রেকর্ড হবে। (No cash is owed on this refund —
          the full amount was restored to the buyer's gift
          card when the goods were received. This only records
          the completion.)
        </p>
        <label>
          পেমেন্ট রেফারেন্স (ঐচ্ছিক) — Payment reference (optional)
          <input
            type="text"
            value={reference}
            onChange={(e) => onReferenceChange(e.target.value)}
            placeholder="BKASH… / ব্যাংক রেফারেন্স"
          />
        </label>
      </>
    );
  }
  return (
    <>
      <p>
        আগে বিকাশ/ব্যাংকে <PriceTag amountPoisha={amount} />{" "}
        পাঠান, তারপর রেফারেন্স দিয়ে চিহ্নিত করুন — এই বোতাম
        কোনো টাকা পাঠায় না, শুধু পাঠানোর ঘটনাটি রেকর্ড করে।
        রেফারেন্সটি রিটার্নে সংরক্ষিত হবে, অডিট লগে যাবে এবং
        ক্রেতাকে জানানো হবে। (Send the money by bKash/bank
        FIRST, then record it here with its reference. This
        button sends no money; the reference is stored on the
        return, written to the audit log, and sent to the
        buyer.)
      </p>
      <label>
        পেমেন্ট রেফারেন্স (আবশ্যক) — Payment reference (required)
        <input
          type="text"
          value={reference}
          onChange={(e) => onReferenceChange(e.target.value)}
          placeholder="BKASH… / ব্যাংক রেফারেন্স"
        />
      </label>
    </>
  );
}

// ---------------------------------------------------------------------------
// Stranded advances: the read-only RTO queue
// ---------------------------------------------------------------------------

function StrandedSection({
  stranded,
}: {
  stranded: AdminStrandedAdvanceList;
}) {
  const summary = stranded.summary;
  return (
    <section>
      <h3>
        আটকে থাকা অগ্রিম — Stranded advances (RTO){" "}
        <Badge tone="danger">সিদ্ধান্ত বাকি — Decision pending</Badge>
      </h3>
      <p>
        ফেরত আসা পার্সেলে আটকে থাকা অগ্রিম:{" "}
        {formatCount(summary.shipments)}টি শিপমেন্ট,{" "}
        {formatCount(summary.orders)}টি অর্ডার,{" "}
        <PriceTag amountPoisha={summary.advance_paid_poisha} /> —{" "}
        রিফান্ডের পথ নেই। এই ক্রেতারা অগ্রিম দিয়েছিলেন, পার্সেল
        কুরিয়ারে ফেরত এসেছে — কিন্তু প্ল্যাটফর্মে এই টাকা
        ফেরত দেওয়ার কোনো ব্যবস্থা এখনো নেই। এই তালিকায় কোনো
        অ্যাকশন নেই: রিফান্ডের পথ তৈরি করা প্ল্যাটফর্ম মালিকের
        সিদ্ধান্ত। (These buyers paid an advance and the parcel
        came back by courier — there is no way to refund this
        money anywhere in the platform yet. No actions here:
        creating that refund path is the platform owner's
        decision.) <Link href="/admin/shipments">শিপমেন্টে দেখুন</Link>
      </p>
      <div className="queue-list">
      {stranded.items.map((row) => (
        <article key={row.order_id} className="payout-card">
          <header>
            <strong>অর্ডার #{row.order_id.slice(0, 8)}</strong>{" "}
            <Badge tone="danger">
              আটকে থাকা অগ্রিম{" "}
              <PriceTag amountPoisha={row.advance_paid_poisha} />
            </Badge>{" "}
            <Badge tone="muted">
              {formatAgeSeconds(row.oldest_age_secs)} ধরে ফেরত এসেছে
            </Badge>
          </header>
          <p className="admin-muted">
            {row.delivery_name} · {row.buyer_phone_masked} · স্টোর:{" "}
            {row.store_slugs.join(", ")} · আটকে থাকা পার্সেল:{" "}
            {formatCount(row.stranded_shipments)}টি · অর্ডারের মোট:{" "}
            <PriceTag amountPoisha={row.grand_total_poisha} /> · অগ্রিম
            চাওয়া হয়েছিল:{" "}
            <PriceTag amountPoisha={row.advance_required_poisha} />
          </p>
        </article>
      ))}
      </div>
    </section>
  );
}
