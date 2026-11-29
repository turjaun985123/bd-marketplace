"use client";

import { Suspense, useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useSearchParams } from "next/navigation";
import AdminShell from "@/components/AdminShell";
import { Badge, Button, EmptyState, Skeleton } from "@/components/ui";
import { useAuth } from "@/hooks/useAuth";
import { getAdminHomePreview, type HomeFeed, type Product } from "@/lib/api";
import {
  formatBdt,
  formatCount,
  formatDhakaDateTime,
  isoToLocalInput,
  localInputToIso,
} from "@/lib/format";

/**
 * Scheduled-merchandising preview (Wave 52; remade as admin
 * surface 24): the home feed as of a chosen instant, through
 * the API's home-preview endpoint — the SAME builder the
 * public feed uses, with the clock handed to it. An admin
 * schedules a banner window or a flash sale, picks the
 * minute it goes live here, and verifies the feed data for
 * that minute: which banners are visible, which sale is
 * live with which effective prices, which collections and
 * promotions appear.
 *
 * What this page is — and is not. It renders a structured
 * summary of the feed (counts, titles, windows, prices,
 * section by section, in the storefront's section order),
 * NOT the storefront itself: no images, carousel or product
 * cards. The windows (banners, the flash sale, the promoted
 * rail) resolve against the chosen instant; the catalogue
 * sections (taxonomy, tiles, collection membership, rails,
 * featured stores, sold counts, ratings) always show the
 * CURRENT catalogue — they have no as-of state to travel
 * to. The signed-in home page additionally carries
 * per-visitor strips below the feed (stores you follow,
 * For you, Recently viewed) that are not feed content and
 * are not previewed here.
 */
export default function AdminHomePreviewPage() {
  return (
    <AdminShell>
      <Suspense fallback={<p>লোড হচ্ছে…</p>}>
        <HomePreview />
      </Suspense>
    </AdminShell>
  );
}

/** The buyer card's name rule: Bangla title when present. */
function productName(product: Product): string {
  return product.title_bn ?? product.title;
}

interface PreviewRun {
  iso: string | undefined;
  label: string;
  /** True when the feed was previewed at a chosen instant
   * (not "now") — drives the sold-count caveat. */
  explicit: boolean;
}

