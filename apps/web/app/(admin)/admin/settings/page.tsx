"use client";

import { useCallback, useEffect, useMemo, useState } from "react";
import AdminShell from "@/components/AdminShell";
import { Button, EmptyState, Skeleton } from "@/components/ui";
import {
  getAdminSettings,
  updateAdminSettings,
  type AdminSettings,
  type AdminSettingsSources,
} from "@/lib/api";
import { formatBdt, parseTakaToPoisha } from "@/lib/format";
import { useAuth } from "@/hooks/useAuth";

/**
 * Admin settings (rebuilt by the admin settings remake).
 *
 * Every value on this page is EFFECTIVE — what checkout,
 * payout creation, the worker and the storefront actually
 * use right now — and every field is badged with its
 * source: an admin-set stored override, or the platform
 * default (startup value / built-in constant). All 24
 * tunable keys are editable here, including the ten that
 * used to be SQL-only (fulfillment SLA pair, the seven
 * shipment aged thresholds, gift-card default validity).
 *
 * Units are unmistakable: percents are entered as percent
 * with the basis-point equivalent shown, money is entered
 * in taka with the poisha equivalent shown — the API
 * speaks bps and poisha, the form translates both ways.
 *
 * The page sends ONLY the fields that actually changed.
 * The API refuses a patch that changes nothing (409),
 * validates every field by the same domain rule its
 * reader enforces, and audits each real change with its
 * old and new values. Changes are prospective: orders,
 * payouts, promotions and subscriptions already placed
 * keep the snapshots they were created with.
 */
export default function AdminSettingsPage() {
  return (
    <AdminShell>
      <Settings />
    </AdminShell>
  );
}

type Patch = Parameters<typeof updateAdminSettings>[1];

interface FieldSpec {
  id: string;
  section: string;
  label: string;
  unit: string;
  kind: "pct" | "taka" | "int";
  /** Bounds in API units (bps / poisha / raw count). */
  min: number;
  max: number;
  help: string;
  sourceKey: keyof AdminSettingsSources;
  current: (s: AdminSettings) => number;
  apply: (patch: Patch, value: number) => void;
}

const SECTION_MONEY = "টাকা ও পে-আউট — Money & payouts";
const SECTION_PLANS = "প্ল্যান, সাবস্ক্রিপশন ও প্রমোশন — Plans & promotions";
const SECTION_MEDIA = "মিডিয়া — Media";
const SECTION_DELIVERY = "ডেলিভারি অনুমান — Delivery estimates";
const SECTION_OPS = "ফুলফিলমেন্ট ও শিপমেন্ট — Fulfillment & shipment ageing";
const SECTION_GIFTS = "গিফট কার্ড — Gift cards";

