"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import AdminShell from "@/components/AdminShell";
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import {
  ApiCallError,
  deleteAdminMedia,
  getAdminMedia,
  listAdminMedia,
  type AdminMediaDetail,
  type AdminMediaItem,
  type AdminMediaSummary,
} from "@/lib/api";
import { formatBytes, formatCount, formatDhakaDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

const SOURCE_FILTERS: { value: "" | "upload" | "external"; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "upload", label: "আপলোড — Uploaded" },
  { value: "external", label: "বাইরের লিংক — External" },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "newest", label: "সবচেয়ে নতুন — Newest" },
  { value: "oldest", label: "সবচেয়ে পুরনো — Oldest" },
  { value: "largest", label: "সবচেয়ে বড় ফাইল — Largest file" },
  { value: "smallest", label: "সবচেয়ে ছোট ফাইল — Smallest file" },
];

/**
 * Admin media moderation, remade (seventeenth
 * surface of the admin remake program). The library
 * is PRODUCT IMAGES across every store — the only
 * media family an admin can act on. The summary also
 * counts the other stored families (banners, review
 * photos, branding, post covers, layout images) with
 * the orphan reaper's own reference census, so what
 * this page says is referenced is exactly what the
 * worker will never delete — and the orphan figure
 * is what the next worker cycle will collect.
 *
 * The delete is the canon shape: a reason is
 * REQUIRED, the seller is notified with it, and the
 * audit row keeps a full snapshot (the row and its
 * objects are gone afterwards). An image that is IN
 * USE — the product's primary photo, its only photo,
 * or pinned to a variant — is refused with the uses
 * named; the dialog then offers the stated force
 * override, never a silent cascade. A plain gallery
 * image deletes in one step.
 *
 * Honest limits, shown rather than hidden: the
 * uploader of an image is NOT recorded anywhere in
 * the schema, so the page shows the owning store,
 * never a person; the byte figure is original upload
 * bytes (derived WebP sizes are extra, unaccounted);
 * and a live image's audit history is normally empty
 * — the delete is the only audited media action, and
 * it removes the image it describes.
 */
export default function AdminMediaPage() {
  return (
    <AdminShell>
      <MediaModeration />
    </AdminShell>
  );
}

type DialogState = {
  id: string;
  title: string;
  /** Uses named by the server (409) or by an already-loaded detail. */
  usages: string[] | null;
  force: boolean;
} | null;

/** The delete guard's usage codes, in words. */
function usageLabel(usage: string): string {
  switch (usage) {
    case "primary":
      return "পণ্যের প্রাইমারি ছবি — the product's primary image";
    case "sole_image":
      return "পণ্যের একমাত্র ছবি — the product's only image";
    case "variant":
      return "ভ্যারিয়েন্টে আটকানো — pinned to a variant";
    default:
      return usage;
  }
}

