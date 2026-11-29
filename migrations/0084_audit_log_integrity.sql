-- Admin audit remake (surface 21): the audit log's
-- read path and its append-only guarantee.
--
-- READS: until now the only indexes on
-- admin_audit_log were (created_at DESC) from 0028
-- and (target_type, target_id, created_at DESC) from
-- 0073 — so the audit page's one filter (action) and
-- the remake's actor filter both seq-scanned, and the
-- family/action summary counts with them. These two
-- indexes serve the action filter, the actor filter
-- and the grouped counts the rebuilt list runs.
CREATE INDEX admin_audit_log_action_idx
    ON admin_audit_log (action, created_at DESC);
CREATE INDEX admin_audit_log_actor_idx
    ON admin_audit_log (admin_user_id, created_at DESC);

-- APPEND-ONLY, enforced: the log was append-only by
-- code discipline alone (one INSERT writer in
-- audit::record_admin_action, a GET-only route, and
-- an FK with NO ACTION so an acting admin's user row
-- cannot be deleted out from under their rows) — but
-- nothing at the database level stopped an UPDATE or
-- DELETE issued with the application's credentials
-- from rewriting history undetected. These triggers
-- close that hole for row-level writes.
--
-- TRUNCATE is deliberately NOT blocked: it fires no
-- DELETE trigger, and the integration-test suites
-- reset the table with TRUNCATE between tests.
-- Fully sealing the table would need a separate
-- read-only database role for the application, which
-- is a deployment decision, not a migration.
CREATE OR REPLACE FUNCTION admin_audit_log_append_only()
RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    RAISE EXCEPTION 'admin_audit_log is append-only: % is not allowed', TG_OP;
END;
$$;

CREATE TRIGGER admin_audit_log_no_update
    BEFORE UPDATE ON admin_audit_log
    FOR EACH ROW EXECUTE FUNCTION admin_audit_log_append_only();

CREATE TRIGGER admin_audit_log_no_delete
    BEFORE DELETE ON admin_audit_log
    FOR EACH ROW EXECUTE FUNCTION admin_audit_log_append_only();
