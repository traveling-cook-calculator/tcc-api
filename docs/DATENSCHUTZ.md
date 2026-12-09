# Datenschutz (DSGVO / BDSG)

> Stand 2026-11-27. Ergänzend: `legal/` (Verzeichnis, TOM, Löschkonzept, Datenpannen, DSFA-Schwellwert,
> Dienstleister, Go-Live-Checkliste, offene Punkte).

> **Hinweis:** Dieses Dokument beschreibt, was die Software technisch tut und
> welche rechtlichen Punkte sich daraus für den Betrieb ergeben. Es ist keine
> Rechtsberatung. Die mit **[Entscheidung]** markierten Punkte müssen vom
> Betreiber (am besten mit Datenschutzbeauftragtem oder Anwalt) geklärt werden;
> sie lassen sich nicht im Code lösen.

## 1. Welche Daten verarbeitet das System?

| Daten | Wo | Wer | Personenbezug |
|---|---|---|---|
| Teamname, Mitgliederzahl | `team` | Teilnehmer | ja (Gruppe, oft Klarnamen) |
| Personen eines Teams: Name, E-Mail, Telefon, Ernährungsangaben; Hauptperson (`is_primary`) und Mitglieder mit eigenem Schlüssel | `person` | Hauptperson (Kontaktdaten), die Person selbst (Ernährung mit eigener Einwilligung) | ja (Gesundheitsdaten Art. 9) |
| Nachweis der Einwilligung in `diets` je Person (Zeitpunkt, Textversion) und Bestätigung „18+“ des Teams (Zeitpunkt) | `person.diets_consent_*`, `team.adult_confirmed_at` | System | ja (Nachweis) |
| Annahme der Nutzungsbedingungen (Version, Zeitpunkt) | `account_terms` | Organisator | pseudonym |
| **Wohnadresse** + Koordinaten | `address` | Teilnehmer | ja, hoch (Gastgeber-Adresse) |
| E-Mail, Telefon | `team` | Teilnehmer | ja |
| **Ernährungshinweise (`diets`)** | `team` | Teilnehmer | ja, **kann Art. 9 DSGVO sein** (siehe 3.) |
| Notizen der Organisatoren zu Teams | `note` | Organisator | ja |
| Zugangs-Token eines Teams | `team.access_token` | System | Zugangsdaten |
| Keycloak-`sub` des Organisators, Projekte | `project.user_id` | Organisator | pseudonym |
| Admin-Benachrichtigungsadresse | `project.admin_notification_email` | Organisator | ja |
| Änderungsprotokoll (alt/neu) | `team_audit_log` | beide | ja (enthält die Werte außer `diets`; wird bei Absage/Löschung anonymisiert) |
| Mail-Warteschlange (Empfänger, Token) | `email_outbox` | System | ja |
| Zugriffsprotokolle (IP) | Ingress / Proxy | Besucher | ja (IP-Adresse) |

Die Anwendung selbst schreibt **keine IP-Adressen** in Logs, Traces oder
Metriken. Die IP kennt nur der Proxy davor (siehe 8.).

## 2. Rollen und Verträge

**[Entschieden, Stand 2026-11-27] Rollen:** Der **Organisator** ist Verantwortlicher für die
Daten seiner Teilnehmenden; der **Betreiber** verarbeitet sie als **Auftragsverarbeiter**
(Art. 28) und ist **selbst Verantwortlicher** für die Konten der Organisatoren, die Logs und die
Sicherheit. Der AV-Vertrag steht in den Nutzungsbedingungen
(`tcc-client/src/side/legal/terms.rs`, Abschnitt 4); die Annahme wird mit Version und Zeitpunkt in
`account_terms` gespeichert und ist vor dem ersten Cloud-Projekt Pflicht (`POST /project` liefert
sonst `403`). Die Anmeldeseite nennt den Veranstalter (`organizer_name`, `organizer_email`,
Anschrift optional), damit Art. 13 Abs. 1 lit. a DSGVO erfüllt ist. Rein private Organisatoren
fallen unter Umständen unter die Haushaltsausnahme (Art. 2 Abs. 2 lit. c); der Betreiber bleibt
dann Verantwortlicher für die Plattform. **Anwaltlich bestätigen lassen** (siehe `legal/OFFENE_PUNKTE.md`).

**Auftragsverarbeiter des Betreibers (Art. 28), je mit AV-Vertrag:**
Hosting/Cloud, Datenbank (falls verwaltet), Keycloak-Betrieb (falls extern),
SMTP-/Mail-Anbieter, Observability-Backend (Logs/Traces/Metriken, falls extern),
Backup-Anbieter. Bei Anbietern außerhalb der EU/des EWR: Drittlandübermittlung
(Art. 44 ff., Angemessenheitsbeschluss oder Standardvertragsklauseln).