const FIELDS: FieldSpec[] = [
  {
    id: "commission",
    section: SECTION_MONEY,
    label: "কমিশন — Commission",
    unit: "%",
    kind: "pct",
    min: 0,
    max: 3000,
    help: "নতুন অর্ডারে প্রযোজ্য; পুরনো অর্ডারের স্ন্যাপশট বদলায় না। ৮% হলো প্রস্তাবিত ডিফল্ট (মালিকের অনুমোদন বাকি)। Applies to new orders only — existing orders keep their commission snapshot. 8% is the proposed default.",
    sourceKey: "commission_bps",
    current: (s) => s.commission_bps,
    apply: (p, v) => {
      p.commission_bps = v;
    },
  },
  {
    id: "minPayout",
    section: SECTION_MONEY,
    label: "সর্বনিম্ন পে-আউট — Minimum payout",
    unit: "টাকা",
    kind: "taka",
    min: 0,
    max: 10_000_000,
    help: "নতুন পে-আউট অনুরোধে প্রযোজ্য; ইতিমধ্যে অনুরোধ করা পে-আউটে প্রভাব নেই। Applies to new payout requests only.",
    sourceKey: "min_payout_poisha",
    current: (s) => s.min_payout_poisha,
    apply: (p, v) => {
      p.min_payout_poisha = v;
    },
  },
  {
    id: "advancePct",
    section: SECTION_MONEY,
    label: "COD অগ্রিমের হার — COD advance percent",
    unit: "%",
    kind: "pct",
    min: 0,
    max: 10_000,
    help: "নতুন COD অর্ডারে প্রযোজ্য। Applies to new COD orders only.",
    sourceKey: "advance_percent_bps",
    current: (s) => s.advance_percent_bps,
    apply: (p, v) => {
      p.advance_percent_bps = v;
    },
  },
  {
    id: "advanceThreshold",
    section: SECTION_MONEY,
    label: "COD অগ্রিমের থ্রেশহোল্ড — COD advance threshold",
    unit: "টাকা",
    kind: "taka",
    min: 0,
    max: Number.MAX_SAFE_INTEGER,
    help: "এই পরিমাণ বা তার বেশি মূল্যের COD অর্ডারে অগ্রিম লাগে। ০ = থ্রেশহোল্ডভিত্তিক অগ্রিম বন্ধ; ঝুঁকিভিত্তিক অগ্রিম তবুও লাগতে পারে। COD orders at or above this total need an advance. 0 disables threshold-based advances; risk-forced advances still apply.",
    sourceKey: "advance_threshold_poisha",
    current: (s) => s.advance_threshold_poisha,
    apply: (p, v) => {
      p.advance_threshold_poisha = v;
    },
  },
  {
    id: "promotionPrice",
    section: SECTION_PLANS,
    label: "প্রমোশনের দাম (প্রতি দিন) — Promotion price per day",
    unit: "টাকা",
    kind: "taka",
    min: 100,
    max: 10_000_000,
    help: "নতুন প্রমোশন কেনায় প্রযোজ্য; কেনা প্রমোশনের খরচের স্ন্যাপশট বদলায় না। Applies to new promotion purchases only.",
    sourceKey: "promotion_price_per_day_poisha",
    current: (s) => s.promotion_price_per_day_poisha,
    apply: (p, v) => {
      p.promotion_price_per_day_poisha = v;
    },
  },
  {
    id: "subPro",
    section: SECTION_PLANS,
    label: "Pro প্ল্যানের দাম (প্রতি মেয়াদে) — Pro plan price",
    unit: "টাকা",
    kind: "taka",
    min: 100,
    max: 10_000_000,
    help: "নতুন সাবস্ক্রিপশন ও নবায়নে প্রযোজ্য — নবায়ন বর্তমান দামেই কাটে। Applies to new subscriptions and renewals; a renewal charges the price in force at renewal time.",
    sourceKey: "subscription_price_pro_poisha",
    current: (s) => s.subscription_price_pro_poisha,
    apply: (p, v) => {
      p.subscription_price_pro_poisha = v;
    },
  },
  {
    id: "subBusiness",
    section: SECTION_PLANS,
    label: "Business প্ল্যানের দাম (প্রতি মেয়াদে) — Business plan price",
    unit: "টাকা",
    kind: "taka",
    min: 100,
    max: 10_000_000,
    help: "নতুন সাবস্ক্রিপশন ও নবায়নে প্রযোজ্য — নবায়ন বর্তমান দামেই কাটে। Applies to new subscriptions and renewals; a renewal charges the price in force at renewal time.",
    sourceKey: "subscription_price_business_poisha",
    current: (s) => s.subscription_price_business_poisha,
    apply: (p, v) => {
      p.subscription_price_business_poisha = v;
    },
  },
  {
    id: "freeCap",
    section: SECTION_PLANS,
    label: "ফ্রি প্ল্যানের পণ্যের সীমা — Free-plan product cap",
    unit: "টি পণ্য",
    kind: "int",
    min: 0,
    max: 1_000_000,
    help: "নতুন পণ্য তৈরিতে প্রযোজ্য; ০ দিলে ফ্রি প্ল্যানে নতুন পণ্য বন্ধ। বিদ্যমান পণ্য কখনো সরানো হয় না। Enforced when a free-plan store creates a product; 0 freezes creation. Existing products are never removed.",
    sourceKey: "plan_free_product_cap",
    current: (s) => s.plan_free_product_cap,
    apply: (p, v) => {
      p.plan_free_product_cap = v;
    },
  },
  {
    id: "mediaMax",
    section: SECTION_MEDIA,
    label: "পণ্যপ্রতি সর্বোচ্চ ছবি — Max images per product",
    unit: "টি",
    kind: "int",
    min: 1,
    max: 50,
    help: "নতুন আপলোড ও URL-সংযুক্তিতে প্রযোজ্য (একক ও বাল্ক দুটোতেই); বিদ্যমান ছবি কখনো সরানো হয় না। Applies to new uploads and attaches, single and bulk; existing images are never removed.",
    sourceKey: "media_max_images_per_product",
    current: (s) => s.media_max_images_per_product,
    apply: (p, v) => {
      p.media_max_images_per_product = v;
    },
  },
  {
    id: "mediaQuota",
    section: SECTION_MEDIA,
    label: "স্টোরপ্রতি মিডিয়া কোটা — Media quota per store",
    unit: "MB",
    kind: "int",
    min: 10,
    max: 102_400,
    help: "নতুন আপলোডে প্রযোজ্য; কোটা কমালে বিদ্যমান ফাইল থাকে, শুধু নতুন আপলোড আটকায়। Applies to new uploads; lowering it never deletes files, it only blocks new uploads over the quota.",
    sourceKey: "media_store_quota_mb",
    current: (s) => s.media_store_quota_mb,
    apply: (p, v) => {
      p.media_store_quota_mb = v;
    },
  },
  {
    id: "confirmSla",
    section: SECTION_OPS,
    label: "নিশ্চিতকরণের SLA — Confirm SLA",
    unit: "ঘণ্টা",
    kind: "int",
    min: 1,
    max: 720,
    help: "অর্ডার পাওয়ার পর এই সময়ের মধ্যে নিশ্চিত না হলে ফুলফিলমেন্ট সারিতে দেরি হিসেবে দেখায়। Drives the overdue flags on the fulfillment queues.",
    sourceKey: "fulfillment_confirm_sla_hours",
    current: (s) => s.fulfillment_confirm_sla_hours,
    apply: (p, v) => {
      p.fulfillment_confirm_sla_hours = v;
    },
  },
  {
    id: "shipSla",
    section: SECTION_OPS,
    label: "শিপিংয়ের SLA — Ship SLA",
    unit: "ঘণ্টা",
    kind: "int",
    min: 1,
    max: 720,
    help: "নিশ্চিতকরণের পর এই সময়ের মধ্যে শিপ না হলে ফুলফিলমেন্ট সারিতে দেরি হিসেবে দেখায়। Drives the overdue flags on the fulfillment queues.",
    sourceKey: "fulfillment_ship_sla_hours",
    current: (s) => s.fulfillment_ship_sla_hours,
    apply: (p, v) => {
      p.fulfillment_ship_sla_hours = v;
    },
  },
  {
    id: "giftValidity",
    section: SECTION_GIFTS,
    label: "গিফট কার্ডের ডিফল্ট মেয়াদ — Default gift-card validity",
    unit: "দিন",
    kind: "int",
    min: 1,
    max: 3650,
    help: "ইস্যুকারী নিজে মেয়াদ না বাছলে নতুন কার্ডে এই মেয়াদ বসে; ইস্যু করা কার্ড বদলায় না। The expiry given to newly issued cards when the issuer picks none; issued cards never change.",
    sourceKey: "gift_card_default_validity_days",
    current: (s) => s.gift_card_default_validity_days,
    apply: (p, v) => {
      p.gift_card_default_validity_days = v;
    },
  },
];

