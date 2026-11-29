-- Admin content remake: platform takedown state for
-- store pages and blog posts. Until now the only
-- platform lever on a seller's page or post was
-- rewriting the seller-owned `status` through the Wave
-- 59 admin status endpoints — an archive overwrote the
-- seller's own lifecycle state (restore could not know
-- whether the item had been draft or published, and a
-- post's `published_at` was destroyed if the hide or
-- the restore passed through draft), recorded no
-- reason anywhere, and could be silently undone by the
-- seller's next status write.
--
-- The takedown is a FLAG, orthogonal to the seller-owned
-- `status` ('draft'/'published'/'archived', migrations
-- 0067/0068) — the migration 0078 products model,
-- mirrored exactly: the flag leaves `status` and
-- `published_at` untouched, so restore returns the item
-- to EXACTLY its seller-chosen state (a live post comes
-- back live with its original stamp; a scheduled post
-- comes back scheduled). The two layers are independent
-- on purpose: a takedown must be allowed on a draft or
-- archived item and on a suspended store's content,
-- precisely so it outlives a store reactivation (the
-- store flag coming off must never resurrect content
-- the platform removed).
--
-- An item is taken down iff `admin_hidden_at IS NOT
-- NULL`. The reason is REQUIRED at takedown time (the
-- service validates it with the domain's
-- `validate_content_takedown_reason`: trimmed, 1..=500
-- characters — the 0075/0078 reason vocabulary) and is
-- stored here so the seller can see it on their own
-- content lists; the acting admin is recorded with the
-- 0072/0074/0075 `*_by_user_id ... ON DELETE SET NULL`
-- pattern, so the actor stamp survives the admin's own
-- account deletion. The full record (reason, actor,
-- prior status, restore note) also lands in
-- `admin_audit_log` in the same transaction; restore
-- clears all three columns only after copying the
-- outgoing reason + hider into the restore audit detail,
-- so clearing never destroys the only copy.
--
-- The consistency CHECK couples the timestamp and the
-- reason so a partial write can never desync the pair
-- (the actor column is deliberately NOT coupled: it
-- legitimately becomes NULL if the admin is deleted).
-- Existing rows are all-NULL, which satisfies the first
-- branch — no backfill, and no reason is ever fabricated
-- for a takedown that has not happened.
ALTER TABLE store_pages
    ADD COLUMN admin_hidden_at timestamptz,
    ADD COLUMN admin_hidden_by_user_id uuid
        REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN admin_hidden_reason text
        CHECK (admin_hidden_reason IS NULL
               OR char_length(admin_hidden_reason) BETWEEN 1 AND 500),
    ADD CONSTRAINT store_pages_admin_hidden_consistency CHECK (
        (admin_hidden_at IS NULL AND admin_hidden_reason IS NULL)
        OR (admin_hidden_at IS NOT NULL AND admin_hidden_reason IS NOT NULL)
    );

ALTER TABLE store_posts
    ADD COLUMN admin_hidden_at timestamptz,
    ADD COLUMN admin_hidden_by_user_id uuid
        REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN admin_hidden_reason text
        CHECK (admin_hidden_reason IS NULL
               OR char_length(admin_hidden_reason) BETWEEN 1 AND 500),
    ADD CONSTRAINT store_posts_admin_hidden_consistency CHECK (
        (admin_hidden_at IS NULL AND admin_hidden_reason IS NULL)
        OR (admin_hidden_at IS NOT NULL AND admin_hidden_reason IS NOT NULL)
    );

-- The taken-down worklists: newest takedowns first.
-- Partial, like the other queue indexes (0073/0077/0078
-- precedent: plain CREATE INDEX, no CONCURRENTLY —
-- migrations run in one transaction).
CREATE INDEX store_pages_admin_hidden_idx
    ON store_pages (admin_hidden_at DESC, id DESC)
    WHERE admin_hidden_at IS NOT NULL;

CREATE INDEX store_posts_admin_hidden_idx
    ON store_posts (admin_hidden_at DESC, id DESC)
    WHERE admin_hidden_at IS NOT NULL;