## 3. Rechtsgrundlagen und besondere Kategorien

* **Registrierung und Durchführung der Veranstaltung:** Art. 6 Abs. 1 lit. b
  (Vertrag/vorvertragliche Maßnahme) bzw. lit. f (berechtigtes Interesse an der
  Organisation). Kein Einwilligungsbanner nötig.
* **Weitergabe an andere Teilnehmer:** Gastgeber sehen Name, Telefon,
  Mitgliederzahl und Ernährungshinweise ihrer Gäste, Gäste sehen Adresse und
  Telefon des Gastgebers (`GET .../team/{id}/plan`). Das ist für den Zweck
  erforderlich, **muss aber in der Information bei der Registrierung stehen**
  (Art. 13 Abs. 1 lit. e, Empfänger) und die Daten werden auf das Nötige
  beschränkt (nur für die Route, nicht dauerhaft; wird nach der Veranstaltung
  gelöscht, Abschnitt 5).
* **Ernährungshinweise (`diets`): [Entscheidung]** „vegetarisch" ist
  unkritisch, „halal", „koscher" oder „Zöliakie/Allergie gegen X" lassen
  Rückschlüsse auf Religion oder Gesundheit zu: Art. 9 Abs. 1, Verarbeitung nur
  mit **ausdrücklicher Einwilligung** (Art. 9 Abs. 2 lit. a). Empfehlung:
  1. Feld optional lassen (`required_fields` im Share-Config; nicht pflichtig machen) oder gar nicht abfragen (nicht in `allowed_fields` aufnehmen: dann wird es weder angezeigt noch gespeichert),
  2. im Frontend einen Hinweis und eine Einwilligungs-Checkbox direkt am Feld,
  3. Freitext-Hinweis: „Bitte keine Gesundheitsdaten, nur Unverträglichkeiten, die Gastgeber beachten müssen".
* **Mails an die angegebene Adresse:** Die Einladungsmail ist eine
  Transaktionsmail (kein Marketing, § 7 UWG greift nicht). Weil die Adresse bei
  der öffentlichen Registrierung nicht geprüft wird, ist der Versand pro Adresse
  auf 5 pro Stunde begrenzt (Schutz vor Missbrauch als Spam-Relay). Mit
  `require_email_verification` lässt sich eine Bestätigung verlangen.
* **Minderjährige:** Registrierungen von unter 16-Jährigen sind nicht ausgeschlossen
  (Art. 8 gilt nur für Einwilligungen bei Diensten der Informationsgesellschaft,
  hier nicht der Fall). Das Frontend sollte Teilnahme von Minderjährigen mit
  Erziehungsberechtigten vorsehen.

## 4. Pflichten-Checkliste

| Pflicht | Stand |
|---|---|
| Informationspflichten (Art. 13): Zwecke, Rechtsgrundlagen, **Empfänger (andere Teilnehmer)**, Speicherdauer (Abschnitt 5), Rechte, Beschwerderecht | **Frontend/Texte, [Entscheidung]** |
| Verzeichnis der Verarbeitungstätigkeiten (Art. 30) | Vorlage in Abschnitt 9 |
| Auftragsverarbeitung (Art. 28), Drittland (Art. 44 ff.) | Verträge, [Entscheidung] |
| Löschung nach Zweckfortfall (Art. 5 Abs. 1 e, 17) | **umgesetzt**, Abschnitt 5 |
| Auskunft/Übertragbarkeit (Art. 15, 20) | **umgesetzt**: `GET /me/export`; Teilnehmer: `GET .../team/{id}` |
| Löschung auf Verlangen (Art. 17) | **umgesetzt**: `DELETE /me?confirm=true` (Organisator); Teilnehmer: **Absage = Löschung** (`POST .../cancel`, jederzeit, auch nach der Bearbeitungsfrist): Adresse, Mail, Telefon, Personenzahl, Ernährungsangaben samt Einwilligungsnachweis, Altersbestätigung, Verifizierungsstand und Konto-Zuordnung werden sofort gelöscht, ausstehende Mails des Teams entfernt, frühere Audit-Einträge anonymisiert. Dem Organisator bleiben Teamname, seine Notizen und der Hinweis auf die Absage |
| Berichtigung (Art. 16) | vorhanden (`PATCH .../team/{id}`) |
| Sicherheit der Verarbeitung (Art. 32) | Abschnitt 7 |
| Datenschutz durch Voreinstellung (Art. 25) | Produktionsmodus startet nur mit expliziter Konfiguration; Pflichtfelder wählbar; keine IPs in der App |
| Meldung von Datenpannen (Art. 33/34): 72 Stunden | **Prozess [Entscheidung]**; Hinweise unten |
| DSFA (Art. 35) | Voraussichtlich nicht erforderlich (kein Profiling, kein Massen-Scoring, keine systematische Überwachung). Wegen Art. 9 (Ernährung) und Wohnadressen **kurz dokumentiert prüfen** |
| Datenschutzbeauftragter (§ 38 BDSG) | Nur ab 20 Personen, die ständig Daten automatisiert verarbeiten, oder bei DSFA-Pflicht: wahrscheinlich nicht, prüfen |
| Cookies/Endgerätezugriff (§ 25 TDDDG) | Betrifft das Frontend, **nicht diese API** (sie setzt keine Cookies) |
| Impressum (§ 5 DDG) | Frontend |

