-- =====================================================================
-- Schedule-Designs (inkl. hochgeladener Bilder),
-- Entfernen von plan_config, Löschkaskaden für Projekt/Team.
-- =====================================================================
BEGIN;

    -- ---------------------------------------------------------------------
    -- 1) plan_config und die zugehörigen Enum-Typen entfernen
    --    (Titel/Datum stehen in project.name / project.occur, die Sprache
    --    wählt der Besucher im Client, `access` wurde nie ausgewertet).
    -- ---------------------------------------------------------------------
    DROP TABLE IF EXISTS plan_config;
    DROP TYPE IF EXISTS access;
    DROP TYPE IF EXISTS language;

    -- ---------------------------------------------------------------------
    -- 2) Löschkaskaden: Beim Löschen eines Projekts (bzw. Teams) müssen die
    --    abhängigen Zeilen mitgelöscht werden, statt mit einem FK-Fehler
    --    (HTTP 500) abzubrechen.
    -- ---------------------------------------------------------------------
    ALTER TABLE plan
        DROP CONSTRAINT IF EXISTS plan_id_fkey,
        ADD CONSTRAINT plan_id_fkey
            FOREIGN KEY (id) REFERENCES project (id) ON DELETE CASCADE;

    ALTER TABLE share
        DROP CONSTRAINT IF EXISTS share_id_fkey,
        ADD CONSTRAINT share_id_fkey
            FOREIGN KEY (id) REFERENCES project (id) ON DELETE CASCADE;

    ALTER TABLE team
        DROP CONSTRAINT IF EXISTS team_project_id_fkey,
        ADD CONSTRAINT team_project_id_fkey
            FOREIGN KEY (project_id) REFERENCES project (id) ON DELETE CASCADE;

    ALTER TABLE course
        DROP CONSTRAINT IF EXISTS course_project_id_fkey,
        ADD CONSTRAINT course_project_id_fkey
            FOREIGN KEY (project_id) REFERENCES project (id) ON DELETE CASCADE;

    ALTER TABLE note
        DROP CONSTRAINT IF EXISTS note_team_id_fkey,
        ADD CONSTRAINT note_team_id_fkey
            FOREIGN KEY (team_id) REFERENCES team (id) ON DELETE CASCADE;

    -- ---------------------------------------------------------------------
    -- 3) design
    --    `doc` enthält das validierte Design (ohne Bilddaten) als kanonisches
    --    JSON. `is_active`: höchstens ein aktives Design pro Projekt.
    -- ---------------------------------------------------------------------
    CREATE TABLE design
        (
            id           uuid NOT NULL                                             ,
            project_id   uuid NOT NULL REFERENCES project (id) ON DELETE CASCADE   ,
            name         text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60)  ,
            ratio        double precision NOT NULL CHECK (ratio BETWEEN 0.3 AND 3.0),
            doc          jsonb NOT NULL                                            ,
            approx_bytes integer NOT NULL CHECK (approx_bytes BETWEEN 1 AND 262144),
            revision     bigint NOT NULL DEFAULT 1 CHECK (revision >= 1)           ,
            is_active    boolean NOT NULL DEFAULT false                            ,
            created_at   timestamptz NOT NULL DEFAULT now()                        ,
            updated_at   timestamptz NOT NULL DEFAULT now()                        ,
            -- the id is chosen by the client; the same id in two projects is independent
            PRIMARY KEY (project_id, id)
        )
    ;
    CREATE INDEX idx_design_project ON design (project_id);
    CREATE UNIQUE INDEX uq_design_one_active_per_project
    ON design (project_id) WHERE is_active;

    -- ---------------------------------------------------------------------
    -- 4) design_image: hochgeladene (neu kodierte) Bilder, Primärschlüssel
    --    (project_id, id), damit dieselbe UUID in verschiedenen Projekten
    --    unabhängig ist und nichts über fremde Projekte verrät.
    -- ---------------------------------------------------------------------
    CREATE TABLE design_image
        (
            project_id    uuid NOT NULL REFERENCES project (id) ON DELETE CASCADE,
            id            uuid NOT NULL                                           ,
            content_type  text NOT NULL CHECK (content_type IN ('image/png', 'image/jpeg')),
            width         integer NOT NULL CHECK (width BETWEEN 1 AND 4096)       ,
            height        integer NOT NULL CHECK (height BETWEEN 1 AND 4096)      ,
            bytes         integer NOT NULL CHECK (bytes BETWEEN 1 AND 2097152)    ,
            sha256        text NOT NULL CHECK (sha256 ~ '^[0-9a-f]{64}$')         ,
            source_sha256 text NOT NULL CHECK (source_sha256 ~ '^[0-9a-f]{64}$')  ,
            data          bytea NOT NULL                                          ,
            created_at    timestamptz NOT NULL DEFAULT now()                      ,
            PRIMARY KEY (project_id, id)
        )
    ;
    CREATE INDEX idx_design_image_created ON design_image (created_at);

    -- ---------------------------------------------------------------------
    -- 5) design_image_ref: welches Design welches Bild referenziert.
    --    Kein ON DELETE-Verhalten zum Bild (NO ACTION): ein referenziertes
    --    Bild kann nicht gelöscht werden. Beim Löschen eines Designs oder
    --    Projekts verschwinden die Referenzen per Kaskade.
    -- ---------------------------------------------------------------------
    CREATE TABLE design_image_ref
        (
            design_id  uuid NOT NULL,
            project_id uuid NOT NULL,
            image_id   uuid NOT NULL,
            PRIMARY KEY (design_id, image_id),
            FOREIGN KEY (project_id, design_id) REFERENCES design (project_id, id) ON DELETE CASCADE,
            FOREIGN KEY (project_id, image_id)  REFERENCES design_image (project_id, id)
        )
    ;
    CREATE INDEX idx_design_image_ref_image ON design_image_ref (project_id, image_id);

COMMIT;