/** The seven shipment aged thresholds share one shape. */
const AGED_FIELDS: FieldSpec[] = (
  [
    ["agedCreated", "তৈরি (created)", "shipment_aged_created_hours"],
    ["agedPickedUp", "তোলা হয়েছে (picked_up)", "shipment_aged_picked_up_hours"],
    ["agedInTransit", "পথে (in_transit)", "shipment_aged_in_transit_hours"],
    [
      "agedOutForDelivery",
      "ডেলিভারির পথে (out_for_delivery)",
      "shipment_aged_out_for_delivery_hours",
    ],
    [
      "agedPartial",
      "আংশিক ডেলিভারি (partial_delivered)",
      "shipment_aged_partial_delivered_hours",
    ],
    [
      "agedReturnTransit",
      "ফেরত পথে (return_in_transit)",
      "shipment_aged_return_in_transit_hours",
    ],
    ["agedUnknown", "অজানা (unknown)", "shipment_aged_unknown_hours"],
  ] as const
).map(([id, label, key]) => ({
  id,
  section: SECTION_OPS,
  label: `শিপমেন্ট এই অবস্থায় আটকে থাকার সীমা — ${label}`,
  unit: "ঘণ্টা",
  kind: "int" as const,
  min: 1,
  max: 720,
  help: "অ্যাডমিন শিপমেন্ট তালিকায় এই সময় পেরোলে পার্সেলটি aged হিসেবে চিহ্নিত হয়। শুধু পর্যবেক্ষণের সীমা — পার্সেল বা চার্জে প্রভাব নেই। The aged flag threshold on the admin shipments list; observational only.",
  sourceKey: key as keyof AdminSettingsSources,
  current: (s: AdminSettings) => s[key as keyof AdminSettings] as number,
  apply: (p: Patch, v: number) => {
    p[key] = v;
  },
}));

