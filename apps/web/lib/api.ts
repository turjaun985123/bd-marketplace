/**
 * The single typed client for the Rust API — every page and hook calls
 * these functions instead of hand-writing fetch calls. One operation =
 * one function, mirroring the API's one operation = one endpoint rule.
 * Money stays integer poisha, exactly as the API returns it.
 */

export interface User {
  id: string;
  phone: string;
  name: string | null;
  role: string;
  /** Wave 10: platform admin flag, on top of the role. */
  is_admin: boolean;
  created_at: string;
}

export interface Store {
  id: string;
  owner_user_id: string;
  slug: string;
  name: string;
  description: string | null;
  /** active | suspended (Wave 10 admin kill switch). */
  status: string;
  /** Linked Facebook Page id (Wave 12); null when no page is linked. */
  facebook_page_id: string | null;
  /** Linked Facebook Page display name (Wave 12). */
  facebook_page_name: string | null;
  /**
   * SIDRA mode (Wave 13): true = AI replies post directly into the
   * conversation; false = they wait as seller-approved suggestions.
   */
  sidra_auto_reply: boolean;
  /**
   * Storefront theme (Wave 18): one of the StoreTheme keys —
   * a layout variant of the shared storefront view, never markup.
   */
  theme_key: StoreTheme;
  /** Brand accent colour, `#RRGGBB` uppercase, or null (Wave 18). */
  brand_color: string | null;
  /** Hotlinked logo image URL, or null (Wave 18). */
  logo_url: string | null;
  /** Hotlinked banner image URL, or null (Wave 18). */
  banner_url: string | null;
  /** One-line announcement shown atop the storefront, or null. */
  announcement: string | null;
  /**
   * KYC verification tier (Wave 21): unverified | basic |
   * verified — granted by platform document review, never
   * seller-chosen. Drives the storefront trust badge.
   */
  verified_tier: VerificationTier;
  /**
   * The store's long "about" text (Wave 54); null when the
   * seller has written none — the storefront hides the
   * section rather than showing a placeholder.
   */
  about: string | null;
  /** The store's own return-policy text (Wave 54); null when unwritten. */
  return_policy: string | null;
  created_at: string;
}

/**
 * The PUBLIC store view (Wave 54): the store row plus the
 * live facts the storefront header is built from — the
 * follower count, whether the VIEWER follows the store,
 * and the store's trust aggregates (rating over all its
 * products' reviews, delivered units, active catalogue
 * size). Every number is a live aggregate on the API.
 */
export interface PublicStore extends Store {
  follower_count: number;
  is_following: boolean;
  rating_avg: number | null;
  rating_count: number;
  total_sold: number;
  product_count: number;
}

/** The three storefront layout variants (Wave 18). */
export type StoreTheme = "classic" | "minimal" | "bold";

/** Seller KYC tiers (Wave 21), lowest trust first. */
export type VerificationTier = "unverified" | "basic" | "verified";

export interface Product {
  id: string;
  store_id: string;
  store_slug: string;
  title: string;
  title_bn: string | null;
  description: string | null;
  /** Free-text category label (Wave 15); null when uncategorised. */
  category: string | null;
  /**
   * Taxonomy link (Wave 56): the managed category this
   * product is filed under, or null when its label matched
   * no node. When set, `category` carries the node's
   * English name (the API keeps the two in sync).
   */
  category_id: string | null;
  /**
   * Breadcrumb path of the taxonomy link (Wave 56),
   * root-first; empty when unlinked or on card rails that
   * never render a breadcrumb.
   */
  category_path: CategoryPathEntry[];
  price_poisha: number;
  compare_at_poisha: number | null;
  /**
   * Effective stock (Wave 33): the sum of the active
   * variants' stocks while the product has active variants,
   * otherwise the product's own stock.
   */
  stock: number;
  /** Whether the product has at least one active variant (Wave 33). */
  has_variants: boolean;
  /** Per-product low-stock warning level (Wave 23); null = platform default. */
  low_stock_threshold: number | null;
  /** in_stock | low | out_of_stock — computed by the API (Wave 23). */
  stock_status: string;
  status: string;
  /**
   * When the platform took this product down (admin products
   * remake); null while the product stands. Orthogonal to the
   * seller's `status`: restore clears it and returns the
   * product to exactly its seller-chosen state. Only insider
   * and admin reads ever carry a non-null value — every public
   * surface filters taken-down products out entirely.
   */
  admin_hidden_at: string | null;
  /** The admin's takedown reason; null while the product stands. */
  admin_hidden_reason: string | null;
  /** Weight of one unit in grams (Wave 4 — drives delivery charges). */
  weight_grams: number;
  /** manual | facebook — where the product came from (Wave 12). */
  source: string;
  /** The origin's id for imports (the Facebook post id); null otherwise. */
  source_ref: string | null;
  /** Mean review rating, one decimal (Wave 8); null when unreviewed. */
  rating_avg: number | null;
  /** Number of reviews (Wave 8). */
  rating_count: number;
  /**
   * Inside a live sponsored-promotion window right now
   * (Wave 26). Sponsored products sort first in the default
   * listings and always render the স্পন্সরড badge — placement
   * is paid and labelled, never disguised.
   */
  is_promoted: boolean;
  /**
   * Primary image's gallery-size URL (Wave 51): the stored
   * derived WebP for uploads, the hotlink itself for external
   * images, null when the product has no image at all.
   */
  image_url: string | null;
  /** Second image's gallery URL (Wave 51 ext): cards swap to it on hover. */
  hover_image_url: string | null;
  /**
   * Units sold (Wave 52): order-item quantities over
   * DELIVERED sub-orders only — the API's one definition of
   * a completed sale. 0 for a product nobody has received.
   */
  sold_count: number;
  /**
   * The live flash sale price (Wave 52) when one resolves
   * for this product right now (sale live, product in it,
   * cap not exhausted) — the price the cart and checkout
   * will charge. Null when the product sells at base price.
   */
  flash_price_poisha: number | null;
  /** When the live flash sale ends (Wave 52); set with the price. */
  flash_ends_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface ProductList {
  items: Product[];
  total: number;
  page: number;
  limit: number;
}

/**
 * One purchasable variant of a product (Wave 33), as the
 * product detail shows it: active variants only, priced at
 * the FINAL price (base + delta), with its own stock.
 */
export interface ProductVariant {
  id: string;
  name: string;
  sku: string | null;
  /** Difference against the base price, in poisha (may be negative). */
  price_delta_poisha: number;
  /** Base price + delta — what one unit of this variant costs. */
  final_price_poisha: number;
  stock: number;
  /** Gallery URL of the image assigned to this variant (Wave 51). */
  image_url: string | null;
}

/**
 * One image in a product's public gallery (Wave 51). Stored
 * uploads carry the derived WebP sizes; external (hotlinked)
 * images repeat the external URL at every size.
 */
export interface GalleryImageView {
  id: string;
  url_card: string;
  url_gallery: string;
  url_zoom: string;
  alt_text: string | null;
  variant_id: string | null;
  is_primary: boolean;
}

/** The product detail shape (Wave 33): the product plus its variants. */
export interface ProductDetail extends Product {
  variants: ProductVariant[];
  /** The full ordered image gallery (Wave 51); empty when imageless. */
  images: GalleryImageView[];
}

/**
 * One product image in the SELLER's management view (Wave 51):
 * the gallery fields plus the source facts the uploader needs
 * (upload vs external, dimensions, stored bytes).
 */
export interface ProductImageView {
  id: string;
  product_id: string;
  variant_id: string | null;
  source: "upload" | "external";
  url_card: string;
  url_gallery: string;
  url_zoom: string;
  url_original: string;
  width: number | null;
  height: number | null;
  size_bytes: number | null;
  position: number;
  is_primary: boolean;
  alt_text: string | null;
  /** The uploaded file's original name, when known (Wave 51 ext). */
  original_filename: string | null;
  /** Quality warning codes (Wave 51 ext): low_resolution | extreme_aspect | very_large. */
  warnings: string[];
  created_at: string;
}

/** One row of the seller media library (Wave 51). */
export interface SellerMediaItem extends ProductImageView {
  product_title: string;
  store_id: string;
}

/** GET /v1/seller/media — the media library page (Wave 51). */
export interface SellerMediaPage {
  items: SellerMediaItem[];
  total: number;
  /** Uploaded bytes across the seller's stores (Wave 51 ext). */
  storage_bytes: number;
  /** The per-store media quota in bytes (Wave 51 ext). */
  storage_quota_bytes: number;
}

/** One image in the ADMIN media list (Wave 51 extension). */
export interface AdminMediaItem extends ProductImageView {
  product_title: string;
  store_id: string;
  store_slug: string;
  /** Owning store's display name (admin media remake). */
  store_name: string;
  /** Owning store's status: active | suspended (admin media remake). */
  store_status: string;
  /**
   * The stored object key for uploads, null for
   * external images. The uploader is NOT recorded
   * anywhere in the schema — the store is the only
   * provenance that exists (admin media remake).
   */
  storage_key: string | null;
  /** SHA-256 of the upload bytes, when known. */
  content_hash: string | null;
}

/**
 * The whole-library media summary (admin media
 * remake). The product-image scalars reuse the
 * Overview metrics definitions verbatim; the other
 * families are counted with the orphan reaper's own
 * URL-parse rule, so this page and the worker can
 * never disagree about what is referenced.
 */
export interface AdminMediaSummary {
  product_images_total: number;
  product_images_stored: number;
  product_images_external: number;
  product_images_primary: number;
  /** SUM(size_bytes) over product images — original upload bytes only. */
  original_upload_bytes: number;
  banner_images: number;
  review_photos: number;
  branding_images: number;
  post_covers: number;
  layout_images: number;
  /**
   * Objects in the store referenced by NOTHING the
   * reaper's census knows — null when the store
   * listing itself failed.
   */
  orphaned_objects: number | null;
}

/** GET /v1/admin/media — the canon list envelope (admin media remake). */
export interface AdminMediaList {
  items: AdminMediaItem[];
  total: number;
  page: number;
  limit: number;
  summary: AdminMediaSummary;
}

/** A product variant an image is pinned to (admin media remake). */
export interface AdminMediaVariantRef {
  id: string;
  name: string;
  sku: string | null;
  is_active: boolean;
}

/**
 * Where one image is used — computed by the same
 * service function that guards the delete, so the
 * detail page and the 409 can never disagree
 * (admin media remake).
 */
export interface AdminMediaReferences {
  product_id: string;
  product_title: string;
  product_status: string;
  product_taken_down: boolean;
  store_id: string;
  store_name: string;
  store_slug: string;
  store_status: string;
  variant: AdminMediaVariantRef | null;
  product_image_count: number;
  usages: string[];
}

/** GET /v1/admin/media/{id} — item + references + audit history. */
export interface AdminMediaDetail extends AdminMediaItem {
  references: AdminMediaReferences;
  audit_entries: AdminAuditEntry[];
}

/** One failed file of a bulk upload (Wave 51 extension). */
export interface BulkUploadFailure {
  filename: string;
  error: string;
}

/** The bulk upload's answer (Wave 51 extension). */
export interface BulkUploadResult {
  created: ProductImageView[];
  failed: BulkUploadFailure[];
}

/** One item of the batch image update (Wave 51). */
export interface ProductImageUpdate {
  id: string;
  position?: number;
  is_primary?: boolean;
  alt_text?: string | null;
  variant_id?: string | null;
}

/**
 * One variant in the seller's management view (Wave 33):
 * inactive variants included — managing them is the point.
 */
export interface SellerVariant {
  id: string;
  product_id: string;
  name: string;
  sku: string | null;
  price_delta_poisha: number;
  final_price_poisha: number;
  stock: number;
  /** Gallery URL of the image assigned to this variant (Wave 51). */
  image_url: string | null;
  is_active: boolean;
  sort: number;
  created_at: string;
  updated_at: string;
}

/** The variant adjust-stock answer: the variant + its audit row. */
export interface VariantAdjustStockResult {
  variant: SellerVariant;
  adjustment: StockAdjustment;
}

export interface RequestOtpResult {
  phone: string;
  /** Present only when the API runs in dev mode — for local testing. */
  dev_otp?: string;
}

export interface VerifyOtpResult {
  token: string;
  user: User;
}

export interface CreateProductInput {
  store_id: string;
  title: string;
  title_bn?: string;
  description?: string;
  /** Optional category label (Wave 15). */
  category?: string;
  /**
   * Optional taxonomy link (Wave 56): wins over the label
   * when present — the API validates it and syncs the
   * stored label to the node's English name.
   */
  category_id?: string;
  price_poisha: number;
  compare_at_poisha?: number;
  stock: number;
  status: string;
  /** Grams per unit; the API defaults to 1000 when omitted. */
  weight_grams?: number;
}

/** One cart line (flattened API shape: row fields + line_total_poisha). */
export interface CartItem {
  product_id: string;
  /** The variant this line buys (Wave 33); null for variant-less products. */
  variant_id: string | null;
  /** The variant's name (Wave 33); null for variant-less lines. */
  variant_name: string | null;
  store_id: string;
  store_slug: string;
  title: string;
  title_bn: string | null;
  /** The product's primary image URL (Wave 51); null when imageless. */
  image_url: string | null;
  /** The variant's FINAL price for variant lines (Wave 33). */
  unit_price_poisha: number;
  /**
   * The unit price WITHOUT a live flash sale (Wave 52):
   * base + variant delta. Equals `unit_price_poisha` when
   * no sale governs the line; the difference is the saving.
   */
  list_unit_price_poisha: number;
  quantity: number;
  stock: number;
  /** Weight of one unit in grams (Wave 4). */
  weight_grams: number;
  line_total_poisha: number;
  /**
   * Save-for-later flag (Wave 55): true on the lines in
   * `Cart.saved_items`, false on the active lines. A saved
   * line is not part of the goods total and never checks out.
   */
  saved: boolean;
}

export interface Cart {
  items: CartItem[];
  /** Lines parked on the save-for-later shelf (Wave 55). */
  saved_items: CartItem[];
  goods_total_poisha: number;
}

export interface OrderItem {
  id: string;
  sub_order_id: string;
  product_id: string;
  /** The variant bought (Wave 33); null for variant-less lines. */
  variant_id: string | null;
  /** The variant's name at checkout (Wave 33 snapshot). */
  variant_name: string | null;
  title_snapshot: string;
  unit_price_poisha: number;
  quantity: number;
  line_total_poisha: number;
  /** The product's current primary image URL (Wave 51 ext). */
  image_url: string | null;
}

/** The courier shipment on a sub-order (Wave 6). */
export interface ShipmentSummary {
  id: string;
  courier: string;
  consignment_id: string;
  /** Unified shipment status (created, picked_up, in_transit, …). */
  status: string;
  /**
   * Wave 19: for a manual shipment (`courier === "manual"`), the
   * courier's display name and the counter receipt number the
   * seller recorded (null until they do). Both null for API
   * couriers.
   */
  manual_courier_name: string | null;
  manual_tracking_id: string | null;
}

/** One courier booking (booking / refresh responses, Wave 6). */
export interface Shipment {
  id: string;
  sub_order_id: string;
  courier: string;
  consignment_id: string;
  tracking_code: string | null;
  status: string;
  /** Cash the courier collects on delivery, in poisha. */
  cod_amount_poisha: number;
  note: string | null;
  /** Wave 19: manual courier display name / receipt number. */
  manual_courier_name: string | null;
  manual_tracking_id: string | null;
  created_at: string;
  updated_at: string;
  /**
   * Admin shipments remake: when a courier poll was last
   * ATTEMPTED (advances, unchanged answers and failures
   * alike); null when no poll has been recorded — manual
   * shipments are never polled.
   */
  last_polled_at: string | null;
}

/** Availability of one courier (GET /v1/couriers, Wave 6). */
export interface CourierInfo {
  courier: string;
  available: boolean;
  /**
   * "live" | "dev" | "manual" | null — "dev" means the DEV
   * simulator; "manual" (Wave 19) marks a manual courier, whose
   * `courier` is the manual KEY (booking posts courier "manual"
   * plus this key as `manual_courier`).
   */
  mode: string | null;
  /** Machine-readable reason when unavailable, e.g. "not_configured". */
  reason: string | null;
  is_default: boolean;
  /** Human-facing name for manual couriers; null for API couriers. */
  display_name: string | null;
}

/**
 * One courier's delivery-charge estimate (GET /v1/couriers/estimate,
 * Wave 7). The price is the platform's local tariff estimate, never
 * a live courier quote, and it is null for an unavailable courier.
 */
export interface CourierEstimate {
  courier: string;
  available: boolean;
  /** "live" | "dev" | "manual" | null — "dev" means the DEV simulator. */
  mode: string | null;
  /** Machine-readable reason when unavailable, e.g. "not_configured". */
  reason: string | null;
  price_poisha: number | null;
  /**
   * Wave 19: explanation when there is no price to show — the
   * manual couriers carry one (booked at the counter, priced
   * there). Null for API couriers.
   */
  note: string | null;
}

/**
 * Estimates for one zone + weight, plus the smart-routing
 * recommendation (cheapest available courier; platform priority
 * breaks ties; null when no courier is available).
 */
export interface CourierEstimates {
  zone: string;
  weight_grams: number;
  estimates: CourierEstimate[];
  recommended: string | null;
}

/** Bangla label for a unified shipment status (display only). */
export function shipmentStatusLabel(status: string): string {
  switch (status) {
    case "created":
      return "তৈরি হয়েছে";
    case "picked_up":
      return "পিক হয়েছে";
    case "in_transit":
      return "পথে আছে";
    case "out_for_delivery":
      return "ডেলিভারির জন্য বেরিয়েছে";
    case "delivered":
      return "ডেলিভারি হয়েছে";
    case "partial_delivered":
      return "আংশিক ডেলিভারি হয়েছে";
    case "return_in_transit":
      return "ফেরত আসছে";
    case "returned":
      return "ফেরত হয়েছে";
    case "cancelled":
      return "বাতিল";
    default:
      return "অজানা";
  }
}

/**
 * One step of the tracking stepper (Wave 55), computed by
 * the API from the domain's one derivation — clients
 * render these verbatim.
 */
export interface TimelineStep {
  /** placed | confirmed | shipped | delivered | returned | cancelled */
  kind: string;
  /** done | current | upcoming | alert */
  state: "done" | "current" | "upcoming" | "alert";
}

/**
 * One event on an order timeline (Wave 55). `at` is null
 * when the platform records no timestamp for the moment
 * (a seller's confirm, a manual delivery flip) — the UI
 * shows the step without inventing a time.
 */
export interface TimelineEvent {
  /** placed | confirmed | shipment_booked | shipment_status |
   * delivered | returned | cancelled | return_requested |
   * return_decided | order_placed | payment_initiated |
   * payment_paid | advance_initiated | advance_paid */
  kind: string;
  at: string | null;
  /** Sub-state for kinds that carry one (courier status, return status). */
  status: string | null;
  /** Human detail (courier + consignment, raw courier text, method). */
  note: string | null;
}

export interface SubOrder {
  id: string;
  order_id: string;
  store_id: string;
  store_slug: string;
  status: string;
  goods_subtotal_poisha: number;
  /** Coupon discount allocated to this sub-order (Wave 14). */
  discount_poisha: number;
  /** Loyalty discount allocated to this sub-order (Wave 35). */
  loyalty_discount_poisha: number;
  /**
   * Gift-card redemption applied to this sub-order (Wave 60);
   * non-zero on at most one sub-order of an order.
   */
  gift_card_discount_poisha: number;
  delivery_charge_poisha: number;
  commission_poisha: number;
  seller_payout_poisha: number;
  created_at: string;
  items: OrderItem[];
  /** The sub-order's event timeline (Wave 55). */
  timeline: TimelineEvent[];
  /** The tracking stepper (Wave 55), API-computed. */
  steps: TimelineStep[];
  /** Courier shipment (Wave 6); null until the seller books one. */
  shipment: ShipmentSummary | null;
  /**
   * The buyer's return request status for this sub-order
   * (Wave 16: requested | approved | rejected | received);
   * null when no return was requested.
   */
  return_status: string | null;
}

/** The latest payment attempt on an order (Wave 5). */
export interface PaymentSummary {
  id: string;
  method: string;
  status: string;
  gateway_ref: string | null;
  /** Local DEV simulator path; present only for dev payments. */
  dev_redirect_url: string | null;
}

/** One payment attempt (webhook / retry / dev-simulate responses). */
export interface Payment {
  id: string;
  order_id: string;
  method: string;
  amount_poisha: number;
  status: string;
  gateway_ref: string | null;
  created_at: string;
  updated_at: string;
  paid_at: string | null;
}

/** Availability of one payment method (GET /v1/payments/methods). */
export interface PaymentMethodInfo {
  method: string;
  available: boolean;
  /** "cod" | "live" | "dev" | null — "dev" means the DEV simulator. */
  mode: string | null;
  /** Machine-readable reason when unavailable, e.g. "not_configured". */
  reason: string | null;
}

/** Bangla label for an order-level payment status (display only). */
export function paymentStatusLabel(paymentStatus: string): string {
  switch (paymentStatus) {
    case "paid":
      return "পরিশোধিত";
    case "pending":
      return "পেমেন্ট বাকি";
    case "failed":
      return "পেমেন্ট ব্যর্থ হয়েছে";
    case "refunded":
      return "ফেরত দেওয়া হয়েছে";
    case "advance_pending":
      return "অগ্রিম বাকি আছে";
    case "advance_paid":
      return "অগ্রিম পরিশোধিত (বাকি ডেলিভারিতে)";
    default:
      return "ডেলিভারিতে পেমেন্ট";
  }
}

/**
 * Bangla label for a SUB-ORDER fulfilment status (display
 * only). The wording is the shared order timeline's step
 * vocabulary (components/OrderTimeline STEP_LABELS) — the
 * one canonical set; seller surfaces keep their own short
 * forms, but new surfaces use this helper instead of
 * growing another local map.
 */
export function orderStatusLabel(status: string): string {
  switch (status) {
    case "placed":
      return "অর্ডার দেওয়া হয়েছে";
    case "confirmed":
      return "বিক্রেতা নিশ্চিত করেছেন";
    case "shipped":
      return "পাঠানো হয়েছে";
    case "delivered":
      return "ডেলিভারি হয়েছে";
    case "returned":
      return "ফেরত গেছে";
    case "cancelled":
      return "বাতিল হয়েছে";
    default:
      return status;
  }
}

export interface Order {
  id: string;
  buyer_user_id: string;
  status: string;
  payment_method: string;
  /**
   * pay_on_delivery | pending | paid | failed | refunded (Wave 5),
   * plus advance_pending | advance_paid for COD orders with an
   * advance (Wave 17).
   */
  payment_status: string;
  /**
   * Advance this COD order must collect before shipping (Wave 17);
   * 0 when none. Positive while payment_status is pay_on_delivery
   * means no gateway could collect it and the order proceeded
   * flagged — no money was taken.
   */
  advance_required_poisha: number;
  /** Advance actually collected online (Wave 17). */
  advance_paid_poisha: number;
  /** Latest payment attempt; null for COD orders. */
  payment: PaymentSummary | null;
  delivery_name: string;
  delivery_phone: string;
  delivery_address: string;
  delivery_zone: string;
  /**
   * The district the order ships to (Wave 55), when known —
   * from the saved address used or the district picked at
   * checkout; null for zone-only checkouts.
   */
  delivery_district: string | null;
  /** The buyer's note to the sellers (Wave 55); null when none. */
  order_note: string | null;
  goods_total_poisha: number;
  /** Coupon code applied at checkout (Wave 14); null when none. */
  coupon_code: string | null;
  /** Total coupon discount across the sub-orders (Wave 14). */
  discount_total_poisha: number;
  /** Loyalty points redeemed on this order (Wave 35); 0 when none. */
  loyalty_points_used: number;
  /**
   * The discount those points bought (Wave 35). The grand total
   * is already net of it; the platform funds it, so seller
   * payouts never see it.
   */
  loyalty_discount_poisha: number;
  /**
   * Gift-card redemption on this order (Wave 60). The grand
   * total is already net of it; the card was the seller's
   * own money, so the funded sub-order's payout nets it too.
   */
  gift_card_discount_poisha: number;
  /** The redeemed card's display tail (Wave 60); null when none. */
  gift_card_last4: string | null;
  delivery_total_poisha: number;
  grand_total_poisha: number;
  created_at: string;
  sub_orders: SubOrder[];
}

export interface OrderList {
  items: Order[];
  total: number;
  page: number;
  limit: number;
}

/** A sub-order as the seller sees it (with the delivery details). */
export interface SellerSubOrder {
  id: string;
  order_id: string;
  store_id: string;
  store_slug: string;
  status: string;
  goods_subtotal_poisha: number;
  /** Coupon discount allocated to this sub-order (Wave 14). */
  discount_poisha: number;
  /**
   * Gift-card redemption applied to this sub-order (Wave 60) —
   * seller-funded, so it explains a reduced payout below.
   */
  gift_card_discount_poisha: number;
  delivery_charge_poisha: number;
  commission_poisha: number;
  seller_payout_poisha: number;
  created_at: string;
  delivery_name: string;
  delivery_phone: string;
  delivery_address: string;
  delivery_zone: string;
  /** The parent order's buyer note (Wave 55); null when none. */
  order_note: string | null;
  /** The parent order's district (Wave 55); null for zone-only orders. */
  delivery_district: string | null;
  items: OrderItem[];
  /** The sub-order's event timeline (Wave 55). */
  timeline: TimelineEvent[];
  /** The tracking stepper (Wave 55), API-computed. */
  steps: TimelineStep[];
  /** Courier shipment (Wave 6); null until the seller books one. */
  shipment: ShipmentSummary | null;
  /**
   * The parent order's payment status (Wave 17) — advance_pending
   * means the parcel must not ship yet (booking enforces it).
   */
  order_payment_status: string;
  /** Advance the parent COD order must collect (Wave 17). */
  advance_required_poisha: number;
  /** Advance the parent order has collected (Wave 17). */
  advance_paid_poisha: number;
  /** The buyer's fraud-shield level: low | medium | high (Wave 17). */
  buyer_risk_level: string;
}

export interface SellerSubOrderList {
  items: SellerSubOrder[];
  total: number;
  page: number;
  limit: number;
}

/** Checkout payload. Wave 5: cod | bkash | nagad | sslcommerz | shurjopay. */
export interface PlaceOrderInput {
  delivery_name: string;
  delivery_phone: string;
  delivery_address: string;
  /** inside_dhaka | dhaka_suburb | outside_dhaka */
  delivery_zone: string;
  payment_method: string;
  /** Optional coupon code (Wave 14); checkout re-validates it. */
  coupon_code?: string;
  /**
   * Optional gift-card code (Wave 60). Checkout locks the
   * card, validates it against the cart (its store must be
   * in the order) and redeems it after the coupon, before
   * loyalty; an unusable card fails the checkout with a 400.
   */
  gift_card_code?: string;
  /**
   * The online method for a COD advance (Wave 17). Needed only
   * when checkout decides this order requires an advance; when
   * it does and no method was sent, checkout answers 400 and the
   * checkout page asks for one and retries.
   */
  advance_method?: string;
  /**
   * Loyalty points to redeem (Wave 35). The server clamps the
   * request to the redeemable maximum (balance, capped at half
   * the post-coupon goods) — the placed order reports the
   * points actually used.
   */
  loyalty_points?: number;
  /**
   * A saved address to deliver to (Wave 55). When sent, the
   * server takes the delivery fields + zone from THAT
   * address (it must be the buyer's own) and ignores the
   * delivery fields above.
   */
  address_id?: string;
  /**
   * The delivery district (Wave 55), manual path: when sent,
   * the zone derives from the district and `delivery_zone`
   * is not consulted. Ignored when `address_id` is sent.
   */
  delivery_district?: string;
  /** The buyer's note to the sellers (Wave 55), ≤ 500 chars. */
  order_note?: string;
}

/** One loyalty ledger movement (GET /v1/loyalty history, Wave 35). */
export interface LoyaltyEntry {
  /** Signed: positive for earn/refund, negative for redeem/clawback. */
  delta: number;
  /** earn | redeem | adjust */
  reason: string;
  ref_id: string | null;
  /** When an earned point stops being spendable; null on non-earn rows. */
  expires_at: string | null;
  created_at: string;
}

/** GET /v1/loyalty — the buyer's points balance, rules and history. */
export interface LoyaltyView {
  available_points: number;
  lifetime_earned: number;
  lifetime_redeemed: number;
  /** Net goods poisha that earn one point (100 taka = 10_000). */
  earn_poisha_per_point: number;
  /** Poisha one redeemed point buys (1 taka = 100). */
  point_value_poisha: number;
  /** Redemption cap, as a percent of post-coupon goods (50). */
  max_redeem_percent_of_goods: number;
  /** Days an earned point stays spendable (365). */
  expiry_days: number;
  history: LoyaltyEntry[];
}

/** GET /v1/loyalty — my loyalty points (Wave 35). */
export function getLoyalty(token: string): Promise<LoyaltyView> {
  return call("/v1/loyalty", { token });
}

// ---------------------------------------------------------------------
// Gift cards (Wave 60)
//
// Store-scoped bearer stored value. A card view NEVER
// carries the full code or its hash — only the display
// prefix and last4. The full code exists in exactly one
// response: the issue call that created the card.
// ---------------------------------------------------------------------

/** A gift card as clients see it (Wave 60), masked. */
export interface GiftCard {
  id: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  /** First 12 characters of the issued code — display only. */
  code_prefix: string;
  /** Last 4 characters of the issued code — the "••1234" tail. */
  last4: string;
  initial_amount_poisha: number;
  balance_poisha: number;
  /** Initial − balance: redemptions net of restores/adjusts. */
  redeemed_net_poisha: number;
  /** Derived at read: active | disabled | expired | depleted. */
  status: string;
  note: string | null;
  recipient_name: string | null;
  /** Null = never expires. */
  expires_at: string | null;
  disabled: boolean;
  created_at: string;
}

/** A freshly issued card WITH its full code (Wave 60) — shown once. */
export interface CreatedGiftCard extends GiftCard {
  code: string;
}

/** One ledger movement on a card (Wave 60). */
export interface GiftCardLedgerEntry {
  id: string;
  /** issue | redeem | cancel_restore | return_restore | admin_adjust */
  kind: string;
  /** Signed: positive into the card, negative out. */
  delta_poisha: number;
  balance_after_poisha: number;
  order_id: string | null;
  sub_order_id: string | null;
  note: string | null;
  created_at: string;
}

/** A card plus its recent ledger (Wave 60). */
export interface GiftCardDetail extends GiftCard {
  ledger: GiftCardLedgerEntry[];
}

/** A page of cards (Wave 60). */
export interface GiftCardList {
  items: GiftCard[];
  total: number;
  page: number;
  limit: number;
}

/** Card aggregates for one store, or the platform (Wave 60). */
export interface GiftCardStats {
  cards_total: number;
  active_cards: number;
  disabled_cards: number;
  expired_cards: number;
  depleted_cards: number;
  initial_total_poisha: number;
  /**
   * Balances on cards a holder can still spend (not
   * disabled, not expired, balance above zero) — the live
   * stored-value liability. Frozen and stranded balances
   * are the two fields below, NOT part of this figure.
   */
  outstanding_poisha: number;
  /** Balances frozen on admin-disabled cards. */
  frozen_disabled_poisha: number;
  /** Balances stranded on expired (not disabled) cards. */
  expired_unredeemed_poisha: number;
  redeemed_total_poisha: number;
  restored_total_poisha: number;
  /** Net admin balance adjustments (signed, overview remake). */
  adjusted_net_poisha: number;
}

/** Issue input (Wave 60). `count` > 1 bulk-issues identical cards. */
export interface IssueGiftCardInput {
  amount_poisha: number;
  note?: string;
  recipient_name?: string;
  /** Days until expiry; absent = the platform default. */
  validity_days?: number;
  /** Issue a card that never expires (cannot combine with validity_days). */
  no_expiry?: boolean;
  count?: number;
}

/**
 * POST /v1/seller/gift-cards — issue card(s) for a store
 * (owner-level). The response is the ONLY place the full
 * codes ever appear.
 */
export function issueGiftCards(
  token: string,
  input: IssueGiftCardInput,
  storeId?: string
): Promise<{ cards: CreatedGiftCard[] }> {
  const qs = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/gift-cards${qs}`, {
    method: "POST",
    token,
    body: input,
  });
}

/** GET /v1/seller/gift-cards — a store's cards, masked. */
export function listGiftCards(
  token: string,
  params?: { storeId?: string; status?: string; page?: number; limit?: number }
): Promise<GiftCardList> {
  const search = new URLSearchParams();
  if (params?.storeId) search.set("store_id", params.storeId);
  if (params?.status) search.set("status", params.status);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/seller/gift-cards${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/seller/gift-cards/{id} — one card + its ledger. */
export function getGiftCard(token: string, id: string): Promise<GiftCardDetail> {
  return call(`/v1/seller/gift-cards/${encodeURIComponent(id)}`, { token });
}

/** POST /v1/seller/gift-cards/{id}/disable — freeze a card (owner-level). */
export function disableGiftCard(token: string, id: string): Promise<GiftCard> {
  return call(`/v1/seller/gift-cards/${encodeURIComponent(id)}/disable`, {
    method: "POST",
    token,
  });
}

/** POST /v1/seller/gift-cards/{id}/enable — unfreeze a card (owner-level). */
export function enableGiftCard(token: string, id: string): Promise<GiftCard> {
  return call(`/v1/seller/gift-cards/${encodeURIComponent(id)}/enable`, {
    method: "POST",
    token,
  });
}

/** GET /v1/seller/gift-card-stats — a store's card aggregates. */
export function getGiftCardStats(
  token: string,
  storeId?: string
): Promise<GiftCardStats> {
  const qs = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/gift-card-stats${qs}`, { token });
}

/** The public balance-check answer (Wave 60). */
export interface GiftCardBalance {
  balance_poisha: number;
  initial_amount_poisha: number;
  /** active | disabled | expired | depleted */
  status: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  last4: string;
  expires_at: string | null;
}

/**
 * POST /v1/gift-cards/balance — the public, unauthenticated
 * bearer balance check. Unknown or malformed codes reject
 * with one uniform 404.
 */
export function checkGiftCardBalance(code: string): Promise<GiftCardBalance> {
  return call("/v1/gift-cards/balance", { method: "POST", body: { code } });
}

/** Bangla label for a derived gift-card status (falls back to the raw value). */
export function giftCardStatusLabel(status: string): string {
  switch (status) {
    case "active":
      return "সক্রিয়";
    case "disabled":
      return "বন্ধ (জমা ব্যালেন্স সংরক্ষিত)";
    case "expired":
      return "মেয়াদোত্তীর্ণ";
    case "depleted":
      return "শেষ (পুরো খরচ হয়েছে)";
    default:
      return status;
  }
}

/**
 * One row of the ADMIN gift-card queue (admin gift cards
 * remake): the operational fields only — no issuer note,
 * no recipient label (both live on the admin detail), and
 * never a code or hash.
 */
export interface AdminGiftCardListItem {
  id: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  code_prefix: string;
  last4: string;
  initial_amount_poisha: number;
  balance_poisha: number;
  redeemed_net_poisha: number;
  status: string;
  expires_at: string | null;
  disabled: boolean;
  created_at: string;
}

/**
 * A page of the admin gift-card queue plus the
 * whole-platform liability summary — the shared
 * GiftCardStats split, filter-independent, reconciling
 * with the admin metrics endpoint.
 */
export interface AdminGiftCardList {
  items: AdminGiftCardListItem[];
  total: number;
  page: number;
  limit: number;
  summary: GiftCardStats;
}

/**
 * The ADMIN gift-card detail (admin gift cards remake):
 * the full card plus its ledger, its issuer (masked
 * phone) and the platform's audit history with the card.
 */
export interface AdminGiftCardDetail extends GiftCard {
  issued_by_user_id: string | null;
  issuer_phone_masked: string | null;
  ledger: GiftCardLedgerEntry[];
  /** Full ledger length — `ledger` carries the 50 newest. */
  ledger_total: number;
  audit_entries: AdminAuditEntry[];
}

