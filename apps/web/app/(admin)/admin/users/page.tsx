"use client";

import {
  Suspense,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { useSearchParams } from "next/navigation";
import AdminShell from "@/components/AdminShell";
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import {
  ApiCallError,
  getAdminUser,
  getMe,
  listAdminUsers,
  planLabel,
  riskLevelLabel,
  setUserAdmin,
  storeStatusLabel,
  userRoleLabel,
  type AdminUser,
  type AdminUserDetail,
  type AdminUserList,
  type AdminUserSort,
} from "@/lib/api";
import { formatBdt, formatCount, formatDhakaDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

const ROLE_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব ভূমিকা — All roles" },
  { value: "buyer", label: "ক্রেতা — Buyer" },
  { value: "seller", label: "বিক্রেতা — Seller" },
];

const ADMIN_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সবাই — Everyone" },
  { value: "true", label: "শুধু অ্যাডমিন — Admins only" },
  { value: "false", label: "অ্যাডমিন নয় — Non-admins" },
];

const STORE_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সবাই — Everyone" },
  { value: "true", label: "স্টোর আছে — Has a store" },
  { value: "false", label: "স্টোর নেই — No store" },
];

const RISK_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব ঝুঁকি — All risk levels" },
  { value: "requires_advance", label: "অগ্রিম বাধ্যতামূলক — Advance forced" },
];

const SORT_OPTIONS: { value: AdminUserSort; label: string }[] = [
  { value: "newest", label: "সবচেয়ে নতুন আগে — Newest first" },
  { value: "oldest", label: "সবচেয়ে পুরনো আগে — Oldest first" },
];

const VALID_RISKS = ["requires_advance"];

/**
 * Admin users — the account oversight queue, remade after
 * the surface analysis of the admin remake program (tenth
 * surface). The surface's rules, and what the API
 * guarantees behind them:
 *
 * - The phone is MASKED everywhere, list and detail alike.
 *   The account phone is the login credential itself (the
 *   platform's only authentication factor); no decision on
 *   this page is executed BY phone — the flag toggle takes
 *   the user id — so there is no reveal, by design.
 * - Search is phone-disciplined: an exact phone in any
 *   typed form (local, +880…, Bengali digits) or a user-id
 *   prefix. There is deliberately NO substring search (it
 *   would be an oracle for enumerating accounts) and no
 *   name search (users have no name of their own on file).
 * - Roles are derived, never one badge: a user can be
 *   buyer, seller (store owner or member) and admin at
 *   once, and the card shows each leg that applies.
 * - The risk block is the Wave 17 COD shield made visible:
 *   the same domain verdict checkout enforces — the summary
 *   counts the forced-advance population and the risk
 *   filter lists exactly it.
 * - The ONE write is the admin-flag toggle that has
 *   existed since Wave 10 (canon: the FIRST admin is
 *   SQL-only; admins may toggle OTHER users). It runs
 *   behind a dialog, is audited in the same transaction
 *   (user.set_admin / user.unset_admin), refuses no-ops
 *   with a 409 — this page freezes the row and reloads —
 *   and can never touch your own row. There is no user
 *   ban/suspend concept on the platform, so none is
 *   offered here.
 */
export default function AdminUsersPage() {
  return (
    <AdminShell>
      <Suspense fallback={<p>লোড হচ্ছে…</p>}>
        <Users />
      </Suspense>
    </AdminShell>
  );
}

type DialogState =
  | { kind: "promote"; user: AdminUser }
  | { kind: "demote"; user: AdminUser }
  | null;

