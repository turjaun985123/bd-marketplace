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
  adjustAdminGiftCard,
  disableAdminGiftCard,
  enableAdminGiftCard,
  getAdminGiftCard,
  giftCardStatusLabel,
  listAdminGiftCards,
  type AdminGiftCardDetail,
  type AdminGiftCardList,
  type AdminGiftCardListItem,
} from "@/lib/api";
import { formatCount, formatDhakaDateTime, parseTakaToPoisha } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;
const MAX_REASON_CHARS = 500;

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "active", label: "সক্রিয় — Active" },
  { value: "disabled", label: "বন্ধ — Disabled" },
  { value: "expired", label: "মেয়াদোত্তীর্ণ — Expired" },
  { value: "depleted", label: "শেষ — Depleted" },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "newest", label: "সবচেয়ে নতুন আগে — Newest first" },
  { value: "oldest", label: "সবচেয়ে পুরনো আগে — Oldest first" },
  { value: "balance_desc", label: "বড় ব্যালেন্স আগে — Balance: high to low" },
  { value: "expiring_soon", label: "মেয়াদ শেষ হতে চলেছে আগে — Expiring soonest" },
];

const VALID_STATUSES = ["active", "disabled", "expired", "depleted"];

const LEDGER_LABELS: Record<string, string> = {
  issue: "ইস্যু — Issued",
  redeem: "খরচ — Redeemed",
  cancel_restore: "বাতিলে ফেরত — Cancel restore",
  return_restore: "রিটার্নে ফেরত — Return restore",
  admin_adjust: "অ্যাডমিন সংশোধন — Admin adjust",
};

function statusTone(status: string): "brand" | "accent" | "muted" | "danger" {
  switch (status) {
    case "active":
      return "brand";
    case "disabled":
      return "danger";
    default:
      return "muted";
  }
}

/**
 * Admin gift cards — the stored-value support queue, remade
 * after the surface analysis of the admin remake program
 * (eleventh surface). What an admin can do here, and what
 * the API guarantees behind it:
 *
 * - See EVERY store's cards with the platform liability
 *   split on top: live outstanding (spendable now), frozen
 *   on disabled cards, stranded on expired cards — the same
 *   figures the overview reconciles to, filter-independent.
 * - Find a card the way support actually works: by the
 *   last4 a holder reads off the physical card, by store
 *   slug, or by pasting the FULL code (the API normalises
 *   and hash-compares it — the code itself is never stored
 *   and never shown). There is deliberately NO prefix
 *   search: a fragment of a bearer credential is not a
 *   search key. A lost code cannot be recovered by anyone,
 *   admin included — the remedy is an audited adjustment
 *   onto a NEW card, never a reveal.
 * - Disable any card, with a REQUIRED reason: the reason
 *   lands in the audit log and is sent to the store owner;
 *   the balance is preserved, nothing is deleted, and
 *   re-enabling restores spending. Setting the state a
 *   card is already in is a 409 — this page freezes the
 *   row and reloads.
 * - Adjust a balance with a mandatory note: never below
 *   zero, and deliberately allowed ABOVE the issued amount
 *   (a goodwill top-up is legitimate). Every adjustment is
 *   a ledger row + an audit row + a notice to the owner.
 *
 * A card has no "owner" among buyers: it is a bearer
 * instrument — whoever holds the code holds the value — so
 * this page shows the issuing store and the issuer, never
 * an invented holder.
 */
export default function AdminGiftCardsPage() {
  return (
    <AdminShell>
      <Suspense fallback={<p>লোড হচ্ছে…</p>}>
        <GiftCards />
      </Suspense>
    </AdminShell>
  );
}

type DialogState =
  | { kind: "disable"; card: AdminGiftCardListItem }
  | { kind: "enable"; card: AdminGiftCardListItem }
  | { kind: "adjust"; card: AdminGiftCardListItem }
  | null;

