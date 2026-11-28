-- Admin returns remake: receipt and refund-completion
-- metadata on the return request row.
--
-- Until now a return request carried NO record of WHO
-- received the returned goods or WHEN (the seller-side
-- receipt wrote status and the refund snapshot only), and
-- the admin refund-done recorded NOTHING on the row at
-- all: no timestamp of its own, no actor, and no reference
-- for the off-platform refund it asserts happened — the
-- payouts surface's pre-remake hole, exactly (only the
-- Wave 28 audit row named the admin). The remake records
-- both moments on the row itself:
--
-- - `received_at` / `received_by_user_id`: when the
--   seller marked the goods received, and WHO marked it —
--   the acting user (the store owner, or a member whose
--   role carries `manage_orders`; never assumed to be the
--   owner). This is also the honest start of the
--   refund-pending age: the pre-remake queue could only
--   age a pending refund from the request's creation,
--   which counts the buyer's shipping time as platform
--   delay.
-- - `refund_done_at` / `refund_done_by_user_id`: when an
--   admin recorded the off-platform refund as done, and
--   which admin — mirroring the `return.refund_done`
--   audit row written in the same transaction.
-- - `refund_reference`: the bKash/Nagad transaction id
--   or bank/cash reference the admin recorded at
--   refund-done — the proof that ties the platform row to
--   the real-world send. Required by the refund-done API
--   from this wave on whenever cash actually moved
--   (refund amount > 0); the CHECK mirrors the domain
--   validator (`validate_payment_reference`): 4 to 128
--   characters when present. Deliberately NOT unique —
--   references are only unique per gateway/account in the
--   real world, and no domain rule states a global one.
--   There is deliberately NO `refund_method` column: no
--   refund-disbursement taxonomy exists anywhere in the
--   platform (the payouts mark-paid canon is
--   reference-only), and inventing one is new domain
--   design, not bookkeeping.
--
-- Actor columns are ON DELETE SET NULL (the actor-column
-- precedent, migration 0024): the stamp survives the
-- user, the name does not have to.
--
-- Backfill — exact or honestly absent:
--
-- `refund_done_at` / `refund_done_by_user_id` come from
-- the admin audit log (Wave 28): refund-done happens at
-- most once per return request (the `pending` gate makes
-- the state terminal), so the earliest `return.refund_done`
-- audit row for the target IS the transition. Audit rows
-- were written in the same transaction as the transition,
-- so an audit `created_at` EQUALS the transition time
-- (Postgres `now()` is the transaction start) — the
-- backfill is exact, not approximate. Returns refunded
-- before the audit log existed (pre-Wave 28) keep NULL
-- stamps: unknown is recorded as unknown, never inferred.
--
-- `received_at` / `received_by_user_id` have NO backfill:
-- seller receipts were never audited, and the nearest
-- artefact (the buyer's `return_update` notification) is
-- not joinable to a return request — its payload carries
-- the order id, not the return id. Pre-remake receipts
-- keep NULL stamps and the admin queue reports their
-- refund-pending age as unknown rather than guessing
-- from the request's creation time.
--
-- `refund_reference` has no backfill source and stays
-- NULL on every existing row.
--
-- No new index: migration 0018's partial index
-- `return_requests_refund_pending_idx` on (created_at)
-- WHERE refund_status = 'pending' already serves the
-- refund queue, and the pending-age aggregate reads the
-- same small pending set.
ALTER TABLE return_requests
    ADD COLUMN received_at TIMESTAMPTZ,
    ADD COLUMN received_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN refund_done_at TIMESTAMPTZ,
    ADD COLUMN refund_done_by_user_id UUID REFERENCES users(id) ON DELETE SET NULL,
    ADD COLUMN refund_reference TEXT
        CHECK (refund_reference IS NULL
               OR char_length(refund_reference) BETWEEN 4 AND 128);

-- Backfill the refund-completion stamps from the audit
-- log (earliest `return.refund_done` row per target wins;
-- the transition happens at most once, so this is the
-- transition's own row).
UPDATE return_requests rr
SET refund_done_at = a.created_at,
    refund_done_by_user_id = a.admin_user_id
FROM (SELECT DISTINCT ON (target_id) target_id, admin_user_id, created_at
      FROM admin_audit_log
      WHERE target_type = 'return_request' AND action = 'return.refund_done'
      ORDER BY target_id, created_at ASC, id ASC) a
WHERE a.target_id = rr.id::text AND rr.refund_status = 'done';
