"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import AdminShell from "@/components/AdminShell";
import PostBody from "@/components/PostBody";
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import {
  ApiCallError,
  getAdminContentPage,
  getAdminContentPost,
  listAdminContentPages,
  listAdminContentPosts,
  restoreAdminPage,
  restoreAdminPost,
  setAdminPageStatus,
  setAdminPostStatus,
  takedownAdminPage,
  takedownAdminPost,
  type AdminContentPage,
  type AdminContentPageDetail,
  type AdminContentPost,
  type AdminContentPostDetail,
  type AdminPageLifecycle,
  type AdminPageSummary,
  type AdminPostLifecycle,
  type AdminPostSummary,
  type ContentStatus,
} from "@/lib/api";
import { formatCount, formatDhakaDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

const POST_FILTERS: { value: "" | AdminPostLifecycle; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "live", label: "লাইভ — Live" },
  { value: "scheduled", label: "সময়সূচিতে — Scheduled" },
  { value: "draft", label: "খসড়া — Draft" },
  { value: "archived", label: "আর্কাইভ — Archived" },
  { value: "taken_down", label: "সরানো — Taken down" },
];

const PAGE_FILTERS: { value: "" | AdminPageLifecycle; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "published", label: "প্রকাশিত — Published" },
  { value: "draft", label: "খসড়া — Draft" },
  { value: "archived", label: "আর্কাইভ — Archived" },
  { value: "taken_down", label: "সরানো — Taken down" },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "recently_updated", label: "সম্প্রতি বদলেছে — Recently updated" },
  { value: "least_recently_updated", label: "আগে বদলেছে — Least recently updated" },
  { value: "newest", label: "সবচেয়ে নতুন — Newest" },
  { value: "oldest", label: "সবচেয়ে পুরনো — Oldest" },
  { value: "title_asc", label: "শিরোনাম (A–Z) — Title A–Z" },
  { value: "title_desc", label: "শিরোনাম (Z–A) — Title Z–A" },
];

/**
 * Admin content moderation, remade (sixteenth surface
 * of the admin remake program). Every store's blog
 * posts and standing pages in one queue — and, since
 * this remake, the moderator can actually READ what
 * they are judging: the detail carries the full body
 * (rendered as text — bodies are plain text end to
 * end) and the item's audit history.
 *
 * Two distinct admin lanes, kept distinct on purpose:
 *
 * - TAKEDOWN / RESTORE is the platform's hold: a flag
 *   on the row (migration 0083), orthogonal to the
 *   seller's own status. Taking content down hides it
 *   from EVERY public surface (storefront, blog lists,
 *   discovery, the Atom feed, the view beacon) while
 *   the seller keeps their status, their publish stamp
 *   and their content — and is notified with the
 *   reason, which is REQUIRED and also stands on the
 *   seller's own content list. No seller write can
 *   undo it. Restore (also note-gated) returns the
 *   item to exactly its seller-chosen state.
 * - STATUS moves (draft / published / archived) edit
 *   the SELLER's lifecycle through the Wave 59 lane:
 *   audited, but the seller can move it back, and a
 *   move to draft destroys a post's publish stamp.
 *   They are housekeeping, not a takedown — the
 *   buttons say so.
 *
 * The summary chips are the WHOLE queue (never the
 * filtered page) and double as the lifecycle filter.
 * A scheduled post is labelled scheduled, with its
 * moment — it never masquerades as live. A suspended
 * store's content is badged: it is already dark
 * publicly, whatever its own status says.
 */
export default function AdminContentPage() {
  return (
    <AdminShell>
      <ContentModeration />
    </AdminShell>
  );
}

type Kind = "post" | "page";

type DialogState =
  | { kind: "takedown"; itemKind: Kind; id: string; title: string }
  | { kind: "restore"; itemKind: Kind; id: string; title: string }
  | {
      kind: "status";
      itemKind: Kind;
      id: string;
      title: string;
      target: ContentStatus;
    }
  | null;

function lifecycleBadge(lifecycle: string): string {
  switch (lifecycle) {
    case "live":
      return "লাইভ — Live";
    case "scheduled":
      return "সময়সূচিতে — Scheduled";
    case "published":
      return "প্রকাশিত — Published";
    case "draft":
      return "খসড়া — Draft";
    case "archived":
      return "আর্কাইভ — Archived";
    case "taken_down":
      return "সরানো হয়েছে — Taken down";
    default:
      return lifecycle;
  }
}

