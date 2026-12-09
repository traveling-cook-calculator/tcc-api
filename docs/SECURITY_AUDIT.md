# Security-Audit (Stand: November 2026)

Umfang: `tcc-api` (Rust/axum/PostgreSQL) und `tcc-client` (Dioxus/WASM), geprüft durch Code-Lesen,
Unit- und DB-Tests. **Nicht** geprüft: Betrieb (Ingress, TLS, Keycloak-Produktivrealm, Backups) und
dynamische Tests gegen eine laufende Umgebung. Leitfrage: *Sieht jede Person nur die Daten, die für sie
bestimmt sind?*

## Zugriffsmodell (Soll)

| Wer | Credential | Darf |
|---|---|---|
| Organisator | Keycloak-JWT | nur Projekte mit `project.user_id = sub` (in jeder SQL-Abfrage) |
| Team | `x-access-token` (vom Browser erzeugte UUIDv4, im Link als Fragment) | nur das eigene Team: ansehen, ändern (nur erlaubte Felder), absagen, eigenen Plan/Design lesen |
| Bestätigung der Mailadresse | Token **und** Verify-Secret aus der Mail | Mail bestätigen (ein unbestätigtes Team darf trotzdem ändern und absagen, z. B. um eine falsche Adresse zu korrigieren; die Adressänderung setzt die Bestätigung zurück) |
| Öffentlich | Projekt-ID im Share-Link | Share-Konfiguration lesen, Team anlegen |

## Geprüft und in Ordnung

* Alle Organisator-Routen (Projekt, Kurse, Notizen, Plan, Audit-Log, Share-Config, Designs) binden den
  Besitzer in der Abfrage; Team-Routen binden `(project_id, team_id, token)` zusammen.
* Token-Vergleich in konstanter Zeit; falscher Token und fehlendes Team liefern denselben Fehler.
* Design-Bilder sind projektgebunden; abgesagte Teams bekommen `409`.
* HTML-Mails escapen automatisch; Markdown der Planbeschreibung läuft über eine Allowlist
  (`javascript:`-Links blockiert), die CSP sperrt fremde Bilder.
* Body-Limits, Timeouts, Concurrency-Cap, Sicherheits-Header, Logs ohne Personendaten.

## Funde und Behandlung

