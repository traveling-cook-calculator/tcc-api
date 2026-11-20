-- Rollback von 20261028_designs.up.sql.
-- Achtung: gespeicherte Designs und Bilder gehen dabei verloren; die
-- gelöschte plan_config-Tabelle wird leer wiederhergestellt.
BEGIN;

    DROP TABLE IF EXISTS design_image_ref;
    DROP TABLE IF EXISTS design_image;
    DROP TABLE IF EXISTS design;

    ALTER TABLE note
        DROP CONSTRAINT IF EXISTS note_team_id_fkey,
        ADD CONSTRAINT note_team_id_fkey FOREIGN KEY (team_id) REFERENCES team (id);
    ALTER TABLE course
        DROP CONSTRAINT IF EXISTS course_project_id_fkey,
        ADD CONSTRAINT course_project_id_fkey FOREIGN KEY (project_id) REFERENCES project (id);
    ALTER TABLE team
        DROP CONSTRAINT IF EXISTS team_project_id_fkey,
        ADD CONSTRAINT team_project_id_fkey FOREIGN KEY (project_id) REFERENCES project (id);
    ALTER TABLE share
        DROP CONSTRAINT IF EXISTS share_id_fkey,
        ADD CONSTRAINT share_id_fkey FOREIGN KEY (id) REFERENCES project (id);
    ALTER TABLE plan
        DROP CONSTRAINT IF EXISTS plan_id_fkey,
        ADD CONSTRAINT plan_id_fkey FOREIGN KEY (id) REFERENCES project (id);

    CREATE TYPE access AS ENUM ('link', 'account');
    CREATE TYPE language AS ENUM ('deutsch', 'english');
    CREATE TABLE plan_config
        (
            id uuid PRIMARY KEY REFERENCES project (id),
            access access[] NOT NULL DEFAULT '{}'      ,
            title       text NOT NULL                  ,
            description text NOT NULL                  ,
            date        date NOT NULL                  ,
            language    language NOT NULL
        )
    ;

COMMIT;