/** GET /v1/admin/gift-cards — every store's cards, searchable. */
export function listAdminGiftCards(
  token: string,
  params?: {
    q?: string;
    storeId?: string;
    status?: string;
    sort?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminGiftCardList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.storeId) search.set("store_id", params.storeId);
  if (params?.status) search.set("status", params.status);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/gift-cards${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/gift-cards/{id} — one card + ledger + audit history, for support. */
export function getAdminGiftCard(
  token: string,
  id: string
): Promise<AdminGiftCardDetail> {
  return call(`/v1/admin/gift-cards/${encodeURIComponent(id)}`, { token });
}

/**
 * POST /v1/admin/gift-cards/{id}/disable — freeze any card
 * (audited; a reason is REQUIRED and is sent to the store
 * owner; disabling an already-disabled card is a 409).
 */
export function disableAdminGiftCard(
  token: string,
  id: string,
  reason: string
): Promise<GiftCard> {
  return call(`/v1/admin/gift-cards/${encodeURIComponent(id)}/disable`, {
    method: "POST",
    token,
    body: { reason },
  });
}

/** POST /v1/admin/gift-cards/{id}/enable — unfreeze any card (audited). */
export function enableAdminGiftCard(
  token: string,
  id: string
): Promise<GiftCard> {
  return call(`/v1/admin/gift-cards/${encodeURIComponent(id)}/enable`, {
    method: "POST",
    token,
  });
}

/** POST /v1/admin/gift-cards/{id}/adjust — correct a balance (audited). */
export function adjustAdminGiftCard(
  token: string,
  id: string,
  deltaPoisha: number,
  note: string
): Promise<GiftCard> {
  return call(`/v1/admin/gift-cards/${encodeURIComponent(id)}/adjust`, {
    method: "POST",
    token,
    body: { delta_poisha: deltaPoisha, note },
  });
}

function apiBase(): string {
  return process.env.NEXT_PUBLIC_API_BASE_URL ?? "http://localhost:8080";
}

/**
 * An API failure with its HTTP status — and, when the API
 * sent them, the structured `details` (admin payouts
 * remake: the coverage refusal carries the earnings
 * picture). The message is byte-identical to what a plain
 * Error carried before (`data.error ?? API returned N`),
 * and every consumer keys on `err instanceof Error` +
 * `.message`, so the richer type changes nothing for them;
 * the one consumer that cares (the payout dialogs) narrows
 * with `isPayoutCoverage`.
 */
export class ApiCallError extends Error {
  readonly status: number;
  readonly details?: unknown;

  constructor(status: number, message: string, details?: unknown) {
    super(message);
    this.name = "ApiCallError";
    this.status = status;
    this.details = details;
    Object.setPrototypeOf(this, ApiCallError.prototype);
  }
}

function apiErrorFrom(
  status: number,
  data: { error?: string; details?: unknown }
): ApiCallError {
  return new ApiCallError(status, data.error ?? `API returned ${status}`, data.details);
}

async function call<T>(
  path: string,
  options: {
    method?: string;
    token?: string | null;
    body?: unknown;
    headers?: Record<string, string>;
  } = {}
): Promise<T> {
  const headers: Record<string, string> = {};
  if (options.body !== undefined) headers["Content-Type"] = "application/json";
  if (options.token) headers["Authorization"] = `Bearer ${options.token}`;
  if (options.headers) Object.assign(headers, options.headers);
  const res = await fetch(`${apiBase()}${path}`, {
    method: options.method ?? "GET",
    headers,
    body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
  });
  const data = (await res.json().catch(() => ({}))) as {
    error?: string;
    details?: unknown;
  } & T;
  if (!res.ok) {
    throw apiErrorFrom(res.status, data);
  }
  return data;
}

/**
 * The multipart sibling of `call` (Wave 51): sends a FormData
 * body (the browser sets the boundary Content-Type itself) and
 * applies the same error convention. Used by every upload.
 */
async function callForm<T>(
  path: string,
  form: FormData,
  options: { method?: string; token?: string | null } = {}
): Promise<T> {
  const headers: Record<string, string> = {};
  if (options.token) headers["Authorization"] = `Bearer ${options.token}`;
  const res = await fetch(`${apiBase()}${path}`, {
    method: options.method ?? "POST",
    headers,
    body: form,
  });
  const data = (await res.json().catch(() => ({}))) as {
    error?: string;
    details?: unknown;
  } & T;
  if (!res.ok) {
    throw apiErrorFrom(res.status, data);
  }
  return data;
}

/**
 * The raw-text sibling of `call` (Wave 57): sends a plain-text
 * body (the bulk-import sheet) and parses a JSON response, or —
 * with `responseType: "text"` — returns the response text
 * itself (the CSV template and catalogue export downloads).
 * Same error convention as `call`.
 */
async function callText<T>(
  path: string,
  options: {
    method?: string;
    token?: string | null;
    body?: string;
    contentType?: string;
    responseType?: "json" | "text";
  } = {}
): Promise<T> {
  const headers: Record<string, string> = {};
  if (options.body !== undefined)
    headers["Content-Type"] = options.contentType ?? "text/plain; charset=utf-8";
  if (options.token) headers["Authorization"] = `Bearer ${options.token}`;
  const res = await fetch(`${apiBase()}${path}`, {
    method: options.method ?? "GET",
    headers,
    body: options.body,
  });
  if (options.responseType === "text") {
    const text = await res.text();
    if (!res.ok) throw new Error(text || `API returned ${res.status}`);
    return text as T;
  }
  const data = (await res.json().catch(() => ({}))) as {
    error?: string;
    details?: unknown;
  } & T;
  if (!res.ok) {
    throw apiErrorFrom(res.status, data);
  }
  return data;
}

// ---- Bulk catalogue (Wave 57) ----

/** One field-level problem with a bulk-import row. */
export interface BulkFieldError {
  field: string;
  message: string;
}

/** One row's outcome in a bulk-import report. */
export interface BulkRowOutcome {
  row_number: number;
  sku: string | null;
  action: "created" | "updated" | "error" | "would_create" | "would_update";
  product_id: string | null;
  errors: BulkFieldError[];
  notes: string[];
  image_error: string | null;
}

/** POST /v1/seller/products/bulk-import — the run's full report. */
export interface BulkImportReport {
  import_id: string | null;
  store_id: string;
  dry_run: boolean;
  total_rows: number;
  created: number;
  updated: number;
  skipped: number;
  outcomes: BulkRowOutcome[];
}

/** One entry of GET /v1/seller/products/import-history. */
export interface BulkImportSummary {
  id: string;
  store_id: string;
  dry_run: boolean;
  total_rows: number;
  created_count: number;
  updated_count: number;
  error_count: number;
  created_at: string;
}

/**
 * POST /v1/seller/products/bulk-import?store_id=&dry_run= —
 * run one CSV sheet (the raw sheet text is the body). A dry
 * run validates and reports without writing anything.
 */
export function importBulkCsv(
  token: string,
  storeId: string,
  csvText: string,
  dryRun: boolean
): Promise<BulkImportReport> {
  const query = `store_id=${encodeURIComponent(storeId)}&dry_run=${dryRun ? "true" : "false"}`;
  return callText(`/v1/seller/products/bulk-import?${query}`, {
    method: "POST",
    token,
    body: csvText,
    contentType: "text/csv; charset=utf-8",
  });
}

/** GET /v1/seller/products/import-template.csv — the example sheet. */
export function getBulkImportTemplate(token: string): Promise<string> {
  return callText("/v1/seller/products/import-template.csv", {
    token,
    responseType: "text",
  });
}

/**
 * GET /v1/seller/products/export.csv?store_id= — the store's
 * catalogue in the import's own column format (the
 * export → edit → re-import round-trip).
 */
export function exportCatalogueCsv(
  token: string,
  storeId: string
): Promise<string> {
  return callText(
    `/v1/seller/products/export.csv?store_id=${encodeURIComponent(storeId)}`,
    { token, responseType: "text" }
  );
}

/** GET /v1/seller/products/import-history?store_id= — past runs. */
export function listBulkImportHistory(
  token: string,
  storeId: string
): Promise<BulkImportSummary[]> {
  return call(
    `/v1/seller/products/import-history?store_id=${encodeURIComponent(storeId)}`,
    { token }
  );
}

/** GET /v1/seller/products/import-history/{id} — one run's stored report. */
export function getBulkImportDetail(
  token: string,
  importId: string
): Promise<BulkImportReport> {
  return call(
    `/v1/seller/products/import-history/${encodeURIComponent(importId)}`,
    { token }
  );
}

/** A bulk-edit price action (set / percent / fixed poisha delta). */
export type BulkPriceAction =
  | { mode: "set"; price_poisha: number }
  | { mode: "percent"; percent: number }
  | { mode: "adjust"; delta_poisha: number };

/** A bulk-edit stock action (set the count / adjust by a delta). */
export type BulkStockAction =
  | { mode: "set"; stock: number }
  | { mode: "adjust"; delta: number };

/** POST /v1/seller/products/bulk-edit request body. */
export interface BulkEditRequestBody {
  product_ids: string[];
  price?: BulkPriceAction;
  stock?: BulkStockAction;
  status?: string;
  category?: {
    category_id?: string;
    category_slug?: string;
    category_label?: string;
  };
}

/** One product's outcome in a bulk-edit report. */
export interface BulkEditOutcome {
  product_id: string;
  ok: boolean;
  error: string | null;
  changed: string[];
}

/** POST /v1/seller/products/bulk-edit — the batch report. */
export interface BulkEditReport {
  total: number;
  succeeded: number;
  failed: number;
  outcomes: BulkEditOutcome[];
}

/** POST /v1/seller/products/bulk-edit — apply actions to up to 200 products. */
export function bulkEditProducts(
  token: string,
  body: BulkEditRequestBody
): Promise<BulkEditReport> {
  return call("/v1/seller/products/bulk-edit", {
    method: "POST",
    token,
    body,
  });
}

/** One row of GET /v1/admin/bulk-imports (Wave 57;
 * store_status + actor_user_id added by the admin bulk
 * imports remake — two sellers whose masked phones
 * collide are still distinguishable by id). */
export interface AdminBulkImportEntry {
  id: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  store_status: string;
  actor_user_id: string;
  actor_phone_masked: string;
  dry_run: boolean;
  total_rows: number;
  created_count: number;
  updated_count: number;
  error_count: number;
  created_at: string;
}

/** The admin bulk-import list's whole-queue summary:
 * counts over EVERY recorded run, never the filtered
 * page. Created/updated sum over REAL runs only (a dry
 * run's stored counts are would-creates); error rows
 * sum over all runs. The facebook_* figures are
 * DERIVED from the products table — the Facebook
 * import writes no run record — and count
 * facebook-born products, never runs. */
export interface AdminBulkImportSummary {
  runs_total: number;
  runs_real: number;
  runs_dry: number;
  total_rows: number;
  created_count: number;
  updated_count: number;
  error_count: number;
  stores_count: number;
  facebook_products: number;
  facebook_stores: number;
}

/** GET /v1/admin/bulk-imports envelope (admin bulk
 * imports remake): the filtered page + its total + the
 * whole-queue summary. */
export interface AdminBulkImportList {
  items: AdminBulkImportEntry[];
  total: number;
  page: number;
  limit: number;
  summary: AdminBulkImportSummary;
}

/** Filters for GET /v1/admin/bulk-imports. `from`/`to`
 * are Asia/Dhaka calendar days (YYYY-MM-DD, `to`
 * inclusive); an invalid value is a JSON 400 from the
 * API, never a silently wider list. */
export interface AdminBulkImportListParams {
  page?: number;
  limit?: number;
  store_id?: string;
  dry_run?: boolean;
  has_errors?: boolean;
  q?: string;
  from?: string;
  to?: string;
  sort?: "newest" | "oldest";
}

/** GET /v1/admin/bulk-imports — bulk-import runs across
 * all stores (COMPLETED runs only: a fatally rejected
 * sheet records nothing). */
export function getAdminBulkImports(
  token: string,
  params: AdminBulkImportListParams = {}
): Promise<AdminBulkImportList> {
  const query = new URLSearchParams();
  if (params.page !== undefined) query.set("page", String(params.page));
  if (params.limit !== undefined) query.set("limit", String(params.limit));
  if (params.store_id) query.set("store_id", params.store_id);
  if (params.dry_run !== undefined) query.set("dry_run", String(params.dry_run));
  if (params.has_errors !== undefined)
    query.set("has_errors", String(params.has_errors));
  if (params.q) query.set("q", params.q);
  if (params.from) query.set("from", params.from);
  if (params.to) query.set("to", params.to);
  if (params.sort) query.set("sort", params.sort);
  const qs = query.toString();
  return call(`/v1/admin/bulk-imports${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/bulk-imports/{id} (admin bulk imports
 * remake): the list entry, flattened, plus the run's
 * full report — masked on the API read side (digit
 * runs in error messages / notes / the image error are
 * phone-masked; the sku stays verbatim) — plus the
 * count of rows whose image attach failed, a failure
 * class error_count cannot express. */
export interface AdminBulkImportDetail extends AdminBulkImportEntry {
  image_error_count: number;
  report: BulkImportReport;
}

export function getAdminBulkImportDetail(
  token: string,
  importId: string
): Promise<AdminBulkImportDetail> {
  return call(`/v1/admin/bulk-imports/${importId}`, { token });
}

// ---- Product media (Wave 51) ----

/** GET /v1/seller/products/{id}/images — the owner's full image list. */
export function listProductImages(
  token: string,
  productId: string
): Promise<ProductImageView[]> {
  return call(`/v1/seller/products/${encodeURIComponent(productId)}/images`, {
    token,
  });
}

/**
 * POST /v1/seller/products/{id}/images — upload one image file
 * (multipart). The API sniffs, decodes, re-encodes and derives
 * the WebP sizes; the first image of a product becomes primary.
 */
export function uploadProductImage(
  token: string,
  productId: string,
  file: File,
  options?: { altText?: string; variantId?: string }
): Promise<ProductImageView> {
  const form = new FormData();
  form.append("file", file);
  if (options?.altText) form.append("alt_text", options.altText);
  if (options?.variantId) form.append("variant_id", options.variantId);
  return callForm(`/v1/seller/products/${encodeURIComponent(productId)}/images`, form, {
    token,
  });
}

/**
 * The progress-reporting sibling of `uploadProductImage`
 * (Wave 51): fetch cannot report upload progress, so this one
 * call rides XMLHttpRequest and invokes `onProgress` with the
 * sent fraction (0..1) as the file goes up. Same endpoint,
 * same error convention.
 */
export function uploadProductImageWithProgress(
  token: string,
  productId: string,
  file: File,
  onProgress: (fraction: number) => void,
  options?: { altText?: string; variantId?: string }
): Promise<ProductImageView> {
  const form = new FormData();
  form.append("file", file);
  if (options?.altText) form.append("alt_text", options.altText);
  if (options?.variantId) form.append("variant_id", options.variantId);
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open(
      "POST",
      `${apiBase()}/v1/seller/products/${encodeURIComponent(productId)}/images`
    );
    xhr.setRequestHeader("Authorization", `Bearer ${token}`);
    xhr.upload.onprogress = (event) => {
      if (event.lengthComputable && event.total > 0) {
        onProgress(event.loaded / event.total);
      }
    };
    xhr.onload = () => {
      let data: { error?: string } & ProductImageView = {} as ProductImageView;
      try {
        data = JSON.parse(xhr.responseText) as { error?: string } & ProductImageView;
      } catch {
        // fall through to the status-based error below
      }
      if (xhr.status >= 200 && xhr.status < 300) {
        resolve(data);
      } else {
        reject(new Error(data.error ?? `API returned ${xhr.status}`));
      }
    };
    xhr.onerror = () => reject(new Error("আপলোড ব্যর্থ — Upload failed"));
    xhr.send(form);
  });
}

/** POST /v1/seller/products/{id}/images/from-url — attach a hotlinked image. */
export function attachProductImageUrl(
  token: string,
  productId: string,
  url: string,
  options?: { altText?: string; variantId?: string }
): Promise<ProductImageView> {
  return call(`/v1/seller/products/${encodeURIComponent(productId)}/images/from-url`, {
    method: "POST",
    token,
    body: {
      url,
      alt_text: options?.altText,
      variant_id: options?.variantId,
    },
  });
}

/**
 * PATCH /v1/seller/products/{id}/images — batch update
 * (order, primary, alt text, variant assignment) in one call.
 * Returns the full re-read list.
 */
export function updateProductImages(
  token: string,
  productId: string,
  items: ProductImageUpdate[]
): Promise<ProductImageView[]> {
  return call(`/v1/seller/products/${encodeURIComponent(productId)}/images`, {
    method: "PATCH",
    token,
    body: { items },
  });
}

/**
 * DELETE /v1/seller/products/{id}/images/{imageId} — removes
 * the image and its stored objects; returns the remaining list.
 */
export function deleteProductImage(
  token: string,
  productId: string,
  imageId: string
): Promise<ProductImageView[]> {
  return call(
    `/v1/seller/products/${encodeURIComponent(productId)}/images/${encodeURIComponent(imageId)}`,
    { method: "DELETE", token }
  );
}

/** GET /v1/seller/media — every image across the seller's stores. */
export function listSellerMedia(
  token: string,
  productId?: string,
  source?: "upload" | "external",
  sort?: "newest" | "oldest" | "largest"
): Promise<SellerMediaPage> {
  const params = new URLSearchParams();
  if (productId) params.set("product_id", productId);
  if (source) params.set("source", source);
  if (sort) params.set("sort", sort);
  const qs = params.toString();
  return call(`/v1/seller/media${qs ? `?${qs}` : ""}`, { token });
}

/** The bulk URL attach outcome (Wave 51 extension). */
export interface BulkAttachOutcome {
  created: ProductImageView[];
  failed: { filename: string; error: string }[];
}

/** POST …/images/from-urls — attach many external images at once. */
export function attachProductImageUrls(
  token: string,
  productId: string,
  urls: string[]
): Promise<BulkAttachOutcome> {
  return call(`/v1/seller/products/${productId}/images/from-urls`, {
    token,
    method: "POST",
    body: { urls },
  });
}

/** POST /v1/seller/media/bulk-delete — delete many images at once. */
export function bulkDeleteSellerMedia(
  token: string,
  imageIds: string[]
): Promise<{ deleted: number; skipped: number }> {
  return call("/v1/seller/media/bulk-delete", {
    method: "POST",
    token,
    body: { image_ids: imageIds },
  });
}

/**
 * POST /v1/seller/store/branding-image?kind=logo|banner —
 * upload a store logo or banner through the media pipeline
 * (replaces the hotlink-only branding fields with real files).
 */
export function uploadBrandingImage(
  token: string,
  kind: "logo" | "banner",
  file: File
): Promise<Store> {
  const form = new FormData();
  form.append("file", file);
  return callForm(`/v1/seller/store/branding-image?kind=${kind}`, form, { token });
}

/** POST /v1/reviews/{id}/image — attach (or replace) my review's photo. */
export function attachReviewImage(
  token: string,
  reviewId: string,
  file: File
): Promise<Review> {
  const form = new FormData();
  form.append("file", file);
  return callForm(`/v1/reviews/${encodeURIComponent(reviewId)}/image`, form, {
    token,
  });
}

/** DELETE /v1/reviews/{id}/image — remove my review's photo. */
export function deleteReviewImage(token: string, reviewId: string): Promise<Review> {
  return call(`/v1/reviews/${encodeURIComponent(reviewId)}/image`, {
    method: "DELETE",
    token,
  });
}

/**
 * PUT /v1/seller/products/{id}/images/{imageId} — replace an
 * uploaded image's photo in place (Wave 51 extension): the
 * row keeps its position, primary flag, alt text and
 * variant; only the bytes change.
 */
export function replaceProductImage(
  token: string,
  productId: string,
  imageId: string,
  file: File
): Promise<ProductImageView> {
  const form = new FormData();
  form.append("file", file);
  return callForm(
    `/v1/seller/products/${encodeURIComponent(productId)}/images/${encodeURIComponent(imageId)}`,
    form,
    { method: "PUT", token }
  );
}

/**
 * POST /v1/seller/products/{id}/images/bulk — upload many
 * files in one request (Wave 51 extension); each file lands
 * or fails on its own and the answer names every failure.
 */
export function bulkUploadProductImages(
  token: string,
  productId: string,
  files: File[]
): Promise<BulkUploadResult> {
  const form = new FormData();
  for (const file of files) form.append("file", file);
  return callForm(`/v1/seller/products/${encodeURIComponent(productId)}/images/bulk`, form, {
    token,
  });
}

/**
 * POST /v1/seller/products/{id}/images/from-web — the
 * server FETCHES the URL (SSRF-guarded) and stores the
 * image (Wave 51 extension): the durable form of the
 * hotlink attach.
 */
export function attachProductImageFromWeb(
  token: string,
  productId: string,
  url: string,
  options?: { altText?: string; variantId?: string }
): Promise<ProductImageView> {
  return call(`/v1/seller/products/${encodeURIComponent(productId)}/images/from-web`, {
    method: "POST",
    token,
    body: {
      url,
      alt_text: options?.altText,
      variant_id: options?.variantId,
    },
  });
}

/** GET /v1/admin/media — the canon list envelope (admin media remake). */
export function listAdminMedia(
  token: string,
  params?: {
    store?: string;
    source?: "upload" | "external";
    q?: string;
    sort?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminMediaList> {
  const search = new URLSearchParams();
  if (params?.store) search.set("store", params.store);
  if (params?.source) search.set("source", params.source);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/media${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/media/{imageId} — item + references + audit history (admin). */
export function getAdminMedia(
  token: string,
  imageId: string
): Promise<AdminMediaDetail> {
  return call(`/v1/admin/media/${encodeURIComponent(imageId)}`, { token });
}

/**
 * DELETE /v1/admin/media/{imageId} — the reasoned,
 * usage-guarded moderation delete (admin media
 * remake). The reason is REQUIRED; an in-use image
 * (primary / sole / variant-pinned) answers 409 with
 * the references named in `details` unless `force`
 * is set. The delete is audited with a full snapshot
 * and the store owner is notified with the reason.
 */
export function deleteAdminMedia(
  token: string,
  imageId: string,
  reason: string,
  force: boolean
): Promise<void> {
  return call(`/v1/admin/media/${encodeURIComponent(imageId)}`, {
    method: "DELETE",
    token,
    body: { reason, force },
  });
}

/** POST /v1/auth/request-otp — step 1 of phone login. */
export function requestOtp(phone: string): Promise<RequestOtpResult> {
  return call("/v1/auth/request-otp", { method: "POST", body: { phone } });
}

/** POST /v1/auth/verify-otp — step 2: returns the JWT + user. */
export function verifyOtp(phone: string, code: string): Promise<VerifyOtpResult> {
  return call("/v1/auth/verify-otp", { method: "POST", body: { phone, code } });
}

/**
 * GET /v1/auth/me — the signed-in user's row, re-read from the API
 * (Wave 10). Login stores a snapshot; this refreshes it — above all
 * `is_admin`, which may have changed since the token was issued.
 */
export function getMe(token: string): Promise<User> {
  return call("/v1/auth/me", { token });
}

/**
 * GET /v1/stores/{slug} — the public store view (Wave 54:
 * the store row plus follower count, the viewer's follow
 * state and the trust aggregates). Pass the token when
 * signed in so `is_following` speaks for the viewer;
 * anonymous reads report it false.
 */
export function getStore(
  slug: string,
  token?: string | null
): Promise<PublicStore> {
  return call(`/v1/stores/${encodeURIComponent(slug)}`, { token });
}

// ---------------------------------------------------------------------------
// Wave 54 — store follows
// ---------------------------------------------------------------------------

/** The follow state of one store for the caller, after a write. */
export interface FollowState {
  following: boolean;
  follower_count: number;
  /** Whether this follow's new-product notices are on (Wave 54 extension). */
  notify_new_products: boolean;
}

/** POST /v1/stores/{slug}/follow — follow a store (idempotent). */
export function followStore(
  token: string,
  slug: string
): Promise<FollowState> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/follow`, {
    method: "POST",
    token,
  });
}

/** DELETE /v1/stores/{slug}/follow — unfollow (idempotent). */
export function unfollowStore(
  token: string,
  slug: string
): Promise<FollowState> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/follow`, {
    method: "DELETE",
    token,
  });
}

/**
 * One store on the buyer's /following page: the store row
 * plus when they followed it, its counts, and its newest
 * active products (the shared product view).
 */
export interface FollowedStore extends Store {
  followed_at: string;
  follower_count: number;
  product_count: number;
  /** Whether this follow's new-product notices are on (Wave 54 extension). */
  notify_new_products: boolean;
  newest_products: Product[];
}

/** The follows list envelope: items + total (unpaginated — the follow cap bounds it). */
export interface FollowList {
  items: FollowedStore[];
  total: number;
}

/** GET /v1/follows — the caller's followed stores, newest follow first. */
export function listFollows(token: string): Promise<FollowList> {
  return call("/v1/follows", { token });
}

/** One follower of the seller's own store (display = name or masked phone). */
export interface StoreFollower {
  user_id: string;
  display: string;
  followed_at: string;
  /** Whether this follower still receives store notices (Wave 54). */
  notify_new_products: boolean;
}

export interface StoreFollowerList {
  items: StoreFollower[];
  total: number;
  page: number;
  limit: number;
}

/** GET /v1/seller/followers — the caller's own store's followers. */
export function listSellerFollowers(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<StoreFollowerList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/seller/followers${qs ? `?${qs}` : ""}`, { token });
}

/**
 * GET /v1/admin/stores/{id}/followers — the moderation
 * view of any store's followers (Wave 54 extension): the
 * same masked list the seller sees.
 */
export function listAdminStoreFollowers(
  token: string,
  storeId: string,
  params?: { page?: number; limit?: number }
): Promise<StoreFollowerList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(
    `/v1/admin/stores/${encodeURIComponent(storeId)}/followers${qs ? `?${qs}` : ""}`,
    { token }
  );
}

/**
 * Branding write body (Wave 18). Every field is optional and the
 * API applies the codebase's PATCH convention: a field left out
 * (or null) keeps its stored value; a field sent as a string is
 * validated and stored; an empty string CLEARS a nullable field
 * (brand_color, logo_url, banner_url, announcement, description)
 * back to null. theme_key can be changed but never cleared.
 */
export interface UpdateBrandingInput {
  theme_key?: StoreTheme;
  brand_color?: string;
  logo_url?: string;
  banner_url?: string;
  announcement?: string;
  description?: string;
  /** The store's long "about" text (Wave 54); blank clears it. */
  about?: string;
  /** The store's own return-policy text (Wave 54); blank clears it. */
  return_policy?: string;
}

/** PUT /v1/seller/store/branding — update the caller's own store branding. */
export function updateStoreBranding(
  token: string,
  input: UpdateBrandingInput
): Promise<Store> {
  return call("/v1/seller/store/branding", {
    method: "PUT",
    token,
    body: input,
  });
}

/**
 * GET /v1/products — central marketplace listing (active
 * products). Wave 53 adds `sort` (the search sort keys;
 * price sorts order by the EFFECTIVE price, flash
 * included, exactly like the browse).
 */
export function listProducts(params?: {
  q?: string;
  store_slug?: string;
  sort?: SearchSort;
  page?: number;
  limit?: number;
  token?: string | null;
}): Promise<ProductList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.store_slug) search.set("store_slug", params.store_slug);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/products${qs ? `?${qs}` : ""}`, { token: params?.token });
}

/** GET /v1/stores/{slug}/products — one store's storefront listing. */
export function getStoreProducts(
  slug: string,
  token?: string | null,
  params?: {
    /** Wave 56: scope to one taxonomy subtree by slug. */
    category_slug?: string;
  }
): Promise<ProductList> {
  const search = new URLSearchParams();
  if (params?.category_slug) search.set("category_slug", params.category_slug);
  const qs = search.toString();
  return call(
    `/v1/stores/${encodeURIComponent(slug)}/products${qs ? `?${qs}` : ""}`,
    { token }
  );
}

/**
 * Sort orders the search endpoint understands (Wave 15;
 * Wave 53 adds `sold` — best sellers first, by the API's
 * delivered-units definition).
 */
export type SearchSort =
  | "relevance"
  | "price_asc"
  | "price_desc"
  | "newest"
  | "rating"
  | "sold";

/** One category row of a browse response's facet block. */
export interface SearchFacetCategory {
  category: string;
  count: number;
}

/** One store row of a browse response's facet block. */
export interface SearchFacetStore {
  slug: string;
  name: string;
  count: number;
}

/** One rating threshold row ("4★ & up") of the facet block. */
export interface SearchFacetRating {
  min_rating: number;
  count: number;
}

/** One band of the price facet's histogram. */
export interface SearchPriceBucket {
  min_poisha: number;
  max_poisha: number;
  count: number;
}

/**
 * The facet block of a browse response (Wave 53). The
 * convention: every group counts the result set filtered
 * by all the OTHER groups — the category counts do not
 * narrow when a category is picked (they are how the
 * shopper widens), while the store counts do. `price` is
 * the effective-price span of the set filtered by
 * everything except the price bounds, split into
 * histogram bands over the same set; bounds are null
 * when that set is empty.
 */
export interface SearchFacets {
  categories: SearchFacetCategory[];
  stores: SearchFacetStore[];
  price: {
    min_poisha: number | null;
    max_poisha: number | null;
    histogram: SearchPriceBucket[];
  };
  ratings: SearchFacetRating[];
}

/**
 * One page of search results: the shared Product shape
 * plus the pagination envelope and (Wave 53) the facet
 * block. `limit` and `per_page` are the same page size
 * under both spellings.
 */
export interface SearchResult {
  items: Product[];
  total: number;
  page: number;
  per_page: number;
  limit: number;
  facets: SearchFacets;
}

/**
 * GET /v1/search — the faceted browse (Wave 15's trigram
 * search, Wave 53's facets): text over title / Bangla
 * title / description, composed with repeatable category
 * and store filters (OR within a group), effective-price
 * bounds, a rating floor, stock and on-sale flags. Every
 * price the response carries is the EFFECTIVE price (the
 * live flash price when one resolves). Public — no token.
 */
export function searchProducts(params?: {
  q?: string;
  store_slug?: string;
  category?: string;
  categories?: string[];
  /** Wave 56: taxonomy slugs — scope to the union of their subtrees. */
  category_slugs?: string[];
  stores?: string[];
  min_price_poisha?: number;
  max_price_poisha?: number;
  min_rating?: number;
  in_stock?: boolean;
  on_sale?: boolean;
  sort?: SearchSort;
  page?: number;
  per_page?: number;
  limit?: number;
}): Promise<SearchResult> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.store_slug) search.set("store_slug", params.store_slug);
  if (params?.category) search.append("category", params.category);
  for (const category of params?.categories ?? []) {
    search.append("category", category);
  }
  for (const slug of params?.category_slugs ?? []) {
    search.append("category_slug", slug);
  }
  for (const store of params?.stores ?? []) {
    search.append("store", store);
  }
  if (params?.min_price_poisha !== undefined)
    search.set("min_price_poisha", String(params.min_price_poisha));
  if (params?.max_price_poisha !== undefined)
    search.set("max_price_poisha", String(params.max_price_poisha));
  if (params?.min_rating !== undefined)
    search.set("min_rating", String(params.min_rating));
  if (params?.in_stock) search.set("in_stock", "true");
  if (params?.on_sale) search.set("on_sale", "true");
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.per_page) search.set("per_page", String(params.per_page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/search${qs ? `?${qs}` : ""}`);
}

/**
 * Typeahead suggestions (Wave 15; v2 in Wave 53): product
 * suggestions carry the EFFECTIVE price, the category and
 * the primary image alongside the title, so the dropdown
 * can render a real mini-card. Stores are unchanged.
 */
export interface SearchSuggestions {
  products: {
    id: string;
    title: string;
    price_poisha: number;
    image_url: string | null;
    category: string | null;
  }[];
  categories: { category: string; product_count: number }[];
  stores: { slug: string; name: string }[];
  /**
   * Wave 56: the suggested labels resolved into taxonomy
   * nodes (landing-page links for the dropdown); labels
   * that resolve to nothing simply have no node here.
   */
  category_nodes: SuggestedCategoryNode[];
}

/**
 * GET /v1/search/suggest — suggestions for a text fragment. The
 * API answers with two empty lists below 2 characters.
 */
export function searchSuggest(q: string): Promise<SearchSuggestions> {
  const search = new URLSearchParams({ q });
  return call(`/v1/search/suggest?${search.toString()}`);
}

/** POST /v1/products — create a product (seller, own store only). */
export function createProduct(
  token: string,
  input: CreateProductInput
): Promise<Product> {
  return call("/v1/products", { method: "POST", token, body: input });
}

/**
 * GET /v1/products/{id} — one product, with its rating
 * summary and (Wave 33) its active variants.
 */
export function getProduct(
  id: string,
  token?: string | null
): Promise<ProductDetail> {
  return call(`/v1/products/${encodeURIComponent(id)}`, { token });
}

/** A seller's reply to a review (Wave 8). */
export interface ReviewReply {
  id: string;
  review_id: string;
  store_id: string;
  body: string;
  created_at: string;
  updated_at: string;
}

/** One product review (Wave 8). The buyer is shown by name when they
 * have one, otherwise by masked phone — never the full number. */
export interface Review {
  id: string;
  product_id: string;
  buyer_id: string;
  buyer_display: string;
  order_id: string;
  rating: number;
  body: string | null;
  /** The reviewer's photo, gallery size (Wave 51); null when none. */
  image_url: string | null;
  created_at: string;
  updated_at: string;
  reply: ReviewReply | null;
  /** Helpful-vote count (Wave 54 extension). */
  helpful_count: number;
}

export interface ReviewList {
  items: Review[];
  total: number;
  page: number;
  limit: number;
}

/** Review list sort orders (Wave 54); `newest` is the default. */
export type ReviewSort =
  | "newest"
  | "highest"
  | "lowest"
  | "photos"
  | "helpful";

/**
 * GET /v1/products/{id}/reviews — public review list.
 * Wave 54 adds `sort` (see ReviewSort); the default stays
 * newest first.
 */
export function getProductReviews(
  productId: string,
  params?: { page?: number; limit?: number; sort?: ReviewSort }
): Promise<ReviewList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.sort) search.set("sort", params.sort);
  const qs = search.toString();
  return call(`/v1/products/${encodeURIComponent(productId)}/reviews${qs ? `?${qs}` : ""}`);
}

/** One star level of a rating distribution (Wave 54). */
export interface RatingLevel {
  stars: number;
  count: number;
  /** Floored whole-percent share of the total (bars never overstate). */
  percent: number;
}

/**
 * A rating summary with its distribution (Wave 54): the
 * average (null when unreviewed), the total, how many
 * reviews carry a photo, and the five levels, 5 first.
 */
export interface RatingSummary {
  rating_avg: number | null;
  rating_count: number;
  with_photos_count: number;
  distribution: RatingLevel[];
}

/** GET /v1/products/{id}/rating-summary — the product's distribution. */
export function getProductRatingSummary(
  productId: string
): Promise<RatingSummary> {
  return call(`/v1/products/${encodeURIComponent(productId)}/rating-summary`);
}

