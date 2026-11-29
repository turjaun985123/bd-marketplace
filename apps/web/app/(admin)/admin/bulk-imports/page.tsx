"use client";

import { Fragment, useCallback, useEffect, useState } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import AdminShell from "@/components/AdminShell";
import {
  getAdminBulkImportDetail,
  getAdminBulkImports,
  type AdminBulkImportDetail,
  type AdminBulkImportEntry,
  type AdminBulkImportList,
  type AdminBulkImportListParams,
  type BulkRowOutcome,
} from "@/lib/api";
import { formatCount, formatDhakaDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";
import { Badge, Button, EmptyState, Skeleton } from "@/components/ui";

const PER_PAGE = 25;

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "newest", label: "সবচেয়ে নতুন — Newest" },
  { value: "oldest", label: "সবচেয়ে পুরনো — Oldest" },
];

const ACTION_LABELS: Record<BulkRowOutcome["action"], string> = {
  created: "তৈরি — Created",
  updated: "আপডেট — Updated",
  error: "ত্রুটি — Error",
  would_create: "তৈরি হতো — Would create",
  would_update: "আপডেট হতো — Would update",
};

const ACTION_TONES: Record<BulkRowOutcome["action"], "brand" | "accent" | "danger" | "muted"> = {
  created: "brand",
  updated: "accent",
  error: "danger",
  would_create: "muted",
  would_update: "muted",
};

/**
 * Admin bulk-import activity, remade (twenty-third
 * surface of the admin remake program). Before the
 * remake this page was an untouched Wave 57 glance: a
 * bare 100-row array summed in the browser, whose
 * headline verb ("তৈরি হয়েছে" — were created) counted
 * dry-run previews as products, in the browser's
 * timezone, with a terminal error state — and the API
 * behind it had no detail route at all, so the one
 * question this surface exists for ("why does this
 * store's sheet keep failing?") could not be answered:
 * the only report handler is the seller's, judged by
 * store membership, and a platform admin got a 404.
 *
 * What the surface does now: the summary is computed
 * server-side over the whole queue (created/updated
 * over REAL runs only, so a preview never counts as a
 * product again); filters fail closed on the API; each
 * run expands to its full per-row report — masked on
 * the API read side (a phone pasted into a numeric
 * cell rides the parser's error echo, so digit runs
 * are phone-masked there; the sku stays verbatim as
 * the correlation key, and the seller's own copy is
 * never touched); image-attach failures get their own
 * count, because a run whose every image failed still
 * shows zero errors in the run counts; and the page
 * says plainly what it cannot show — a fatally
 * rejected sheet (bad header, over the row cap)
 * records nothing, so the worst-failing stores leave
 * no trace here.
 */
export default function AdminBulkImportsPage() {
  return (
    <AdminShell>
      <BulkImportsView />
    </AdminShell>
  );
}

