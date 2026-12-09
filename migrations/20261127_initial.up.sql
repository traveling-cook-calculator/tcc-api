-- =====================================================================
-- Schema für das Rust-Backend (sqlx / PostgreSQL), konsolidierter Stand.
--
-- Diese Datei fasst alle früheren Migrationen zusammen (Basis, Designs,
-- Datenschutz/Retention, Team-Ablauf, Event-Vereinfachung) und ergänzt:
--  * Einwilligung zu Ernährungsangaben (Art. 9 Abs. 2 lit. a DSGVO)
--    mit Zeitpunkt und Textversion (Nachweis, Art. 7 Abs. 1 DSGVO)
--  * Bestätigung der Altersgrenze (18+) mit Zeitpunkt
--  * Angaben zum Veranstalter im Anmeldelink (Art. 13 Abs. 1 lit. a DSGVO)
--  * Annahme der Nutzungsbedingungen durch Organisatoren
-- Der Server wird neu aufgesetzt, deshalb gibt es keine Datenmigration. Eine Dev-Datenbank mit
-- dem alten Schema muss vorher gelöscht werden (`docker compose down -v`).
-- sqlx führt die Datei in einer Transaktion aus: kein BEGIN/COMMIT hier, ein Fehler rollt alles zurück.
-- =====================================================================

    -- ---------------------------------------------------------------------
    -- ENUM-Typen
    -- ---------------------------------------------------------------------
    CREATE TYPE required_field AS ENUM ('mail', 'phone', 'members', 'diets');
    CREATE TYPE audit_actor_type AS ENUM ('admin', 'participant');
    CREATE TYPE audit_action AS ENUM
        ('created', 'updated', 'canceled', 'plan_invalidated', 'resend_verification_mail', 'email_verified');
    CREATE TYPE team_status AS ENUM ('active', 'review', 'canceled');
    CREATE TYPE email_type AS ENUM ('invitation', 'route_update', 'admin_notification', 'person_invitation');
    CREATE TYPE email_status AS ENUM ('pending', 'sent', 'failed');
    CREATE TYPE share_language AS ENUM ('de', 'en');

    -- ---------------------------------------------------------------------
    -- address
    -- ---------------------------------------------------------------------
    CREATE TABLE address
        (
            id           uuid PRIMARY KEY,
            address_text text NOT NULL,
            latitude     double precision NOT NULL CHECK (latitude BETWEEN -90 AND 90),
            longitude    double precision NOT NULL CHECK (longitude BETWEEN -180 AND 180)
        );

    -- ---------------------------------------------------------------------
    -- point
    -- ---------------------------------------------------------------------
    CREATE TABLE point
        (
            id      uuid PRIMARY KEY,
            address uuid NOT NULL REFERENCES address (id),
            name    text NOT NULL,
            time    text NOT NULL
        );
    CREATE INDEX idx_point_address ON point (address);

    -- ---------------------------------------------------------------------
    -- project
    -- ---------------------------------------------------------------------
    CREATE TABLE project
        (
            id                       uuid PRIMARY KEY,
            user_id                  text NOT NULL,
            name                     text NOT NULL,
            created                  timestamptz NOT NULL,
            edited                   timestamptz NOT NULL,
            occur                    timestamptz NOT NULL,
            end_point                uuid REFERENCES point (id),
            admin_notification_email text
        );
    CREATE INDEX idx_project_user_created ON project (user_id, created);
    CREATE INDEX idx_project_user_name    ON project (user_id, name);
    CREATE INDEX idx_project_user_edited  ON project (user_id, edited);
    CREATE INDEX idx_project_end_point    ON project (end_point);
    CREATE INDEX idx_project_occur        ON project (occur);
    CREATE INDEX idx_project_user         ON project (user_id);

    -- ---------------------------------------------------------------------
    -- share  (id == project.id, siehe ShareRepository::insert)
    --  * allowed_fields:      welche Angaben der Gast machen darf
    --  * required_fields:     Pflichtangaben (nie `diets`, siehe API-Validierung)
    --  * organizer_*:         wer für die Veranstaltung verantwortlich ist
    --                         (Information der Teilnehmenden nach Art. 13 DSGVO)
    --  * require_adult:       Teilnahmebedingung "ab 18 Jahren"
    -- ---------------------------------------------------------------------
    CREATE TABLE share
        (
            id                         uuid PRIMARY KEY REFERENCES project (id) ON DELETE CASCADE,
            created                    timestamptz NOT NULL,
            invite_text                text NOT NULL,
            require_email_verification boolean NOT NULL DEFAULT true,
            default_needs_check        boolean NOT NULL DEFAULT false,
            required_fields            required_field[],
            allowed_fields             required_field[],
            max_teams                  integer CHECK (max_teams BETWEEN 0 AND 255),
            registration_deadline      timestamptz,
            edit_deadline              timestamptz,
            review_trigger_fields      required_field[],
            notify_admin_on_review     boolean NOT NULL DEFAULT false,
            notify_admin_on_create     boolean NOT NULL DEFAULT false,
            notify_admin_on_cancel     boolean NOT NULL DEFAULT false,
            default_language           share_language NOT NULL DEFAULT 'en',
            organizer_name             text NOT NULL DEFAULT '',
            organizer_email            text NOT NULL DEFAULT '',
            organizer_address          text,
            require_adult              boolean NOT NULL DEFAULT true
        );

    -- ---------------------------------------------------------------------
    -- plan  (id == project.id, Hostings und Walking-Path inline in jsonb)
    -- ---------------------------------------------------------------------
    CREATE TABLE plan
        (
            id       uuid PRIMARY KEY REFERENCES project (id) ON DELETE CASCADE,
            data     jsonb NOT NULL,
            stale_at timestamptz
        );
    CREATE INDEX idx_plan_stale_at ON plan (stale_at) WHERE stale_at IS NOT NULL;

    -- ---------------------------------------------------------------------
    -- team
    --  Personenbezogene Kontaktdaten (Mail, Telefon, Ernährung samt Einwilligung)
    --  liegen NICHT hier, sondern in `person` (siehe unten).
    --  * members:            angegebene Personenzahl (Planung), unabhängig davon, wie viele
    --                        Personen selbst Angaben gemacht haben
    --  * adult_confirmed_at: Zeitpunkt der Bestätigung "mindestens 18 Jahre" (für das Team)
    --  * email_verified_at / verify_secret_hash: beziehen sich auf die Mailadresse der
    --                        Hauptperson. Das Geheimnis steht nur in der Mail (nur der
    --                        SHA-256-Hash liegt hier); der Zugangstoken allein reicht nicht.
    -- ---------------------------------------------------------------------
    CREATE TABLE team
        (
            id                        uuid PRIMARY KEY,
            project_id                uuid NOT NULL REFERENCES project (id) ON DELETE CASCADE,
            created_by_user           text,
            name                      text NOT NULL,
            created                   timestamptz NOT NULL,
            edited                    timestamptz NOT NULL,
            address                   uuid NOT NULL REFERENCES address (id),
            members                   integer CHECK (members BETWEEN 0 AND 255),
            status                    team_status NOT NULL,
            canceled_at               timestamptz,
            cancel_reason             text,
            access_token              text NOT NULL,
            email_verified_at         timestamptz,
            verification_resend_count integer CHECK (verification_resend_count BETWEEN 0 AND 255),
            last_route_hash           text,
            verify_secret_hash        text,
            adult_confirmed_at        timestamptz
        );
    CREATE INDEX idx_team_project_id  ON team (project_id);
    CREATE INDEX idx_team_canceled_at ON team (canceled_at) WHERE status = 'canceled';

    -- ---------------------------------------------------------------------
    -- person: die einzelnen Menschen eines Teams
    --  * Genau eine Hauptperson je Team (is_primary): wer das Team angemeldet hat und
    --    es verantwortet. Sie benutzt den Team-Schlüssel (access_token NULL).
    --  * Weitere Personen haben einen eigenen Schlüssel und ergänzen ihre Angaben
    --    selbst. Ernährungsangaben (Gesundheitsdaten, Art. 9 DSGVO) kann nur die Person
    --    selbst mit eigener Einwilligung machen (diets_consent_*): die Hauptperson kann
    --    sie für andere weder eintragen noch einwilligen.
    --  * Die Zeilen gehören dem Team: sie verschwinden mit ihm (Kaskade) und bei der
    --    Absage.
    -- ---------------------------------------------------------------------
    CREATE TABLE person
        (
            id                    uuid PRIMARY KEY,
            team_id               uuid NOT NULL REFERENCES team (id) ON DELETE CASCADE,
            is_primary            boolean NOT NULL DEFAULT false,
            name                  text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 200),
            mail                  text,
            phone                 text,
            diets                 text,
            diets_consent_at      timestamptz,
            diets_consent_version text,
            access_token          text,
            created               timestamptz NOT NULL,
            edited                timestamptz NOT NULL
        );
    CREATE INDEX idx_person_team ON person (team_id);
    CREATE UNIQUE INDEX uq_person_one_primary_per_team ON person (team_id) WHERE is_primary;
    CREATE UNIQUE INDEX uq_person_access_token ON person (access_token) WHERE access_token IS NOT NULL;

    -- ---------------------------------------------------------------------
    -- course
    -- ---------------------------------------------------------------------
    CREATE TABLE course
        (
            id         uuid PRIMARY KEY,
            project_id uuid NOT NULL REFERENCES project (id) ON DELETE CASCADE,
            name       text NOT NULL,
            time       text NOT NULL
        );
    CREATE INDEX idx_course_project_time ON course (project_id, time);

    -- ---------------------------------------------------------------------
    -- note (Notizen des Organisators zu einem Team)
    -- ---------------------------------------------------------------------
    CREATE TABLE note
        (
            id       uuid PRIMARY KEY,
            team_id  uuid NOT NULL REFERENCES team (id) ON DELETE CASCADE,
            headline text NOT NULL,
            content  text NOT NULL,
            created  timestamptz NOT NULL
        );
    CREATE INDEX idx_note_team_created ON note (team_id, created);

    -- ---------------------------------------------------------------------
    -- team_audit_log
    -- team_id bewusst ohne FK: Audit-Einträge sollen das Löschen eines
    -- Teams überleben. Die Werte personenbezogener Felder werden beim
    -- Absagen/Löschen geschwärzt, Ernährungsangaben werden nie gespeichert.
    -- ---------------------------------------------------------------------
    CREATE TABLE team_audit_log
        (
            id          uuid PRIMARY KEY,
            team_id     uuid NOT NULL,
            actor_type  audit_actor_type NOT NULL,
            actor_label text,
            action      audit_action NOT NULL,
            changes     jsonb NOT NULL,
            created_at  timestamptz NOT NULL
        );
    CREATE INDEX idx_team_audit_log_team_created ON team_audit_log (team_id, created_at DESC);
    CREATE INDEX idx_team_audit_log_created      ON team_audit_log (created_at);

    -- ---------------------------------------------------------------------
    -- email outbox
    -- ---------------------------------------------------------------------
    CREATE TABLE email_outbox
        (
            id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            team_id         uuid,
            recipient_email text NOT NULL,
            email_type      email_type NOT NULL,
            context         jsonb NOT NULL DEFAULT '{}'::jsonb,
            status          email_status NOT NULL DEFAULT 'pending',
            attempts        integer NOT NULL DEFAULT 0 CHECK (attempts >= 0),
            last_error      text,
            next_attempt_at timestamptz NOT NULL DEFAULT now(),
            created_at      timestamptz NOT NULL DEFAULT now(),
            sent_at         timestamptz,
            CONSTRAINT email_outbox_sent_at_chk CHECK (status <> 'sent' OR sent_at IS NOT NULL)
        );
    CREATE INDEX email_outbox_due_idx      ON email_outbox (next_attempt_at) WHERE status = 'pending';
    CREATE INDEX email_outbox_team_id_idx  ON email_outbox (team_id);
    CREATE INDEX idx_email_outbox_created  ON email_outbox (created_at);
    CREATE INDEX idx_email_outbox_sent     ON email_outbox (sent_at) WHERE status = 'sent';

    -- ---------------------------------------------------------------------
    -- design (inkl. hochgeladener Bilder)
    -- ---------------------------------------------------------------------
    CREATE TABLE design
        (
            id           uuid NOT NULL,
            project_id   uuid NOT NULL REFERENCES project (id) ON DELETE CASCADE,
            name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
            ratio        double precision NOT NULL CHECK (ratio BETWEEN 0.3 AND 3.0),
            doc          jsonb NOT NULL,
            approx_bytes integer NOT NULL CHECK (approx_bytes BETWEEN 1 AND 262144),
            revision     bigint NOT NULL DEFAULT 1 CHECK (revision >= 1),
            is_active    boolean NOT NULL DEFAULT false,
            created_at   timestamptz NOT NULL DEFAULT now(),
            updated_at   timestamptz NOT NULL DEFAULT now(),
            -- the id is chosen by the client; the same id in two projects is independent
            PRIMARY KEY (project_id, id)
        );
    CREATE INDEX idx_design_project ON design (project_id);
    CREATE UNIQUE INDEX uq_design_one_active_per_project ON design (project_id) WHERE is_active;

    CREATE TABLE design_image
        (
            project_id    uuid NOT NULL REFERENCES project (id) ON DELETE CASCADE,
            id            uuid NOT NULL,
            content_type  text NOT NULL CHECK (content_type IN ('image/png', 'image/jpeg')),
            width         integer NOT NULL CHECK (width BETWEEN 1 AND 4096),
            height        integer NOT NULL CHECK (height BETWEEN 1 AND 4096),
            bytes         integer NOT NULL CHECK (bytes BETWEEN 1 AND 2097152),
            sha256        text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$'),
            source_sha256 text NOT NULL CHECK (source_sha256 ~ '^[0-9a-f]{64}$'),
            data          bytea NOT NULL,
            created_at    timestamptz NOT NULL DEFAULT now(),
            PRIMARY KEY (project_id, id)
        );
    CREATE INDEX idx_design_image_created ON design_image (created_at);

    -- Kein ON DELETE-Verhalten zum Bild (NO ACTION): ein referenziertes Bild
    -- kann nicht gelöscht werden. Beim Löschen eines Designs oder Projekts
    -- verschwinden die Referenzen per Kaskade.
    CREATE TABLE design_image_ref
        (
            design_id  uuid NOT NULL,
            project_id uuid NOT NULL,
            image_id   uuid NOT NULL,
            PRIMARY KEY (design_id, image_id),
            FOREIGN KEY (project_id, design_id) REFERENCES design (project_id, id) ON DELETE CASCADE,
            FOREIGN KEY (project_id, image_id)  REFERENCES design_image (project_id, id)
        );
    CREATE INDEX idx_design_image_ref_image ON design_image_ref (project_id, image_id);

    -- ---------------------------------------------------------------------
    -- Löschprotokoll (Rechenschaftspflicht, Art. 5 Abs. 2 DSGVO).
    -- Enthält bewusst KEINE personenbezogenen Daten und keine IDs.
    -- ---------------------------------------------------------------------
    CREATE TABLE deletion_log
        (
            id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
            created_at timestamptz NOT NULL DEFAULT now(),
            kind       text NOT NULL CHECK (char_length(kind) BETWEEN 1 AND 60),
            reason     text NOT NULL CHECK (reason IN
                           ('retention', 'retention_dry_run', 'account_erasure', 'participant_erasure')),
            amount     integer NOT NULL CHECK (amount >= 0)
        );
    CREATE INDEX idx_deletion_log_created ON deletion_log (created_at);

    -- ---------------------------------------------------------------------
    -- Annahme der Nutzungsbedingungen durch Organisatoren (Nachweis der
    -- Vereinbarung inkl. Auftragsverarbeitung, Art. 28 DSGVO)
    -- ---------------------------------------------------------------------
    CREATE TABLE account_terms
        (
            user_id     text NOT NULL,
            version     text NOT NULL CHECK (char_length(version) BETWEEN 1 AND 40),
            accepted_at timestamptz NOT NULL,
            PRIMARY KEY (user_id, version)
        );