/** GET /v1/stores/{slug}/rating-summary — the store-wide distribution. */
export function getStoreRatingSummary(slug: string): Promise<RatingSummary> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/rating-summary`);
}

/** One review on a store's all-reviews page: the review plus its product's title. */
export interface StoreReview extends Review {
  product_title: string;
}

export interface StoreReviewList {
  items: StoreReview[];
  total: number;
  page: number;
  limit: number;
}

/** GET /v1/stores/{slug}/reviews — every review of the store's products. */
export function listStoreReviews(
  slug: string,
  params?: { page?: number; limit?: number; sort?: ReviewSort }
): Promise<StoreReviewList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.sort) search.set("sort", params.sort);
  const qs = search.toString();
  return call(`/v1/stores/${encodeURIComponent(slug)}/reviews${qs ? `?${qs}` : ""}`);
}

// ---------------------------------------------------------------------------
// Wave 54 — delivery estimates
// ---------------------------------------------------------------------------

/** The three delivery zones, in the API's stored string form. */
export type DeliveryZoneKey = "inside_dhaka" | "dhaka_suburb" | "outside_dhaka";

/** One delivery estimate: the charge for the parcel + the day range. */
export interface DeliveryEstimate {
  zone: DeliveryZoneKey;
  weight_grams: number;
  delivery_charge_poisha: number;
  min_days: number;
  max_days: number;
}

/**
 * GET /v1/delivery-estimate — the Wave 1 charge rule plus
 * the zone's delivery-time range (admin-tunable), for one
 * parcel of the given weight.
 */
export function getDeliveryEstimate(
  zone: DeliveryZoneKey,
  weightGrams: number
): Promise<DeliveryEstimate> {
  const search = new URLSearchParams({
    zone,
    weight_grams: String(weightGrams),
  });
  return call(`/v1/delivery-estimate?${search.toString()}`);
}

/**
 * POST /v1/products/{id}/reviews — review a product. The API allows
 * this only after the buyer received the product in a delivered
 * order; otherwise it rejects with 403 and the eligibility message.
 */
export function createReview(
  token: string,
  productId: string,
  rating: number,
  body?: string
): Promise<Review> {
  return call(`/v1/products/${encodeURIComponent(productId)}/reviews`, {
    method: "POST",
    token,
    body: { rating, body },
  });
}

/** PATCH /v1/reviews/{id} — edit your own review (others get 404). */
export function updateReview(
  token: string,
  reviewId: string,
  patch: { rating?: number; body?: string }
): Promise<Review> {
  return call(`/v1/reviews/${encodeURIComponent(reviewId)}`, {
    method: "PATCH",
    token,
    body: patch,
  });
}

/** DELETE /v1/reviews/{id} — delete your own review (others get 404). */
export function deleteReview(token: string, reviewId: string): Promise<void> {
  return call(`/v1/reviews/${encodeURIComponent(reviewId)}`, {
    method: "DELETE",
    token,
  });
}

/**
 * POST /v1/seller/reviews/{id}/reply — the store owner replies to a
 * review of their product. One reply per review (a second is a 409);
 * sellers of other stores get a 404.
 */
export function replyToReview(
  token: string,
  reviewId: string,
  body: string
): Promise<ReviewReply> {
  return call(`/v1/seller/reviews/${encodeURIComponent(reviewId)}/reply`, {
    method: "POST",
    token,
    body: { body },
  });
}

/** PATCH /v1/seller/reviews/{id}/reply — edit your store's reply. */
export function updateReply(
  token: string,
  reviewId: string,
  body: string
): Promise<ReviewReply> {
  return call(`/v1/seller/reviews/${encodeURIComponent(reviewId)}/reply`, {
    method: "PATCH",
    token,
    body: { body },
  });
}

/** One product question (Wave 25). The asker is shown only by
 * masked phone — never the full number. */
export interface ProductQuestion {
  id: string;
  product_id: string;
  body: string;
  asker_display: string;
  answer_body: string | null;
  answered_at: string | null;
  created_at: string;
  is_answered: boolean;
}

export interface QuestionList {
  items: ProductQuestion[];
  total: number;
  /** Visible questions still awaiting the seller (Wave 54 extension). */
  unanswered_count: number;
  page: number;
  limit: number;
}

/** A question as the seller inbox sees it: the public view plus
 * its product and the hidden (moderation) flag. */
export interface SellerQuestion extends ProductQuestion {
  product: { id: string; title: string; store_slug: string };
  is_hidden: boolean;
}

export interface SellerQuestionList {
  items: SellerQuestion[];
  total: number;
  page: number;
  limit: number;
}

/** GET /v1/products/{id}/questions — public question list, newest
 * first, hidden questions excluded. */
export function getProductQuestions(
  productId: string,
  params?: { page?: number; limit?: number; sort?: QuestionSort }
): Promise<QuestionList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.sort) search.set("sort", params.sort);
  const qs = search.toString();
  return call(`/v1/products/${encodeURIComponent(productId)}/questions${qs ? `?${qs}` : ""}`);
}

/**
 * POST /v1/products/{id}/questions — ask the seller a question.
 * The API rejects asking about your own store's product (400)
 * and questions on non-visible products (404).
 */
export function askQuestion(
  token: string,
  productId: string,
  body: string
): Promise<ProductQuestion> {
  return call(`/v1/products/${encodeURIComponent(productId)}/questions`, {
    method: "POST",
    token,
    body: { body },
  });
}

/** GET /v1/seller/questions?answered= — the seller Q&A inbox
 * across all their stores; hidden questions included, marked. */
export function listSellerQuestions(
  token: string,
  answered: "false" | "true" | "all"
): Promise<SellerQuestionList> {
  return call(`/v1/seller/questions?answered=${answered}`, { token });
}

/**
 * POST /v1/seller/questions/{id}/answer — answer a question on
 * your store's product. Answering again CORRECTS the answer.
 */
export function answerQuestion(
  token: string,
  questionId: string,
  body: string
): Promise<ProductQuestion> {
  return call(`/v1/seller/questions/${encodeURIComponent(questionId)}/answer`, {
    method: "POST",
    token,
    body: { body },
  });
}

/** POST /v1/seller/questions/{id}/hide — hide a question from
 * the public list (it stays in the inbox, marked hidden). */
export function hideQuestion(
  token: string,
  questionId: string
): Promise<SellerQuestion> {
  return call(`/v1/seller/questions/${encodeURIComponent(questionId)}/hide`, {
    method: "POST",
    token,
  });
}

/** POST /v1/seller/questions/{id}/unhide — undo a hide. */
export function unhideQuestion(
  token: string,
  questionId: string
): Promise<SellerQuestion> {
  return call(`/v1/seller/questions/${encodeURIComponent(questionId)}/unhide`, {
    method: "POST",
    token,
  });
}

/** GET /v1/cart — the signed-in buyer's cart. */
export function getCart(token: string): Promise<Cart> {
  return call("/v1/cart", { token });
}

/**
 * POST /v1/cart/items — add (or accumulate) a product in the
 * cart. `variantId` (Wave 33) picks the variant the line
 * buys; a product with active variants requires one.
 */
export function addCartItem(
  token: string,
  productId: string,
  quantity: number,
  variantId?: string | null
): Promise<Cart> {
  return call("/v1/cart/items", {
    method: "POST",
    token,
    body: { product_id: productId, quantity, variant_id: variantId ?? null },
  });
}

/**
 * PATCH /v1/cart/items/{productId} — set a line's quantity
 * (0 removes). The line is (product, variant) since Wave 33;
 * omitting `variantId` addresses the variant-less line.
 */
export function updateCartItem(
  token: string,
  productId: string,
  quantity: number,
  variantId?: string | null
): Promise<Cart> {
  return call(`/v1/cart/items/${encodeURIComponent(productId)}`, {
    method: "PATCH",
    token,
    body: { quantity, variant_id: variantId ?? null },
  });
}

/** DELETE /v1/cart/items/{productId} — remove one (product, variant) line. */
export function removeCartItem(
  token: string,
  productId: string,
  variantId?: string | null
): Promise<Cart> {
  const qs = variantId
    ? `?variant_id=${encodeURIComponent(variantId)}`
    : "";
  return call(`/v1/cart/items/${encodeURIComponent(productId)}${qs}`, {
    method: "DELETE",
    token,
  });
}

/** DELETE /v1/cart — empty the cart. */
export function clearCart(token: string): Promise<Cart> {
  return call("/v1/cart", { method: "DELETE", token });
}

/**
 * POST /v1/cart/items/{productId}/save — park one line on
 * the save-for-later shelf (Wave 55). The line is (product,
 * variant); omitting `variantId` addresses the variant-less
 * line. Saved lines leave the goods total and never check
 * out; clearing the cart leaves them on the shelf.
 */
export function saveCartItem(
  token: string,
  productId: string,
  variantId?: string | null
): Promise<Cart> {
  return call(`/v1/cart/items/${encodeURIComponent(productId)}/save`, {
    method: "POST",
    token,
    body: { variant_id: variantId ?? null },
  });
}

/** POST /v1/cart/items/{productId}/unsave — move a saved line back into the cart (Wave 55). */
export function unsaveCartItem(
  token: string,
  productId: string,
  variantId?: string | null
): Promise<Cart> {
  return call(`/v1/cart/items/${encodeURIComponent(productId)}/unsave`, {
    method: "POST",
    token,
    body: { variant_id: variantId ?? null },
  });
}

/** POST /v1/orders — checkout. Returns the placed order. */
export function placeOrder(token: string, input: PlaceOrderInput): Promise<Order> {
  return call("/v1/orders", { method: "POST", token, body: input });
}

/** One line a reorder added back (Wave 55), at today's price. */
export interface ReorderAdded {
  product_id: string;
  variant_id: string | null;
  /** The title as bought (the order's snapshot). */
  title: string;
  /** Units actually added — clamped by today's stock and cart room. */
  quantity: number;
}

/** One line a reorder could not add (Wave 55), with the reason. */
export interface ReorderSkipped {
  /** The title as bought (the order's snapshot). */
  title: string;
  /** product_unavailable | variant_unavailable | out_of_stock | cart_limit | store_suspended */
  reason: string;
  /** The buyer-facing bilingual explanation. */
  message: string;
}

/**
 * POST /v1/orders/{id}/reorder response (Wave 55): honest
 * partial success — what went back into the cart, what did
 * not and why, and the cart itself at today's prices.
 */
export interface ReorderReport {
  order_id: string;
  added: ReorderAdded[];
  skipped: ReorderSkipped[];
  cart: Cart;
}

/**
 * POST /v1/orders/{id}/reorder — "buy again": re-add a past
 * order's lines at CURRENT prices/availability. Cancelled
 * orders answer 409; another buyer's order answers 404.
 */
export function reorderOrder(token: string, id: string): Promise<ReorderReport> {
  return call(`/v1/orders/${encodeURIComponent(id)}/reorder`, {
    method: "POST",
    token,
  });
}

// ---------------------------------------------------------------------------
// Wave 55 — the buyer address book + the district table.
// The book is per-buyer (own rows only; another buyer's id
// is a 404). The zone is NEVER stored or sent: it derives
// from the district through the API's district table, and
// GET /v1/districts is public reference data.
// ---------------------------------------------------------------------------

/** One saved delivery address (GET /v1/addresses). */
export interface Address {
  id: string;
  label: string;
  recipient_name: string;
  /** Canonical phone (+8801…). */
  phone: string;
  /** Canonical English district name. */
  district: string;
  /** The district's Bangla name; null only defensively. */
  district_bn: string | null;
  /** Derived from the district: inside_dhaka | dhaka_suburb | outside_dhaka. */
  zone: string;
  area: string;
  address_line: string;
  /** `address_line, area, district` — what checkout stores on the order. */
  full_address: string;
  is_default: boolean;
  /** When an order last shipped here; null until first use. */
  last_used_at: string | null;
  created_at: string;
  updated_at: string;
}

/** The address book: picker order (default, recently used, newest). */
export interface AddressList {
  items: Address[];
  total: number;
}

/** The create/update payload for one address. */
export interface AddressInput {
  label: string;
  recipient_name: string;
  phone: string;
  district: string;
  area: string;
  address_line: string;
}

/** One district of the public table (GET /v1/districts). */
export interface District {
  name_en: string;
  name_bn: string;
  /** inside_dhaka | dhaka_suburb | outside_dhaka */
  zone: string;
}

/** GET /v1/districts — the 64 districts with their zones (public). */
export function getDistricts(
  q?: string
): Promise<{ items: District[]; total: number }> {
  const query = q && q.trim() ? `?q=${encodeURIComponent(q.trim())}` : "";
  return call(`/v1/districts${query}`);
}

/** GET /v1/buyer/default-address — the buyer's default address (404 when none). */
export function getDefaultAddress(token: string): Promise<Address> {
  return call("/v1/buyer/default-address", { token });
}

/** GET /v1/addresses — the signed-in buyer's address book. */
export function listAddresses(token: string): Promise<AddressList> {
  return call("/v1/addresses", { token });
}

/**
 * POST /v1/addresses — save a new address. The first
 * address a buyer saves becomes the default automatically;
 * `isDefault` asks for the default explicitly.
 */
export function createAddress(
  token: string,
  input: AddressInput,
  isDefault?: boolean
): Promise<Address> {
  return call("/v1/addresses", {
    method: "POST",
    token,
    body: { ...input, is_default: isDefault ?? false },
  });
}

/** PATCH /v1/addresses/{id} — edit fields and/or the default flag. */
export function updateAddress(
  token: string,
  id: string,
  patch: Partial<AddressInput> & { is_default?: boolean }
): Promise<Address> {
  return call(`/v1/addresses/${encodeURIComponent(id)}`, {
    method: "PATCH",
    token,
    body: patch,
  });
}

/**
 * DELETE /v1/addresses/{id} — remove an address; returns
 * the remaining book. Deleting the default leaves NO
 * default (no silent promotion).
 */
export function deleteAddress(token: string, id: string): Promise<AddressList> {
  return call(`/v1/addresses/${encodeURIComponent(id)}`, {
    method: "DELETE",
    token,
  });
}

/** POST /v1/addresses/{id}/default — make one address the default. */
export function setDefaultAddress(token: string, id: string): Promise<Address> {
  return call(`/v1/addresses/${encodeURIComponent(id)}/default`, {
    method: "POST",
    token,
  });
}

/** GET /v1/addresses/{id} — one of the buyer's own addresses (404 for others'). */
export function getAddress(token: string, id: string): Promise<Address> {
  return call(`/v1/addresses/${encodeURIComponent(id)}`, { token });
}

/** POST /v1/cart/saved/move-all — bring the whole save-for-later shelf back into the cart (Wave 55). */
export function moveAllSavedToCart(token: string): Promise<Cart> {
  return call("/v1/cart/saved/move-all", { method: "POST", token });
}

/** DELETE /v1/cart/saved — empty the save-for-later shelf; the active cart is untouched (Wave 55). */
export function clearSavedItems(token: string): Promise<Cart> {
  return call("/v1/cart/saved", { method: "DELETE", token });
}

/** One product on the buy-again rail (Wave 55). */
export interface BuyAgainItem {
  product_id: string;
  /** The product's CURRENT title. */
  title: string;
  title_bn: string | null;
  store_slug: string;
  image_url: string | null;
  /** Today's unit price (flash-resolved like the cart). */
  unit_price_poisha: number;
  /** The base price when a flash sale governs; equal otherwise. */
  list_unit_price_poisha: number;
  /** Variant products: the buyer must pick a variant on the product page. */
  has_variants: boolean;
  /** How many of the buyer's orders included it. */
  times_ordered: number;
  last_ordered_at: string;
  /** Already in the active cart. */
  in_cart: boolean;
}

/**
 * GET /v1/buyer/buy-again — products from the buyer's past
 * orders that can be bought again today (active + in
 * stock), most recently ordered first, at today's prices.
 */
export function getBuyAgain(token: string): Promise<{ items: BuyAgainItem[] }> {
  return call("/v1/buyer/buy-again", { token });
}

/** GET /v1/payments/methods — which payment methods are usable now. */
export function getPaymentMethods(): Promise<PaymentMethodInfo[]> {
  return call("/v1/payments/methods");
}

/** POST /v1/payments/{id}/retry — a failed payment goes back to pending. */
export function retryPayment(token: string, paymentId: string): Promise<Payment> {
  return call(`/v1/payments/${encodeURIComponent(paymentId)}/retry`, {
    method: "POST",
    token,
  });
}

/**
 * POST /v1/payments/{id}/dev-simulate-success — DEV ONLY helper: the
 * API signs and applies a success callback for a dev payment through
 * the same path as a real webhook. Exists only when the API runs
 * with PAYMENTS_DEV_MODE on; otherwise the API returns 404.
 */
export function devSimulateSuccess(
  token: string,
  paymentId: string
): Promise<Payment> {
  return call(
    `/v1/payments/${encodeURIComponent(paymentId)}/dev-simulate-success`,
    { method: "POST", token }
  );
}

/** GET /v1/orders — the buyer's own orders, newest first. */
export function listOrders(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<OrderList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/orders${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/orders/{id} — one of the buyer's own orders. */
export function getOrder(token: string, id: string): Promise<Order> {
  return call(`/v1/orders/${encodeURIComponent(id)}`, { token });
}

/** GET /v1/seller/sub-orders — sub-orders for the seller's own stores. */
export function listSellerSubOrders(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<SellerSubOrderList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/seller/sub-orders${qs ? `?${qs}` : ""}`, { token });
}

/** One seller's slice of a receipt — no commission/payout (buyer view). */
export interface ReceiptSubOrder {
  store_name: string;
  store_slug: string;
  status: string;
  goods_subtotal_poisha: number;
  delivery_charge_poisha: number;
  items: OrderItem[];
  /** The sub-order's event timeline (Wave 55). */
  timeline: TimelineEvent[];
  /** The tracking stepper (Wave 55), API-computed. */
  steps: TimelineStep[];
}

/** GET /v1/orders/{id}/receipt — the buyer receipt view-model. */
export interface Receipt {
  platform_name: string;
  order_id: string;
  created_at: string;
  status: string;
  payment_method: string;
  /**
   * pay_on_delivery | pending | paid | failed | refunded (Wave 5),
   * plus advance_pending | advance_paid (Wave 17).
   */
  payment_status: string;
  /**
   * Cash due on delivery: grand total minus any advance already
   * collected, for COD orders; 0 when nothing is due on delivery.
   */
  cod_amount_due_poisha: number;
  /** Advance this COD order required at checkout (Wave 17). */
  advance_required_poisha: number;
  /** Advance collected online (Wave 17). */
  advance_paid_poisha: number;
  delivery: {
    name: string;
    phone: string;
    address: string;
    zone: string;
  };
  /** The buyer's order note (Wave 55); null when none was written. */
  order_note: string | null;
  sub_orders: ReceiptSubOrder[];
  goods_total_poisha: number;
  /** Coupon applied at checkout (Wave 14); null when none. */
  coupon_code: string | null;
  /** Total coupon discount (Wave 14); shown as its own line. */
  discount_total_poisha: number;
  /** Loyalty points redeemed at checkout (Wave 35). */
  loyalty_points_used: number;
  /** The discount those points bought (Wave 35); shown as its own line. */
  loyalty_discount_poisha: number;
  /** The redeemed gift card's display tail (Wave 60); null when none. */
  gift_card_last4: string | null;
  /** Gift-card redemption (Wave 60); shown as its own line. */
  gift_card_discount_poisha: number;
  delivery_total_poisha: number;
  grand_total_poisha: number;
}

/**
 * POST /v1/orders/{id}/cancel — buyer cancels while every sub-order is
 * still placed; the API restores stock. Rejects with 409 afterwards.
 */
export function cancelOrder(token: string, id: string): Promise<Order> {
  return call(`/v1/orders/${encodeURIComponent(id)}/cancel`, {
    method: "POST",
    token,
  });
}

/** GET /v1/orders/{id}/receipt — receipt view-model for one own order. */
export function getOrderReceipt(token: string, id: string): Promise<Receipt> {
  return call(`/v1/orders/${encodeURIComponent(id)}/receipt`, { token });
}

/** The issuing store's block on an invoice (Wave 22). */
export interface InvoiceStore {
  name: string;
  slug: string;
  verified_tier: VerificationTier;
  /** Wave 18 brand colour (#RRGGBB) for the print accent; null when unset. */
  brand_color: string | null;
}

/** An invoice's money block (Wave 22) — this sub-order only, in poisha. */
export interface InvoiceMoney {
  goods_subtotal_poisha: number;
  discount_poisha: number;
  /** Gift-card redemption on this sub-order (Wave 60). */
  gift_card_discount_poisha: number;
  delivery_charge_poisha: number;
  /** Goods − discount − gift card + delivery: this slice's total. */
  grand_total_poisha: number;
  /** This slice's share of any advance the COD order collected (Wave 17). */
  advance_paid_poisha: number;
  /** Cash still due on delivery for this slice; 0 for online orders. */
  cod_amount_due_poisha: number;
}

/**
 * GET /v1/{buyer|seller|admin}/sub-orders/{id}/invoice (Wave 22) —
 * the per-seller invoice for one sub-order. The number is
 * sequential PER STORE (INV-000001 is every store's first), the
 * first read of a delivered/returned sub-order issues it, and
 * later reads return the same invoice.
 */
export interface Invoice {
  id: string;
  sub_order_id: string;
  order_id: string;
  invoice_number: string;
  /** The store-local sequence behind `invoice_number`. */
  seq: number;
  issued_at: string;
  /** delivered, or returned when the sale later came back. */
  sub_order_status: string;
  store: InvoiceStore;
  buyer: {
    name: string;
    phone: string;
    address: string;
    zone: string;
    /** The order's district (Wave 55); null for zone-only orders. */
    district: string | null;
  };
  /** The buyer's order note (Wave 55); null when none. */
  order_note: string | null;
  items: OrderItem[];
  money: InvoiceMoney;
  payment_method: string;
  payment_status: string;
}

/** GET /v1/buyer/sub-orders/{id}/invoice — the buyer's copy. */
export function getBuyerInvoice(
  token: string,
  subOrderId: string
): Promise<Invoice> {
  return call(
    `/v1/buyer/sub-orders/${encodeURIComponent(subOrderId)}/invoice`,
    { token }
  );
}

/** GET /v1/seller/sub-orders/{id}/invoice — the seller's copy. */
export function getSellerInvoice(
  token: string,
  subOrderId: string
): Promise<Invoice> {
  return call(
    `/v1/seller/sub-orders/${encodeURIComponent(subOrderId)}/invoice`,
    { token }
  );
}

/** PATCH /v1/seller/sub-orders/{id}/status — move a sub-order's status. */
export function updateSubOrderStatus(
  token: string,
  id: string,
  status: string
): Promise<SubOrder> {
  return call(`/v1/seller/sub-orders/${encodeURIComponent(id)}/status`, {
    method: "PATCH",
    token,
    body: { status },
  });
}

/** GET /v1/couriers — which couriers can be booked right now. */
export function getCouriers(): Promise<CourierInfo[]> {
  return call("/v1/couriers");
}

/**
 * GET /v1/couriers/estimate — per-courier delivery-charge estimates
 * for a zone and weight, plus the smart-routing recommendation
 * (Wave 7). Prices are local tariff estimates, not live quotes.
 */
export function getCourierEstimates(
  zone: string,
  weightGrams = 1000
): Promise<CourierEstimates> {
  return call(
    `/v1/couriers/estimate?zone=${encodeURIComponent(zone)}&weight_grams=${weightGrams}`
  );
}

/**
 * POST /v1/seller/sub-orders/{id}/shipment — book a courier shipment
 * for a confirmed sub-order (Wave 6). Omitting `courier` books the
 * platform's default courier; `courier: "auto"` (Wave 7) lets smart
 * routing pick the cheapest available courier, and the shipment
 * stores the chosen courier's name. `areaId` is the recipient's
 * numeric area id for couriers that require one (RedX); the others
 * ignore it. One shipment per sub-order: a second booking is a 409,
 * and with no courier configured it is a 503.
 */
export function createShipment(
  token: string,
  subOrderId: string,
  courier?: string,
  areaId?: number
): Promise<Shipment> {
  const body: { courier?: string; area_id?: number } = {};
  if (courier) body.courier = courier;
  if (areaId !== undefined) body.area_id = areaId;
  return call(`/v1/seller/sub-orders/${encodeURIComponent(subOrderId)}/shipment`, {
    method: "POST",
    token,
    body,
  });
}

/**
 * POST /v1/shipments/{id}/refresh — poll the courier for the latest
 * tracking status (Wave 6). The shipment's seller and the order's
 * buyer may call this; anyone else gets a 404.
 */
export function refreshShipment(token: string, shipmentId: string): Promise<Shipment> {
  return call(`/v1/shipments/${encodeURIComponent(shipmentId)}/refresh`, {
    method: "POST",
    token,
  });
}

/**
 * POST /v1/seller/sub-orders/{id}/shipment with a manual courier
 * (Wave 19) — Sundarban, SA Paribahan, Karatoa and Carrybee have
 * no APIs, so the booking writes the shipment directly: the
 * seller books at the counter under the platform's master
 * account and records the receipt number (`manualTrackingId`,
 * when already in hand). `manualCourier` is the KEY from the
 * manual entries of GET /v1/couriers ("sundarban", …).
 */
export function createManualShipment(
  token: string,
  subOrderId: string,
  manualCourier: string,
  manualTrackingId?: string
): Promise<Shipment> {
  const body: {
    courier: string;
    manual_courier: string;
    manual_tracking_id?: string;
  } = { courier: "manual", manual_courier: manualCourier };
  if (manualTrackingId) body.manual_tracking_id = manualTrackingId;
  return call(`/v1/seller/sub-orders/${encodeURIComponent(subOrderId)}/shipment`, {
    method: "POST",
    token,
    body,
  });
}

/**
 * POST /v1/seller/shipments/{id}/manual-status — record one
 * seller-entered status for a manual shipment (Wave 19). The
 * API checks the move against the domain transition table and
 * syncs the sub-order (delivery / return + restock) exactly
 * like a courier-reported status; an illegal move is a 409.
 */
export function setManualShipmentStatus(
  token: string,
  shipmentId: string,
  status: string
): Promise<Shipment> {
  return call(
    `/v1/seller/shipments/${encodeURIComponent(shipmentId)}/manual-status`,
    { method: "POST", token, body: { status } }
  );
}

/**
 * POST /v1/seller/shipments/{id}/manual-tracking — record (or
 * correct) the counter receipt number of a manual shipment
 * after booking (Wave 19). It becomes the consignment id too.
 */
export function setManualTracking(
  token: string,
  shipmentId: string,
  trackingId: string
): Promise<Shipment> {
  return call(
    `/v1/seller/shipments/${encodeURIComponent(shipmentId)}/manual-tracking`,
    { method: "POST", token, body: { tracking_id: trackingId } }
  );
}

/** A fulfillment work bucket (Wave 40): the domain
 * classification of a sub-order's work state. */
export type FulfillmentBucket =
  | "to_confirm"
  | "to_ship"
  | "in_transit"
  | "done"
  | "attention";

/** Bangla label for a fulfillment bucket (display only). */
export function fulfillmentBucketLabel(bucket: string): string {
  switch (bucket) {
    case "to_confirm":
      return "কনফার্ম বাকি";
    case "to_ship":
      return "বুকিং বাকি";
    case "in_transit":
      return "পথে আছে";
    case "done":
      return "সম্পন্ন";
    case "attention":
      return "মনোযোগ দিন";
    default:
      return bucket;
  }
}

/** Per-bucket tallies over a store's queue (Wave 40), plus how
 * many actionable items have breached their SLA. */
export interface FulfillmentCounts {
  to_confirm: number;
  to_ship: number;
  in_transit: number;
  done: number;
  attention: number;
  breached: number;
}

/** The shipment on a queued sub-order (Wave 40). */
export interface FulfillmentShipment {
  id: string;
  courier: string;
  consignment_id: string;
  status: string;
  cod_amount_poisha: number;
  manual_courier_name: string | null;
  manual_tracking_id: string | null;
}

/** One row of the fulfillment queue (Wave 40). */
export interface FulfillmentItem {
  sub_order_id: string;
  order_id: string;
  store_id: string;
  status: string;
  bucket: FulfillmentBucket;
  /** Whole hours since the sub-order was placed. */
  age_hours: number;
  sla_breached: boolean;
  created_at: string;
  items_count: number;
  goods_subtotal_poisha: number;
  discount_poisha: number;
  loyalty_discount_poisha: number;
  delivery_charge_poisha: number;
  /** Cash due on delivery — the booked shipment's stored
   * amount, or the booking computation's preview while
   * unbooked; the same number either way. */
  cod_due_poisha: number;
  delivery_name: string;
  delivery_phone: string;
  delivery_zone: string;
  /** The order's district (Wave 55); null for zone-only orders. */
  delivery_district: string | null;
  /** The buyer's order note (Wave 55); null when none. */
  order_note: string | null;
  order_payment_status: string;
  shipment: FulfillmentShipment | null;
}

/** GET /v1/seller/fulfillment — the work queue (Wave 40). */
export interface FulfillmentQueue {
  store_id: string;
  store_name: string;
  sla: { confirm_hours: number; ship_hours: number };
  counts: FulfillmentCounts;
  items: FulfillmentItem[];
}

/**
 * GET /v1/seller/fulfillment — one store's work queue:
 * bucket-classified sub-orders, oldest first, with SLA ages
 * and exact per-bucket counts. Without a store id the
 * caller's own earliest store is described.
 */
export function listFulfillment(
  token: string,
  storeId?: string
): Promise<FulfillmentQueue> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/fulfillment${query}`, { token });
}

/** One id's real outcome in a bulk booking (Wave 40). */
export interface BulkBookItemResult {
  sub_order_id: string;
  ok: boolean;
  shipment: Shipment | null;
  error: string | null;
}

/** POST /v1/seller/fulfillment/bulk-book response (Wave 40). */
export interface BulkBookResult {
  store_id: string;
  results: BulkBookItemResult[];
  booked: number;
  failed: number;
}

/**
 * POST /v1/seller/fulfillment/bulk-book — book up to 20 of
 * one store's confirmed sub-orders in one call. Each id runs
 * the single-booking path on its own; the result reports
 * every item's real outcome (a failure never rolls back the
 * others). `courier` mirrors the single endpoint: a name,
 * "auto" for smart routing, or "manual" with its fields.
 */
export function bulkBookShipments(
  token: string,
  input: {
    storeId?: string;
    subOrderIds: string[];
    courier?: string;
    areaId?: number;
    manualCourier?: string;
    manualTrackingId?: string;
  }
): Promise<BulkBookResult> {
  const body: Record<string, unknown> = {
    sub_order_ids: input.subOrderIds,
  };
  if (input.storeId) body.store_id = input.storeId;
  if (input.courier) body.courier = input.courier;
  if (input.areaId !== undefined) body.area_id = input.areaId;
  if (input.manualCourier) body.manual_courier = input.manualCourier;
  if (input.manualTrackingId) body.manual_tracking_id = input.manualTrackingId;
  return call(`/v1/seller/fulfillment/bulk-book`, {
    method: "POST",
    token,
    body,
  });
}

/** Everything one courier label must say (Wave 40). */
export interface FulfillmentLabel {
  sub_order_id: string;
  order_id: string;
  placed_at: string;
  store_name: string;
  store_slug: string;
  seller_phone: string;
  delivery_name: string;
  delivery_phone: string;
  delivery_address: string;
  delivery_zone: string;
  /** The buyer's order note (Wave 55); null when none. */
  order_note: string | null;
  /** The order's district (Wave 55); null for zone-only orders. */
  delivery_district: string | null;
  courier: string;
  courier_display_name: string;
  consignment_id: string;
  manual_tracking_id: string | null;
  cod_amount_poisha: number;
  items_count: number;
}

/** GET /v1/seller/fulfillment/labels response (Wave 40):
 * labels for booked ids, named reasons for the rest. */
export interface FulfillmentLabels {
  store_id: string;
  labels: FulfillmentLabel[];
  skipped: { sub_order_id: string | null; reason: string }[];
}

/**
 * GET /v1/seller/fulfillment/labels — label DATA for the
 * print view (rendering is the page's job). Only booked
 * sub-orders get a label; every other id comes back in
 * `skipped` with its reason.
 */
export function getFulfillmentLabels(
  token: string,
  ids: string[],
  storeId?: string
): Promise<FulfillmentLabels> {
  const search = new URLSearchParams();
  search.set("ids", ids.join(","));
  if (storeId) search.set("store_id", storeId);
  return call(`/v1/seller/fulfillment/labels?${search.toString()}`, { token });
}

/** A store's money summary (Wave 9): earnings from DELIVERED
 * sub-orders only, minus what is paid out or waiting in requests. */
export interface Earnings {
  earned_poisha: number;
  paid_out_poisha: number;
  pending_poisha: number;
  /**
   * Total taken from the balance outside payouts (Wave 26):
   * sponsored-promotion purchases. Part of the available
   * balance equation: earned − paid out − pending − charges.
   */
  charges_total_poisha: number;
  available_poisha: number;
}

/** Sub-order counts per fulfilment status (Wave 9 dashboard). */
export interface SubOrderStatusCounts {
  placed: number;
  confirmed: number;
  shipped: number;
  delivered: number;
  cancelled: number;
  returned: number;
}

/** Everything the seller home page renders (Wave 9). */
export interface SellerDashboard {
  store: Store;
  counts: {
    products: number;
    sub_orders_by_status: SubOrderStatusCounts;
  };
  earnings: Earnings;
  recent_sub_orders: SellerSubOrder[];
  /** Low-stock alerts (Wave 23), worst first, at most ten. */
  low_stock_items: LowStockItem[];
  /** Product questions still awaiting an answer (Wave 25);
   * hidden questions are excluded. */
  unanswered_questions: number;
  /** Fulfillment queue tallies over the dashboard's scope
   * (Wave 40) — the summary card linking into the queue. */
  fulfillment: FulfillmentCounts;
  /** The admin's reason for the store's current suspension
   * (admin stores remake); null unless a note stands. */
  suspension_note: string | null;
  /** When the store's status last changed; null when
   * unprovable (suspended before the remake). */
  status_changed_at: string | null;
}

/** Where a store's payout money goes (Wave 9). */
export interface PayoutAccount {
  id: string;
  store_id: string;
  /** bkash | nagad | bank */
  method: string;
  account_name: string;
  account_number: string;
  created_at: string;
  updated_at: string;
}

/** One payout request with its account snapshot (Wave 9). */
export interface Payout {
  id: string;
  store_id: string;
  amount_poisha: number;
  method: string;
  account_name: string;
  account_number: string;
  /** requested | approved | paid | rejected */
  status: string;
  note: string | null;
  created_at: string;
  processed_at: string | null;
  /** Per-stage stamps (admin payouts remake, migration 0072):
   * when the payout was approved / paid / rejected. Null for
   * a stage the payout has not reached (and, for payouts
   * decided before the columns existed, possibly null even
   * when it has — the backfill is best-effort). */
  approved_at: string | null;
  paid_at: string | null;
  rejected_at: string | null;
  /** The payment reference recorded at mark-paid (the
   * bKash/Nagad transaction id or bank reference), or null. */
  payment_reference: string | null;
  /** The Idempotency-Key the request carried (Wave 44), or null. */
  idempotency_key: string | null;
}

export interface PayoutList {
  items: Payout[];
  total: number;
  page: number;
  limit: number;
}

/** Bangla label for a product status (admin products remake). */
export function productStatusLabel(status: string): string {
  switch (status) {
    case "draft":
      return "খসড়া";
    case "active":
      return "সক্রিয়";
    case "archived":
      return "আর্কাইভ";
    default:
      return status;
  }
}

/** Bilingual label for a product's origin (admin products remake). */
export function productSourceLabel(source: string): string {
  switch (source) {
    case "manual":
      return "ম্যানুয়াল — Manual";
    case "facebook":
      return "ফেসবুক — Facebook";
    case "bulk":
      return "বাল্ক — Bulk";
    default:
      return source;
  }
}

/** Bangla label for a store status (admin stores remake). */
export function storeStatusLabel(status: string): string {
  switch (status) {
    case "active":
      return "চালু";
    case "suspended":
      return "স্থগিত";
    default:
      return status;
  }
}

/** Bangla label for a payout status (Wave 9). */
export function payoutStatusLabel(status: string): string {
  switch (status) {
    case "requested":
      return "অনুরোধ করা হয়েছে";
    case "approved":
      return "অনুমোদিত";
    case "paid":
      return "পরিশোধিত";
    case "rejected":
      return "প্রত্যাখ্যাত";
    default:
      return status;
  }
}

/**
 * Bilingual label for a payout method (admin payouts
 * remake). Payout vocabulary only — the checkout's own
 * method labels are a different surface and stay separate.
 */
export function payoutMethodLabel(method: string): string {
  switch (method) {
    case "bkash":
      return "বিকাশ — bKash";
    case "nagad":
      return "নগদ — Nagad";
    case "bank":
      return "ব্যাংক — Bank";
    default:
      return method;
  }
}

/**
 * GET /v1/seller/dashboard — store, counts, earnings, recent orders.
 * Wave 34: an optional store id scopes the dashboard to that one
 * store (the caller's role in it is enough to view); without it the
 * caller's own whole-activity dashboard comes back, as before.
 */
export function getSellerDashboard(
  token: string,
  storeId?: string
): Promise<SellerDashboard> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/dashboard${query}`, { token });
}

/** A store the signed-in seller serves, with their role in it (Wave 34). */
export interface SellerStore {
  id: string;
  slug: string;
  name: string;
  /** active | suspended */
  status: string;
  verified_tier: VerificationTier;
  /** owner | manager | staff — the caller's role in THIS store. */
  my_role: string;
}

/** GET /v1/seller/stores — every store the caller owns or serves on. */
export function listSellerStores(token: string): Promise<SellerStore[]> {
  return call("/v1/seller/stores", { token });
}

/** Bangla label for a store team role (Wave 34). */
export function storeRoleLabel(role: string): string {
  switch (role) {
    case "owner":
      return "মালিক — Owner";
    case "manager":
      return "ম্যানেজার — Manager";
    case "staff":
      return "স্টাফ — Staff";
    default:
      return role;
  }
}

/** One member of a store's team (Wave 34); the phone is masked. */
export interface StoreMember {
  store_id: string;
  user_id: string;
  phone_masked: string;
  /** manager | staff — the owner is never a member row. */
  role: string;
  created_at: string;
}

