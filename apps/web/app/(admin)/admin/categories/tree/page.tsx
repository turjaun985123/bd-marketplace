"use client";

import Link from "next/link";
import { useCallback, useEffect, useMemo, useState } from "react";
import AdminShell from "@/components/AdminShell";
import CategoryIcon from "@/components/CategoryIcon";
import { Badge, Button, Dialog, EmptyState } from "@/components/ui";
import { useAuth } from "@/hooks/useAuth";
import {
  ApiCallError,
  getAdminCategoryTree,
  reorderCategories,
  updateCategory,
  type CategoryTreeNode,
} from "@/lib/api";
import { formatCount } from "@/lib/format";

/**
 * The taxonomy TREE editor (Wave 56; rebuilt by the admin
 * categories remake): the companion to the flat admin list
 * at /admin/categories. Restructuring a tree is awkward in
 * a list, so this page renders the actual tree
 * (GET /v1/admin/categories/tree — inactive nodes included,
 * flagged) with the structural moves as buttons on every
 * node:
 *
 * - ↑ / ↓ swap the node's sort order with its sibling
 *   (the bulk reorder endpoint, one transaction);
 * - ← promotes the node one level (reparent to its
 *   grandparent, or to the root at depth 2);
 * - → demotes the node under its previous sibling (the
 *   only demotion that never surprises: the sibling
 *   directly above becomes the parent);
 * - সক্রিয়/বন্ধ toggles is_active — deactivation goes
 *   through a confirmation dialog, because it hides the
 *   node (and its landing page) publicly while its
 *   children surface as roots.
 *
 * Every move is a normal audited PATCH/reorder on the
 * server; the domain guards (cycle, depth cap) answer
 * with their bilingual errors, shown verbatim. After any
 * write the tree reloads from the server — the page keeps
 * no local copy of the structure to drift. A failed load
 * renders the error with a retry (the pre-remake page
 * returned the loading text before ever reaching its
 * error block, so a failure hung on "Loading…" forever).
 * A 409 reloads the tree before showing the error: the
 * structure moved under the admin.
 */
export default function AdminCategoryTreePage() {
  return (
    <AdminShell>
      <CategoryTreeEditor />
    </AdminShell>
  );
}

/** One row of the flattened, expand-aware tree render. */
interface TreeRow {
  node: CategoryTreeNode;
  siblings: CategoryTreeNode[];
  index: number;
}

interface TreeStats {
  total: number;
  active: number;
  inactive: number;
  featured: number;
  maxDepth: number;
}

function treeStats(tree: CategoryTreeNode[]): TreeStats {
  const stats: TreeStats = {
    total: 0,
    active: 0,
    inactive: 0,
    featured: 0,
    maxDepth: 0,
  };
  const walk = (nodes: CategoryTreeNode[]) => {
    for (const node of nodes) {
      stats.total += 1;
      if (node.is_active) stats.active += 1;
      else stats.inactive += 1;
      if (node.is_featured) stats.featured += 1;
      stats.maxDepth = Math.max(stats.maxDepth, node.depth);
      walk(node.children);
    }
  };
  walk(tree);
  return stats;
}