const ALL_FIELDS: FieldSpec[] = [...FIELDS, ...AGED_FIELDS];
const SECTIONS = [
  SECTION_MONEY,
  SECTION_PLANS,
  SECTION_MEDIA,
  SECTION_DELIVERY,
  SECTION_OPS,
  SECTION_GIFTS,
];

/** API units -> the string the form shows. */
function toDisplay(spec: FieldSpec, apiValue: number): string {
  if (spec.kind === "int") return String(apiValue);
  return String(apiValue / 100);
}

/** The form string -> API units, or null when unparseable. */
function toApi(spec: FieldSpec, raw: string): number | null {
  if (spec.kind === "taka") return parseTakaToPoisha(raw);
  const n = Number(raw);
  if (!Number.isFinite(n)) return null;
  if (spec.kind === "pct") return Math.round(n * 100);
  return Number.isInteger(n) ? n : null;
}

/** API units -> the human text used in hints and the changes panel. */
function formatApi(spec: FieldSpec, apiValue: number): string {
  if (spec.kind === "pct") return `${apiValue / 100}% (${apiValue} bps)`;
  if (spec.kind === "taka") return formatBdt(apiValue);
  return `${apiValue} ${spec.unit}`;
}

function formFromSettings(s: AdminSettings): Record<string, string> {
  const form: Record<string, string> = {};
  for (const spec of ALL_FIELDS) {
    form[spec.id] = toDisplay(spec, spec.current(s));
  }
  form.daysInsideMin = String(s.delivery_days_inside_dhaka[0]);
  form.daysInsideMax = String(s.delivery_days_inside_dhaka[1]);
  form.daysSuburbMin = String(s.delivery_days_dhaka_suburb[0]);
  form.daysSuburbMax = String(s.delivery_days_dhaka_suburb[1]);
  form.daysOutsideMin = String(s.delivery_days_outside_dhaka[0]);
  form.daysOutsideMax = String(s.delivery_days_outside_dhaka[1]);
  return form;
}

interface ChangeRow {
  label: string;
  from: string;
  to: string;
}

const ZONES = [
  {
    id: "inside",
    label: "ঢাকার ভিতরে — Inside Dhaka",
    minId: "daysInsideMin",
    maxId: "daysInsideMax",
    sourceKey: "delivery_days_inside_dhaka" as const,
    current: (s: AdminSettings) => s.delivery_days_inside_dhaka,
    apply: (p: Patch, v: [number, number]) => {
      p.delivery_days_inside_dhaka = v;
    },
  },
  {
    id: "suburb",
    label: "ঢাকার উপশহর — Dhaka suburb",
    minId: "daysSuburbMin",
    maxId: "daysSuburbMax",
    sourceKey: "delivery_days_dhaka_suburb" as const,
    current: (s: AdminSettings) => s.delivery_days_dhaka_suburb,
    apply: (p: Patch, v: [number, number]) => {
      p.delivery_days_dhaka_suburb = v;
    },
  },
  {
    id: "outside",
    label: "ঢাকার বাইরে — Outside Dhaka",
    minId: "daysOutsideMin",
    maxId: "daysOutsideMax",
    sourceKey: "delivery_days_outside_dhaka" as const,
    current: (s: AdminSettings) => s.delivery_days_outside_dhaka,
    apply: (p: Patch, v: [number, number]) => {
      p.delivery_days_outside_dhaka = v;
    },
  },
];

function SourceBadge({ source }: { source: string }) {
  return source === "stored" ? (
    <span className="badge">অ্যাডমিন-সেট — Admin-set</span>
  ) : (
    <span className="badge">ডিফল্ট — Default</span>
  );
}

