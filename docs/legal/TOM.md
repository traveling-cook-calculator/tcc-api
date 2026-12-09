# Technische und organisatorische Maßnahmen (Art. 32 DSGVO)

Risikobasiert: Gesundheitsdaten (Ernährung) und Wohnadressen vieler Privatpersonen, aber kleine Datenmenge und kurze Speicherdauer. Fundstellen beziehen sich auf `tcc-api/src` bzw. `tcc-client`.

| Schutzziel | Maßnahme | Fundstelle |
|---|---|---|
| Vertraulichkeit, Zugriff | Jede Abfrage ist an Projekt und Besitzer bzw. Team-Schlüssel gebunden (keine direkten Objektzugriffe über fremde IDs). Schlüsselvergleich in konstanter Zeit. | `infrastructure/db/team.rs` (`select_by_token`, `select_list_unsafe` mit `project_id`) |
| Anmeldung | JWT (RS256), Audience-Prüfung, Rolle `user`; Keycloak mit Brute-Force-Schutz, Passwortrichtlinie, PKCE S256 | `api/auth.rs`, `tcc-client/deploy/keycloak-realm.template.json` |
| Plan nur für zugelassene Teams | Team in Prüfung oder ohne bestätigte Mail (wenn gefordert) bekommt keinen Plan (`403`) | `application/plan.rs` (`get_team_plan_by_id`) |
| Mail-Bestätigung | Geheimnis nur im Mail-Link, in der DB nur der SHA-256-Hash, einmalig; Token reicht nicht | `application/team.rs`, `infrastructure/db/team.rs` |
| Personen eines Teams | Drei getrennte Zugriffsarten (Organisator-JWT, Team-Schlüssel = Hauptperson, eigener Schlüssel eines Mitglieds). Jede Abfrage ist an Team und Projekt gebunden; ein falscher Schlüssel, eine fremde Person und eine fehlende Person liefern dieselbe Antwort (404). Die Hauptperson sieht von Mitgliedern Name, Mail, Telefon, aber nie den Text der Ernährungsangaben und kann sie nicht eintragen; Einwilligung nur durch die Person selbst mit eigenem Schlüssel | `application/person.rs`, `infrastructure/db/person.rs`, `api/person/mod.rs` |
| Datenminimierung | Optionale Felder; `diets` nie Pflicht (Server und UI); Route-Mail ohne Adressen und fremde Teamnamen; Adressen nur im Plan | `domain/team.rs` (`check_consistency`), `application/mail/context.rs` |
| Einwilligung (Art. 7, 9) | Version und Zeitpunkt serverseitig; ohne Einwilligung keine `diets`; Widerruf jederzeit, auch nach Frist | `application/team.rs` (`apply_diets_consent`) |
| Audit-Log | Keine Ernährungsangaben; Werte bei Absage/Löschung anonymisiert | `domain/team.rs`, `application/team.rs` (`cancel_by_token`) |
| Missbrauchsschutz | Rate-Limits, Honeypot, Obergrenze für Bestätigungs-Mails, Registrierungsgrenze | `rate_limit.rs`, `application/team.rs` |
| Upload-Sicherheit | Bilder werden dekodiert und neu kodiert (keine EXIF/Metadaten, nur PNG/JPEG, Größengrenzen) | `infrastructure/image_codec.rs` |
| Keine Personendaten in Logs | Tests prüfen die Log-Ausgabe; keine IP in Anwendungslogs | `application/db_tests.rs`, `docs/OBSERVABILITY.md` |
| Speicherbegrenzung | Retention-Job mit Trockenlauf und Löschprotokoll; Höchstfrist 450 Tage; Absage löscht sofort | `application/retention.rs`, `infrastructure/db/retention.rs` |
| Übertragung | TLS am Eingang, HSTS-Schalter (`HSTS_HEADER`), Security-Header, CSP erzwungen, `no-referrer` | `tcc-client/docker/nginx.conf.template`, `main.rs` der API |
| Token in URLs | Team-Schlüssel nur im URL-Fragment (nie an Server/Logs); keine Pfad-Token-Routen mehr | `tcc-client/src/deeplink.rs` |
| Mail-Warteschlange | Token und Secret nach Versand aus `context` entfernt; Zeilen nach 14 Tagen gelöscht | `infrastructure/db/email_outbox.rs` |
| Lieferkette | `cargo audit`, SBOM, signierte Images | `.github/workflows` |
| Organisatorisch | Zugriff auf Produktion nur für [Namen]; Schlüssel/Secrets nicht im Repo; Meldeweg für Datenpannen (DATENPANNEN.md); Mitarbeiter verpflichtet auf Vertraulichkeit | [ausfüllen] |
| Verfügbarkeit | Backups [Rhythmus, Aufbewahrung], Wiederherstellung getestet [Datum] | [ausfüllen] |

Offen (siehe `OFFENE_PUNKTE.md`): Hash der Team-Schlüssel, Skript-Hashes in der CSP, zweiter Faktor für Organisatoren.