/** GET /v1/seller/stores/{id}/members — the team (owner + manager may view). */
export function listStoreMembers(
  token: string,
  storeId: string
): Promise<StoreMember[]> {
  return call(`/v1/seller/stores/${encodeURIComponent(storeId)}/members`, {
    token,
  });
}

/**
 * POST /v1/seller/stores/{id}/members — seat an EXISTING account
 * by phone (owner only). A number with no account is a 404 from
 * the API; there is no invite-by-SMS yet.
 */
export function addStoreMember(
  token: string,
  storeId: string,
  phone: string,
  role: string
): Promise<StoreMember> {
  return call(`/v1/seller/stores/${encodeURIComponent(storeId)}/members`, {
    method: "POST",
    token,
    body: { phone, role },
  });
}

/** PATCH /v1/seller/stores/{id}/members/{userId} — change a role (owner only). */
export function updateStoreMemberRole(
  token: string,
  storeId: string,
  userId: string,
  role: string
): Promise<StoreMember> {
  return call(
    `/v1/seller/stores/${encodeURIComponent(storeId)}/members/${encodeURIComponent(userId)}`,
    { method: "PATCH", token, body: { role } }
  );
}

/** DELETE /v1/seller/stores/{id}/members/{userId} — remove a member (owner only). */
export function removeStoreMember(
  token: string,
  storeId: string,
  userId: string
): Promise<void> {
  return call(
    `/v1/seller/stores/${encodeURIComponent(storeId)}/members/${encodeURIComponent(userId)}`,
    { method: "DELETE", token }
  );
}

/** GET /v1/seller/balance — the caller's store earnings summary. */
export function getSellerBalance(token: string): Promise<Earnings> {
  return call("/v1/seller/balance", { token });
}

/** GET /v1/seller/payout-account — the saved account, or null. */
export function getPayoutAccount(token: string): Promise<PayoutAccount | null> {
  return call("/v1/seller/payout-account", { token });
}

/** PUT /v1/seller/payout-account — create or replace the account. */
export function savePayoutAccount(
  token: string,
  input: { method: string; account_name: string; account_number: string }
): Promise<PayoutAccount> {
  return call("/v1/seller/payout-account", { method: "PUT", token, body: input });
}

/**
 * POST /v1/seller/payouts — request a payout of `amountPoisha`
 * against the available balance. The API enforces the 500-taka
 * minimum and the balance fit; the account is snapshotted.
 *
 * Wave 44: `idempotencyKey` goes out as the `Idempotency-Key`
 * header. The caller mints ONE key per form session and keeps
 * it across retries, so a double submit or a retried request
 * returns the original payout (200) instead of creating a
 * duplicate; the API answers 409 if the key was already used
 * for a different amount.
 */
export function requestPayout(
  token: string,
  amountPoisha: number,
  idempotencyKey: string
): Promise<Payout> {
  return call("/v1/seller/payouts", {
    method: "POST",
    token,
    body: { amount_poisha: amountPoisha },
    headers: { "Idempotency-Key": idempotencyKey },
  });
}

/** GET /v1/seller/payouts — the store's payout requests, newest first. */
export function listPayouts(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<PayoutList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/seller/payouts${qs ? `?${qs}` : ""}`, { token });
}

// ---------------------------------------------------------------------------
// Wave 23 — inventory & the stock audit trail. Every stock change
// (checkout, cancel/return restock, or a manual adjustment here)
// writes an audit row on the API side; these types mirror it.

/** One audited stock movement (Wave 23). */
export interface StockAdjustment {
  id: string;
  product_id: string;
  /** The variant whose stock moved (Wave 33); null for product-level moves. */
  variant_id: string | null;
  store_id: string;
  /** seller | system */
  actor: string;
  /** The adjusting seller for manual moves; null for system moves. */
  actor_user_id: string | null;
  delta: number;
  /** On-hand stock right after the movement. */
  new_stock: number;
  /** restock | correction | damage | count_fix | other (seller),
   * or order | cancel_restock | return_restock | rto_restock (system). */
  reason: string;
  note: string | null;
  created_at: string;
}

export interface StockHistory {
  items: StockAdjustment[];
  total: number;
  page: number;
  per_page: number;
}

/** The adjust-stock answer: the product after the move + its audit row. */
export interface AdjustStockResult {
  product: Product;
  adjustment: StockAdjustment;
}

/** One product in the seller inventory overview (Wave 23). */
export interface InventoryItem {
  product_id: string;
  title: string;
  store_slug: string;
  stock: number;
  /** The seller's own threshold; null when the default applies. */
  low_stock_threshold: number | null;
  /** The threshold actually applied (own value or the default 5). */
  effective_threshold: number;
  /** in_stock | low | out_of_stock */
  stock_status: string;
}

export interface Inventory {
  items: InventoryItem[];
  summary: {
    products: number;
    out_of_stock: number;
    /** Only the `low` state; out-of-stock is counted separately. */
    low_stock: number;
  };
}

/** One dashboard low-stock alert row (Wave 23). */
export interface LowStockItem {
  product_id: string;
  title: string;
  stock: number;
  /** low | out_of_stock */
  stock_status: string;
}

/** Bangla label for a stock health status (Wave 23). */
export function stockStatusLabel(status: string): string {
  switch (status) {
    case "in_stock":
      return "স্টক আছে";
    case "low":
      return "কম আছে";
    case "out_of_stock":
      return "স্টক শেষ";
    default:
      return status;
  }
}

/** Bangla label for a stock movement reason (Wave 23). */
export function stockReasonLabel(reason: string): string {
  switch (reason) {
    case "restock":
      return "নতুন স্টক এসেছে";
    case "correction":
      return "সংশোধন";
    case "damage":
      return "নষ্ট / ক্ষতি";
    case "count_fix":
      return "গণনা মিলানো";
    case "other":
      return "অন্যান্য";
    case "order":
      return "অর্ডার";
    case "cancel_restock":
      return "বাতিলে ফেরত";
    case "return_restock":
      return "রিটার্নে ফেরত";
    case "rto_restock":
      return "কুরিয়ার ফেরতে ফেরত";
    default:
      return reason;
  }
}

/** GET /v1/seller/inventory — every own product with its stock health. */
export function getSellerInventory(token: string): Promise<Inventory> {
  return call("/v1/seller/inventory", { token });
}

/**
 * POST /v1/seller/products/{id}/adjust-stock — one manual,
 * audited stock move. The API validates the delta and reason,
 * refuses a move below zero, and returns the audit row.
 */
export function adjustStock(
  token: string,
  productId: string,
  input: { delta: number; reason: string; note?: string }
): Promise<AdjustStockResult> {
  return call(`/v1/seller/products/${encodeURIComponent(productId)}/adjust-stock`, {
    method: "POST",
    token,
    body: input,
  });
}

/** GET /v1/seller/products/{id}/stock-history — the audit trail, newest first. */
export function getStockHistory(
  token: string,
  productId: string,
  params?: { page?: number; per_page?: number }
): Promise<StockHistory> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.per_page) search.set("per_page", String(params.per_page));
  const qs = search.toString();
  return call(
    `/v1/seller/products/${encodeURIComponent(productId)}/stock-history${qs ? `?${qs}` : ""}`,
    { token }
  );
}

/**
 * PUT /v1/seller/products/{id}/low-stock-threshold — set the
 * product's warning level, or clear it (null) back to the
 * platform default.
 */
export function setLowStockThreshold(
  token: string,
  productId: string,
  threshold: number | null
): Promise<Product> {
  return call(
    `/v1/seller/products/${encodeURIComponent(productId)}/low-stock-threshold`,
    { method: "PUT", token, body: { threshold } }
  );
}

// ---------------------------------------------------------------------------
// Wave 33 — product variants. A variant is priced as base +
// delta (the API refuses any combination whose final price
// would not be positive) and stocked independently: while a
// product has active variants, its stock lives on them.
// Deactivation is the only delete — the row (and the order
// history pointing at it) stays.
// ---------------------------------------------------------------------------

/** GET /v1/seller/products/{id}/variants — all variants, inactive included. */
export function listSellerVariants(
  token: string,
  productId: string
): Promise<SellerVariant[]> {
  return call(
    `/v1/seller/products/${encodeURIComponent(productId)}/variants`,
    { token }
  );
}

/** POST /v1/seller/products/{id}/variants — create one variant. */
export function createVariant(
  token: string,
  productId: string,
  input: {
    name: string;
    sku?: string;
    /** Difference against the base price, in poisha (may be negative). */
    price_delta_poisha?: number;
    /** Starting stock; writes no audit row, like product creation. */
    stock?: number;
    sort?: number;
  }
): Promise<SellerVariant> {
  return call(`/v1/seller/products/${encodeURIComponent(productId)}/variants`, {
    method: "POST",
    token,
    body: input,
  });
}

/** PATCH /v1/seller/products/{id}/variants/{variantId} — edit a variant. */
export function updateVariant(
  token: string,
  productId: string,
  variantId: string,
  patch: {
    name?: string;
    sku?: string;
    price_delta_poisha?: number;
    is_active?: boolean;
    sort?: number;
  }
): Promise<SellerVariant> {
  return call(
    `/v1/seller/products/${encodeURIComponent(productId)}/variants/${encodeURIComponent(variantId)}`,
    { method: "PATCH", token, body: patch }
  );
}

/**
 * DELETE /v1/seller/products/{id}/variants/{variantId} —
 * deactivate a variant (soft delete; the row stays for order
 * history, and a PATCH with is_active reactivates it).
 */
export function deactivateVariant(
  token: string,
  productId: string,
  variantId: string
): Promise<SellerVariant> {
  return call(
    `/v1/seller/products/${encodeURIComponent(productId)}/variants/${encodeURIComponent(variantId)}`,
    { method: "DELETE", token }
  );
}

/**
 * POST /v1/seller/products/{id}/variants/{variantId}/adjust-stock —
 * one manual, audited stock move on the VARIANT (same reason
 * vocabulary and below-zero refusal as product adjust-stock).
 */
export function adjustVariantStock(
  token: string,
  productId: string,
  variantId: string,
  input: { delta: number; reason: string; note?: string }
): Promise<VariantAdjustStockResult> {
  return call(
    `/v1/seller/products/${encodeURIComponent(productId)}/variants/${encodeURIComponent(variantId)}/adjust-stock`,
    { method: "POST", token, body: input }
  );
}

// ---------------------------------------------------------------------------
// Wave 26 — sponsored product promotions. A promotion is prepaid
// from the seller's earnings balance (there is no other way to
// pay), runs a whole number of days, and while live the product
// sorts first in the default listings carrying the স্পন্সরড
// badge. Cancelling stops the placement immediately and refunds
// NOTHING — the charge stands; the UI says so before purchase.
// ---------------------------------------------------------------------------

/** The public promotion policy (GET /v1/promotions/policy). */
export interface PromotionPolicy {
  price_per_day_poisha: number;
  max_days: number;
  currency_note: string;
}

/** One promotion as the seller sees it (list + cancel views). */
export interface SellerPromotion {
  id: string;
  product_id: string;
  product_title: string;
  store_id: string;
  starts_at: string;
  ends_at: string;
  days: number;
  cost_poisha: number;
  /** active | cancelled — expiry is read off display_status. */
  status: string;
  /** active (live now) | expired | cancelled — API-derived. */
  display_status: string;
  created_at: string;
}

/** The purchase receipt (POST /v1/seller/products/{id}/promote). */
export interface PromoteResult {
  promotion: {
    id: string;
    product_id: string;
    store_id: string;
    seller_user_id: string;
    starts_at: string;
    ends_at: string;
    days: number;
    cost_poisha: number;
    status: string;
    created_at: string;
  };
  cost_poisha: number;
  available_after_poisha: number;
}

/** Bangla-first label for a promotion's display status. */
export function promotionStatusLabel(displayStatus: string): string {
  switch (displayStatus) {
    case "active":
      return "সক্রিয় — চলছে";
    case "expired":
      return "মেয়াদ শেষ";
    case "cancelled":
      return "বাতিল করা হয়েছে";
    default:
      return displayStatus;
  }
}

/** GET /v1/promotions/policy — the current per-day price + cap. */
export function getPromotionPolicy(): Promise<PromotionPolicy> {
  return call("/v1/promotions/policy");
}

/**
 * POST /v1/seller/products/{id}/promote — buy `days` of
 * sponsorship for an own active product, prepaid from the
 * earnings balance. 400 when the balance cannot cover it,
 * 409 while another promotion for the product is live.
 */
export function promoteProduct(
  token: string,
  productId: string,
  days: number
): Promise<PromoteResult> {
  return call(`/v1/seller/products/${encodeURIComponent(productId)}/promote`, {
    method: "POST",
    token,
    body: { days },
  });
}

/** GET /v1/seller/promotions — the caller's promotions, newest first. */
export function listMyPromotions(
  token: string
): Promise<{ items: SellerPromotion[] }> {
  return call("/v1/seller/promotions", { token });
}

/**
 * POST /v1/seller/promotions/{id}/cancel — stop a live
 * promotion now. The charge is NOT refunded.
 */
export function cancelPromotion(
  token: string,
  promotionId: string
): Promise<SellerPromotion> {
  return call(
    `/v1/seller/promotions/${encodeURIComponent(promotionId)}/cancel`,
    { method: "POST", token }
  );
}

// ---------------------------------------------------------------------------
// Wave 36 — seller subscription plans. A plan is prepaid from
// the earnings balance for a 30-day period (no separate
// payment), discounts the store's checkout commission, and
// raises its product cap. Subscribing and cancelling renewal
// are owner-only on the API; managers may view.
// ---------------------------------------------------------------------------

/** One plan in the catalogue (GET /v1/seller/subscription/plans). */
export interface SubscriptionPlan {
  /** free | pro | business */
  key: string;
  /** Poisha per 30-day period (0 on free). */
  price_poisha: number;
  /** Basis points off the store's commission rate. */
  commission_discount_bps: number;
  /** Max products for a store on this plan; a huge sentinel = unlimited. */
  product_cap: number;
  period_days: number;
}

/** A store's subscription as the API reports it (effective plan). */
export interface SubscriptionView {
  store_id: string;
  /** The plan whose benefits apply right now. */
  plan: string;
  /** Stored status: active | cancelled | expired | free (no row). */
  status: string;
  started_at: string | null;
  expires_at: string | null;
  auto_renew: boolean;
  commission_discount_bps: number;
  product_cap: number;
  price_poisha: number;
}

/** The subscribe receipt: the new view + what was charged. */
export interface SubscribeResult {
  subscription: SubscriptionView;
  charged_poisha: number;
  available_after_poisha: number;
}

/** Bangla label for a subscription plan key (Wave 36). */
export function planLabel(plan: string): string {
  switch (plan) {
    case "pro":
      return "প্রো — Pro";
    case "business":
      return "বিজনেস — Business";
    case "free":
      return "ফ্রি — Free";
    default:
      return plan;
  }
}

/** Is this product cap the unlimited sentinel (business plan)? */
export function isUnlimitedCap(cap: number): boolean {
  return cap >= Number.MAX_SAFE_INTEGER;
}

export function getSubscriptionPlans(
  token: string
): Promise<{ items: SubscriptionPlan[] }> {
  return call("/v1/seller/subscription/plans", { token });
}

export function getMySubscription(
  token: string,
  storeId?: string
): Promise<SubscriptionView> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/subscription${query}`, { token });
}

export function subscribePlan(
  token: string,
  plan: string,
  storeId?: string
): Promise<SubscribeResult> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/subscription${query}`, {
    method: "POST",
    token,
    body: { plan },
  });
}

export function cancelSubscription(
  token: string,
  storeId?: string
): Promise<SubscriptionView> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/subscription/cancel${query}`, {
    method: "POST",
    token,
  });
}

// ---------------------------------------------------------------------------
// Wave 37 — third-party / mobile API keys. A key acts as its
// owner, narrowed by scopes; only its hash is stored, so the
// full key exists ONLY in the create response — the list and
// revoke calls below can never return it. Key management is
// JWT-only on the API (a key cannot manage keys).
// ---------------------------------------------------------------------------

/** One API key as its owner may see it (GET /v1/api-keys). */
export interface ApiKeyView {
  id: string;
  name: string;
  /** First 12 characters of the full key — display only. */
  key_prefix: string;
  /** Canonical scope set: ["read"] or ["read", "write"]. */
  scopes: string[];
  /** active | revoked | expired (derived on the API). */
  status: string;
  last_used_at: string | null;
  expires_at: string | null;
  created_at: string;
}

/** The create response: the key view PLUS the full key, once. */
export interface CreatedApiKey extends ApiKeyView {
  /** The full key — shown once; it can never be read back. */
  key: string;
}

/** Bangla label for an API key status (Wave 37). */
export function apiKeyStatusLabel(status: string): string {
  switch (status) {
    case "active":
      return "সক্রিয় — Active";
    case "revoked":
      return "বাতিল করা — Revoked";
    case "expired":
      return "মেয়াদ শেষ — Expired";
    default:
      return status;
  }
}

/** GET /v1/api-keys — my keys (metadata + prefixes only). */
export function listApiKeys(token: string): Promise<{ items: ApiKeyView[] }> {
  return call("/v1/api-keys", { token });
}

/** POST /v1/api-keys — mint a key; the response carries it once. */
export function createApiKey(
  token: string,
  name: string,
  scopes: string[],
  expiresInDays?: number | null
): Promise<CreatedApiKey> {
  return call("/v1/api-keys", {
    method: "POST",
    token,
    body: { name, scopes, expires_in_days: expiresInDays ?? null },
  });
}

/** DELETE /v1/api-keys/{id} — revoke a key (idempotent). */
export function revokeApiKey(token: string, id: string): Promise<ApiKeyView> {
  return call(`/v1/api-keys/${encodeURIComponent(id)}`, {
    method: "DELETE",
    token,
  });
}

// ---------------------------------------------------------------------------
// Wave 10 — platform admin. Every call needs an admin token; the API
// answers 403 for everyone else (the pages also gate on /v1/auth/me).
// ---------------------------------------------------------------------------

/**
 * Platform metrics (GET /v1/admin/overview). GMV is the
 * canonical Wave 27 figure — goods − discount + delivery
 * over non-cancelled sub-orders; commission is earned on
 * DELIVERED sub-orders only (the seller-earnings
 * definition). The field was `gmv_goods_poisha` (a
 * pre-Wave-27 goods-only sum) until the overview remake.
 */
export interface AdminOverview {
  users: number;
  stores: number;
  products: number;
  orders: number;
  gmv_poisha: number;
  commission_earned_poisha: number;
  payouts_pending: { count: number; amount_poisha: number };
  payments_pending_count: number;
}

/**
 * A store in the admin list (admin stores remake): identity,
 * verification tier + effective plan, the decision aggregates
 * (products, followers, orders, delivered GMV, pending-payout
 * exposure, open returns) and the suspension metadata. The
 * owner's phone is MASKED — the pre-remake list carried the
 * full number; no admin store response carries it now.
 */
export interface AdminStore {
  id: string;
  owner_user_id: string;
  owner_name: string | null;
  /** The store owner's phone, masked (e.g. 017****222). */
  owner_phone_masked: string;
  slug: string;
  name: string;
  description: string | null;
  /** active | suspended */
  status: string;
  /** unverified | basic | verified */
  verified_tier: string;
  /** The EFFECTIVE plan: the live subscription's plan, else free. */
  plan: string;
  product_count: number;
  /** The store's logo URL (Wave 51 ext); null when unset. */
  logo_url: string | null;
  /** The store's follower count (Wave 54). */
  follower_count: number;
  order_count: number;
  /** SUM(goods − discount + delivery) over delivered sub-orders. */
  delivered_gmv_poisha: number;
  /** Payouts in `requested` — still the platform's decision. */
  pending_payout_count: number;
  pending_payout_poisha: number;
  /** Return requests in requested | approved. */
  open_returns_count: number;
  /** The admin's reason for the current suspension; null while active. */
  suspension_note: string | null;
  /** When the status last changed; null when unprovable (pre-remake). */
  status_changed_at: string | null;
  created_at: string;
}

/** Whole-queue store counts (never the filtered page). */
export interface AdminStoreSummary {
  total: number;
  active: number;
  suspended: number;
  unverified: number;
  basic: number;
  verified: number;
}

export interface AdminStoreList {
  items: AdminStore[];
  total: number;
  page: number;
  limit: number;
  summary: AdminStoreSummary;
}

/** Sort orders the admin store queue accepts. */
export type AdminStoreSort =
  | "newest"
  | "oldest"
  | "name_asc"
  | "gmv_desc"
  | "followers_desc";

/** One of a store owner's stores, on the admin store detail. */
export interface AdminOwnerStoreSummary {
  store_id: string;
  store_slug: string;
  store_name: string;
  /** active | suspended */
  status: string;
  tier: string;
  /** none | pending | approved | rejected */
  verification_status: string;
}

/**
 * GET /v1/admin/stores/{id} (admin stores remake): the queue
 * row plus the subscription view, canonical earnings, returns
 * exposure, verification summary, the owner's other stores
 * (with their statuses), and the store's audit history. The
 * owner phone stays masked even here.
 */
export interface AdminStoreDetail extends AdminStore {
  subscription: SubscriptionView;
  earnings: Earnings;
  returns_exposure: PayoutReturnsExposure;
  verification: SellerVerification;
  owner_stores: AdminOwnerStoreSummary[];
  audit_history: AdminAuditEntry[];
}

/** Sort orders the admin payout queue accepts. */
export type AdminPayoutSort = "newest" | "oldest" | "amount_desc" | "amount_asc";

/**
 * A payout in the admin queue (admin payouts remake): the
 * payout itself plus store context, MASKED identifiers
 * (full values live only in the detail), the store's
 * suspension/KYC state, and — for in-flight payouts — the
 * store's coverage at read time.
 */
export interface AdminPayout {
  id: string;
  store_id: string;
  amount_poisha: number;
  /** bkash | nagad | bank */
  method: string;
  account_name: string;
  /** requested | approved | paid | rejected */
  status: string;
  note: string | null;
  created_at: string;
  processed_at: string | null;
  approved_at: string | null;
  paid_at: string | null;
  rejected_at: string | null;
  payment_reference: string | null;
  idempotency_key: string | null;
  store_name: string;
  /** The store owner's phone, masked (Wave 28 canon). */
  owner_phone_masked: string;
  /** The destination account number, masked to its last
   * four characters. */
  account_number_masked: string;
  /** The admin who approved / paid / rejected, when known. */
  approved_by_user_id: string | null;
  paid_by_user_id: string | null;
  rejected_by_user_id: string | null;
  /** active | suspended */
  store_status: string;
  /** unverified | basic | full */
  store_verified_tier: string;
  /**
   * The store's unclamped available balance (earned − paid
   * out − pending − charges) at read time — only for
   * `requested` / `approved` rows; null for terminal ones.
   * STORE-level: it covers all of the store's in-flight
   * payouts together, not this row alone.
   */
  coverage_unclamped_poisha: number | null;
  /** `coverage_unclamped_poisha >= 0`, same nullability. */
  covered: boolean | null;
  /** Another in-flight payout for the same store and the
   * same amount exists (a possible duplicate — inspect the
   * detail before paying twice). */
  possible_duplicate: boolean;
}

/** One lifecycle bucket of the whole-queue summary. */
export interface PayoutStatusBucket {
  count: number;
  amount_poisha: number;
  /** Seconds since the bucket's oldest payout was filed;
   * null when the bucket is empty. */
  oldest_age_secs: number | null;
}

/**
 * The payout queue by status, over the WHOLE queue (never
 * the filtered page). `paid` / `rejected` are lifetime
 * totals; their age is informational only.
 */
export interface PayoutStatusSummary {
  requested: PayoutStatusBucket;
  approved: PayoutStatusBucket;
  paid: PayoutStatusBucket;
  rejected: PayoutStatusBucket;
}

export interface AdminPayoutList {
  items: AdminPayout[];
  total: number;
  page: number;
  limit: number;
  summary: PayoutStatusSummary;
}

/** Money still at risk from returns (payout detail). */
export interface PayoutReturnsExposure {
  in_flight_count: number;
  at_risk_payout_poisha: number;
  received_refund_pending_count: number;
  received_refund_pending_poisha: number;
}

/** One seller charge line (payout detail): what was taken
 * from the seller's balance outside payouts, and why. */
export interface SellerChargeView {
  id: string;
  kind: string;
  amount_poisha: number;
  label: string;
  caption: string | null;
  created_at: string;
}

/**
 * The payout detail (GET /v1/admin/payouts/{id}): the
 * queue row plus the full destination, the earnings behind
 * the amount, and everything a decision needs. An
 * ADVISORY snapshot — the transition re-checks remain the
 * authority.
 */
export interface AdminPayoutDetail extends AdminPayout {
  /** Full values — this response only. */
  owner_phone: string;
  account_number: string;
  store: { slug: string; status: string; verified_tier: string };
  earnings: Earnings;
  unclamped_available_poisha: number;
  covered: boolean;
  returns_exposure: PayoutReturnsExposure;
  charges_recent: SellerChargeView[];
  charges_total_poisha: number;
  charges_count: number;
  verification: SellerVerification;
  current_account: PayoutAccount | null;
  /** The store's current account differs from this
   * payout's snapshot (or is gone). Payouts always pay
   * their snapshot — this only warns. */
  account_diverged: boolean;
  store_payout_history: AdminPayout[];
  audit_entries: AdminAuditEntry[];
  duplicate_candidate_ids: string[];
}

/**
 * The structured details of a coverage refusal (409): the
 * earnings picture at decision time, computed by the API
 * inside the transition transaction.
 */
export interface PayoutCoverageDetails {
  kind: "payout_coverage";
  payout_id: string;
  store_id: string;
  amount_poisha: number;
  earned_poisha: number;
  paid_out_poisha: number;
  pending_poisha: number;
  charges_total_poisha: number;
  available_unclamped_poisha: number;
  shortfall_poisha: number;
}

/** Narrow an unknown error to a coverage refusal. */
export function isPayoutCoverage(err: unknown): err is ApiCallError & { details: PayoutCoverageDetails } {
  if (!(err instanceof ApiCallError)) return false;
  const details = err.details as PayoutCoverageDetails | undefined;
  return (
    err.status === 409 &&
    typeof details === "object" &&
    details !== null &&
    details.kind === "payout_coverage"
  );
}

/**
 * A user in the admin list (admin users remake). The phone
 * is MASKED server-side and the full number never leaves
 * the API on this surface: the account phone is the login
 * credential itself, and no admin decision here is executed
 * by phone (the flag toggle takes the user id). Roles are
 * derived, never a single fiction: `is_admin` is the
 * platform flag, `role` the stored buyer/seller marker,
 * `store_count` whether they sell — one user can be all
 * three at once.
 */
export interface AdminUser {
  id: string;
  phone_masked: string;
  name: string | null;
  /** buyer | seller (the stored marker) */
  role: string;
  is_admin: boolean;
  store_count: number;
  order_count: number;
  /** low | medium | high — the Wave 17 shield's level */
  risk_level: string;
  /** True when the shield forces a COD advance on this buyer. */
  requires_advance: boolean;
  created_at: string;
}

/** Whole-queue user counts (never filter-shaped). */
export interface AdminUserSummary {
  total_users: number;
  admins: number;
  store_owners: number;
  new_today: number;
  new_last_7d: number;
  /** Buyers the Wave 17 shield currently forces an advance on. */
  risk_requires_advance: number;
}

export interface AdminUserList {
  items: AdminUser[];
  total: number;
  page: number;
  limit: number;
  summary: AdminUserSummary;
}

/** Sort orders the admin user queue accepts. */
export type AdminUserSort = "newest" | "oldest";

/** The buyer's activity block on the admin user detail. */
export interface AdminUserActivity {
  orders_total: number;
  orders_cancelled: number;
  sub_orders: number;
  /** W27 GMV over non-cancelled sub-orders, in poisha. */
  spend_gmv_poisha: number;
  /** W27 GMV over delivered sub-orders only, in poisha. */
  delivered_spend_poisha: number;
}

/** The Wave 17 shield's inputs + verdict for one buyer. */
export interface AdminUserRisk {
  total_orders: number;
  delivered: number;
  returned_rto: number;
  buyer_cancelled: number;
  /** low | medium | high */
  risk_level: string;
  requires_advance: boolean;
  return_rate_bps: number;
}

/** API-key counts by derived status — never key material. */
export interface AdminUserApiKeys {
  total: number;
  active: number;
  expired: number;
  revoked: number;
  last_used_at: string | null;
}

export interface AdminUserNotifications {
  total: number;
  unread: number;
}

export interface AdminUserAddresses {
  count: number;
  has_default: boolean;
}

export interface AdminUserEngagement {
  wishlist_count: number;
  reviews_count: number;
  questions_count: number;
  unanswered_questions: number;
}

/** One owned store on the admin user detail. */
export interface AdminUserStoreSummary {
  store_id: string;
  store_slug: string;
  store_name: string;
  /** active | suspended */
  status: string;
  /** unverified | basic | verified */
  tier: string;
  verification_status: string;
  /** Effective plan (free unless a subscription is live). */
  plan: string;
}

/** One store the user is a member of (manager/staff). */
export interface AdminUserMembership {
  store_id: string;
  store_slug: string;
  store_name: string;
  status: string;
  /** manager | staff */
  role: string;
}

/** GET /v1/admin/users/{id} — the queue row plus its blocks. */
export interface AdminUserDetail extends AdminUser {
  activity: AdminUserActivity;
  risk: AdminUserRisk;
  loyalty: {
    available_points: number;
    lifetime_earned: number;
    lifetime_redeemed: number;
  };
  api_keys: AdminUserApiKeys;
  notifications: AdminUserNotifications;
  addresses: AdminUserAddresses;
  engagement: AdminUserEngagement;
  stores_owned: AdminUserStoreSummary[];
  memberships: AdminUserMembership[];
  audit_entries: AdminAuditEntry[];
}

/** Bangla label for the stored buyer/seller marker (display only). */
export function userRoleLabel(role: string): string {
  switch (role) {
    case "seller":
      return "বিক্রেতা — Seller";
    default:
      return "ক্রেতা — Buyer";
  }
}

/** Effective platform settings (GET /v1/admin/settings): the values
 * checkout and payout creation actually use, after overrides. */
export interface AdminSettings {
  commission_bps: number;
  min_payout_poisha: number;
  /** COD advance rate in basis points (Wave 17). */
  advance_percent_bps: number;
  /** COD advance threshold in poisha; 0 disables it (Wave 17). */
  advance_threshold_poisha: number;
  /**
   * KYC payout gate (Wave 21): when true, a store must hold at
   * least the basic verification tier to request a payout.
   */
  kyc_payout_gate: boolean;
  /**
   * Per-day sponsored-promotion price in poisha (Wave 26) —
   * the effective value new promotions are charged at.
   */
  promotion_price_per_day_poisha: number;
  /** Pro plan price in poisha per period (Wave 36). */
  subscription_price_pro_poisha: number;
  /** Business plan price in poisha per period (Wave 36). */
  subscription_price_business_poisha: number;
  /** Free-plan product cap (Wave 36); 0 freezes free-plan creation. */
  plan_free_product_cap: number;
  /** Per-product image cap (Wave 51 extension). */
  media_max_images_per_product: number;
  /** Per-store media quota in megabytes (Wave 51 extension). */
  media_store_quota_mb: number;
  /** Inside Dhaka delivery-time estimate (Wave 54): [earliest, latest] days. */
  delivery_days_inside_dhaka: [number, number];
  /** Dhaka suburb delivery-time estimate (Wave 54): [earliest, latest] days. */
  delivery_days_dhaka_suburb: [number, number];
  /** Outside Dhaka delivery-time estimate (Wave 54): [earliest, latest] days. */
  delivery_days_outside_dhaka: [number, number];
  /** Fulfillment confirm SLA in hours (Wave 40 key, settings-remake exposed). */
  fulfillment_confirm_sla_hours: number;
  /** Fulfillment ship SLA in hours (Wave 40 key, settings-remake exposed). */
  fulfillment_ship_sla_hours: number;
  /** Admin shipments aged threshold for `created`, hours. */
  shipment_aged_created_hours: number;
  /** Admin shipments aged threshold for `picked_up`, hours. */
  shipment_aged_picked_up_hours: number;
  /** Admin shipments aged threshold for `in_transit`, hours. */
  shipment_aged_in_transit_hours: number;
  /** Admin shipments aged threshold for `out_for_delivery`, hours. */
  shipment_aged_out_for_delivery_hours: number;
  /** Admin shipments aged threshold for `partial_delivered`, hours. */
  shipment_aged_partial_delivered_hours: number;
  /** Admin shipments aged threshold for `return_in_transit`, hours. */
  shipment_aged_return_in_transit_hours: number;
  /** Admin shipments aged threshold for `unknown`, hours. */
  shipment_aged_unknown_hours: number;
  /** Default gift-card validity in days (Wave 60 key, settings-remake exposed). */
  gift_card_default_validity_days: number;
  platform_name: string;
  /**
   * Per-field source (admin settings remake): "stored" when a
   * valid platform_settings row drives the value, "default"
   * when it falls back to the startup value or built-in
   * constant.
   */
  sources: AdminSettingsSources;
}

/** The source map of {@link AdminSettings} — one entry per tunable field. */
export interface AdminSettingsSources {
  commission_bps: string;
  min_payout_poisha: string;
  advance_percent_bps: string;
  advance_threshold_poisha: string;
  kyc_payout_gate: string;
  promotion_price_per_day_poisha: string;
  subscription_price_pro_poisha: string;
  subscription_price_business_poisha: string;
  plan_free_product_cap: string;
  media_max_images_per_product: string;
  media_store_quota_mb: string;
  delivery_days_inside_dhaka: string;
  delivery_days_dhaka_suburb: string;
  delivery_days_outside_dhaka: string;
  fulfillment_confirm_sla_hours: string;
  fulfillment_ship_sla_hours: string;
  shipment_aged_created_hours: string;
  shipment_aged_picked_up_hours: string;
  shipment_aged_in_transit_hours: string;
  shipment_aged_out_for_delivery_hours: string;
  shipment_aged_partial_delivered_hours: string;
  shipment_aged_return_in_transit_hours: string;
  shipment_aged_unknown_hours: string;
  gift_card_default_validity_days: string;
}

/** GET /v1/admin/overview — platform metrics for the stat cards. */
export function getAdminOverview(token: string): Promise<AdminOverview> {
  return call("/v1/admin/overview", { token });
}

/** GET /v1/admin/stores — the store queue: search, status /
 * tier filters, sort, pagination, whole-queue summary. */