**Datenpanne:** Meldung an die Aufsichtsbehörde binnen 72 Stunden nach
Kenntnis (Art. 33), Benachrichtigung der Betroffenen bei hohem Risiko (Art. 34).
Als Indikatoren dienen die Sicherheitsereignisse im Log (`security=true`,
`event.name=auth.rejected`) und die Alarme (`docs/OBSERVABILITY.md#alarme`).
Zuständig ist die Aufsichtsbehörde des Bundeslandes des Verantwortlichen.

## 5. Löschkonzept

### Prinzip

Die Daten werden für die Organisation einer Veranstaltung erhoben. Ist sie
vorbei, ist der Zweck erfüllt (Art. 5 Abs. 1 b, e). Deshalb gilt **zeitgesteuert
und stufenweise**: zuerst verschwinden die Daten der Teilnehmer (am heikelsten:
Adresse, Telefon, Ernährung), später das ganze Projekt des Organisators. Als
Bezugspunkt dient das Veranstaltungsdatum (`project.occur`), nicht die letzte
Aktivität, weil das Datum für den Zweck maßgeblich ist.

### Fristen (Standardwerte, per Umgebungsvariable änderbar)

| Stufe | Was | Wann | Variable |
|---|---|---|---|
| 1 | Kontaktdaten **stornierter** Teams (Mail, Telefon, Ernährung, Grund), ihre Mails; Werte im Änderungsprotokoll werden geschwärzt | 14 Tage nach der Stornierung | `RETENTION_CANCELED_TEAM_DAYS` |
| 2 | **Alle Teilnehmerdaten** eines Projekts: Teams, Notizen, Adressen, Änderungsprotokoll, Mails, Plan, Anmeldelink | 30 Tage nach der Veranstaltung | `RETENTION_PARTICIPANT_DATA_DAYS` |
| 3 | **Das ganze Projekt** (Organisatordaten, Designs, Bilder, Kurse) | 365 Tage nach der späteren von Veranstaltungsdatum und letzter Änderung | `RETENTION_PROJECT_DAYS` |
| 4 | Mail-Warteschlange: gesendet / endgültig fehlgeschlagen / nie zugestellt | 14 / 30 / 7 Tage | `RETENTION_OUTBOX_SENT_DAYS`, `_FAILED_DAYS`, `_PENDING_DAYS` |
| 5 | Änderungsprotokoll ohne zugehöriges Team (Sicherheitsnetz) | 30 Tage | `RETENTION_ORPHAN_AUDIT_DAYS` |
| 6 | Löschprotokoll selbst (ohne personenbezogene Daten) | 3 Jahre | fest |

Die Fristen sind bewusst kurz gewählt; **[Entscheidung]** der Betreiber legt sie
fest und nennt sie in der Datenschutzerklärung. Grenzen: 1 bis 3650 Tage,
Projektfrist nicht kürzer als die Teilnehmerfrist.

### Wie der Mechanismus funktioniert

* Ein Hintergrundjob (`src/jobs.rs`, `src/application/retention.rs`) läuft
  stündlich (`RETENTION_INTERVAL_SECONDS`).
* **Genau eine Instanz arbeitet:** ein PostgreSQL-Advisory-Lock auf einer
  eigenen Verbindung; die anderen Pods überspringen den Durchlauf. Stirbt der Pod,
  wird der Lock mit der Verbindung frei.
* **Kleine Portionen:** höchstens `RETENTION_BATCH_SIZE` Projekte je Stufe und
  Durchlauf, eine Transaktion je Projekt. Es entstehen keine langen Sperren.
