"use client";

import { useCallback, useEffect, useState } from "react";
import AdminShell from "@/components/AdminShell";
import { Button, EmptyState, Skeleton } from "@/components/ui";
import { getSearchAnalytics, type SearchAnalytics } from "@/lib/api";
import { describeFilters } from "@/lib/browse";
import { formatCount, formatDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const WINDOWS = [7, 30, 90];

/**
 * Search analytics (Wave 53; remade as admin-remake
 * surface 20): the operator's view of the identifier-free
 * search log — a top-10-per-list view, not a full one.
 *
 * What the figures actually are (every definition is
 * also printed on the page, bilingually):
 * - The log holds one row per SUCCESSFUL `GET /v1/search`
 *   call. Typeahead/suggest fragments are never logged,
 *   rejected or failed searches are never logged, and
 *   every browse-state change (paging, sorting, filter
 *   tweaks) logs another call — as do programmatic calls
 *   from product rails and storefront sections. Counts
 *   are therefore search EVENTS from a public,
 *   unauthenticated endpoint — bots and repeats included
 *   — never shoppers or people.
 * - The window is ROLLING: the trailing N×24 hours,
 *   closed at both ends, stated exactly above the
 *   figures from the API's own bounds. It is NOT the
 *   Analytics page's Asia/Dhaka calendar window; the two
 *   surfaces' "30 days" cover different instants.
 * - Terms are grouped case- and spacing-insensitively
 *   (matching itself is case-insensitive) and shown in
 *   their most recent spelling. The log has no user id
 *   by design, but terms are stored as typed — so a
 *   number-shaped term (a phone or NID-like string) is
 *   masked by the API on every read, this page and the
 *   public popular list alike.
 * - The zero-result share is zero-result TEXT searches
 *   over ALL text searches, from true totals — the
 *   pre-remake page summed the truncated top-10 list
 *   and divided by a total that included text-less
 *   browses, understating it twice over.
 * - A zero-result row splits out its bare runs (no
 *   narrowing filters recorded): a bare zero is a true
 *   catalogue or matching gap; a filtered zero may be a
 *   filter artefact. The Wave 56 taxonomy category-page
 *   scope is not recorded in the log, so a
 *   taxonomy-scoped zero reads as bare.
 */
export default function AdminSearchAnalyticsPage() {
  return (
    <AdminShell>
      <SearchAnalyticsView />
    </AdminShell>
  );
}

function SearchAnalyticsView() {
  const { ready, token } = useAuth();
  const [days, setDays] = useState(30);
  const [analytics, setAnalytics] = useState<SearchAnalytics | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    if (!token) return;
    setError(null);
    setBusy(true);
    try {
      setAnalytics(await getSearchAnalytics(token, days));
    } catch (err) {
      setError(
        err instanceof Error
          ? err.message
          : "খোঁজের হিসাব লোড করা যায়নি — Search analytics failed to load."
      );
    } finally {
      setBusy(false);
    }
  }, [token, days]);

  useEffect(() => {
    void load();
  }, [load]);

  if (!ready) {
    return (
      <>
        <Skeleton width="40%" height={28} />
        <Skeleton width="70%" />
        <Skeleton width="55%" />
      </>
    );
  }
  if (!token) return <p>সাইন ইন করুন — Please sign in.</p>;

  const filterOnly = analytics ? analytics.total_searches - analytics.text_searches : 0;
  const zeroShare =
    analytics && analytics.text_searches > 0
      ? Math.round((analytics.zero_result_total / analytics.text_searches) * 100)
      : 0;

  return (
    <>
      <h1>খোঁজের হিসাব — Search analytics</h1>

      <p>
        সময়সীমা — Window:{" "}
        {WINDOWS.map((option) => (
          <Button
            key={option}
            type="button"
            size="sm"
            variant={option === days ? "primary" : "default"}
            disabled={busy}
            onClick={() => setDays(option)}
          >
            {option} দিন — {option} days
          </Button>
        ))}
        {busy && analytics ? <> · লোড হচ্ছে… — Loading…</> : null}
      </p>
      {analytics && (
        <p>
          <small>
            সঠিক সময়কাল — Exact window: {formatDateTime(analytics.window_start)} —{" "}
            {formatDateTime(analytics.window_end)} · শেষ {analytics.window_days}×২৪ ঘণ্টা
            (rolling — ক্যালেন্ডার দিন নয়) — the trailing {analytics.window_days}×24 hours
            (a rolling window, not calendar days).
          </small>
        </p>
      )}

      {error && (
        <p role="alert">
          {error}{" "}
          <Button type="button" size="sm" onClick={() => void load()}>
            আবার চেষ্টা — Retry
          </Button>
        </p>
      )}

      {!analytics && !error && (
        <>
          <Skeleton width="80%" height={90} />
          <Skeleton width="80%" height={90} />
        </>
      )}

      {analytics && analytics.total_searches === 0 && (
        <EmptyState title="এই সময়ে কোনো খোঁজ লগ হয়নি — No searches logged in this window">
          <p>
            সব হিসাব শূন্য — লগটি পূর্ণ হয় ক্রেতাদের সফল ব্রাউজ কল থেকে। — Every figure is
            zero; the log fills from shoppers' successful browse calls.
          </p>
        </EmptyState>
      )}

      {analytics && analytics.total_searches > 0 && (
        <>
          <div className="card">
            <p>
              মোট লগ-হওয়া কল — Total logged calls:{" "}
              <strong>{formatCount(analytics.total_searches)}</strong>
              {" · "}লেখাসহ খোঁজ — Text searches:{" "}
              <strong>{formatCount(analytics.text_searches)}</strong>
              {" · "}শুধু-ফিল্টার ব্রাউজ — Filter-only browses:{" "}
              <strong>{formatCount(filterOnly)}</strong>
              {" · "}ফলাফলহীন লেখা-খোঁজ — Zero-result text searches:{" "}
              <strong>{formatCount(analytics.zero_result_total)}</strong> ({zeroShare}%)
            </p>
            <p>
              <small>
                সংজ্ঞা — Definitions: প্রতিটি সফল `GET /v1/search` কলের জন্য লগে একটি row —
                পেজ বদল, সাজানো ও ফিল্টার বদল প্রতিটিই আলাদা কল, আর পণ্য-রেল ও স্টোরফ্রন্ট
                সেকশনের প্রোগ্রাম-চালিত কলও লগ হয়। সাজেশন/টাইপঅহেড কখনো লগ হয় না, ব্যর্থ
                খোঁজও নয়। তাই এই সংখ্যাগুলো খোঁজের EVENT — পাবলিক endpoint বলে বট ও
                পুনরাবৃত্তিসহ — কখনোই মানুষ বা ক্রেতার সংখ্যা নয়। ফলাফলহীন হার = ফলাফলহীন
                লেখা-খোঁজ ÷ সব লেখা-খোঁজ (সত্যিকারের মোট থেকে; শীর্ষ-১০ তালিকার যোগফল নয়)।
                লগে কোনো user id নেই — তবে শব্দগুলো যেভাবে টাইপ করা হয়েছে সেভাবেই থাকে,
                তাই সংখ্যা-আকৃতির শব্দ (ফোন/NID-জাতীয়) প্রতিটি read-এ মাস্ক করা হয়। —
                One log row per successful `GET /v1/search` call: paging, sorting and
                filter changes each log a call, and so do programmatic calls from product
                rails and storefront sections. Suggestions/typeahead are never logged, and
                neither are failed searches. These counts are search EVENTS from a public
                endpoint — bots and repeats included — never people. The zero-result share
                is zero-result text searches ÷ all text searches, from true totals (not a
                top-10 sum). The log has no user id, but terms are stored as typed, so
                number-shaped terms (phone/NID-like) are masked on every read.
              </small>
            </p>
          </div>

          <h2>সবচেয়ে বেশি খোঁজা — Top searches</h2>
          {analytics.top_searches.length === 0 ? (
            <p>শুধু ফিল্টার-ভিত্তিক ব্রাউজ হয়েছে — Only filter browses.</p>
          ) : (
            <table className="inventory-table">
              <thead>
                <tr>
                  <th>খোঁজ — Query</th>
                  <th>বার — Searches</th>
                  <th>গড় ফলাফল — Avg results</th>
                </tr>
              </thead>
              <tbody>
                {analytics.top_searches.map((row, index) => (
                  <tr key={index}>
                    <td>“{row.query_text}”</td>
                    <td>{formatCount(row.searches)}</td>
                    <td>{row.avg_results}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <p>
            <small>
              শীর্ষ ১০টি শব্দগুচ্ছ — বড়/ছোট হাতের অক্ষর ও অতিরিক্ত ফাঁক উপেক্ষা করে
              গোষ্ঠীবদ্ধ (মিল নিজেই case-insensitive), সবচেয়ে সাম্প্রতিক বানানে দেখানো।
              "গড় ফলাফল" = ওই গুচ্ছের লগ-হওয়া ফলাফল-সংখ্যার গড়, ১ দশমিকে। — The top 10
              term groups — grouped ignoring letter case and extra spacing (matching
              itself is case-insensitive), shown in the most recent spelling. "Avg
              results" is the mean logged result count of the group, to 1 decimal.
            </small>
          </p>

          <h2>জনপ্রিয় ফিল্টার সমন্বয় — Top filter combinations</h2>
          {analytics.top_filter_combinations.length === 0 ? (
            <p>কোনো সমন্বয় লগ হয়নি — No combinations logged yet.</p>
          ) : (
            <table className="inventory-table">
              <thead>
                <tr>
                  <th>ফিল্টার — Filters</th>
                  <th>বার — Searches</th>
                  <th>গড় ফলাফল — Avg results</th>
                </tr>
              </thead>
              <tbody>
                {analytics.top_filter_combinations.map((row, index) => (
                  <tr key={index}>
                    <td>{describeFilters(row.filters)}</td>
                    <td>{formatCount(row.searches)}</td>
                    <td>{row.avg_results}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <p>
            <small>
              শীর্ষ ১০টি সমন্বয় — লগের ফিঙ্গারপ্রিন্ট দিয়ে গোষ্ঠীবদ্ধ; ফিঙ্গারপ্রিন্টে
              খোঁজের লেখাও থাকে, তাই প্রতিটি সমন্বয় একটি নির্দিষ্ট লেখা+ফিল্টার জোড়।
              Migration 0050-এর আগের row-গুলোতে সংরক্ষিত আকার নেই বলে সেগুলো এই তালিকার
              বাইরে (অনুমান করা হয় না)। — The top 10 combinations, grouped by the log's
              fingerprint; the fingerprint includes the query text, so each combination
              is one specific text+filters pairing. Rows logged before migration 0050
              carry no stored shape and are excluded rather than guessed at.
            </small>
          </p>

          <h2>কিছুই মেলেনি — Zero-result searches</h2>
          {analytics.zero_result_searches.length === 0 ? (
            <p>কোনো ফলাফলহীন খোঁজ নেই — No zero-result searches.</p>
          ) : (
            <table className="inventory-table">
              <thead>
                <tr>
                  <th>খোঁজ — Query</th>
                  <th>বার — Searches</th>
                  <th>যার মধ্যে ফিল্টার ছাড়া — Of which bare (no filters)</th>
                  <th>শেষ খোঁজ — Last searched</th>
                </tr>
              </thead>
              <tbody>
                {analytics.zero_result_searches.map((row, index) => (
                  <tr key={index}>
                    <td>“{row.query_text}”</td>
                    <td>{formatCount(row.searches)}</td>
                    <td>{formatCount(row.bare_searches)}</td>
                    <td>{formatDateTime(row.last_searched_at)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <p>
            <small>
              শীর্ষ ১০টি ফলাফলহীন শব্দগুচ্ছ। "ফিল্টার ছাড়া" = ওই বারগুলোতে কোনো সংকীর্ণকারী
              ফিল্টার (ক্যাটাগরি/স্টোর/দাম/রেটিং/স্টক/অফার) লগ হয়নি — এমন শূন্য সত্যিকারের
              ক্যাটালগ বা মিলের ঘাটতি; বাকিগুলো ফিল্টারের কারণেও শূন্য হতে পারে (শব্দটি খালি
              হাতে মিললেও ফিল্টারের নিচে মেলেনি)। সতর্কতা: ক্যাটাগরি-পেজের taxonomy scope
              লগে লেখা হয় না, তাই taxonomy-সীমাবদ্ধ শূন্যও "ফিল্টার ছাড়া" হিসেবে পড়ে।
              "শেষ খোঁজ" = গুচ্ছটির সবচেয়ে সাম্প্রতিক লগ-হওয়া কল। — The top 10
              zero-result term groups. "Bare" means no narrowing filter (category, store,
              price, rating, stock, sale) was recorded for those runs — a bare zero is a
              true catalogue or matching gap; the rest may be filter artefacts (the term
              matches bare but not under the shopper's filters). Caveat: category-page
              taxonomy scope is not recorded in the log, so a taxonomy-scoped zero also
              reads as bare. "Last searched" is the group's most recent logged call.
            </small>
          </p>
        </>
      )}
    </>
  );
}
