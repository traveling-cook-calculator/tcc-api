# Änderungen: Tests für Team-Schlüssel, Anmeldung und Kurse (2026-12-05)

- Neue Tests (laufen gegen einen gestarteten Server, bisher nur kompiliert):
  - `tests/api/team/self_service/token_isolation_test.rs`: der Schlüssel eines Teams öffnet nur dieses Team (nicht das eines
    Geschwister-Teams, nicht das eines anderen Projekts), Schreiben mit falschem Schlüssel, Schlüssel in der Adresse, Werte, die
    kein Schlüssel sind, kaputtes Bearer-Token neben einem Schlüssel, Gäste können den Status ihres Teams nicht wählen.
  - `tests/api/security/mod.rs`: der Schlüssel eines Teams öffnet keine Operation, die nur der Organisator ausführen darf (mit den
    Ids eines echten Projekts und Teams), und ändert nichts am Projekt.
  - `tests/api/sharing/post_team_guard_test.rs`: Honeypot, 18+-Bestätigung, erratbare oder keine UUID als Schlüssel, Grenzen der
    Felder bei der Anmeldung, doppelte Team-Id, Projekt ohne Share-Link.
  - `tests/api/course/limit_test.rs`: höchstens drei Kurse (ein gelöschter gibt den Platz frei, derselbe Kurs zählt nicht doppelt),
    Name 1 bis 200 Zeichen, Zeit nur `HH:MM`.

# Änderungen: Hauptperson wechseln (2026-12-02)

- **API** `POST /project/{p}/team/{t}/person/{id}/primary`: macht ein Mitglied zur Hauptperson (Organisator oder Team-Schlüssel;
  nach der Bearbeitungsfrist nur der Organisator). Mail, Telefon, Ernährungsangaben und `contact_name` des Teams sind die der
  Hauptperson und wechseln mit; Ernährungsangaben samt Einwilligungsnachweis bleiben bei der Person. Die bisherige Hauptperson wird
  Mitglied mit eigenem Schlüssel (Link per Mail, wenn sie eine Adresse hat). Ändert sich dabei die Mail-Adresse des Teams, gilt sie
  als unbestätigt und bekommt die Bestätigungsmail.
- `contact_name` erscheint im Änderungsprotokoll der Teamdaten.
- Tests: `tests/api/team/person_primary_test.rs` (laufen gegen einen gestarteten Server, bisher nur kompiliert).

# Änderungen: Personen im Team (2026-11-29)

- **Tabelle `person`** (eigene Schnittstelle, eigene Tabelle, `team_id` als Verweis): Hauptperson (`is_primary`, benutzt den Team-
  Schlüssel) und Mitglieder mit eigenem Schlüssel. Mail, Telefon, Ernährungsangaben und deren Einwilligungsnachweis liegen nicht
  mehr in `team`. `Team` im Code bleibt eine Sicht, die aus der Hauptperson befüllt wird (`LEFT JOIN person pp …`); neu:
  `contact_name`.
- **API** `POST/GET /project/{p}/team/{t}/person`, `GET/PATCH/DELETE …/person/{id}` mit drei Zugriffsarten (JWT des Organisators,
  `X-Access-Token` = Hauptperson, `X-Person-Token` = die Person selbst). Die Hauptperson kann Mitglieder anlegen und deren
  Name/Mail/Telefon pflegen, **nie** Ernährungsangaben eintragen oder einsehen (`has_diets`/`consented` ja, Text nein).
  Mitglieder tragen ihre Ernährungsangaben nur selbst mit eigener Einwilligung ein, löschen sich jederzeit. Nach der
  Bearbeitungsfrist bleiben Widerruf und Löschen. Höchstens 20 Personen je Team.
- **Mail** `person_invitation`: ein Mitglied mit E-Mail-Adresse bekommt den eigenen Link (Art.-14-Hinweis, Veranstalter).
- **Plan**: Gäste sehen von Gastgebern bis zu zwei Nummern mit Namen (`contacts`), Gastgeber von Gästen bis zu zwei Nummern und
  die Ernährungshinweise je Person (`diet_notes`), nur mit Einwilligungsnachweis. `phone`/`diets` entfallen im Plan.