* **Idempotent und fehlertolerant:** Läuft eine Stufe auf einen Fehler, laufen
  die anderen weiter (ein defektes Projekt blockiert nichts), der Fehler wird
  gemeldet und der nächste Durchlauf versucht es erneut.
* **Trockenlauf:** `RETENTION_DRY_RUN=true` führt dieselben Anweisungen aus,
  rollt aber zurück und meldet nur die Zahlen. **Beim ersten Einsatz damit
  beginnen** und die Zahlen im Log (`event.name=retention.run`) prüfen.
* **Nachweis (Art. 5 Abs. 2):** Tabelle `deletion_log` (Art, Menge, Grund,
  Zeitpunkt, **keine** Daten, **keine** IDs). Dazu die Metrik
  `tcc.retention.deleted{kind}`.
* **Wiederverwendung:** Die Löschung ganzer Projekte nutzt denselben Code wie
  das Löschen durch den Organisator (`application::project::delete_project`),
  inklusive Designbildern und Audit-Einträgen.
* **Schalter:** `RETENTION_ENABLED=false` schaltet den Job ab (im Produktionsmodus
  wird das beim Start als Warnung ausgegeben).

### Weitere Stellen, an denen Daten liegen (nicht im Job!)

* **Backups:** Gelöschte Daten stecken in Datenbank-Backups, bis diese ablaufen.
  **[Entscheidung]** Backup-Aufbewahrung festlegen (Empfehlung: höchstens 30
  Tage) und in der Datenschutzerklärung nennen. Bei einer Wiederherstellung
  müssen Löschungen nachgezogen werden: der Job tut das automatisch beim
  nächsten Durchlauf, sofern die Fristen überschritten sind. Für Löschungen
  „auf Verlangen" gilt das nicht (siehe `deletion_log`, dort fehlen bewusst
  die IDs): dafür Verfahren festlegen (z. B. Wiederherstellung nur in
  isolierter Umgebung, Löschanfragen danach erneut ausführen).
* **Logs/Traces:** enthalten keine personenbezogenen Daten der Teilnehmer
  (Test `log_safety_tests.rs`). Aufbewahrung der Observability-Backends
  trotzdem begrenzen (Empfehlung: Logs 30 Tage, Traces 7 Tage).
* **Proxy-Zugriffsprotokolle** (IP-Adressen): höchstens 7 Tage.
* **Keycloak:** Konten der Organisatoren. Beim Löschen eines Kontos im Keycloak
  zuerst `DELETE /me?confirm=true` aufrufen (das Frontend sollte beides
  zusammen auslösen). Verwaiste Projekte bereinigt der Job nach 365 Tagen.
* **Mailanbieter:** Zustellprotokolle des SMTP-Anbieters unterliegen dessen
  Aufbewahrung (im AV-Vertrag begrenzen).

### Betrieb

1. **Erstes Ausrollen:** `RETENTION_DRY_RUN=true`, nach einem Tag die Zeile
   `retention.run` und die Tabelle `deletion_log` (Grund `retention_dry_run`)
   ansehen. Stimmen die Zahlen, den Schalter entfernen.
2. **Überwachung:** Alarme `TccApiRetentionNotRunning` und
   `TccApiRetentionFailing` (`tests/infra/alerts.yml`). Läuft der Job nicht,
   werden personenbezogene Daten **nicht** gelöscht: das ist ein
   Datenschutzvorfall, kein Schönheitsfehler.
3. **Stichprobe** monatlich:
   ```sql
   -- nichts Älteres als Frist + Puffer
   SELECT count(*) FROM team t JOIN project p ON p.id = t.project_id
   WHERE p.occur < now() - interval '35 days';
   SELECT count(*) FROM email_outbox WHERE created_at < now() - interval '35 days';
   ```
   Beide sollten 0 liefern.
4. **Frist ändern** wirkt rückwirkend auf alle Daten (beim Verkürzen wird beim
   nächsten Durchlauf gelöscht).

## 6. Betroffenenrechte (technisch)

| Recht | Teilnehmer (Token) | Organisator (Login) |
|---|---|---|
| Auskunft / Übertragbarkeit | `GET /project/{p}/team/{t}` (Header `x-access-token`) | `GET /me/export`: alle Projekte, Teams, Notizen, Änderungsprotokoll, Plan; **ohne** Zugangs-Token |
| Berichtigung | `PATCH /project/{p}/team/{t}` | im selben Projekt |
| Löschung | Absage (`POST .../cancel`): löscht alle personenbezogenen Daten sofort (siehe Abschnitt 4); der Organisator behält Teamname, Notizen und den Hinweis auf die Absage. Ernährungsangaben einzeln: `PATCH`/Update mit leerem `diets` (auch nach der Frist). Anfragen nach Art. 17 gehen an den Organisator | `DELETE /me?confirm=true`: alle Projekte; wiederholbar; `DELETE .../team/{id}` für einzelne Teams |
| Einschränkung | Absage (`.../cancel`) sperrt das Team und löscht die Daten; eine Einschränkung ohne Löschung ist nicht vorgesehen (Anfrage an den Organisator) | |
| Widerspruch | gegenüber dem Verantwortlichen | |

