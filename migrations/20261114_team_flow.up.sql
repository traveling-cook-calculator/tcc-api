-- =====================================================================
-- Team-Ablauf über den Share-Link:
--  * allowed_fields:     welche Angaben der Gast machen darf (getrennt von
--                        required_fields = Pflichtangaben und
--                        review_trigger_fields = Änderungen mit Prüfung).
--                        Bisher war "sichtbar" == "Pflicht"; bestehende Konfigs
--                        behalten dieses Verhalten (allowed = required).
--  * verify_secret_hash: SHA-256 des Geheimnisses, das nur in der Mail steht.
--                        Nur damit lässt sich die Mailadresse bestätigen; der
--                        Zugangstoken allein reicht nicht mehr.
--  * Audit-Eintrag "email_verified" für die Historie.
-- =====================================================================
BEGIN;

    ALTER TABLE share ADD COLUMN allowed_fields required_field[];
    UPDATE share SET allowed_fields = COALESCE(required_fields, '{}');

    ALTER TABLE team ADD COLUMN verify_secret_hash text;

    ALTER TYPE audit_action ADD VALUE IF NOT EXISTS 'email_verified';

COMMIT;