export function listAdminStores(
  token: string,
  params?: {
    q?: string;
    status?: string;
    tier?: string;
    sort?: AdminStoreSort;
    page?: number;
    limit?: number;
  }
): Promise<AdminStoreList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.status) search.set("status", params.status);
  if (params?.tier) search.set("tier", params.tier);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/stores${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/stores/{id} — one store's decision detail. */
export function getAdminStoreDetail(
  token: string,
  storeId: string
): Promise<AdminStoreDetail> {
  return call(`/v1/admin/stores/${encodeURIComponent(storeId)}`, { token });
}

/**
 * PATCH /v1/admin/stores/{id}/status — suspend or reactivate a
 * store. Suspension hides its products publicly and blocks its
 * checkouts (409); it deletes nothing. Suspending REQUIRES a
 * note (the seller sees it on their dashboard and in the
 * notice); a transition to the current status is a 409.
 */
export function setAdminStoreStatus(
  token: string,
  storeId: string,
  status: "active" | "suspended",
  note?: string
): Promise<Store> {
  return call(`/v1/admin/stores/${encodeURIComponent(storeId)}/status`, {
    method: "PATCH",
    token,
    body: note ? { status, note } : { status },
  });
}

/** Sort orders for the admin order queue (admin orders remake). */
export type AdminOrderSort =
  | "newest"
  | "oldest"
  | "amount_desc"
  | "amount_asc";

/**
 * One store's slice of an order in the admin queue: which
 * store, which pipeline status, how much goods money.
 */
export interface AdminOrderSubOrder {
  id: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  status: string;
  goods_subtotal_poisha: number;
}

/**
 * An order in the admin list (admin orders remake): triage
 * fields only, with the delivery phone MASKED — the
 * pre-remake list carried the buyer's full order view (full
 * delivery phone, address and note) on every row; the full
 * delivery block now lives in the detail only
 * (AdminOrderDetail). Money fields are the stored checkout
 * snapshots under the buyer view's names.
 */
export interface AdminOrder {
  id: string;
  /** placed | cancelled — the write-once parent status. */
  status: string;
  payment_method: string;
  payment_status: string;
  advance_required_poisha: number;
  advance_paid_poisha: number;
  /**
   * CR-15 degradation: an advance was required, none could
   * be collected, and the order proceeded as plain COD.
   */
  advance_unfulfilled: boolean;
  delivery_name: string;
  /** The delivery phone, masked (e.g. 017****678). */
  delivery_phone_masked: string;
  delivery_zone: string;
  delivery_district: string | null;
  goods_total_poisha: number;
  discount_total_poisha: number;
  loyalty_discount_poisha: number;
  gift_card_discount_poisha: number;
  delivery_total_poisha: number;
  grand_total_poisha: number;
  created_at: string;
  sub_orders: AdminOrderSubOrder[];
}

/**
 * Whole-queue order summary for the list header —
 * deliberately UNFILTERED (it describes the platform, not
 * the page), with the advance populations and today
 * figures on the overview metrics' own definitions.
 */
export interface AdminOrderSummary {
  total: number;
  placed: number;
  cancelled: number;
  payment_pending: number;
  payment_paid: number;
  payment_failed: number;
  payment_refunded: number;
  payment_pay_on_delivery: number;
  payment_advance_pending: number;
  payment_advance_paid: number;
  /** advance_pending and not cancelled (metrics block). */
  advance_pending_count: number;
  /** Advance money still to collect over that population. */
  advance_outstanding_poisha: number;
  /** The CR-15 degraded population (metrics block). */
  advance_unfulfilled_count: number;
  advance_unfulfilled_poisha: number;
  /** Orders placed on the current Asia/Dhaka day. */
  orders_today: number;
  /** Today's GMV: goods − discount + delivery, non-cancelled. */
  gmv_today_poisha: number;
}

/** GET /v1/admin/orders response envelope. */
export interface AdminOrderList {
  items: AdminOrder[];
  total: number;
  page: number;
  limit: number;
  summary: AdminOrderSummary;
}

/** Sort orders the admin product queue accepts. */
export type AdminProductSort =
  | "newest"
  | "oldest"
  | "price_asc"
  | "price_desc"
  | "sold_desc"
  | "rating_desc";

/**
 * One product in the admin queue (admin products remake):
 * the shared product view plus the store it belongs to.
 * Products are public data — nothing here is masked, and
 * no seller phone is carried at all.
 */
export interface AdminProduct extends Product {
  store_name: string;
  /** active | suspended */
  store_status: string;
}

/** Whole-queue product counts (never the filtered page). */
export interface AdminProductSummary {
  total: number;
  draft: number;
  active: number;
  archived: number;
  /** Products the platform has taken down (any status). */
  taken_down: number;
  /** Active, visible products with no effective stock. */
  out_of_stock: number;
  /** Products with no image at all. */
  no_image: number;
}

/** GET /v1/admin/products response envelope. */
export interface AdminProductList {
  items: AdminProduct[];
  total: number;
  page: number;
  limit: number;
  summary: AdminProductSummary;
}

/** The store context on the admin product detail. */
export interface AdminProductStoreSummary {
  id: string;
  slug: string;
  name: string;
  /** active | suspended */
  status: string;
  /** unverified | basic | verified */
  verified_tier: string;
}

/** One variant on the admin product detail — ALL variants,
 * inactive included (the buyer picker shows active only). */
export interface AdminVariantView {
  id: string;
  name: string;
  sku: string | null;
  price_delta_poisha: number;
  /** Null when the composed price fails the domain rule. */
  final_price_poisha: number | null;
  stock: number;
  is_active: boolean;
  image_url: string | null;
}

/**
 * GET /v1/admin/products/{id} (admin products remake): the
 * queue row plus the store summary, the full gallery, ALL
 * variants, the sales block, and the product's audit
 * history (takedowns/restores target products, so the
 * history is real).
 */
export interface AdminProductDetail extends AdminProduct {
  store: AdminProductStoreSummary;
  images: GalleryImageView[];
  variants: AdminVariantView[];
  sales: {
    /** SUM of line totals over non-cancelled sub-orders —
     * ordered goods value from snapshots, NOT earnings. */
    goods_poisha: number;
    /** Units over the same non-cancelled population. */
    units_ordered: number;
  };
  audit_history: AdminAuditEntry[];
}

/**
 * GET /v1/admin/orders/{id} — the buyer's full order view
 * (items, timelines, the full delivery block) plus the
 * admin extras.
 */
export interface AdminOrderDetail extends Order {
  /** The buyer's account phone, masked. */
  buyer_phone_masked: string;
  /** Cash still due on delivery for COD orders (the receipt figure). */
  cod_amount_due_poisha: number;
}

/**
 * GET /v1/admin/orders — the oversight queue: search
 * (phone exact / order-id prefix / name / store),
 * status / payment-status / pipeline / store / advance
 * filters, sort, pagination, whole-queue summary.
 */
export function listAdminOrders(
  token: string,
  params?: {
    q?: string;
    status?: string;
    payment_status?: string;
    sub_status?: string;
    store_id?: string;
    advance_state?: string;
    sort?: AdminOrderSort;
    page?: number;
    limit?: number;
  }
): Promise<AdminOrderList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.status) search.set("status", params.status);
  if (params?.payment_status)
    search.set("payment_status", params.payment_status);
  if (params?.sub_status) search.set("sub_status", params.sub_status);
  if (params?.store_id) search.set("store_id", params.store_id);
  if (params?.advance_state)
    search.set("advance_state", params.advance_state);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/orders${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/orders/{id} — one order's admin detail. */
export function getAdminOrder(
  tok: string,
  orderId: string
): Promise<AdminOrderDetail> {
  return call(`/v1/admin/orders/${encodeURIComponent(orderId)}`, {
    token: tok,
  });
}

/**
 * GET /v1/admin/products — the cross-store catalogue queue:
 * search (title / store), status / store / source /
 * visibility / stock / image filters, sort, pagination,
 * whole-queue summary.
 */
export function listAdminProducts(
  token: string,
  params?: {
    q?: string;
    status?: string;
    store_id?: string;
    source?: string;
    visibility?: string;
    stock_state?: string;
    has_images?: string;
    sort?: AdminProductSort;
    page?: number;
    limit?: number;
  }
): Promise<AdminProductList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.status) search.set("status", params.status);
  if (params?.store_id) search.set("store_id", params.store_id);
  if (params?.source) search.set("source", params.source);
  if (params?.visibility) search.set("visibility", params.visibility);
  if (params?.stock_state) search.set("stock_state", params.stock_state);
  if (params?.has_images) search.set("has_images", params.has_images);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/products${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/products/{id} — one product's decision detail. */
export function getAdminProductDetail(
  token: string,
  productId: string
): Promise<AdminProductDetail> {
  return call(`/v1/admin/products/${encodeURIComponent(productId)}`, {
    token,
  });
}

/**
 * POST /v1/admin/products/{id}/takedown — take a product
 * down platform-wide. The reason is REQUIRED (the API
 * answers 400 without one): it is stored on the product,
 * written into the audit detail, shown to the seller on
 * their product list and quoted in the notice. A product
 * already taken down is a 409.
 */
export function takedownAdminProduct(
  token: string,
  productId: string,
  note: string
): Promise<Product> {
  return call(`/v1/admin/products/${encodeURIComponent(productId)}/takedown`, {
    method: "POST",
    token,
    body: { note },
  });
}

/**
 * POST /v1/admin/products/{id}/restore — lift a takedown.
 * A note is REQUIRED here too (unlike store reactivation):
 * it lands in the audit detail beside the original reason
 * and the original taker. Restore never changes the
 * seller's own status — the product returns to exactly
 * the state the seller chose. A product that stands is a
 * 409.
 */
export function restoreAdminProduct(
  token: string,
  productId: string,
  note: string
): Promise<Product> {
  return call(`/v1/admin/products/${encodeURIComponent(productId)}/restore`, {
    method: "POST",
    token,
    body: { note },
  });
}

/** Admin shipment queue sorts (admin shipments remake). */
export type AdminShipmentSort = "newest" | "oldest" | "stale_first" | "cod_desc";

/**
 * Display name for a shipment's courier: the manual
 * courier's canonical name when the row carries one,
 * else the API courier's brand name (the API stores
 * lowercase keys and has no display names of its own).
 */
export function courierDisplayName(
  courier: string,
  manualCourierName?: string | null
): string {
  if (manualCourierName) return manualCourierName;
  switch (courier) {
    case "steadfast":
      return "Steadfast";
    case "pathao":
      return "Pathao";
    case "redx":
      return "RedX";
    case "ecourier":
      return "eCourier";
    case "paperfly":
      return "Paperfly";
    case "manual":
      return "ম্যানুয়াল কুরিয়ার";
    default:
      return courier;
  }
}

/**
 * One row of the admin shipment queue. The recipient's
 * phone is MASKED here by design; the address and the
 * buyer's account phone never appear in the list.
 */
export interface AdminShipment {
  id: string;
  sub_order_id: string;
  order_id: string;
  store_id: string;
  store_name: string;
  store_slug: string;
  courier: string;
  manual_courier_name: string | null;
  consignment_id: string;
  tracking_code: string | null;
  manual_tracking_id: string | null;
  status: string;
  sub_order_status: string;
  cod_amount_poisha: number;
  delivery_name: string;
  delivery_phone_masked: string;
  delivery_zone: string;
  delivery_district: string | null;
  created_at: string;
  updated_at: string;
  last_polled_at: string | null;
  status_since: string;
  status_age_secs: number;
  aged: boolean;
  poll_overdue: boolean;
  unrefreshed: boolean;
  has_return_request: boolean;
}

export interface AdminShipmentStatusCounts {
  created: number;
  picked_up: number;
  in_transit: number;
  out_for_delivery: number;
  delivered: number;
  partial_delivered: number;
  return_in_transit: number;
  returned: number;
  cancelled: number;
  unknown: number;
}

export interface AdminShipmentAdvanceStranded {
  shipments: number;
  orders: number;
  advance_paid_poisha: number;
}

export interface AdminShipmentCourierRollup {
  courier: string;
  display_name: string | null;
  available: boolean;
  mode: string | null;
  reason: string | null;
  is_default: boolean;
  total: number;
  created: number;
  in_flight: number;
  delivered: number;
  partial_delivered: number;
  return_in_transit: number;
  returned: number;
  cancelled: number;
  unknown: number;
  non_terminal: number;
  cod_delivered_held_poisha: number;
  cod_in_flight_expected_poisha: number;
  dev_shipment_count: number;
  oldest_non_terminal_at: string | null;
}

export interface ShipmentAgedThresholds {
  created: number;
  picked_up: number;
  in_transit: number;
  out_for_delivery: number;
  partial_delivered: number;
  return_in_transit: number;
  unknown: number;
}

/**
 * The whole-queue summary riding the list response —
 * never shaped by the active filters. COD figures are
 * the stored booking snapshots; "delivered held" is an
 * unreconciled upper bound (no remittance ledger
 * exists), not money the platform has received.
 */
export interface AdminShipmentSummary {
  total: number;
  non_terminal: number;
  by_status: AdminShipmentStatusCounts;
  unrefreshed: number;
  poll_overdue: number;
  status_aged: number;
  cod_delivered_held_poisha: number;
  cod_delivered_over_7d_poisha: number;
  cod_delivered_over_30d_poisha: number;
  cod_in_flight_expected_poisha: number;
  cod_created_poisha: number;
  cod_partial_poisha: number;
  cod_unknown_poisha: number;
  advance_stranded: AdminShipmentAdvanceStranded;
  couriers_dev_mode: boolean;
  couriers: AdminShipmentCourierRollup[];
  aged_thresholds: ShipmentAgedThresholds;
}

export interface AdminShipmentList {
  items: AdminShipment[];
  total: number;
  page: number;
  limit: number;
  summary: AdminShipmentSummary;
}

export interface AdminShipmentItem {
  title_snapshot: string;
  variant_name: string | null;
  quantity: number;
  unit_price_poisha: number;
}

export interface AdminShipmentEvent {
  id: string;
  status: string;
  raw_status: string | null;
  source: string;
  at: string;
}

export interface AdminShipmentReturnRef {
  id: string;
  status: string;
  refund_status: string;
  refund_poisha: number | null;
}

/**
 * The admin shipment detail: the full delivery block is
 * present (a stuck delivery cannot be worked without
 * it); the buyer's ACCOUNT phone stays masked even here.
 */
export interface AdminShipmentDetail {
  id: string;
  sub_order_id: string;
  order_id: string;
  store_id: string;
  store_name: string;
  store_slug: string;
  courier: string;
  manual_courier_name: string | null;
  consignment_id: string;
  tracking_code: string | null;
  manual_tracking_id: string | null;
  status: string;
  note: string | null;
  sub_order_status: string;
  cod_amount_poisha: number;
  goods_subtotal_poisha: number;
  discount_poisha: number;
  delivery_charge_poisha: number;
  order_status: string;
  payment_method: string;
  payment_status: string;
  advance_required_poisha: number;
  advance_paid_poisha: number;
  grand_total_poisha: number;
  delivery_name: string;
  delivery_phone: string;
  delivery_address: string;
  delivery_zone: string;
  delivery_district: string | null;
  order_note: string | null;
  buyer_phone_masked: string;
  created_at: string;
  updated_at: string;
  last_polled_at: string | null;
  status_since: string;
  status_age_secs: number;
  aged: boolean;
  poll_overdue: boolean;
  unrefreshed: boolean;
  items: AdminShipmentItem[];
  events: AdminShipmentEvent[];
  timeline: TimelineEvent[];
  steps: TimelineStep[];
  return_request: AdminShipmentReturnRef | null;
  advance_stranded: boolean;
  audit_entries: AdminAuditEntry[];
}

export interface AdminShipmentRefresh {
  shipment: Shipment;
  /** "advanced" | "unchanged" — the shared core's outcome. */
  outcome: string;
}

/**
 * GET /v1/admin/shipments — the cross-courier oversight
 * queue: status / courier / store / work-queue filters,
 * phone-disciplined search, sort, pagination, and the
 * whole-queue summary (stuck counts, COD exposure,
 * per-courier rollup).
 */
export function listAdminShipments(
  token: string,
  params?: {
    q?: string;
    status?: string;
    courier?: string;
    store_id?: string;
    queue?: string;
    sort?: AdminShipmentSort;
    page?: number;
    limit?: number;
  }
): Promise<AdminShipmentList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.status) search.set("status", params.status);
  if (params?.courier) search.set("courier", params.courier);
  if (params?.store_id) search.set("store_id", params.store_id);
  if (params?.queue) search.set("queue", params.queue);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/shipments${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/shipments/{id} — one shipment's oversight detail. */
export function getAdminShipmentDetail(
  token: string,
  shipmentId: string
): Promise<AdminShipmentDetail> {
  return call(`/v1/admin/shipments/${encodeURIComponent(shipmentId)}`, {
    token,
  });
}

/**
 * POST /v1/admin/shipments/{id}/refresh — poll the
 * courier once for this parcel, through the SAME shared
 * core the worker poller runs. An advance is audited.
 * A manual shipment answers an honest "unchanged";
 * courier errors surface as errors, never as success.
 */
export function refreshAdminShipment(
  token: string,
  shipmentId: string
): Promise<AdminShipmentRefresh> {
  return call(`/v1/admin/shipments/${encodeURIComponent(shipmentId)}/refresh`, {
    method: "POST",
    token,
  });
}

/**
 * GET /v1/admin/sub-orders/{id}/invoice — the per-seller
 * legal invoice, admin read (the buyer/seller invoice
 * calls 403 for admins, so the admin detail uses this).
 */
export function getAdminInvoice(
  tok: string,
  subOrderId: string
): Promise<Invoice> {
  return call(
    `/v1/admin/sub-orders/${encodeURIComponent(subOrderId)}/invoice`,
    { token: tok }
  );
}

/**
 * GET /v1/admin/payouts — the processing queue: status
 * filter, search (store / phone / account substring, or an
 * idempotency key), sort, and the whole-queue summary.
 */
export function listAdminPayouts(
  token: string,
  params?: {
    status?: string;
    q?: string;
    sort?: AdminPayoutSort;
    page?: number;
    limit?: number;
  }
): Promise<AdminPayoutList> {
  const search = new URLSearchParams();
  if (params?.status) search.set("status", params.status);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/payouts${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/payouts/{id} — the decision-ready detail. */
export function getAdminPayout(
  token: string,
  payoutId: string
): Promise<AdminPayoutDetail> {
  return call(`/v1/admin/payouts/${encodeURIComponent(payoutId)}`, { token });
}

/** POST /v1/admin/payouts/{id}/approve — requested -> approved. */
export function approvePayout(token: string, payoutId: string): Promise<Payout> {
  return call(`/v1/admin/payouts/${encodeURIComponent(payoutId)}/approve`, {
    method: "POST",
    token,
  });
}

/**
 * POST /v1/admin/payouts/{id}/reject — -> rejected. The
 * reason is REQUIRED (the API answers 400 without one): it
 * is stored on the payout, shown to the seller, and sent
 * in the rejection notice.
 */
export function rejectPayout(
  token: string,
  payoutId: string,
  note: string
): Promise<Payout> {
  return call(`/v1/admin/payouts/${encodeURIComponent(payoutId)}/reject`, {
    method: "POST",
    token,
    body: { note },
  });
}

/**
 * POST /v1/admin/payouts/{id}/mark-paid — approved ->
 * paid. The payment reference is REQUIRED (the API answers
 * 400 without one): it is recorded on the payout and sent
 * to the seller in the paid notice.
 */
export function markPayoutPaid(
  token: string,
  payoutId: string,
  paymentReference: string
): Promise<Payout> {
  return call(`/v1/admin/payouts/${encodeURIComponent(payoutId)}/mark-paid`, {
    method: "POST",
    token,
    body: { payment_reference: paymentReference },
  });
}

/** GET /v1/admin/users — the user queue: phone-discipline
 * search (exact phone in any typed form, or a user-id
 * prefix — never a substring), role / admin-flag /
 * store-ownership / risk filters, sort, pagination, and
 * the whole-queue summary. */
export function listAdminUsers(
  token: string,
  params?: {
    q?: string;
    role?: string;
    is_admin?: string;
    has_store?: string;
    risk?: string;
    sort?: AdminUserSort;
    page?: number;
    limit?: number;
  }
): Promise<AdminUserList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.role) search.set("role", params.role);
  if (params?.is_admin) search.set("is_admin", params.is_admin);
  if (params?.has_store) search.set("has_store", params.has_store);
  if (params?.risk) search.set("risk", params.risk);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/users${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/users/{id} — one user in full. */
export function getAdminUser(
  token: string,
  userId: string
): Promise<AdminUserDetail> {
  return call(`/v1/admin/users/${encodeURIComponent(userId)}`, { token });
}

/**
 * PATCH /v1/admin/users/{id} — set or clear ANOTHER user's admin
 * flag. The API refuses self-changes with a 400.
 */
export function setUserAdmin(
  token: string,
  userId: string,
  isAdmin: boolean
): Promise<User> {
  return call(`/v1/admin/users/${encodeURIComponent(userId)}`, {
    method: "PATCH",
    token,
    body: { is_admin: isAdmin },
  });
}

/** GET /v1/admin/settings — the effective platform settings. */
export function getAdminSettings(token: string): Promise<AdminSettings> {
  return call("/v1/admin/settings", { token });
}

// ---------------------------------------------------------------------------
// Wave 12 — Facebook Page link + post import
// ---------------------------------------------------------------------------

/**
 * The seller's Facebook status: whether a Page is linked (and
 * which), plus whether the platform's Meta app credentials exist.
 * The two are independent — a page can be linked long before the
 * Graph API can fetch from it.
 */
export interface FacebookStatus {
  linked: boolean;
  page_id: string | null;
  page_name: string | null;
  /** "configured" | "not_configured" */
  graph_api: string;
}

/** One pasted Facebook post, keyed by the id the seller gives it. */
export interface FbPostInput {
  source_ref: string;
  text: string;
}

/** One editable product draft parsed from a pasted post. */
export interface ImportDraft {
  source_ref: string;
  title: string;
  title_bn: string | null;
  description: string | null;
  price_poisha: number | null;
  weight_grams: number;
  stock: number;
  /** Photo URL lifted from the post text (Wave 51 ext). */
  image_url: string | null;
  valid: boolean;
  errors: string[];
}

/** One draft as sent to the import endpoint (price always set). */
export interface ImportDraftInput {
  source_ref: string;
  title: string;
  title_bn?: string;
  description?: string;
  price_poisha: number;
  weight_grams?: number;
  stock: number;
  /**
   * Photo URL to attach as the product's first image (Wave 51).
   * A bad URL never fails the import — the product is created
   * without the image.
   */
  image_url?: string;
}

/** One draft the import skipped, with the reason. */
export interface SkippedImport {
  source_ref: string;
  reason: string;
}

export interface ImportResult {
  created: Product[];
  skipped: SkippedImport[];
}

/** GET /v1/seller/facebook/status — link state + Graph API state. */
export function getFacebookStatus(token: string): Promise<FacebookStatus> {
  return call("/v1/seller/facebook/status", { token });
}

/** PUT /v1/seller/store/facebook — link (or re-link) the seller's Page. */
export function linkFacebookPage(
  token: string,
  pageId: string,
  pageName: string
): Promise<Store> {
  return call("/v1/seller/store/facebook", {
    method: "PUT",
    token,
    body: { page_id: pageId, page_name: pageName },
  });
}

/** DELETE /v1/seller/store/facebook — remove the Page link. */
export function unlinkFacebookPage(token: string): Promise<Store> {
  return call("/v1/seller/store/facebook", { method: "DELETE", token });
}

/**
 * POST /v1/seller/products/import-preview — parse pasted posts
 * into editable drafts. Writes nothing on the server.
 */
export function previewImport(
  token: string,
  posts: FbPostInput[]
): Promise<{ drafts: ImportDraft[] }> {
  return call("/v1/seller/products/import-preview", {
    method: "POST",
    token,
    body: { posts },
  });
}

/**
 * POST /v1/seller/products/import — create products from the
 * reviewed drafts. Invalid or already-imported drafts come back
 * in `skipped` with reasons; the rest are created.
 */
export function runImport(
  token: string,
  drafts: ImportDraftInput[]
): Promise<ImportResult> {
  return call("/v1/seller/products/import", {
    method: "POST",
    token,
    body: { drafts },
  });
}

/**
 * PUT /v1/admin/settings — store overrides. A stored commission
 * rate beats COMMISSION_RATE_BPS at checkout; a stored minimum
 * payout beats the built-in 500-taka floor for new requests.
 */
export function updateAdminSettings(
  token: string,
  patch: {
    commission_bps?: number;
    min_payout_poisha?: number;
    advance_percent_bps?: number;
    advance_threshold_poisha?: number;
    kyc_payout_gate?: boolean;
    promotion_price_per_day_poisha?: number;
    subscription_price_pro_poisha?: number;
    subscription_price_business_poisha?: number;
    plan_free_product_cap?: number;
    media_max_images_per_product?: number;
    media_store_quota_mb?: number;
    delivery_days_inside_dhaka?: [number, number];
    delivery_days_dhaka_suburb?: [number, number];
    delivery_days_outside_dhaka?: [number, number];
    fulfillment_confirm_sla_hours?: number;
    fulfillment_ship_sla_hours?: number;
    shipment_aged_created_hours?: number;
    shipment_aged_picked_up_hours?: number;
    shipment_aged_in_transit_hours?: number;
    shipment_aged_out_for_delivery_hours?: number;
    shipment_aged_partial_delivered_hours?: number;
    shipment_aged_return_in_transit_hours?: number;
    shipment_aged_unknown_hours?: number;
    gift_card_default_validity_days?: number;
  }
): Promise<AdminSettings> {
  return call("/v1/admin/settings", { method: "PUT", token, body: patch });
}

// ---------------------------------------------------------------------------
// Wave 21 — seller KYC & verification tiers
// ---------------------------------------------------------------------------

/**
 * The seller's own verification state (GET /v1/seller/store/
 * verification). `status` is none until the first application.
 * The NID appears ONLY masked — the API never echoes a full
 * NID back, not even to the seller who typed it.
 */
export interface SellerVerification {
  /** none | pending | approved | rejected */
  status: string;
  tier: VerificationTier;
  nid_masked: string | null;
  trade_license_number: string | null;
  document_url: string | null;
  /** The reviewer's reason, when the application was rejected. */
  reviewer_note: string | null;
  submitted_at: string | null;
  reviewed_at: string | null;
  /** Applicant name as on the NID (admin verifications remake). */
  applicant_name: string | null;
  /** Application version; decisions must present it back. */
  version: number | null;
}

/** What a seller submits to apply for verification. */
export interface SubmitVerificationInput {
  nid_number: string;
  trade_license_number?: string;
  document_url?: string;
  applicant_name?: string;
}

/**
 * One row of the admin review queue (GET /v1/admin/
 * verifications). Owner phone and NID are masked here too;
 * the full NID lives behind the separate audited full-view
 * call, and the trade license NUMBER rides that call as
 * well — the queue carries only its presence.
 */
export interface AdminVerification {
  store_id: string;
  store_slug: string;
  store_name: string;
  owner_phone_masked: string;
  /** pending | approved | rejected */
  status: string;
  tier: VerificationTier;
  nid_masked: string;
  has_trade_license: boolean;
  document_url: string | null;
  reviewer_note: string | null;
  submitted_at: string;
  reviewed_at: string | null;
  /** Application version — pass back as expected_version. */
  version: number;
  applicant_name: string | null;
  /** active | suspended */
  store_status: string;
  store_created_at: string;
  product_count: number;
  delivered_orders: number;
  delivered_gmv_poisha: number;
  returns_received: number;
  pending_payout_count: number;
  pending_payout_poisha: number;
  /** Other stores of a DIFFERENT owner with the same NID. */
  duplicate_nid_stores: number;
  duplicate_license_stores: number;
  prior_rejections: number;
}

/** Whole-queue per-status counts (never filter-shaped). */
export interface AdminVerificationSummary {
  pending: number;
  approved: number;
  rejected: number;
}

/** The queue envelope (admin verifications remake). */
export interface AdminVerificationList {
  items: AdminVerification[];
  total: number;
  page: number;
  limit: number;
  summary: AdminVerificationSummary;
}

/** One history entry on the admin detail view. */
export interface VerificationHistoryEntry {
  at: string;
  /** submitted | resubmitted | approved | rejected | viewed_full_nid */
  kind: string;
  actor_phone_masked: string | null;
  note: string | null;
  tier: string | null;
  reason: string | null;
}

/** One of the application owner's stores, on the detail view. */
export interface OwnerStoreSummary {
  store_id: string;
  store_slug: string;
  store_name: string;
  tier: VerificationTier;
  verification_status: string;
}

/** GET /v1/admin/verifications/{storeId} — detail (masked). */
export interface AdminVerificationDetail extends AdminVerification {
  history: VerificationHistoryEntry[];
  owner_stores: OwnerStoreSummary[];
}

/**
 * The admin full view (POST /v1/admin/verifications/{storeId}/
 * full): the ONLY API response carrying a complete NID
 * number, so a reviewer can check it against the document.
 * Audited: the stated reason is written to the admin audit
 * log before the number is served.
 */
export interface AdminVerificationFull {
  store_id: string;
  nid_number: string;
  trade_license_number: string | null;
  applicant_name: string | null;
  version: number;
  status: string;
}

/** GET /v1/seller/store/verification — the caller's own KYC state. */
export function getSellerVerification(
  token: string
): Promise<SellerVerification> {
  return call("/v1/seller/store/verification", { token });
}

/**
 * PUT /v1/seller/store/verification — submit (or resubmit) the
 * caller's application. A still-pending application is
 * replaced; an approved store gets a 409.
 */
export function submitSellerVerification(
  token: string,
  input: SubmitVerificationInput
): Promise<SellerVerification> {
  return call("/v1/seller/store/verification", {
    method: "PUT",
    token,
    body: input,
  });
}

/** GET /v1/admin/verifications — the review queue envelope. */
export function listAdminVerifications(
  token: string,
  params?: {
    status?: string;
    q?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminVerificationList> {
  const qs = new URLSearchParams();
  if (params?.status) qs.set("status", params.status);
  if (params?.q) qs.set("q", params.q);
  if (params?.page) qs.set("page", String(params.page));
  if (params?.limit) qs.set("limit", String(params.limit));
  const suffix = qs.toString() ? `?${qs.toString()}` : "";
  return call(`/v1/admin/verifications${suffix}`, { token });
}

/** GET /v1/admin/verifications/{storeId} — one application's detail. */
export function getAdminVerificationDetail(
  token: string,
  storeId: string
): Promise<AdminVerificationDetail> {
  return call(
    `/v1/admin/verifications/${encodeURIComponent(storeId)}`,
    { token }
  );
}

/**
 * POST /v1/admin/verifications/{storeId}/full — reveal the
 * full NID for one application. Reviewer-only and audited:
 * the reason is recorded in the admin audit log. Call it
 * only on an explicit reveal action inside the reveal
 * dialog, never while listing the queue or opening a detail.
 */
export function getAdminVerificationFull(
  token: string,
  storeId: string,
  reason: string
): Promise<AdminVerificationFull> {
  return call(
    `/v1/admin/verifications/${encodeURIComponent(storeId)}/full`,
    { method: "POST", token, body: { reason } }
  );
}

/**
 * POST /v1/admin/verifications/{storeId}/approve — grant a
 * tier at the reviewed application version.
 * `noDocumentOverride` is the explicit, audited override for
 * an application with no document image.
 */
export function approveVerification(
  token: string,
  storeId: string,
  tier: "basic" | "verified",
  expectedVersion: number,
  noDocumentOverride?: boolean
): Promise<SellerVerification> {
  return call(
    `/v1/admin/verifications/${encodeURIComponent(storeId)}/approve`,
    {
      method: "POST",
      token,
      body: {
        tier,
        expected_version: expectedVersion,
        no_document_override: noDocumentOverride ?? false,
      },
    }
  );
}

/** POST /v1/admin/verifications/{storeId}/reject — reject with a note. */
export function rejectVerification(
  token: string,
  storeId: string,
  note: string,
  expectedVersion: number
): Promise<SellerVerification> {
  return call(
    `/v1/admin/verifications/${encodeURIComponent(storeId)}/reject`,
    {
      method: "POST",
      token,
      body: { note, expected_version: expectedVersion },
    }
  );
}

// ---------------------------------------------------------------------------
// Wave 13 — messaging + SIDRA bridge
// ---------------------------------------------------------------------------

/** One message in a conversation thread. */
export interface Message {
  id: string;
  conversation_id: string;
  /** buyer | seller | ai */
  sender_type: string;
  /** The sending user; null for AI messages. */
  sender_id: string | null;
  body: string;
  created_at: string;
}

/**
 * One conversation as the caller sees it: `role` is the caller's
 * side (buyer | seller) and `unread_count` counts the OTHER side's
 * messages the caller has not read yet.
 */
export interface Conversation {
  id: string;
  store: { id: string; name: string; slug: string };
  buyer_id: string;
  /** Buyer name, or the masked phone when no name is set. */
  buyer_display: string;
  product_id: string | null;
  product_title: string | null;
  /** buyer | seller — the caller's role in this conversation. */
  role: string;
  /** open | closed */
  status: string;
  last_message_at: string;
  /** First 80 chars of the newest message; null while empty. */
  last_message_preview: string | null;
  unread_count: number;
  created_at: string;
}

/** A thread read: the conversation view plus its messages. */
export interface ConversationThread {
  conversation: Conversation;
  messages: Message[];
}

/** One SIDRA reply suggestion in the seller's queue. */
export interface SidraSuggestion {
  id: string;
  conversation_id: string;
  in_reply_to_message_id: string;
  body: string;
  /** pending | sent | dismissed */
  status: string;
  created_at: string;
  decided_at: string | null;
  /** Who SIDRA was answering (name or masked phone). */
  buyer_display: string;
}

/**
 * The seller's SIDRA status: whether the platform bridge is
 * configured at all, and this store's auto-reply mode. The two
 * are independent — the toggle exists even while unconfigured.
 */
export interface SidraStatus {
  configured: boolean;
  auto_reply: boolean;
}

/** Bangla label for a message sender (display only). */
export function senderTypeLabel(senderType: string): string {
  switch (senderType) {
    case "buyer":
      return "ক্রেতা";
    case "seller":
      return "বিক্রেতা";
    case "ai":
      return "SIDRA (AI)";
    default:
      return senderType;
  }
}

/**
 * POST /v1/conversations — find the caller's open conversation
 * with a store (optionally about one product), or create it.
 */
export function createConversation(
  token: string,
  storeId: string,
  productId?: string
): Promise<Conversation> {
  return call("/v1/conversations", {
    method: "POST",
    token,
    body: { store_id: storeId, product_id: productId ?? null },
  });
}

/** GET /v1/conversations — every conversation the caller is in. */
export function listConversations(token: string): Promise<Conversation[]> {
  return call("/v1/conversations", { token });
}

/**
 * GET /v1/conversations/{id} — read a thread. Reading stamps the
 * caller's read marker, so the returned unread count is 0.
 */
export function getConversation(
  token: string,
  conversationId: string
): Promise<ConversationThread> {
  return call(`/v1/conversations/${encodeURIComponent(conversationId)}`, {
    token,
  });
}

/** POST /v1/conversations/{id}/messages — post as your own side. */
export function sendMessage(
  token: string,
  conversationId: string,
  body: string
): Promise<Message> {
  return call(
    `/v1/conversations/${encodeURIComponent(conversationId)}/messages`,
    { method: "POST", token, body: { body } }
  );
}

/** POST /v1/conversations/{id}/close — close (history stays readable). */
export function closeConversation(
  token: string,
  conversationId: string
): Promise<Conversation> {
  return call(
    `/v1/conversations/${encodeURIComponent(conversationId)}/close`,
    { method: "POST", token }
  );
}

/** GET /v1/seller/sidra/suggestions — the pending AI reply queue. */
export function listSidraSuggestions(
  token: string
): Promise<SidraSuggestion[]> {
  return call("/v1/seller/sidra/suggestions", { token });
}

/**
 * POST /v1/seller/sidra/suggestions/{id}/send — approve a
 * suggestion: its words enter the thread as an AI message.
 */
export function sendSidraSuggestion(
  token: string,
  suggestionId: string
): Promise<SidraSuggestion> {
  return call(
    `/v1/seller/sidra/suggestions/${encodeURIComponent(suggestionId)}/send`,
    { method: "POST", token }
  );
}

/** POST /v1/seller/sidra/suggestions/{id}/dismiss — reject a suggestion. */
export function dismissSidraSuggestion(
  token: string,
  suggestionId: string
): Promise<SidraSuggestion> {
  return call(
    `/v1/seller/sidra/suggestions/${encodeURIComponent(
      suggestionId
    )}/dismiss`,
    { method: "POST", token }
  );
}

/** GET /v1/seller/sidra/status — bridge configuration + store mode. */
export function getSidraStatus(token: string): Promise<SidraStatus> {
  return call("/v1/seller/sidra/status", { token });
}

/**
 * PUT /v1/seller/store/sidra — set the store's auto-reply mode.
 * Returns the full store view (which carries the flag).
 */
export function setSidraAutoReply(
  token: string,
  autoReply: boolean
): Promise<Store> {
  return call("/v1/seller/store/sidra", {
    method: "PUT",
    token,
    body: { auto_reply: autoReply },
  });
}

// ---------------------------------------------------------------------------
// Coupons (Wave 14)
// ---------------------------------------------------------------------------

/**
 * A coupon. `store_id` null = platform coupon (discounts the whole
 * order's goods; the platform bears it). A store coupon discounts
 * only its store's goods and the seller bears it. Codes are
 * case-insensitive (stored upper-case).
 */
export interface Coupon {
  id: string;
  code: string;
  store_id: string | null;
  /** percent | fixed */
  discount_type: string;
  /** Percent (1–90) for percent coupons; poisha for fixed ones. */
  discount_value: number;
  min_order_poisha: number;
  /** Percent coupons only: the discount ceiling in poisha. */
  max_discount_poisha: number | null;
  starts_at: string | null;
  ends_at: string | null;
  /** Global redemption cap; null = unlimited. */
  usage_limit: number | null;
  used_count: number;
  active: boolean;
  created_at: string;
  /**
   * Admin-deactivation stamps (admin coupons remake, migration
   * 0081): set only while the coupon sits deactivated BY AN
   * ADMIN, so a seller can tell a platform deactivation (with
   * its reason) from their own toggle. Any reactivation clears
   * all three.
   */
  admin_deactivated_at: string | null;
  admin_deactivated_by_user_id: string | null;
  admin_deactivated_reason: string | null;
}

export interface CouponList {
  items: Coupon[];
  total: number;
  page: number;
  limit: number;
}

/** Create payload for seller and admin coupons (scope comes from the endpoint). */
export interface CreateCouponInput {
  code: string;
  discount_type: string;
  discount_value: number;
  min_order_poisha?: number;
  max_discount_poisha?: number | null;
  starts_at?: string | null;
  ends_at?: string | null;
  usage_limit?: number | null;
}

/**
 * The coupon preview answer. `scope`/`store_id` say WHICH goods the
 * coupon applies to: for a store coupon the discount depends on that
 * store's goods in the cart, so the client re-previews with
 * `store_goods_poisha` once it knows the scope.
 */
export interface CouponPreview {
  valid: boolean;
  code: string;
  /** "platform" | "store" | null (coupon not found). */
  scope: string | null;
  store_id: string | null;
  discount_poisha: number;
  reason: string | null;
}

/** Preview input: the cart's whole goods total plus, for store coupons, one store's share. */
export interface CouponPreviewInput {
  code: string;
  goods_total_poisha: number;
  store_id?: string | null;
  store_goods_poisha?: number | null;
}

/**
 * POST /v1/coupons/preview — stateless coupon check for the cart.
 * Checkout re-validates under a row lock and stays the authority.
 */
export function previewCoupon(
  token: string,
  input: CouponPreviewInput
): Promise<CouponPreview> {
  return call("/v1/coupons/preview", { method: "POST", token, body: input });
}

/** GET /v1/seller/coupons — the store's own coupons, newest first. */
export function listSellerCoupons(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<CouponList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/seller/coupons${qs ? `?${qs}` : ""}`, { token });
}

/** POST /v1/seller/coupons — create a coupon for the caller's store. */
export function createSellerCoupon(
  token: string,
  input: CreateCouponInput
): Promise<Coupon> {
  return call("/v1/seller/coupons", { method: "POST", token, body: input });
}

/** PATCH /v1/seller/coupons/{id} — activate or deactivate a store coupon. */
export function setSellerCouponActive(
  token: string,
  couponId: string,
  active: boolean
): Promise<Coupon> {
  return call(`/v1/seller/coupons/${encodeURIComponent(couponId)}`, {
    method: "PATCH",
    token,
    body: { active },
  });
}

/** DELETE /v1/seller/coupons/{id} — delete an unused store coupon (409 once redeemed). */
export function deleteSellerCoupon(token: string, couponId: string): Promise<void> {
  return call(`/v1/seller/coupons/${encodeURIComponent(couponId)}`, {
    method: "DELETE",
    token,
  });
}

/**
 * One row of the ADMIN coupon queue (admin coupons remake):
 * the coupon flattened with its store's identity (null pair
 * for a platform coupon) and its DERIVED lifecycle status —
 * `live | scheduled | expired | exhausted | inactive`. The
 * status is derived server-side from the active flag, the
 * window and the usage cap; it is never stored.
 */
export interface AdminCoupon extends Coupon {
  store_name: string | null;
  store_slug: string | null;
  status: string;
}

/**
 * Whole-queue coupon summary for the admin list. Deliberately
 * UNFILTERED — it describes the platform, not the page.
 * Redemption figures are all-time and GROSS: a redemption is
 * never removed, even when its order is later cancelled (the
 * per-coupon detail carries the labelled net).
 */
export interface AdminCouponSummary {
  total: number;
  platform_count: number;
  store_count: number;
  active_count: number;
  inactive_count: number;
  live_count: number;
  scheduled_count: number;
  expired_count: number;
  exhausted_count: number;
  redemptions_all_time: number;
  gross_discount_poisha_all_time: number;
}

/** GET /v1/admin/coupons response: a page plus the whole-queue summary. */
export interface AdminCouponList {
  items: AdminCoupon[];
  total: number;
  page: number;
  limit: number;
  summary: AdminCouponSummary;
}

/**
 * Per-coupon usage on the admin detail, computed ONLY from
 * redemption/order snapshots — never recomputed from the
 * coupon's current terms. Gross counts every redemption ever
 * written; cancelled and returned shares are labelled
 * separately; net = gross − cancelled − returned.
 */
export interface AdminCouponUsage {
  gross_redemptions: number;
  gross_discount_poisha: number;
  cancelled_redemptions: number;
  cancelled_discount_poisha: number;
  returned_sub_orders: number;
  returned_discount_poisha: number;
  net_effective_discount_poisha: number;
  distinct_buyers: number;
  first_redeemed_at: string | null;
  last_redeemed_at: string | null;
}

/** One recent redemption on the admin coupon detail (buyer phone masked). */
export interface AdminCouponRedemption {
  id: string;
  order_id: string;
  buyer_phone_masked: string;
  discount_poisha: number;
  order_status: string;
  created_at: string;
}

/** GET /v1/admin/coupons/{id} — the queue row plus usage, recent redemptions and audit history. */
export interface AdminCouponDetail extends AdminCoupon {
  usage: AdminCouponUsage;
  recent_redemptions: AdminCouponRedemption[];
  audit_history: AdminAuditEntry[];
}

/** Terms-edit payload: the create payload minus code and scope (admin coupons remake). */
export interface UpdateCouponTermsInput {
  discount_type: string;
  discount_value: number;
  min_order_poisha?: number;
  max_discount_poisha?: number | null;
  starts_at?: string | null;
  ends_at?: string | null;
  usage_limit?: number | null;
}

/** Bangla label for a derived coupon lifecycle status (falls back to the raw value). */
export function couponStatusLabel(status: string): string {
  switch (status) {
    case "live":
      return "চলমান";
    case "scheduled":
      return "নির্ধারিত (এখনো শুরু হয়নি)";
    case "expired":
      return "মেয়াদ শেষ";
    case "exhausted":
      return "ব্যবহারের সীমা শেষ";
    case "inactive":
      return "বন্ধ";
    default:
      return status;
  }
}

/** GET /v1/admin/coupons — the rebuilt admin queue (filters fail closed server-side). */
export function listAdminCoupons(
  token: string,
  params?: {
    q?: string;
    scope?: string;
    status?: string;
    discount_type?: string;
    store_id?: string;
    sort?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminCouponList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.scope) search.set("scope", params.scope);
  if (params?.status) search.set("status", params.status);
  if (params?.discount_type) search.set("discount_type", params.discount_type);
  if (params?.store_id) search.set("store_id", params.store_id);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/coupons${qs ? `?${qs}` : ""}`, { token });
}

/** POST /v1/admin/coupons — create a platform coupon (store_id null). Audited server-side. */
export function createAdminCoupon(
  token: string,
  input: CreateCouponInput
): Promise<Coupon> {
  return call("/v1/admin/coupons", { method: "POST", token, body: input });
}

/** GET /v1/admin/coupons/{id} — one coupon with usage, recent redemptions and audit history. */
export function getAdminCoupon(
  token: string,
  couponId: string
): Promise<AdminCouponDetail> {
  return call(`/v1/admin/coupons/${encodeURIComponent(couponId)}`, { token });
}

/**
 * PATCH /v1/admin/coupons/{id} — deactivate or reactivate any coupon.
 * Deactivation REQUIRES a reason (the server 400s without one);
 * setting the state the coupon is already in is a 409.
 */
export function setAdminCouponActive(
  token: string,
  couponId: string,
  active: boolean,
  reason?: string
): Promise<Coupon> {
  return call(`/v1/admin/coupons/${encodeURIComponent(couponId)}`, {
    method: "PATCH",
    token,
    body: reason === undefined ? { active } : { active, reason },
  });
}

/**
 * PATCH /v1/admin/coupons/{id}/terms — edit a platform coupon's
 * terms. Server-gated to coupons that have never been redeemed
 * (409 once redeemed, and 409 for store coupons).
 */
export function updateAdminCouponTerms(
  token: string,
  couponId: string,
  input: UpdateCouponTermsInput
): Promise<Coupon> {
  return call(`/v1/admin/coupons/${encodeURIComponent(couponId)}/terms`, {
    method: "PATCH",
    token,
    body: input,
  });
}

// ---------------------------------------------------------------------------
// Wave 16 — public tracking + returns
// ---------------------------------------------------------------------------

/** One step in a tracked shipment's history, oldest first. */
export interface TrackedShipmentEvent {
  /** Unified shipment status. */
  status: string;
  /** The courier's raw status string, when it provided one. */
  note: string | null;
  at: string;
}

/** The courier shipment on a tracked sub-order, with its events. */
export interface TrackedShipment {
  courier: string;
  consignment_id: string;
  status: string;
  /**
   * Wave 19: for a manual shipment, the courier's display name
   * and the counter receipt number (null until the seller
   * records it). Both null for API couriers.
   */
  manual_courier_name: string | null;
  manual_tracking_id: string | null;
  events: TrackedShipmentEvent[];
}

/** One seller's slice of a tracked order. */
export interface TrackedSubOrder {
  store_slug: string;
  status: string;
  items: { title_snapshot: string; quantity: number }[];
  shipment: TrackedShipment | null;
  /** The sub-order's event timeline (Wave 55). */
  timeline: TimelineEvent[];
  /** The tracking stepper (Wave 55), API-computed. */
  steps: TimelineStep[];
}

/**
 * The public tracking view (GET /v1/track). No login: the order
 * id plus the delivery phone given at checkout are the
 * credential, and every failure (unknown id, wrong phone) is the
 * same 404 — the page shows one "not found" message for all.
 */
export interface TrackedOrder {
  order_id: string;
  placed_at: string;
  /** pay_on_delivery | pending | paid | failed | refunded */
  payment_status: string;
  payment_method: string;
  grand_total_poisha: number;
  /** The order-level timeline (Wave 55): placement + payment events. */
  timeline: TimelineEvent[];
  sub_orders: TrackedSubOrder[];
}

/** GET /v1/track — public tracking by order id + delivery phone. */
export function trackOrder(
  orderId: string,
  phone: string
): Promise<TrackedOrder> {
  const search = new URLSearchParams({ order_id: orderId, phone });
  return call(`/v1/track?${search.toString()}`);
}

/** One returned line, summarised on the return views. */
export interface ReturnItemSummary {
  title_snapshot: string;
  quantity: number;
  line_total_poisha: number;
}

/**
 * A return request. The buyer's view and the seller/admin view
 * share every field except the masked buyer phone, which only
 * the seller side carries.
 */
export interface ReturnRequest {
  id: string;
  sub_order_id: string;
  order_id: string;
  buyer_id: string;
  store_id: string;
  store_slug: string;
  reason: string;
  /** requested | approved | rejected | received */
  status: string;
  /** Goods minus coupon discount; null until the goods are received. */
  refund_poisha: number | null;
  /** none | pending | done — the refund's own lifecycle. */
  refund_status: string;
  seller_note: string | null;
  created_at: string;
  decided_at: string | null;
  items: ReturnItemSummary[];
}

/** A return request as the seller / admin sees it. */
export interface SellerReturnRequest extends ReturnRequest {
  /** The buyer's phone, masked (e.g. 018****111). */
  buyer_phone_masked: string;
}

export interface ReturnRequestList {
  items: ReturnRequest[];
  total: number;
  page: number;
  limit: number;
}

export interface SellerReturnRequestList {
  items: SellerReturnRequest[];
  total: number;
  page: number;
  limit: number;
}

/**
 * A return request as the ADMIN queue sees it (admin returns
 * remake): a purpose-built row — NOT the seller view. It adds
 * the store name and the receipt / refund-completion stamps;
 * the admin-only fields (refund reference, admin actor) live
 * only here and in the detail, never in seller payloads.
 */
export interface AdminReturnRequest {
  id: string;
  sub_order_id: string;
  order_id: string;
  buyer_id: string;
  /** The buyer's account phone, masked — the list canon. */
  buyer_phone_masked: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  reason: string;
  /** requested | approved | rejected | received */
  status: string;
  refund_poisha: number | null;
  /** none | pending | done */
  refund_status: string;
  seller_note: string | null;
  created_at: string;
  decided_at: string | null;
  /** When the seller received the goods; null for pre-remake receipts. */
  received_at: string | null;
  received_by_user_id: string | null;
  refund_done_at: string | null;
  refund_done_by_user_id: string | null;
  refund_reference: string | null;
  items: ReturnItemSummary[];
}

export interface AdminReturnStatusCounts {
  requested: number;
  approved: number;
  rejected: number;
  received: number;
}

export interface AdminReturnRefundStatusCounts {
  none: number;
  pending: number;
  done: number;
}

/** Refund-pending age, from receipt (migration 0082). */
export interface AdminReturnPendingAge {
  oldest_age_secs: number | null;
  over_24h: number;
  over_72h: number;
  unknown_age_count: number;
}

/** The stranded-advance aggregate — the shipments summary's own block. */
export interface AdminAdvanceStranded {
  shipments: number;
  orders: number;
  advance_paid_poisha: number;
}

/** Whole-queue summary: never shaped by the list filters. */
export interface AdminReturnSummary {
  total: number;
  by_status: AdminReturnStatusCounts;
  by_refund_status: AdminReturnRefundStatusCounts;
  /** requested + approved — the overview metrics population. */
  open_returns: number;
  /** received + refund pending — the overview metrics population. */
  refunds_pending: { count: number; amount_poisha: number };
  refunds_done_amount_poisha: number;
  pending_age: AdminReturnPendingAge;
  advance_stranded: AdminAdvanceStranded;
}

export interface AdminReturnList {
  items: AdminReturnRequest[];
  total: number;
  page: number;
  limit: number;
  summary: AdminReturnSummary;
}

/** The sub-order's money, from stored snapshots only. */
export interface AdminReturnMoney {
  goods_subtotal_poisha: number;
  discount_poisha: number;
  gift_card_discount_poisha: number;
  /** Restored to the gift card at receipt, read from the card ledger. */
  gift_card_restored_poisha: number;
  loyalty_discount_poisha: number;
  /** Never refunded — shown so the refund basis is fully visible. */
  delivery_charge_poisha: number;
  commission_poisha: number;
  seller_payout_poisha: number;
}

export interface AdminReturnPayment {
  method: string;
  /** paid | refunded */
  status: string;
  amount_poisha: number;
  refund_amount_poisha: number;
  refunded_at: string | null;
}

export interface AdminReturnShipmentRef {
  id: string;
  courier: string;
  manual_courier_name: string | null;
  status: string;
}

/**
 * The admin return detail: the queue row plus the full
 * delivery block (detail only — the account phone stays
 * masked even here), the snapshot money breakdown, the
 * payment bookkeeping and the audit history.
 */
export interface AdminReturnDetail extends AdminReturnRequest {
  delivery_name: string;
  delivery_phone: string;
  delivery_district: string | null;
  order_note: string | null;
  order_payment_status: string;
  advance_paid_poisha: number;
  money: AdminReturnMoney;
  /** Null for a pure COD order — COD creates no payment row. */
  payment: AdminReturnPayment | null;
  shipment: AdminReturnShipmentRef | null;
  audit_entries: AdminAuditEntry[];
}

/** One stranded order in the read-only RTO queue. */
export interface AdminStrandedAdvance {
  order_id: string;
  created_at: string;
  payment_method: string;
  payment_status: string;
  advance_required_poisha: number;
  advance_paid_poisha: number;
  grand_total_poisha: number;
  delivery_name: string;
  buyer_phone_masked: string;
  stranded_shipments: number;
  store_slugs: string[];
  oldest_returned_at: string;
  oldest_age_secs: number;
}

export interface AdminStrandedAdvanceList {
  items: AdminStrandedAdvance[];
  total: number;
  page: number;
  limit: number;
  summary: AdminAdvanceStranded;
}

/** Bangla label for a return request status (display only). */
export function returnStatusLabel(status: string): string {
  switch (status) {
    case "requested":
      return "আবেদন করা হয়েছে";
    case "approved":
      return "অনুমোদিত — ফেরত পাঠান";
    case "rejected":
      return "প্রত্যাখ্যাত";
    case "received":
      return "ফেরত পৌঁছেছে";
    default:
      return status;
  }
}

/** Bangla label for a refund status (display only). */
export function refundStatusLabel(status: string): string {
  switch (status) {
    case "pending":
      return "রিফান্ড বাকি আছে";
    case "done":
      return "রিফান্ড দেওয়া হয়েছে";
    default:
      return "রিফান্ড প্রযোজ্য নয়";
  }
}

/**
 * POST /v1/buyer/sub-orders/{id}/return-request — ask to return
 * a DELIVERED sub-order. A not-delivered sub-order is a 409, a
 * second request is a 409, someone else's sub-order is a 404.
 */
export function createReturnRequest(
  token: string,
  subOrderId: string,
  reason: string
): Promise<ReturnRequest> {
  return call(
    `/v1/buyer/sub-orders/${encodeURIComponent(subOrderId)}/return-request`,
    { method: "POST", token, body: { reason } }
  );
}

/** GET /v1/buyer/return-requests — the buyer's own requests. */
export function listBuyerReturnRequests(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<ReturnRequestList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/buyer/return-requests${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/seller/return-requests — requests for the seller's stores. */
export function listSellerReturnRequests(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<SellerReturnRequestList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/seller/return-requests${qs ? `?${qs}` : ""}`, { token });
}

/** POST /v1/seller/return-requests/{id}/approve — requested -> approved. */
export function approveReturnRequest(
  token: string,
  returnId: string,
  note?: string
): Promise<SellerReturnRequest> {
  return call(
    `/v1/seller/return-requests/${encodeURIComponent(returnId)}/approve`,
    { method: "POST", token, body: { note } }
  );
}

/** POST /v1/seller/return-requests/{id}/reject — requested -> rejected. */
export function rejectReturnRequest(
  token: string,
  returnId: string,
  note?: string
): Promise<SellerReturnRequest> {
  return call(
    `/v1/seller/return-requests/${encodeURIComponent(returnId)}/reject`,
    { method: "POST", token, body: { note } }
  );
}

/**
 * POST /v1/seller/return-requests/{id}/received — the goods came
 * back: the API snapshots the refund, opens it as pending, marks
 * the sub-order returned and restocks the items, atomically.
 */
export function markReturnReceived(
  token: string,
  returnId: string
): Promise<SellerReturnRequest> {
  return call(
    `/v1/seller/return-requests/${encodeURIComponent(returnId)}/received`,
    { method: "POST", token }
  );
}

/**
 * GET /v1/admin/return-requests — the admin returns queue
 * (admin returns remake): fail-closed filters, domain sorts,
 * and a whole-queue summary that never follows the filters.
 * `queue` is awaiting_decision | awaiting_refund.
 */
export function listAdminReturnRequests(
  token: string,
  params?: {
    status?: string;
    refund_status?: string;
    store_id?: string;
    queue?: string;
    q?: string;
    sort?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminReturnList> {
  const search = new URLSearchParams();
  if (params?.status) search.set("status", params.status);
  if (params?.refund_status) search.set("refund_status", params.refund_status);
  if (params?.store_id) search.set("store_id", params.store_id);
  if (params?.queue) search.set("queue", params.queue);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/return-requests${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/return-requests/{id} — the admin return detail. */
export function getAdminReturnRequest(
  token: string,
  returnId: string
): Promise<AdminReturnDetail> {
  return call(
    `/v1/admin/return-requests/${encodeURIComponent(returnId)}`,
    { token }
  );
}

/**
 * POST /v1/admin/return-requests/{id}/refund-done — record that
 * the platform refunded the buyer off-platform (bKash / cash).
 * Only a pending refund can be marked done; a second call is
 * 409. A payment reference is REQUIRED when the refund moved
 * cash (amount > 0) and optional for a zero-cash completion;
 * the parameter stays optional at the transport layer — the
 * server is the authority, and the page's dialog enforces it
 * before sending.
 */
export function markRefundDone(
  token: string,
  returnId: string,
  paymentReference?: string
): Promise<AdminReturnRequest> {
  return call(
    `/v1/admin/return-requests/${encodeURIComponent(returnId)}/refund-done`,
    {
      method: "POST",
      token,
      body:
        paymentReference !== undefined
          ? { payment_reference: paymentReference }
          : undefined,
    }
  );
}

/**
 * GET /v1/admin/stranded-advances — the read-only stranded
 * queue: advance-paid orders whose parcels came back by
 * courier RTO with no return request. NO actions exist on
 * these rows; the refund path awaits the owner's decision.
 */
export function listStrandedAdvances(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<AdminStrandedAdvanceList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/stranded-advances${qs ? `?${qs}` : ""}`, { token });
}

// ---------------------------------------------------------------------------
// Wave 17 — COD advance policy + buyer risk (fraud shield)
// ---------------------------------------------------------------------------

/**
 * The public COD advance policy (GET /v1/payments/advance-policy):
 * the effective rate and threshold checkout applies. A threshold
 * of 0 disables threshold-based advances. A buyer's personal
 * risk-forced advance is never visible here — only the server
 * knows a buyer's history.
 */
export interface AdvancePolicy {
  percent_bps: number;
  threshold_poisha: number;
}

/** GET /v1/payments/advance-policy — public, no token. */
export function getAdvancePolicy(): Promise<AdvancePolicy> {
  return call("/v1/payments/advance-policy");
}

/**
 * One phone number's fraud-shield report (GET /v1/seller/buyer-risk).
 * `found` false means the phone has no account; the counts are
 * then all zero and the level low.
 */
export interface BuyerRisk {
  found: boolean;
  total_orders: number;
  delivered: number;
  returned_rto: number;
  buyer_cancelled: number;
  /** low | medium | high */
  risk_level: string;
  requires_advance: boolean;
}

/** GET /v1/seller/buyer-risk?phone= — sellers (store owners) only. */
export function getBuyerRisk(token: string, phone: string): Promise<BuyerRisk> {
  const search = new URLSearchParams({ phone });
  return call(`/v1/seller/buyer-risk?${search.toString()}`, { token });
}

/** Bangla label for a buyer risk level (display only). */
export function riskLevelLabel(level: string): string {
  switch (level) {
    case "high":
      return "উচ্চ ঝুঁকি";
    case "medium":
      return "মাঝারি ঝুঁকি";
    default:
      return "নিম্ন ঝুঁকি";
  }
}

/** The answer to a wishlist add/remove (Wave 24): the
 * resulting state of that product on the caller's list. */
export interface WishlistToggle {
  wishlisted: boolean;
  product_id: string;
}

/** The caller's saved products as full product views (Wave 24). */
export interface Wishlist {
  items: Product[];
}

/** Just the saved product ids (Wave 24) — the heart toggles' read. */
export interface WishlistIds {
  product_ids: string[];
}

/** POST /v1/wishlist/{productId} — save a product for later.
 * Idempotent: saving an already-saved product is a 200. */
export function addToWishlist(
  token: string,
  productId: string
): Promise<WishlistToggle> {
  return call(`/v1/wishlist/${encodeURIComponent(productId)}`, {
    method: "POST",
    token,
  });
}

/** DELETE /v1/wishlist/{productId} — unsave a product.
 * Idempotent: removing an absent product is a 200 too. */
export function removeFromWishlist(
  token: string,
  productId: string
): Promise<WishlistToggle> {
  return call(`/v1/wishlist/${encodeURIComponent(productId)}`, {
    method: "DELETE",
    token,
  });
}

/** GET /v1/wishlist — the caller's saved products, newest first. */
export function getWishlist(token: string): Promise<Wishlist> {
  return call("/v1/wishlist", { token });
}

/** GET /v1/wishlist/ids — only the saved ids, for heart states. */
export function getWishlistIds(token: string): Promise<WishlistIds> {
  return call("/v1/wishlist/ids", { token });
}

/** Related products for one product (Wave 24): the shared
 * Product shape in rank order (category, store, rating). */
export interface RelatedProducts {
  items: Product[];
}

/** GET /v1/products/{id}/related — public; 404 when the
 * product itself is not publicly visible. */
export function getRelatedProducts(
  productId: string,
  limit?: number
): Promise<RelatedProducts> {
  const search = new URLSearchParams();
  if (limit) search.set("limit", String(limit));
  const qs = search.toString();
  return call(
    `/v1/products/${encodeURIComponent(productId)}/related${qs ? `?${qs}` : ""}`
  );
}

/** One also-bought companion (Wave 24): the product view plus
 * how many distinct orders pair it with the base product. */
export interface AlsoBoughtItem extends Product {
  co_count: number;
}

/** The also-bought rail (Wave 24); honestly empty when the
 * product has no cross-store co-purchases yet. */
export interface AlsoBought {
  items: AlsoBoughtItem[];
}

/** GET /v1/products/{id}/also-bought — public co-purchase rail. */
export function getAlsoBought(
  productId: string,
  limit?: number
): Promise<AlsoBought> {
  const search = new URLSearchParams();
  if (limit) search.set("limit", String(limit));
  const qs = search.toString();
  return call(
    `/v1/products/${encodeURIComponent(productId)}/also-bought${qs ? `?${qs}` : ""}`
  );
}

/**
 * The personalised rail (Wave 24). `personalized` false means
 * the answer is the top-rated fallback — the caller has no
 * category signals (delivered purchases / wishlist) yet.
 */
export interface Recommendations {
  personalized: boolean;
  items: Product[];
}

/** GET /v1/recommendations — the caller's discovery rail. */
export function getRecommendations(
  token: string,
  limit?: number
): Promise<Recommendations> {
  const search = new URLSearchParams();
  if (limit) search.set("limit", String(limit));
  const qs = search.toString();
  return call(`/v1/recommendations${qs ? `?${qs}` : ""}`, { token });
}

/**
 * Seller analytics (Wave 27). Every figure is computed by the
 * API from the ledger tables over the last `days` Asia/Dhaka
 * calendar days (the API clamps the window to 7–90): goods
 * exclude cancelled sub-orders, earnings are the DELIVERED
 * sub-orders' payout snapshots, and `return_rate_bps` is
 * returned / (delivered + returned) in basis points.
 */
export interface SellerAnalyticsTotals {
  sub_orders: number;
  goods_poisha: number;
  earnings_poisha: number;
  delivered: number;
  returned: number;
  cancelled: number;
  return_rate_bps: number;
}

/** One day of the seller series (a Dhaka calendar day). */
export interface SellerDailyRow {
  date: string;
  sub_orders: number;
  goods_poisha: number;
  earnings_poisha: number;
}

/** One top-selling product of the window (Wave 27). */
export interface TopProduct {
  product_id: string;
  title: string;
  units: number;
  goods_poisha: number;
}

/** One status bucket of a breakdown (Wave 27). */
export interface StatusCount {
  status: string;
  count: number;
}

/** One courier bucket of a breakdown (Wave 27). */
export interface CourierCount {
  courier: string;
  count: number;
}

export interface SellerAnalytics {
  days: number;
  totals: SellerAnalyticsTotals;
  daily: SellerDailyRow[];
  top_products: TopProduct[];
  status_breakdown: StatusCount[];
  courier_breakdown: CourierCount[];
}

/** GET /v1/seller/analytics?days= — the caller's own stores only. */
export function getSellerAnalytics(
  token: string,
  days?: number
): Promise<SellerAnalytics> {
  const qs = days ? `?days=${days}` : "";
  return call(`/v1/seller/analytics${qs}`, { token });
}

/**
 * GET /v1/seller/analytics/export.csv?days= — the daily series
 * as a CSV file (the `orders` column counts sub-orders).
 * Returns the raw Blob for a download click; unlike `call`
 * this does not parse JSON.
 */
export async function downloadSellerAnalyticsCsv(
  token: string,
  days?: number
): Promise<Blob> {
  const qs = days ? `?days=${days}` : "";
  const res = await fetch(`${apiBase()}/v1/seller/analytics/export.csv${qs}`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!res.ok) {
    throw new Error(`CSV ডাউনলোড করা যায়নি (HTTP ${res.status})`);
  }
  return res.blob();
}

/**
 * Data portability exports (Wave 31): the caller's own record
 * as one downloadable JSON document — for a seller, the store,
 * the full catalogue (drafts included), sub-orders with items,
 * payouts, coupons, promotions and the lifetime charges total;
 * for a buyer, the profile (own phone in full), orders with
 * sub-orders and items, reviews, wishlist and asked questions.
 * Like the analytics CSV download, these return the Blob and
 * the page saves it under a local name; direct API callers get
 * the server's canonical filename from Content-Disposition
 * (the domain `export_filename`).
 */
export async function downloadSellerExport(token: string): Promise<Blob> {
  const res = await fetch(`${apiBase()}/v1/seller/export`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!res.ok) {
    throw new Error(`এক্সপোর্ট ডাউনলোড করা যায়নি (HTTP ${res.status})`);
  }
  return res.blob();
}

export async function downloadBuyerExport(token: string): Promise<Blob> {
  const res = await fetch(`${apiBase()}/v1/buyer/export`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  if (!res.ok) {
    throw new Error(`এক্সপোর্ট ডাউনলোড করা যায়নি (HTTP ${res.status})`);
  }
  return res.blob();
}

/**
 * Platform analytics (Wave 27, admin; remade as
 * admin-remake surface 19). GMV is goods − discount
 * + delivery over NON-cancelled sub-orders (the
 * platform-canonical formula); commission is the stored
 * `commission_poisha` snapshots summed over DELIVERED
 * sub-orders (the Overview canon — the pre-remake
 * recompute overstated it by gift-card redemptions);
 * the window is the last `days` Asia/Dhaka days,
 * closed at both ends. Payout figures are event flows
 * (requests at creation; approvals/payments/rejections
 * at their stage stamps). Coupon figures follow the
 * Coupons surface's gross/cancelled/returned/net canon.
 */
export interface AdminAnalyticsTotals {
  gmv_poisha: number;
  orders: number;
  sub_orders: number;
  commission_poisha: number;
  /** Payment-side reductions on the GMV population:
   * buyer payable = GMV − gift card − loyalty. */
  gift_card_discount_poisha: number;
  loyalty_discount_poisha: number;
  new_users: number;
  new_stores: number;
  payouts: {
    requested_count: number;
    requested_poisha: number;
    approved_poisha: number;
    paid_poisha: number;
    rejected_poisha: number;
  };
  charges_poisha: number;
  promotion_charges_poisha: number;
  subscription_charges_poisha: number;
  coupons: {
    redemptions: number;
    discount_poisha: number;
    cancelled_redemptions: number;
    cancelled_discount_poisha: number;
    returned_discount_poisha: number;
    net_discount_poisha: number;
  };
  /** Wave 54 community totals: `new_follows` is windowed;
   * the other three are current all-time stocks. */
  community: {
    total_follows: number;
    new_follows: number;
    muted_follows: number;
    store_collections: number;
  };
}

/** One top store of the window, by GMV (Wave 27).
 * `status` is the store's CURRENT status — a suspended
 * store's historical sales stay in the chart, badged. */
export interface TopStore {
  store_id: string;
  slug: string;
  name: string;
  status: string;
  gmv_poisha: number;
  sub_orders: number;
}

/** One day of the platform series (a Dhaka calendar day). */
export interface AdminDailyRow {
  date: string;
  orders: number;
  gmv_poisha: number;
}

export interface AdminAnalytics {
  days: number;
  /** Dhaka dates bounding the window (first / last day). */
  window_start: string;
  window_end: string;
  totals: AdminAnalyticsTotals;
  status_breakdown: StatusCount[];
  top_stores: TopStore[];
  courier_breakdown: CourierCount[];
  daily: AdminDailyRow[];
}

/** GET /v1/admin/analytics?days= — admin only (the API answers 403 otherwise). */
export function getAdminAnalytics(
  token: string,
  days?: number
): Promise<AdminAnalytics> {
  const qs = days ? `?days=${days}` : "";
  return call(`/v1/admin/analytics${qs}`, { token });
}

/**
 * One admin audit-log entry (Wave 28): a consequential admin
 * action, written by the API inside the action's own
 * transaction. The acting admin is identified by MASKED phone
 * only — the audit API never returns a full number. `detail`
 * is the action's non-secret context (the changed setting
 * keys, the granted verification tier, the payout transition
 * endpoints); it never contains values of secrets.
 */
export interface AdminAuditEntry {
  id: string;
  admin_user_id: string;
  admin_phone_masked: string;
  action: string;
  /** The registry family the action groups under. */
  family: string;
  action_label_bn: string;
  action_label_en: string;
  target_type: string;
  target_id: string | null;
  detail: Record<string, unknown> | null;
  created_at: string;
}

/** Whole-log counts for one action family (admin audit remake). */
export interface AdminAuditFamilyCount {
  family: string;
  label_bn: string;
  label_en: string;
  total: number;
}

/**
 * Whole-log counts for one registered audit action
 * (admin audit remake). The audit page's action filter
 * is fed from this list — it comes from the domain
 * registry through the API, so the filter can never
 * drift from the vocabulary the writers use.
 */
export interface AdminAuditActionCount {
  action: string;
  family: string;
  label_bn: string;
  label_en: string;
  legacy: boolean;
  total: number;
}

/** Whole-log counts for one target type (admin audit remake). */
export interface AdminAuditTargetTypeCount {
  target_type: string;
  total: number;
}

/**
 * The audit list's summary block: counts over the
 * WHOLE log (never the filtered page) — the total,
 * per-family and per-action counts driven by the
 * registry, and per-target-type counts.
 */
export interface AdminAuditSummary {
  total: number;
  by_family: AdminAuditFamilyCount[];
  by_action: AdminAuditActionCount[];
  by_target_type: AdminAuditTargetTypeCount[];
}

export interface AdminAuditList {
  items: AdminAuditEntry[];
  total: number;
  page: number;
  limit: number;
  summary: AdminAuditSummary;
}

/** GET /v1/admin/audit-log — admin only (the API answers 403 otherwise). */
export function getAdminAuditLog(
  token: string,
  params?: {
    page?: number;
    perPage?: number;
    action?: string;
    family?: string;
    targetType?: string;
    targetId?: string;
    adminId?: string;
    from?: string;
    to?: string;
    sort?: string;
  }
): Promise<AdminAuditList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.perPage) search.set("per_page", String(params.perPage));
  if (params?.action) search.set("action", params.action);
  if (params?.family) search.set("family", params.family);
  if (params?.targetType) search.set("target_type", params.targetType);
  if (params?.targetId) search.set("target_id", params.targetId);
  if (params?.adminId) search.set("admin_id", params.adminId);
  if (params?.from) search.set("from", params.from);
  if (params?.to) search.set("to", params.to);
  if (params?.sort) search.set("sort", params.sort);
  const qs = search.toString();
  return call(`/v1/admin/audit-log${qs ? `?${qs}` : ""}`, { token });
}

/**
 * One registered notification kind with its whole-queue
 * count (admin notifications remake). The admin page's
 * kind filter is fed from this list — it comes from the
 * domain registry through the API, so the filter can
 * never drift from the kinds the platform can send.
 */
export interface AdminNotificationKindCount {
  kind: string;
  label_bn: string;
  label_en: string;
  total: number;
}

/**
 * Recipient counts per broadcast audience (admin
 * notifications remake): the broadcast dialog's
 * pre-flight numbers, straight from the API.
 */
export interface AdminNotificationAudiences {
  all: number;
  buyers: number;
  sellers: number;
}

/**
 * The admin notifications summary (admin notifications
 * remake): whole-queue counts by delivery status — the
 * Wave 29 counts, renamed to the canon `summary` and
 * extended with every kind's count and the broadcast
 * audience sizes. `failed` is the health signal — rows
 * that exhausted their 3 send attempts (in a deployment
 * without an SMS gateway, every row lands there with
 * `sms_not_configured` recorded).
 */
export interface AdminNotificationSummary {
  pending: number;
  sending: number;
  sent: number;
  failed: number;
  total: number;
  by_kind: AdminNotificationKindCount[];
  audiences: AdminNotificationAudiences;
}

/**
 * One outbox row as the admin sees it (admin
 * notifications remake). The phone is MASKED — the API
 * never returns the full number here — and the row
 * carries NO body: the stored body is behind the gated
 * read (see viewAdminNotificationBody). `last_error` is
 * the most recent delivery error, not a state: a pending
 * row keeps the error of its last failed attempt.
 */
export interface AdminNotification {
  id: string;
  kind: string;
  kind_label_bn: string;
  kind_label_en: string;
  recipient_user_id: string;
  recipient_name: string | null;
  recipient_role: string;
  phone_masked: string;
  store_name: string | null;
  status: string;
  attempts: number;
  last_error: string | null;
  created_at: string;
  sent_at: string | null;
  read_at: string | null;
}

/** GET /v1/admin/notifications — the canon list envelope (admin only). */
export interface AdminNotificationList {
  items: AdminNotification[];
  total: number;
  page: number;
  limit: number;
  summary: AdminNotificationSummary;
}

/**
 * GET /v1/admin/notifications/{id} — the list fields plus
 * the delivery claim state, the payload's safe
 * identifiers and the row's audit history. Still no
 * body: that read is gated.
 */
export interface AdminNotificationDetail extends AdminNotification {
  claimed_at: string | null;
  stale_sending: boolean;
  store_id: string | null;
  order_id: string | null;
  sub_order_id: string | null;
  audit_entries: AdminAuditEntry[];
}

/** POST /v1/admin/notifications/{id}/body — the gated body read's answer. */
export interface AdminNotificationBody {
  id: string;
  kind: string;
  body: string;
}

/** POST /v1/admin/notifications — the broadcast's queued count. */
export interface AdminBroadcastResult {
  kind: string;
  audience: string;
  queued: number;
}

/** GET /v1/admin/notifications — admin only (the API answers 403 otherwise). */
export function getAdminNotifications(
  token: string,
  params?: {
    status?: string;
    kind?: string;
    recipient?: string;
    q?: string;
    sort?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminNotificationList> {
  const search = new URLSearchParams();
  if (params?.status) search.set("status", params.status);
  if (params?.kind) search.set("kind", params.kind);
  if (params?.recipient) search.set("recipient", params.recipient);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/notifications${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/notifications/{id} — detail + audit history (admin). */
export function getAdminNotification(
  token: string,
  notificationId: string
): Promise<AdminNotificationDetail> {
  return call(`/v1/admin/notifications/${encodeURIComponent(notificationId)}`, {
    token,
  });
}

/**
 * POST /v1/admin/notifications/{id}/body — the gated
 * read of the stored body (admin notifications remake).
 * The reason is REQUIRED and validated, the read is
 * audited BEFORE the body is released, and the API
 * answers with no-store headers: the body quotes
 * amounts, payment references and admin reasons.
 */
export function viewAdminNotificationBody(
  token: string,
  notificationId: string,
  reason: string
): Promise<AdminNotificationBody> {
  return call(`/v1/admin/notifications/${encodeURIComponent(notificationId)}/body`, {
    method: "POST",
    token,
    body: { reason },
  });
}

/**
 * POST /v1/admin/notifications/{id}/retry — return one
 * FAILED row to pending with a fresh attempt budget
 * (admin notifications remake). Any other status
 * answers 409. The row's last_error is preserved until
 * the next delivery outcome overwrites it.
 */
export function retryAdminNotification(
  token: string,
  notificationId: string
): Promise<AdminNotificationDetail> {
  return call(`/v1/admin/notifications/${encodeURIComponent(notificationId)}/retry`, {
    method: "POST",
    token,
  });
}

/**
 * POST /v1/admin/notifications — queue a platform
 * announcement to an audience (admin notifications
 * remake). The answer counts QUEUED rows, not delivered
 * messages: the worker's delivery decides what is sent,
 * and without an SMS gateway the rows fail visibly like
 * every other kind.
 */
export function broadcastAdminNotification(
  token: string,
  audience: string,
  text: string
): Promise<AdminBroadcastResult> {
  return call(`/v1/admin/notifications`, {
    method: "POST",
    token,
    body: { audience, text },
  });
}

// ---------------------------------------------------------------------------
// Wave 43 — observability: the admin metrics snapshot. Point-in-time
// counts from GET /v1/admin/metrics (admin only); the definitions
// live on the API — orders_today GMV is the Wave 27 formula (goods
// − discount + delivery over the day's non-cancelled sub-orders),
// pending payouts are the `requested` queue, open returns are the
// non-terminal requests, and a non-zero `sending` backlog that
// never drains is the stuck-worker signal.
// ---------------------------------------------------------------------------

/** Point-in-time platform health snapshot (GET /v1/admin/metrics). */
export interface AdminMetrics {
  orders_today: { count: number; gmv_poisha: number };
  /** Parent-order counts per status (placed/confirmed/delivered/cancelled). */
  orders_by_status: Record<string, number>;
  pending_payouts: {
    count: number;
    amount_poisha: number;
    /** Age of the oldest undecided request; null when empty. */
    oldest_age_secs: number | null;
  };
  open_returns: number;
  notification_backlog: {
    pending: number;
    sending: number;
    sent: number;
    failed: number;
    /** Age of the oldest unclaimed row; null when none pending. */
    oldest_pending_age_secs: number | null;
    /** Age of the oldest live sending claim; null when none. */
    oldest_sending_claim_age_secs: number | null;
    /** Sending rows whose claim is stale (or never stamped). */
    stale_sending_count: number;
    /** Sending rows with no claim stamp at all. */
    sending_unstamped_count: number;
    /** Rows sent in the last 24 hours. */
    sent_last_24h: number;
    /** Seconds since the last successful send; null if never. */
    last_sent_age_secs: number | null;
  };
  stale_shipments: number;
  users_total: number;
  stores_total: number;
  products_active: number;
  /** Media footprint (Wave 51): product-image counts + stored bytes. */
  media: {
    images_total: number;
    stored_images: number;
    external_images: number;
    stored_bytes: number;
    /** The five heaviest stores by stored bytes (Wave 51 ext). */
    top_stores: {
      store_id: string;
      store_slug: string;
      store_name: string;
      images: number;
      stored_bytes: number;
    }[];
  };
  /** Merchandising engagement (Wave 52): banner clicks + collection views. */
  merchandising: {
    banner_clicks_total: number;
    collection_views_total: number;
    banner_clicks_today: number;
    collection_views_today: number;
  };
  /**
   * Orders per delivery district (Wave 55). Only orders
   * that named a district are counted — zone-only orders
   * have no district to attribute.
   */
  orders_by_district: { district: string; orders: number }[];
  /** Orders per delivery zone (Wave 55) — every order has one. */
  orders_by_zone: { zone: string; orders: number }[];
  /** Address-book adoption (Wave 55). */
  address_book: {
    total_addresses: number;
    buyers_with_addresses: number;
    defaults_count: number;
  };
  /**
   * Gift cards platform-wide (Wave 60). The outstanding
   * figure is the sellers' aggregate liability on
   * spendable cards — gift cards are seller-funded.
   */
  gift_cards: GiftCardStats;
  /** orders_today's definitions one Dhaka day earlier (remake). */
  orders_yesterday: { count: number; gmv_poisha: number };
  /** Sub-order counts per fulfilment status (sparse map). */
  sub_orders_by_status: Record<string, number>;
  /** Parent orders per payment_status (sparse map). */
  orders_by_payment_status: Record<string, number>;
  /** Advances still owed by buyers (remake). */
  advance_pending: {
    count: number;
    outstanding_poisha: number;
    blocked_total_poisha: number;
    over_24h: number;
    over_72h: number;
    oldest_age_secs: number | null;
  };
  /** Advances required but never collected — degraded checkouts. */
  advance_unfulfilled: { count: number; required_poisha: number };
  /** Received returns whose refund is not marked done. */
  refunds_pending: { count: number; amount_poisha: number };
  /** KYC applications awaiting review + oldest age. */
  verifications_pending: { count: number; oldest_age_secs: number | null };
  /** Active products out of / low on effective stock. */
  stock_alerts: { out_of_stock: number; low_stock: number };
  /** New users and stores created today (Dhaka). */
  growth_today: { new_users: number; new_stores: number };
  stores_suspended: number;
  /** Promotions live right now. */
  active_promotions: number;
  /** The flash sale live right now, when one is. */
  live_flash_sale: { id: string; title: string; ends_at: string } | null;
}

/** GET /v1/admin/metrics — admin only (the API answers 403 otherwise). */
export function getAdminMetrics(token: string): Promise<AdminMetrics> {
  return call("/v1/admin/metrics", { token });
}

// ---------------------------------------------------------------------------
// Merchandising (Wave 52): home banners, collections, flash
// sales, the home feed, and the event beacon. The admin
// writes are JWT-admin only on the API side (API keys are
// refused on the whole /v1/admin/* prefix); the feed and the
// collection landing read are public.
// ---------------------------------------------------------------------------

/** One home banner as the API serves it (admin + feed share the shape). */
export interface HomeBanner {
  id: string;
  title: string;
  subtitle: string | null;
  link_url: string | null;
  /** Display URL: the sized upload or the hotlink; null = text-only. */
  image_url: string | null;
  position: number;
  starts_at: string | null;
  ends_at: string | null;
  is_active: boolean;
  created_at: string;
  updated_at: string;
}

/**
 * One banner as the ADMIN surface serves it (admin banners
 * remake): the shared HomeBanner facts plus the
 * server-derived lifecycle, the image-source kind, and the
 * stored hotlink (the editor shows and clears it; the
 * public feed shape never carries it).
 */
export interface AdminBanner extends HomeBanner {
  /** live | scheduled | expired | inactive. */
  status: string;
  /** upload | external | none. */
  image_source: string;
  external_image_url: string | null;
}

/** Human label for an admin banner's lifecycle status. */
export function bannerStatusLabel(status: string): string {
  switch (status) {
    case "live":
      return "এখন লাইভ — Live now";
    case "scheduled":
      return "সময়সূচিতে — Scheduled";
    case "expired":
      return "মেয়াদ শেষ — Expired";
    case "inactive":
      return "বন্ধ — Inactive";
    default:
      return status;
  }
}

/**
 * The whole-queue banner summary: the four lifecycle
 * buckets partition the queue, as does the image split;
 * ending_within_* are live-subsets; in_feed/overflow state
 * the home feed's 10-banner cap honestly.
 */
export interface AdminBannerSummary {
  total: number;
  live: number;
  scheduled: number;
  expired: number;
  inactive: number;
  with_upload: number;
  with_external_image: number;
  text_only: number;
  ending_within_24h: number;
  ending_within_7d: number;
  in_feed: number;
  overflow: number;
}

export interface AdminBannerList {
  items: AdminBanner[];
  total: number;
  page: number;
  limit: number;
  summary: AdminBannerSummary;
}

/**
 * One banner's admin detail: the list row plus its audit
 * history and raw click-event counts (the public beacon's
 * counts — bots and repeats included; no impressions
 * exist, so there is no CTR).
 */
export interface AdminBannerDetail extends AdminBanner {
  clicks_total: number;
  clicks_today: number;
  audit_entries: AdminAuditEntry[];
}

/**
 * The banner write payload (create: title required;
 * update: all optional). On update, a text field clears by
 * sending an empty string, and a window bound clears by
 * sending an explicit null (absent = keep the stored
 * bound).
 */
export interface BannerInput {
  title?: string;
  subtitle?: string | null;
  link_url?: string | null;
  external_image_url?: string | null;
  position?: number;
  starts_at?: string | null;
  ends_at?: string | null;
  is_active?: boolean;
}

/** GET /v1/admin/banners — the admin queue (filters + whole-queue summary). */
export function listAdminBanners(
  token: string,
  params?: {
    page?: number;
    limit?: number;
    status?: string;
    q?: string;
    sort?: string;
  }
): Promise<AdminBannerList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.status) search.set("status", params.status);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  const qs = search.toString();
  return call(`/v1/admin/banners${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/banners/:id — detail with audit history + click counts. */
export function getAdminBanner(
  token: string,
  id: string
): Promise<AdminBannerDetail> {
  return call(`/v1/admin/banners/${encodeURIComponent(id)}`, { token });
}

/**
 * PUT /v1/admin/banners — reorder the whole carousel: the
 * ids name every banner exactly once, in the new order;
 * positions are restamped 0..n server-side.
 */
export function reorderAdminBanners(
  token: string,
  ids: string[]
): Promise<{ reordered: boolean; count: number }> {
  return call("/v1/admin/banners", { method: "PUT", token, body: { ids } });
}

/** POST /v1/admin/banners. */
export function createAdminBanner(
  token: string,
  input: BannerInput & { title: string }
): Promise<HomeBanner> {
  return call("/v1/admin/banners", { method: "POST", token, body: input });
}

/** PATCH /v1/admin/banners/:id — set-only optional fields. */
export function updateAdminBanner(
  token: string,
  id: string,
  input: BannerInput
): Promise<HomeBanner> {
  return call(`/v1/admin/banners/${id}`, { method: "PATCH", token, body: input });
}

/** DELETE /v1/admin/banners/:id (uploaded objects are removed too). */
export function deleteAdminBanner(
  token: string,
  id: string
): Promise<{ deleted: boolean; id: string }> {
  return call(`/v1/admin/banners/${id}`, { method: "DELETE", token });
}

/**
 * POST /v1/admin/banners/:id/image — upload the banner's
 * image through the media pipeline (multipart, the `file`
 * field). Becomes the banner's one image source.
 */
export function uploadAdminBannerImage(
  token: string,
  id: string,
  file: File
): Promise<HomeBanner> {
  const form = new FormData();
  form.append("file", file);
  return callForm(`/v1/admin/banners/${id}/image`, form, { token });
}

/** DELETE /v1/admin/banners/:id/image — remove the uploaded image. */
export function deleteAdminBannerImage(
  token: string,
  id: string
): Promise<HomeBanner> {
  return call(`/v1/admin/banners/${id}/image`, { method: "DELETE", token });
}

/** One curated collection (membership lives in the detail shape). */
export interface MerchCollection {
  id: string;
  slug: string;
  title: string;
  subtitle: string | null;
  is_active: boolean;
  position: number;
  created_at: string;
  updated_at: string;
}

/** A collection plus its products in membership order. */
export interface MerchCollectionDetail extends MerchCollection {
  products: Product[];
}

/**
 * One collection as the ADMIN surface serves it (admin
 * collections remake): the stored row plus its membership
 * counts — every member, and the members the public
 * surfaces would show right now. The gap between the two
 * is members visitors cannot see.
 */
export interface AdminCollection extends MerchCollection {
  product_count: number;
  visible_product_count: number;
}

/**
 * The whole-queue collection summary: total = active +
 * inactive; empty / with_hidden_members are triage
 * signals that overlap the buckets; collection_views_total
 * is the lifetime beacon count and includes views of
 * since-deleted collections; in_feed/overflow state the
 * home feed's 4-collection cap honestly.
 */
export interface AdminCollectionSummary {
  total: number;
  active: number;
  inactive: number;
  empty: number;
  with_hidden_members: number;
  collection_views_total: number;
  in_feed: number;
  overflow: number;
}

export interface AdminCollectionList {
  items: AdminCollection[];
  total: number;
  page: number;
  limit: number;
  summary: AdminCollectionSummary;
}

/**
 * One member of an admin collection detail: the product
 * plus whether the public surfaces would show it right now
 * (active product, active store, not taken down).
 */
export interface AdminCollectionMember extends Product {
  publicly_visible: boolean;
}

/**
 * One collection's admin detail: the list row, the
 * COMPLETE membership with per-member visibility, its raw
 * view-event counts (the public beacon's counts — bots and
 * repeats included) and its audit history.
 */
export interface AdminCollectionDetail extends AdminCollection {
  products: AdminCollectionMember[];
  views_total: number;
  views_today: number;
  audit_entries: AdminAuditEntry[];
}

export interface CollectionInput {
  slug?: string;
  title?: string;
  subtitle?: string | null;
  is_active?: boolean;
  position?: number;
}

/** GET /v1/admin/collections — the admin queue (filters + whole-queue summary). */
export function listAdminCollections(
  token: string,
  params?: {
    page?: number;
    limit?: number;
    status?: string;
    q?: string;
    sort?: string;
  }
): Promise<AdminCollectionList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.status) search.set("status", params.status);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  const qs = search.toString();
  return call(`/v1/admin/collections${qs ? `?${qs}` : ""}`, { token });
}

/** POST /v1/admin/collections. */
export function createAdminCollection(
  token: string,
  input: CollectionInput & { slug: string; title: string }
): Promise<MerchCollection> {
  return call("/v1/admin/collections", { method: "POST", token, body: input });
}

/** GET /v1/admin/collections/:id — detail with full membership, visibility flags, view counts + audit history. */
export function getAdminCollection(
  token: string,
  id: string
): Promise<AdminCollectionDetail> {
  return call(`/v1/admin/collections/${id}`, { token });
}

/**
 * PUT /v1/admin/collections — reorder all collections: the
 * ids name every collection exactly once, in the new
 * order; positions are restamped 0..n server-side.
 */
export function reorderAdminCollections(
  token: string,
  ids: string[]
): Promise<{ reordered: boolean; count: number }> {
  return call("/v1/admin/collections", { method: "PUT", token, body: { ids } });
}

/** PATCH /v1/admin/collections/:id. */
export function updateAdminCollection(
  token: string,
  id: string,
  input: CollectionInput
): Promise<MerchCollection> {
  return call(`/v1/admin/collections/${id}`, {
    method: "PATCH",
    token,
    body: input,
  });
}

/** DELETE /v1/admin/collections/:id (membership cascades). */
export function deleteAdminCollection(
  token: string,
  id: string
): Promise<{ deleted: boolean; id: string }> {
  return call(`/v1/admin/collections/${id}`, { method: "DELETE", token });
}

/**
 * PUT /v1/admin/collections/:id/products — replace the
 * membership with this ordered list (the list IS the order).
 */
export function setAdminCollectionProducts(
  token: string,
  id: string,
  productIds: string[]
): Promise<MerchCollectionDetail> {
  return call(`/v1/admin/collections/${id}/products`, {
    method: "PUT",
    token,
    body: { product_ids: productIds },
  });
}

/** GET /v1/collections/:slug — the public landing data (404 when unpublished). */
export function getCollection(slug: string): Promise<MerchCollectionDetail> {
  return call(`/v1/collections/${encodeURIComponent(slug)}`);
}

/** One flash sale as the admin lists serve it. */
export interface FlashSale {
  id: string;
  title: string;
  starts_at: string;
  ends_at: string;
  is_active: boolean;
  item_count: number;
  created_at: string;
  updated_at: string;
}

/** One flash sale as the ADMIN surface serves it: the sale
 * plus its server-derived lifecycle (admin flash sales
 * remake — the page no longer re-derives it in the browser). */
export interface AdminFlashSale extends FlashSale {
  /** live | scheduled | expired | inactive. */
  status: string;
}

/** The admin flash-sale queue's whole-queue summary. */
export interface AdminFlashSaleSummary {
  total: number;
  live: number;
  scheduled: number;
  expired: number;
  inactive: number;
  empty: number;
  items_total: number;
  units_sold_total: number;
  ending_within_24h: number;
  ending_within_7d: number;
}

export interface AdminFlashSaleList {
  items: AdminFlashSale[];
  total: number;
  page: number;
  limit: number;
  summary: AdminFlashSaleSummary;
}

/** The reader-facing label for one flash-sale lifecycle. */
export function flashSaleStatusLabel(status: string): string {
  switch (status) {
    case "live":
      return "এখন লাইভ — Live now";
    case "scheduled":
      return "সময়সূচিতে — Scheduled";
    case "expired":
      return "মেয়াদ শেষ — Expired";
    case "inactive":
      return "বন্ধ — Inactive";
    default:
      return status;
  }
}

/** One flash sale item in the admin editor: terms + live cap accounting. */
export interface FlashSaleItemView {
  product_id: string;
  product_title: string;
  base_price_poisha: number;
  sale_price_poisha: number;
  stock_cap: number | null;
  sold_at_sale: number;
  cap_remaining: number | null;
}

/** One flash sale item in the ADMIN detail: the editor's
 * view plus the owning store and the visibility facts —
 * a live sale can carry an item nobody can buy (draft,
 * taken down, suspended store), and the detail says so. */
export interface AdminFlashSaleItemView extends FlashSaleItemView {
  store_id: string;
  store_slug: string;
  store_name: string;
  product_status: string;
  store_status: string;
  admin_hidden_at: string | null;
  publicly_visible: boolean;
}

/** A flash sale's admin detail: sale + items + audit history. */
export interface AdminFlashSaleDetail extends AdminFlashSale {
  items: AdminFlashSaleItemView[];
  units_sold_total: number;
  audit_entries: AdminAuditEntry[];
}

export interface FlashSaleInput {
  title?: string;
  starts_at?: string;
  ends_at?: string;
  is_active?: boolean;
}

/** One item of the replace-items payload (prices in poisha). */
export interface FlashSaleItemInput {
  product_id: string;
  sale_price_poisha: number;
  stock_cap?: number | null;
}

/** GET /v1/admin/flash-sales — the admin queue (filters + whole-queue summary). */
export function listAdminFlashSales(
  token: string,
  params?: {
    page?: number;
    limit?: number;
    status?: string;
    q?: string;
    sort?: string;
  }
): Promise<AdminFlashSaleList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.status) search.set("status", params.status);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  const qs = search.toString();
  return call(`/v1/admin/flash-sales${qs ? `?${qs}` : ""}`, { token });
}

/** POST /v1/admin/flash-sales. */
export function createAdminFlashSale(
  token: string,
  input: FlashSaleInput & { title: string; starts_at: string; ends_at: string }
): Promise<FlashSale> {
  return call("/v1/admin/flash-sales", { method: "POST", token, body: input });
}

/** GET /v1/admin/flash-sales/:id — the sale + item views + audit history. */
export function getAdminFlashSale(
  token: string,
  id: string
): Promise<AdminFlashSaleDetail> {
  return call(`/v1/admin/flash-sales/${id}`, { token });
}

/** PATCH /v1/admin/flash-sales/:id. */
export function updateAdminFlashSale(
  token: string,
  id: string,
  input: FlashSaleInput
): Promise<FlashSale> {
  return call(`/v1/admin/flash-sales/${id}`, {
    method: "PATCH",
    token,
    body: input,
  });
}

/** DELETE /v1/admin/flash-sales/:id (items cascade). */
export function deleteAdminFlashSale(
  token: string,
  id: string
): Promise<{ deleted: boolean; id: string }> {
  return call(`/v1/admin/flash-sales/${id}`, { method: "DELETE", token });
}

/**
 * PUT /v1/admin/flash-sales/:id/items — replace the item
 * list. Every price is validated against the product's
 * current base price on the API (a genuine reduction only).
 */
export function setAdminFlashSaleItems(
  token: string,
  id: string,
  items: FlashSaleItemInput[]
): Promise<AdminFlashSaleDetail> {
  return call(`/v1/admin/flash-sales/${id}/items`, {
    method: "PUT",
    token,
    body: { items },
  });
}

/** One category tile of the home feed. */
export interface HomeCategory {
  category: string;
  product_count: number;
  image_url: string | null;
}

/** One flash card of the home feed: the product view + the sale terms. */
export interface HomeFlashItem extends Product {
  sale_price_poisha: number;
  stock_cap: number | null;
  sold_at_sale: number;
}

/** The feed's flash sale block (null in the feed when no sale is live). */
export interface HomeFlashSale {
  id: string;
  title: string;
  starts_at: string;
  ends_at: string;
  items: HomeFlashItem[];
}

/** One collection section of the home feed. */
export interface HomeCollectionSection extends MerchCollection {
  products: Product[];
}

/** One featured (verified) store tile of the home feed. */
export interface FeaturedStore {
  id: string;
  slug: string;
  name: string;
  logo_url: string | null;
  banner_url: string | null;
  brand_color: string | null;
  verified_tier: string;
  product_count: number;
}

/** GET /v1/home — everything the home page renders, in one response. */
export interface HomeFeed {
  banners: HomeBanner[];
  categories: HomeCategory[];
  /**
   * Wave 56: the taxonomy strip — top-level managed
   * category nodes, featured first. Additive; the legacy
   * `categories` tiles above are unchanged.
   */
  taxonomy: CategoryTreeNode[];
  flash_sale: HomeFlashSale | null;
  collections: HomeCollectionSection[];
  new_arrivals: Product[];
  top_rated: Product[];
  best_sellers: Product[];
  promoted: Product[];
  featured_stores: FeaturedStore[];
}

/** GET /v1/home — the public home feed. */
export function getHomeFeed(): Promise<HomeFeed> {
  return call("/v1/home");
}

/** GET /v1/categories — the full category list (Wave 53). */
export interface CategoryList {
  categories: HomeCategory[];
  /**
   * Wave 56: the managed taxonomy tree (additive — the
   * `categories` aggregate above is byte-identical to the
   * Wave 53 response). Absent only when the caller asks
   * for `?flat=1`.
   */
  tree?: CategoryTreeNode[];
}

/**
 * GET /v1/categories — every category label in the
 * catalogue with its product count and cover image, from
 * the same aggregate the home feed's tiles use (one
 * vocabulary, two surfaces). Sorted by count desc. Since
 * Wave 56 the response also carries the taxonomy `tree`.
 */
export function getCategories(): Promise<CategoryList> {
  return call("/v1/categories");
}

// ---------------------------------------------------------------------------
// Category taxonomy (Wave 56)
// ---------------------------------------------------------------------------

/** One breadcrumb entry of a taxonomy path (Wave 56). */
export interface CategoryPathEntry {
  id: string;
  slug: string;
  name_en: string;
  name_bn: string | null;
}

/**
 * One node of the managed category tree (Wave 56).
 * `product_count` rolls the whole subtree up;
 * `own_product_count` counts only directly linked
 * products. Counts cover visible products (active
 * products of active stores), like every public surface.
 */
export interface CategoryTreeNode {
  id: string;
  parent_id: string | null;
  slug: string;
  name_en: string;
  name_bn: string | null;
  /** A key into the built-in icon set — never an image URL. */
  icon_key: string;
  sort_order: number;
  is_active: boolean;
  is_featured: boolean;
  depth: number;
  product_count: number;
  own_product_count: number;
  image_url: string | null;
  children: CategoryTreeNode[];
}

/** GET /v1/categories/tree — the public taxonomy tree. */
export function getCategoryTree(): Promise<{ tree: CategoryTreeNode[] }> {
  return call("/v1/categories/tree");
}

/** One node's public detail: the tree node + its breadcrumb path. */
export interface CategoryDetail {
  category: CategoryTreeNode;
  path: CategoryPathEntry[];
}

/**
 * GET /v1/categories/:slug — one active node's detail.
 * Rejects (404) for unknown or inactive slugs; callers
 * that treat a slug as "maybe a legacy label" catch and
 * fall back.
 */
export function getCategoryBySlug(slug: string): Promise<CategoryDetail> {
  return call(`/v1/categories/${encodeURIComponent(slug)}`);
}

/**
 * GET /v1/categories/:slug/products — the node's subtree
 * product list (the plain list scoped to the subtree;
 * the faceted browse stays the richer surface). Rejects
 * (404) for unknown or inactive slugs.
 */
export function getCategoryProducts(
  slug: string,
  params: { page?: number; limit?: number; sort?: string } = {}
): Promise<ProductList> {
  const query = new URLSearchParams();
  if (params.page !== undefined) query.set("page", String(params.page));
  if (params.limit !== undefined) query.set("limit", String(params.limit));
  if (params.sort) query.set("sort", params.sort);
  const qs = query.toString();
  return call(
    `/v1/categories/${encodeURIComponent(slug)}/products${qs ? `?${qs}` : ""}`
  );
}

/** One of a store's top taxonomy categories (Wave 56). */
export interface StoreCategorySpecialty {
  id: string;
  slug: string;
  name_en: string;
  name_bn: string | null;
  icon_key: string;
  product_count: number;
  path: CategoryPathEntry[];
}

/**
 * GET /v1/stores/:slug/categories — the store's taxonomy
 * specialisation: its top categories by linked active
 * products, computed from real product links.
 */
export function getStoreCategories(
  slug: string
): Promise<{ store_slug: string; categories: StoreCategorySpecialty[] }> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/categories`);
}

/** A suggested label resolved into the taxonomy (Wave 56). */
export interface SuggestedCategoryNode {
  id: string;
  slug: string;
  name_en: string;
  name_bn: string | null;
  icon_key: string;
  /** The text label this node was resolved from. */
  label: string;
  product_count: number;
  path: CategoryPathEntry[];
}

/** The admin's flat view of one category (Wave 56). */
export interface CategoryAdminView {
  id: string;
  parent_id: string | null;
  slug: string;
  name_en: string;
  name_bn: string | null;
  icon_key: string;
  sort_order: number;
  is_active: boolean;
  is_featured: boolean;
  depth: number;
  child_count: number;
  /** Products linked in ANY status — the delete guard's number. */
  product_count: number;
  created_at: string;
  updated_at: string;
}

/**
 * Whole-taxonomy counts on the admin category list (admin
 * categories remake): computed over EVERY node, never over
 * the filtered items.
 */
export interface CategoryAdminSummary {
  total: number;
  active: number;
  inactive: number;
  featured: number;
  roots: number;
  leaves: number;
  with_products: number;
  max_depth: number;
}

/** The admin category list envelope (tree display order). */
export interface CategoryAdminList {
  items: CategoryAdminView[];
  total: number;
  summary: CategoryAdminSummary;
}

/**
 * GET /v1/admin/categories/:id — the admin detail (admin
 * categories remake): the flat view plus the node's
 * breadcrumb path and its recent audit history.
 */
export interface AdminCategoryDetail extends CategoryAdminView {
  path: CategoryPathEntry[];
  audit_entries: AdminAuditEntry[];
}

/** The admin's create-category payload (Wave 56). */
export interface CreateCategoryInput {
  slug: string;
  name_en: string;
  name_bn?: string;
  parent_id?: string;
  icon_key?: string;
  sort_order?: number;
  is_active?: boolean;
  is_featured?: boolean;
}

/**
 * The admin's patch-category payload (Wave 56).
 * `parent_id` is tri-state: omit to keep, null to move to
 * the top level, a value to reparent.
 */
export interface UpdateCategoryInput {
  slug?: string;
  name_en?: string;
  name_bn?: string;
  parent_id?: string | null;
  icon_key?: string;
  sort_order?: number;
  is_active?: boolean;
  is_featured?: boolean;
}

/**
 * GET /v1/admin/categories — the flat admin list, with
 * optional search / status / featured filters (admin
 * categories remake). The response summary always
 * describes the whole taxonomy.
 */
export function listAdminCategories(
  token: string,
  params?: { q?: string; status?: string; featured?: boolean }
): Promise<CategoryAdminList> {
  const search = new URLSearchParams();
  if (params?.q) search.set("q", params.q);
  if (params?.status) search.set("status", params.status);
  if (params?.featured !== undefined)
    search.set("featured", String(params.featured));
  const qs = search.toString();
  return call(`/v1/admin/categories${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/categories/:id — one category's admin detail. */
export function getAdminCategory(
  token: string,
  id: string
): Promise<AdminCategoryDetail> {
  return call(`/v1/admin/categories/${id}`, { token });
}

/** GET /v1/admin/categories/tree — the full tree, inactive nodes included. */
export function getAdminCategoryTree(
  token: string
): Promise<{ tree: CategoryTreeNode[] }> {
  return call("/v1/admin/categories/tree", { token });
}

/** POST /v1/admin/categories — create (audited). */
export function createCategory(
  token: string,
  input: CreateCategoryInput
): Promise<CategoryAdminView> {
  return call("/v1/admin/categories", { method: "POST", token, body: input });
}

/** PATCH /v1/admin/categories/:id — patch (audited). */
export function updateCategory(
  token: string,
  id: string,
  patch: UpdateCategoryInput
): Promise<CategoryAdminView> {
  return call(`/v1/admin/categories/${id}`, {
    method: "PATCH",
    token,
    body: patch,
  });
}

/** DELETE /v1/admin/categories/:id — guarded delete (audited). */
export function deleteCategory(
  token: string,
  id: string
): Promise<{ deleted: boolean; id: string }> {
  return call(`/v1/admin/categories/${id}`, { method: "DELETE", token });
}

/** PUT /v1/admin/categories/reorder — bulk sort_order update (audited). */
export function reorderCategories(
  token: string,
  items: { id: string; sort_order: number }[]
): Promise<CategoryAdminList> {
  return call("/v1/admin/categories/reorder", {
    method: "PUT",
    token,
    body: { items },
  });
}

/** What a category merge did (Wave 56). */
export interface MergeCategoryReport {
  target: CategoryAdminView;
  products_moved: number;
  children_moved: number;
}

/** POST /v1/admin/categories/:id/merge — merge into target (audited). */
export function mergeCategory(
  token: string,
  id: string,
  targetId: string
): Promise<MergeCategoryReport> {
  return call(`/v1/admin/categories/${id}/merge`, {
    method: "POST",
    token,
    body: { target_id: targetId },
  });
}

/**
 * GET /v1/admin/categories/:id/products — every product
 * linked into the node's subtree, any status (the
 * drill-in behind the delete guard's count).
 */
export function getAdminCategoryProducts(
  token: string,
  id: string,
  params?: { page?: number; limit?: number; status?: string }
): Promise<ProductList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.status) search.set("status", params.status);
  const qs = search.toString();
  return call(`/v1/admin/categories/${id}/products${qs ? `?${qs}` : ""}`, {
    token,
  });
}

/**
 * One row of the taxonomy import/export format (Wave 56):
 * slug-keyed, parents by slug, so a tree moves between
 * environments. On import, `slug` may be omitted (derived
 * from the English name).
 */
export interface TaxonomyPortRow {
  slug?: string | null;
  parent_slug?: string | null;
  name_en: string;
  name_bn?: string | null;
  icon_key?: string | null;
  sort_order?: number | null;
  is_active?: boolean | null;
  is_featured?: boolean | null;
}

/** GET /v1/admin/categories/export — the whole tree as slug-keyed rows. */
export function exportTaxonomy(
  token: string
): Promise<{ categories: TaxonomyPortRow[] }> {
  return call("/v1/admin/categories/export", { token });
}

/** What a taxonomy import did (Wave 56). */
export interface TaxonomyImportReport {
  created: number;
  updated: number;
  slugs: string[];
}

/** POST /v1/admin/categories/import — slug-keyed upsert (audited). */
export function importTaxonomy(
  token: string,
  categories: TaxonomyPortRow[]
): Promise<TaxonomyImportReport> {
  return call("/v1/admin/categories/import", {
    method: "POST",
    token,
    body: { categories },
  });
}

/**
 * A saved search's filter set (Wave 53): exactly the
 * browse's filters minus pagination. The API stores the
 * canonical form — lists deduplicated, the sort spelled
 * out — so what comes back can differ slightly from what
 * was sent.
 */
export interface SavedSearchFilters {
  q: string | null;
  categories: string[];
  store_slugs: string[];
  min_price_poisha: number | null;
  max_price_poisha: number | null;
  min_rating: number | null;
  in_stock: boolean;
  on_sale: boolean;
  sort: string | null;
}

/** One saved search (Wave 53): the buyer's own browse state. */
export interface SavedSearch {
  id: string;
  name: string;
  filters: SavedSearchFilters;
  created_at: string;
}

/** The saved-search list envelope: the caller's own, newest first. */
export interface SavedSearchList {
  items: SavedSearch[];
  total: number;
}

/** GET /v1/buyer/saved-searches — the caller's saved searches. */
export function listSavedSearches(token: string): Promise<SavedSearchList> {
  return call("/v1/buyer/saved-searches", { token });
}

/** POST /v1/buyer/saved-searches — save the current browse state. */
export function createSavedSearch(
  token: string,
  name: string,
  filters: SavedSearchFilters
): Promise<SavedSearch> {
  return call("/v1/buyer/saved-searches", {
    method: "POST",
    token,
    body: { name, filters },
  });
}

/** DELETE /v1/buyer/saved-searches/{id} — remove one (owner only). */
export function deleteSavedSearch(token: string, id: string): Promise<void> {
  return call(`/v1/buyer/saved-searches/${encodeURIComponent(id)}`, {
    method: "DELETE",
    token,
  });
}

/** One row of the admin top-searches list (Wave 53). */
export interface TopSearch {
  query_text: string;
  searches: number;
  avg_results: number;
}

/** One row of the admin zero-result list (Wave 53). */
export interface ZeroResultSearch {
  query_text: string;
  searches: number;
  /** Of `searches`, how many ran with no narrowing filters recorded. */
  bare_searches: number;
  last_searched_at: string;
}

/** One row of the admin top filter-combinations list (Wave 53). */
export interface TopFilterCombination {
  filters: SavedSearchFilters;
  searches: number;
  avg_results: number;
}

/**
 * GET /v1/admin/search-analytics (Wave 53; remade as
 * admin-remake surface 20): the trailing rolling
 * window's search totals, most-run query texts,
 * zero-result texts and top filter combinations — each
 * list truncated to 10. Terms are grouped case- and
 * spacing-insensitively and shown in their most recent
 * spelling; number-shaped terms are masked server-side.
 * The underlying log carries no user id by design —
 * this is catalogue-gap data, not tracking.
 */
export interface SearchAnalytics {
  window_days: number;
  /** Exact rolling-window bounds (ISO instants) the figures cover. */
  window_start: string;
  window_end: string;
  total_searches: number;
  /** Logged calls that carried text — the zero-result share's denominator. */
  text_searches: number;
  /** All logged text calls that returned nothing (never a top-10 sum). */
  zero_result_total: number;
  top_searches: TopSearch[];
  zero_result_searches: ZeroResultSearch[];
  top_filter_combinations: TopFilterCombination[];
}

/** GET /v1/admin/search-analytics — admin only; `days` widens the window. */
export function getSearchAnalytics(
  token: string,
  days?: number
): Promise<SearchAnalytics> {
  const qs = days ? `?days=${days}` : "";
  return call(`/v1/admin/search-analytics${qs}`, { token });
}

/** One popular search text (Wave 53). */
export interface PopularSearch {
  query_text: string;
  searches: number;
}

/** GET /v1/search/popular — the public popular-searches payload. */
export interface PopularSearches {
  window_days: number;
  searches: PopularSearch[];
}

/**
 * GET /v1/search/popular — the most-run search texts of
 * the trailing window, from the identifier-free analytics
 * log. Powers the search box's popular list.
 */
export function getPopularSearches(): Promise<PopularSearches> {
  return call("/v1/search/popular");
}

/**
 * GET /v1/admin/home-preview?at= — the feed as of a
 * scheduled instant (admin only), for verifying a campaign
 * before it goes live. Omit `at` for "now".
 */
export function getAdminHomePreview(
  token: string,
  at?: string
): Promise<HomeFeed> {
  const qs = at ? `?at=${encodeURIComponent(at)}` : "";
  return call(`/v1/admin/home-preview${qs}`, { token });
}

export type MerchEventKind = "banner_click" | "collection_view";

/**
 * POST /v1/merch/events — the fire-and-forget engagement
 * beacon. Callers must never await it on a navigation path
 * and never surface its failure: a lost count is acceptable,
 * a blocked click is not.
 */
export function recordMerchEvent(kind: MerchEventKind, targetId: string): void {
  void call("/v1/merch/events", {
    method: "POST",
    body: { kind, target_id: targetId },
  }).catch(() => {
    // The beacon is best-effort by design (see the API's
    // migration 0047 note): counts inform, they never gate.
  });
}

/** One of the seller's products inside the live flash sale (Wave 52). */
export interface SellerFlashItem {
  product_id: string;
  product_title: string;
  store_slug: string;
  base_price_poisha: number;
  sale_price_poisha: number;
  stock_cap: number | null;
  sold_at_sale: number;
  cap_remaining: number | null;
}

/** The live flash sale from the seller's seat (Wave 52). */
export interface SellerFlashSale {
  sale_id: string;
  title: string;
  starts_at: string;
  ends_at: string;
  items: SellerFlashItem[];
}

/**
 * GET /v1/seller/flash-sale — the caller's products inside
 * the flash sale live right now, with the cap accounting.
 * Null when no sale is live.
 */
export function getSellerFlashSale(
  token: string
): Promise<SellerFlashSale | null> {
  return call("/v1/seller/flash-sale", { token });
}

/** One recent merchandising event (Wave 52), target title resolved. */
export interface MerchEventView {
  id: number;
  kind: MerchEventKind;
  target_id: string;
  target_title: string | null;
  created_at: string;
}

/** GET /v1/admin/merch-events — the most recent engagement events. */
export function listAdminMerchEvents(
  token: string,
  limit?: number
): Promise<MerchEventView[]> {
  const qs = limit ? `?limit=${limit}` : "";
  return call(`/v1/admin/merch-events${qs}`, { token });
}

// ---------------------------------------------------------------------------
// Wave 54 extension — store collections
// ---------------------------------------------------------------------------

/**
 * One store collection: the seller's own curated shelf.
 * `product_count` counts ACTIVE members on public reads
 * and ALL members on the seller's own reads (documented
 * at the endpoints); the cover is the first member's
 * primary image.
 */
export interface StoreCollection {
  id: string;
  store_id: string;
  slug: string;
  title: string;
  description: string | null;
  product_count: number;
  cover_image_url: string | null;
  created_at: string;
  updated_at: string;
}

export interface StoreCollectionList {
  items: StoreCollection[];
  total: number;
}

/** GET /v1/stores/{slug}/collections — the store's public shelves. */
export function listStoreCollections(
  slug: string
): Promise<StoreCollectionList> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/collections`);
}

/** One public collection page: the collection plus its active products. */
export interface PublicStoreCollection extends StoreCollection {
  products: Product[];
  total: number;
  page: number;
  limit: number;
}

/** GET /v1/stores/{slug}/collections/{cslug} — one shelf, products in seller order. */
export function getStoreCollection(
  slug: string,
  collectionSlug: string,
  params?: { page?: number; limit?: number }
): Promise<PublicStoreCollection> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(
    `/v1/stores/${encodeURIComponent(slug)}/collections/${encodeURIComponent(collectionSlug)}${qs ? `?${qs}` : ""}`
  );
}

/** GET /v1/seller/store/collections — the seller's own shelves (all members counted). */
export function listSellerCollections(
  token: string
): Promise<StoreCollectionList> {
  return call("/v1/seller/store/collections", { token });
}

/** The seller detail of one collection: the shelf plus member ids in order. */
export interface SellerCollectionDetail extends StoreCollection {
  product_ids: string[];
}

/** GET /v1/seller/store/collections/{id} — one shelf with its membership. */
export function getSellerCollection(
  token: string,
  collectionId: string
): Promise<SellerCollectionDetail> {
  return call(
    `/v1/seller/store/collections/${encodeURIComponent(collectionId)}`,
    { token }
  );
}

export interface StoreCollectionInput {
  slug?: string;
  title?: string;
  description?: string;
}

/** POST /v1/seller/store/collections — create one shelf. */
export function createStoreCollection(
  token: string,
  input: StoreCollectionInput
): Promise<StoreCollection> {
  return call("/v1/seller/store/collections", {
    method: "POST",
    token,
    body: input,
  });
}

/** PUT /v1/seller/store/collections/{id} — merge-update one shelf. */
export function updateStoreCollection(
  token: string,
  collectionId: string,
  input: StoreCollectionInput
): Promise<StoreCollection> {
  return call(
    `/v1/seller/store/collections/${encodeURIComponent(collectionId)}`,
    { method: "PUT", token, body: input }
  );
}

/** DELETE /v1/seller/store/collections/{id} — remove a shelf (products untouched). */
export function deleteStoreCollection(
  token: string,
  collectionId: string
): Promise<{ deleted: boolean }> {
  return call(
    `/v1/seller/store/collections/${encodeURIComponent(collectionId)}`,
    { method: "DELETE", token }
  );
}

/** PUT /v1/seller/store/collections/{id}/products — replace the membership (ordered). */
export function setStoreCollectionProducts(
  token: string,
  collectionId: string,
  productIds: string[]
): Promise<StoreCollection> {
  return call(
    `/v1/seller/store/collections/${encodeURIComponent(collectionId)}/products`,
    { method: "PUT", token, body: { product_ids: productIds } }
  );
}

// ---------------------------------------------------------------------------
// Wave 54 extension — follows feed, suggestions, follower stats
// ---------------------------------------------------------------------------

/** The follows feed envelope: the rail's products + their count. */
export interface FollowFeed {
  items: Product[];
  total: number;
}

/** GET /v1/follows/feed — newest products across the stores the caller follows. */
export function getFollowsFeed(token: string): Promise<FollowFeed> {
  return call("/v1/follows/feed", { token });
}

/** One suggested store: the store plus its ranking signals. */
export interface SuggestedStore extends Store {
  follower_count: number;
  rating_avg: number | null;
  rating_count: number;
  product_count: number;
}

export interface SuggestedStoreList {
  items: SuggestedStore[];
  total: number;
}

/** GET /v1/follows/suggested — popular, well-rated stores the caller does not follow yet. */
export function getSuggestedStores(
  token: string
): Promise<SuggestedStoreList> {
  return call("/v1/follows/suggested", { token });
}

/** One day of the seller's follower-growth series. */
export interface FollowerDay {
  date: string;
  new_followers: number;
}

/** The seller's follower statistics (total, recent gains, 30-day series). */
export interface FollowerStats {
  total: number;
  last_7_days: number;
  last_30_days: number;
  daily: FollowerDay[];
}

/** GET /v1/seller/followers/stats — the caller's own store's follower growth. */
export function getSellerFollowerStats(token: string): Promise<FollowerStats> {
  return call("/v1/seller/followers/stats", { token });
}

// ---------------------------------------------------------------------------
// Wave 54 extension — the user's notification inbox
// ---------------------------------------------------------------------------

/** One notification in the owner's inbox. */
export interface UserNotification {
  id: string;
  kind: string;
  body: string;
  /** Delivery status: pending | sending | sent | failed. */
  status: string;
  created_at: string;
  sent_at: string | null;
  read_at: string | null;
}

export interface UserNotificationList {
  items: UserNotification[];
  total: number;
  unread_count: number;
  page: number;
  limit: number;
}

/** GET /v1/notifications — the signed-in user's own inbox, newest first. */
export function listMyNotifications(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<UserNotificationList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/notifications${qs ? `?${qs}` : ""}`, { token });
}

/** POST /v1/notifications/{id}/read — mark one of mine read. */
export function markNotificationRead(
  token: string,
  notificationId: string
): Promise<UserNotification> {
  return call(
    `/v1/notifications/${encodeURIComponent(notificationId)}/read`,
    { method: "POST", token }
  );
}

/** PUT /v1/notifications — mark all of mine read; returns how many changed. */
export function markAllNotificationsRead(
  token: string
): Promise<{ marked_read: number }> {
  return call("/v1/notifications", { method: "PUT", token });
}

// ---------------------------------------------------------------------------
// Wave 54 extension — helpful votes + follow mute + question sort
// ---------------------------------------------------------------------------

/** One review's helpful state for the signed-in viewer. */
export interface HelpfulState {
  review_id: string;
  helpful: boolean;
  helpful_count: number;
}

/** GET /v1/reviews/{id}/helpful — my vote state + the total. */
export function getReviewHelpfulState(
  token: string,
  reviewId: string
): Promise<HelpfulState> {
  return call(`/v1/reviews/${encodeURIComponent(reviewId)}/helpful`, {
    token,
  });
}

/** POST /v1/reviews/{id}/helpful — cast my helpful vote. */
export function voteReviewHelpful(
  token: string,
  reviewId: string
): Promise<HelpfulState> {
  return call(`/v1/reviews/${encodeURIComponent(reviewId)}/helpful`, {
    method: "POST",
    token,
  });
}

/** DELETE /v1/reviews/{id}/helpful — retract my helpful vote. */
export function unvoteReviewHelpful(
  token: string,
  reviewId: string
): Promise<HelpfulState> {
  return call(`/v1/reviews/${encodeURIComponent(reviewId)}/helpful`, {
    method: "DELETE",
    token,
  });
}

/**
 * PATCH /v1/stores/{slug}/follow — set the follow's
 * new-product-notice flag (the follow itself is kept).
 */
export function setFollowNotify(
  token: string,
  slug: string,
  notify: boolean
): Promise<FollowState> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/follow`, {
    method: "PATCH",
    token,
    body: { notify_new_products: notify },
  });
}

/** Question list sort orders (Wave 54 extension). */
export type QuestionSort = "newest" | "answered";

// ---------------------------------------------------------------------------
// Wave 58 — storefront section layouts (the section editor)
// ---------------------------------------------------------------------------

/**
 * One section of a storefront layout, as the seller's
 * editor sends and receives it. `config` is the type's
 * own object — its shape is per-type and validated by
 * the API's domain rules; the editor builds it from the
 * per-type forms. Scheduling windows are RFC 3339.
 */
/**
 * One section's visual style (Wave 62) — a sibling of
 * `config`, validated by the API's domain rules: colours
 * are `#RRGGBB` hex, `align` and `padding` come from the
 * catalogue's closed vocabularies. Every field optional;
 * a section with no style (or an empty one) renders
 * exactly as it did before Wave 62, and the field is
 * absent from the document entirely.
 */
export interface SectionStyle {
  background_color?: string;
  text_color?: string;
  align?: string;
  padding?: string;
}

export interface LayoutSection {
  id: string;
  type: string;
  enabled: boolean;
  config: Record<string, unknown>;
  style?: SectionStyle | null;
  starts_at?: string | null;
  ends_at?: string | null;
}

/**
 * The seller's layout view: the effective document (the
 * stored one, or the platform default), whether it is
 * custom, and when the stored row was last written.
 */
export interface SellerLayout {
  store_id: string;
  store_slug: string;
  version: number;
  is_custom: boolean;
  sections: LayoutSection[];
  updated_at: string | null;
}

/** The PUT body for the layout: the whole document. */
export interface LayoutInput {
  version?: number;
  sections: LayoutSection[];
}

/** One section type's editor metadata (the catalogue). */
export interface SectionTypeMeta {
  section_type: string;
  label_en: string;
  label_bn: string;
  description_en: string;
  description_bn: string;
}

/** One named layout preset in the catalogue. */
export interface LayoutPreset {
  key: string;
  label_en: string;
  label_bn: string;
  sections: LayoutSection[];
}

/** GET /v1/seller/store/layout/catalogue — picker data. */
export interface LayoutCatalogue {
  version: number;
  max_sections: number;
  types: SectionTypeMeta[];
  presets: LayoutPreset[];
  /** The rail sources the config form offers (the API's closed list). */
  rail_sources: string[];
  /** The category-grid modes the config form offers. */
  category_grid_modes: string[];
  /** The style alignment vocabulary (Wave 62). */
  style_aligns: string[];
  /** The style padding-scale vocabulary (Wave 62). */
  style_paddings: string[];
  /** The curated per-section style presets (Wave 62). */
  style_presets: LayoutStylePreset[];
}

/** One curated per-section style preset (Wave 62). */
export interface LayoutStylePreset {
  key: string;
  label_en: string;
  label_bn: string;
  style: SectionStyle;
}

/** The hero's resolved data (branding fallbacks applied). */
export interface HeroData {
  headline: string | null;
  subtext: string | null;
  image_url: string | null;
  announcement: string | null;
  link_url: string | null;
  link_label: string | null;
  is_customised: boolean;
}

/** One category tile of a resolved category grid. */
export interface LayoutCategoryTile {
  name: string;
  name_en: string | null;
  name_bn: string | null;
  slug: string | null;
  category: string | null;
  icon_key: string | null;
  product_count: number;
  path: CategoryPathEntry[];
}

/** The store info section's resolved data. */
export interface LayoutStoreInfo {
  about: string | null;
  return_policy: string | null;
  rating_avg: number | null;
  rating_count: number;
  total_sold: number;
  product_count: number;
  follower_count: number;
}

/** One FAQ pair of a resolved FAQ section. */
export interface LayoutFaqItem {
  question: string;
  answer: string;
}

/** One quote of a resolved testimonials section (Wave 62). */
export interface LayoutTestimonial {
  quote: string;
  author?: string;
  role?: string;
}

/** One image of a resolved gallery section (Wave 62). */
export interface LayoutGalleryItem {
  image_url: string;
  caption?: string;
  link_url?: string;
}

/**
 * One RESOLVED section of the public render model:
 * identity + config plus exactly one payload family,
 * filled by type (products for rails and single shelves,
 * collections for the all-collections shelf,
 * total_products for the catalogue grid).
 */
export interface ResolvedSection {
  id: string;
  type: string;
  config: Record<string, unknown>;
  style?: SectionStyle | null;
  hero?: HeroData;
  products?: Product[];
  total_products?: number;
  collections?: StoreCollection[];
  collection?: StoreCollection;
  categories?: LayoutCategoryTile[];
  store_info?: LayoutStoreInfo;
  faq_items?: LayoutFaqItem[];
  testimonials?: LayoutTestimonial[];
  gallery_items?: LayoutGalleryItem[];
}

/** GET /v1/stores/{slug}/layout — the public render model. */
export interface PublicStoreLayout {
  store_slug: string;
  version: number;
  is_custom: boolean;
  sections: ResolvedSection[];
}

/** One section's analytics row in the seller stats view. */
export interface SectionStats {
  section_id: string;
  type: string;
  views_total: number;
  clicks_total: number;
  views_today: number;
  clicks_today: number;
  views_window: number;
  clicks_window: number;
}

/** GET /v1/seller/store/layout/stats — per-section counts. */
export interface LayoutStats {
  store_id: string;
  window_days: number;
  sections: SectionStats[];
}

/** GET /v1/stores/{slug}/layout — the resolved render model. */
export function getStoreLayout(slug: string): Promise<PublicStoreLayout> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/layout`);
}

/** GET /v1/seller/store/layout — the seller's effective document. */
export function getSellerLayout(
  token: string,
  storeId?: string
): Promise<SellerLayout> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/store/layout${query}`, { token });
}

/** PUT /v1/seller/store/layout — replace the whole document. */
export function saveSellerLayout(
  token: string,
  input: LayoutInput,
  storeId?: string
): Promise<SellerLayout> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/store/layout${query}`, {
    method: "PUT",
    token,
    body: input,
  });
}

/** POST /v1/seller/store/layout/reset — back to the platform default. */
export function resetSellerLayout(
  token: string,
  storeId?: string
): Promise<SellerLayout> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/store/layout/reset${query}`, {
    method: "POST",
    token,
  });
}