function HomePreview() {
  const { token } = useAuth();
  const searchParams = useSearchParams();
  const [at, setAt] = useState("");
  const [feed, setFeed] = useState<HomeFeed | null>(null);
  const [coldError, setColdError] = useState(false);
  const [stale, setStale] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [lastRun, setLastRun] = useState<PreviewRun | null>(null);
  const [asOf, setAsOf] = useState<string | null>(null);
  const hasDataRef = useRef(false);

  const runPreview = useCallback(
    async (run: PreviewRun) => {
      if (!token) return;
      setBusy(true);
      try {
        const data = await getAdminHomePreview(token, run.iso);
        setFeed(data);
        setLastRun(run);
        setAsOf(new Date().toISOString());
        setColdError(false);
        setStale(false);
        hasDataRef.current = true;
      } catch {
        // Two-tier honesty (the remade pages' pattern): a
        // cold failure is a full error with retry; a failed
        // refresh keeps the last loaded feed and says so.
        if (hasDataRef.current) {
          setStale(true);
        } else {
          setColdError(true);
        }
      } finally {
        setBusy(false);
      }
    },
    [token]
  );

  const runNow = useCallback(() => {
    void runPreview({ iso: undefined, label: "এখন — now", explicit: false });
  }, [runPreview]);

  const retry = useCallback(() => {
    if (lastRun) {
      void runPreview(lastRun);
    } else {
      runNow();
    }
  }, [lastRun, runPreview, runNow]);

  // The page opens on the live feed: the baseline every
  // scheduled preview is compared against — UNLESS an
  // `?at=<iso>` deep link arrived (the admin banners and
  // flash-sales pages link here with a scheduled window's
  // start instant): then the picker is seeded with that
  // instant and the preview runs as of it, so the link lands
  // on the moment it promised.
  const seededRef = useRef(false);
  useEffect(() => {
    if (!token || seededRef.current) return;
    seededRef.current = true;
    const param = searchParams.get("at");
    const parsed = param ? Date.parse(param) : Number.NaN;
    if (param && !Number.isNaN(parsed)) {
      const iso = new Date(parsed).toISOString();
      setAt(isoToLocalInput(iso));
      void runPreview({
        iso,
        label: formatDhakaDateTime(iso),
        explicit: true,
      });
    } else {
      runNow();
    }
  }, [token, runPreview, runNow, searchParams]);

  function onSubmit(event: React.FormEvent) {
    event.preventDefault();
    const iso = localInputToIso(at);
    if (!iso) {
      setFormError("একটি সময় বেছে নিন। (Pick a date and time to preview.)");
      return;
    }
    setFormError(null);
    void runPreview({
      iso,
      label: formatDhakaDateTime(iso),
      explicit: true,
    });
  }

  return (
    <>
      <div className="admin-overview-head">
        <div>
          <h1>হোম প্রিভিউ — Home preview</h1>
          <p className="admin-muted">
            সর্বশেষ হালনাগাদ: {asOf ? formatDhakaDateTime(asOf) : "—"} (ঢাকা
            সময়)
          </p>
        </div>
        <div>
          <Button onClick={retry} loading={busy}>
            ↻ হালনাগাদ করুন — Refresh
          </Button>
        </div>
      </div>

      <p className="admin-muted">
        নির্দিষ্ট মুহূর্তে হোম ফিডে কী থাকবে — ব্যানার উইন্ডো, ফ্ল্যাশ সেল ও
        প্রমোশন যাচাই করার জন্য। ফিডটি পাবলিক হোমের একই বিল্ডার দিয়ে তৈরি;
        বেছে নেওয়া মুহূর্তটি প্রতিটি উইন্ডো নিয়মে &ldquo;এখন&rdquo;-এর
        জায়গায় বসে। এটি ফিডের একটি কাঠামোগত সারাংশ — আসল স্টোরফ্রন্ট
        রেন্ডারিং নয় (ছবি, ক্যারোসেল বা কার্ড দেখায় না)। ক্যাটালগ অংশগুলো
        (ট্যাক্সোনমি, টাইল, কালেকশনের পণ্য, রেইল, স্টোর, বিক্রির সংখ্যা)
        সবসময় বর্তমান ক্যাটালগ দেখায় — সেগুলোর কোনো অতীত/ভবিষ্যৎ অবস্থা
        নেই। সাইন-ইন করা ক্রেতার হোম পেজে ফিডের নিচে ব্যক্তিগত স্ট্রিপও থাকে
        (অনুসরণ করা স্টোর, For you, Recently viewed) — সেগুলো ফিডের অংশ নয়,
        এখানে প্রিভিউ হয় না। পাবলিক ফিড সর্বোচ্চ ৩০ সেকেন্ড ক্যাশে থাকে, তাই
        সম্পাদনার ঠিক পরে ক্রেতারা এই প্রিভিউর চেয়ে সামান্য পিছিয়ে থাকতে
        পারে। (What the home feed will contain at a chosen instant — for
        verifying banner windows, flash sales and promotions before they go
        live. The feed comes from the same builder as the public home; the
        chosen instant replaces &ldquo;now&rdquo; in every window rule. This
        is a structured summary of the feed, not the storefront rendering —
        no images, carousel or cards. Catalogue sections always show the
        current catalogue; they have no as-of state. The signed-in home page
        also carries per-visitor strips below the feed — not feed content,
        not previewed here. The public feed is cached for up to 30 seconds,
        so buyers may briefly lag this preview right after an edit.)
      </p>

      <form onSubmit={onSubmit} className="merch-form">
        <div className="merch-form-row">
          <label>
            মুহূর্ত — Preview at
            <input
              type="datetime-local"
              value={at}
              onChange={(e) => setAt(e.target.value)}
            />
          </label>
        </div>
        {formError && (
          <p role="alert" className="admin-error-text">
            {formError}
          </p>
        )}
        <p>
          <Button type="submit" variant="primary" loading={busy}>
            প্রিভিউ দেখুন — Preview
          </Button>{" "}
          <Button
            variant="ghost"
            onClick={() => {
              setAt(isoToLocalInput(new Date().toISOString()));
              setFormError(null);
              runNow();
            }}
          >
            এখনকার অবস্থা — As of now
          </Button>
        </p>
      </form>

      {stale && feed ? (
        <div className="payout-stale" role="alert">
          <span>
            হালনাগাদ করা যায়নি — নিচের তথ্য আগের লোডের। (Couldn&apos;t
            refresh — showing the last loaded data.)
          </span>{" "}
          <Button size="sm" onClick={retry}>
            আবার চেষ্টা করুন — Retry
          </Button>
        </div>
      ) : null}

      {coldError && !feed ? (
        <div className="admin-error">
          <p>প্রিভিউ লোড করা যায়নি — Couldn&apos;t load the preview.</p>
          <Button size="sm" onClick={retry}>
            আবার চেষ্টা করুন — Retry
          </Button>
        </div>
      ) : null}

      {!feed && !coldError ? (
        <div className="admin-skel" aria-hidden="true">
          {Array.from({ length: 4 }, (_, i) => (
            <Skeleton key={i} width="100%" height={72} />
          ))}
        </div>
      ) : null}

      {feed && (
        <section>
          <h2>প্রিভিউ: {lastRun?.label ?? "—"} — Preview</h2>

          <h3>
            ব্যানার — Banners ({formatCount(feed.banners.length)}) ·{" "}
            <Link href="/admin/banners">সম্পাদনা — Edit</Link>
          </h3>
          {feed.banners.length === 0 ? (
            <EmptyState title="এই মুহূর্তে কোনো ব্যানার দেখাবে না — No banner visible at this instant" />
          ) : (
            <ul>
              {feed.banners.map((banner) => (
                <li key={banner.id}>
                  <strong>{banner.title}</strong>
                  {banner.subtitle ? ` — ${banner.subtitle}` : ""}
                  {banner.image_url
                    ? " (ছবিসহ — with image)"
                    : " (শুধু লেখা — text only)"}
                  {banner.link_url ? ` → ${banner.link_url}` : ""}
                  <br />
                  <span className="admin-muted">
                    অবস্থান {formatCount(banner.position)} — position ·{" "}
                    {banner.starts_at
                      ? formatDhakaDateTime(banner.starts_at)
                      : "শুরু থেকে — from the start"}{" "}
                    →{" "}
                    {banner.ends_at
                      ? formatDhakaDateTime(banner.ends_at)
                      : "শেষ নেই — no end"}
                  </span>
                </li>
              ))}
            </ul>
          )}

          <h3>
            ক্যাটাগরি স্ট্রিপ — Category strip (
            {formatCount(feed.taxonomy.length)}) ·{" "}
            <Link href="/admin/categories">সম্পাদনা — Edit</Link>
          </h3>
          {feed.taxonomy.length === 0 ? (
            <EmptyState title="কোনো ক্যাটাগরি স্ট্রিপ নেই — No category strip" />
          ) : (
            <ul>
              {feed.taxonomy.map((node) => (
                <li key={node.id}>
                  <strong>{node.name_bn ?? node.name_en}</strong> (/
                  {node.slug}) · {formatCount(node.product_count)}টি পণ্য —
                  products
                </li>
              ))}
            </ul>
          )}

          <h3>
            ক্যাটাগরি টাইল — Category tiles (
            {formatCount(feed.categories.length)})
          </h3>
          {feed.categories.length === 0 ? (
            <EmptyState title="কোনো ক্যাটাগরি টাইল নেই — No category tiles" />
          ) : (
            <ul>
              {feed.categories.map((tile) => (
                <li key={tile.category}>
                  <strong>{tile.category}</strong> ·{" "}
                  {formatCount(tile.product_count)}টি পণ্য — products
                </li>
              ))}
            </ul>
          )}

          <h3>
            ফ্ল্যাশ সেল — Flash sale ·{" "}
            <Link href="/admin/flash-sales">সম্পাদনা — Edit</Link>
          </h3>
          {feed.flash_sale === null ? (
            <EmptyState title="এই মুহূর্তে কোনো সেল লাইভ নয় — No sale live at this instant" />
          ) : (
            <>
              <p>
                <strong>{feed.flash_sale.title}</strong>{" "}
                <Badge tone="flash">লাইভ — Live</Badge>{" "}
                {formatDhakaDateTime(feed.flash_sale.starts_at)} →{" "}
                {formatDhakaDateTime(feed.flash_sale.ends_at)} ·{" "}
                {formatCount(feed.flash_sale.items.length)}টি পণ্য — products
              </p>
              {feed.flash_sale.items.length === 0 ? (
                <p className="admin-muted">
                  কোনো দৃশ্যমান পণ্য নেই — ক্রেতারা এই সেকশনটি দেখবে না। (No
                  visible products — buyers see no sale section at all.)
                </p>
              ) : (
                <ul>
                  {feed.flash_sale.items.map((item) => (
                    <li key={item.id}>
                      {productName(item)}:{" "}
                      {item.flash_price_poisha !== null ? (
                        <>
                          {formatBdt(item.flash_price_poisha)}{" "}
                          <s>{formatBdt(item.price_poisha)}</s>
                        </>
                      ) : (
                        <>
                          ক্যাপ শেষ — সাধারণ দামে বিক্রি হবে{" "}
                          {formatBdt(item.price_poisha)} (cap reached — sells
                          at the regular price; the listed sale price{" "}
                          {formatBdt(item.sale_price_poisha)} no longer
                          applies)
                        </>
                      )}
                      {item.stock_cap !== null
                        ? ` · ক্যাপ ${formatCount(item.stock_cap)}, বিক্রি ${formatCount(item.sold_at_sale)} — cap ${formatCount(item.stock_cap)}, sold ${formatCount(item.sold_at_sale)}`
                        : ""}
                    </li>
                  ))}
                </ul>
              )}
              {lastRun?.explicit ? (
                <p className="admin-muted">
                  বিক্রির সংখ্যা আজ পর্যন্ত গণনা করা — ভবিষ্যৎ মুহূর্তের
                  প্রিভিউতে এটি প্রক্ষেপণ নয়। (Sold counts are sales so far
                  — under a future instant they are not a projection.)
                </p>
              ) : null}
            </>
          )}

          <h3>
            কালেকশন — Collections ({formatCount(feed.collections.length)}) ·{" "}
            <Link href="/admin/collections">সম্পাদনা — Edit</Link>
          </h3>
          {feed.collections.length === 0 ? (
            <EmptyState title="কোনো কালেকশন সেকশন নেই — No collection sections" />
          ) : (
            <ul>
              {feed.collections.map((collection) => (
                <li key={collection.id}>
                  <strong>{collection.title}</strong> (
                  <Link href={`/collections/${collection.slug}`}>
                    /{collection.slug}
                  </Link>
                  ) · {formatCount(collection.products.length)}টি পণ্য দেখাবে
                  — products shown
                  {collection.products.length === 0 ? (
                    <>
                      <br />
                      <span className="admin-muted">
                        কোনো দৃশ্যমান পণ্য নেই — ক্রেতারা এই রেইলটি দেখবে না।
                        (No visible products — buyers see no rail for this
                        collection.)
                      </span>
                    </>
                  ) : (
                    <ul>
                      {collection.products.map((product) => (
                        <li key={product.id}>{productName(product)}</li>
                      ))}
                    </ul>
                  )}
                </li>
              ))}
            </ul>
          )}

          <h3>
            রেইল — Rails ·{" "}
            <Link href="/admin/products">পণ্য — Products</Link>
          </h3>
          {(
            [
              ["নতুন এসেছে — New arrivals", feed.new_arrivals],
              ["সেরা বিক্রিত — Best sellers", feed.best_sellers],
              ["টপ রেটেড — Top rated", feed.top_rated],
              ["স্পন্সরড — Promoted", feed.promoted],
            ] as const
          ).map(([label, products]) => (
            <div key={label}>
              <h4>
                {label} ({formatCount(products.length)})
              </h4>
              {products.length === 0 ? (
                <p className="admin-muted">
                  খালি — ক্রেতারা এই রেইলটি দেখবে না। (Empty — buyers
                  don&apos;t see this rail.)
                </p>
              ) : (
                <ul>
                  {products.map((product) => (
                    <li key={product.id}>{productName(product)}</li>
                  ))}
                </ul>
              )}
            </div>
          ))}

          <h3>
            যাচাইকৃত স্টোর — Featured stores (
            {formatCount(feed.featured_stores.length)}) ·{" "}
            <Link href="/admin/stores">স্টোর — Stores</Link>
          </h3>
          {feed.featured_stores.length === 0 ? (
            <EmptyState title="কোনো যাচাইকৃত স্টোর নেই — No featured stores" />
          ) : (
            <ul>
              {feed.featured_stores.map((store) => (
                <li key={store.id}>
                  <strong>{store.name}</strong> (/{store.slug}) ·{" "}
                  {formatCount(store.product_count)}টি পণ্য — products ·{" "}
                  {store.verified_tier}
                </li>
              ))}
            </ul>
          )}
        </section>
      )}
    </>
  );
}
