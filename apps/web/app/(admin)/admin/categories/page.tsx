"use client";

import Link from "next/link";
import { useCallback, useEffect, useMemo, useState } from "react";
import AdminShell from "@/components/AdminShell";
import CategoryIcon, { CATEGORY_ICON_KEYS } from "@/components/CategoryIcon";
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import { useAuth } from "@/hooks/useAuth";
import {
  ApiCallError,
  createCategory,
  deleteCategory,
  exportTaxonomy,
  getAdminCategory,
  getAdminCategoryProducts,
  importTaxonomy,
  listAdminCategories,
  mergeCategory,
  reorderCategories,
  updateCategory,
  type AdminCategoryDetail,
  type CategoryAdminSummary,
  type CategoryAdminView,
  type Product,
  type TaxonomyPortRow,
} from "@/lib/api";
import { formatCount, formatDhakaDateTime } from "@/lib/format";

/**
 * Category taxonomy admin (Wave 56; rebuilt by the admin
 * categories remake to the remake standard): the managed
 * category tree as a flat list in tree order (a parent
 * immediately followed by its children), with the full
 * write surface — create, edit (rename / reparent / icon /
 * order / active / featured), guarded delete, sibling
 * reorder, merge, a per-category product drill-in, an
 * audit-history detail, and the slug-keyed import/export
 * round-trip.
 *
 * Every mutation runs behind the shared Dialog primitive
 * with its consequence copy up front (a slug rename breaks
 * the old public URL — there is no redirect; a merge
 * destroys the source row; an import row is FULL-state for
 * the nodes it names). Server guard failures come back as
 * the API's bilingual errors and are shown verbatim inside
 * the dialog that caused them; a 409 additionally marks
 * the list stale, because the taxonomy moved under the
 * admin. The summary chips always describe the WHOLE
 * taxonomy (the API computes them unfiltered), even while
 * the list itself is filtered.
 */
export default function AdminCategoriesPage() {
  return (
    <AdminShell>
      <CategoriesAdmin />
    </AdminShell>
  );
}

interface FormState {
  slug: string;
  name_en: string;
  name_bn: string;
  parent_id: string;
  icon_key: string;
  sort_order: string;
  is_active: boolean;
  is_featured: boolean;
}

const EMPTY_FORM: FormState = {
  slug: "",
  name_en: "",
  name_bn: "",
  parent_id: "",
  icon_key: "tag",
  sort_order: "0",
  is_active: true,
  is_featured: false,
};

const DRILL_LIMIT = 20;

/** Ids of every descendant of `id` within the full list. */
function descendantIds(all: CategoryAdminView[], id: string): Set<string> {
  const out = new Set<string>();
  const walk = (parent: string) => {
    for (const item of all) {
      if (item.parent_id === parent && !out.has(item.id)) {
        out.add(item.id);
        walk(item.id);
      }
    }
  };
  walk(id);
  return out;
}

interface DrillState {
  id: string;
  page: number;
  status: string;
  total: number | null;
  products: Product[] | null;
}