function GiftCards() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const initialStatus = (() => {
    const param = searchParams.get("status") ?? "";
    return VALID_STATUSES.includes(param) ? param : "";
  })();

  const [status, setStatus] = useState(initialStatus);
  const [sort, setSort] = useState("newest");
  const [qInput, setQInput] = useState("");
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);

  const [list, setList] = useState<AdminGiftCardList | null>(null);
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
  const [detail, setDetail] = useState<AdminGiftCardDetail | null>(null);
  const [detailError, setDetailError] = useState(false);
  const [loadingDetailId, setLoadingDetailId] = useState<string | null>(null);

  const [dialog, setDialog] = useState<DialogState>(null);
  const [reason, setReason] = useState("");
  const [adjustTaka, setAdjustTaka] = useState("");
  const [adjustDirection, setAdjustDirection] = useState<"add" | "remove">(
    "add"
  );
  const [adjustNote, setAdjustNote] = useState("");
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
      const next = await listAdminGiftCards(token, {
        q: q || undefined,
        status: status || undefined,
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
  }, [token, status, q, sort, page, tick]);

  useEffect(() => {
    void load();
  }, [load]);

  const reload = useCallback(() => setTick((value) => value + 1), []);

  function changeStatus(value: string) {
    setStatus(value);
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
      setDetail(await getAdminGiftCard(token, id));
    } catch {
      setDetailError(true);
    } finally {
      setLoadingDetailId(null);
    }
  }

  async function toggleDetail(card: AdminGiftCardListItem) {
    if (expandedId === card.id) {
      setExpandedId(null);
      setDetail(null);
      return;
    }
    setExpandedId(card.id);
    setDetail(null);
    await loadDetail(card.id);
  }

  async function refetchDetail(id: string) {
    if (!token || expandedId !== id) return;
    try {
      setDetail(await getAdminGiftCard(token, id));
    } catch {
      setDetailError(true);
    }
  }

  function openDialog(next: DialogState) {
    setDialog(next);
    setReason("");
    setAdjustTaka("");
    setAdjustDirection("add");
    setAdjustNote("");
    setDialogError(null);
  }

  function closeDialog() {
    if (formBusy) return;
    setDialog(null);
    setDialogError(null);
  }

  /** Disable / enable confirm (the Dialog footer path). */
  async function confirmToggle() {
    if (!token || !dialog || dialog.kind === "adjust") return;
    const { kind, card } = dialog;
    if (kind === "disable" && reason.trim() === "") {
      setDialogError("বন্ধ করার কারণ লিখুন — a disable reason is required.");
      return;
    }
    setFormBusy(true);
    setDialogError(null);
    try {
      if (kind === "disable") {
        await disableAdminGiftCard(token, card.id, reason.trim());
      } else {
        await enableAdminGiftCard(token, card.id);
      }
      setDialog(null);
      setNotice(
        kind === "disable"
          ? "কার্ড বন্ধ করা হয়েছে — কারণসহ স্টোর মালিককে জানানো হয়েছে। (Card disabled — the store owner has been notified with the reason.)"
          : "কার্ড আবার চালু করা হয়েছে — স্টোর মালিককে জানানো হয়েছে। (Card re-enabled — the store owner has been notified.)"
      );
      setPageError(null);
      await load();
      await refetchDetail(card.id);
    } catch (err) {
      if (err instanceof ApiCallError && err.status === 409) {
        setDialog(null);
        setConflictedIds((prev) => new Set(prev).add(card.id));
        setPageError(err.message);
        await load();
      } else {
        setDialogError(
          err instanceof Error ? err.message : "অবস্থা বদলানো যায়নি।"
        );
      }
    } finally {
      setFormBusy(false);
    }
  }

  /** Adjust submit (the in-body form button path). */
  async function submitAdjust() {
    if (!token || !dialog || dialog.kind !== "adjust") return;
    const { card } = dialog;
    const amount = parseTakaToPoisha(adjustTaka);
    if (amount === null || amount <= 0) {
      setDialogError(
        "সংশোধনের পরিমাণ সঠিকভাবে লিখুন — enter the adjustment amount in taka."
      );
      return;
    }
    if (adjustNote.trim() === "") {
      setDialogError("সংশোধনের কারণ আবশ্যক — an adjustment note is required.");
      return;
    }
    setFormBusy(true);
    setDialogError(null);
    try {
      const delta = adjustDirection === "add" ? amount : -amount;
      await adjustAdminGiftCard(token, card.id, delta, adjustNote.trim());
      setDialog(null);
      setNotice(
        "ব্যালেন্স সংশোধন হয়েছে — লেজার ও অডিটে লেখা হয়েছে, স্টোর মালিককে জানানো হয়েছে। (Balance adjusted — written to the ledger and the audit log; the store owner has been notified.)"
      );
      setPageError(null);
      await load();
      await refetchDetail(card.id);
    } catch (err) {
      setDialogError(
        err instanceof Error ? err.message : "ব্যালেন্স সংশোধন করা যায়নি।"
      );
    } finally {
      setFormBusy(false);
    }
  }

  const totalPages = list ? Math.max(1, Math.ceil(list.total / PAGE_LIMIT)) : 1;

  return (
    <>
      <div className="admin-overview-head">
        <div>
          <h2>গিফট কার্ড — Gift cards</h2>
          <p className="admin-muted">
            সর্বশেষ হালনাগাদ: {asOf ? formatDhakaDateTime(asOf) : "—"} (ঢাকা সময়)
          </p>
        </div>
        <div>
          <Button onClick={reload}>↻ হালনাগাদ করুন — Refresh</Button>
        </div>
      </div>

      {list ? (
        <SummaryStrip
          summary={list.summary}
          activeStatus={status}
          onPick={changeStatus}
        />
      ) : null}

      <div className="payout-controls">
        <label>
          অবস্থা — Status
          <select value={status} onChange={(e) => changeStatus(e.target.value)}>
            {STATUS_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          সাজানো — Sort
          <select value={sort} onChange={(e) => changeSort(e.target.value)}>
            {SORT_OPTIONS.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          খুঁজুন — Search
          <input
            type="search"
            value={qInput}
            onChange={(e) => setQInput(e.target.value)}
            placeholder="শেষ ৪ / পুরো কোড / স্টোর স্লাগ"
          />
        </label>
      </div>
      <p className="admin-muted">
        পুরো কোড বসালে ঠিক সেই কার্ডটিই মিলবে (কোড সংরক্ষণ করা হয় না — হ্যাশ
        মিলিয়ে খোঁজা হয়)। কোডের অংশ বা প্রিফিক্স দিয়ে খোঁজা যায় না।
        (Pasting a full code finds exactly that card — codes are never stored,
        the search compares hashes. Partial codes and prefixes do not search.)
      </p>

      {notice ? (
        <p role="status" className="admin-flash-line">
          {notice}
        </p>
      ) : null}
      {pageError ? (
        <p role="alert" className="payout-warning">
          {pageError}
        </p>
      ) : null}
      {stale ? (
        <div className="payout-stale" role="alert">
          <span>
            হালনাগাদ করা যায়নি — নিচের তথ্য আগের লোডের। (Couldn&apos;t refresh —
            showing the last loaded data.)
          </span>
          <Button size="sm" onClick={reload}>
            আবার চেষ্টা করুন — Retry
          </Button>
        </div>
      ) : null}

      {!list && !loadError ? (
        <div className="admin-skel" aria-hidden="true">
          {Array.from({ length: 4 }, (_, i) => (
            <Skeleton key={i} width="100%" height={72} />
          ))}
        </div>
      ) : null}

      {loadError ? (
        <div className="admin-error">
          <p>গিফট কার্ড লোড করা যায়নি — Couldn&apos;t load gift cards.</p>
          <Button size="sm" onClick={reload}>
            আবার চেষ্টা করুন — Retry
          </Button>
        </div>
      ) : null}

      {list && list.items.length === 0 ? (
        <EmptyState title={emptyTitle(status, q)}>
          <p>{emptyBody(status, q)}</p>
        </EmptyState>
      ) : null}

      {list ? (
        <div className="queue-list">
          {list.items.map((card) => (
            <CardRow
              key={card.id}
              card={card}
              conflicted={conflictedIds.has(card.id)}
              expanded={expandedId === card.id}
              detail={expandedId === card.id ? detail : null}
              detailError={expandedId === card.id && detailError}
              detailLoading={loadingDetailId === card.id}
              onToggleDetail={() => void toggleDetail(card)}
              onRetryDetail={() => void loadDetail(card.id)}
              onAction={(next) => openDialog(next)}
            />
          ))}
        </div>
      ) : null}

      {list && list.total > PAGE_LIMIT ? (
        <div className="payout-controls">
          <Button
            size="sm"
            disabled={page <= 1}
            onClick={() => setPage((p) => Math.max(1, p - 1))}
          >
            ← আগের — Previous
          </Button>
          <span className="admin-muted">
            পেজ {formatCount(page)} / {formatCount(totalPages)} — মোট{" "}
            {formatCount(list.total)}টি
          </span>
          <Button
            size="sm"
            disabled={page >= totalPages}
            onClick={() => setPage((p) => Math.min(totalPages, p + 1))}
          >
            পরের — Next →
          </Button>
        </div>
      ) : null}

      <Dialog
        open={dialog !== null}
        onClose={closeDialog}
        title={dialogTitle(dialog)}
        variant={dialog?.kind === "disable" ? "danger" : "default"}
        onConfirm={
          dialog?.kind === "disable" || dialog?.kind === "enable"
            ? () => void confirmToggle()
            : undefined
        }
        confirmLabel={
          dialog?.kind === "disable"
            ? "বন্ধ করুন — Disable"
            : "চালু করুন — Enable"
        }
        confirmDisabled={
          dialog?.kind === "disable" ? reason.trim() === "" : false
        }
        busy={formBusy}
        error={dialogError}
      >
        {dialog?.kind === "disable" || dialog?.kind === "enable" ? (
          <ToggleDialogBody
            kind={dialog.kind}
            card={dialog.card}
            reason={reason}
            onReasonChange={setReason}
          />
        ) : null}
        {dialog?.kind === "adjust" ? (
          <AdjustDialogBody
            card={dialog.card}
            taka={adjustTaka}
            onTakaChange={setAdjustTaka}
            direction={adjustDirection}
            onDirectionChange={setAdjustDirection}
            note={adjustNote}
            onNoteChange={setAdjustNote}
            busy={formBusy}
            onSubmit={() => void submitAdjust()}
          />
        ) : null}
      </Dialog>
    </>
  );
}

function dialogTitle(dialog: DialogState): string {
  switch (dialog?.kind) {
    case "disable":
      return "গিফট কার্ড বন্ধ করুন — Disable gift card";
    case "enable":
      return "গিফট কার্ড আবার চালু করুন — Re-enable gift card";
    case "adjust":
      return "ব্যালেন্স সংশোধন — Adjust balance";
    default:
      return "";
  }
}

function emptyTitle(status: string, q: string): string {
  if (q) return "খোঁজে কোনো কার্ড মেলেনি — No cards match the search";
  if (status) return "এই অবস্থায় কোনো কার্ড নেই — No cards in this state";
  return "কোনো গিফট কার্ড নেই — No gift cards yet";
}

function emptyBody(status: string, q: string): string {
  if (q)
    return "শেষ ৪ সংখ্যা, পুরো কোড বা স্টোরের স্লাগ দিয়ে খুঁজে দেখুন — কোডের অংশ দিয়ে খোঁজা যায় না। (Try the last4, a full code, or the store slug — partial codes do not search.)";
  if (status) return "ফিল্টার বদলে আবার দেখুন। (Change the filters to see more.)";
  return "প্রথম কার্ড ইস্যু হলেই এখানে দেখা যাবে। (Cards appear here once issued.)";
}

// ---------------------------------------------------------------------------
// Summary strip: status chips + the liability split
// ---------------------------------------------------------------------------

function SummaryStrip({
  summary,
  activeStatus,
  onPick,
}: {
  summary: AdminGiftCardList["summary"];
  activeStatus: string;
  onPick: (status: string) => void;
}) {
  const chips: { status: string; label: string; count: number }[] = [
    { status: "", label: "সব কার্ড", count: summary.cards_total },
    { status: "active", label: giftCardStatusLabel("active"), count: summary.active_cards },
    { status: "disabled", label: giftCardStatusLabel("disabled"), count: summary.disabled_cards },
    { status: "expired", label: giftCardStatusLabel("expired"), count: summary.expired_cards },
    { status: "depleted", label: giftCardStatusLabel("depleted"), count: summary.depleted_cards },
  ];
  return (
    <div className="pipeline-row" aria-label="গিফট কার্ড সারাংশ — Gift card summary">
      {chips.map((chip) => (
        <span key={chip.status || "all"} className="pipeline-chip">
          <Button
            size="sm"
            variant={activeStatus === chip.status ? "primary" : "default"}
            onClick={() => onPick(chip.status)}
          >
            {chip.label}: {formatCount(chip.count)}টি
          </Button>
        </span>
      ))}
      <span className="pipeline-chip">
        <Badge tone="brand">
          চলমান দায় (খরচযোগ্য): <PriceTag amountPoisha={summary.outstanding_poisha} />
        </Badge>
      </span>
      <span className="pipeline-chip">
        <Badge tone="danger">
          বন্ধ কার্ডে জমা: <PriceTag amountPoisha={summary.frozen_disabled_poisha} />
        </Badge>
      </span>
      <span className="pipeline-chip">
        <Badge tone="muted">
          মেয়াদোত্তীর্ণে আটকে:{" "}
          <PriceTag amountPoisha={summary.expired_unredeemed_poisha} />
        </Badge>
      </span>
      <span className="pipeline-chip">
        <Badge tone="muted">
          মোট ইস্যু: <PriceTag amountPoisha={summary.initial_total_poisha} /> · মোট
          খরচ: <PriceTag amountPoisha={summary.redeemed_total_poisha} /> · ফেরত:{" "}
          <PriceTag amountPoisha={summary.restored_total_poisha} /> · সংশোধন (নিট):{" "}
          <PriceTag amountPoisha={summary.adjusted_net_poisha} />
        </Badge>
      </span>
    </div>
  );
}

// ---------------------------------------------------------------------------
// One queue card
// ---------------------------------------------------------------------------

function CardRow({
  card,
  conflicted,
  expanded,
  detail,
  detailError,
  detailLoading,
  onToggleDetail,
  onRetryDetail,
  onAction,
}: {
  card: AdminGiftCardListItem;
  conflicted: boolean;
  expanded: boolean;
  detail: AdminGiftCardDetail | null;
  detailError: boolean;
  detailLoading: boolean;
  onToggleDetail: () => void;
  onRetryDetail: () => void;
  onAction: (next: DialogState) => void;
}) {
  return (
    <article className="card">
      <div className="admin-overview-head">
        <h3>
          <code>
            {card.code_prefix}…{card.last4}
          </code>{" "}
          <Badge tone={statusTone(card.status)}>
            {giftCardStatusLabel(card.status)}
          </Badge>
        </h3>
        <div>
          <Button size="sm" onClick={onToggleDetail}>
            {expanded ? "বিস্তারিত লুকান — Hide" : "বিস্তারিত — Details"}
          </Button>{" "}
          <Button
            size="sm"
            onClick={() => onAction({ kind: "adjust", card })}
          >
            ব্যালেন্স সংশোধন — Adjust
          </Button>{" "}
          {card.disabled ? (
            <Button size="sm" onClick={() => onAction({ kind: "enable", card })}>
              চালু করুন — Enable
            </Button>
          ) : (
            <Button
              size="sm"
              variant="danger"
              onClick={() => onAction({ kind: "disable", card })}
            >
              বন্ধ করুন — Disable
            </Button>
          )}
        </div>
      </div>

      <p>
        ব্যালেন্স: <PriceTag amountPoisha={card.balance_poisha} /> / ইস্যু:{" "}
        <PriceTag amountPoisha={card.initial_amount_poisha} /> · নিট খরচ:{" "}
        <PriceTag amountPoisha={card.redeemed_net_poisha} />
      </p>
      <p className="admin-muted">
        স্টোর:{" "}
        <Link href={`/store/${card.store_slug}`}>
          {card.store_name} ({card.store_slug})
        </Link>{" "}
        · মেয়াদ:{" "}
        {card.expires_at ? formatDhakaDateTime(card.expires_at) : "মেয়াদহীন"} ·
        ইস্যু: {formatDhakaDateTime(card.created_at)}
      </p>
      {conflicted ? (
        <p className="payout-warning">
          এই কার্ডের অবস্থা এরই মধ্যে বদলে গেছে — তালিকা হালনাগাদ করা হয়েছে।
          (This card changed state in the meantime — the list has been
          refreshed.)
        </p>
      ) : null}

      {expanded ? (
        <CardDetailView
          detail={detail}
          error={detailError}
          loading={detailLoading}
          onRetry={onRetryDetail}
        />
      ) : null}
    </article>
  );
}

// ---------------------------------------------------------------------------
// The expanded detail: issuance context + ledger + audit history
// ---------------------------------------------------------------------------

function CardDetailView({
  detail,
  error,
  loading,
  onRetry,
}: {
  detail: AdminGiftCardDetail | null;
  error: boolean;
  loading: boolean;
  onRetry: () => void;
}) {
  if (loading) return <Skeleton width="100%" height={120} />;
  if (error) {
    return (
      <div className="admin-error">
        <p>বিস্তারিত লোড করা যায়নি — Couldn&apos;t load the detail.</p>
        <Button size="sm" onClick={onRetry}>
          আবার চেষ্টা করুন — Retry
        </Button>
      </div>
    );
  }
  if (!detail) return null;
  return (
    <div>
      <p className="admin-muted">
        ইস্যুকারী: {detail.issuer_phone_masked ?? "—"}
        {detail.recipient_name ? ` · প্রাপকের লেবেল: ${detail.recipient_name}` : ""}
        {detail.note ? ` · ইস্যুর নোট: ${detail.note}` : ""}
      </p>
      <h4>লেজার — Ledger</h4>
      {detail.ledger.length === 0 ? (
        <p className="admin-muted">কোনো লেনদেন নেই — No movements yet.</p>
      ) : (
        <ul>
          {detail.ledger.map((entry) => (
            <li key={entry.id}>
              {LEDGER_LABELS[entry.kind] ?? entry.kind}:{" "}
              {entry.delta_poisha >= 0 ? "+" : "−"}
              <PriceTag amountPoisha={Math.abs(entry.delta_poisha)} /> · ব্যালেন্স:{" "}
              <PriceTag amountPoisha={entry.balance_after_poisha} /> ·{" "}
              {formatDhakaDateTime(entry.created_at)}
              {entry.order_id ? (
                <>
                  {" "}
                  · অর্ডার:{" "}
                  <Link href={`/admin/orders/${entry.order_id}`}>
                    #{entry.order_id.slice(0, 8)}
                  </Link>
                </>
              ) : null}
              {entry.note ? ` · ${entry.note}` : ""}
            </li>
          ))}
        </ul>
      )}
      {detail.ledger_total > detail.ledger.length ? (
        <p className="admin-muted">
          সর্বশেষ {formatCount(detail.ledger.length)}টি লেনদেন দেখানো হচ্ছে —
          মোট {formatCount(detail.ledger_total)}টি। (Showing the{" "}
          {formatCount(detail.ledger.length)} most recent of{" "}
          {formatCount(detail.ledger_total)} movements.)
        </p>
      ) : null}
      <h4>অডিট ইতিহাস — Admin history</h4>
      {detail.audit_entries.length === 0 ? (
        <p className="admin-muted">
          কোনো অ্যাডমিন পদক্ষেপ নেই — No admin actions on this card.
        </p>
      ) : (
        <ul>
          {detail.audit_entries.map((entry) => (
            <li key={entry.id}>
              {entry.action} · {entry.admin_phone_masked} ·{" "}
              {formatDhakaDateTime(entry.created_at)}
              {entry.detail ? ` · ${auditDetailSummary(entry.detail)}` : ""}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function auditDetailSummary(detail: Record<string, unknown>): string {
  const parts = Object.entries(detail).map(([key, value]) =>
    value === null ? `${key}: —` : `${key}: ${String(value)}`
  );
  return parts.join(" · ");
}

// ---------------------------------------------------------------------------
// Dialog bodies
// ---------------------------------------------------------------------------

function ToggleDialogBody({
  kind,
  card,
  reason,
  onReasonChange,
}: {
  kind: "disable" | "enable";
  card: AdminGiftCardListItem;
  reason: string;
  onReasonChange: (value: string) => void;
}) {
  if (kind === "enable") {
    return (
      <div>
        <p>
          কার্ড <code>{card.code_prefix}…{card.last4}</code> ({card.store_name})
          আবার চালু হবে — কার্ডধারী বকেয়া{" "}
          <PriceTag amountPoisha={card.balance_poisha} /> আবার খরচ করতে পারবেন।
          কার্ডের মেয়াদ শেষ হয়ে থাকলে চালু করলেও খরচ করা যাবে না — চালু করা
          শুধু জমা অবস্থা তোলে, ঘড়ি থামায় না। স্টোর মালিককে জানানো হবে।
        </p>
        <p className="admin-muted">
          (The card becomes spendable again for its remaining balance.
          Enabling lifts the freeze only — an expired card stays expired. The
          store owner will be notified.)
        </p>
      </div>
    );
  }
  return (
    <div>
      <p>
        কার্ড <code>{card.code_prefix}…{card.last4}</code> ({card.store_name})
        বন্ধ হলে কার্ডধারী বকেয়া{" "}
        <PriceTag amountPoisha={card.balance_poisha} /> খরচ করতে পারবেন না।
        ব্যালেন্স মুছে যাবে না — সংরক্ষিত থাকবে, এবং আবার চালু করলেই খরচযোগ্য
        হবে। কার্ডটি মোছা হবে না।
      </p>
      <p>
        <label>
          বন্ধ করার কারণ (আবশ্যক — স্টোর মালিককে পাঠানো হবে)
          <textarea
            value={reason}
            onChange={(e) => onReasonChange(e.target.value)}
            maxLength={MAX_REASON_CHARS}
            rows={3}
            placeholder="যেমন: কোডটি প্রকাশ্যে ছড়িয়ে পড়েছে"
          />
        </label>
      </p>
      <p className="admin-muted">
        (The holder will no longer be able to spend this card. The balance is
        preserved, not deleted, and re-enabling restores it. The reason is
        required: it is written to the audit log and sent to the store owner.)
      </p>
    </div>
  );
}

function AdjustDialogBody({
  card,
  taka,
  onTakaChange,
  direction,
  onDirectionChange,
  note,
  onNoteChange,
  busy,
  onSubmit,
}: {
  card: AdminGiftCardListItem;
  taka: string;
  onTakaChange: (value: string) => void;
  direction: "add" | "remove";
  onDirectionChange: (value: "add" | "remove") => void;
  note: string;
  onNoteChange: (value: string) => void;
  busy: boolean;
  onSubmit: () => void;
}) {
  return (
    <div>
      <p>
        কার্ড <code>{card.code_prefix}…{card.last4}</code> ({card.store_name}) —
        বর্তমান ব্যালেন্স <PriceTag amountPoisha={card.balance_poisha} />।
        সংশোধন ব্যালেন্স শূন্যের নিচে নিতে পারে না; ইস্যুর পরিমাণের উপরেও
        যেতে পারে (সদিচ্ছার টপ-আপ বৈধ)। প্রতিটি সংশোধন লেজার ও অডিটে লেখা হয়
        এবং স্টোর মালিককে জানানো হয়।
      </p>
      <p>
        <label>
          পরিমাণ (টাকা){" "}
          <input
            value={taka}
            onChange={(e) => onTakaChange(e.target.value)}
            inputMode="decimal"
            placeholder="100"
          />
        </label>{" "}
        <label>
          <select
            value={direction}
            onChange={(e) =>
              onDirectionChange(e.target.value === "remove" ? "remove" : "add")
            }
          >
            <option value="add">যোগ — Add</option>
            <option value="remove">বিয়োগ — Remove</option>
          </select>
        </label>
      </p>
      <p>
        <label>
          কারণ (আবশ্যক — reason, required)
          <input
            value={note}
            onChange={(e) => onNoteChange(e.target.value)}
            maxLength={MAX_REASON_CHARS}
          />
        </label>
      </p>
      <p>
        <Button disabled={busy} onClick={onSubmit}>
          {busy ? "হচ্ছে…" : "সংশোধন করুন — Adjust"}
        </Button>
      </p>
    </div>
  );
}
