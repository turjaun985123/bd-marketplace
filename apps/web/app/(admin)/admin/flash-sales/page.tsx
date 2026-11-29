"use client";

import { Suspense, useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import AdminShell from "@/components/AdminShell";
import { Badge, Button, Dialog, EmptyState, Skeleton } from "@/components/ui";
import {
  ApiCallError,
  createAdminFlashSale,
  deleteAdminFlashSale,
  flashSaleStatusLabel,
  getAdminFlashSale,
  listAdminFlashSales,
  listAdminProducts,
  productStatusLabel,
  setAdminFlashSaleItems,
  updateAdminFlashSale,
  type AdminFlashSale,
  type AdminFlashSaleDetail,
  type AdminFlashSaleList,
  type AdminProduct,
} from "@/lib/api";
import {
  formatBdt,
  formatCount,
  formatDhakaDateTime,
  isoToLocalInput,
  localInputToIso,
  parseTakaToPoisha,
} from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const PAGE_LIMIT = 25;

const VALID_STATUSES = ["live", "scheduled", "expired", "inactive"];

const STATUS_FILTERS: { value: string; label: string }[] = [
  { value: "", label: "সব — All" },
  { value: "live", label: flashSaleStatusLabel("live") },
  { value: "scheduled", label: flashSaleStatusLabel("scheduled") },
  { value: "expired", label: flashSaleStatusLabel("expired") },
  { value: "inactive", label: flashSaleStatusLabel("inactive") },
];

const SORT_OPTIONS: { value: string; label: string }[] = [
  { value: "window_start", label: "উইন্ডো (নতুন আগে) — Window, newest first" },
  { value: "newest", label: "তৈরি (নতুন আগে) — Created, newest first" },
  { value: "oldest", label: "তৈরি (পুরনো আগে) — Created, oldest first" },
  { value: "ending_soon", label: "শেষ হবে শীঘ্রই — Ending soon" },
];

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
 * Flash sales (Wave 52, remade by the admin flash sales
 * remake): time-boxed platform-wide price drops. While a
 * sale is live its price REPLACES the product's base price
 * everywhere — cart, checkout snapshot, and therefore the
 * seller payout and commission derived from the snapshot.
 *
 * The remake's rules, shown where they bite:
 *
 * - The lifecycle on every row is the SERVER's derivation
 *   (the pre-remake page computed it in the browser, and
 *   showed no state at all for a switched-off sale).
 * - Editing a LIVE sale is a money event and the dialogs
 *   say so: window and item changes apply the moment they
 *   save — unsold units reprice immediately, orders
 *   already placed keep their snapshot prices. A reprice
 *   restarts the item's cap count at the new price (the
 *   cap counts units sold AT the current price — the
 *   settled definition); the old count stays in the audit
 *   log, which every mutation now writes.
 * - A cap may not be set below the units already sold at
 *   the price being set — the API refuses it with both
 *   figures, and the error stays inside the dialog.
 * - Every change to a seller's product terms notifies
 *   that seller; deactivating or deleting a live sale
 *   tells every affected seller in the same write.
 * - The sold/cap numbers are the price resolution's own
 *   aggregate — the same numbers checkout uses.
 */
export default function AdminFlashSalesPage() {
  return (
    <AdminShell>
      <Suspense fallback={<p>লোড হচ্ছে…</p>}>
        <FlashSales />
      </Suspense>
    </AdminShell>
  );
}

type DialogState =
  | { kind: "create" }
  | { kind: "edit"; sale: AdminFlashSale }
  | { kind: "items"; sale: AdminFlashSale }
  | { kind: "delete"; sale: AdminFlashSale }
  | null;

/** One editable item row of the flash sale editor. */
interface EditorRow {
  productId: string;
  productTitle: string;
  basePricePoisha: number;
  /** The sale price as typed, in taka (converted on save). */
  salePriceTaka: string;
  /** The cap as typed; empty = uncapped. */
  stockCap: string;
  /** Units already sold at the sale price (API accounting). */
  soldAtSale: number;
  capRemaining: number | null;
  /** Visibility facts; null when the row came from the picker. */
  productStatus: string | null;
  storeStatus: string | null;
  adminHiddenAt: string | null;
  publiclyVisible: boolean;
}