/** GET /v1/seller/store/layout/catalogue — types, caps, presets. */
export function getLayoutCatalogue(token: string): Promise<LayoutCatalogue> {
  return call("/v1/seller/store/layout/catalogue", { token });
}

/** GET /v1/seller/store/layout/stats — per-section view/click counts. */
export function getSellerLayoutStats(
  token: string,
  storeId?: string
): Promise<LayoutStats> {
  const query = storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
  return call(`/v1/seller/store/layout/stats${query}`, { token });
}

/**
 * POST /v1/stores/{slug}/section-events — the anonymous
 * section beacon (aggregate-only; fire-and-forget, the
 * caller ignores failures).
 */
export function recordSectionEvent(
  slug: string,
  sectionId: string,
  kind: "section_view" | "section_click"
): Promise<{ recorded: boolean }> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/section-events`, {
    method: "POST",
    body: { section_id: sectionId, kind },
  });
}

// ---------------------------------------------------------------------------
// Wave 59 — store content: custom pages + the store blog
// ---------------------------------------------------------------------------

/** The content lifecycle vocabulary (domain-owned). */
export type ContentStatus = "draft" | "published" | "archived";

/**
 * One store page: the seller's standing document
 * (about, shipping, size guide, FAQ…). The body is
 * PLAIN TEXT — the surfaces render paragraphs, never
 * markup.
 */
export interface StorePage {
  id: string;
  store_id: string;
  slug: string;
  title: string;
  body: string;
  status: ContentStatus;
  show_in_nav: boolean;
  position: number;
  /** Platform takedown (admin content remake): set while an admin holds this page down, with the reason. */
  admin_hidden_at: string | null;
  admin_hidden_reason: string | null;
  created_at: string;
  updated_at: string;
}

export interface StorePageInput {
  slug?: string;
  title?: string;
  body?: string;
  show_in_nav?: boolean;
}

function scopeQuery(storeId?: string): string {
  return storeId ? `?store_id=${encodeURIComponent(storeId)}` : "";
}

/** GET /v1/seller/store/pages — the seller's pages, in their order. */
export function listSellerPages(
  token: string,
  storeId?: string
): Promise<StorePage[]> {
  return call(`/v1/seller/store/pages${scopeQuery(storeId)}`, { token });
}

/** POST /v1/seller/store/pages — create a page (starts as a draft). */
export function createStorePage(
  token: string,
  input: StorePageInput,
  storeId?: string
): Promise<StorePage> {
  return call(`/v1/seller/store/pages${scopeQuery(storeId)}`, {
    method: "POST",
    token,
    body: input,
  });
}

/** GET /v1/seller/store/pages/{id} — one of the seller's pages. */
export function getSellerPage(
  token: string,
  pageId: string,
  storeId?: string
): Promise<StorePage> {
  return call(
    `/v1/seller/store/pages/${encodeURIComponent(pageId)}${scopeQuery(storeId)}`,
    { token }
  );
}

/** PUT /v1/seller/store/pages/{id} — merge-update a page. */
export function updateStorePage(
  token: string,
  pageId: string,
  input: StorePageInput,
  storeId?: string
): Promise<StorePage> {
  return call(
    `/v1/seller/store/pages/${encodeURIComponent(pageId)}${scopeQuery(storeId)}`,
    { method: "PUT", token, body: input }
  );
}

/** DELETE /v1/seller/store/pages/{id} — remove a page. */
export function deleteStorePage(
  token: string,
  pageId: string,
  storeId?: string
): Promise<{ deleted: boolean }> {
  return call(
    `/v1/seller/store/pages/${encodeURIComponent(pageId)}${scopeQuery(storeId)}`,
    { method: "DELETE", token }
  );
}

/** PUT /v1/seller/store/pages — rewrite the page order (the whole set). */
export function reorderStorePages(
  token: string,
  pageIds: string[],
  storeId?: string
): Promise<StorePage[]> {
  return call(`/v1/seller/store/pages${scopeQuery(storeId)}`, {
    method: "PUT",
    token,
    body: { page_ids: pageIds },
  });
}

/** POST /v1/seller/store/pages/{id}/status — move a page's lifecycle. */
export function setStorePageStatus(
  token: string,
  pageId: string,
  status: ContentStatus,
  storeId?: string
): Promise<StorePage> {
  return call(
    `/v1/seller/store/pages/${encodeURIComponent(pageId)}/status${scopeQuery(storeId)}`,
    { method: "POST", token, body: { status } }
  );
}

/** One nav entry of the public pages list. */
export interface PublicPageSummary {
  slug: string;
  title: string;
}

/**
 * The public pages list: nav entries plus the store's
 * live blog-post count (the storefront frame shows its
 * Blog link only when the count is positive).
 */
export interface PublicPageList {
  items: PublicPageSummary[];
  total: number;
  blog_post_count: number;
}

/** GET /v1/stores/{slug}/pages — the store's public nav pages. */
export function listStorePages(slug: string): Promise<PublicPageList> {
  return call(`/v1/stores/${encodeURIComponent(slug)}/pages`);
}

/** GET /v1/stores/{slug}/pages/{page} — one published page, full body. */
export function getStorePage(slug: string, pageSlug: string): Promise<StorePage> {
  return call(
    `/v1/stores/${encodeURIComponent(slug)}/pages/${encodeURIComponent(pageSlug)}`
  );
}

/**
 * One blog post as the seller's surfaces show it: the
 * excerpt in effect (the seller's own, or derived from
 * the body), the aggregate view count, no body.
 */
export interface SellerPost {
  id: string;
  store_id: string;
  slug: string;
  title: string;
  excerpt: string;
  has_custom_excerpt: boolean;
  tags: string[];
  cover_image_url: string | null;
  status: ContentStatus;
  published_at: string | null;
  word_count: number;
  reading_minutes: number;
  view_count: number;
  /** Platform takedown (admin content remake): set while an admin holds this post down, with the reason. */
  admin_hidden_at: string | null;
  admin_hidden_reason: string | null;
  created_at: string;
  updated_at: string;
}

/** The seller's post detail: the list shape plus the body and raw excerpt. */
export interface SellerPostDetail extends SellerPost {
  body: string;
  custom_excerpt: string | null;
}

export interface StorePostInput {
  slug?: string;
  title?: string;
  body?: string;
  excerpt?: string;
  tags?: string[];
  cover_image_url?: string;
  status?: ContentStatus;
  published_at?: string;
}

export interface SellerPostList {
  items: SellerPost[];
  total: number;
  page: number;
  limit: number;
}

/** GET /v1/seller/store/posts — the seller's posts (status/search filters). */
export function listSellerPosts(
  token: string,
  params?: {
    status?: ContentStatus;
    q?: string;
    page?: number;
    limit?: number;
    storeId?: string;
  }
): Promise<SellerPostList> {
  const search = new URLSearchParams();
  if (params?.status) search.set("status", params.status);
  if (params?.q) search.set("q", params.q);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  if (params?.storeId) search.set("store_id", params.storeId);
  const qs = search.toString();
  return call(`/v1/seller/store/posts${qs ? `?${qs}` : ""}`, { token });
}

/** POST /v1/seller/store/posts — create a post (draft unless told otherwise). */
export function createStorePost(
  token: string,
  input: StorePostInput,
  storeId?: string
): Promise<SellerPostDetail> {
  return call(`/v1/seller/store/posts${scopeQuery(storeId)}`, {
    method: "POST",
    token,
    body: input,
  });
}

/** GET /v1/seller/store/posts/{id} — one post with its body. */
export function getSellerPost(
  token: string,
  postId: string,
  storeId?: string
): Promise<SellerPostDetail> {
  return call(
    `/v1/seller/store/posts/${encodeURIComponent(postId)}${scopeQuery(storeId)}`,
    { token }
  );
}

/** PUT /v1/seller/store/posts/{id} — merge-update a post. */
export function updateStorePost(
  token: string,
  postId: string,
  input: StorePostInput,
  storeId?: string
): Promise<SellerPostDetail> {
  return call(
    `/v1/seller/store/posts/${encodeURIComponent(postId)}${scopeQuery(storeId)}`,
    { method: "PUT", token, body: input }
  );
}

/** DELETE /v1/seller/store/posts/{id} — remove a post and its view history. */
export function deleteStorePost(
  token: string,
  postId: string,
  storeId?: string
): Promise<{ deleted: boolean }> {
  return call(
    `/v1/seller/store/posts/${encodeURIComponent(postId)}${scopeQuery(storeId)}`,
    { method: "DELETE", token }
  );
}

/**
 * POST /v1/seller/store/posts/{id}/status — move a
 * post's lifecycle; `publishedAt` (ISO) names the
 * publish moment (a future moment schedules the post;
 * re-publishing a live post with a new moment
 * reschedules it).
 */
export function setStorePostStatus(
  token: string,
  postId: string,
  status: ContentStatus,
  publishedAt?: string,
  storeId?: string
): Promise<SellerPostDetail> {
  return call(
    `/v1/seller/store/posts/${encodeURIComponent(postId)}/status${scopeQuery(storeId)}`,
    {
      method: "POST",
      token,
      body: { status, published_at: publishedAt ?? null },
    }
  );
}

/** POST /v1/seller/store/posts/{id}/cover-image — upload a cover (Wave 51 pipeline). */
export function uploadStorePostCover(
  token: string,
  postId: string,
  file: File,
  storeId?: string
): Promise<SellerPostDetail> {
  const form = new FormData();
  form.append("file", file);
  return callForm(
    `/v1/seller/store/posts/${encodeURIComponent(postId)}/cover-image${scopeQuery(storeId)}`,
    form,
    { token }
  );
}

/** DELETE /v1/seller/store/posts/{id}/cover-image — remove the cover. */
export function deleteStorePostCover(
  token: string,
  postId: string,
  storeId?: string
): Promise<SellerPostDetail> {
  return call(
    `/v1/seller/store/posts/${encodeURIComponent(postId)}/cover-image${scopeQuery(storeId)}`,
    { method: "DELETE", token }
  );
}

/** One post's line in the seller blog statistics. */
export interface PostStatLine {
  post_id: string;
  slug: string;
  title: string;
  status: ContentStatus;
  total_views: number;
  window_views: number;
}

/** The seller blog statistics: totals plus per-post view counts. */
export interface PostStats {
  total_views: number;
  window_views: number;
  window_days: number;
  posts: PostStatLine[];
}

/** GET /v1/seller/store/post-stats — aggregate-only blog view counts. */
export function getSellerPostStats(
  token: string,
  storeId?: string
): Promise<PostStats> {
  return call(`/v1/seller/store/post-stats${scopeQuery(storeId)}`, { token });
}

/**
 * One blog post as public surfaces show it: excerpt in
 * effect, tags, cover, publish moment, reading time —
 * and the store identity the discovery surfaces need.
 */
export interface PublicPost {
  id: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  slug: string;
  title: string;
  excerpt: string;
  tags: string[];
  cover_image_url: string | null;
  published_at: string | null;
  reading_minutes: number;
}

export interface PublicPostList {
  items: PublicPost[];
  total: number;
  page: number;
  limit: number;
}

/** One end of a post's prev/next navigation. */
export interface PostNavLink {
  slug: string;
  title: string;
}

/** The public post page: the post, its body, navigation and related posts. */
export interface PublicPostDetail extends PublicPost {
  body: string;
  previous: PostNavLink | null;
  next: PostNavLink | null;
  related: PublicPost[];
}

/** GET /v1/stores/{slug}/posts — the store's live posts (optional tag filter). */
export function listStorePosts(
  slug: string,
  params?: { tag?: string; page?: number; limit?: number }
): Promise<PublicPostList> {
  const search = new URLSearchParams();
  if (params?.tag) search.set("tag", params.tag);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(
    `/v1/stores/${encodeURIComponent(slug)}/posts${qs ? `?${qs}` : ""}`
  );
}

/** GET /v1/stores/{slug}/posts/{post} — one live post with body + relations. */
export function getStorePost(
  slug: string,
  postSlug: string
): Promise<PublicPostDetail> {
  return call(
    `/v1/stores/${encodeURIComponent(slug)}/posts/${encodeURIComponent(postSlug)}`
  );
}

/**
 * POST /v1/stores/{slug}/posts/{post}/view — the
 * anonymous view beacon (aggregate-only; fire-and-forget,
 * the caller ignores failures).
 */
export function recordStorePostView(
  slug: string,
  postSlug: string
): Promise<{ recorded: boolean }> {
  return call(
    `/v1/stores/${encodeURIComponent(slug)}/posts/${encodeURIComponent(postSlug)}/view`,
    { method: "POST" }
  );
}

/** The store blog's Atom feed URL (the API serves the XML itself). */
export function storePostFeedUrl(slug: string): string {
  return `${apiBase()}/v1/stores/${encodeURIComponent(slug)}/feed`;
}

/** GET /v1/posts/recent — the newest live posts across every active store. */
export function listRecentPosts(limit?: number): Promise<PublicPostList> {
  const qs = limit ? `?limit=${limit}` : "";
  return call(`/v1/posts/recent${qs}`);
}

/** GET /v1/follows/posts — the newest live posts from the stores the caller follows. */
export function listFollowedPosts(
  token: string,
  params?: { page?: number; limit?: number }
): Promise<PublicPostList> {
  const search = new URLSearchParams();
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/follows/posts${qs ? `?${qs}` : ""}`, { token });
}

