"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import AdminShell from "@/components/AdminShell";
import { Badge, Button, EmptyState, Skeleton } from "@/components/ui";
import {
  getAdminAuditLog,
  type AdminAuditEntry,
  type AdminAuditSummary,
} from "@/lib/api";
import { formatCount, formatDhakaDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PER_PAGE = 25;

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "newest", label: "সবচেয়ে নতুন — Newest" },
  { value: "oldest", label: "সবচেয়ে পুরনো — Oldest" },
];

/**
 * Where a row's target can be found in the admin app.
 * No admin page accepts an entity-id deep link today
 * (every detail is click-driven in-page state), so
 * these land on the target's LIST page and the row
 * shows the full id to find there — the link never
 * pretends to open the entity itself. `question` has
 * no admin page at all, and rows whose target was
 * deleted (banner/collection/flash-sale/category
 * deletes, media deletes, seller-deleted posts and
 * pages) have nothing to land on: for those, the
 * expanded detail below IS the surviving record.
 */
const TARGET_LIST_LINKS: Record<string, string> = {
  payout: "/admin/payouts",
  store: "/admin/stores",
  product: "/admin/products",
  platform_settings: "/admin/settings",
  return_request: "/admin/returns",
  shipment: "/admin/shipments",
  category: "/admin/categories",
  coupon: "/admin/coupons",
  gift_card: "/admin/gift-cards",
  banner: "/admin/banners",
  collection: "/admin/collections",
  flash_sale: "/admin/flash-sales",
  user: "/admin/users",
  store_post: "/admin/content",
  store_page: "/admin/content",
  product_image: "/admin/media",
  notification: "/admin/notifications",
};

/**
 * Admin audit log, remade (twenty-first surface of
 * the admin remake program). Before the remake this
 * page was an untouched Wave 28 glance: one
 * hand-copied action dropdown, a terminal error
 * state with no retry, browser-timezone timestamps,
 * 8-character target stubs, and detail flattened to
 * one unbounded line. The census behind the remake
 * found the hand-copied filter had already drifted:
 * `product.takedown`, `product.restore` and
 * `shipment.refresh` were written by code and
 * documented in the API module but missing from the
 * page's filter and the README table, so those rows
 * could never be filtered for.
 *
 * What the surface does now, under the census's
 * disciplines: the family chips and the action
 * filter are fed from the domain registry
 * (`AUDIT_ACTIONS`) through the API summary, never a
 * hand-copied list; every filter fails closed on the
 * API (an unregistered action is a 400, not a silent
 * empty page); the acting admin is a masked phone
 * plus their user id, so two admins whose masks
 * collide are still distinguishable; and detail
 * values the writers could not keep clean are
 * masked on this read side only — a broadcast's
 * text, gateway error text, digit runs inside
 * notes/reasons/payment references, storage keys
 * and signed URLs (the stored rows are never
 * rewritten, and the per-target histories on other
 * surfaces keep their own display rules).
 */
export default function AdminAuditPage() {
  return (
    <AdminShell>
      <AuditLog />
    </AdminShell>
  );
}

function detailSummary(detail: Record<string, unknown> | null): string {
  if (!detail) return "—";
  // Nested values (a coupon's before/after terms, a flash
  // sale's per-item changes) render as compact JSON —
  // String(value) would print "[object Object]" and hide
  // exactly the facts those details exist to carry.
  const render = (value: unknown): string =>
    typeof value === "object" && value !== null
      ? JSON.stringify(value)
      : String(value);
  const parts = Object.entries(detail).map(([key, value]) => {
    const rendered = Array.isArray(value)
      ? value.map(render).join(", ")
      : render(value);
    return `${key}: ${rendered}`;
  });
  return parts.length > 0 ? parts.join(" · ") : "—";
}

/** One detail value, rendered readably: objects as a
 * nested key/value list, arrays as a list, scalars as
 * text. The expanded row's full record — for deleted
 * targets this is the only surviving record, so
 * nothing is truncated here. */