| # | Schwere | Fund | Status |
|---|---|---|---|
| 1 | hoch | **Mail-Bestätigung bewies nichts**: `POST …/verify` prüfte nur den Zugangstoken, wer den Teamlink hatte, konnte „bestätigen“ (auch `require_email_verification` umgehbar). | **behoben**: serverseitig erzeugtes Verify-Secret (UUIDv4), nur der SHA-256-Hash liegt in der DB, das Secret steht nur im Mail-Link, einmalig, konstanter Zeitvergleich, bei jedem erneuten Versand ersetzt (Migration `20261127_initial`, vorher `20261114_team_flow`) |
| 2 | mittel | **Gast konnte per Token das ganze Team löschen** (`POST …/erase`). | **behoben**: Endpunkt entfernt. Löschen nur durch den Organisator („Absage bestätigen“); die Absage löscht Adresse, Ernährungshinweise und Personenzahl sofort. Rest-Risiko Art. 17 siehe `DATENSCHUTZ.md` |
| 3 | mittel | **Gast-DTO verriet interne Felder**: `created_by_user` (Keycloak-ID des Organisators bei von ihm angelegten Teams), `last_route_hash`, der eigene Token. | **behoben**: eigenes schlankes `TeamSelfDTO` |
| 4 | mittel | **Plan ohne Design**: der Server lieferte den Plan, nur der Client fiel auf ein „klassisches Blatt“ zurück. | **behoben**: ohne aktives Design `404 no_active_design` für Teams, Route-Mails `422`; die Seite fragt gar nicht erst an (`plan_published`) |
| 5 | mittel | **Rate-Limit falsch konfiguriert**: `per_second(10)` bedeutet in `tower_governor` „eine Anfrage alle 10 Sekunden“. Effektiv Burst 20, danach 0,1 Anfragen/s. Ursache der 429er bei normaler Nutzung. Zusätzlich gab es nur einen Eimer für alles. | **behoben**: Rate wird in Anfragen pro Sekunde umgerechnet (Standard 50/s, Burst 200); getrennter, strengerer Eimer für `POST team`, `verify`, `resend`, `cancel` (20/min, Burst 15) |
| 6 | mittel | **Missbrauch der öffentlichen Registrierung**: Fake-Teams füllen `max_teams`, Mails an fremde Adressen. | **abgeschwächt**: strenger Eimer, Honeypot-Feld, Limit je Adresse und Stunde (jetzt auch beim erneuten Versand), Organisator kann Fake-Teams löschen. Ein Captcha gibt es nicht (bewusst) |
| 7 | mittel | **Abgesagte Teams zählten bei `max_teams`** mit (Platzverlust, Hebel für Spam). | **behoben**: Zählung ohne abgesagte Teams; harte Obergrenze 255 zählt alle Zeilen |
| 8 | mittel | **Mitgliederzahl 1…10000 im DTO, aber 0…255 in der DB** → 500 statt 400. | **behoben**: DTO und Client begrenzen auf 255 |
| 9 | mittel | **Gast konnte Felder setzen, die der Organisator nicht abfragt** (alles, was das DTO hergab). | **behoben**: `allowed_fields` wird serverseitig erzwungen (`400`) |
| 10 | niedrig | Mail-Adresse eines Teams ließ sich ändern, ohne dass die Bestätigung verfiel. | **behoben**: neue Adresse → Bestätigung zurückgesetzt, neues Secret, neue Mail (Limit je Adresse gilt) |
| 11 | niedrig | `count as u8` brach bei >255 um statt zu begrenzen. | **behoben** |
| 12 | niedrig | Betreff der Mails enthält einen vom Gast getippten Teamnamen. | **behoben**: Steuerzeichen werden ersetzt (Header-Injection) |
| 13 | niedrig | Ein unlesbares Design hätte den Mailversand blockiert. | **behoben**: Mail fällt auf das Standard-Aussehen zurück |
| 14 | niedrig | CSP erlaubt `script-src 'unsafe-inline'`; kein HSTS im nginx-Template. | **offen**: Dioxus-Bootstrap braucht ein Inline-Skript; Nonce/Hash lässt sich nur im Browser prüfen. HSTS gehört an den TLS-Rand |
| 15 | niedrig | Session (Access-/Refresh-/ID-Token) liegt in `localStorage` und ist bei XSS auslesbar. | **akzeptiert** (SPA-üblich, in der Datenschutzerklärung benannt); Gegenmittel: Allowlist, CSP, Access-Token 15 min |
| 16 | niedrig | Test-Realm: Direct Grants, offene Registrierung, Wildcard-Redirects. | **Checkliste**: im Produktivrealm exakte Redirect-URIs, Direct Grants aus, Registrierung bewusst wählen |
| 17 | niedrig | Archiv enthielt `.env` (Testzugänge) und das Binary `tcc_api`. | **Hinweis**: nicht ausliefern; Zugangsdaten rotieren, falls sie je echt waren |

## Restrisiken, bewusst akzeptiert

* Wer den Teamlink (Fragment `#token=…`) kennt, kann das Team ändern und absagen. Der Link wird in der Mail und
  auf der Teamseite als geheim gekennzeichnet; er steht nie in Server- oder Proxy-Logs (Fragment).
* Der Verify-Link steht im Klartext in der Outbox-Tabelle, bis die Mail versendet und die Zeile bereinigt ist.
* Team-ID und Token entstehen im Browser (Entscheidung wegen Verbindungsabbrüchen). Ein Angreifer kann damit nur
  seine **eigenen** Zugangsdaten wählen; fremde Teams erreicht er nicht, ihre 122-Bit-Token sind nicht ratbar.
* Eine Person, die eine fremde Mailadresse für ein neues Team angibt, löst eine Mail an diese Adresse aus. Der
  Empfänger kann nichts bestätigen, was er nicht wollte; die Adresse bleibt „unbestätigt“.

## Nach dem Einspielen prüfen

1. `cargo test --bin tcc_api -- --include-ignored` mit `DATABASE_URL` (DB-Tests inkl. neuer Migration).
2. Header `x-ratelimit-limit` einer normalen Antwort zeigt 200 (Burst), bei `POST team` 15.
3. Eine Einladungsmail ansehen: Button „E-Mail-Adresse bestätigen“ führt zu `…#token=…&verify=…`;
   der Link der Teamseite (nur `#token=…`) bestätigt nichts.
4. Share-Config prüfen: erlaubte, Pflicht- und Prüf-Felder je Detail; `MAIL_PROVIDER_LINE` gesetzt.
