-- =====================================================================
-- Datenschutz: Löschkonzept (Retention), Nachweis der Löschung
-- =====================================================================
BEGIN;

    -- ---------------------------------------------------------------------
    -- 1) Löschprotokoll (Rechenschaftspflicht, Art. 5 Abs. 2 DSGVO).
    --    Enthält bewusst KEINE personenbezogenen Daten und keine IDs, nur
    --    was wann in welcher Menge und warum gelöscht wurde.
    -- ---------------------------------------------------------------------
    CREATE TABLE deletion_log
        (
            id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            created_at timestamptz NOT NULL DEFAULT now()       ,
            kind       text NOT NULL CHECK (char_length(kind) BETWEEN 1 AND 60),
            reason     text NOT NULL CHECK (reason IN
                           ('retention', 'retention_dry_run', 'account_erasure', 'participant_erasure')),
            amount     integer NOT NULL CHECK (amount >= 0)
        )
    ;
    CREATE INDEX idx_deletion_log_created ON deletion_log (created_at);

    -- ---------------------------------------------------------------------
    -- 2) Indizes, damit der Löschjob keine Tabellen scannen muss.
    -- ---------------------------------------------------------------------
    CREATE INDEX idx_project_occur ON project (occur);
    CREATE INDEX idx_project_user ON project (user_id);
    CREATE INDEX idx_team_canceled_at ON team (canceled_at) WHERE status = 'canceled';
    CREATE INDEX idx_team_audit_log_created ON team_audit_log (created_at);
    CREATE INDEX idx_email_outbox_created ON email_outbox (created_at);
    CREATE INDEX idx_email_outbox_sent ON email_outbox (sent_at) WHERE status = 'sent';

COMMIT;