function DetailValue({ value }: { value: unknown }) {
  if (value === null || value === undefined) return <>—</>;
  if (Array.isArray(value)) {
    if (value.length === 0) return <>—</>;
    return (
      <ul>
        {value.map((item, index) => (
          <li key={index}>
            <DetailValue value={item} />
          </li>
        ))}
      </ul>
    );
  }
  if (typeof value === "object") {
    const entries = Object.entries(value as Record<string, unknown>);
    if (entries.length === 0) return <>—</>;
    return (
      <ul>
        {entries.map(([key, inner]) => (
          <li key={key}>
            <strong>{key}:</strong> <DetailValue value={inner} />
          </li>
        ))}
      </ul>
    );
  }
  return <>{String(value)}</>;
}

function AuditLog() {
  const { ready, token } = useAuth();
  const searchParams = useSearchParams();
  const [items, setItems] = useState<AdminAuditEntry[] | null>(null);
  const [summary, setSummary] = useState<AdminAuditSummary | null>(null);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [family, setFamily] = useState(
    () => searchParams.get("family") ?? ""
  );
  const [action, setAction] = useState(
    () => searchParams.get("action") ?? ""
  );
  const [targetType, setTargetType] = useState("");
  const [targetId, setTargetId] = useState("");
  const [debouncedTargetId, setDebouncedTargetId] = useState("");
  const [adminId, setAdminId] = useState("");
  const [debouncedAdminId, setDebouncedAdminId] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [sort, setSort] = useState("newest");
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const targetTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const adminTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    if (targetTimer.current) clearTimeout(targetTimer.current);
    targetTimer.current = setTimeout(() => {
      setDebouncedTargetId(targetId.trim());
      setPage(1);
    }, 300);
    return () => {
      if (targetTimer.current) clearTimeout(targetTimer.current);
    };
  }, [targetId]);

  useEffect(() => {
    if (adminTimer.current) clearTimeout(adminTimer.current);
    adminTimer.current = setTimeout(() => {
      setDebouncedAdminId(adminId.trim());
      setPage(1);
    }, 300);
    return () => {
      if (adminTimer.current) clearTimeout(adminTimer.current);
    };
  }, [adminId]);

  const reload = useCallback(async () => {
    if (!token) return;
    setError(null);
    try {
      const list = await getAdminAuditLog(token, {
        page,
        perPage: PER_PAGE,
        action: action || undefined,
        family: family || undefined,
        targetType: targetType || undefined,
        targetId: debouncedTargetId || undefined,
        adminId: debouncedAdminId || undefined,
        from: from || undefined,
        to: to || undefined,
        sort,
      });
      setItems(list.items);
      setSummary(list.summary);
      setTotal(list.total);
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "অডিট লগ লোড করা যায়নি — Load failed"
      );
    }
  }, [
    token,
    page,
    action,
    family,
    targetType,
    debouncedTargetId,
    debouncedAdminId,
    from,
    to,
    sort,
  ]);

  useEffect(() => {
    void reload();
  }, [reload]);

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
          অডিট লগ দেখতে <Link href="/login">সাইন ইন করুন — Sign in</Link>।
        </p>
      </main>
    );
  }

  const pageCount = Math.max(1, Math.ceil(total / PER_PAGE));
  const actionOptions = (summary?.by_action ?? []).filter(
    (entry) => family === "" || entry.family === family
  );

  function familyLabel(value: string): string {
    const found = (summary?.by_family ?? []).find(
      (entry) => entry.family === value
    );
    return found ? `${found.label_bn} — ${found.label_en}` : value;
  }

  return (
    <main>
      <h1>অডিট লগ — Audit log</h1>
      {error && (
        <p role="alert">
          {error}{" "}
          <Button size="sm" onClick={() => void reload()}>
            আবার চেষ্টা — Retry
          </Button>
        </p>
      )}

      <p>
        <small>
          প্রতিটি সারি একটি সম্পন্ন অ্যাডমিন কাজ — লগটি কাজের নিজের
          ট্রানজ্যাকশনেই লেখা হয়, তাই এখানে থাকা মানেই কাজটি সত্যিই
          হয়েছে। লগটি শুধু যোগ হয় (append-only): কোনো সারি বদলানো
          বা মোছা যায় না। বিবরণে গোপন মান থাকে না; কিছু মান এই
          পৃষ্ঠায় মাস্ক করে দেখানো হয় — সম্প্রচারের লেখা, গেটওয়ের
          ত্রুটির লেখা, নোট/কারণ/পেমেন্ট রেফারেন্সের ভেতরের লম্বা
          সংখ্যার ধারা, স্টোরেজ কী ও স্বাক্ষরিত URL — সংরক্ষিত
          সারি কখনো বদলানো হয় না। তারিখের ফিল্টার ঢাকার ক্যালেন্ডার
          দিন ধরে গণনা হয়। (Every row is a committed admin action,
          written in the action's own transaction. The log is
          append-only. Some detail values are masked on this page
          only; stored rows are never rewritten. Date filters use
          Asia/Dhaka calendar days.)
        </small>
      </p>

      <p className="content-summary-chips">
        <button
          type="button"
          className={family === "" ? "chip chip-active" : "chip"}
          aria-pressed={family === ""}
          onClick={() => {
            setFamily("");
            setPage(1);
          }}
        >
          সব — All
          {summary ? ` · ${formatCount(summary.total)}` : ""}
        </button>
        {(summary?.by_family ?? []).map((entry) => (
          <button
            key={entry.family}
            type="button"
            className={family === entry.family ? "chip chip-active" : "chip"}
            aria-pressed={family === entry.family}
            onClick={() => {
              setFamily(entry.family);
              setAction((current) => {
                const info = (summary?.by_action ?? []).find(
                  (candidate) => candidate.action === current
                );
                return info && info.family !== entry.family ? "" : current;
              });
              setPage(1);
            }}
          >
            {entry.label_bn} — {entry.label_en} · {formatCount(entry.total)}
          </button>
        ))}
      </p>

      <p>
        <label>
          অ্যাকশন — Action{" "}
          <select
            value={action}
            onChange={(event) => {
              setAction(event.target.value);
              setPage(1);
            }}
          >
            <option value="">সব অ্যাকশন — All actions</option>
            {actionOptions.map((entry) => (
              <option key={entry.action} value={entry.action}>
                {entry.label_bn} — {entry.label_en} ·{" "}
                {formatCount(entry.total)}
              </option>
            ))}
          </select>
        </label>{" "}
        <label>
          টার্গেটের ধরন — Target type{" "}
          <select
            value={targetType}
            onChange={(event) => {
              setTargetType(event.target.value);
              setPage(1);
            }}
          >
            <option value="">সব ধরন — All types</option>
            {(summary?.by_target_type ?? []).map((entry) => (
              <option key={entry.target_type} value={entry.target_type}>
                {entry.target_type} · {formatCount(entry.total)}
              </option>
            ))}
          </select>
        </label>{" "}
        <label>
          ক্রম — Sort{" "}
          <select
            value={sort}
            onChange={(event) => {
              setSort(event.target.value);
              setPage(1);
            }}
          >
            {SORT_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>
      </p>
      <p>
        <label>
          টার্গেট আইডি — Target id{" "}
          <input
            value={targetId}
            onChange={(event) => setTargetId(event.target.value)}
            placeholder="সম্পূর্ণ আইডি — full id"
          />
        </label>{" "}
        <label>
          অ্যাডমিনের আইডি — Admin id{" "}
          <input
            value={adminId}
            onChange={(event) => setAdminId(event.target.value)}
            placeholder="ব্যবহারকারী আইডি — user id"
          />
        </label>{" "}
        <label>
          থেকে — From{" "}
          <input
            type="date"
            value={from}
            onChange={(event) => {
              setFrom(event.target.value);
              setPage(1);
            }}
          />
        </label>{" "}
        <label>
          পর্যন্ত — To{" "}
          <input
            type="date"
            value={to}
            onChange={(event) => {
              setTo(event.target.value);
              setPage(1);
            }}
          />
        </label>
      </p>

      {items === null ? (
        <div aria-label="লোড হচ্ছে — Loading">
          <Skeleton height={28} />
          <Skeleton height={28} />
          <Skeleton height={28} />
        </div>
      ) : items.length === 0 ? (
        <EmptyState title="কিছু পাওয়া যায়নি — Nothing here">
          <p>
            এই ফিল্টারে কোনো অডিট এন্ট্রি নেই। (No audit entries match
            this filter.)
          </p>
        </EmptyState>
      ) : (
        <ul className="content-list">
          {items.map((entry) => {
            const expanded = expandedId === entry.id;
            const listLink = TARGET_LIST_LINKS[entry.target_type];
            return (
              <li key={entry.id}>
                <strong>
                  {entry.action_label_bn} — {entry.action_label_en}
                </strong>{" "}
                <Badge tone="muted">{familyLabel(entry.family)}</Badge>
                <br />
                <small>
                  {entry.admin_phone_masked} · আইডি — id:{" "}
                  {entry.admin_user_id.slice(0, 8)}… ·{" "}
                  {formatDhakaDateTime(entry.created_at)} ·{" "}
                  <code>{entry.action}</code>
                </small>
                <br />
                <small>
                  টার্গেট — Target: {entry.target_type}
                  {entry.target_id ? <> · {entry.target_id}</> : " · —"}
                </small>
                <br />
                <small>{detailSummary(entry.detail)}</small>
                <br />
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() =>
                    setExpandedId(expanded ? null : entry.id)
                  }
                >
                  {expanded
                    ? "বন্ধ করুন — Close"
                    : "বিস্তারিত — Detail"}
                </Button>
                {expanded && (
                  <div className="content-detail">
                    <p>
                      <small>
                        অ্যাকশন — Action: <code>{entry.action}</code> ·
                        পরিবার — Family: {familyLabel(entry.family)} ·
                        অ্যাডমিন — Admin: {entry.admin_phone_masked} (
                        {entry.admin_user_id}) · সময় — Time:{" "}
                        {formatDhakaDateTime(entry.created_at)}
                      </small>
                    </p>
                    <p>
                      <small>
                        টার্গেট — Target: {entry.target_type}
                        {entry.target_id ? <> · {entry.target_id}</> : ""}
                        {listLink && (
                          <>
                            {" · "}
                            <Link href={listLink}>
                              সম্পর্কিত তালিকা — Related list
                            </Link>{" "}
                            (তালিকায় আইডিটি খুঁজুন — find this id on
                            the list page)
                          </>
                        )}
                      </small>
                    </p>
                    {entry.detail ? (
                      <ul>
                        {Object.entries(entry.detail).map(([key, value]) => (
                          <li key={key}>
                            <strong>{key}:</strong>{" "}
                            <DetailValue value={value} />
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p>
                        <small>বিবরণ নেই — No detail recorded.</small>
                      </p>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}

      <p>
        মোট — Total {formatCount(total)} · পৃষ্ঠা — Page {page}/
        {formatCount(pageCount)}{" "}
        <Button
          size="sm"
          disabled={page <= 1}
          onClick={() => setPage((current) => Math.max(1, current - 1))}
        >
          ← আগের — Previous
        </Button>{" "}
        <Button
          size="sm"
          disabled={page >= pageCount}
          onClick={() =>
            setPage((current) => Math.min(pageCount, current + 1))
          }
        >
          পরের — Next →
        </Button>
      </p>
    </main>
  );
}