function BulkImportsView() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const [list, setList] = useState<AdminBulkImportList | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [page, setPage] = useState(1);
  const [q, setQ] = useState(() => searchParams.get("q") ?? "");
  const [storeId, setStoreId] = useState(() => searchParams.get("store_id") ?? "");
  const [kind, setKind] = useState(() => {
    const dry = searchParams.get("dry_run");
    return dry === "true" ? "dry" : dry === "false" ? "real" : "";
  });
  const [errorsOnly, setErrorsOnly] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [sort, setSort] = useState("newest");
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const [details, setDetails] = useState<Record<string, AdminBulkImportDetail>>({});
  const [detailMessage, setDetailMessage] = useState<string | null>(null);
  const [detailLoading, setDetailLoading] = useState<string | null>(null);

  const load = useCallback(async () => {
    if (!token) return;
    const params: AdminBulkImportListParams = {
      page,
      limit: PER_PAGE,
      sort: sort === "oldest" ? "oldest" : "newest",
    };
    if (q.trim()) params.q = q.trim();
    if (storeId.trim()) params.store_id = storeId.trim();
    if (kind === "real") params.dry_run = false;
    if (kind === "dry") params.dry_run = true;
    if (errorsOnly === "yes") params.has_errors = true;
    if (errorsOnly === "no") params.has_errors = false;
    if (from) params.from = from;
    if (to) params.to = to;
    try {
      setList(await getAdminBulkImports(token, params));
      setMessage(null);
    } catch (err) {
      setMessage(
        err instanceof Error ? err.message : "ইমপোর্ট তালিকা লোড করা যায়নি।"
      );
    }
  }, [token, page, q, storeId, kind, errorsOnly, from, to, sort]);

  useEffect(() => {
    void load();
  }, [load]);

  const toggleDetail = useCallback(
    async (entry: AdminBulkImportEntry) => {
      if (expandedId === entry.id) {
        setExpandedId(null);
        return;
      }
      setExpandedId(entry.id);
      setDetailMessage(null);
      if (!token || details[entry.id]) return;
      setDetailLoading(entry.id);
      try {
        const detail = await getAdminBulkImportDetail(token, entry.id);
        setDetails((current) => ({ ...current, [entry.id]: detail }));
      } catch (err) {
        setDetailMessage(
          err instanceof Error ? err.message : "রানটির বিবরণ লোড করা যায়নি।"
        );
      } finally {
        setDetailLoading(null);
      }
    },
    [token, expandedId, details]
  );

  if (!token) {
    return <p>সাইন ইন করুন — Sign in to view bulk imports.</p>;
  }
  if (message) {
    return (
      <div>
        <p role="alert">{message}</p>
        <Button onClick={() => void load()}>আবার চেষ্টা — Retry</Button>
      </div>
    );
  }
  if (list === null) {
    return (
      <div aria-busy="true">
        <Skeleton />
        <Skeleton />
        <Skeleton />
      </div>
    );
  }

  const summary = list.summary;
  const totalPages = Math.max(1, Math.ceil(list.total / PER_PAGE));

  return (
    <>
      <h2>বাল্ক ইমপোর্ট — Bulk imports</h2>
      <p>
        সব স্টোরের সম্পন্ন CSV ইমপোর্ট রান। তৈরি/আপডেট সংখ্যা শুধু আসল রানের —
        ড্রাই রান শুধু পূর্বরূপ দেখায়, কোনো পণ্য তৈরি করে না। সময় ঢাকার সময়
        অনুযায়ী। একটি সতর্কতা: যেসব ফাইল মারাত্মকভাবে বাতিল হয় (ভুল হেডার,
        সারির সীমার বেশি) সেগুলোর কোনো রেকর্ড থাকে না — তাই সবচেয়ে খারাপভাবে
        ব্যর্থ স্টোরগুলো এখানে দেখা যায় না।
      </p>

      <section aria-label="সারাংশ — Summary">
        <ul>
          <li>
            মোট রান — Total runs: {formatCount(summary.runs_total)} (আসল{" "}
            {formatCount(summary.runs_real)} · ড্রাই{" "}
            {formatCount(summary.runs_dry)})
          </li>
          <li>মোট সারি — Rows processed: {formatCount(summary.total_rows)}</li>
          <li>
            তৈরি (আসল রানে) — Created in real runs:{" "}
            {formatCount(summary.created_count)}
          </li>
          <li>
            আপডেট (আসল রানে) — Updated in real runs:{" "}
            {formatCount(summary.updated_count)}
          </li>
          <li>
            ত্রুটিপূর্ণ সারি (সব রানে) — Error rows, all runs:{" "}
            {formatCount(summary.error_count)}
          </li>
          <li>
            ইমপোর্ট করা স্টোর — Stores with imports:{" "}
            {formatCount(summary.stores_count)}
          </li>
          <li>
            ফেসবুক থেকে আসা পণ্য — Facebook-imported products (derived from
            products, not runs): {formatCount(summary.facebook_products)}{" "}
            পণ্য, {formatCount(summary.facebook_stores)}টি স্টোরে —{" "}
            <Link href="/admin/products">পণ্য তালিকায় দেখুন</Link>
          </li>
        </ul>
      </section>

      <form
        onSubmit={(event) => {
          event.preventDefault();
          setPage(1);
          void load();
        }}
      >
        <label>
          স্টোর খুঁজুন — Search store (name or slug)
          <input
            type="search"
            value={q}
            onChange={(event) => setQ(event.target.value)}
          />
        </label>
        <label>
          স্টোর আইডি — Store id
          <input
            type="text"
            value={storeId}
            onChange={(event) => setStoreId(event.target.value)}
          />
        </label>
        <label>
          ধরন — Kind
          <select
            value={kind}
            onChange={(event) => {
              setKind(event.target.value);
              setPage(1);
            }}
          >
            <option value="">সব — All</option>
            <option value="real">আসল রান — Real runs</option>
            <option value="dry">ড্রাই রান — Dry runs</option>
          </select>
        </label>
        <label>
          ত্রুটি — Errors
          <select
            value={errorsOnly}
            onChange={(event) => {
              setErrorsOnly(event.target.value);
              setPage(1);
            }}
          >
            <option value="">সব — All</option>
            <option value="yes">ত্রুটি আছে — Has errors</option>
            <option value="no">ত্রুটি নেই — No errors</option>
          </select>
        </label>
        <label>
          থেকে — From
          <input
            type="date"
            value={from}
            onChange={(event) => {
              setFrom(event.target.value);
              setPage(1);
            }}
          />
        </label>
        <label>
          পর্যন্ত — To
          <input
            type="date"
            value={to}
            onChange={(event) => {
              setTo(event.target.value);
              setPage(1);
            }}
          />
        </label>
        <label>
          সাজানো — Sort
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
        <Button type="submit">খুঁজুন — Search</Button>
        <Button
          type="button"
          onClick={() => {
            setQ("");
            setStoreId("");
            setKind("");
            setErrorsOnly("");
            setFrom("");
            setTo("");
            setSort("newest");
            setPage(1);
          }}
        >
          ফিল্টার মুছুন — Clear filters
        </Button>
      </form>

      {list.items.length === 0 ? (
        <EmptyState title="কোনো রান পাওয়া যায়নি — No runs found">
          <p>
            এই ফিল্টারে কোনো ইমপোর্ট রান নেই। বিক্রেতারা CSV ইমপোর্ট চালালে তা
            এখানে দেখা যাবে।
          </p>
        </EmptyState>
      ) : (
        <div style={{ overflowX: "auto" }}>
          <table>
            <thead>
              <tr>
                <th>সময় — Time</th>
                <th>স্টোর — Store</th>
                <th>কে করেছেন — Actor</th>
                <th>মোট সারি — Rows</th>
                <th>তৈরি — Created</th>
                <th>আপডেট — Updated</th>
                <th>ত্রুটি — Errors</th>
                <th>ধরন — Kind</th>
                <th>বিবরণ — Detail</th>
              </tr>
            </thead>
            <tbody>
              {list.items.map((entry) => (
                <Fragment key={entry.id}>
                  <tr>
                    <td>{formatDhakaDateTime(entry.created_at)}</td>
                    <td>
                      <Link href="/admin/stores">
                        {entry.store_name} ({entry.store_slug})
                      </Link>
                      {entry.store_status !== "active" ? (
                        <>
                          {" "}
                          <Badge tone="danger">
                            {entry.store_status}
                          </Badge>
                        </>
                      ) : null}
                    </td>
                    <td>
                      {entry.actor_phone_masked}
                      <br />
                      <small>{entry.actor_user_id}</small>
                    </td>
                    <td>{formatCount(entry.total_rows)}</td>
                    <td>{formatCount(entry.created_count)}</td>
                    <td>{formatCount(entry.updated_count)}</td>
                    <td>{formatCount(entry.error_count)}</td>
                    <td>
                      {entry.dry_run ? (
                        <Badge tone="muted">ড্রাই রান — Dry run</Badge>
                      ) : (
                        <Badge tone="brand">আসল রান — Real run</Badge>
                      )}
                    </td>
                    <td>
                      <Button onClick={() => void toggleDetail(entry)}>
                        {expandedId === entry.id
                          ? "লুকান — Hide"
                          : "সারির ফলাফল — Row results"}
                      </Button>
                    </td>
                  </tr>
                  {expandedId === entry.id ? (
                    <tr>
                      <td colSpan={9}>
                        <RunDetail
                          entry={entry}
                          detail={details[entry.id] ?? null}
                          loading={detailLoading === entry.id}
                          message={detailMessage}
                        />
                      </td>
                    </tr>
                  ) : null}
                </Fragment>
              ))}
            </tbody>
          </table>
        </div>
      )}

      <nav aria-label="পৃষ্ঠা — Pages">
        <Button
          disabled={page <= 1}
          onClick={() => setPage((current) => Math.max(1, current - 1))}
        >
          আগের — Previous
        </Button>{" "}
        পৃষ্ঠা {formatCount(page)} / {formatCount(totalPages)} (মোট{" "}
        {formatCount(list.total)}টি রান){" "}
        <Button
          disabled={page >= totalPages}
          onClick={() => setPage((current) => Math.min(totalPages, current + 1))}
        >
          পরের — Next
        </Button>
      </nav>
    </>
  );
}