function ContentModeration() {
  const { ready, token } = useAuth();
  const [kind, setKind] = useState<Kind>("post");
  const [posts, setPosts] = useState<AdminContentPost[] | null>(null);
  const [pages, setPages] = useState<AdminContentPage[] | null>(null);
  const [postSummary, setPostSummary] = useState<AdminPostSummary | null>(null);
  const [pageSummary, setPageSummary] = useState<AdminPageSummary | null>(null);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [statusFilter, setStatusFilter] = useState("");
  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [storeSlug, setStoreSlug] = useState("");
  const [sort, setSort] = useState("recently_updated");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogNote, setDialogNote] = useState("");
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [detailPost, setDetailPost] = useState<AdminContentPostDetail | null>(
    null
  );
  const [detailPage, setDetailPage] = useState<AdminContentPageDetail | null>(
    null
  );
  const [detailLoading, setDetailLoading] = useState<string | null>(null);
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
      if (kind === "post") {
        const list = await listAdminContentPosts(token, {
          status:
            statusFilter === ""
              ? undefined
              : (statusFilter as AdminPostLifecycle),
          store: storeSlug.trim() === "" ? undefined : storeSlug.trim(),
          q: debouncedSearch === "" ? undefined : debouncedSearch,
          sort,
          page,
          limit: PAGE_LIMIT,
        });
        setPosts(list.items);
        setPostSummary(list.summary);
        setTotal(list.total);
      } else {
        const list = await listAdminContentPages(token, {
          status:
            statusFilter === ""
              ? undefined
              : (statusFilter as AdminPageLifecycle),
          store: storeSlug.trim() === "" ? undefined : storeSlug.trim(),
          q: debouncedSearch === "" ? undefined : debouncedSearch,
          sort,
          page,
          limit: PAGE_LIMIT,
        });
        setPages(list.items);
        setPageSummary(list.summary);
        setTotal(list.total);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "লোড হয়নি — Load failed");
    }
  }, [token, kind, statusFilter, storeSlug, debouncedSearch, sort, page]);

  useEffect(() => {
    void reload();
  }, [reload]);

  function switchKind(next: Kind) {
    setKind(next);
    setStatusFilter("");
    setPage(1);
    setDetailPost(null);
    setDetailPage(null);
  }

  function summaryCount(value: "" | AdminPostLifecycle | AdminPageLifecycle): number | null {
    if (kind === "post") {
      if (!postSummary) return null;
      if (value === "") return postSummary.total;
      return postSummary[value as AdminPostLifecycle];
    }
    if (!pageSummary) return null;
    if (value === "") return pageSummary.total;
    return pageSummary[value as AdminPageLifecycle];
  }

  async function toggleDetail(itemKind: Kind, id: string) {
    if (!token) return;
    if (itemKind === "post" && detailPost?.id === id) {
      setDetailPost(null);
      return;
    }
    if (itemKind === "page" && detailPage?.id === id) {
      setDetailPage(null);
      return;
    }
    setDetailLoading(id);
    setError(null);
    try {
      if (itemKind === "post") {
        setDetailPost(await getAdminContentPost(token, id));
      } else {
        setDetailPage(await getAdminContentPage(token, id));
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "বিস্তারিত লোড হয়নি — Detail failed");
    } finally {
      setDetailLoading(null);
    }
  }

  function openDialog(state: DialogState) {
    setDialog(state);
    setDialogNote("");
    setDialogError(null);
  }

  async function confirmDialog() {
    if (!token || !dialog) return;
    setBusy(true);
    setDialogError(null);
    try {
      if (dialog.kind === "takedown") {
        if (dialog.itemKind === "post") {
          await takedownAdminPost(token, dialog.id, dialogNote);
        } else {
          await takedownAdminPage(token, dialog.id, dialogNote);
        }
        setNotice(
          `"${dialog.title}" প্ল্যাটফর্ম থেকে সরিয়ে নেওয়া হয়েছে — বিক্রেতাকে কারণসহ জানানো হয়েছে (অডিট লগে লেখা হয়েছে)। — Taken down; the seller was notified with the reason (audit-logged).`
        );
      } else if (dialog.kind === "restore") {
        if (dialog.itemKind === "post") {
          await restoreAdminPost(token, dialog.id, dialogNote);
        } else {
          await restoreAdminPage(token, dialog.id, dialogNote);
        }
        setNotice(
          `"${dialog.title}"-এর উপর থেকে প্ল্যাটফর্মের অপসারণ তুলে নেওয়া হয়েছে (অডিট লগে লেখা হয়েছে)। — The platform hold on "${dialog.title}" was lifted (audit-logged).`
        );
      } else {
        if (dialog.itemKind === "post") {
          await setAdminPostStatus(token, dialog.id, dialog.target);
        } else {
          await setAdminPageStatus(token, dialog.id, dialog.target);
        }
        setNotice(
          `"${dialog.title}" এখন ${dialog.target} (অডিট লগে লেখা হয়েছে)। — "${dialog.title}" is now ${dialog.target} (audit-logged).`
        );
      }
      setDialog(null);
      setDetailPost(null);
      setDetailPage(null);
      await reload();
    } catch (err) {
      if (err instanceof ApiCallError && err.status === 409) {
        // Someone else moved first: freeze, explain,
        // reload — never pretend the write happened.
        setDialog(null);
        setError(
          `অবস্থা বদলে গেছে — অন্য কেউ এর মধ্যে এটি বদলেছেন; তালিকা নতুন করে লোড হয়েছে। (${err.message})`
        );
        await reload();
      } else {
        setDialogError(err instanceof Error ? err.message : "বদলানো যায়নি — Failed");
      }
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
          মডারেশন দেখতে <Link href="/login">সাইন ইন করুন — Sign in</Link>।
        </p>
      </main>
    );
  }

  const filters = kind === "post" ? POST_FILTERS : PAGE_FILTERS;
  const items = kind === "post" ? posts : pages;
  const pageCount = Math.max(1, Math.ceil(total / PAGE_LIMIT));
  const dialogTarget: ContentStatus | null =
    dialog !== null && dialog.kind === "status" ? dialog.target : null;

  return (
    <main>
      <h1>কনটেন্ট মডারেশন — Content moderation</h1>
      {error && <p role="alert">{error}</p>}
      {notice && <p role="status">{notice}</p>}

      <p role="tablist" aria-label="কনটেন্টের ধরন — Content kind">
        <Button
          variant={kind === "post" ? "primary" : "default"}
          onClick={() => switchKind("post")}
        >
          ব্লগ পোস্ট — Blog posts
          {postSummary ? ` (${formatCount(postSummary.total)})` : ""}
        </Button>{" "}
        <Button
          variant={kind === "page" ? "primary" : "default"}
          onClick={() => switchKind("page")}
        >
          স্টোর পেজ — Store pages
          {pageSummary ? ` (${formatCount(pageSummary.total)})` : ""}
        </Button>
      </p>

      <p className="content-summary-chips">
        {filters.map((filter) => {
          const count = summaryCount(filter.value);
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
        <label>
          খুঁজুন — Search{" "}
          <input
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="শিরোনাম, স্লাগ বা স্টোরের নাম — title, slug or store name"
          />
        </label>{" "}
        <label>
          স্টোর স্লাগ — Store slug{" "}
          <input
            value={storeSlug}
            onChange={(e) => {
              setStoreSlug(e.target.value);
              setPage(1);
            }}
            placeholder="store-slug"
          />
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
            এই ফিল্টারে কোনো{" "}
            {kind === "post" ? "পোস্ট" : "পেজ"} নেই। (No{" "}
            {kind === "post" ? "posts" : "pages"} match this filter.)
          </p>
        </EmptyState>
      ) : (
        <ul className="content-list">
          {(items as (AdminContentPost | AdminContentPage)[]).map((item) => {
            const isPost = kind === "post";
            const post = item as AdminContentPost;
            const pg = item as AdminContentPage;
            const takenDown = item.admin_hidden_at !== null;
            const storeSuspended = item.store_status !== "active";
            const isLive =
              !takenDown &&
              !storeSuspended &&
              (isPost
                ? post.lifecycle === "live"
                : pg.lifecycle === "published");
            const publicHref = isPost
              ? `/${item.store_slug}/blog/${item.slug}`
              : `/${item.store_slug}/pages/${item.slug}`;
            const detail =
              isPost && detailPost?.id === item.id
                ? detailPost
                : !isPost && detailPage?.id === item.id
                  ? detailPage
                  : null;
            return (
              <li key={item.id}>
                <strong>{item.title}</strong>{" "}
                <Badge tone={takenDown ? "danger" : "muted"}>
                  {lifecycleBadge(item.lifecycle)}
                </Badge>{" "}
                {storeSuspended && (
                  <Badge tone="danger">স্টোর স্থগিত — Store suspended</Badge>
                )}{" "}
                {isPost && post.lifecycle === "scheduled" && post.published_at && (
                  <small>
                    প্রকাশ: {formatDhakaDateTime(post.published_at)} — goes
                    live {formatDhakaDateTime(post.published_at)}
                  </small>
                )}
                <br />
                <small>
                  <Link href={`/${item.store_slug}`}>{item.store_name}</Link>{" "}
                  · {publicHref} · হালনাগাদ{" "}
                  {formatDhakaDateTime(item.updated_at)}
                  {isPost &&
                    ` · ${formatCount(post.view_count)} বার পড়া হয়েছে — views`}
                  {isPost &&
                    post.tags.length > 0 &&
                    ` · ${post.tags.join(", ")}`}
                  {!isPost && pg.show_in_nav && " · নেভিগেশনে (in nav)"}
                </small>
                {takenDown && (
                  <>
                    <br />
                    <small>
                      অপসারণের কারণ — Takedown reason:{" "}
                      {item.admin_hidden_reason} (
                      {formatDhakaDateTime(item.admin_hidden_at)})
                    </small>
                  </>
                )}
                <br />
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => void toggleDetail(kind, item.id)}
                >
                  {detailLoading === item.id
                    ? "লোড হচ্ছে…"
                    : detail
                      ? "বন্ধ করুন — Close"
                      : "পড়ুন ও ইতিহাস — Read & history"}
                </Button>{" "}
                {!takenDown ? (
                  <Button
                    size="sm"
                    variant="danger"
                    onClick={() =>
                      openDialog({
                        kind: "takedown",
                        itemKind: kind,
                        id: item.id,
                        title: item.title,
                      })
                    }
                  >
                    সরিয়ে নিন — Take down
                  </Button>
                ) : (
                  <Button
                    size="sm"
                    variant="primary"
                    onClick={() =>
                      openDialog({
                        kind: "restore",
                        itemKind: kind,
                        id: item.id,
                        title: item.title,
                      })
                    }
                  >
                    ফেরত দিন — Restore
                  </Button>
                )}{" "}
                {item.status !== "draft" && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() =>
                      openDialog({
                        kind: "status",
                        itemKind: kind,
                        id: item.id,
                        title: item.title,
                        target: "draft",
                      })
                    }
                  >
                    খসড়া করুন — To draft
                  </Button>
                )}{" "}
                {item.status !== "published" && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() =>
                      openDialog({
                        kind: "status",
                        itemKind: kind,
                        id: item.id,
                        title: item.title,
                        target: "published",
                      })
                    }
                  >
                    প্রকাশ করুন — Publish
                  </Button>
                )}{" "}
                {item.status !== "archived" && (
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() =>
                      openDialog({
                        kind: "status",
                        itemKind: kind,
                        id: item.id,
                        title: item.title,
                        target: "archived",
                      })
                    }
                  >
                    আর্কাইভ — Archive
                  </Button>
                )}{" "}
                {isLive && <Link href={publicHref}>দেখুন — View</Link>}
                {detail && (
                  <div className="content-detail">
                    <h3>মূল লেখা — Body (plain text)</h3>
                    <PostBody body={detail.body} />
                    <h3>অডিট ইতিহাস — Audit history</h3>
                    {detail.audit_history.length === 0 ? (
                      <p>
                        <small>
                          এই আইটেমে কোনো অ্যাডমিন কাজের রেকর্ড নেই। (No
                          admin actions recorded for this item.)
                        </small>
                      </p>
                    ) : (
                      <ul>
                        {detail.audit_history.map((entry) => (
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
        open={dialog?.kind === "takedown"}
        onClose={() => setDialog(null)}
        title="কনটেন্ট সরিয়ে নিন — Take content down"
        variant="danger"
        busy={busy}
        error={dialogError}
        onConfirm={() => void confirmDialog()}
        confirmLabel="সরিয়ে নিন — Take down"
        confirmDisabled={dialogNote.trim() === ""}
      >
        <p>
          <strong>{dialog?.title}</strong> সব পাবলিক জায়গা থেকে লুকানো হবে —
          স্টোরফ্রন্ট, ব্লগ তালিকা, আবিষ্কার, Atom ফিড ও ভিউ-বীকনসহ। বিক্রেতার
          নিজের অবস্থা, প্রকাশের সময় ও লেখা অপরিবর্তিত থাকবে; বিক্রেতা নিজের
          তালিকায় এটি চিহ্নিত দেখবেন এবং কারণসহ নোটিফিকেশন পাবেন। কোনো
          বিক্রেতার লেখায় এটি ফিরিয়ে আনা যাবে না — শুধু অ্যাডমিনের ফেরত
          দেওয়ায় এটি ফিরবে।
        </p>
        <p>
          <small>
            It will be hidden from every public surface. The seller keeps
            their status, publish stamp and text, sees it marked in their
            own list, and is notified with the reason. Only an admin
            restore can bring it back.
          </small>
        </p>
        <label>
          অপসারণের কারণ (আবশ্যক) — Reason (required){" "}
          <textarea
            value={dialogNote}
            onChange={(e) => setDialogNote(e.target.value)}
            rows={3}
            maxLength={500}
            placeholder="বিক্রেতা এই কারণটি দেখবেন — the seller will read this reason"
          />
        </label>
      </Dialog>

      <Dialog
        open={dialog?.kind === "restore"}
        onClose={() => setDialog(null)}
        title="কনটেন্ট ফেরত দিন — Restore content"
        busy={busy}
        error={dialogError}
        onConfirm={() => void confirmDialog()}
        confirmLabel="ফেরত দিন — Restore"
        confirmDisabled={dialogNote.trim() === ""}
      >
        <p>
          <strong>{dialog?.title}</strong>-এর উপর থেকে প্ল্যাটফর্মের অপসারণ
          উঠে যাবে। এটি ঠিক আগের অবস্থায় ফিরবে — লাইভ থাকলে লাইভ,
          সময়সূচিতে থাকলে সময়সূচিতেই। বিক্রেতা নোটিফিকেশন পাবেন (নোটটি শুধু
          অডিট লগে থাকবে)।
        </p>
        <p>
          <small>
            The platform hold lifts and the item returns to exactly its
            seller-chosen state — live if it was live, scheduled if it was
            scheduled. The seller is notified; the note stays in the audit
            log only.
          </small>
        </p>
        <label>
          ফেরতের নোট (আবশ্যক) — Restore note (required){" "}
          <textarea
            value={dialogNote}
            onChange={(e) => setDialogNote(e.target.value)}
            rows={3}
            maxLength={500}
            placeholder="কেন ফেরত দেওয়া হচ্ছে — why it is being restored"
          />
        </label>
      </Dialog>

      <Dialog
        open={dialog?.kind === "status"}
        onClose={() => setDialog(null)}
        title="বিক্রেতার অবস্থা বদলান — Change the seller's status"
        busy={busy}
        error={dialogError}
        onConfirm={() => void confirmDialog()}
        confirmLabel="বদলান — Change status"
      >
        <p>
          <strong>{dialog?.title}</strong> এখন {dialogTarget} হবে। এটি
          বিক্রেতার নিজের লাইফসাইকেল বদলায় — বিক্রেতা চাইলে আবার বদলাতে
          পারবেন, আর খসড়া করলে পোস্টের প্রকাশের সময় মুছে যায়। কনটেন্ট
          ধরে রাখতে হলে এর বদলে <strong>সরিয়ে নিন (Take down)</strong>{" "}
          ব্যবহার করুন।
        </p>
        <p>
          <small>
            This edits the seller&apos;s own lifecycle: the seller can move
            it back, and drafting a post erases its publish stamp. To hold
            content down, use Take down instead.
          </small>
        </p>
      </Dialog>
    </main>
  );
}
