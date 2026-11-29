"use client";

import { useCallback, useEffect, useState } from "react";
import Link from "next/link";
import AdminShell from "@/components/AdminShell";
import DailyBars from "@/components/DailyBars";
import PriceTag from "@/components/PriceTag";
import { Badge, Button, EmptyState, Skeleton } from "@/components/ui";
import { getAdminAnalytics, type AdminAnalytics } from "@/lib/api";
import { formatBdt, formatCount } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

const DAY_OPTIONS = [7, 30, 90];

/** Sub-order status labels for the breakdown line. */
function statusLabel(status: string): string {
  switch (status) {
    case "placed":
      return "প্লেসড — Placed";
    case "confirmed":
      return "কনফার্মড — Confirmed";
    case "shipped":
      return "শিপড — Shipped";
    case "delivered":
      return "ডেলিভার্ড — Delivered";
    case "returned":
      return "রিটার্নড — Returned";
    case "cancelled":
      return "বাতিল — Cancelled";
    default:
      return status;
  }
}

/**
 * Platform analytics (Wave 27; remade as admin-remake
 * surface 19). Every figure's definition is printed on
 * the page, bilingually, next to the figure — the
 * pre-remake page defined two of them, and one of those
 * two (commission) had been false since Wave 60.
 *
 * The definitions that matter most:
 * - GMV is the platform-canonical formula — goods −
 *   coupon discount + delivery over NON-cancelled
 *   sub-orders — gross of gift-card and loyalty
 *   reductions; those two are printed beside it so the
 *   buyer's payable (GMV − gift card − loyalty) closes
 *   on the page. Returned slices stay in GMV (canon);
 *   their commission drops out.
 * - Commission is the stored `commission_poisha`
 *   snapshots summed over DELIVERED sub-orders — the
 *   Overview canon. (The old recompute, goods −
 *   discount − payout, overstated it by the gift-card
 *   redemption on every delivered gift-card slice.)
 * - Payouts are event flows: requests counted at
 *   creation, approvals / payments / rejections at
 *   their stage stamps — never a created cohort read
 *   through current status.
 * - Coupons follow the Coupons surface's canon:
 *   gross (written at checkout, never reversed),
 *   cancelled, returned, and net = gross − cancelled −
 *   returned.
 * - The window is the last N Asia/Dhaka days INCLUDING
 *   today (still partial), closed at both ends; the
 *   exact dates are stated above the figures. Figures
 *   are a creation cohort read at current status, so a
 *   past window's delivered/returned mix can restate
 *   when a status moves; money snapshots never change.
 * - Community stocks (total / muted follows, store
 *   collections) are CURRENT all-time figures and do
 *   not move with the window; only new follows does.
 */
export default function AdminAnalyticsPage() {
  return (
    <AdminShell>
      <Analytics />
    </AdminShell>
  );
}