function CategoryTreeEditor() {
  const { token } = useAuth();
  const [tree, setTree] = useState<CategoryTreeNode[] | null>(null);
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [deactivateTarget, setDeactivateTarget] =
    useState<CategoryTreeNode | null>(null);

  const load = useCallback(async () => {
    if (!token) return;
    try {
      const body = await getAdminCategoryTree(token);
      setTree(body.tree);
      setError(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [token]);

  useEffect(() => {
    void load();
  }, [load]);

  /** Run one structural write, then reload the tree. */
  const act = useCallback(
    async (label: string, write: () => Promise<unknown>) => {
      if (busy) return;
      setBusy(true);
      setError(null);
      setNotice(null);
      try {
        await write();
        setNotice(`${label} — সম্পন্ন হয়েছে (done).`);
        await load();
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
        // A conflict means the tree moved under us; reload
        // so the admin decides again from fresh structure.
        if (err instanceof ApiCallError && err.status === 409) {
          await load();
        }
      } finally {
        setBusy(false);
      }
    },
    [busy, load]
  );

  const stats = useMemo(() => (tree ? treeStats(tree) : null), [tree]);

  if (!token) return <p>লগইন করা হয়নি — Not signed in.</p>;
  if (tree === null) {
    return error ? (
      <section>
        <h1>ক্যাটাগরি ট্রি — Category tree</h1>
        <p role="alert" className="form-error">
          {error}
        </p>
        <Button type="button" onClick={() => void load()}>
          আবার চেষ্টা — Retry
        </Button>
      </section>
    ) : (
      <p>লোড হচ্ছে… (Loading…)</p>
    );
  }

  const rows: TreeRow[] = [];
  const walk = (nodes: CategoryTreeNode[]) => {
    nodes.forEach((node, index) => {
      rows.push({ node, siblings: nodes, index });
      if (!collapsed.has(node.id)) walk(node.children);
    });
  };
  walk(tree);

  const toggleCollapsed = (id: string) =>
    setCollapsed((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const moveSibling = (row: TreeRow, direction: -1 | 1) => {
    const other = row.siblings[row.index + direction];
    if (!other) return;
    void act(`"${row.node.name_en}" সরানো`, () =>
      reorderCategories(token, [
        { id: row.node.id, sort_order: other.sort_order },
        { id: other.id, sort_order: row.node.sort_order },
      ])
    );
  };

  const promote = (row: TreeRow) => {
    const grandparent = grandparentId(tree, row.node);
    if (grandparent === undefined) {
      // The node is not in the loaded tree — it moved or
      // was deleted since the load. Never guess "root":
      // reload and let the admin decide again.
      setError(
        "গাছ বদলে গেছে — এই ক্যাটাগরি লোড করা গাছে নেই। পুনরায় লোড করা হলো। — The tree changed; this category is not in the loaded tree. Reloaded."
      );
      void load();
      return;
    }
    void act(`"${row.node.name_en}" উপরে তোলা`, () =>
      updateCategory(token, row.node.id, { parent_id: grandparent })
    );
  };

  const demote = (row: TreeRow) => {
    const newParent = row.siblings[row.index - 1];
    if (!newParent) return;
    void act(`"${row.node.name_en}" ভিতরে নেওয়া`, () =>
      updateCategory(token, row.node.id, { parent_id: newParent.id })
    );
  };

  const confirmDeactivate = () => {
    if (!deactivateTarget) return;
    const node = deactivateTarget;
    setDeactivateTarget(null);
    void act(`"${node.name_en}" অবস্থা বদল`, () =>
      updateCategory(token, node.id, { is_active: false })
    );
  };

  return (
    <section>
      <h1>ক্যাটাগরি ট্রি — Category tree</h1>
      <p>
        গাছের কাঠামো এখানে বদলান — Restructure the tree here; names,
        icons and the rest live on the{" "}
        <Link href="/admin/categories">তালিকা পেজে — list page</Link>.
        Moves are audited and the depth cap (3) applies.
      </p>
      {stats && (
        <div
          className="pipeline-row"
          aria-label="গাছের সারাংশ — Tree summary"
        >
          <span className="pipeline-chip">
            <Badge tone="brand">মোট {formatCount(stats.total)}</Badge>
          </span>
          <span className="pipeline-chip">
            <Badge>সক্রিয় {formatCount(stats.active)}</Badge>
          </span>
          <span className="pipeline-chip">
            <Badge>বন্ধ {formatCount(stats.inactive)}</Badge>
          </span>
          <span className="pipeline-chip">
            <Badge>ফিচার্ড {formatCount(stats.featured)}</Badge>
          </span>
          <span className="pipeline-chip">
            <Badge>গভীরতা {formatCount(stats.maxDepth)}/3</Badge>
          </span>
        </div>
      )}
      {error && (
        <p role="alert" className="form-error">
          {error}
        </p>
      )}
      {notice && <p>{notice}</p>}
      {rows.length === 0 ? (
        <EmptyState title="কোনো ক্যাটাগরি নেই — No categories">
          Seed বা import করা ক্যাটাগরি এখানে দেখা যাবে।
        </EmptyState>
      ) : (
        <ul className="admin-tree">
          {rows.map((row) => {
            const { node } = row;
            const hasChildren = node.children.length > 0;
            const isCollapsed = collapsed.has(node.id);
            return (
              <li
                key={node.id}
                className="admin-tree-row"
                style={{ marginLeft: `${(node.depth - 1) * 28}px` }}
              >
                {hasChildren ? (
                  <button
                    type="button"
                    className="admin-tree-toggle"
                    aria-expanded={!isCollapsed}
                    aria-label={isCollapsed ? "খুলুন — expand" : "বন্ধ করুন — collapse"}
                    onClick={() => toggleCollapsed(node.id)}
                  >
                    {isCollapsed ? "▸" : "▾"}
                  </button>
                ) : (
                  <span className="admin-tree-toggle-spacer" />
                )}
                <CategoryIcon iconKey={node.icon_key} />{" "}
                <strong>{node.name_bn ?? node.name_en}</strong>{" "}
                <span className="category-landing-en">{node.name_en}</span>{" "}
                <code>{node.slug}</code>{" "}
                <Badge tone={node.is_active ? "brand" : "muted"}>
                  {node.is_active ? "সক্রিয়" : "বন্ধ"}
                </Badge>{" "}
                {node.is_featured && <Badge tone="accent">ফিচার্ড</Badge>}{" "}
                <span className="store-category-path">
                  স্তর {node.depth} · {node.children.length}টি উপ-ক্যাটাগরি
                  · নিজের {node.own_product_count}টি পণ্য · উপ-সহ{" "}
                  {node.product_count}টি পণ্য — depth {node.depth},{" "}
                  {node.children.length} children, {node.own_product_count}{" "}
                  own products, {node.product_count} incl. sub-categories
                </span>{" "}
                <span className="admin-tree-actions">
                  <Button
                    size="sm"
                    disabled={busy || row.index === 0}
                    onClick={() => moveSibling(row, -1)}
                  >
                    ↑
                  </Button>{" "}
                  <Button
                    size="sm"
                    disabled={busy || row.index === row.siblings.length - 1}
                    onClick={() => moveSibling(row, 1)}
                  >
                    ↓
                  </Button>{" "}
                  <Button
                    size="sm"
                    disabled={busy || node.depth === 1}
                    onClick={() => promote(row)}
                  >
                    ← উপরে
                  </Button>{" "}
                  <Button
                    size="sm"
                    disabled={busy || row.index === 0 || node.depth >= 3}
                    onClick={() => demote(row)}
                  >
                    → ভিতরে
                  </Button>{" "}
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => {
                      if (node.is_active) {
                        setDeactivateTarget(node);
                      } else {
                        void act(`"${node.name_en}" অবস্থা বদল`, () =>
                          updateCategory(token, node.id, { is_active: true })
                        );
                      }
                    }}
                  >
                    {node.is_active ? "বন্ধ করুন" : "সক্রিয় করুন"}
                  </Button>
                </span>
              </li>
            );
          })}
        </ul>
      )}

      <Dialog
        open={deactivateTarget !== null}
        onClose={() => setDeactivateTarget(null)}
        title="ক্যাটাগরি বন্ধ করুন — Deactivate category"
        variant="danger"
        onConfirm={confirmDeactivate}
        confirmLabel="বন্ধ করুন — Deactivate"
        busy={busy}
      >
        {deactivateTarget && (
          <p>
            <strong>{deactivateTarget.name_en}</strong> (
            <code>{deactivateTarget.slug}</code>) বন্ধ করলে এটি পাবলিক
            গাছ, নেভিগেশন ও হোম থেকে সরে যাবে এবং এর ল্যান্ডিং পেজ 404
            দেবে। এর সক্রিয় উপ-ক্যাটাগরিগুলো মূল স্তরে উঠে আসবে।
            যুক্ত পণ্যের যোগসূত্র থেকে যাবে — কোনো পণ্য মুছবে না —
            তবে নতুন পণ্য এই ক্যাটাগরিতে দেওয়া যাবে না, যতক্ষণ না
            আবার সক্রিয় করা হয়। — Deactivating hides the node from
            the public tree, navigation and home, and its landing
            page 404s. Active children surface as roots. Linked
            products keep their link; new products cannot be filed
            here until it is reactivated.
          </p>
        )}
      </Dialog>
    </section>
  );
}

/**
 * The id of a node's grandparent within the loaded tree,
 * or null when the node is at depth 2 (promoting it makes
 * it a root) — depth 1 never promotes (the button is
 * disabled there). Returns `undefined` when the node is
 * NOT in the loaded tree at all: the pre-remake version
 * returned null for that case too, so promoting a node
 * from a stale tree silently reparented it to the root
 * instead of failing (admin categories remake).
 */
function grandparentId(
  tree: CategoryTreeNode[],
  target: CategoryTreeNode
): string | null | undefined {
  for (const root of tree) {
    if (root.id === target.id) return undefined;
    for (const child of root.children) {
      if (child.id === target.id) return null;
      for (const grandchild of child.children) {
        if (grandchild.id === target.id) return root.id;
      }
    }
  }
  return undefined;
}
