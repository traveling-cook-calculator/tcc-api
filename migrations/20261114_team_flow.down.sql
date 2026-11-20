BEGIN;
    ALTER TABLE team DROP COLUMN IF EXISTS verify_secret_hash;
    ALTER TABLE share DROP COLUMN IF EXISTS allowed_fields;
    -- Ein Enum-Wert lässt sich in PostgreSQL nicht entfernen; 'email_verified' bleibt bestehen.
COMMIT;