function Analytics() {
  const { ready, token } = useAuth();
  const [days, setDays] = useState(30);
  const [analytics, setAnalytics] = useState<AdminAnalytics | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    if (!token) return;
    setError(null);
    setBusy(true);
    try {
      setAnalytics(await getAdminAnalytics(token, days));
    } catch (err) {
      setError(
        err instanceof Error ? err.message : "অ্যানালিটিক্স লোড করা যায়নি — Analytics failed to load."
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

  const totals = analytics?.totals;
  const payable = totals
    ? totals.gmv_poisha - totals.gift_card_discount_poisha - totals.loyalty_discount_poisha
    : 0;

  return (
    <>
      <h1>অ্যানালিটিক্স — Platform analytics</h1>

      <p>
        সময়কাল — Window:{" "}
        {DAY_OPTIONS.map((option) => (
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
            সঠিক সময়কাল — Exact window: {analytics.window_start} — {analytics.window_end} ·{" "}
            {analytics.days}টি Asia/Dhaka দিন, আজসহ (আজকের দিনটি এখনো চলমান, তাই আংশিক) —{" "}
            {analytics.days} Asia/Dhaka days including today (today is still in progress, so
            partial).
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

      {analytics && totals && (
        <>
          {totals.orders === 0 && (
            <EmptyState title="এই সময়ে কোনো অর্ডার তৈরি হয়নি — No orders were created in this window">
              <p>
                সব হিসাব শূন্য — এটি খালি সময়ের সত্যিকারের চিত্র, লোডের ব্যর্থতা নয়। — Every
                figure is zero: that is the true picture of a quiet window, not a loading failure.
              </p>
            </EmptyState>
          )}

          <div className="card">
            <p>
              GMV: <PriceTag amountPoisha={totals.gmv_poisha} />
              {" · "}কমিশন আয় — Commission earned:{" "}
              <PriceTag amountPoisha={totals.commission_poisha} />
            </p>
            <p>
              গিফট কার্ডে পরিশোধ — Paid by gift card:{" "}
              <PriceTag amountPoisha={totals.gift_card_discount_poisha} />
              {" · "}লয়াল্টি ছাড় — Loyalty discount:{" "}
              <PriceTag amountPoisha={totals.loyalty_discount_poisha} />
              {" · "}ক্রেতার প্রদেয় — Buyer payable: <PriceTag amountPoisha={payable} />
            </p>
            <p>
              <small>
                সংজ্ঞা — Definitions: GMV = বাতিল নয় এমন সাব-অর্ডারের (পণ্যমূল্য − কুপন ছাড় +
                ডেলিভারি চার্জ) — প্ল্যাটফর্মের canonical সংজ্ঞা (Overview-এর সঙ্গে একই)। কমিশন =
                শুধু ডেলিভারি হওয়া সাব-অর্ডারের সংরক্ষিত commission snapshot-এর যোগফল। গিফট কার্ড
                বিক্রেতার অর্থ ও লয়াল্টি প্ল্যাটফর্মের অর্থ বলে দুটোই GMV থেকে বাদ যায় না; ক্রেতার
                প্রদেয় = GMV − গিফট কার্ড − লয়াল্টি। রিটার্ন হওয়া সাব-অর্ডার GMV-তে থাকে, কিন্তু তার
                কমিশন থাকে না। — GMV = (goods − coupon discount + delivery) over non-cancelled
                sub-orders, the canonical formula (same as Overview). Commission = the stored
                commission snapshots over DELIVERED sub-orders only. Gift cards are the seller's
                money and loyalty is the platform's, so neither reduces GMV; buyer payable = GMV −
                gift card − loyalty. Returned sub-orders stay in GMV but earn no commission.
              </small>
            </p>
          </div>

          <div className="card">
            <p>
              অর্ডার — Orders created: <strong>{formatCount(totals.orders)}</strong>
              {" · "}সাব-অর্ডার — Sub-orders: <strong>{formatCount(totals.sub_orders)}</strong>
              {" · "}নতুন ব্যবহারকারী — New users: <strong>{formatCount(totals.new_users)}</strong>
              {" · "}নতুন স্টোর — New stores: <strong>{formatCount(totals.new_stores)}</strong>
            </p>
            {analytics.status_breakdown.length > 0 && (
              <p>
                সাব-অর্ডারের অবস্থা — Sub-orders by status:{" "}
                {analytics.status_breakdown
                  .map((row) => `${statusLabel(row.status)}: ${formatCount(row.count)}`)
                  .join(" · ")}
              </p>
            )}
            <p>
              <small>
                সংজ্ঞা — Definitions: অর্ডার = এই সময়ে তৈরি মূল অর্ডার, বাতিলসহ সব অবস্থায়;
                সাব-অর্ডার = বাতিলসহ সব বিক্রেতা-ভাগ (নিচের সেরা-স্টোর তালিকার সাব-অর্ডার বাতিল বাদে)।
                নতুন ব্যবহারকারী/স্টোর = এই সময়ে তৈরি row (মোট নিবন্ধন — পরে স্থগিত হওয়া স্টোরও
                গণনায় থাকে)। অবস্থা বর্তমান অবস্থা অনুযায়ী পড়া হয়। — Orders = parent orders
                created in the window in ANY state; sub-orders = all seller slices including
                cancelled (the top-stores table below excludes cancelled). New users/stores are
                gross registrations. Statuses are read as of now.
              </small>
            </p>
          </div>

          <div className="card">
            <p>
              পে-আউট অনুরোধ — Payout requests created:{" "}
              <strong>{formatCount(totals.payouts.requested_count)}</strong> টি —{" "}
              <PriceTag amountPoisha={totals.payouts.requested_poisha} />
              {" · "}অনুমোদিত — Approved: <PriceTag amountPoisha={totals.payouts.approved_poisha} />
              {" · "}পরিশোধিত — Paid: <PriceTag amountPoisha={totals.payouts.paid_poisha} />
              {" · "}প্রত্যাখ্যাত — Rejected:{" "}
              <PriceTag amountPoisha={totals.payouts.rejected_poisha} />
            </p>
            <p>
              বিক্রেতা চার্জ — Seller charges: <PriceTag amountPoisha={totals.charges_poisha} />{" "}
              (প্রমোশন — Promotions: <PriceTag amountPoisha={totals.promotion_charges_poisha} />
              {" · "}সাবস্ক্রিপশন — Subscriptions:{" "}
              <PriceTag amountPoisha={totals.subscription_charges_poisha} />)
            </p>
            <p>
              কুপন ছাড় — Coupon discount: মোট — Gross{" "}
              <PriceTag amountPoisha={totals.coupons.discount_poisha} /> (
              {formatCount(totals.coupons.redemptions)} বার — redemptions)
              {" · "}বাতিল অর্ডারে — On cancelled orders:{" "}
              <PriceTag amountPoisha={totals.coupons.cancelled_discount_poisha} /> (
              {formatCount(totals.coupons.cancelled_redemptions)} বার)
              {" · "}রিটার্নে — On returned slices:{" "}
              <PriceTag amountPoisha={totals.coupons.returned_discount_poisha} />
              {" · "}কার্যকর — Net effective:{" "}
              <PriceTag amountPoisha={totals.coupons.net_discount_poisha} />
            </p>
            <p>
              <small>
                সংজ্ঞা — Definitions: পে-আউট হলো ঘটনা-প্রবাহ — অনুরোধ গণনা হয় তৈরির সময়ে,
                অনুমোদন/পরিশোধ/প্রত্যাখ্যান গণনা হয় সেই ধাপের তারিখে (আগের সময়ে তৈরি অনুরোধ এই
                সময়ে পরিশোধিত হলে তা এখানে পরিশোধিত হিসেবেই আসে)। বিক্রেতা চার্জ = বিক্রেতাদের
                আয়ের ব্যালেন্স থেকে কাটা (প্রমোশন কেনা + সাবস্ক্রিপশন), ফেরত হয় না বলে মোট = কার্যকর।
                কুপন redemption লেখা হয় checkout-এ এবং কখনো মোছা হয় না, তাই "মোট" বাতিল/রিটার্নসহ;
                কার্যকর = মোট − বাতিল − রিটার্ন। — Payouts are event flows: requests count at
                creation; approvals, payments and rejections count when the stage happened (a
                request filed earlier and paid in this window counts here as paid). Seller charges
                are deductions from sellers' earnings balances (promotion purchases +
                subscriptions), never refunded, so gross = net. Coupon redemptions are written at
                checkout and never reversed, so gross includes cancelled/returned orders; net =
                gross − cancelled − returned.
              </small>
            </p>
          </div>

          <div className="card">
            <p>
              ফলো — Follows: বর্তমান মোট — Current total{" "}
              <strong>{formatCount(totals.community.total_follows)}</strong>
              {" · "}এই সময়ে নতুন — New in window{" "}
              <strong>{formatCount(totals.community.new_follows)}</strong>
              {" · "}নোটিফিকেশন বন্ধ (বর্তমান মোট) — Notices off (current total){" "}
              <strong>{formatCount(totals.community.muted_follows)}</strong>
              {" · "}স্টোর কালেকশন (বর্তমান মোট) — Store collections (current total){" "}
              <strong>{formatCount(totals.community.store_collections)}</strong>
            </p>
            <p>
              <small>
                সংজ্ঞা — Definitions: শুধু "এই সময়ে নতুন" সময়কাল-ভিত্তিক; বাকি তিনটি বর্তমান
                সর্বমোট অবস্থা (unfollow করলে row মুছে যায়), তাই সময়কাল বদলালে এগুলো বদলায় না। —
                Only "new in window" follows the window; the other three are current all-time
                stocks (an unfollow deletes its row), so they do not move when the window changes.
              </small>
            </p>
          </div>

          <h2>দৈনিক GMV — Daily GMV</h2>
          <DailyBars
            rows={analytics.daily.map((row) => ({
              date: row.date,
              value: row.gmv_poisha,
              title: `${row.date} — ${formatBdt(row.gmv_poisha)} · ${row.orders}টি অর্ডার (বাতিল বাদে)`,
            }))}
          />
          <table className="inventory-table">
            <thead>
              <tr>
                <th>তারিখ — Date</th>
                <th>অর্ডার (বাতিল বাদে) — Orders (excl. cancelled)</th>
                <th>GMV</th>
              </tr>
            </thead>
            <tbody>
              {analytics.daily.map((row) => (
                <tr key={row.date}>
                  <td>{row.date}</td>
                  <td>{formatCount(row.orders)}</td>
                  <td>
                    <PriceTag amountPoisha={row.gmv_poisha} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <p>
            <small>
              প্রতিটি সারি একটা ঢাকা-সময়ের দিন; খালি দিনও শূন্য হিসেবে থাকে। দৈনিক অর্ডার =
              অন্তত একটা বাতিল-নয় সাব-অর্ডার আছে এমন মূল অর্ডার — তাই দৈনিক যোগফল উপরের মোট অর্ডারের
              সমান নাও হতে পারে; পার্থক্যটাই পুরোপুরি বাতিল হওয়া অর্ডার। — Each row is one Dhaka
              day; quiet days appear as zeros. Daily orders = parent orders with at least one
              non-cancelled slice, so the daily sum can be less than the orders total above; the
              difference is exactly the fully-cancelled orders.
            </small>
          </p>

          <h2>সেরা স্টোর — Top stores</h2>
          {analytics.top_stores.length === 0 ? (
            <p>এই সময়ে কোনো বিক্রি হয়নি — No sales in this window.</p>
          ) : (
            <table className="inventory-table">
              <thead>
                <tr>
                  <th>#</th>
                  <th>স্টোর — Store</th>
                  <th>সাব-অর্ডার (বাতিল বাদে) — Sub-orders (excl. cancelled)</th>
                  <th>GMV</th>
                </tr>
              </thead>
              <tbody>
                {analytics.top_stores.map((store, index) => (
                  <tr key={store.store_id}>
                    <td>{index + 1}</td>
                    <td>
                      <Link href={`/admin/stores/${store.store_id}`}>
                        {store.name} ({store.slug})
                      </Link>{" "}
                      {store.status === "suspended" && (
                        <Badge tone="danger">স্থগিত — Suspended</Badge>
                      )}
                    </td>
                    <td>{formatCount(store.sub_orders)}</td>
                    <td>
                      <PriceTag amountPoisha={store.gmv_poisha} />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <p>
            <small>
              GMV অনুযায়ী সেরা ১০টি স্টোর। স্থগিত স্টোরের আগের বিক্রি ইতিহাস হিসেবে থাকে (ব্যাজ দিয়ে
              চিহ্নিত) — আর্থিক ইতিহাস মুছে ফেলা হয় না। — The top 10 stores by GMV. A suspended
              store's earlier sales remain as history (badged), never erased.
            </small>
          </p>

          <h2>কুরিয়ার অনুযায়ী — By courier</h2>
          {analytics.courier_breakdown.length === 0 ? (
            <p>
              এই সময়ে তৈরি অর্ডারের কোনো শিপমেন্ট নেই — No shipments for orders created in this
              window.
            </p>
          ) : (
            <table className="inventory-table">
              <thead>
                <tr>
                  <th>কুরিয়ার — Courier</th>
                  <th>শিপমেন্ট — Shipments</th>
                </tr>
              </thead>
              <tbody>
                {analytics.courier_breakdown.map((row) => (
                  <tr key={row.courier}>
                    <td>{row.courier}</td>
                    <td>{formatCount(row.count)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <p>
            <small>
              সংজ্ঞা — Definitions: এই সময়ে তৈরি বাতিল-নয় সাব-অর্ডারের শিপমেন্ট (বুকিংয়ের তারিখ
              নয়, অর্ডার তৈরির তারিখ অনুযায়ী); হাতে-বুকিং কাউন্টারের নামে গণনা হয়। Shipments
              পৃষ্ঠার সর্বমোট হিসাবের সঙ্গে এটি মিলবে না — সেটি আলাদা, সর্বকালের হিসাব। — Shipments
              of non-cancelled sub-orders CREATED in this window (keyed on order creation, not
              booking date); manual bookings count under their counter name. This will not match
              the Shipments page's rollup — that is a separate, all-time count.
            </small>
          </p>
        </>
      )}
    </>
  );
}