- Absage löscht alle Personen des Teams; Export (Konto) enthält die Personen.
- Migration `20261127_initial` ohne `BEGIN/COMMIT` (sqlx öffnet die Transaktion). Eine Dev-Datenbank mit dem alten Schema vorher
  löschen: `docker compose down -v`. Der Keycloak-Healthcheck in `tests/infra/docker-compose.yaml` wartet jetzt bis zu 120 s
  (`start_period`) plus 20 Versuche.

# Änderungen: Recht und Datenschutz (2026-11-27)

Umgesetzt auf Grundlage des Audits (siehe `docs/legal/`). Der Server wird neu aufgesetzt, deshalb gibt es **eine
einzige Migration** (`migrations/20261127_initial.up.sql`/`.down.sql`), die alle früheren zusammenfasst. Ein Altbestand
lässt sich damit nicht aktualisieren.

- **Einwilligung zu `diets` (Art. 9 Abs. 2 lit. a DSGVO)** wird serverseitig nachgewiesen: Request-Feld
  `diets_consent_version`, die Zeit setzt der Server (`team.diets_consent_at/_version`). Ohne Einwilligung keine
  Ernährungsangaben (`400`). Ein unveränderter Wert behält den Nachweis, ein geänderter braucht eine neue Einwilligung.
- **Widerruf jederzeit**, auch nach `edit_deadline`: Ernährungsangaben löschen und Absage gehen immer. Alles andere bleibt
  nach der Frist gesperrt.
- **Absage = Löschung** (`POST .../cancel`, ohne Body, ohne Grund, jederzeit): Mail, Telefon, Adresse, Personenzahl,
  Ernährung samt Nachweis, Altersbestätigung, Verifizierungsstand und Konto-Zuordnung werden sofort gelöscht, Mails in der
  Warteschlange entfernt, frühere Audit-Einträge anonymisiert. Dem Organisator bleiben Teamname, Notizen und der Hinweis auf
  die Absage.
- **Audit-Log** speichert nie Werte von `diets`.
- **`diets` kann nie Pflichtfeld sein** (`share_team_config` → `400`).
- **Veranstalter-Angaben** im Anmeldelink: `organizer_name`, `organizer_email` (Pflicht), `organizer_address`; auch in der
  öffentlichen Konfiguration. **`require_adult`** (Standard `true`): Gäste bestätigen mit `adult_confirmed`, dass alle
  mindestens 18 sind (`team.adult_confirmed_at`). `require_email_verification` ist standardmäßig an.
- **Plan nur für zugelassene Teams**: Status `review` oder unbestätigte Mail (wenn gefordert) → `403` „Team has not been
  released yet“.
- **Route-Mail ohne Adressen und fremde Teamnamen**: Gang, Uhrzeit und Rolle (kochen/Gast); beim erneuten Versand sagt
  Betreff und Text, dass es eine Aktualisierung ist.
- **Mail-Warteschlange**: Team-Token und Bestätigungsgeheimnis werden nach dem Versand aus `context` entfernt.
- **Aufbewahrung**: `occur` höchstens 12 Monate in der Zukunft (sonst `400`), dazu Höchstfrist
  `RETENTION_PARTICIPANT_MAX_AGE_DAYS` (Standard 450 Tage ab Anmeldung).
- **Nutzungsbedingungen (mit AV-Vertrag)**: `GET/PUT /me/terms`; ohne Annahme der aktuellen Version (`TERMS_VERSION` in
  `application/account.rs`) kein Projekt (`403`). Export und Löschung des Kontos berücksichtigen die Annahme.
- `docs/legal/` (Verzeichnis, TOM, Löschkonzept, Datenpannen, DSFA-Schwellwert, Dienstleister, Go-Live, offene Punkte).
