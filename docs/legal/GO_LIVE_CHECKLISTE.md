# Go-Live-Checkliste

**Zwingend** heißt: ohne das nicht veröffentlichen. **Empfohlen** senkt das Risiko weiter.

## Zwingend

### Betreiber und Texte
- [ ] `config.json` für die Produktion ausgefüllt (nicht die Platzhalter): `operator_name`, ggf. `company_name`, `legal_form`, `authorized_representatives`, Anschrift, `contact_email`.
- [ ] Zweiter schneller Kontaktweg im Impressum: `contact_phone` **oder** `contact_form_url` (§ 5 Abs. 1 DDG verlangt E-Mail und einen weiteren Weg; eine Telefonnummer ist nicht zwingend, ein Kontaktformular genügt).
- [ ] Register und USt-ID eingetragen, falls vorhanden (`commercial_register_*`, `vat_id`).
- [ ] `vsbg_notice` geklärt: Pflicht zum Hinweis nach § 36 VSBG? (Unternehmer mit höchstens zehn Beschäftigten am 31.12. des Vorjahres sind ausgenommen; im Zweifel Anwalt.) Kein Link auf die abgeschaltete EU-OS-Plattform.
- [ ] `abuse_contact_email`, `mail_provider`, `hosting_provider`, `server_location` stimmen mit der Wirklichkeit überein (stehen in Datenschutzerklärung und AV-Vertrag).
- [ ] `data_retention_logs_days` entspricht der echten Log-Aufbewahrung am Proxy; `backup_retention_days` entspricht den echten Backups (oder weglassen).
- [ ] Datenschutzerklärung, Nutzungsbedingungen, Impressum, „Cookies & Speicher“ im Browser gelesen (DE und EN) und mit dem Betrieb abgeglichen.
- [ ] Anwaltliche Prüfung der Punkte in `OFFENE_PUNKTE.md` (mindestens Rollen/AV-Vertrag, Haftungsklausel, Impressum).

### Verträge
- [ ] AV-Vertrag mit dem Hoster geschlossen (Art. 28), Serverstandort EU/EWR oder Drittlandgrundlage dokumentiert.
- [ ] AV-Vertrag mit dem Mail-Dienst geschlossen.
- [ ] Entscheidung zur Adresssuche getroffen und umgesetzt (`DIENSTLEISTER.md`): öffentlicher Nominatim nur für gelegentliche Nutzung; sonst eigener Dienst und `geocoder_url` + `GEOCODER_ORIGIN` anpassen.

### Technik
- [ ] Neue Datenbank mit `20261127_initial` (eine Migration); keine Altdaten.
- [ ] Produktions-Keycloak mit `deploy/keycloak-realm.template.json` (`APP_HOST` ersetzt, keine Testnutzer, Direct Grant aus). **Nie** das Test-Realm aus `tests/infra` verwenden.
- [ ] TLS überall; `HSTS_HEADER` am Frontend-Container (oder am Proxy) gesetzt.
- [ ] `CSP_MODE` nicht auf Report-Only gestellt (Standard: erzwungen); `API_ORIGIN`, `AUTH_ORIGIN`, `GEOCODER_ORIGIN` korrekt.
- [ ] API: Produktionsvalidierung der Konfiguration (`config.rs`) besteht; keine Testschalter (Rate-Limit aus o. Ä.).
- [ ] Mail-Versand getestet: Einladung, Bestätigungslink, Route-Mail (ohne Adressen, mit Hinweis „aktualisiert“ beim zweiten Versand).
- [ ] Ende-zu-Ende-Probe mit zwei Test-Teams: Einwilligung (Haken, Widerruf auch nach Frist), Absage löscht alles, Team „in Prüfung“ sieht keinen Plan, 18+-Bestätigung.
- [ ] Retention-Job läuft (`/health` / Metrik); Trockenlauf einmal geprüft.
- [ ] Logs enthalten keine Namen, Adressen, Tokens oder Ernährungsangaben (Stichprobe).

### Organisation
- [ ] Verzeichnis der Verarbeitungstätigkeiten (`VVT.md`) ausgefüllt und abgelegt.
- [ ] Ablauf bei Datenpannen (`DATENPANNEN.md`) bekannt; Aufsichtsbehörde und Kontakt eingetragen.
- [ ] Datenschutzbeauftragten: Pflicht geprüft (Art. 37 DSGVO, § 38 BDSG: in der Regel ab 20 Personen, die ständig automatisiert Daten verarbeiten); Ergebnis in `DSFA_SCHWELLWERT.md` vermerkt.

## Empfohlen
- [ ] Zweiter Faktor (OTP) für Organisatoren in Keycloak.
- [ ] Token-Hashing für Team-Zugangsschlüssel (siehe `OFFENE_PUNKTE.md`, Punkt „Tokens im Klartext“).
- [ ] Eigenen Geocoding-Dienst oder Anbieter mit Vertrag nutzen, sobald viele Anmeldungen zu erwarten sind.
- [ ] Skript-Hashes statt `unsafe-inline` in der CSP (Browser-Test nötig).
- [ ] Monitoring/Alarmierung auf fehlgeschlagene Mails und den Retention-Job.
- [ ] Wiederherstellungsübung für Backups und Test der Löschfristen.
- [ ] Datenschutzhinweise für Organisatoren an einer Stelle verlinken (Footer genügt).