/**
 * A post's lifecycle in the admin content queue (admin
 * content remake): the seller's status refined by the
 * schedule and the platform takedown flag. `published`
 * is deliberately NOT a post lifecycle — a published
 * post is either `live` or `scheduled`.
 */
export type AdminPostLifecycle =
  | "draft"
  | "live"
  | "scheduled"
  | "archived"
  | "taken_down";

/** A page's lifecycle in the admin content queue (pages carry no schedule). */
export type AdminPageLifecycle =
  | "draft"
  | "published"
  | "archived"
  | "taken_down";

/** One post in the admin content-moderation list (Wave 59; rebuilt by the admin content remake). */
export interface AdminContentPost {
  id: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  store_status: string;
  slug: string;
  title: string;
  status: ContentStatus;
  lifecycle: AdminPostLifecycle;
  published_at: string | null;
  tags: string[];
  cover_image_url: string | null;
  view_count: number;
  admin_hidden_at: string | null;
  admin_hidden_reason: string | null;
  created_at: string;
  updated_at: string;
}

/** One page in the admin content-moderation list (Wave 59; rebuilt by the admin content remake). */
export interface AdminContentPage {
  id: string;
  store_id: string;
  store_slug: string;
  store_name: string;
  store_status: string;
  slug: string;
  title: string;
  status: ContentStatus;
  lifecycle: AdminPageLifecycle;
  show_in_nav: boolean;
  position: number;
  admin_hidden_at: string | null;
  admin_hidden_reason: string | null;
  created_at: string;
  updated_at: string;
}