function CategoriesAdmin() {
  const { token } = useAuth();
  const [items, setItems] = useState<CategoryAdminView[] | null>(null);
  const [allItems, setAllItems] = useState<CategoryAdminView[]>([]);
  const [summary, setSummary] = useState<CategoryAdminSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [stale, setStale] = useState(false);
  const [busy, setBusy] = useState(false);

  const [query, setQuery] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState("");
  const [featuredOnly, setFeaturedOnly] = useState(false);

  const [formOpen, setFormOpen] = useState(false);
  const [editing, setEditing] = useState<CategoryAdminView | null>(null);
  const [form, setForm] = useState<FormState>(EMPTY_FORM);
  const [formError, setFormError] = useState<string | null>(null);

  const [deleteTarget, setDeleteTarget] = useState<CategoryAdminView | null>(
    null
  );
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const [mergeSource, setMergeSource] = useState<CategoryAdminView | null>(
    null
  );
  const [mergeTargetId, setMergeTargetId] = useState("");
  const [mergeError, setMergeError] = useState<string | null>(null);

  const [drill, setDrill] = useState<DrillState | null>(null);
  const [detail, setDetail] = useState<AdminCategoryDetail | null>(null);
  const [detailId, setDetailId] = useState<string | null>(null);

  const [portText, setPortText] = useState("");
  const [importOpen, setImportOpen] = useState(false);
  const [importRows, setImportRows] = useState<TaxonomyPortRow[] | null>(null);
  const [importError, setImportError] = useState<string | null>(null);

  useEffect(() => {
    const timer = setTimeout(() => setDebouncedQuery(query), 300);
    return () => clearTimeout(timer);
  }, [query]);

  const loadAll = useCallback(async () => {
    if (!token) return;
    const list = await listAdminCategories(token);
    setAllItems(list.items);
    setSummary(list.summary);
  }, [token]);

  const loadView = useCallback(async () => {
    if (!token) return;
    const list = await listAdminCategories(token, {
      q: debouncedQuery || undefined,
      status: statusFilter || undefined,
      featured: featuredOnly ? true : undefined,
    });
    setItems(list.items);
    setSummary(list.summary);
  }, [token, debouncedQuery, statusFilter, featuredOnly]);

  const reload = useCallback(async () => {
    if (!token) return;
    try {
      await loadAll();
      await loadView();
      setStale(false);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "লোড করা যায়নি।");
    }
  }, [token, loadAll, loadView]);

  useEffect(() => {
    void reload();
  }, [reload]);

  const filtering =
    debouncedQuery !== "" || statusFilter !== "" || featuredOnly;

  function mutationError(err: unknown): string {
    if (err instanceof ApiCallError && err.status === 409) {
      setStale(true);
    }
    return err instanceof Error ? err.message : "কাজটি করা যায়নি।";
  }

  // --- create / edit -------------------------------------------------

  const editingDescendants = useMemo(
    () => (editing ? descendantIds(allItems, editing.id) : new Set<string>()),
    [allItems, editing]
  );

  function openCreate() {
    setEditing(null);
    setForm(EMPTY_FORM);
    setFormError(null);
    setFormOpen(true);
  }

  function openEdit(item: CategoryAdminView) {
    setEditing(item);
    setForm({
      slug: item.slug,
      name_en: item.name_en,
      name_bn: item.name_bn ?? "",
      parent_id: item.parent_id ?? "",
      icon_key: item.icon_key,
      sort_order: String(item.sort_order),
      is_active: item.is_active,
      is_featured: item.is_featured,
    });
    setFormError(null);
    setFormOpen(true);
  }

  async function submitForm() {
    if (!token || busy) return;
    setBusy(true);
    setFormError(null);
    try {
      if (editing) {
        await updateCategory(token, editing.id, {
          slug: form.slug.trim(),
          name_en: form.name_en.trim(),
          name_bn: form.name_bn,
          // Tri-state: only send parent_id when it moved.
          ...(editing.parent_id ?? "") !== form.parent_id
            ? { parent_id: form.parent_id || null }
            : {},
          icon_key: form.icon_key,
          sort_order: Number(form.sort_order) || 0,
          is_active: form.is_active,
          is_featured: form.is_featured,
        });
        setNotice("ক্যাটাগরি হালনাগাদ হয়েছে — Category updated.");
      } else {
        await createCategory(token, {
          slug: form.slug.trim(),
          name_en: form.name_en.trim(),
          name_bn: form.name_bn.trim() || undefined,
          parent_id: form.parent_id || undefined,
          icon_key: form.icon_key,
          sort_order: Number(form.sort_order) || 0,
          is_active: form.is_active,
          is_featured: form.is_featured,
        });
        setNotice("ক্যাটাগরি তৈরি হয়েছে — Category created.");
      }
      setFormOpen(false);
      await reload();
    } catch (err) {
      setFormError(mutationError(err));
    } finally {
      setBusy(false);
    }
  }

  const slugChanged = editing !== null && form.slug.trim() !== editing.slug;
  const nameChanged =
    editing !== null && form.name_en.trim() !== editing.name_en;

  // --- delete ----------------------------------------------------------

  const deleteBlocked =
    deleteTarget !== null &&
    (deleteTarget.child_count > 0 || deleteTarget.product_count > 0);

  async function submitDelete() {
    if (!token || !deleteTarget || busy) return;
    setBusy(true);
    setDeleteError(null);
    try {
      await deleteCategory(token, deleteTarget.id);
      setNotice("ক্যাটাগরি মোছা হয়েছে — Category deleted.");
      setDeleteTarget(null);
      await reload();
    } catch (err) {
      setDeleteError(mutationError(err));
    } finally {
      setBusy(false);
    }
  }

  // --- merge -----------------------------------------------------------

  const mergeTarget = allItems.find((item) => item.id === mergeTargetId);
  const mergeBlockedIds = useMemo(
    () =>
      mergeSource
        ? descendantIds(allItems, mergeSource.id)
        : new Set<string>(),
    [allItems, mergeSource]
  );

  async function submitMerge() {
    if (!token || !mergeSource || !mergeTargetId || busy) return;
    setBusy(true);
    setMergeError(null);
    try {
      const report = await mergeCategory(token, mergeSource.id, mergeTargetId);
      setNotice(
        `মার্জ হয়েছে — Merged: ${report.products_moved}টি পণ্য ও ${report.children_moved}টি উপ-ক্যাটাগরি সরেছে।`
      );
      setMergeSource(null);
      setMergeTargetId("");
      await reload();
    } catch (err) {
      setMergeError(mutationError(err));
    } finally {
      setBusy(false);
    }
  }

  // --- sibling reorder ---------------------------------------------------

  async function onMove(item: CategoryAdminView, direction: -1 | 1) {
    if (!token || busy) return;
    const siblings = allItems.filter(
      (other) => (other.parent_id ?? "") === (item.parent_id ?? "")
    );
    const index = siblings.findIndex((other) => other.id === item.id);
    const neighbour = siblings[index + direction];
    if (!neighbour) return;
    setBusy(true);
    setError(null);
    try {
      const list = await reorderCategories(token, [
        { id: item.id, sort_order: neighbour.sort_order },
        { id: neighbour.id, sort_order: item.sort_order },
      ]);
      setAllItems(list.items);
      setSummary(list.summary);
      await loadView();
    } catch (err) {
      setError(mutationError(err));
    } finally {
      setBusy(false);
    }
  }

  function siblingEnds(item: CategoryAdminView): { first: boolean; last: boolean } {
    const siblings = allItems.filter(
      (other) => (other.parent_id ?? "") === (item.parent_id ?? "")
    );
    const index = siblings.findIndex((other) => other.id === item.id);
    return { first: index <= 0, last: index === siblings.length - 1 };
  }

  // --- drill-in ----------------------------------------------------------

  const loadDrill = useCallback(
    async (next: DrillState) => {
      if (!token) return;
      setDrill({ ...next, products: null, total: null });
      try {
        const list = await getAdminCategoryProducts(token, next.id, {
          page: next.page,
          limit: DRILL_LIMIT,
          status: next.status || undefined,
        });
        setDrill({ ...next, products: list.items, total: list.total });
      } catch (err) {
        setError(err instanceof Error ? err.message : "পণ্য লোড করা যায়নি।");
        setDrill(null);
      }
    },
    [token]
  );

  function toggleDrill(item: CategoryAdminView) {
    if (drill?.id === item.id) {
      setDrill(null);
      return;
    }
    void loadDrill({ id: item.id, page: 1, status: "", total: null, products: null });
  }

  // --- detail ------------------------------------------------------------

  async function toggleDetail(item: CategoryAdminView) {
    if (!token) return;
    if (detailId === item.id) {
      setDetailId(null);
      setDetail(null);
      return;
    }
    setDetailId(item.id);
    setDetail(null);
    try {
      setDetail(await getAdminCategory(token, item.id));
    } catch (err) {
      setError(err instanceof Error ? err.message : "বিস্তারিত লোড করা যায়নি।");
      setDetailId(null);
    }
  }

  // --- import / export -----------------------------------------------------

  async function onExport() {
    if (!token || busy) return;
    setBusy(true);
    setError(null);
    try {
      const data = await exportTaxonomy(token);
      setPortText(JSON.stringify(data, null, 2));
      setNotice("এক্সপোর্ট তৈরি — Export ready below.");
    } catch (err) {
      setError(err instanceof Error ? err.message : "এক্সপোর্ট করা যায়নি।");
    } finally {
      setBusy(false);
    }
  }

  function openImport() {
    setImportError(null);
    try {
      const parsed = JSON.parse(portText) as { categories: TaxonomyPortRow[] };
      if (!Array.isArray(parsed.categories)) {
        throw new Error("JSON-এ categories তালিকা নেই — no categories array.");
      }
      setImportRows(parsed.categories);
      setImportOpen(true);
    } catch (err) {
      setImportError(
        err instanceof Error ? err.message : "JSON পড়া যায়নি।"
      );
      setImportRows(null);
      setImportOpen(true);
    }
  }

  async function submitImport() {
    if (!token || !importRows || busy) return;
    setBusy(true);
    setImportError(null);
    try {
      const report = await importTaxonomy(token, importRows);
      setNotice(
        `ইমপোর্ট হয়েছে — Imported: ${report.created}টি নতুন, ${report.updated}টি হালনাগাদ।`
      );
      setImportOpen(false);
      await reload();
    } catch (err) {
      setImportError(mutationError(err));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <h2>ক্যাটাগরি ট্যাক্সোনমি — Category taxonomy</h2>
      <p>
        সর্বোচ্চ ৩ স্তর গভীর গাছ। যেসব ক্যাটাগরিতে উপ-ক্যাটাগরি বা পণ্য
        আছে সেগুলো মোছা যায় না — আগে সরাতে হয়, অথবা মার্জ ব্যবহার
        করুন। কাঠামোগত বদলের জন্য{" "}
        <Link href="/admin/categories/tree">ট্রি এডিটর</Link>ও আছে। —
        A tree at most 3 levels deep. Categories with children or
        products cannot be deleted — reassign first, or merge. The{" "}
        <Link href="/admin/categories/tree">tree editor</Link> is the
        structural companion page.
      </p>
      {error && (
        <p role="alert">
          {error}{" "}
          <Button type="button" size="sm" onClick={() => void reload()}>
            আবার চেষ্টা — Retry
          </Button>
        </p>
      )}
      {notice && <p role="status">{notice}</p>}
      {stale && (
        <p role="alert">
          তালিকা বদলে গেছে — এই পেজের তথ্য পুরনো হতে পারে। — The
          taxonomy changed under you; this view may be stale.{" "}
          <Button type="button" size="sm" onClick={() => void reload()}>
            পুনরায় লোড — Reload
          </Button>
        </p>
      )}

      {summary && (
        <div
          className="pipeline-row"
          aria-label="ট্যাক্সোনমি সারাংশ — Taxonomy summary"
        >
          <span className="pipeline-chip">
            <Button
              size="sm"
              variant={statusFilter === "" ? "primary" : "default"}
              onClick={() => setStatusFilter("")}
            >
              মোট: {formatCount(summary.total)}টি
            </Button>
          </span>
          <span className="pipeline-chip">
            <Button
              size="sm"
              variant={statusFilter === "active" ? "primary" : "default"}
              onClick={() => setStatusFilter("active")}
            >
              সক্রিয়: {formatCount(summary.active)}টি
            </Button>
          </span>
          <span className="pipeline-chip">
            <Button
              size="sm"
              variant={statusFilter === "inactive" ? "primary" : "default"}
              onClick={() => setStatusFilter("inactive")}
            >
              নিষ্ক্রিয়: {formatCount(summary.inactive)}টি
            </Button>
          </span>
          <span className="pipeline-chip">
            <Badge tone="brand">
              ফিচার্ড {formatCount(summary.featured)}
            </Badge>
          </span>
          <span className="pipeline-chip">
            <Badge>মূল {formatCount(summary.roots)}</Badge>
          </span>
          <span className="pipeline-chip">
            <Badge>পণ্যসহ {formatCount(summary.with_products)}</Badge>
          </span>
          <span className="pipeline-chip">
            <Badge>গভীরতা {formatCount(summary.max_depth)}/3</Badge>
          </span>
        </div>
      )}

      <p>
        <Button type="button" onClick={openCreate} disabled={busy}>
          নতুন ক্যাটাগরি — New category
        </Button>
      </p>

      <div>
        <label>
          খুঁজুন — Search{" "}
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="slug / নাম…"
          />
        </label>{" "}
        <label>
          অবস্থা — Status{" "}
          <select
            value={statusFilter}
            onChange={(e) => setStatusFilter(e.target.value)}
          >
            <option value="">সব — All</option>
            <option value="active">সক্রিয় — Active</option>
            <option value="inactive">নিষ্ক্রিয় — Inactive</option>
          </select>
        </label>{" "}
        <label>
          <input
            type="checkbox"
            checked={featuredOnly}
            onChange={(e) => setFeaturedOnly(e.target.checked)}
          />{" "}
          শুধু ফিচার্ড — Featured only
        </label>
        {filtering && items !== null && summary !== null && (
          <span>
            {" "}
            — {formatCount(items.length)}টি দেখাচ্ছে (মোট{" "}
            {formatCount(summary.total)})
          </span>
        )}
      </div>

      {items === null ? (
        <div aria-busy="true">
          <Skeleton height={28} />
          <Skeleton height={28} />
          <Skeleton height={28} />
        </div>
      ) : items.length === 0 ? (
        <EmptyState title="কোনো ক্যাটাগরি মেলেনি — No categories match">
          <p>
            {filtering
              ? "ফিল্টার বদলে আবার দেখুন। — Try different filters."
              : "উপরের বোতামে প্রথম ক্যাটাগরি তৈরি করুন।"}
          </p>
        </EmptyState>
      ) : (
        <ul className="admin-category-list">
          {items.map((item) => {
            const ends = siblingEnds(item);
            return (
              <li key={item.id}>
                <span
                  style={{ paddingLeft: `${(item.depth - 1) * 24}px` }}
                  className="admin-category-row"
                >
                  <CategoryIcon iconKey={item.icon_key} />{" "}
                  <strong>{item.name_bn ?? item.name_en}</strong>{" "}
                  <span>
                    {item.name_en} · <code>{item.slug}</code> · স্তর{" "}
                    {item.depth}
                  </span>{" "}
                  {!item.is_active && <Badge>নিষ্ক্রিয় — inactive</Badge>}{" "}
                  {item.is_featured && <Badge>ফিচার্ড — featured</Badge>}{" "}
                  <span>
                    {item.child_count}টি উপ-ক্যাটাগরি · {item.product_count}
                    টি পণ্য যুক্ত (সরাসরি)
                  </span>{" "}
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy}
                    onClick={() => openEdit(item)}
                  >
                    সম্পাদনা
                  </Button>{" "}
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy || ends.first}
                    onClick={() => void onMove(item, -1)}
                  >
                    ↑
                  </Button>{" "}
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy || ends.last}
                    onClick={() => void onMove(item, 1)}
                  >
                    ↓
                  </Button>{" "}
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy}
                    onClick={() => toggleDrill(item)}
                  >
                    পণ্য ({item.product_count})
                  </Button>{" "}
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy}
                    onClick={() => void toggleDetail(item)}
                  >
                    বিস্তারিত
                  </Button>{" "}
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy}
                    onClick={() => {
                      setMergeSource(item);
                      setMergeTargetId("");
                      setMergeError(null);
                    }}
                  >
                    মার্জ
                  </Button>{" "}
                  <Button
                    type="button"
                    size="sm"
                    disabled={busy}
                    onClick={() => {
                      setDeleteTarget(item);
                      setDeleteError(null);
                    }}
                  >
                    মুছুন
                  </Button>
                </span>
                {drill?.id === item.id && (
                  <div className="admin-category-drill">
                    <p>
                      এই উপ-গাছের পণ্য — Subtree products{" "}
                      <label>
                        অবস্থা{" "}
                        <select
                          value={drill.status}
                          onChange={(e) =>
                            void loadDrill({
                              ...drill,
                              status: e.target.value,
                              page: 1,
                            })
                          }
                        >
                          <option value="">সব</option>
                          <option value="active">active</option>
                          <option value="draft">draft</option>
                          <option value="archived">archived</option>
                        </select>
                      </label>
                    </p>
                    {drill.products === null ? (
                      <p>লোড হচ্ছে…</p>
                    ) : drill.products.length === 0 ? (
                      <p>
                        এই উপ-গাছে কোনো পণ্য নেই — No products in this
                        subtree.
                      </p>
                    ) : (
                      <>
                        <ul>
                          {drill.products.map((product) => (
                            <li key={product.id}>
                              {product.title} — {product.store_slug} (
                              {product.status})
                            </li>
                          ))}
                        </ul>
                        <p>
                          মোট {formatCount(drill.total ?? 0)}টি · পৃষ্ঠা{" "}
                          {drill.page}{" "}
                          <Button
                            type="button"
                            size="sm"
                            disabled={drill.page <= 1}
                            onClick={() =>
                              void loadDrill({
                                ...drill,
                                page: drill.page - 1,
                              })
                            }
                          >
                            ← আগের
                          </Button>{" "}
                          <Button
                            type="button"
                            size="sm"
                            disabled={
                              drill.total === null ||
                              drill.page * DRILL_LIMIT >= drill.total
                            }
                            onClick={() =>
                              void loadDrill({
                                ...drill,
                                page: drill.page + 1,
                              })
                            }
                          >
                            পরের →
                          </Button>
                        </p>
                      </>
                    )}
                  </div>
                )}
                {detailId === item.id && (
                  <div className="admin-category-drill">
                    {detail === null ? (
                      <p>লোড হচ্ছে…</p>
                    ) : (
                      <>
                        <p>
                          পথ — Path:{" "}
                          {detail.path
                            .map((entry) => entry.name_en)
                            .join(" › ") || "—"}
                        </p>
                        <p>
                          তৈরি — Created {formatDhakaDateTime(detail.created_at)}{" "}
                          · হালনাগাদ — Updated{" "}
                          {formatDhakaDateTime(detail.updated_at)}
                        </p>
                        <p>সাম্প্রতিক অডিট — Recent audit:</p>
                        {detail.audit_entries.length === 0 ? (
                          <p>কোনো অডিট এন্ট্রি নেই — No audit entries.</p>
                        ) : (
                          <ul>
                            {detail.audit_entries.map((entry) => (
                              <li key={entry.id}>
                                <code>{entry.action}</code> —{" "}
                                {entry.admin_phone_masked} ·{" "}
                                {formatDhakaDateTime(entry.created_at)}{" "}
                                {entry.detail && (
                                  <code>
                                    {JSON.stringify(entry.detail)}
                                  </code>
                                )}
                              </li>
                            ))}
                          </ul>
                        )}
                      </>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      )}

      <h3>ইমপোর্ট / এক্সপোর্ট — Import / export</h3>
      <p>
        পুরো গাছটি স্লাগ-ভিত্তিক JSON আকারে — এক পরিবেশ থেকে অন্য
        পরিবেশে নেওয়ার জন্য। ইমপোর্ট হলো স্লাগ দিয়ে আপসার্ট: নাম
        দেওয়া নোডগুলো তৈরি/হালনাগাদ হয়, বাকিরা অপরিবর্তিত থাকে।
        সতর্ক থাকুন: নাম দেওয়া প্রতিটি নোডের জন্য ইমপোর্ট
        পূর্ণ-অবস্থা — যেসব ফিল্ড বাদ যাবে সেগুলো ডিফল্টে ফিরে যাবে,
        আগের মান থাকবে না। — The whole tree as slug-keyed JSON.
        Import upserts by slug; unnamed nodes are untouched. Note:
        for every named node the import is FULL-state — omitted
        fields reset to defaults rather than keeping their current
        values.
      </p>
      <p>
        <Button type="button" disabled={busy} onClick={() => void onExport()}>
          এক্সপোর্ট — Export
        </Button>{" "}
        <Button type="button" disabled={busy} onClick={openImport}>
          ইমপোর্ট — Import…
        </Button>
      </p>
      <textarea
        value={portText}
        onChange={(e) => setPortText(e.target.value)}
        rows={14}
        style={{ width: "100%" }}
        placeholder='{"categories": [{"slug": "…", "name_en": "…"}]}'
        aria-label="ট্যাক্সোনমি JSON"
      />

      {/* create / edit */}
      <Dialog
        open={formOpen}
        onClose={() => setFormOpen(false)}
        title={
          editing
            ? "ক্যাটাগরি সম্পাদনা — Edit category"
            : "নতুন ক্যাটাগরি — New category"
        }
        onConfirm={() => void submitForm()}
        confirmLabel={editing ? "হালনাগাদ করুন" : "তৈরি করুন"}
        confirmDisabled={busy || !form.slug.trim() || !form.name_en.trim()}
        busy={busy}
        error={formError}
      >
        <label>
          স্লাগ (slug)
          <input
            value={form.slug}
            onChange={(e) => setForm({ ...form, slug: e.target.value })}
            placeholder="mens-fashion"
          />
        </label>
        {slugChanged && (
          <p role="note">
            সতর্কতা: স্লাগ বদলালে এই ক্যাটাগরির পুরনো ঠিকানা{" "}
            <code>/categories/{editing.slug}</code> ভেঙে যাবে — কোনো
            রিডাইরেক্ট নেই; বুকমার্ক ও শেয়ার করা লিংক কাজ করবে না।
            পণ্যের যোগসূত্র আইডি দিয়ে, তাই কোনো পণ্য হারাবে না। —
            Renaming the slug breaks the old public URL; there is no
            redirect. Products link by id and are not lost.
          </p>
        )}
        <label>
          নাম (English)
          <input
            value={form.name_en}
            onChange={(e) => setForm({ ...form, name_en: e.target.value })}
          />
        </label>
        {nameChanged && (
          <p role="note">
            দ্রষ্টব্য: ইংরেজি নাম বদলালে যুক্ত পণ্যের সংরক্ষিত লেবেল
            এখনই বদলায় না — প্রতিটি পণ্যের নিজের পরের হালনাগাদে
            মিলবে। (মার্জে লেবেল সঙ্গে সঙ্গে মেলে।) — Renaming does
            not rewrite stored product labels; each product re-syncs
            on its own next write. (A merge re-syncs immediately.)
          </p>
        )}
        <label>
          নাম (বাংলা)
          <input
            value={form.name_bn}
            onChange={(e) => setForm({ ...form, name_bn: e.target.value })}
          />
        </label>
        <label>
          মূল ক্যাটাগরি (parent)
          <select
            value={form.parent_id}
            onChange={(e) => setForm({ ...form, parent_id: e.target.value })}
          >
            <option value="">— শীর্ষ স্তর (top level) —</option>
            {allItems
              .filter(
                (item) =>
                  item.id !== editing?.id && !editingDescendants.has(item.id)
              )
              .map((item) => (
                <option key={item.id} value={item.id}>
                  {"  ".repeat(Math.max(0, item.depth - 1))}
                  {item.name_en} ({item.slug})
                </option>
              ))}
          </select>
        </label>
        <label>
          আইকন (icon)
          <select
            value={form.icon_key}
            onChange={(e) => setForm({ ...form, icon_key: e.target.value })}
          >
            {CATEGORY_ICON_KEYS.map((key) => (
              <option key={key} value={key}>
                {key}
              </option>
            ))}
          </select>
        </label>
        <label>
          ক্রম (sort order)
          <input
            value={form.sort_order}
            onChange={(e) => setForm({ ...form, sort_order: e.target.value })}
            inputMode="numeric"
          />
        </label>
        <label>
          <input
            type="checkbox"
            checked={form.is_active}
            onChange={(e) => setForm({ ...form, is_active: e.target.checked })}
          />{" "}
          সক্রিয় (active)
        </label>
        <label>
          <input
            type="checkbox"
            checked={form.is_featured}
            onChange={(e) =>
              setForm({ ...form, is_featured: e.target.checked })
            }
          />{" "}
          হোমে ফিচার্ড (featured on home)
        </label>
        {editing && (
          <p>
            কোনো বদল না করে সংরক্ষণ করলে সার্ভার 409 দেবে — কিছুই
            লেখা হবে না। — Saving with no changes is refused (409);
            nothing is written.
          </p>
        )}
      </Dialog>

      {/* delete */}
      <Dialog
        open={deleteTarget !== null}
        onClose={() => setDeleteTarget(null)}
        title="ক্যাটাগরি মুছুন — Delete category"
        variant="danger"
        onConfirm={() => void submitDelete()}
        confirmLabel="মুছে ফেলুন — Delete"
        confirmDisabled={busy || deleteBlocked}
        busy={busy}
        error={deleteError}
      >
        {deleteTarget && (
          <>
            <p>
              <strong>{deleteTarget.name_en}</strong> (
              <code>{deleteTarget.slug}</code>) —{" "}
              {deleteTarget.child_count}টি উপ-ক্যাটাগরি,{" "}
              {deleteTarget.product_count}টি সরাসরি যুক্ত পণ্য।
            </p>
            {deleteBlocked ? (
              <p>
                এই ক্যাটাগরি এখন মোছা যাবে না: উপ-ক্যাটাগরি বা পণ্য
                যুক্ত থাকলে সার্ভার মুছতে দেয় না। আগে সেগুলো সরান,
                অথবা এই ক্যাটাগরি অন্য ক্যাটাগরিতে মার্জ করুন — মার্জে
                সবকিছু লক্ষ্যে সরে যায়। — It cannot be deleted while
                children or products are attached. Reassign them, or
                merge this category into another instead.
              </p>
            ) : (
              <p>
                এটি স্থায়ীভাবে মুছে যাবে (কোনো আবর্জনা-ঝুড়ি নেই)।
                স্লাগটি পরে আবার ব্যবহার করা যাবে। — This deletes the
                category permanently; the slug becomes reusable.
              </p>
            )}
          </>
        )}
      </Dialog>

      {/* merge */}
      <Dialog
        open={mergeSource !== null}
        onClose={() => setMergeSource(null)}
        title="ক্যাটাগরি মার্জ — Merge category"
        onConfirm={() => void submitMerge()}
        confirmLabel="মার্জ করুন — Merge"
        confirmDisabled={busy || !mergeTargetId}
        busy={busy}
        error={mergeError}
      >
        {mergeSource && (
          <>
            <p>
              <strong>{mergeSource.name_en}</strong> (
              <code>{mergeSource.slug}</code>)-এর সরাসরি যুক্ত{" "}
              {mergeSource.product_count}টি পণ্য ও{" "}
              {mergeSource.child_count}টি উপ-ক্যাটাগরি লক্ষ্য
              ক্যাটাগরিতে সরে যাবে, তারপর উৎস ক্যাটাগরিটি{" "}
              <strong>মুছে যাবে</strong>। যেসব পণ্যের লেবেল উৎসের
              নামের সঙ্গে মিলে লেখা হয়েছিল সেগুলো লক্ষ্যের নামে
              মিলিয়ে যাবে; হাতে লেখা লেবেল যেমন আছে তেমনই থাকবে। —
              The source's direct products and children move to the
              target, then the source is deleted. Synced product
              labels re-sync to the target's name; hand-typed labels
              stay as typed.
            </p>
            <label>
              লক্ষ্য ক্যাটাগরি — Merge into
              <select
                value={mergeTargetId}
                onChange={(e) => setMergeTargetId(e.target.value)}
              >
                <option value="">— বেছে নিন —</option>
                {allItems
                  .filter(
                    (item) =>
                      item.id !== mergeSource.id &&
                      !mergeBlockedIds.has(item.id)
                  )
                  .map((item) => (
                    <option key={item.id} value={item.id}>
                      {item.name_en} ({item.slug})
                      {item.is_active ? "" : " — নিষ্ক্রিয়"}
                    </option>
                  ))}
              </select>
            </label>
            {mergeTarget && !mergeTarget.is_active && (
              <p role="note">
                সতর্কতা: লক্ষ্য ক্যাটাগরি নিষ্ক্রিয় — সরানো পণ্যগুলো
                একটি অদৃশ্য ক্যাটাগরির নিচে থাকবে, যতক্ষণ না লক্ষ্য
                সক্রিয় করা হয়। — The target is inactive: moved
                products will sit under a hidden category until it is
                reactivated.
              </p>
            )}
          </>
        )}
      </Dialog>

      {/* import */}
      <Dialog
        open={importOpen}
        onClose={() => setImportOpen(false)}
        title="ট্যাক্সোনমি ইমপোর্ট — Import taxonomy"
        onConfirm={() => void submitImport()}
        confirmLabel="ইমপোর্ট করুন — Import"
        confirmDisabled={busy || importRows === null}
        busy={busy}
        error={importError}
      >
        {importRows ? (
          <>
            <p>
              এই নথিতে <strong>{importRows.length}টি</strong> ক্যাটাগরি
              আছে। নাম দেওয়া প্রতিটি নোড স্লাগ দিয়ে তৈরি/হালনাগাদ হবে
              — পূর্ণ-অবস্থা হিসেবে: যেসব ফিল্ড বাদ যাবে সেগুলো ডিফল্টে
              ফিরে যাবে। নাম না-দেওয়া নোডগুলো অপরিবর্তিত থাকবে। পুরো
              ইমপোর্ট একটাই লেনদেন — যেকোনো ভুলে কিছুই লেখা হবে না। —
              The document names {importRows.length} categories. Each
              named node is upserted by slug as FULL state (omitted
              fields reset to defaults); unnamed nodes are untouched.
              The import is one transaction: any error writes nothing.
            </p>
            <p>
              আরও দুটি কথা: (১) নথিতে স্লাগ বদলানো মানে নাম বদল নয় —
              নতুন স্লাগে নতুন নোড তৈরি হবে, পুরনোটি থেকে যাবে। (২)
              কিছু না বদলালেও নাম দেওয়া প্রতিটি নোডের হালনাগাদের
              সময় (updated_at) এগিয়ে যাবে এবং একটি অডিট এন্ট্রি
              লেখা হবে। — Two more facts: editing a slug in the
              document CREATES a new node — it never renames; the
              old node stays. And a no-change re-import still bumps
              every named node's updated_at and writes an audit row.
            </p>
            {importRows.length > 500 && (
              <p role="note">
                সতর্কতা: একবারে সর্বোচ্চ ৫০০টি নোড ইমপোর্ট করা যায় —
                এই নথি সার্ভার ফিরিয়ে দেবে। ভাগ করে পাঠান। — An
                import carries at most 500 rows; this document will
                be refused whole. Split it.
              </p>
            )}
          </>
        ) : (
          <p>JSON পড়া যায়নি — নিচের ঘরের লেখা ঠিক করে আবার চেষ্টা করুন।</p>
        )}
      </Dialog>
    </>
  );
}