function Users() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const initialRisk = (() => {
    const param = searchParams.get("risk") ?? "";
    return VALID_RISKS.includes(param) ? param : "";
  })();

  const [role, setRole] = useState("");
  const [isAdmin, setIsAdmin] = useState("");
  const [hasStore, setHasStore] = useState("");
  const [risk, setRisk] = useState(initialRisk);
  const [sort, setSort] = useState<AdminUserSort>("newest");
  const [qInput, setQInput] = useState("");
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);
  const [myId, setMyId] = useState<string | null>(null);

  const [list, setList] = useState<AdminUserList | null>(null);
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
  const [detail, setDetail] = useState<AdminUserDetail | null>(null);
  const [detailError, setDetailError] = useState(false);
  const [loadingDetailId, setLoadingDetailId] = useState<string | null>(null);

  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [formBusy, setFormBusy] = useState(false);

  // Whose row is mine: the toggle is never offered on it
  // (the API refuses self-changes with a 400 anyway).
  useEffect(() => {
    if (!token) return;
    let cancelled = false;
    getMe(token)
      .then((me) => {
        if (!cancelled) setMyId(me.id);
      })
      .catch(() => {
        // The list still loads; only the self-row guard is lost.
      });
    return () => {
      cancelled = true;
    };
  }, [token]);

  // Debounced search: typing filters after a short pause;
  // the input itself never waits on the network.
  useEffect(() => {
    const timer = setTimeout(() => {
      setQ(qInput.trim());
      setPage(1);
    }, 300);
    return () => clearTimeout(timer);
  }, [qInput]);

  /** Whether any list load has ever succeeded — decides
   * stale-banner vs full error on a failed load. */
  const hasDataRef = useRef(false);

  const load = useCallback(async () => {
    if (!token) return;
    try {
      const next = await listAdminUsers(token, {
        q: q || undefined,
        role: role || undefined,
        is_admin: isAdmin || undefined,
        has_store: hasStore || undefined,
        risk: risk || undefined,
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
  }, [token, role, isAdmin, hasStore, risk, q, sort, page, tick]);

  useEffect(() => {
    void load();
  }, [load]);

  const reload = useCallback(() => setTick((value) => value + 1), []);

  function changeFilter(setter: (value: string) => void, value: string) {
    setter(value);
    setPage(1);
  }

  function changeSort(value: AdminUserSort) {
    setSort(value);
    setPage(1);
  }

  /** Summary-chip navigation: each chip drives ONE filter
   * dimension; "all" clears them. */
  function pickChip(kind: "all" | "admins" | "owners" | "risk") {
    if (kind === "all") {
      setIsAdmin("");
      setHasStore("");
      setRisk("");
    } else if (kind === "admins") {
      setIsAdmin(isAdmin === "true" ? "" : "true");
    } else if (kind === "owners") {
      setHasStore(hasStore === "true" ? "" : "true");
    } else {
      setRisk(risk === "requires_advance" ? "" : "requires_advance");
    }
    setPage(1);
  }

  async function loadDetail(id: string) {
    if (!token) return;
    setLoadingDetailId(id);
    setDetailError(false);
    try {
      const next = await getAdminUser(token, id);
      setDetail(next);
    } catch {
      setDetailError(true);
    } finally {
      setLoadingDetailId(null);
    }
  }

  async function toggleDetail(user: AdminUser) {
    if (expandedId === user.id) {
      setExpandedId(null);
      setDetail(null);
      return;
    }
    setExpandedId(user.id);
    setDetail(null);
    await loadDetail(user.id);
  }

  async function refetchDetail(id: string) {
    if (!token || expandedId !== id) return;
    try {
      setDetail(await getAdminUser(token, id));
    } catch {
      setDetailError(true);
    }
  }

  function openDialog(kind: "promote" | "demote", user: AdminUser) {
    setDialog({ kind, user });
    setDialogError(null);
  }

  function closeDialog() {
    if (formBusy) return;
    setDialog(null);
    setDialogError(null);
  }

  async function confirmDialog() {
    if (!token || !dialog) return;
    const { kind, user } = dialog;
    setFormBusy(true);
    setDialogError(null);
    try {
      await setUserAdmin(token, user.id, kind === "promote");
      setDialog(null);
      setNotice(
        kind === "promote"
          ? "অ্যাডমিন করা হয়েছে — পরিবর্তনটি অডিট লগে লেখা হয়েছে। (Admin granted — the change is in the audit log.)"
          : "অ্যাডমিন সরানো হয়েছে — পরিবর্তনটি অডিট লগে লেখা হয়েছে। (Admin removed — the change is in the audit log.)"
      );
      setPageError(null);
      await load();
      await refetchDetail(user.id);
    } catch (err) {
      if (err instanceof ApiCallError && err.status === 409) {
        // No-op toggle: the flag already holds the target
        // value (someone else moved it, or this row went
        // stale). Freeze the row, refetch, and keep the
        // server's message visible.
        setDialog(null);
        setConflictedIds((prev) => new Set(prev).add(user.id));
        setPageError(err.message);
        await load();
      } else {
        setDialogError(
          err instanceof Error ? err.message : "ফ্ল্যাগ বদলানো যায়নি।"
        );
      }
    } finally {
      setFormBusy(false);
    }
  }

  const totalPages = list ? Math.max(1, Math.ceil(list.total / PAGE_LIMIT)) : 1;

  return (
    <>
      <div className="admin-overview-head">
        <div>
          <h2>ব্যবহারকারী — Users</h2>
          <p className="admin-muted">
            সর্বশেষ হালনাগাদ: {asOf ? formatDhakaDateTime(asOf) : "—"} (ঢাকা সময়)
          </p>
        </div>
        <Button onClick={reload}>↻ হালনাগাদ করুন — Refresh</Button>
      </div>

      {list ? (
        <SummaryStrip
          summary={list.summary}
          isAdmin={isAdmin}
          hasStore={hasStore}
          risk={risk}
          onPick={pickChip}
        />
      ) : null}

      <div className="payout-controls">
        <label>
          ভূমিকা — Role
          <select
            value={role}
            onChange={(e) => changeFilter(setRole, e.target.value)}
          >
            {ROLE_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          অ্যাডমিন — Admin
          <select
            value={isAdmin}
            onChange={(e) => changeFilter(setIsAdmin, e.target.value)}
          >
            {ADMIN_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          স্টোর — Store
          <select
            value={hasStore}
            onChange={(e) => changeFilter(setHasStore, e.target.value)}
          >
            {STORE_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          ঝুঁকি — Risk
          <select
            value={risk}
            onChange={(e) => changeFilter(setRisk, e.target.value)}
          >
            {RISK_FILTERS.map((f) => (
              <option key={f.value} value={f.value}>
                {f.label}
              </option>
            ))}
          </select>
        </label>
        <label>
          সাজানো — Sort
          <select
            value={sort}
            onChange={(e) => changeSort(e.target.value as AdminUserSort)}
          >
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
            placeholder="পুরো ফোন নম্বর বা আইডির শুরু"
          />
        </label>
      </div>
      <p className="admin-muted">
        খোঁজ শুধু পুরো ফোন নম্বরে (যেকোনো রূপে: 01…, +880…, বাংলা সংখ্যা) বা
        ব্যবহারকারী-আইডির শুরুতে মেলে — আংশিক নম্বরে খোঁজ হয় না। (Search matches
        a full phone number in any form, or a user-id prefix — never a partial
        number.)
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
          <p>ব্যবহারকারী লোড করা যায়নি — Couldn&apos;t load users.</p>
          <Button size="sm" onClick={reload}>
            আবার চেষ্টা করুন — Retry
          </Button>
        </div>
      ) : null}

      {list && list.items.length === 0 ? (
        <EmptyState title={emptyTitle(risk, q)}>
          <p>{emptyBody(risk, q)}</p>
        </EmptyState>
      ) : null}

      {list ? (
        <div className="queue-list">
          {list.items.map((user) => (
            <UserCard
              key={user.id}
              user={user}
              isSelf={myId !== null && user.id === myId}
              conflicted={conflictedIds.has(user.id)}
              expanded={expandedId === user.id}
              detail={expandedId === user.id ? detail : null}
              detailError={expandedId === user.id && detailError}
              detailLoading={loadingDetailId === user.id}
              onToggleDetail={() => void toggleDetail(user)}
              onRetryDetail={() => void loadDetail(user.id)}
              onAction={(kind) => openDialog(kind, user)}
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
        title={
          dialog?.kind === "promote"
            ? "অ্যাডমিন করুন — Make admin"
            : "অ্যাডমিন সরান — Remove admin"
        }
        variant={dialog?.kind === "demote" ? "danger" : "default"}
        onConfirm={() => void confirmDialog()}
        confirmLabel={
          dialog?.kind === "promote"
            ? "অ্যাডমিন করুন — Make admin"
            : "অ্যাডমিন সরান — Remove admin"
        }
        busy={formBusy}
        error={dialogError}
      >
        {dialog ? (
          <FlagDialogBody kind={dialog.kind} user={dialog.user} />
        ) : null}
      </Dialog>
    </>
  );
}

function emptyTitle(risk: string, q: string): string {
  if (q) return "খোঁজে কোনো ব্যবহারকারী মেলেনি — No users match the search";
  if (risk === "requires_advance")
    return "কারও অগ্রিম বাধ্যতামূলক নয় — No advance-forced buyers";
  return "কোনো ব্যবহারকারী নেই — No users yet";
}

function emptyBody(risk: string, q: string): string {
  if (q)
    return "পুরো ফোন নম্বর বা আইডির শুরু দিয়ে খুঁজে দেখুন — আংশিক নম্বরে খোঁজ হয় না। (Try the full phone number or an id prefix — partial numbers never match.)";
  if (risk === "requires_advance")
    return "ঝুঁকি-শিল্ড এখন কাউকে অগ্রিম দিতে বাধ্য করছে না। (The risk shield is not forcing an advance on anyone right now.)";
  return "প্রথম ব্যবহারকারী যোগ দিলেই এখানে দেখা যাবে। (Users appear here once they join.)";
}

// ---------------------------------------------------------------------------
// Summary strip: the whole platform, chip = filter
// ---------------------------------------------------------------------------

function SummaryStrip({
  summary,
  isAdmin,
  hasStore,
  risk,
  onPick,
}: {
  summary: AdminUserList["summary"];
  isAdmin: string;
  hasStore: string;
  risk: string;
  onPick: (kind: "all" | "admins" | "owners" | "risk") => void;
}) {
  return (
    <div className="pipeline-row" aria-label="ব্যবহারকারী সারাংশ — User summary">
      <span className="pipeline-chip">
        <Button
          size="sm"
          variant={
            isAdmin === "" && hasStore === "" && risk === ""
              ? "primary"
              : "default"
          }
          onClick={() => onPick("all")}
        >
          সব ব্যবহারকারী: {formatCount(summary.total_users)}জন
        </Button>
      </span>
      <span className="pipeline-chip">
        <Button
          size="sm"
          variant={isAdmin === "true" ? "primary" : "default"}
          onClick={() => onPick("admins")}
        >
          অ্যাডমিন: {formatCount(summary.admins)}জন
        </Button>
      </span>
      <span className="pipeline-chip">
        <Button
          size="sm"
          variant={hasStore === "true" ? "primary" : "default"}
          onClick={() => onPick("owners")}
        >
          স্টোর মালিক: {formatCount(summary.store_owners)}জন
        </Button>
      </span>
      <span className="pipeline-chip">
        <Button
          size="sm"
          variant={risk === "requires_advance" ? "primary" : "default"}
          onClick={() => onPick("risk")}
        >
          অগ্রিম বাধ্যতামূলক (ঝুঁকি): {formatCount(summary.risk_requires_advance)}
          জন
        </Button>
      </span>
      <span className="pipeline-chip">
        <Badge tone="muted">
          আজ নতুন: {formatCount(summary.new_today)}জন · গত ৭ দিনে:{" "}
          {formatCount(summary.new_last_7d)}জন
        </Badge>
      </span>
    </div>
  );
}

// ---------------------------------------------------------------------------
// One queue card
// ---------------------------------------------------------------------------

function UserCard({
  user,
  isSelf,
  conflicted,
  expanded,
  detail,
  detailError,
  detailLoading,
  onToggleDetail,
  onRetryDetail,
  onAction,
}: {
  user: AdminUser;
  isSelf: boolean;
  conflicted: boolean;
  expanded: boolean;
  detail: AdminUserDetail | null;
  detailError: boolean;
  detailLoading: boolean;
  onToggleDetail: () => void;
  onRetryDetail: () => void;
  onAction: (kind: "promote" | "demote") => void;
}) {
  const isSeller = user.store_count > 0 || user.role === "seller";
  return (
    <article className="payout-card">
      <div className="payout-card-head">
        <div>
          <p>
            <strong>{user.phone_masked}</strong>{" "}
            <span className="admin-muted">
              {user.name ?? "নাম দেওয়া হয়নি — no name on file"}
            </span>
          </p>
          <p className="payout-card-meta">
            যোগ দিয়েছেন: {formatDhakaDateTime(user.created_at)} · অর্ডার{" "}
            {formatCount(user.order_count)}টি · স্টোর {formatCount(user.store_count)}
            টি
          </p>
        </div>
        <div className="payout-card-actions">
          {user.is_admin ? <Badge tone="brand">অ্যাডমিন — Admin</Badge> : null}
          {isSeller ? (
            <Badge tone="accent">{userRoleLabel("seller")}</Badge>
          ) : (
            <Badge tone="muted">{userRoleLabel("buyer")}</Badge>
          )}
          {user.risk_level !== "low" ? (
            <Badge tone={user.risk_level === "high" ? "danger" : "accent"}>
              {riskLevelLabel(user.risk_level)}
              {user.requires_advance ? " · অগ্রিম বাধ্যতামূলক" : ""}
            </Badge>
          ) : null}
        </div>
      </div>

      <div className="payout-card-actions">
        <Button size="sm" onClick={onToggleDetail}>
          {expanded ? "বিস্তারিত লুকান — Hide detail" : "বিস্তারিত — Detail"}
        </Button>
        {isSelf ? (
          <span className="admin-muted">আপনি নিজে — This is you</span>
        ) : user.is_admin ? (
          <Button
            size="sm"
            variant="danger"
            disabled={conflicted}
            onClick={() => onAction("demote")}
          >
            অ্যাডমিন সরান — Remove admin
          </Button>
        ) : (
          <Button
            size="sm"
            disabled={conflicted}
            onClick={() => onAction("promote")}
          >
            অ্যাডমিন করুন — Make admin
          </Button>
        )}
      </div>

      {expanded ? (
        <div className="payout-detail">
          {detailLoading ? (
            <>
              <Skeleton width="100%" height={18} />
              <Skeleton width="100%" height={18} />
              <Skeleton width="100%" height={18} />
            </>
          ) : detailError ? (
            <div>
              <p role="alert" className="admin-error">
                বিস্তারিত লোড করা যায়নি — Couldn&apos;t load the detail.
              </p>
              <Button size="sm" onClick={onRetryDetail}>
                আবার চেষ্টা করুন — Retry
              </Button>
            </div>
          ) : detail ? (
            <DetailBody detail={detail} />
          ) : null}
        </div>
      ) : null}
    </article>
  );
}

function DetailBody({ detail }: { detail: AdminUserDetail }) {
  const risk = detail.risk;
  return (
    <div>
      <h4>কার্যকলাপ — Activity</h4>
      <ul className="admin-plain-list">
        <li>
          অর্ডার: {formatCount(detail.activity.orders_total)}টি (বাতিল{" "}
          {formatCount(detail.activity.orders_cancelled)}টি) · সাব-অর্ডার:{" "}
          {formatCount(detail.activity.sub_orders)}টি
        </li>
        <li>
          মোট কেনাকাটা (বাতিল ছাড়া): {formatBdt(detail.activity.spend_gmv_poisha)}{" "}
          · ডেলিভার্ড: {formatBdt(detail.activity.delivered_spend_poisha)}
        </li>
        <li>
          লয়্যালটি পয়েন্ট: {formatCount(detail.loyalty.available_points)}টি
          ব্যবহারযোগ্য · মোট অর্জিত {formatCount(detail.loyalty.lifetime_earned)} ·
          খরচ {formatCount(detail.loyalty.lifetime_redeemed)}
        </li>
      </ul>

      <h4>ঝুঁকি — COD risk shield</h4>
      <ul className="admin-plain-list">
        <li>
          মাত্রা: {riskLevelLabel(risk.risk_level)}
          {risk.requires_advance
            ? " · প্রতিটি COD অর্ডারে অগ্রিম বাধ্যতামূলক"
            : " · অগ্রিম বাধ্যতামূলক নয়"}
        </li>
        <li>
          ডেলিভার্ড {formatCount(risk.delivered)}টি · ফেরত (RTO){" "}
          {formatCount(risk.returned_rto)}টি · ক্রেতার বাতিল{" "}
          {formatCount(risk.buyer_cancelled)}টি · ফেরতের হার{" "}
          {(risk.return_rate_bps / 100).toFixed(1)}%
        </li>
      </ul>

      <h4>স্টোর — Stores</h4>
      {detail.stores_owned.length === 0 && detail.memberships.length === 0 ? (
        <p className="payout-card-meta">কোনো স্টোর নেই — মালিকও নন, সদস্যও নন।</p>
      ) : (
        <ul className="admin-plain-list">
          {detail.stores_owned.map((store) => (
            <li key={store.store_id}>
              {store.store_name} ({store.store_slug}) — মালিক ·{" "}
              {storeStatusLabel(store.status)} · {planLabel(store.plan)}
            </li>
          ))}
          {detail.memberships.map((member) => (
            <li key={member.store_id}>
              {member.store_name} ({member.store_slug}) — সদস্য (
              {member.role}) · {storeStatusLabel(member.status)}
            </li>
          ))}
        </ul>
      )}

      <h4>অ্যাকাউন্ট — Account</h4>
      <ul className="admin-plain-list">
        <li>
          API কী: {formatCount(detail.api_keys.total)}টি (চালু{" "}
          {formatCount(detail.api_keys.active)} · মেয়াদোত্তীর্ণ{" "}
          {formatCount(detail.api_keys.expired)} · বাতিল{" "}
          {formatCount(detail.api_keys.revoked)})
          {detail.api_keys.last_used_at
            ? ` · শেষ ব্যবহার: ${formatDhakaDateTime(detail.api_keys.last_used_at)}`
            : ""}
        </li>
        <li>
          নোটিফিকেশন: {formatCount(detail.notifications.total)}টি (অপঠিত{" "}
          {formatCount(detail.notifications.unread)}টি)
        </li>
        <li>
          সংরক্ষিত ঠিকানা: {formatCount(detail.addresses.count)}টি
          {detail.addresses.has_default ? " · ডিফল্ট ঠিকানা আছে" : ""}
        </li>
        <li>
          উইশলিস্ট: {formatCount(detail.engagement.wishlist_count)}টি · রিভিউ:{" "}
          {formatCount(detail.engagement.reviews_count)}টি · প্রশ্ন:{" "}
          {formatCount(detail.engagement.questions_count)}টি (উত্তর হয়নি{" "}
          {formatCount(detail.engagement.unanswered_questions)}টি)
        </li>
      </ul>

      <h4>অডিট ইতিহাস — Audit history</h4>
      {detail.audit_entries.length === 0 ? (
        <p className="payout-card-meta">
          এই ব্যবহারকারীর ওপর কোনো অ্যাডমিন সিদ্ধান্তের রেকর্ড নেই।
        </p>
      ) : (
        <ul className="admin-plain-list">
          {detail.audit_entries.map((entry) => (
            <li key={entry.id}>
              {entry.action} · {entry.admin_phone_masked} ·{" "}
              {formatDhakaDateTime(entry.created_at)}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Dialog body: honest consequences, stated before the click
// ---------------------------------------------------------------------------

function FlagDialogBody({
  kind,
  user,
}: {
  kind: "promote" | "demote";
  user: AdminUser;
}) {
  if (kind === "promote") {
    return (
      <div>
        <p>
          <strong>{user.phone_masked}</strong> পূর্ণ অ্যাডমিন হবেন।
        </p>
        <ul className="admin-plain-list">
          <li>
            সঙ্গে সঙ্গে সব অ্যাডমিন সারফেস, সেটিংস ও পে-আউট সিদ্ধান্তে পূর্ণ
            প্রবেশাধিকার পাবেন।
          </li>
          <li>
            পরিবর্তনটি আপনার নামে অডিট লগে লেখা হবে (user.set_admin)।
          </li>
          <li>
            নতুন অ্যাডমিন অন্য ব্যবহারকারীদের ফ্ল্যাগ বদলাতে পারবেন — কিন্তু
            নিজেরটা কখনোই নয়।
          </li>
          <li>
            মনে রাখুন: প্রথম অ্যাডমিন শুধু SQL দিয়ে হয়; এই বোতাম শুধু
            বিদ্যমান ব্যবহারকারীদের ক্ষেত্রে কাজ করে।
          </li>
        </ul>
      </div>
    );
  }
  return (
    <div>
      <p>
        <strong>{user.phone_masked}</strong>-এর অ্যাডমিন অধিকার সরে যাবে।
      </p>
      <ul className="admin-plain-list">
        <li>
          পরের অনুরোধ থেকেই সব অ্যাডমিন সারফেসে প্রবেশ বন্ধ হয়ে যাবে
          (প্রতিটি অনুরোধে ফ্ল্যাগ নতুন করে যাচাই হয়)।
        </li>
        <li>ক্রেতা/বিক্রেতা হিসেবে অ্যাকাউন্ট, অর্ডার ও স্টোর অপরিবর্তিত থাকবে।</li>
        <li>পরিবর্তনটি আপনার নামে অডিট লগে লেখা হবে (user.unset_admin)।</li>
        <li>
          প্ল্যাটফর্ম কখনো অ্যাডমিনশূন্য হতে পারবে না — শেষ অ্যাডমিন থাকলে API
          এই পরিবর্তন আটকে দেবে।
        </li>
      </ul>
    </div>
  );
}
