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
  createAdminCollection,
  deleteAdminCollection,
  getAdminCollection,
  listAdminCollections,
  listAdminProducts,
  productStatusLabel,
  reorderAdminCollections,
  setAdminCollectionProducts,
  updateAdminCollection,
  type AdminCollection,
  type AdminCollectionDetail,
  type AdminCollectionList,
  type AdminCollectionMember,
  type AdminProduct,
  type CollectionInput,
} from "@/lib/api";
import { formatBdt, formatCount, formatDhakaDateTime } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

/** The membership cap the API enforces (the shared domain rule). */
const MAX_MEMBERS = 100;

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "active", label: "সক্রিয় — Active" },
  { value: "inactive", label: "বন্ধ — Inactive" },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "home_order", label: "হোমের ক্রম — Home order" },
  { value: "newest", label: "সবচেয়ে নতুন আগে — Newest first" },
  { value: "oldest", label: "সবচেয়ে পুরনো আগে — Oldest first" },
  { value: "title_asc", label: "শিরোনাম (A–Z) — Title A–Z" },
];

const VALID_STATUSES = ["active", "inactive"];

/**
 * Admin platform collections — the admin-curated shelves
 * on the home feed and at /collections/<slug>, remade
 * after the surface analysis of the admin remake program
 * (thirteenth surface). These are PLATFORM collections —
 * not the seller store collections of the seller panel,
 * which are a different feature over different data.
 *
 * What an admin can do here, and what the API guarantees
 * behind it:
 *
 * - See every collection with its TRUE membership count
 *   beside the count visitors actually see. Membership
 *   admission is existence-only (the flash-sale
 *   precedent): a draft, archived, taken-down or
 *   suspended-store product may be a member — the public
 *   surfaces filter it out while it is non-public and it
 *   reappears if it becomes public again — so this page
 *   labels every member's visibility instead of pretending
 *   the member list is the public shelf. The summary on
 *   top is the whole queue, never the filtered page, and
 *   it states the feed's 4-collection cap honestly.
 * - Create and edit through dialogs. Every write is
 *   audited in the same transaction (collection.* in the
 *   audit log). Saving an edit that changes nothing is a
 *   409 — this page closes the dialog, marks the row and
 *   reloads instead of pretending a write happened. The
 *   slug is the public URL: renaming one 404s the old
 *   landing address (there is no redirect), and the edit
 *   dialog says so before you save.
 * - Edit membership in a dialog fed by the COMPLETE
 *   member list (the old editor loaded a silently
 *   truncated set and its save deleted the tail). The
 *   picker searches the ADMIN product queue, so
 *   non-public products are findable — and badged. The
 *   membership is capped at 100.
 * - Reorder with the ↑/↓ buttons: all positions are
 *   restamped 0..n in one audited transaction.
 * - Delete — behind a danger dialog that says plainly
 *   what is destroyed (the collection and its membership;
 *   the products themselves survive) and what survives
 *   it (the view counts, which keep counting in the
 *   platform totals but lose this collection's name).
 *   Switching a collection off is the reversible removal;
 *   delete is the purge.
 *
 * View counts on the detail are RAW view events from the
 * public beacon — bots and repeats included — so they are
 * shown as counts, never as people or a rate.
 */
export default function AdminCollectionsPage() {
  return (
    <AdminShell>
      <Suspense fallback={<p>লোড হচ্ছে…</p>}>
        <Collections />
      </Suspense>
    </AdminShell>
  );
}

type DialogState =
  | { kind: "create" }
  | { kind: "edit"; collection: AdminCollection }
  | { kind: "delete"; collection: AdminCollection }
  | { kind: "members"; collection: AdminCollection }
  | null;

