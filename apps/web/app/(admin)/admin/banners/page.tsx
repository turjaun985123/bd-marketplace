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
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import {
  ApiCallError,
  bannerStatusLabel,
  createAdminBanner,
  deleteAdminBanner,
  deleteAdminBannerImage,
  getAdminBanner,
  listAdminBanners,
  reorderAdminBanners,
  updateAdminBanner,
  uploadAdminBannerImage,
  type AdminBanner,
  type AdminBannerDetail,
  type AdminBannerList,
  type BannerInput,
} from "@/lib/api";
import {
  formatCount,
  formatDhakaDateTime,
  isoToLocalInput,
  localInputToIso,
} from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "live", label: bannerStatusLabel("live") },
  { value: "scheduled", label: bannerStatusLabel("scheduled") },
  { value: "expired", label: bannerStatusLabel("expired") },
  { value: "inactive", label: bannerStatusLabel("inactive") },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "carousel", label: "ক্যারোসেলের ক্রম — Carousel order" },
  { value: "newest", label: "সবচেয়ে নতুন আগে — Newest first" },
  { value: "oldest", label: "সবচেয়ে পুরনো আগে — Oldest first" },
  { value: "ending_soon", label: "আগে শেষ হবে যেগুলো — Ending soonest" },
];

const VALID_STATUSES = ["live", "scheduled", "expired", "inactive"];

function statusTone(status: string): "brand" | "accent" | "muted" | "danger" {
  switch (status) {
    case "live":
      return "brand";
    case "scheduled":
      return "accent";
    case "expired":
      return "danger";
    default:
      return "muted";
  }
}

/**
 * Admin home banners — the home page hero carousel, remade
 * after the surface analysis of the admin remake program
 * (twelfth surface). What an admin can do here, and what
 * the API guarantees behind it:
 *
 * - See every banner with its lifecycle derived SERVER-side
 *   by the one rule the home feed applies (active flag +
 *   half-open window): live / scheduled / expired /
 *   inactive. The summary on top is the whole queue, never
 *   the filtered page, and it states the feed's 10-banner
 *   cap honestly — a banner can be "live" here and still
 *   not be carried if more than 10 are live.
 * - Create and edit through dialogs. Every write is
 *   audited in the same transaction (banner.* in the audit
 *   log). Saving an edit that changes nothing is a 409 —
 *   this page closes the dialog, marks the row and reloads
 *   instead of pretending a write happened.
 * - Clear a window bound: emptying a Starts/Ends field in
 *   the edit dialog now really clears it (an explicit null
 *   is tri-state — absent would keep the stored bound).
 *   Before the remake a bound set by mistake could never
 *   be removed short of deleting the banner.
 * - Reorder with the ↑/↓ buttons: the whole carousel order
 *   is restamped 0..n in one audited transaction.
 * - Delete — behind a danger dialog that says plainly what
 *   is destroyed (the row and its uploaded image objects)
 *   and what survives (the click counts, which keep
 *   counting in the platform totals but lose this banner's
 *   name). Switching a banner off is the reversible
 *   removal; delete is the purge.
 *
 * Click counts on the detail are RAW click events from the
 * public beacon — bots and repeats included, no
 * impressions tracked — so they are shown as counts, never
 * as a rate or a ranking.
 */
export default function AdminBannersPage() {
  return (
    <AdminShell>
      <Suspense fallback={<p>লোড হচ্ছে…</p>}>
        <Banners />
      </Suspense>
    </AdminShell>
  );
}

type DialogState =
  | { kind: "create" }
  | { kind: "edit"; banner: AdminBanner }
  | { kind: "delete"; banner: AdminBanner }
  | { kind: "removeImage"; banner: AdminBanner }
  | null;