function Settings() {
  const { token } = useAuth();
  const [settings, setSettings] = useState<AdminSettings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [form, setForm] = useState<Record<string, string>>({});
  const [kycGate, setKycGate] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    if (!token) return;
    setLoadError(null);
    try {
      const current = await getAdminSettings(token);
      setSettings(current);
      setForm(formFromSettings(current));
      setKycGate(current.kyc_payout_gate);
    } catch (err) {
      setLoadError(
        err instanceof Error ? err.message : "সেটিংস লোড করা যায়নি।"
      );
    }
  }, [token]);

  useEffect(() => {
    void load();
  }, [load]);

  const setField = (id: string, value: string) =>
    setForm((prev) => ({ ...prev, [id]: value }));

  /**
   * The diff the save would send: only fields whose parsed
   * value differs from the loaded settings, plus the first
   * validation error if any field is unparseable or out of
   * bounds. An empty input is an error, never a silent 0.
   */
  const { patch, changes, error } = useMemo(() => {
    const out: { patch: Patch; changes: ChangeRow[]; error: string | null } = {
      patch: {},
      changes: [],
      error: null,
    };
    if (!settings) return out;
    for (const spec of ALL_FIELDS) {
      const raw = (form[spec.id] ?? "").trim();
      if (raw === "") {
        out.error = `${spec.label}: মান খালি রাখা যাবে না।`;
        return out;
      }
      const value = toApi(spec, raw);
      if (value === null || value < spec.min || value > spec.max) {
        out.error =
          spec.max >= Number.MAX_SAFE_INTEGER
            ? `${spec.label}: সঠিক মান দিন (কমপক্ষে ${formatApi(spec, spec.min)})।`
            : `${spec.label}: সঠিক মান দিন (${formatApi(spec, spec.min)} – ${formatApi(spec, spec.max)})।`;
        return out;
      }
      const before = spec.current(settings);
      if (value !== before) {
        spec.apply(out.patch, value);
        out.changes.push({
          label: spec.label,
          from: formatApi(spec, before),
          to: formatApi(spec, value),
        });
      }
    }
    if (kycGate !== settings.kyc_payout_gate) {
      out.patch.kyc_payout_gate = kycGate;
      out.changes.push({
        label: "KYC পে-আউট গেট — KYC payout gate",
        from: settings.kyc_payout_gate ? "চালু — On" : "বন্ধ — Off",
        to: kycGate ? "চালু — On" : "বন্ধ — Off",
      });
    }
    for (const zone of ZONES) {
      const min = Number(form[zone.minId]);
      const max = Number(form[zone.maxId]);
      if (
        !Number.isInteger(min) ||
        !Number.isInteger(max) ||
        min < 0 ||
        max > 30 ||
        min > max
      ) {
        out.error = `${zone.label}: ডেলিভারির সময় ০–৩০ দিনের মধ্যে হতে হবে এবং শুরুর দিন শেষের দিনের পরে হতে পারবে না।`;
        return out;
      }
      const before = zone.current(settings);
      if (min !== before[0] || max !== before[1]) {
        zone.apply(out.patch, [min, max]);
        out.changes.push({
          label: zone.label,
          from: `${before[0]}–${before[1]} দিন`,
          to: `${min}–${max} দিন`,
        });
      }
    }
    return out;
  }, [settings, form, kycGate]);

  async function onSave(e: React.FormEvent) {
    e.preventDefault();
    if (!token || !settings || error || changes.length === 0) return;
    setBusy(true);
    setMessage(null);
    try {
      const updated = await updateAdminSettings(token, patch);
      setSettings(updated);
      setForm(formFromSettings(updated));
      setKycGate(updated.kyc_payout_gate);
      setMessage(
        "সেটিংস সংরক্ষিত হয়েছে — পরিবর্তনগুলো এখন থেকে কার্যকর (প্রতিটি ফিল্ডের নোট অনুযায়ী নতুন লেনদেনে)। Saved — the changes are in force from now on, for new transactions as each field's note says."
      );
    } catch (err) {
      setMessage(
        err instanceof Error ? err.message : "সেটিংস সংরক্ষণ হয়নি।"
      );
    } finally {
      setBusy(false);
    }
  }

  if (!settings) {
    if (loadError) {
      return (
        <>
          <h2>সেটিংস — Settings</h2>
          <EmptyState
            title="সেটিংস লোড করা যায়নি — Settings could not be loaded"
            action={
              <Button onClick={() => void load()}>
                আবার চেষ্টা করুন — Retry
              </Button>
            }
          >
            <p>{loadError}</p>
            <p>
              লোড না হলে ফর্ম দেখানো হয় না — ভুল মান সংরক্ষণের ঝুঁকি
              এড়াতে। The form is never shown without the real values.
            </p>
          </EmptyState>
        </>
      );
    }
    return (
      <>
        <h2>সেটিংস — Settings</h2>
        <Skeleton height={28} />
        <Skeleton height={120} />
        <Skeleton height={120} />
        <Skeleton height={120} />
      </>
    );
  }

  return (
    <>
      <h2>সেটিংস — Settings</h2>
      <p>
        প্ল্যাটফর্ম: {settings.platform_name} (শুধু পঠনযোগ্য — read-only) ·
        প্রতিটি মানই কার্যকর মান; ব্যাজ দেখায় মানটি অ্যাডমিন-সেট নাকি
        ডিফল্ট। Every value is the effective value in force; the badge
        shows whether it is an admin-set override or the default.
      </p>
      <form onSubmit={onSave}>
        {SECTIONS.map((section) => (
          <div className="card" key={section}>
            <h3>{section}</h3>
            {section === SECTION_DELIVERY && (
              <>
                <p>
                  পণ্যের পেজে, কার্টে ও চেকআউটে ক্রেতাকে দেখানো সময়সীমা —
                  সবচেয়ে আগে ও সবচেয়ে দেরিতে পৌঁছানোর দিন। চার্জের নিয়ম
                  এতে বদলায় না। The promise shown on product, cart and
                  checkout pages; it never affects delivery charges.
                </p>
                {ZONES.map((zone) => (
                  <div key={zone.id}>
                    <p>
                      {zone.label}{" "}
                      <SourceBadge source={settings.sources[zone.sourceKey]} />
                    </p>
                    <label>
                      থেকে (earliest, দিন)
                      <input
                        type="number"
                        min={0}
                        max={30}
                        value={form[zone.minId] ?? ""}
                        onChange={(e) => setField(zone.minId, e.target.value)}
                        inputMode="numeric"
                      />
                    </label>
                    <label>
                      পর্যন্ত (latest, দিন)
                      <input
                        type="number"
                        min={0}
                        max={30}
                        value={form[zone.maxId] ?? ""}
                        onChange={(e) => setField(zone.maxId, e.target.value)}
                        inputMode="numeric"
                      />
                    </label>
                  </div>
                ))}
              </>
            )}
            {ALL_FIELDS.filter((f) => f.section === section).map((spec) => {
              const parsed = toApi(spec, (form[spec.id] ?? "").trim());
              return (
                <div key={spec.id}>
                  <label>
                    {spec.label} ({spec.unit}){" "}
                    <SourceBadge source={settings.sources[spec.sourceKey]} />
                    <input
                      type="number"
                      value={form[spec.id] ?? ""}
                      onChange={(e) => setField(spec.id, e.target.value)}
                      inputMode={spec.kind === "int" ? "numeric" : "decimal"}
                    />
                  </label>
                  {parsed !== null && (
                    <p>
                      ={" "}
                      {spec.kind === "taka"
                        ? `${parsed.toLocaleString("en-US")} পয়সা — poisha`
                        : formatApi(spec, parsed)}
                    </p>
                  )}
                  <p>{spec.help}</p>
                </div>
              );
            })}
            {section === SECTION_MONEY && (
              <div>
                <label>
                  <input
                    type="checkbox"
                    checked={kycGate}
                    onChange={(e) => setKycGate(e.target.checked)}
                  />{" "}
                  KYC পে-আউট গেট — KYC payout gate{" "}
                  <SourceBadge source={settings.sources.kyc_payout_gate} />
                </label>
                <p>
                  চালু থাকলে যাচাইহীন (basic স্তরের নিচে) স্টোর পে-আউট চাইতে
                  পারে না; অনুমোদনের সময়ও গেটটি যাচাই হয়। বিক্রেতা আগে
                  থেকে জানতে পারে না — প্রথম বার্তা আসে অনুরোধ আটকালে। While
                  on, a store below the basic verification tier cannot
                  request a payout, and approval re-checks the gate.
                </p>
              </div>
            )}
          </div>
        ))}
        {error && <p>{error}</p>}
        {changes.length > 0 && !error && (
          <div className="card">
            <h3>পরিবর্তনসমূহ — Changes to save</h3>
            <ul>
              {changes.map((row) => (
                <li key={row.label}>
                  {row.label}: {row.from} → {row.to}
                </li>
              ))}
            </ul>
            <p>
              সংরক্ষণ করলে এই পরিবর্তনগুলোই শুধু লেখা হবে এবং পুরনো → নতুন
              মানসহ অডিট লগে থাকবে। Only these changes are written, and
              the audit log records each with its old and new value.
            </p>
          </div>
        )}
        <Button
          type="submit"
          loading={busy}
          disabled={!settings || !!error || changes.length === 0}
        >
          {changes.length > 0
            ? `পরিবর্তন সংরক্ষণ করুন (${changes.length}) — Save changes`
            : "কোনো পরিবর্তন নেই — No changes"}
        </Button>
      </form>
      {message && <p>{message}</p>}
    </>
  );
}