function FlashSales() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const initialStatus = (() => {
    const param = searchParams.get("status") ?? "";
    return VALID_STATUSES.includes(param) ? param : "";
  })();
  const [status, setStatus] = useState(initialStatus);
  const [sort, setSort] = useState("window_start");
  const [qInput, setQInput] = useState("");
  const [q, setQ] = useState("");
  const [page, setPage] = useState(1);

  const [list, setList] = useState<AdminFlashSaleList | null>(null);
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
  const [detail, setDetail] = useState<AdminFlashSaleDetail | null>(null);
  const [detailError, setDetailError] = useState(false);
  const [loadingDetailId, setLoadingDetailId] = useState<string | null>(null);
  const hasDataRef = useRef(false);

  const [dialog, setDialog] = useState<DialogState>(null);
  const [dialogError, setDialogError] = useState<string | null>(null);
  const [formBusy, setFormBusy] = useState(false);

  // The create/edit form. On edit, `formOriginal` keeps the
  // sale so an untouched datetime field can send its stored
  // instant verbatim (the datetime-local input only carries
  // minutes — re-converting an untouched field would
  // silently truncate stored seconds).
  const [formOriginal, setFormOriginal] = useState<AdminFlashSale | null>(null);
  const [title, setTitle] = useState("");
  const [startsAt, setStartsAt] = useState("");
  const [endsAt, setEndsAt] = useState("");
  const [isActive, setIsActive] = useState(true);

  // The item editor: rows of the sale in the items dialog,
  // and the admin product picker state.
  const [rows, setRows] = useState<EditorRow[]>([]);
  const [itemsLoading, setItemsLoading] = useState(false);
  const [pickerQuery, setPickerQuery] = useState("");
  const [pickerResults, setPickerResults] = useState<AdminProduct[]>([]);

  const load = useCallback(async () => {
    if (!token) return;
    try {
      const next = await listAdminFlashSales(token, {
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

  const reload = useCallback(() => setTick((t) => t + 1), []);

  // Debounced search: the input updates immediately, the
  // query that reaches the API follows after a pause.
  useEffect(() => {
    const handle = setTimeout(() => {
      setQ(qInput.trim());
      setPage(1);
    }, 300);
    return () => clearTimeout(handle);
  }, [qInput]);

  function changeStatus(value: string) {
    setStatus(value);
    setPage(1);
  }

  function changeSort(value: string) {
    setSort(value);
    setPage(1);
  }

  const loadDetail = useCallback(
    async (id: string) => {
      if (!token) return;
      setLoadingDetailId(id);
      setDetailError(false);
      try {
        setDetail(await getAdminFlashSale(token, id));
      } catch {
        setDetail(null);
        setDetailError(true);
      } finally {
        setLoadingDetailId(null);
      }
    },
    [token]
  );

  function toggleDetail(sale: AdminFlashSale) {
    if (expandedId === sale.id) {
      setExpandedId(null);
      setDetail(null);
      return;
    }
    setExpandedId(sale.id);
    setDetail(null);
    void loadDetail(sale.id);
  }

  function closeDialog() {
    if (formBusy) return;
    setDialog(null);
    setDialogError(null);
  }

  function openCreate() {
    setFormOriginal(null);
    setTitle("");
    setStartsAt("");
    setEndsAt("");
    setIsActive(true);
    setDialogError(null);
    setDialog({ kind: "create" });
  }

  function openEdit(sale: AdminFlashSale) {
    setFormOriginal(sale);
    setTitle(sale.title);
    setStartsAt(isoToLocalInput(sale.starts_at));
    setEndsAt(isoToLocalInput(sale.ends_at));
    setIsActive(sale.is_active);
    setDialogError(null);
    setDialog({ kind: "edit", sale });
  }

  async function openItems(sale: AdminFlashSale) {
    if (!token) return;
    setDialog({ kind: "items", sale });
    setDialogError(null);
    setRows([]);
    setPickerQuery("");
    setPickerResults([]);
    setItemsLoading(true);
    try {
      const loaded = await getAdminFlashSale(token, sale.id);
      setRows(
        loaded.items.map((item) => ({
          productId: item.product_id,
          productTitle: item.product_title,
          basePricePoisha: item.base_price_poisha,
          salePriceTaka: String(item.sale_price_poisha / 100),
          stockCap: item.stock_cap === null ? "" : String(item.stock_cap),
          soldAtSale: item.sold_at_sale,
          capRemaining: item.cap_remaining,
          productStatus: item.product_status,
          storeStatus: item.store_status,
          adminHiddenAt: item.admin_hidden_at,
          publiclyVisible: item.publicly_visible,
        }))
      );
    } catch (err) {
      setDialogError(err instanceof Error ? err.message : String(err));
    } finally {
      setItemsLoading(false);
    }
  }

  function openDelete(sale: AdminFlashSale) {
    setDialogError(null);
    setDialog({ kind: "delete", sale });
  }

  /** The ISO value for a datetime field: an untouched field
   * sends the stored instant verbatim; a changed field
   * converts. A flash bound can never be cleared — an
   * emptied field is a form error, handled by the caller. */
  function fieldIso(value: string, originalIso: string | null): string | null {
    if (value === "") return null;
    if (originalIso && value === isoToLocalInput(originalIso)) {
      return originalIso;
    }
    return localInputToIso(value);
  }

  async function submitForm() {
    if (!token || !dialog || (dialog.kind !== "create" && dialog.kind !== "edit")) {
      return;
    }
    if (title.trim() === "") {
      setDialogError("শিরোনাম আবশ্যক — A title is required.");
      return;
    }
    const editing = dialog.kind === "edit" ? formOriginal : null;
    const startsIso = fieldIso(startsAt, editing?.starts_at ?? null);
    const endsIso = fieldIso(endsAt, editing?.ends_at ?? null);
    if (!startsIso || !endsIso) {
      setDialogError(
        "শুরু ও শেষের সময় দুটোই আবশ্যক — Both the start and end times are required (a flash sale always has an end)."
      );
      return;
    }
    setFormBusy(true);
    setDialogError(null);
    try {
      const input = {
        title: title.trim(),
        starts_at: startsIso,
        ends_at: endsIso,
        is_active: isActive,
      };
      if (dialog.kind === "edit") {
        await updateAdminFlashSale(token, dialog.sale.id, input);
        setNotice("ফ্ল্যাশ সেল আপডেট হয়েছে — Flash sale updated.");
      } else {
        await createAdminFlashSale(token, input);
        setNotice("ফ্ল্যাশ সেল তৈরি হয়েছে — Flash sale created.");
      }
      setDialog(null);
      await load();
    } catch (err) {
      if (
        dialog.kind === "edit" &&
        err instanceof ApiCallError &&
        err.status === 409
      ) {
        // The no-op / overlap answer: freeze the row, show
        // the server's message at page level and reload the
        // authoritative state.
        const id = dialog.sale.id;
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
      await deleteAdminFlashSale(token, dialog.sale.id);
      setNotice("ফ্ল্যাশ সেল মোছা হয়েছে — Flash sale deleted.");
      if (expandedId === dialog.sale.id) {
        setExpandedId(null);
        setDetail(null);
      }
      setDialog(null);
      await load();
    } catch (err) {
      setDialogError(err instanceof Error ? err.message : String(err));
    } finally {
      setFormBusy(false);
    }
  }

  function updateRow(productId: string, patch: Partial<EditorRow>) {
    setRows((current) =>
      current.map((row) =>
        row.productId === productId ? { ...row, ...patch } : row
      )
    );
  }

  async function saveItems() {
    if (!token || dialog?.kind !== "items") return;
    const items: { product_id: string; sale_price_poisha: number; stock_cap: number | null }[] = [];
    for (const row of rows) {
      const salePrice = parseTakaToPoisha(row.salePriceTaka);
      if (salePrice === null || salePrice <= 0) {
        setDialogError(
          `"${row.productTitle}"-এর সেল মূল্য ঠিকমতো লিখুন (টাকায়)। (Enter a valid sale price in taka for "${row.productTitle}".)`
        );
        return;
      }
      let cap: number | null = null;
      if (row.stockCap.trim() !== "") {
        cap = Number.parseInt(row.stockCap, 10);
        if (!Number.isFinite(cap) || cap <= 0) {
          setDialogError(
            `"${row.productTitle}"-এর স্টক ক্যাপ ধনাত্মক সংখ্যা হতে হবে, অথবা খালি রাখুন। (The stock cap must be a positive number, or empty for uncapped.)`
          );
          return;
        }
      }
      items.push({
        product_id: row.productId,
        sale_price_poisha: salePrice,
        stock_cap: cap,
      });
    }
    setFormBusy(true);
    setDialogError(null);
    try {
      await setAdminFlashSaleItems(token, dialog.sale.id, items);
      setNotice("আইটেম সংরক্ষিত — Items saved.");
      setDialog(null);
      if (expandedId === dialog.sale.id) void loadDetail(dialog.sale.id);
      await load();
    } catch (err) {
      // A 400 here is usually the cap guardrail naming the
      // sold figure — it stays inside the dialog, next to
      // the rows it describes.
      setDialogError(err instanceof Error ? err.message : String(err));
    } finally {
      setFormBusy(false);
    }
  }

  // The picker searches the ADMIN product queue (the
  // collections pattern), so draft, taken-down and
  // suspended-store products are findable — admission is
  // existence-only, and the rows badge what buyers cannot
  // see.
  useEffect(() => {
    if (!token || dialog?.kind !== "items") return;
    const query = pickerQuery.trim();
    if (query === "") {
      setPickerResults([]);
      return;
    }
    const handle = setTimeout(() => {
      listAdminProducts(token, { q: query, limit: 20 })
        .then((r) => setPickerResults(r.items))
        .catch(() => setPickerResults([]));
    }, 300);
    return () => clearTimeout(handle);
  }, [token, dialog, pickerQuery]);

  const rowIds = new Set(rows.map((r) => r.productId));
  const totalPages = list
    ? Math.max(1, Math.ceil(list.total / PAGE_LIMIT))
    : 1;
  const liveSale = list?.items.find((sale) => sale.status === "live") ?? null;

  return (
    <>
      <div className="admin-overview-head">
        <div>
          <h1>ফ্ল্যাশ সেল — Flash sales</h1>
          <p className="admin-muted">
            সর্বশেষ হালনাগাদ: {asOf ? formatDhakaDateTime(asOf) : "—"} (ঢাকা
            সময়)
          </p>
        </div>
        <div>
          <Button variant="primary" onClick={openCreate}>
            নতুন সেল — New sale
          </Button>{" "}
          <Button onClick={reload}>রিফ্রেশ — Refresh</Button>
        </div>
      </div>
      <p className="admin-muted">
        নির্দিষ্ট সময়ের দাম-ছাড়: সেল চলাকালীন সেল মূল্যই পণ্যের মূল্য —
        কার্ট, চেকআউট আর বিক্রেতার পে-আউট সব সেই মূল্য থেকেই হিসাব হয়।
        একসাথে একটির বেশি সক্রিয় সেল চলতে পারে না। প্রতিটি পরিবর্তন অডিট
        লগে লেখা হয়, আর বিক্রেতা নিজের পণ্যের শর্ত বদলালে জানতে পারেন।
        (Time-boxed price drops: while a sale is live the sale price IS the
        product's price — cart, checkout and seller payout all derive from
        it. Only one active sale may cover any instant. Every change is
        written to the audit log, and sellers are told when their own
        products' terms change.)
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
          অবস্থা — Status{" "}
          <select
            value={status}
            onChange={(e) => changeStatus(e.target.value)}
          >
            {STATUS_FILTERS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>{" "}
        <label>
          সাজানো — Sort{" "}
          <select value={sort} onChange={(e) => changeSort(e.target.value)}>
            {SORT_OPTIONS.map((option) => (
              <option key={option.value} value={option.value}>
                {option.label}
              </option>
            ))}
          </select>
        </label>{" "}
        <label>
          খুঁজুন — Search{" "}
          <input
            type="search"
            value={qInput}
            onChange={(e) => setQInput(e.target.value)}
            placeholder="সেলের শিরোনাম — Sale title"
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
            হালনাগাদ করা যায়নি — নিচের তথ্য আগের লোডের। (Couldn&apos;t
            refresh — showing the last loaded data.)
          </span>{" "}
          <Button size="sm" onClick={reload}>
            আবার চেষ্টা করুন — Retry
          </Button>
        </div>
      ) : null}

      {liveSale ? (
        <p className="admin-flash-line">
          <Badge tone="flash">লাইভ — Live now</Badge>{" "}
          <strong>{liveSale.title}</strong> · শেষ:{" "}
          {formatDhakaDateTime(liveSale.ends_at)} · {formatCount(liveSale.item_count)}
          টি আইটেম — items
        </p>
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
          <p>ফ্ল্যাশ সেল লোড করা যায়নি — Couldn&apos;t load flash sales.</p>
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

      {list && list.items.length > 0 ? (
        <div className="queue-list">
          {list.items.map((sale) => (
            <SaleRow
              key={sale.id}
              sale={sale}
              conflicted={conflictedIds.has(sale.id)}
              expanded={expandedId === sale.id}
              detail={expandedId === sale.id ? detail : null}
              detailError={expandedId === sale.id && detailError}
              detailLoading={loadingDetailId === sale.id}
              onToggleDetail={() => toggleDetail(sale)}
              onRetryDetail={() => void loadDetail(sale.id)}
              onEdit={() => openEdit(sale)}
              onItems={() => void openItems(sale)}
              onDelete={() => openDelete(sale)}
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
          dialog?.kind === "delete" ? () => void confirmDelete() : undefined
        }
        confirmLabel={
          dialog?.kind === "delete" ? "মুছুন — Delete" : undefined
        }
        busy={formBusy}
        error={dialogError}
      >
        {dialog?.kind === "create" || dialog?.kind === "edit" ? (
          <SaleForm
            editing={dialog.kind === "edit" ? dialog.sale : null}
            title={title}
            startsAt={startsAt}
            endsAt={endsAt}
            isActive={isActive}
            busy={formBusy}
            onTitle={setTitle}
            onStartsAt={setStartsAt}
            onEndsAt={setEndsAt}
            onIsActive={setIsActive}
            onSubmit={() => void submitForm()}
          />
        ) : null}
        {dialog?.kind === "items" ? (
          <ItemsEditor
            sale={dialog.sale}
            rows={rows}
            loading={itemsLoading}
            busy={formBusy}
            pickerQuery={pickerQuery}
            pickerResults={pickerResults}
            rowIds={rowIds}
            onPickerQuery={setPickerQuery}
            onUpdateRow={updateRow}
            onRemoveRow={(productId) =>
              setRows((current) =>
                current.filter((r) => r.productId !== productId)
              )
            }
            onAddProduct={(product) =>
              setRows((current) => [
                ...current,
                {
                  productId: product.id,
                  productTitle: product.title,
                  basePricePoisha: product.price_poisha,
                  salePriceTaka: String(product.price_poisha / 100),
                  stockCap: "",
                  soldAtSale: 0,
                  capRemaining: null,
                  productStatus: product.status,
                  storeStatus: product.store_status,
                  adminHiddenAt: product.admin_hidden_at,
                  publiclyVisible:
                    product.status === "active" &&
                    product.store_status === "active" &&
                    product.admin_hidden_at === null,
                },
              ])
            }
            onSave={() => void saveItems()}
          />
        ) : null}
        {dialog?.kind === "delete" ? (
          <div>
            <p>
              <strong>{dialog.sale.title}</strong> — এই ফ্ল্যাশ সেলটি
              স্থায়ীভাবে মোছা হবে। (This flash sale will be permanently
              deleted.)
            </p>
            <ul>
              <li>
                সেলের সব আইটেমও মুছে যাবে, আর এই সেলের বিক্রির হিসাব (কোন
                পণ্য কতটি সেল মূল্যে বিক্রি হয়েছিল) আর কোথাও পাওয়া যাবে না —
                শুধু অডিট লগের স্ন্যাপশটে থেকে যাবে। (Its items are deleted
                too, and the sale&apos;s sold history becomes unrecoverable
                except for the snapshot written to the audit log.)
              </li>
              <li>
                ইতিমধ্যে দেওয়া অর্ডার আগের স্ন্যাপশট মূল্যেই থাকবে — কোনো
                অর্ডার বদলাবে না। (Orders already placed keep their snapshot
                prices — no order changes.)
              </li>
              <li>
                শুধু সেল থামাতে চাইলে মোছার বদলে সেলটি বন্ধ (inactive) করুন —
                সেটি ফেরত আনা যায়, আর আইটেমগুলো থেকে যায়। (To merely stop
                the sale, switch it off instead — that is reversible and
                keeps the items.)
              </li>
            </ul>
          </div>
        ) : null}
      </Dialog>
    </>
  );
}

function dialogTitle(dialog: DialogState): string {
  switch (dialog?.kind) {
    case "create":
      return "নতুন ফ্ল্যাশ সেল — New flash sale";
    case "edit":
      return "ফ্ল্যাশ সেল সম্পাদনা — Edit flash sale";
    case "items":
      return "আইটেম সাজান — Edit items";
    case "delete":
      return "ফ্ল্যাশ সেল মুছুন — Delete flash sale";
    default:
      return "";
  }
}

function emptyTitle(status: string, q: string): string {
  if (q) return "খোঁজে কোনো ফ্ল্যাশ সেল মেলেনি — No flash sales match the search";
  if (status) return "এই অবস্থায় কোনো ফ্ল্যাশ সেল নেই — No flash sales in this state";
  return "কোনো ফ্ল্যাশ সেল নেই — No flash sales yet";
}

function emptyBody(status: string, q: string): string {
  if (q) return "শিরোনামের অংশ দিয়ে খুঁজে দেখুন। (Search matches the sale title.)";
  if (status) return "ফিল্টার বদলে আবার দেখুন। (Change the filters to see more.)";
  return "প্রথম ফ্ল্যাশ সেল তৈরি করলেই হোম পেজে সেলের অংশ চালু হবে। (The home flash block starts with the first sale.)";
}

function SummaryStrip({
  summary,
  activeStatus,
  onPick,
}: {
  summary: AdminFlashSaleList["summary"];
  activeStatus: string;
  onPick: (status: string) => void;
}) {
  const chips: { status: string; label: string; count: number }[] = [
    { status: "", label: "সব সেল", count: summary.total },
    { status: "live", label: flashSaleStatusLabel("live"), count: summary.live },
    {
      status: "scheduled",
      label: flashSaleStatusLabel("scheduled"),
      count: summary.scheduled,
    },
    {
      status: "expired",
      label: flashSaleStatusLabel("expired"),
      count: summary.expired,
    },
    {
      status: "inactive",
      label: flashSaleStatusLabel("inactive"),
      count: summary.inactive,
    },
  ];
  return (
    <div className="pipeline-row">
      {chips.map((chip) => (
        <span key={chip.status} className="pipeline-chip">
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
        <Badge tone="muted">
          মোট আইটেম: {formatCount(summary.items_total)}টি — Items total
        </Badge>
      </span>
      <span className="pipeline-chip">
        <Badge tone="muted">
          সেল মূল্যে বিক্রি: {formatCount(summary.units_sold_total)}টি — Units
          sold at sale prices
        </Badge>
      </span>
      {summary.empty > 0 ? (
        <span className="pipeline-chip">
          <Badge tone="danger">
            আইটেমহীন সেল: {formatCount(summary.empty)}টি — Sales with no items
          </Badge>
        </span>
      ) : null}
      {summary.ending_within_24h > 0 ? (
        <span className="pipeline-chip">
          <Badge tone="muted">
            ২৪ ঘণ্টায় শেষ: {formatCount(summary.ending_within_24h)}টি · ৭ দিনে:{" "}
            {formatCount(summary.ending_within_7d)}টি
          </Badge>
        </span>
      ) : null}
    </div>
  );
}

/** The visibility badges for one item: what a buyer can
 * actually reach, and why not when they can't. */
function VisibilityBadges({
  publiclyVisible,
  productStatus,
  storeStatus,
  adminHiddenAt,
}: {
  publiclyVisible: boolean;
  productStatus: string | null;
  storeStatus: string | null;
  adminHiddenAt: string | null;
}) {
  return (
    <>
      {publiclyVisible ? (
        <Badge tone="brand">দৃশ্যমান — Publicly visible</Badge>
      ) : (
        <Badge tone="danger">লুকানো — Not publicly visible</Badge>
      )}{" "}
      {productStatus !== null && productStatus !== "active" ? (
        <Badge tone="muted">{productStatusLabel(productStatus)}</Badge>
      ) : null}{" "}
      {adminHiddenAt !== null ? (
        <Badge tone="danger">সরানো হয়েছে — Taken down</Badge>
      ) : null}{" "}
      {storeStatus === "suspended" ? (
        <Badge tone="danger">দোকান স্থগিত — Store suspended</Badge>
      ) : null}
    </>
  );
}

function SaleRow({
  sale,
  conflicted,
  expanded,
  detail,
  detailError,
  detailLoading,
  onToggleDetail,
  onRetryDetail,
  onEdit,
  onItems,
  onDelete,
}: {
  sale: AdminFlashSale;
  conflicted: boolean;
  expanded: boolean;
  detail: AdminFlashSaleDetail | null;
  detailError: boolean;
  detailLoading: boolean;
  onToggleDetail: () => void;
  onRetryDetail: () => void;
  onEdit: () => void;
  onItems: () => void;
  onDelete: () => void;
}) {
  return (
    <article className="card">
      <div className="admin-overview-head">
        <div>
          <h3>
            {sale.title}{" "}
            <Badge tone={statusTone(sale.status)}>
              {flashSaleStatusLabel(sale.status)}
            </Badge>
          </h3>
          <p className="admin-muted">
            {formatDhakaDateTime(sale.starts_at)} →{" "}
            {formatDhakaDateTime(sale.ends_at)} (ঢাকা সময়) ·{" "}
            {formatCount(sale.item_count)}টি আইটেম — items
          </p>
          {sale.status === "live" ? (
            <p className="admin-muted">
              এই সেলের দামই এখন কার্ট ও চেকআউটে কার্যকর। (This sale&apos;s
              prices are the prices cart and checkout charge right now.)
            </p>
          ) : null}
        </div>
        <div>
          <Button size="sm" onClick={onToggleDetail}>
            {expanded ? "লুকান — Hide" : "বিস্তারিত — Detail"}
          </Button>{" "}
          <Button size="sm" onClick={onItems}>
            আইটেম সাজান — Edit items
          </Button>{" "}
          <Button size="sm" onClick={onEdit}>
            সম্পাদনা — Edit
          </Button>{" "}
          <Link href={`/admin/home-preview?at=${encodeURIComponent(sale.starts_at)}`}>
            প্রিভিউ — Preview
          </Link>{" "}
          <Button size="sm" variant="danger" onClick={onDelete}>
            মুছুন — Delete
          </Button>
        </div>
      </div>
      {conflicted ? (
        <p role="alert" className="payout-warning">
          এই সেলটি আপডেটের সময় বদলে গিয়েছিল — সর্বশেষ অবস্থা লোড করা হয়েছে।
          (This sale changed while you edited it — the latest state has been
          reloaded.)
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
          {detail ? <SaleDetailView detail={detail} /> : null}
        </div>
      ) : null}
    </article>
  );
}

function SaleDetailView({ detail }: { detail: AdminFlashSaleDetail }) {
  return (
    <div>
      <p className="admin-muted">
        সেল মূল্যে মোট বিক্রি: {formatCount(detail.units_sold_total)}টি —
        Total units sold at sale prices · তৈরি:{" "}
        {formatDhakaDateTime(detail.created_at)}
      </p>
      {detail.items.length === 0 ? (
        <p className="admin-muted">
          এখনো কোনো আইটেম নেই — এই সেলটি শুধু একটি উইন্ডো, কোনো পণ্যের দাম
          বদলায় না। (No items yet — this sale is only a window; it changes no
          product&apos;s price.)
        </p>
      ) : (
        <table className="merch-table">
          <thead>
            <tr>
              <th>পণ্য — Product</th>
              <th>মূল্য — Base → Sale</th>
              <th>বিক্রি / ক্যাপ — Sold / cap</th>
              <th>দৃশ্যমানতা — Visibility</th>
            </tr>
          </thead>
          <tbody>
            {detail.items.map((item) => (
              <tr key={item.product_id}>
                <td>
                  {item.product_title}
                  <div className="admin-muted">
                    {item.store_name} ({item.store_slug})
                  </div>
                </td>
                <td>
                  {formatBdt(item.base_price_poisha)} →{" "}
                  {formatBdt(item.sale_price_poisha)}
                </td>
                <td>
                  {formatCount(item.sold_at_sale)}
                  {item.stock_cap !== null
                    ? ` / ${formatCount(item.stock_cap)} (বাকি ${formatCount(item.cap_remaining ?? 0)} — left)`
                    : " (ক্যাপ নেই — uncapped)"}
                  {item.stock_cap !== null && item.stock_cap > 0 ? (
                    <div
                      className="flash-progress"
                      role="progressbar"
                      aria-valuenow={item.sold_at_sale}
                      aria-valuemin={0}
                      aria-valuemax={item.stock_cap}
                    >
                      <div
                        className="flash-progress-bar"
                        style={{
                          width: `${Math.min(
                            100,
                            Math.round((item.sold_at_sale * 100) / item.stock_cap)
                          )}%`,
                        }}
                      />
                    </div>
                  ) : null}
                </td>
                <td>
                  <VisibilityBadges
                    publiclyVisible={item.publicly_visible}
                    productStatus={item.product_status}
                    storeStatus={item.store_status}
                    adminHiddenAt={item.admin_hidden_at}
                  />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {detail.audit_entries.length > 0 ? (
        <div>
          <h4>অডিট ইতিহাস — Audit history</h4>
          <ul>
            {detail.audit_entries.map((entry) => (
              <li key={entry.id}>
                <code>{entry.action}</code> ·{" "}
                {formatDhakaDateTime(entry.created_at)} ·{" "}
                {entry.admin_phone_masked}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  );
}

function SaleForm({
  editing,
  title,
  startsAt,
  endsAt,
  isActive,
  busy,
  onTitle,
  onStartsAt,
  onEndsAt,
  onIsActive,
  onSubmit,
}: {
  editing: AdminFlashSale | null;
  title: string;
  startsAt: string;
  endsAt: string;
  isActive: boolean;
  busy: boolean;
  onTitle: (value: string) => void;
  onStartsAt: (value: string) => void;
  onEndsAt: (value: string) => void;
  onIsActive: (value: boolean) => void;
  onSubmit: () => void;
}) {
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        onSubmit();
      }}
    >
      {editing?.status === "live" ? (
        <p role="alert" className="payout-warning">
          এই সেলটি এখন লাইভ। পরিবর্তন সংরক্ষণ করলেই কার্যকর হবে: শেষের সময়
          এগিয়ে আনলে সেল এখনই শেষ হয়ে যাবে, বন্ধ করলে সব পণ্য স্বাভাবিক
          মূল্যে ফিরে যাবে এবং প্রতিটি বিক্রেতা জানতে পারবেন। ইতিমধ্যে দেওয়া
          অর্ডার স্ন্যাপশট মূল্যেই থাকবে। (This sale is live. Saving applies
          at once: moving the end earlier ends the sale now; switching it off
          returns every product to its base price and tells every seller.
          Orders already placed keep their snapshot prices.)
        </p>
      ) : null}
      <label>
        শিরোনাম (আবশ্যক) — Title (required)
        <input
          value={title}
          onChange={(e) => onTitle(e.target.value)}
          required
          maxLength={120}
        />
      </label>
      <label>
        শুরু (ঢাকা সময়) — Starts (Dhaka time)
        <input
          type="datetime-local"
          value={startsAt}
          onChange={(e) => onStartsAt(e.target.value)}
          required
        />
      </label>
      <label>
        শেষ (ঢাকা সময়) — Ends (Dhaka time)
        <input
          type="datetime-local"
          value={endsAt}
          onChange={(e) => onEndsAt(e.target.value)}
          required
        />
      </label>
      <label>
        <input
          type="checkbox"
          checked={isActive}
          onChange={(e) => onIsActive(e.target.checked)}
        />{" "}
        সক্রিয় — Active (বন্ধ থাকলে উইন্ডো যাই হোক সেল চলবে না — off means
        the sale never runs, whatever the window says)
      </label>
      <p>
        <Button type="submit" variant="primary" disabled={busy}>
          {editing ? "সংরক্ষণ করুন — Save" : "তৈরি করুন — Create"}
        </Button>
      </p>
    </form>
  );
}

function ItemsEditor({
  sale,
  rows,
  loading,
  busy,
  pickerQuery,
  pickerResults,
  rowIds,
  onPickerQuery,
  onUpdateRow,
  onRemoveRow,
  onAddProduct,
  onSave,
}: {
  sale: AdminFlashSale;
  rows: EditorRow[];
  loading: boolean;
  busy: boolean;
  pickerQuery: string;
  pickerResults: AdminProduct[];
  rowIds: ReadonlySet<string>;
  onPickerQuery: (value: string) => void;
  onUpdateRow: (productId: string, patch: Partial<EditorRow>) => void;
  onRemoveRow: (productId: string) => void;
  onAddProduct: (product: AdminProduct) => void;
  onSave: () => void;
}) {
  return (
    <div>
      <p className="admin-muted">
        “{sale.title}” — সেল মূল্য অবশ্যই বর্তমান মূল্যের চেয়ে কম হতে হবে।
        স্টক ক্যাপ খালি রাখলে সীমাহীন। (A sale price must be below the
        current base price. An empty stock cap means uncapped.)
      </p>
      {sale.status === "live" ? (
        <p role="alert" className="payout-warning">
          এই সেলটি এখন লাইভ — সংরক্ষণ করলেই নতুন শর্ত কার্যকর হবে: বিক্রি
          না-হওয়া ইউনিট সঙ্গে সঙ্গে নতুন দামে বিক্রি হবে, সরানো পণ্য
          স্বাভাবিক মূল্যে ফিরে যাবে, আর প্রতিটি বিক্রেতা নিজের পণ্যের বদল
          জানতে পারবেন। দাম বদলালে সেই পণ্যের ক্যাপ-হিসাব নতুন দাম থেকে আবার
          শুরু হয় — পুরনো দামে বিক্রি হওয়া ইউনিট নতুন দামে গোনা হয় না;
          আগের হিসাব অডিট লগে থেকে যায়। ক্যাপ ইতিমধ্যে বিক্রি হওয়া পরিমাণের
          নিচে নামানো যাবে না। (This sale is live — saving applies the new
          terms at once: unsold units reprice immediately, removed products
          return to base price, and every seller is told about their own
          product&apos;s change. Repricing restarts the item&apos;s cap count
          at the new price — units sold at the old price do not count at the
          new one; the old count stays in the audit log. A cap cannot be set
          below the units already sold at the price being set.)
        </p>
      ) : null}
      {loading ? <p>লোড হচ্ছে…</p> : null}
      {rows.length === 0 && !loading ? (
        <EmptyState title="এখনো কোনো আইটেম নেই — No items yet" />
      ) : null}
      {rows.length > 0 ? (
        <table className="merch-table">
          <thead>
            <tr>
              <th>পণ্য — Product</th>
              <th>বর্তমান মূল্য — Base</th>
              <th>সেল মূল্য (৳) — Sale price</th>
              <th>স্টক ক্যাপ — Cap</th>
              <th>বিক্রি — Sold</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.productId}>
                <td>
                  {row.productTitle}{" "}
                  <VisibilityBadges
                    publiclyVisible={row.publiclyVisible}
                    productStatus={row.productStatus}
                    storeStatus={row.storeStatus}
                    adminHiddenAt={row.adminHiddenAt}
                  />
                </td>
                <td>{formatBdt(row.basePricePoisha)}</td>
                <td>
                  <input
                    inputMode="decimal"
                    value={row.salePriceTaka}
                    onChange={(e) =>
                      onUpdateRow(row.productId, {
                        salePriceTaka: e.target.value,
                      })
                    }
                    aria-label={`সেল মূল্য — Sale price for ${row.productTitle}`}
                  />
                </td>
                <td>
                  <input
                    inputMode="numeric"
                    value={row.stockCap}
                    onChange={(e) =>
                      onUpdateRow(row.productId, { stockCap: e.target.value })
                    }
                    placeholder="∞"
                    aria-label={`স্টক ক্যাপ — Stock cap for ${row.productId}`}
                  />
                </td>
                <td>
                  {formatCount(row.soldAtSale)}
                  {row.capRemaining !== null
                    ? ` (বাকি ${formatCount(row.capRemaining)} — left)`
                    : ""}
                </td>
                <td>
                  <Button
                    size="sm"
                    variant="danger"
                    onClick={() => onRemoveRow(row.productId)}
                  >
                    সরান — Remove
                  </Button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : null}
      <p>
        <Button variant="primary" disabled={busy} onClick={onSave}>
          আইটেম সংরক্ষণ — Save items
        </Button>
      </p>
      <label>
        পণ্য খুঁজুন — Search products to add
        <input
          value={pickerQuery}
          onChange={(e) => onPickerQuery(e.target.value)}
          placeholder="শাড়ি, phone, …"
        />
      </label>
      {pickerResults.length > 0 ? (
        <ul className="merch-member-list">
          {pickerResults.map((product) => (
            <li key={product.id} className="merch-member">
              <span>
                {product.title} — {formatBdt(product.price_poisha)} (
                {product.store_slug}){" "}
                <VisibilityBadges
                  publiclyVisible={
                    product.status === "active" &&
                    product.store_status === "active" &&
                    product.admin_hidden_at === null
                  }
                  productStatus={product.status}
                  storeStatus={product.store_status}
                  adminHiddenAt={product.admin_hidden_at}
                />
              </span>
              <Button
                size="sm"
                disabled={rowIds.has(product.id)}
                onClick={() => onAddProduct(product)}
              >
                {rowIds.has(product.id)
                  ? "যোগ হয়েছে — Added"
                  : "যোগ করুন — Add"}
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