function Banners() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const initialStatus = (() => {
    const param = searchParams.get("status") ?? "";
    return VALID_STATUSES.includes(param) ? param : "";
  })();

  const [status, setStatus] = useState(initialStatus);
  const [sort, setSort] = useState("carousel");
  const [qInput, setQInput] = useState("");
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);

  const [list, setList] = useState<AdminBannerList | null>(null);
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
  const [detail, setDetail] = useState<AdminBannerDetail | null>(null);
  const [detailError, setDetailError] = useState(false);
  const [loadingDetailId, setLoadingDetailId] = useState<string | null>(null);

  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [formBusy, setFormBusy] = useState(false);
  const [moveBusy, setMoveBusy] = useState(false);

  // The create/edit form. On edit, `formOriginal` keeps the
  // banner so an untouched datetime field can send its
  // stored instant verbatim (the datetime-local input only
  // carries minutes — re-converting an untouched field
  // would silently truncate stored seconds).
  const [formOriginal, setFormOriginal] = useState<AdminBanner | null>(null);
  const [title, setTitle] = useState("");
  const [subtitle, setSubtitle] = useState("");
  const [linkUrl, setLinkUrl] = useState("");
  const [externalImageUrl, setExternalImageUrl] = useState("");
  const [position, setPosition] = useState("0");
  const [startsAt, setStartsAt] = useState("");
  const [endsAt, setEndsAt] = useState("");
  const [isActive, setIsActive] = useState(true);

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
      const next = await listAdminBanners(token, {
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
      setDetail(await getAdminBanner(token, id));
    } catch {
      setDetailError(true);
    } finally {
      setLoadingDetailId(null);
    }
  }

  async function toggleDetail(banner: AdminBanner) {
    if (expandedId === banner.id) {
      setExpandedId(null);
      setDetail(null);
      return;
    }
    setExpandedId(banner.id);
    setDetail(null);
    await loadDetail(banner.id);
  }

  // ------------------------------------------------------------------
  // Dialogs: create / edit / delete / remove image
  // ------------------------------------------------------------------

  function openCreate() {
    setFormOriginal(null);
    setTitle("");
    setSubtitle("");
    setLinkUrl("");
    setExternalImageUrl("");
    setPosition("0");
    setStartsAt("");
    setEndsAt("");
    setIsActive(true);
    setDialogError(null);
    setDialog({ kind: "create" });
  }

  function openEdit(banner: AdminBanner) {
    setFormOriginal(banner);
    setTitle(banner.title);
    setSubtitle(banner.subtitle ?? "");
    setLinkUrl(banner.link_url ?? "");
    // The stored hotlink is part of the admin view now, so
    // the field shows the real current value: editing it
    // replaces the image source, emptying it clears the
    // hotlink (an uploaded image is untouched by this
    // field — removing that is the separate Remove image
    // action).
    setExternalImageUrl(banner.external_image_url ?? "");
    setPosition(String(banner.position));
    setStartsAt(isoToLocalInput(banner.starts_at));
    setEndsAt(isoToLocalInput(banner.ends_at));
    setIsActive(banner.is_active);
    setDialogError(null);
    setDialog({ kind: "edit", banner });
  }

  function openAction(kind: "delete" | "removeImage", banner: AdminBanner) {
    setDialogError(null);
    setDialog({ kind, banner });
  }

  function closeDialog() {
    if (formBusy) return;
    setDialog(null);
    setDialogError(null);
  }

  /** The ISO value for a datetime field: an untouched
   * field sends the stored instant verbatim; an emptied
   * field sends null (on update: clear the bound; on
   * create: no bound); a changed field converts. */
  function fieldIso(value: string, originalIso: string | null): string | null {
    if (value === "") return null;
    if (originalIso && value === isoToLocalInput(originalIso)) {
      return originalIso;
    }
    return localInputToIso(value);
  }

  function buildInput(): BannerInput {
    const editing = dialog?.kind === "edit" ? formOriginal : null;
    return {
      title: title.trim(),
      subtitle: subtitle.trim(),
      link_url: linkUrl.trim(),
      external_image_url: externalImageUrl.trim(),
      position: Number.parseInt(position, 10) || 0,
      starts_at: fieldIso(startsAt, editing?.starts_at ?? null),
      ends_at: fieldIso(endsAt, editing?.ends_at ?? null),
      is_active: isActive,
    };
  }

  async function submitForm() {
    if (!token || !dialog || (dialog.kind !== "create" && dialog.kind !== "edit")) {
      return;
    }
    if (title.trim() === "") {
      setDialogError("শিরোনাম আবশ্যক — A title is required.");
      return;
    }
    setFormBusy(true);
    setDialogError(null);
    try {
      const input = buildInput();
      if (dialog.kind === "create") {
        await createAdminBanner(token, { ...input, title: title.trim() });
        setNotice("ব্যানার তৈরি হয়েছে — Banner created.");
      } else {
        await updateAdminBanner(token, dialog.banner.id, input);
        setNotice("ব্যানার আপডেট হয়েছে — Banner updated.");
      }
      setDialog(null);
      await load();
    } catch (err) {
      if (
        dialog.kind === "edit" &&
        err instanceof ApiCallError &&
        err.status === 409
      ) {
        // The no-op / changed-underneath answer: freeze the
        // row, show the server's message at page level and
        // reload the authoritative state.
        const id = dialog.banner.id;
        setDialog(null);
        setConflictedIds((prev) => new Set(prev).add(id));
        setPageError(err.message);
        await load();
      } else {
        setDialogError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      setFormBusy(false);
    }
  }

  async function confirmDelete() {
    if (!token || dialog?.kind !== "delete") return;
    setFormBusy(true);
    setDialogError(null);
    try {
      await deleteAdminBanner(token, dialog.banner.id);
      setNotice("ব্যানার মোছা হয়েছে — Banner deleted.");
      setDialog(null);
      if (expandedId === dialog.banner.id) {
        setExpandedId(null);
        setDetail(null);
      }
      await load();
    } catch (err) {
      setDialogError(err instanceof Error ? err.message : String(err));
    } finally {
      setFormBusy(false);
    }
  }

  async function confirmRemoveImage() {
    if (!token || dialog?.kind !== "removeImage") return;
    setFormBusy(true);
    setDialogError(null);
    try {
      await deleteAdminBannerImage(token, dialog.banner.id);
      setNotice("ব্যানারের ছবি মোছা হয়েছে — Banner image removed.");
      setDialog(null);
      await load();
    } catch (err) {
      setDialogError(err instanceof Error ? err.message : String(err));
    } finally {
      setFormBusy(false);
    }
  }

  // ------------------------------------------------------------------
  // Row actions: upload, reorder
  // ------------------------------------------------------------------

  async function onUpload(banner: AdminBanner, file: File | null) {
    if (!token || !file) return;
    setPageError(null);
    setNotice(null);
    try {
      await uploadAdminBannerImage(token, banner.id, file);
      setNotice("ছবি আপলোড হয়েছে — Banner image uploaded.");
      await load();
    } catch (err) {
      setPageError(err instanceof Error ? err.message : String(err));
    }
  }

  /** Move one banner in the CAROUSEL order: the reorder
   * endpoint takes the whole set, so fetch the full
   * carousel order, swap the neighbours there, and put it
   * back — the swap is correct whatever page or filter the
   * admin is looking at. */
  async function move(banner: AdminBanner, dir: -1 | 1) {
    if (!token || moveBusy) return;
    setMoveBusy(true);
    setPageError(null);
    setNotice(null);
    try {
      const all = await listAdminBanners(token, {
        page: 1,
        limit: 100,
        sort: "carousel",
      });
      if (all.total > all.items.length) {
        setPageError(
          "ব্যানার অনেক বেশি — এই পেজ থেকে ক্রম বদলানো যাবে না। (Too many banners to reorder from here.)"
        );
        return;
      }
      const ids = all.items.map((item) => item.id);
      const index = ids.indexOf(banner.id);
      const swap = index + dir;
      if (index < 0 || swap < 0 || swap >= ids.length) return;
      const next = [...ids];
      next[index] = ids[swap];
      next[swap] = ids[index];
      await reorderAdminBanners(token, next);
      setNotice("ক্যারোসেলের ক্রম বদলেছে — Carousel order updated.");
      await load();
    } catch (err) {
      setPageError(err instanceof Error ? err.message : String(err));
    } finally {
      setMoveBusy(false);
    }
  }

  const totalPages = list ? Math.max(1, Math.ceil(list.total / PAGE_LIMIT)) : 1;

  return (
    <>
      <div className="admin-overview-head">
        <div>
          <h2>হোম ব্যানার — Home banners</h2>
          <p className="admin-muted">
            সর্বশেষ হালনাগাদ: {asOf ? formatDhakaDateTime(asOf) : "—"} (ঢাকা সময়)
          </p>
        </div>
        <div>
          <Button onClick={openCreate} variant="primary">
            + নতুন ব্যানার — New banner
          </Button>{" "}
          <Button onClick={reload}>↻ হালনাগাদ করুন — Refresh</Button>
        </div>
      </div>
      <p className="admin-muted">
        হোমপেজের হিরো ক্যারোসেল — ব্যানারগুলো হোম ফিডে যায়: শুধু সক্রিয়,
        যার উইন্ডো বর্তমান সময়কে ধরে (শুরুর মুহূর্ত থেকে শেষের আগের
        মুহূর্ত পর্যন্ত), পজিশন অনুযায়ী, সর্বোচ্চ ১০টি। (The home page
        hero carousel. The home feed carries only active banners whose
        window covers now — from the start instant up to but not including
        the end — in position order, at most 10.)
      </p>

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
            placeholder="শিরোনাম / সাবটাইটেল / লিংক"
          />
        </label>
      </div>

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
          <p>ব্যানার লোড করা যায়নি — Couldn&apos;t load banners.</p>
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
          {list.items.map((banner) => (
            <BannerRow
              key={banner.id}
              banner={banner}
              conflicted={conflictedIds.has(banner.id)}
              expanded={expandedId === banner.id}
              detail={expandedId === banner.id ? detail : null}
              detailError={expandedId === banner.id && detailError}
              detailLoading={loadingDetailId === banner.id}
              moveBusy={moveBusy}
              onToggleDetail={() => void toggleDetail(banner)}
              onRetryDetail={() => void loadDetail(banner.id)}
              onEdit={() => openEdit(banner)}
              onDelete={() => openAction("delete", banner)}
              onRemoveImage={() => openAction("removeImage", banner)}
              onUpload={(file) => void onUpload(banner, file)}
              onMove={(dir) => void move(banner, dir)}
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
        variant={dialog?.kind === "delete" ? "danger" : "default"}
        onConfirm={
          dialog?.kind === "delete"
            ? () => void confirmDelete()
            : dialog?.kind === "removeImage"
              ? () => void confirmRemoveImage()
              : undefined
        }
        confirmLabel={
          dialog?.kind === "delete"
            ? "মুছুন — Delete"
            : "ছবি মুছুন — Remove image"
        }
        busy={formBusy}
        error={dialogError}
      >
        {dialog?.kind === "create" || dialog?.kind === "edit" ? (
          <BannerForm
            editing={dialog.kind === "edit"}
            banner={dialog.kind === "edit" ? dialog.banner : null}
            title={title}
            onTitleChange={setTitle}
            subtitle={subtitle}
            onSubtitleChange={setSubtitle}
            linkUrl={linkUrl}
            onLinkUrlChange={setLinkUrl}
            externalImageUrl={externalImageUrl}
            onExternalImageUrlChange={setExternalImageUrl}
            position={position}
            onPositionChange={setPosition}
            startsAt={startsAt}
            onStartsAtChange={setStartsAt}
            endsAt={endsAt}
            onEndsAtChange={setEndsAt}
            isActive={isActive}
            onIsActiveChange={setIsActive}
            busy={formBusy}
            onSubmit={() => void submitForm()}
          />
        ) : null}
        {dialog?.kind === "delete" ? (
          <div>
            <p>
              <strong>{dialog.banner.title}</strong> — এই ব্যানারটি স্থায়ীভাবে
              মোছা হবে। (This banner will be permanently deleted.)
            </p>
            <ul>
              <li>
                আপলোড করা ছবির সব অবজেক্টও মুছে যাবে — ফেরত আনা যাবে না।
                (Its uploaded image objects are destroyed too — this cannot
                be undone.)
              </li>
              <li>
                ক্লিকের হিসাব প্ল্যাটফর্মের মোটে থেকে যাবে, কিন্তু এই
                ব্যানারের নামে আর থাকবে না। (Its click counts stay in the
                platform totals but lose this banner&apos;s name.)
              </li>
              <li>
                শুধু হোম থেকে সরাতে চাইলে মোছার বদলে ব্যানারটি বন্ধ
                (inactive) করুন — সেটি ফেরত আনা যায়। (To merely remove it
                from the home page, switch it off instead — that is
                reversible.)
              </li>
            </ul>
          </div>
        ) : null}
        {dialog?.kind === "removeImage" ? (
          <div>
            <p>
              <strong>{dialog.banner.title}</strong> — আপলোড করা ছবিটি মুছে
              যাবে; ব্যানারটি টেক্সট-মাত্র হয়ে থাকবে। (The uploaded image
              will be deleted; the banner stays as a text-only slot.)
            </p>
          </div>
        ) : null}
      </Dialog>
    </>
  );
}

function dialogTitle(dialog: DialogState): string {
  switch (dialog?.kind) {
    case "create":
      return "নতুন ব্যানার — New banner";
    case "edit":
      return "ব্যানার সম্পাদনা — Edit banner";
    case "delete":
      return "ব্যানার মুছুন — Delete banner";
    case "removeImage":
      return "ব্যানারের ছবি মুছুন — Remove banner image";
    default:
      return "";
  }
}

function emptyTitle(status: string, q: string): string {
  if (q) return "খোঁজে কোনো ব্যানার মেলেনি — No banners match the search";
  if (status) return "এই অবস্থায় কোনো ব্যানার নেই — No banners in this state";
  return "কোনো ব্যানার নেই — No banners yet";
}

function emptyBody(status: string, q: string): string {
  if (q)
    return "শিরোনাম, সাবটাইটেল বা লিংকের অংশ দিয়ে খুঁজে দেখুন। (Search matches title, subtitle and link text.)";
  if (status) return "ফিল্টার বদলে আবার দেখুন। (Change the filters to see more.)";
  return "প্রথম ব্যানার তৈরি করলেই হিরো ক্যারোসেল চালু হবে। (The hero carousel starts with the first banner.)";
}

// ---------------------------------------------------------------------------
// Summary strip: lifecycle chips + feed-cap and image facts
// ---------------------------------------------------------------------------

function SummaryStrip({
  summary,
  activeStatus,
  onPick,
}: {
  summary: AdminBannerList["summary"];
  activeStatus: string;
  onPick: (status: string) => void;
}) {
  const chips: { status: string; label: string; count: number }[] = [
    { status: "", label: "সব ব্যানার", count: summary.total },
    { status: "live", label: bannerStatusLabel("live"), count: summary.live },
    {
      status: "scheduled",
      label: bannerStatusLabel("scheduled"),
      count: summary.scheduled,
    },
    { status: "expired", label: bannerStatusLabel("expired"), count: summary.expired },
    {
      status: "inactive",
      label: bannerStatusLabel("inactive"),
      count: summary.inactive,
    },
  ];
  return (
    <div className="pipeline-row" aria-label="ব্যানার সারাংশ — Banner summary">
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
          হোম ফিডে যাচ্ছে: {formatCount(summary.in_feed)}টি
        </Badge>
      </span>
      {summary.overflow > 0 ? (
        <span className="pipeline-chip">
          <Badge tone="danger">
            লাইভ কিন্তু ক্যাপের বাইরে: {formatCount(summary.overflow)}টি (ফিড
            সর্বোচ্চ ১০টি নেয়)
          </Badge>
        </span>
      ) : null}
      <span className="pipeline-chip">
        <Badge tone="muted">
          ২৪ ঘণ্টায় শেষ: {formatCount(summary.ending_within_24h)}টি · ৭ দিনে
          শেষ: {formatCount(summary.ending_within_7d)}টি
        </Badge>
      </span>
      <span className="pipeline-chip">
        <Badge tone="muted">
          ছবি: আপলোড {formatCount(summary.with_upload)}টি · হটলিংক{" "}
          {formatCount(summary.with_external_image)}টি · টেক্সট-মাত্র{" "}
          {formatCount(summary.text_only)}টি
        </Badge>
      </span>
    </div>
  );
}

// ---------------------------------------------------------------------------
// One banner card
// ---------------------------------------------------------------------------

function BannerRow({
  banner,
  conflicted,
  expanded,
  detail,
  detailError,
  detailLoading,
  moveBusy,
  onToggleDetail,
  onRetryDetail,
  onEdit,
  onDelete,
  onRemoveImage,
  onUpload,
  onMove,
}: {
  banner: AdminBanner;
  conflicted: boolean;
  expanded: boolean;
  detail: AdminBannerDetail | null;
  detailError: boolean;
  detailLoading: boolean;
  moveBusy: boolean;
  onToggleDetail: () => void;
  onRetryDetail: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onRemoveImage: () => void;
  onUpload: (file: File | null) => void;
  onMove: (dir: -1 | 1) => void;
}) {
  return (
    <article className="card">
      <div className="admin-overview-head">
        <div>
          <h3>
            {banner.title}{" "}
            <Badge tone={statusTone(banner.status)}>
              {bannerStatusLabel(banner.status)}
            </Badge>{" "}
            <Badge tone="muted">
              {banner.image_source === "upload"
                ? "ছবি: আপলোড — Uploaded"
                : banner.image_source === "external"
                  ? "ছবি: হটলিংক — Hotlinked"
                  : "টেক্সট-মাত্র — Text only"}
            </Badge>
          </h3>
          {banner.image_url ? (
            // eslint-disable-next-line @next/next/no-img-element
            <img
              src={banner.image_url}
              alt=""
              style={{
                width: 160,
                height: 90,
                objectFit: "cover",
                borderRadius: 6,
              }}
            />
          ) : null}
          {banner.subtitle ? <p>{banner.subtitle}</p> : null}
          <p className="admin-muted">
            পজিশন {formatCount(banner.position)} ·{" "}
            {banner.link_url ? (
              <>
                লিংক: <code>{banner.link_url}</code>
              </>
            ) : (
              "লিংক নেই — No link"
            )}
          </p>
          <p className="admin-muted">
            {banner.starts_at || banner.ends_at ? (
              <>
                {banner.starts_at
                  ? formatDhakaDateTime(banner.starts_at)
                  : "শুরু থেকে — From the beginning"}{" "}
                →{" "}
                {banner.ends_at
                  ? formatDhakaDateTime(banner.ends_at)
                  : "অনির্দিষ্ট — Open-ended"}
              </>
            ) : (
              "সবসময় — Always (no window)"
            )}
          </p>
        </div>
        <div>
          <Button size="sm" onClick={() => onMove(-1)} disabled={moveBusy}>
            ↑ উপরে — Up
          </Button>{" "}
          <Button size="sm" onClick={() => onMove(1)} disabled={moveBusy}>
            ↓ নিচে — Down
          </Button>{" "}
          <Button size="sm" onClick={onToggleDetail}>
            {expanded ? "বিস্তারিত লুকান — Hide detail" : "বিস্তারিত — Detail"}
          </Button>{" "}
          <Button size="sm" onClick={onEdit}>
            সম্পাদনা — Edit
          </Button>{" "}
          <label>
            <Button size="sm">ছবি আপলোড — Upload image</Button>
            <input
              type="file"
              accept="image/*"
              hidden
              onChange={(e) => {
                onUpload(e.target.files?.[0] ?? null);
                e.target.value = "";
              }}
            />
          </label>{" "}
          {banner.image_source === "upload" ? (
            <Button size="sm" onClick={onRemoveImage}>
              ছবি মুছুন — Remove image
            </Button>
          ) : null}{" "}
          {banner.status === "scheduled" && banner.starts_at ? (
            <Link
              href={`/admin/home-preview?at=${encodeURIComponent(banner.starts_at)}`}
            >
              <Button size="sm">শুরুর মুহূর্তে প্রিভিউ — Preview at start</Button>
            </Link>
          ) : banner.is_active ? (
            <Link href="/admin/home-preview">
              <Button size="sm">হোম প্রিভিউ — Home preview</Button>
            </Link>
          ) : null}{" "}
          <Button size="sm" variant="danger" onClick={onDelete}>
            মুছুন — Delete
          </Button>
        </div>
      </div>

      {conflicted ? (
        <p role="alert" className="payout-warning">
          এই ব্যানারটি আপডেটের সময় বদলে গিয়েছিল — সর্বশেষ অবস্থা লোড করা
          হয়েছে। (This banner changed while you edited it — the latest state
          has been reloaded.)
        </p>
      ) : null}

      {expanded ? (
        <div>
          {detailLoading ? <p>লোড হচ্ছে…</p> : null}
          {detailError ? (
            <div className="admin-error">
              <p>বিস্তারিত লোড করা যায়নি — Couldn&apos;t load the detail.</p>
              <Button size="sm" onClick={onRetryDetail}>
                আবার চেষ্টা করুন — Retry
              </Button>
            </div>
          ) : null}
          {detail ? <BannerDetail detail={detail} /> : null}
        </div>
      ) : null}
    </article>
  );
}

function BannerDetail({ detail }: { detail: AdminBannerDetail }) {
  return (
    <div>
      <p>
        ক্লিক: মোট {formatCount(detail.clicks_total)}টি · আজ (ঢাকা){" "}
        {formatCount(detail.clicks_today)}টি — কাঁচা ক্লিক ইভেন্ট; বট ও
        পুনরাবৃত্তি গণনায় আছে, ইমপ্রেশন গোনা হয় না, তাই কোনো হার (CTR)
        দেখানো হয় না। (Raw click events — bots and repeats included; no
        impressions are tracked, so no click-through rate exists.)
      </p>
      <p className="admin-muted">
        তৈরি: {formatDhakaDateTime(detail.created_at)} · শেষ আপডেট:{" "}
        {formatDhakaDateTime(detail.updated_at)}
        {detail.external_image_url ? (
          <>
            {" "}
            · হটলিংক: <code>{detail.external_image_url}</code>
          </>
        ) : null}
      </p>
      <h4>অডিট ইতিহাস — Audit history</h4>
      {detail.audit_entries.length === 0 ? (
        <p className="admin-muted">
          কোনো অডিট এন্ট্রি নেই — এই ব্যানারটি রিমেকের আগের তৈরি হতে পারে।
          (No audit entries — this banner may predate the remake.)
        </p>
      ) : (
        <ul>
          {detail.audit_entries.map((entry) => (
            <li key={entry.id}>
              <code>{entry.action}</code> —{" "}
              {formatDhakaDateTime(entry.created_at)} · অ্যাডমিন{" "}
              {entry.admin_phone_masked}
              {entry.detail ? (
                <>
                  {" "}
                  <code>{JSON.stringify(entry.detail)}</code>
                </>
              ) : null}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------
// The create/edit form (inside the Dialog)
// ---------------------------------------------------------------------------

function BannerForm({
  editing,
  banner,
  title,
  onTitleChange,
  subtitle,
  onSubtitleChange,
  linkUrl,
  onLinkUrlChange,
  externalImageUrl,
  onExternalImageUrlChange,
  position,
  onPositionChange,
  startsAt,
  onStartsAtChange,
  endsAt,
  onEndsAtChange,
  isActive,
  onIsActiveChange,
  busy,
  onSubmit,
}: {
  editing: boolean;
  banner: AdminBanner | null;
  title: string;
  onTitleChange: (value: string) => void;
  subtitle: string;
  onSubtitleChange: (value: string) => void;
  linkUrl: string;
  onLinkUrlChange: (value: string) => void;
  externalImageUrl: string;
  onExternalImageUrlChange: (value: string) => void;
  position: string;
  onPositionChange: (value: string) => void;
  startsAt: string;
  onStartsAtChange: (value: string) => void;
  endsAt: string;
  onEndsAtChange: (value: string) => void;
  isActive: boolean;
  onIsActiveChange: (value: boolean) => void;
  busy: boolean;
  onSubmit: () => void;
}) {
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        onSubmit();
      }}
    >
      <label>
        শিরোনাম (আবশ্যক) — Title (required)
        <input
          value={title}
          onChange={(e) => onTitleChange(e.target.value)}
          required
          maxLength={200}
        />
      </label>
      <label>
        সাবটাইটেল — Subtitle{editing ? " (খালি রাখলে মোছা হবে — empty clears)" : ""}
        <input
          value={subtitle}
          onChange={(e) => onSubtitleChange(e.target.value)}
          maxLength={300}
        />
      </label>
      <label>
        লিংক — Link (সাইটের ভেতরের পথ যেমন /browse, বা পূর্ণ https://
        ঠিকানা){editing ? " — খালি রাখলে মোছা হবে (empty clears)" : ""}
        <input
          value={linkUrl}
          onChange={(e) => onLinkUrlChange(e.target.value)}
          placeholder="/browse অথবা https://…"
        />
      </label>
      <label>
        বাইরের ছবির URL — External image URL
        {banner?.image_source === "upload"
          ? " (সতর্কতা: এই ব্যানারে আপলোড করা ছবি আছে — এখানে URL বসিয়ে সংরক্ষণ করলে আপলোড করা ছবিটি মুছে যাবে এবং হটলিংকটাই ছবির উৎস হবে)"
          : editing
            ? " — খালি রাখলে হটলিংক মোছা হবে (empty clears the hotlink)"
            : ""}
        <input
          value={externalImageUrl}
          onChange={(e) => onExternalImageUrlChange(e.target.value)}
          placeholder="https://…"
        />
      </label>
      <label>
        পজিশন — Position (ছোট আগে — smaller first)
        <input
          type="number"
          value={position}
          onChange={(e) => onPositionChange(e.target.value)}
        />
      </label>
      <label>
        শুরু (ঢাকা সময়) — Starts (Dhaka time)
        {editing
          ? " — ফাঁকা রাখলে শুরুর সীমা মোছা হবে (empty clears the start bound)"
          : ""}
        <input
          type="datetime-local"
          value={startsAt}
          onChange={(e) => onStartsAtChange(e.target.value)}
        />
      </label>
      <label>
        শেষ (ঢাকা সময়) — Ends (Dhaka time)
        {editing
          ? " — ফাঁকা রাখলে শেষের সীমা মোছা হবে (empty clears the end bound)"
          : ""}
        <input
          type="datetime-local"
          value={endsAt}
          onChange={(e) => onEndsAtChange(e.target.value)}
        />
      </label>
      <label>
        <input
          type="checkbox"
          checked={isActive}
          onChange={(e) => onIsActiveChange(e.target.checked)}
        />{" "}
        সক্রিয় — Active (বন্ধ থাকলে উইন্ডো যাই হোক হোমে যাবে না — off means
        never on the home page, whatever the window says)
      </label>
      <div>
        <Button type="submit" variant="primary" disabled={busy}>
          {editing ? "সংরক্ষণ করুন — Save" : "তৈরি করুন — Create"}
        </Button>
      </div>
    </form>
  );
}
