-- The audit log is append-only. The only update allowed is the actor stamp written by the
-- `audit_actor` trigger right after insert (actor_id NULL -> user, nothing else changes).
CREATE TRIGGER audit_log_no_delete BEFORE DELETE ON audit_log BEGIN
    SELECT RAISE(ABORT, 'audit log is append-only');
END;
CREATE TRIGGER audit_log_no_update BEFORE UPDATE ON audit_log
WHEN NOT (OLD.actor_id IS NULL AND NEW.id IS OLD.id AND NEW.action IS OLD.action
          AND NEW.detail IS OLD.detail AND NEW.created_at IS OLD.created_at)
BEGIN
    SELECT RAISE(ABORT, 'audit log is append-only');
END;