function Collections() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const initialStatus = (() => {
    const param = searchParams.get("status") ?? "";
    return VALID_STATUSES.includes(param) ? param : "";
  })();

  const [status, setStatus] = useState(initialStatus);
  const [sort, setSort] = useState("home_order");
  const [qInput, setQInput] = useState("");
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);

  const [list, setList] = useState<AdminCollectionList | null>(null);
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
  const [detail, setDetail] = useState<AdminCollectionDetail | null>(null);
  const [detailError, setDetailError] = useState(false);
  const [loadingDetailId, setLoadingDetailId] = useState<string | null>(null);

  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [formBusy, setFormBusy] = useState(false);
  const [moveBusy, setMoveBusy] = useState(false);

  // The create/edit form.
  const [slug, setSlug] = useState("");
  const [title, setTitle] = useState("");
  const [subtitle, setSubtitle] = useState("");
  const [position, setPosition] = useState("0");
  const [isActive, setIsActive] = useState(true);

  // The membership editor: the working member list, the
  // saved id list it started from (the dirty check), and
  // the picker state.
  const [members, setMembers] = useState<AdminCollectionMember[]>([]);
  const [membersOriginalIds, setMembersOriginalIds] = useState<string[]>([]);
  const [membersLoading, setMembersLoading] = useState(false);
  const [membersError, setMembersError] = useState<string | null>(null);
  const [confirmDiscard, setConfirmDiscard] = useState(false);
  const [pickerQ, setPickerQ] = useState("");
  const [pickerResults, setPickerResults] = useState<AdminProduct[]>([]);
  const [pickerBusy, setPickerBusy] = useState(false);
  const [pickerError, setPickerError] = useState<string | null>(null);
  const [pickerSearched, setPickerSearched] = useState(false);

  const membersDirty =
    members.length !== membersOriginalIds.length ||
    members.some((member, index) => member.id !== membersOriginalIds[index]);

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
      const next = await listAdminCollections(token, {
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
      setDetail(await getAdminCollection(token, id));
    } catch {
      setDetailError(true);
    } finally {
      setLoadingDetailId(null);
    }
  }

  async function toggleDetail(collection: AdminCollection) {
    if (expandedId === collection.id) {
      setExpandedId(null);
      setDetail(null);
      return;
    }
    setExpandedId(collection.id);
    setDetail(null);
    await loadDetail(collection.id);
  }

  // ------------------------------------------------------------------
  // Dialogs: create / edit / delete
  // ------------------------------------------------------------------

  function openCreate() {
    setSlug("");
    setTitle("");
    setSubtitle("");
    setPosition("0");
    setIsActive(true);
    setDialogError(null);
    setDialog({ kind: "create" });
  }

  function openEdit(collection: AdminCollection) {
    setSlug(collection.slug);
    setTitle(collection.title);
    setSubtitle(collection.subtitle ?? "");
    setPosition(String(collection.position));
    setIsActive(collection.is_active);
    setDialogError(null);
    setDialog({ kind: "edit", collection });
  }

  function openDelete(collection: AdminCollection) {
    setDialogError(null);
    setDialog({ kind: "delete", collection });
  }

  function closeDialog() {
    if (formBusy) return;
    if (dialog?.kind === "members" && membersDirty && !confirmDiscard) {
      setConfirmDiscard(true);
      return;
    }
    setDialog(null);
    setDialogError(null);
    setConfirmDiscard(false);
  }

  function buildInput(): CollectionInput {
    return {
      slug: slug.trim(),
      title: title.trim(),
      subtitle: subtitle.trim(),
      position: Number.parseInt(position, 10) || 0,
      is_active: isActive,
    };
  }

  async function submitForm() {
    if (!token || !dialog || (dialog.kind !== "create" && dialog.kind !== "edit")) {
      return;
    }
    if (slug.trim() === "" || title.trim() === "") {
      setDialogError("স্লাগ ও শিরোনাম আবশ্যক — A slug and a title are required.");
      return;
    }
    setFormBusy(true);
    setDialogError(null);
    try {
      const input = buildInput();
      if (dialog.kind === "create") {
        await createAdminCollection(token, {
          ...input,
          slug: slug.trim(),
          title: title.trim(),
        });
        setNotice("কালেকশন তৈরি হয়েছে — Collection created.");
      } else {
        await updateAdminCollection(token, dialog.collection.id, input);
        setNotice("কালেকশন আপডেট হয়েছে — Collection updated.");
      }
      setDialog(null);
      await load();
    } catch (err) {
      if (
        dialog.kind === "edit" &&
        err instanceof ApiCallError &&
        err.status === 409 &&
        !err.message.includes("already exists")
      ) {
        // The no-op answer: freeze the row, show the
        // server's message at page level and reload the
        // authoritative state. (A slug-collision 409 keeps
        // the dialog open instead — the fix is a field.)
        const id = dialog.collection.id;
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
      await deleteAdminCollection(token, dialog.collection.id);
      setNotice("কালেকশন মোছা হয়েছে — Collection deleted.");
      const wasLastOnPage = list?.items.length === 1 && page > 1;
      setDialog(null);
      if (expandedId === dialog.collection.id) {
        setExpandedId(null);
        setDetail(null);
      }
      if (wasLastOnPage) setPage((p) => Math.max(1, p - 1));
      else await load();
    } catch (err) {
      setDialogError(err instanceof Error ? err.message : String(err));
    } finally {
      setFormBusy(false);
    }
  }

  // ------------------------------------------------------------------
  // Membership editor
  // ------------------------------------------------------------------

  async function openMembers(collection: AdminCollection) {
    if (!token) return;
    setDialogError(null);
    setMembers([]);
    setMembersOriginalIds([]);
    setMembersError(null);
    setConfirmDiscard(false);
    setPickerQ("");
    setPickerResults([]);
    setPickerError(null);
    setPickerSearched(false);
    setDialog({ kind: "members", collection });
    setMembersLoading(true);
    try {
      // The COMPLETE membership — the editor replaces the
      // whole set on save, so its starting state must be
      // the true set, never a display-truncated one.
      const full = await getAdminCollection(token, collection.id);
      setMembers(full.products);
      setMembersOriginalIds(full.products.map((p) => p.id));
    } catch (err) {
      setMembersError(err instanceof Error ? err.message : String(err));
    } finally {
      setMembersLoading(false);
    }
  }

  useEffect(() => {
    if (dialog?.kind !== "members" || !token) return;
    const query = pickerQ.trim();
    if (query === "") {
      setPickerResults([]);
      setPickerSearched(false);
      return;
    }
    const timer = setTimeout(() => {
      setPickerBusy(true);
      setPickerError(null);
      listAdminProducts(token, { q: query, limit: 20 })
        .then((result) => {
          setPickerResults(result.items);
          setPickerSearched(true);
        })
        .catch((err: unknown) =>
          setPickerError(err instanceof Error ? err.message : String(err))
        )
        .finally(() => setPickerBusy(false));
    }, 300);
    return () => clearTimeout(timer);
  }, [pickerQ, dialog?.kind, token]);

  function addMember(product: AdminProduct) {
    const publiclyVisible =
      product.status === "active" &&
      product.store_status === "active" &&
      product.admin_hidden_at === null;
    setMembers((current) =>
      current.some((m) => m.id === product.id)
        ? current
        : [...current, { ...product, publicly_visible: publiclyVisible }]
    );
  }

  function moveMember(index: number, delta: number) {
    setMembers((current) => {
      const target = index + delta;
      if (target < 0 || target >= current.length) return current;
      const next = [...current];
      const item = next[index];
      const other = next[target];
      if (!item || !other) return current;
      next[index] = other;
      next[target] = item;
      return next;
    });
  }

  async function saveMembers() {
    if (!token || dialog?.kind !== "members") return;
    setFormBusy(true);
    setMembersError(null);
    try {
      await setAdminCollectionProducts(
        token,
        dialog.collection.id,
        members.map((m) => m.id)
      );
      setNotice("সদস্য তালিকা সংরক্ষিত — Membership saved.");
      setDialog(null);
      if (expandedId === dialog.collection.id) {
        await loadDetail(dialog.collection.id);
      }
      await load();
    } catch (err) {
      setMembersError(err instanceof Error ? err.message : String(err));
    } finally {
      setFormBusy(false);
    }
  }

  // ------------------------------------------------------------------
  // Reorder (home order)
  // ------------------------------------------------------------------

  /** Move one collection in the HOME order: the reorder
   * endpoint takes the whole set, so fetch the full home
   * order, swap the neighbours there, and put it back —
   * the swap is correct whatever page or filter the admin
   * is looking at. */
  async function move(collection: AdminCollection, dir: -1 | 1) {
    if (!token || moveBusy) return;
    setMoveBusy(true);
    setPageError(null);
    setNotice(null);
    try {
      const all = await listAdminCollections(token, {
        page: 1,
        limit: 100,
        sort: "home_order",
      });
      if (all.total > all.items.length) {
        setPageError(
          "কালেকশন অনেক বেশি — এই পেজ থেকে ক্রম বদলানো যাবে না। (Too many collections to reorder from here.)"
        );
        return;
      }
      const ids = all.items.map((item) => item.id);
      const index = ids.indexOf(collection.id);
      const swap = index + dir;
      if (index < 0 || swap < 0 || swap >= ids.length) return;
      const next = [...ids];
      next[index] = ids[swap] as string;
      next[swap] = ids[index] as string;
      await reorderAdminCollections(token, next);
      setNotice("হোমের ক্রম বদলেছে — Home order updated.");
      await load();
    } catch (err) {
      setPageError(err instanceof Error ? err.message : String(err));
    } finally {
      setMoveBusy(false);
    }
  }

  const totalPages = list ? Math.max(1, Math.ceil(list.total / PAGE_LIMIT)) : 1;
  const memberIds = new Set(members.map((m) => m.id));

  return (
    <>
      <div className="admin-overview-head">
        <div>
          <h2>প্ল্যাটফর্ম কালেকশন — Platform Collections</h2>
          <p className="admin-muted">
            সর্বশেষ হালনাগাদ: {asOf ? formatDhakaDateTime(asOf) : "—"} (ঢাকা সময়)
          </p>
        </div>
        <div>
          <Button onClick={openCreate} variant="primary">
            + নতুন কালেকশন — New collection
          </Button>{" "}
          <Button onClick={reload}>↻ হালনাগাদ করুন — Refresh</Button>
        </div>
      </div>
      <p className="admin-muted">
        প্ল্যাটফর্মের নিজের কিউরেটেড তাক — হোম ফিডে (সর্বোচ্চ ৪টি সক্রিয়)
        এবং প্রতিটির নিজের /collections/… পেজে দেখানো হয়। বিক্রেতাদের
        স্টোর কালেকশন আলাদা জিনিস — সেগুলো বিক্রেতা প্যানেলে থাকে, এখানে
        নয়। (The platform&apos;s own curated shelves, shown on the home
        feed — at most 4 active — and on each collection&apos;s own
        /collections/… page. Seller store collections are a different
        feature and live in the seller panel, not here.)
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
            placeholder="শিরোনাম / সাবটাইটেল / স্লাগ"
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
          <p>কালেকশন লোড করা যায়নি — Couldn&apos;t load collections.</p>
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
          {list.items.map((collection) => (
            <CollectionRow
              key={collection.id}
              collection={collection}
              conflicted={conflictedIds.has(collection.id)}
              expanded={expandedId === collection.id}
              detail={expandedId === collection.id ? detail : null}
              detailError={expandedId === collection.id && detailError}
              detailLoading={loadingDetailId === collection.id}
              moveBusy={moveBusy}
              onToggleDetail={() => void toggleDetail(collection)}
              onRetryDetail={() => void loadDetail(collection.id)}
              onEdit={() => openEdit(collection)}
              onDelete={() => openDelete(collection)}
              onMembers={() => void openMembers(collection)}
              onMove={(dir) => void move(collection, dir)}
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
        onConfirm={dialog?.kind === "delete" ? () => void confirmDelete() : undefined}
        confirmLabel="মুছুন — Delete"
        busy={formBusy}
        error={dialogError}
      >
        {dialog?.kind === "create" || dialog?.kind === "edit" ? (
          <CollectionForm
            editing={dialog.kind === "edit"}
            originalSlug={dialog.kind === "edit" ? dialog.collection.slug : null}
            slug={slug}
            onSlugChange={setSlug}
            title={title}
            onTitleChange={setTitle}
            subtitle={subtitle}
            onSubtitleChange={setSubtitle}
            position={position}
            onPositionChange={setPosition}
            isActive={isActive}
            onIsActiveChange={setIsActive}
            busy={formBusy}
            onSubmit={() => void submitForm()}
          />
        ) : null}
        {dialog?.kind === "delete" ? (
          <div>
            <p>
              <strong>{dialog.collection.title}</strong> (
              <code>/collections/{dialog.collection.slug}</code>) — এই
              কালেকশনটি স্থায়ীভাবে মোছা হবে। (This collection will be
              permanently deleted.)
            </p>
            <ul>
              <li>
                এর {formatCount(dialog.collection.product_count)}টি সদস্য-পণ্যের
                সংযোগও মুছে যাবে — পণ্যগুলো নিজে মুছবে না। (Its membership of{" "}
                {formatCount(dialog.collection.product_count)} products is
                removed too — the products themselves are NOT deleted.)
              </li>
              <li>
                ল্যান্ডিং পেজটি 404 হবে, আর এই ঠিকানায় লিংক করা ব্যানারও
                404-এ যাবে। স্লাগটি পরে আবার ব্যবহার করা যাবে। (The landing
                page 404s, and any banner linked to this address 404s with
                it. The slug becomes reusable.)
              </li>
              <li>
                ভিউয়ের হিসাব প্ল্যাটফর্মের মোটে থেকে যাবে, কিন্তু এই
                কালেকশনের নামে আর থাকবে না। (Its view counts stay in the
                platform totals but lose this collection&apos;s name.)
              </li>
              <li>
                শুধু হোম ও ল্যান্ডিং থেকে সরাতে চাইলে মোছার বদলে কালেকশনটি
                বন্ধ (inactive) করুন — সেটি ফেরত আনা যায়। (To merely remove
                it from the home page and its landing, switch it off
                instead — that is reversible.)
              </li>
            </ul>
          </div>
        ) : null}
        {dialog?.kind === "members" ? (
          <MembersEditor
            collection={dialog.collection}
            members={members}
            loading={membersLoading}
            error={membersError}
            dirty={membersDirty}
            confirmDiscard={confirmDiscard}
            onKeepEditing={() => setConfirmDiscard(false)}
            onDiscard={() => {
              setDialog(null);
              setConfirmDiscard(false);
            }}
            pickerQ={pickerQ}
            onPickerQChange={setPickerQ}
            pickerResults={pickerResults}
            pickerBusy={pickerBusy}
            pickerError={pickerError}
            pickerSearched={pickerSearched}
            memberIds={memberIds}
            onAdd={addMember}
            onMove={moveMember}
            onRemove={(id) =>
              setMembers((current) => current.filter((m) => m.id !== id))
            }
            busy={formBusy}
            onSave={() => void saveMembers()}
          />
        ) : null}
      </Dialog>
    </>
  );
}

function dialogTitle(dialog: DialogState): string {
  switch (dialog?.kind) {
    case "create":
      return "নতুন কালেকশন — New collection";
    case "edit":
      return "কালেকশন সম্পাদনা — Edit collection";
    case "delete":
      return "কালেকশন মুছুন — Delete collection";
    case "members":
      return `পণ্য সাজান — Products of “${dialog.collection.title}”`;
    default:
      return "";
  }
}

function emptyTitle(status: string, q: string): string {
  if (q) return "খোঁজে কোনো কালেকশন মেলেনি — No collections match the search";
  if (status) return "এই অবস্থায় কোনো কালেকশন নেই — No collections in this state";
  return "কোনো কালেকশন নেই — No collections yet";
}

function emptyBody(status: string, q: string): string {
  if (q)
    return "শিরোনাম, সাবটাইটেল বা স্লাগের অংশ দিয়ে খুঁজে দেখুন। (Search matches title, subtitle and slug text.)";
  if (status) return "ফিল্টার বদলে আবার দেখুন। (Change the filters to see more.)";
  return "প্রথম কালেকশন তৈরি করলেই হোম ফিডে তাক দেখা যাবে। (The home feed's shelves start with the first collection.)";
}

// ---------------------------------------------------------------------------
// Summary strip: status chips + feed-cap and triage facts
// ---------------------------------------------------------------------------

function SummaryStrip({
  summary,
  activeStatus,
  onPick,
}: {
  summary: AdminCollectionList["summary"];
  activeStatus: string;
  onPick: (status: string) => void;
}) {
  const chips: { status: string; label: string; count: number }[] = [
    { status: "", label: "সব কালেকশন", count: summary.total },
    { status: "active", label: "সক্রিয় — Active", count: summary.active },
    { status: "inactive", label: "বন্ধ — Inactive", count: summary.inactive },
  ];
  return (
    <div className="pipeline-row" aria-label="কালেকশন সারাংশ — Collection summary">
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
            সক্রিয় কিন্তু ক্যাপের বাইরে: {formatCount(summary.overflow)}টি (ফিড
            সর্বোচ্চ ৪টি নেয়)
          </Badge>
        </span>
      ) : null}
      {summary.empty > 0 ? (
        <span className="pipeline-chip">
          <Badge tone="danger">
            খালি (কোনো সদস্য নেই): {formatCount(summary.empty)}টি
          </Badge>
        </span>
      ) : null}
      {summary.with_hidden_members > 0 ? (
        <span className="pipeline-chip">
          <Badge tone="accent">
            লুকানো সদস্যসহ: {formatCount(summary.with_hidden_members)}টি
          </Badge>
        </span>
      ) : null}
      <span className="pipeline-chip">
        <Badge tone="muted">
          মোট ভিউ ইভেন্ট (সর্বকালের, মোছা কালেকশনসহ):{" "}
          {formatCount(summary.collection_views_total)}টি
        </Badge>
      </span>
    </div>
  );
}

// ---------------------------------------------------------------------------
// One collection card
// ---------------------------------------------------------------------------

function CollectionRow({
  collection,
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
  onMembers,
  onMove,
}: {
  collection: AdminCollection;
  conflicted: boolean;
  expanded: boolean;
  detail: AdminCollectionDetail | null;
  detailError: boolean;
  detailLoading: boolean;
  moveBusy: boolean;
  onToggleDetail: () => void;
  onRetryDetail: () => void;
  onEdit: () => void;
  onDelete: () => void;
  onMembers: () => void;
  onMove: (dir: -1 | 1) => void;
}) {
  const hiddenCount = collection.product_count - collection.visible_product_count;
  return (
    <article className="card">
      <div className="admin-overview-head">
        <div>
          <h3>
            {collection.title}{" "}
            {collection.is_active ? (
              <Badge tone="brand">সক্রিয় — Active</Badge>
            ) : (
              <Badge tone="muted">বন্ধ — Inactive</Badge>
            )}{" "}
            {collection.product_count === 0 ? (
              <Badge tone="danger">খালি — Empty</Badge>
            ) : hiddenCount > 0 ? (
              <Badge tone="accent">
                {formatCount(hiddenCount)}টি সদস্য লুকানো — members hidden
              </Badge>
            ) : null}
          </h3>
          {collection.subtitle ? <p>{collection.subtitle}</p> : null}
          <p className="admin-muted">
            পজিশন {formatCount(collection.position)} ·{" "}
            <Link href={`/collections/${collection.slug}`}>
              /collections/{collection.slug}
            </Link>
          </p>
          <p className="admin-muted">
            সদস্য {formatCount(collection.product_count)}টি · ক্রেতারা দেখেন{" "}
            {formatCount(collection.visible_product_count)}টি
            {hiddenCount > 0
              ? " — বাকিগুলো খসড়া / আর্কাইভ / সরানো / স্থগিত দোকানের, তাই জনসাধারণের কাছে লুকানো (the rest are draft / archived / taken down / from suspended stores, so hidden from the public)"
              : ""}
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
          <Button size="sm" onClick={onMembers}>
            পণ্য সাজান — Edit products
          </Button>{" "}
          <Button size="sm" onClick={onEdit}>
            সম্পাদনা — Edit
          </Button>{" "}
          {collection.is_active ? (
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
          এই কালেকশনটি আপডেটের সময় বদলে গিয়েছিল — সর্বশেষ অবস্থা লোড করা
          হয়েছে। (This collection changed while you edited it — the latest
          state has been reloaded.)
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
          {detail ? <CollectionDetailView detail={detail} /> : null}
        </div>
      ) : null}
    </article>
  );
}

function CollectionDetailView({ detail }: { detail: AdminCollectionDetail }) {
  return (
    <div>
      <p>
        ভিউ: মোট {formatCount(detail.views_total)}টি · আজ (ঢাকা){" "}
        {formatCount(detail.views_today)}টি — কাঁচা ভিউ ইভেন্ট; বট ও
        পুনরাবৃত্তি গণনায় আছে, মানুষের সংখ্যা নয়। (Raw view events — bots
        and repeats included; not a people count.)
      </p>
      <p className="admin-muted">
        তৈরি: {formatDhakaDateTime(detail.created_at)} · শেষ আপডেট:{" "}
        {formatDhakaDateTime(detail.updated_at)}
      </p>
      <h4>সদস্য পণ্য — Members ({formatCount(detail.products.length)})</h4>
      {detail.products.length === 0 ? (
        <p className="admin-muted">
          কোনো সদস্য নেই — এই কালেকশনটি জনসাধারণের পেজে খালি তাক দেখায়।
          (No members — this collection shows an empty shelf publicly.)
        </p>
      ) : (
        <ol>
          {detail.products.map((member) => (
            <li key={member.id}>
              {member.title} — {formatBdt(member.price_poisha)} (
              {member.store_slug}) <MemberBadges member={member} />
            </li>
          ))}
        </ol>
      )}
      <h4>অডিট ইতিহাস — Audit history</h4>
      {detail.audit_entries.length === 0 ? (
        <p className="admin-muted">
          কোনো অডিট এন্ট্রি নেই — এই কালেকশনটি রিমেকের আগের তৈরি হতে পারে।
          (No audit entries — this collection may predate the remake.)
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

/**
 * The honest labels for one member: publicly visible, or
 * the reasons it is not (the product's own state and the
 * platform takedown are on the product view; a suspended
 * store shows as the generic not-visible badge).
 */
function MemberBadges({ member }: { member: AdminCollectionMember }) {
  if (member.publicly_visible) {
    return <Badge tone="brand">দৃশ্যমান — Publicly visible</Badge>;
  }
  return (
    <>
      <Badge tone="danger">লুকানো — Not publicly visible</Badge>{" "}
      {member.status !== "active" ? (
        <Badge tone="muted">{productStatusLabel(member.status)}</Badge>
      ) : null}{" "}
      {member.admin_hidden_at !== null ? (
        <Badge tone="danger">সরানো হয়েছে — Taken down</Badge>
      ) : null}
    </>
  );
}

// ---------------------------------------------------------------------------
// The create/edit form (inside the Dialog)
// ---------------------------------------------------------------------------

function CollectionForm({
  editing,
  originalSlug,
  slug,
  onSlugChange,
  title,
  onTitleChange,
  subtitle,
  onSubtitleChange,
  position,
  onPositionChange,
  isActive,
  onIsActiveChange,
  busy,
  onSubmit,
}: {
  editing: boolean;
  originalSlug: string | null;
  slug: string;
  onSlugChange: (value: string) => void;
  title: string;
  onTitleChange: (value: string) => void;
  subtitle: string;
  onSubtitleChange: (value: string) => void;
  position: string;
  onPositionChange: (value: string) => void;
  isActive: boolean;
  onIsActiveChange: (value: boolean) => void;
  busy: boolean;
  onSubmit: () => void;
}) {
  const slugChanged = editing && originalSlug !== null && slug.trim() !== originalSlug;
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        onSubmit();
      }}
    >
      <label>
        স্লাগ (আবশ্যক) — Slug (required, URL: /collections/…)
        <input
          value={slug}
          onChange={(e) => onSlugChange(e.target.value)}
          required
          placeholder="eid-special"
        />
      </label>
      {slugChanged ? (
        <p role="alert" className="payout-warning">
          সতর্কতা: স্লাগ বদলালে পুরনো ঠিকানা /collections/{originalSlug}{" "}
          404 হবে — কোনো রিডাইরেক্ট নেই; বাইরের লিংক ও ওই ঠিকানায় লিংক করা
          ব্যানার ভেঙে যাবে। (Warning: renaming the slug 404s the old
          address /collections/{originalSlug} — there is no redirect;
          external links and banners pointing at it will break.)
        </p>
      ) : null}
      <label>
        শিরোনাম (আবশ্যক) — Title (required)
        <input
          value={title}
          onChange={(e) => onTitleChange(e.target.value)}
          required
          maxLength={120}
        />
      </label>
      <label>
        সাবটাইটেল — Subtitle{editing ? " (খালি রাখলে মোছা হবে — empty clears)" : ""}
        <input
          value={subtitle}
          onChange={(e) => onSubtitleChange(e.target.value)}
          maxLength={200}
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
        <input
          type="checkbox"
          checked={isActive}
          onChange={(e) => onIsActiveChange(e.target.checked)}
        />{" "}
        সক্রিয় — Active (বন্ধ থাকলে হোম ফিডে যাবে না এবং ল্যান্ডিং পেজ 404
        হবে — off means never on the home feed and the landing page 404s)
      </label>
      <div>
        <Button type="submit" variant="primary" disabled={busy}>
          {editing ? "সংরক্ষণ করুন — Save" : "তৈরি করুন — Create"}
        </Button>
      </div>
    </form>
  );
}

// ---------------------------------------------------------------------------
// The membership editor (inside the Dialog)
// ---------------------------------------------------------------------------

function MembersEditor({
  collection,
  members,
  loading,
  error,
  dirty,
  confirmDiscard,
  onKeepEditing,
  onDiscard,
  pickerQ,
  onPickerQChange,
  pickerResults,
  pickerBusy,
  pickerError,
  pickerSearched,
  memberIds,
  onAdd,
  onMove,
  onRemove,
  busy,
  onSave,
}: {
  collection: AdminCollection;
  members: AdminCollectionMember[];
  loading: boolean;
  error: string | null;
  dirty: boolean;
  confirmDiscard: boolean;
  onKeepEditing: () => void;
  onDiscard: () => void;
  pickerQ: string;
  onPickerQChange: (value: string) => void;
  pickerResults: AdminProduct[];
  pickerBusy: boolean;
  pickerError: string | null;
  pickerSearched: boolean;
  memberIds: ReadonlySet<string>;
  onAdd: (product: AdminProduct) => void;
  onMove: (index: number, delta: number) => void;
  onRemove: (id: string) => void;
  busy: boolean;
  onSave: () => void;
}) {
  const atCap = members.length >= MAX_MEMBERS;
  return (
    <div>
      <p className="admin-muted">
        তালিকার ক্রমই দেখানোর ক্রম — হোম ফিডে ও ল্যান্ডিং পেজে। খসড়া,
        আর্কাইভ, সরানো বা স্থগিত দোকানের পণ্যও সদস্য হতে পারে: সেগুলো
        জনসাধারণের কাছে লুকানো থাকে এবং আবার প্রকাশ্য হলেই ফিরে আসে —
        প্রতিটি সদস্যের গায়ে তার অবস্থা লেখা আছে। (The list order is the
        display order, on the home feed and the landing page. Draft,
        archived, taken-down and suspended-store products may be members:
        they stay hidden from the public and return if they become public
        again — every member is labelled with its state.)
      </p>
      {confirmDiscard ? (
        <div className="payout-stale" role="alert">
          <span>
            সংরক্ষণ না করা বদল আছে — বন্ধ করলে সেগুলো হারিয়ে যাবে।
            (Unsaved changes — closing will discard them.)
          </span>
          <Button size="sm" onClick={onKeepEditing}>
            সম্পাদনা চালিয়ে যান — Keep editing
          </Button>{" "}
          <Button size="sm" variant="danger" onClick={onDiscard}>
            বদল ফেলে দিন — Discard changes
          </Button>
        </div>
      ) : null}
      {error ? (
        <p role="alert" className="payout-warning">
          {error}
        </p>
      ) : null}
      {loading ? <p>লোড হচ্ছে…</p> : null}
      {!loading && members.length === 0 ? (
        <EmptyState title="এখনো কোনো পণ্য নেই — No products yet" />
      ) : null}
      {!loading && members.length > 0 ? (
        <ol>
          {members.map((member, index) => (
            <li key={member.id}>
              {member.title} — {formatBdt(member.price_poisha)} (
              {member.store_slug}) <MemberBadges member={member} />{" "}
              <Button size="sm" onClick={() => onMove(index, -1)}>
                ↑ উপরে
              </Button>{" "}
              <Button size="sm" onClick={() => onMove(index, 1)}>
                ↓ নিচে
              </Button>{" "}
              <Button
                size="sm"
                variant="danger"
                onClick={() => onRemove(member.id)}
              >
                সরান — Remove
              </Button>
            </li>
          ))}
        </ol>
      ) : null}
      <p className="admin-muted">
        সদস্য {formatCount(members.length)} / {formatCount(MAX_MEMBERS)}
        {atCap
          ? " — সর্বোচ্চ সীমায় পৌঁছেছে; নতুন যোগ করতে আগে একটি সরান। (At the cap — remove one before adding another.)"
          : ""}
      </p>
      <div>
        <Button
          variant="primary"
          disabled={busy || loading || !dirty}
          onClick={onSave}
        >
          সদস্য তালিকা সংরক্ষণ — Save membership
        </Button>
      </div>

      <h4>পণ্য যোগ করুন — Add products</h4>
      <label>
        পণ্য খুঁজুন (অ্যাডমিন তালিকা — অপ্রকাশ্য পণ্যও মিলবে) — Search
        products (the admin queue — non-public products included)
        <input
          type="search"
          value={pickerQ}
          onChange={(e) => onPickerQChange(e.target.value)}
          placeholder="শাড়ি, phone, …"
        />
      </label>
      {pickerBusy ? <p>খোঁজা হচ্ছে…</p> : null}
      {pickerError ? (
        <p role="alert" className="payout-warning">
          {pickerError}
        </p>
      ) : null}
      {pickerSearched && !pickerBusy && pickerResults.length === 0 ? (
        <p className="admin-muted">
          কোনো পণ্য মেলেনি — No products match.
        </p>
      ) : null}
      {pickerResults.length > 0 ? (
        <ul>
          {pickerResults.map((product) => {
            const already = memberIds.has(product.id);
            return (
              <li key={product.id}>
                {product.title} — {formatBdt(product.price_poisha)} (
                {product.store_slug}){" "}
                {product.status !== "active" ? (
                  <Badge tone="muted">
                    {productStatusLabel(product.status)}
                  </Badge>
                ) : null}{" "}
                {product.admin_hidden_at !== null ? (
                  <Badge tone="danger">সরানো হয়েছে — Taken down</Badge>
                ) : null}{" "}
                {product.store_status === "suspended" ? (
                  <Badge tone="danger">দোকান স্থগিত — Store suspended</Badge>
                ) : null}{" "}
                <Button
                  size="sm"
                  disabled={already || atCap}
                  onClick={() => onAdd(product)}
                >
                  {already ? "যোগ হয়েছে — Added" : "যোগ করুন — Add"}
                </Button>
              </li>
            );
          })}
        </ul>
      ) : null}
      <p className="admin-muted">
        কালেকশন: {collection.title} (/collections/{collection.slug})
      </p>
    </div>
  );
}