function MediaModeration() {
  const { ready, token } = useAuth();
  const [items, setItems] = useState<AdminMediaItem[] | null>(null);
  const [summary, setSummary] = useState<AdminMediaSummary | null>(null);
  const [total, setTotal] = useState(0);
  const [page, setPage] = useState(1);
  const [sourceFilter, setSourceFilter] = useState<"" | "upload" | "external">("");
  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [storeSlug, setStoreSlug] = useState("");
  const [sort, setSort] = useState("newest");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [detail, setDetail] = useState<AdminMediaDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState<string | null>(null);
  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogReason, setDialogReason] = useState("");
  const [dialogError, setDialogError] = useState<string | null>(null);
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
      const list = await listAdminMedia(token, {
        store: storeSlug.trim() === "" ? undefined : storeSlug.trim(),
        source: sourceFilter === "" ? undefined : sourceFilter,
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
  }, [token, sourceFilter, storeSlug, debouncedSearch, sort, page]);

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
      setDetail(await getAdminMedia(token, id));
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "বিস্তারিত লোড হয়নি — Detail failed"
      );
    } finally {
      setDetailLoading(null);
    }
  }

  function openDialog(item: AdminMediaItem) {
    const known =
      detail?.id === item.id && detail.references.usages.length > 0
        ? detail.references.usages
        : null;
    setDialog({
      id: item.id,
      title: item.product_title,
      usages: known,
      force: known !== null,
    });
    setDialogReason("");
    setDialogError(null);
  }

  async function confirmDialog() {
    if (!token || !dialog) return;
    setBusy(true);
    setDialogError(null);
    try {
      await deleteAdminMedia(token, dialog.id, dialogReason, dialog.force);
      setNotice(
        `"${dialog.title}"-এর ছবিটি স্থায়ীভাবে মোছা হয়েছে — বিক্রেতাকে কারণসহ জানানো হয়েছে (অডিট লগে পূর্ণ বিবরণ রাখা হয়েছে)। — The image was permanently deleted; the seller was notified with the reason (full snapshot in the audit log).`
      );
      setDialog(null);
      setDetail(null);
      await reload();
    } catch (err) {
      if (err instanceof ApiCallError && err.status === 409) {
        const details = err.details as
          | { kind?: string; references?: string[] }
          | undefined;
        if (details?.kind === "media_in_use") {
          // The server named the uses: show them and
          // arm the stated force override — the admin
          // decides again, with the facts in front of
          // them. The reason they typed is kept.
          setDialog({
            ...dialog,
            usages: details.references ?? [],
            force: true,
          });
          setDialogError(err.message);
        } else {
          setDialogError(err.message);
        }
      } else if (err instanceof ApiCallError && err.status === 404) {
        setDialog(null);
        setError(
          "ছবিটি এর মধ্যেই মুছে গেছে — তালিকা নতুন করে লোড হয়েছে। — The image was already deleted; the list has been reloaded."
        );
        await reload();
      } else {
        setDialogError(err instanceof Error ? err.message : "মোছা যায়নি — Failed");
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
          মিডিয়া দেখতে <Link href="/login">সাইন ইন করুন — Sign in</Link>।
        </p>
      </main>
    );
  }

  const pageCount = Math.max(1, Math.ceil(total / PAGE_LIMIT));

  function sourceCount(value: "" | "upload" | "external"): number | null {
    if (!summary) return null;
    if (value === "") return summary.product_images_total;
    if (value === "upload") return summary.product_images_stored;
    return summary.product_images_external;
  }

  return (
    <main>
      <h1>মিডিয়া মডারেশন — Media moderation</h1>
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
        {SOURCE_FILTERS.map((filter) => {
          const count = sourceCount(filter.value);
          const active = sourceFilter === filter.value;
          return (
            <button
              key={filter.value || "all"}
              type="button"
              className={active ? "chip chip-active" : "chip"}
              aria-pressed={active}
              onClick={() => {
                setSourceFilter(filter.value);
                setPage(1);
              }}
            >
              {filter.label}
              {count !== null ? ` · ${formatCount(count)}` : ""}
            </button>
          );
        })}
      </p>

      {summary && (
        <p>
          <small>
            প্রাইমারি ছবি — Primary images:{" "}
            {formatCount(summary.product_images_primary)} · আপলোডের মোট
            বাইট (মূল ফাইল) — Original upload bytes:{" "}
            {formatBytes(summary.original_upload_bytes)} · ব্যানার ছবি —
            Banner images: {formatCount(summary.banner_images)} · রিভিউ
            ছবি — Review photos: {formatCount(summary.review_photos)} ·
            ব্র্যান্ডিং — Branding: {formatCount(summary.branding_images)} ·
            পোস্ট কভার — Post covers: {formatCount(summary.post_covers)} ·
            লেআউট ছবি — Layout images: {formatCount(summary.layout_images)} ·{" "}
            {summary.orphaned_objects === null
              ? "অনাথ অবজেক্ট গোনা যায়নি — Orphaned objects unavailable"
              : `অনাথ অবজেক্ট — Orphaned objects: ${formatCount(summary.orphaned_objects)}`}
          </small>
          <br />
          <small>
            অনাথ অবজেক্টগুলো পরের ওয়ার্কার চক্রে মুছে যায় — কোনো রেফারেন্স
            ছাড়া ফাইল রাখা হয় না। আপলোডকারীর নাম কোথাও রেকর্ড করা হয় না —
            তাই এখানে শুধু স্টোর দেখানো হয়, কোনো ব্যক্তি নয়। (Orphaned
            objects are collected by the next worker cycle. The uploader is
            not recorded anywhere, so the store is shown — never a person.)
          </small>
        </p>
      )}

      <p>
        <label>
          খুঁজুন — Search{" "}
          <input
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="পণ্যের নাম, ফাইলের নাম বা স্টোর — product, filename or store"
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
          <p>এই ফিল্টারে কোনো ছবি নেই। (No images match this filter.)</p>
        </EmptyState>
      ) : (
        <ul className="content-list">
          {items.map((item) => {
            const isDetail = detail?.id === item.id;
            const storeSuspended = item.store_status !== "active";
            return (
              <li key={item.id}>
                {/* eslint-disable-next-line @next/next/no-img-element */}
                <img
                  src={item.url_card}
                  alt={item.alt_text ?? ""}
                  width={96}
                  height={96}
                  loading="lazy"
                />{" "}
                <strong>{item.product_title}</strong>{" "}
                {item.is_primary && (
                  <Badge tone="muted">প্রাইমারি — Primary</Badge>
                )}{" "}
                <Badge tone="muted">
                  {item.source === "upload"
                    ? "আপলোড — Upload"
                    : "বাইরের লিংক — External"}
                </Badge>{" "}
                {storeSuspended && (
                  <Badge tone="danger">স্টোর স্থগিত — Store suspended</Badge>
                )}
                <br />
                <small>
                  <Link href={`/${item.store_slug}`}>{item.store_name}</Link>{" "}
                  · /{item.store_slug}
                  {item.width !== null &&
                    item.height !== null &&
                    ` · ${formatCount(item.width)}×${formatCount(item.height)}`}
                  {item.size_bytes !== null &&
                    ` · ${formatBytes(item.size_bytes)}`}
                  {item.original_filename &&
                    ` · ${item.original_filename}`}
                  {" · "}
                  {formatDhakaDateTime(item.created_at)}
                </small>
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
                      : "ব্যবহার ও ইতিহাস — Usage & history"}
                </Button>{" "}
                <Button
                  size="sm"
                  variant="danger"
                  onClick={() => openDialog(item)}
                >
                  মুছুন — Delete
                </Button>
                {isDetail && detail && (
                  <div className="content-detail">
                    <h3>ব্যবহার — Usage</h3>
                    <p>
                      <small>
                        পণ্য — Product:{" "}
                        <Link href={`/products/${detail.references.product_id}`}>
                          {detail.references.product_title}
                        </Link>{" "}
                        ({detail.references.product_status}
                        {detail.references.product_taken_down &&
                          ", প্ল্যাটফর্ম সরিয়েছে — platform taken down"})
                        {" · "}স্টোর — Store: {detail.references.store_name}{" "}
                        (/{detail.references.store_slug})
                        {" · "}পণ্যের মোট ছবি — Images on product:{" "}
                        {formatCount(detail.references.product_image_count)}
                        {detail.references.variant &&
                          ` · ভ্যারিয়েন্ট — Variant: ${detail.references.variant.name}${detail.references.variant.sku ? ` (SKU: ${detail.references.variant.sku})` : ""}`}
                      </small>
                    </p>
                    {detail.references.usages.length === 0 ? (
                      <p>
                        <small>
                          বিশেষ কোনো ব্যবহার নেই — এটি সাধারণ গ্যালারি ছবি;
                          মুছলে শুধু গ্যালারি থেকেই যাবে। (No special use —
                          a plain gallery image; deleting removes it from
                          the gallery only.)
                        </small>
                      </p>
                    ) : (
                      <ul>
                        {detail.references.usages.map((usage) => (
                          <li key={usage}>
                            <small>{usageLabel(usage)}</small>
                          </li>
                        ))}
                      </ul>
                    )}
                    <p>
                      <small>
                        {detail.storage_key &&
                          `স্টোরেজ কী — Storage key: ${detail.storage_key} · `}
                        {detail.content_hash &&
                          `হ্যাশ — SHA-256: ${detail.content_hash} · `}
                        <a
                          href={detail.url_original}
                          target="_blank"
                          rel="noreferrer"
                        >
                          পূর্ণ আকার — Full size
                        </a>
                      </small>
                    </p>
                    <h3>অডিট ইতিহাস — Audit history</h3>
                    {detail.audit_entries.length === 0 ? (
                      <p>
                        <small>
                          এই ছবিতে কোনো অ্যাডমিন কাজের রেকর্ড নেই — লাইভ
                          ছবির ক্ষেত্রে এটাই স্বাভাবিক: একমাত্র অডিট হওয়া
                          মিডিয়া কাজ হলো মোছা, আর তা ছবিটিকেই সরিয়ে দেয়।
                          (No admin actions recorded — normal for a live
                          image: the delete is the only audited media
                          action, and it removes the image it describes.)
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
        open={dialog !== null}
        onClose={() => setDialog(null)}
        title="ছবি মুছুন — Delete image"
        variant="danger"
        busy={busy}
        error={dialogError}
        onConfirm={() => void confirmDialog()}
        confirmLabel={
          dialog?.force
            ? "তবুও মুছুন — Delete anyway"
            : "মুছুন — Delete"
        }
        confirmDisabled={dialogReason.trim() === ""}
      >
        <p>
          <strong>{dialog?.title}</strong>-এর এই ছবিটি স্থায়ীভাবে মুছে
          যাবে — ডাটাবেসের সারি ও সংরক্ষিত ফাইল দুটোই। বিক্রেতা কারণসহ
          নোটিফিকেশন পাবেন, আর অডিট লগে ছবিটির পূর্ণ বিবরণ থেকে যাবে।
        </p>
        <p>
          <small>
            The row and the stored files are permanently deleted. The
            seller is notified with the reason, and the audit log keeps a
            full snapshot of what was removed.
          </small>
        </p>
        {dialog?.usages && dialog.usages.length > 0 && (
          <>
            <p>
              <strong>
                এই ছবিটি ব্যবহারে আছে — This image is in use:
              </strong>
            </p>
            <ul>
              {dialog.usages.map((usage) => (
                <li key={usage}>
                  <small>{usageLabel(usage)}</small>
                </li>
              ))}
            </ul>
            <p>
              <small>
                তবুও মুছলে: প্রাইমারি হলে পরের ছবিটি প্রাইমারি হবে; একমাত্র
                ছবি হলে পণ্যটি ছবিহীন হয়ে যাবে; ভ্যারিয়েন্টের ছবি গেলে
                ভ্যারিয়েন্টটি ছবিহীন থাকবে; আর পুরনো অর্ডারের পৃষ্ঠায়ও
                পণ্যের বর্তমান প্রাইমারি ছবিই দেখায় — সেখানেও বদল দেখা
                যাবে। (Deleting anyway: the next image becomes primary; a
                sole image leaves the product imageless; a variant loses
                its image; and order pages show the product&apos;s CURRENT
                primary, so they change too.)
              </small>
            </p>
          </>
        )}
        <label>
          মোছার কারণ (আবশ্যক) — Reason (required){" "}
          <textarea
            value={dialogReason}
            onChange={(e) => setDialogReason(e.target.value)}
            rows={3}
            maxLength={500}
            placeholder="বিক্রেতা এই কারণটি দেখবেন — the seller will read this reason"
          />
        </label>
      </Dialog>
    </main>
  );
}