Die Teilnehmer erhalten ihren Zugangs-Token in der Einladungsmail. Wer ihn
verliert, wendet sich an den Organisator (Löschung/Export durch ihn).

## 7. Technische und organisatorische Maßnahmen (Art. 32), Auszug

| Maßnahme | Umsetzung |
|---|---|
| Zugriffskontrolle | Keycloak (RS256), Rolle `user`, Eigentümerprüfung je Projekt, Teilnehmer-Token mit konstantem Zeitvergleich |
| Transportverschlüsselung | TLS am Ingress (Pflicht), HSTS in der App, SMTP nur mit TLS (Produktion erzwingt es) |
| Missbrauchsschutz | Rate-Limit je Client-IP (korrekt hinter Proxy), Mail-Obergrenze je Adresse, Größenlimits, Timeouts, Concurrency-Limit |
| Datenminimierung | Pflichtfelder wählbar, Löschkonzept, keine IP in der App, Telemetrie ohne Personenbezug |
| Protokollierung | Sicherheitsereignisse strukturiert, ohne Tokens und Adressen |
| Integrität/Verfügbarkeit | Transaktionen, Advisory-Locks, Graceful Shutdown, Health-Probes, Backups (Betreiber) |
| Trennbarkeit | Daten je Projekt, Löschung je Projekt/Team |
| Lieferkette | `cargo audit` in der CI, SBOM, signierte Images, Renovate (Major-Updates nur mit Review) |

**Bekannte Restpunkte:** Teilnehmer-Tokens liegen im Klartext in der Datenbank
(nötig, solange der Token aus der Datenbank neu versendet werden kann; Vorschlag
siehe `docs/PRODUCTION_READINESS.md`). Datenbank-Verschlüsselung im Ruhezustand
(Festplatte/Volume) ist Sache des Betreibers.

## 8. Logs, Telemetrie, IP-Adressen

* Die Anwendung loggt: Methode, Routen-*Vorlage* (`/project/{project_id}`),
  Statuscode, Dauer, Request-ID. **Nie:** Query-Strings, Header
  (Authorization, `x-access-token`), Bodies, IP, Mailadressen, Tokens.
* Request-Bodies und Claims werden in `tracing::instrument` ausgeschlossen
  (`skip(payload)`). Der Test `src/log_safety_tests.rs` lässt den Build
  scheitern, wenn jemand `payload`, `claims`, `mail`, `phone`, `diets`,
  `address`, `recipient_email` oder einen Token als Span-Feld aufnimmt.
* Im Log stehen UUIDs von Projekt und Team (Pseudonyme) und die Keycloak-`sub`
  des Organisators. Das ist für den Betrieb nötig und gilt als pseudonym; die
  Aufbewahrung der Logs ist deshalb zu begrenzen.
* IP-Adressen verarbeitet nur der Proxy (für Rate-Limit und Missbrauchsabwehr:
  berechtigtes Interesse, Art. 6 Abs. 1 lit. f). Aufbewahrung kurz halten.

## 9. Vorlage Verzeichnis der Verarbeitungstätigkeiten (Art. 30)

| Feld | Inhalt |
|---|---|
| Verarbeitung | Organisation von „Cook & Run"-Veranstaltungen (Anmeldung, Routenplanung, Benachrichtigung) |
| Verantwortlicher | [Entscheidung] Name, Kontakt (ggf. Datenschutzbeauftragter) |
| Zwecke | Anmeldung, Zuteilung zu Gängen, Routenmitteilung, Absprachen zwischen Organisator und Teams |
| Betroffene | Teilnehmende Teams, Organisatoren |
| Datenkategorien | Name, Adresse, Telefon, E-Mail, Mitgliederzahl, Ernährungshinweise (ggf. Art. 9), Notizen, Änderungsprotokoll; Organisator: Keycloak-ID, E-Mail für Benachrichtigungen |
| Empfänger | Organisator, andere Teilnehmer (Gastgeber/Gäste, soweit für die Route nötig), Auftragsverarbeiter (Abschnitt 2) |
| Drittland | [Entscheidung] je Anbieter |
| Löschfristen | Abschnitt 5 |
| TOMs | Abschnitt 7 |