/** Whole-queue counts for the admin post list — never narrowed by filters. */
export interface AdminPostSummary {
  total: number;
  draft: number;
  live: number;
  scheduled: number;
  archived: number;
  taken_down: number;
}

/** Whole-queue counts for the admin page list — never narrowed by filters. */
export interface AdminPageSummary {
  total: number;
  draft: number;
  published: number;
  archived: number;
  taken_down: number;
}

export interface AdminPostList {
  items: AdminContentPost[];
  total: number;
  page: number;
  limit: number;
  summary: AdminPostSummary;
}

export interface AdminPageList {
  items: AdminContentPage[];
  total: number;
  page: number;
  limit: number;
  summary: AdminPageSummary;
}

/** The admin detail of one post: the list row plus body and audit history. */
export interface AdminContentPostDetail extends AdminContentPost {
  body: string;
  excerpt: string;
  custom_excerpt: string | null;
  word_count: number;
  reading_minutes: number;
  audit_history: AdminAuditEntry[];
}

/** The admin detail of one page: the list row plus body and audit history. */
export interface AdminContentPageDetail extends AdminContentPage {
  body: string;
  audit_history: AdminAuditEntry[];
}

/** GET /v1/admin/content/posts — every store's posts, for moderation. */
export function listAdminContentPosts(
  token: string,
  params?: {
    status?: AdminPostLifecycle;
    store?: string;
    q?: string;
    sort?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminPostList> {
  const search = new URLSearchParams();
  if (params?.status) search.set("status", params.status);
  if (params?.store) search.set("store", params.store);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/content/posts${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/content/pages — every store's pages, for moderation. */
export function listAdminContentPages(
  token: string,
  params?: {
    status?: AdminPageLifecycle;
    store?: string;
    q?: string;
    sort?: string;
    page?: number;
    limit?: number;
  }
): Promise<AdminPageList> {
  const search = new URLSearchParams();
  if (params?.status) search.set("status", params.status);
  if (params?.store) search.set("store", params.store);
  if (params?.q) search.set("q", params.q);
  if (params?.sort) search.set("sort", params.sort);
  if (params?.page) search.set("page", String(params.page));
  if (params?.limit) search.set("limit", String(params.limit));
  const qs = search.toString();
  return call(`/v1/admin/content/pages${qs ? `?${qs}` : ""}`, { token });
}

/** GET /v1/admin/content/posts/{id} — one post with body and audit history. */
export function getAdminContentPost(
  token: string,
  postId: string
): Promise<AdminContentPostDetail> {
  return call(`/v1/admin/content/posts/${postId}`, { token });
}

/** GET /v1/admin/content/pages/{id} — one page with body and audit history. */
export function getAdminContentPage(
  token: string,
  pageId: string
): Promise<AdminContentPageDetail> {
  return call(`/v1/admin/content/pages/${pageId}`, { token });
}

/** POST /v1/admin/content/posts/{id}/takedown — the platform hold; a reason is required. */
export function takedownAdminPost(
  token: string,
  postId: string,
  note: string
): Promise<AdminContentPostDetail> {
  return call(`/v1/admin/content/posts/${postId}/takedown`, {
    method: "POST",
    token,
    body: { note },
  });
}

/** POST /v1/admin/content/posts/{id}/restore — lift the hold; a note is required. */
export function restoreAdminPost(
  token: string,
  postId: string,
  note: string
): Promise<AdminContentPostDetail> {
  return call(`/v1/admin/content/posts/${postId}/restore`, {
    method: "POST",
    token,
    body: { note },
  });
}

/** POST /v1/admin/content/pages/{id}/takedown — the platform hold; a reason is required. */
export function takedownAdminPage(
  token: string,
  pageId: string,
  note: string
): Promise<AdminContentPageDetail> {
  return call(`/v1/admin/content/pages/${pageId}/takedown`, {
    method: "POST",
    token,
    body: { note },
  });
}

/** POST /v1/admin/content/pages/{id}/restore — lift the hold; a note is required. */
export function restoreAdminPage(
  token: string,
  pageId: string,
  note: string
): Promise<AdminContentPageDetail> {
  return call(`/v1/admin/content/pages/${pageId}/restore`, {
    method: "POST",
    token,
    body: { note },
  });
}

/** POST /v1/admin/content/posts/{id}/status — the audited moderation write. */
export function setAdminPostStatus(
  token: string,
  postId: string,
  status: ContentStatus
): Promise<AdminContentPost> {
  return call(`/v1/admin/content/posts/${postId}/status`, {
    method: "POST",
    token,
    body: { status },
  });
}

/** POST /v1/admin/content/pages/{id}/status — the audited moderation write. */
export function setAdminPageStatus(
  token: string,
  pageId: string,
  status: ContentStatus
): Promise<AdminContentPage> {
  return call(`/v1/admin/content/pages/${pageId}/status`, {
    method: "POST",
    token,
    body: { status },
  });
}