function RunDetail({
  entry,
  detail,
  loading,
  message,
}: {
  entry: AdminBulkImportEntry;
  detail: AdminBulkImportDetail | null;
  loading: boolean;
  message: string | null;
}) {
  if (message) return <p role="alert">{message}</p>;
  if (loading || detail === null) {
    return (
      <div aria-busy="true">
        <Skeleton />
        <Skeleton />
      </div>
    );
  }
  const outcomes = detail.report.outcomes;
  return (
    <div>
      <p>
        রান {entry.id} · {entry.store_name} ({entry.store_slug}) ·{" "}
        {entry.dry_run ? "ড্রাই রান — Dry run" : "আসল রান — Real run"} ·{" "}
        {formatDhakaDateTime(entry.created_at)}
      </p>
      {detail.image_error_count > 0 ? (
        <p role="note">
          ছবি যোগ ব্যর্থ হয়েছে {formatCount(detail.image_error_count)}টি সারিতে
          — {formatCount(detail.image_error_count)} row(s) failed to attach
          their image. এই ব্যর্থতা রানের ত্রুটি-সংখ্যায় ধরা পড়ে না — image
          failures are not part of the run's error count.
        </p>
      ) : null}
      {outcomes.length === 0 ? (
        <p>এই রানে কোনো ডেটা সারি ছিল না — This run had no data rows.</p>
      ) : (
        <table>
          <thead>
            <tr>
              <th>সারি — Row</th>
              <th>SKU</th>
              <th>ফলাফল — Result</th>
              <th>ত্রুটি / নোট — Errors / notes</th>
            </tr>
          </thead>
          <tbody>
            {outcomes.map((outcome) => (
              <tr key={outcome.row_number}>
                <td>{formatCount(outcome.row_number)}</td>
                <td>{outcome.sku ?? "—"}</td>
                <td>
                  <Badge tone={ACTION_TONES[outcome.action]}>
                    {ACTION_LABELS[outcome.action]}
                  </Badge>
                  {outcome.product_id ? (
                    <>
                      <br />
                      <small>{outcome.product_id}</small>
                    </>
                  ) : null}
                </td>
                <td>
                  {outcome.errors.map((error, index) => (
                    <div key={index}>
                      <strong>{error.field}:</strong> {error.message}
                    </div>
                  ))}
                  {outcome.notes.map((note, index) => (
                    <div key={index}>{note}</div>
                  ))}
                  {outcome.image_error ? (
                    <div>ছবি — Image: {outcome.image_error}</div>
                  ) : null}
                  {outcome.errors.length === 0 &&
                  outcome.notes.length === 0 &&
                  !outcome.image_error
                    ? "—"
                    : null}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
