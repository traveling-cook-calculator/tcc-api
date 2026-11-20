BEGIN;
    DROP INDEX IF EXISTS idx_email_outbox_sent;
    DROP INDEX IF EXISTS idx_email_outbox_created;
    DROP INDEX IF EXISTS idx_team_audit_log_created;
    DROP INDEX IF EXISTS idx_team_canceled_at;
    DROP INDEX IF EXISTS idx_project_user;
    DROP INDEX IF EXISTS idx_project_occur;
    DROP TABLE IF EXISTS deletion_log;
COMMIT;
