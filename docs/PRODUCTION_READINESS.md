# Produktionsbetrieb: Konfiguration, Härtung, Checkliste

## 1. Konfiguration

Alles kommt aus Umgebungsvariablen (`src/config.rs`). Das Docker-Image läuft mit
`APP_ENV=production` (**strenger Modus**): Der Dienst startet nur mit
ausdrücklich gesetzter Konfiguration und beendet sich sonst mit Exit-Code 2 und
einer Liste aller Probleme. Lokal: `APP_ENV=development` (Standard bei
`cargo run`), dort gelten Entwicklungswerte.

### Pflicht in Produktion

| Variable | Bedeutung | Prüfung |
|---|---|---|
| `DATABASE_URL` | PostgreSQL | darf das Entwicklungspasswort nicht enthalten |
| `AUTH_DOMAIN` | Keycloak-Basis-URL | muss `https://` sein |
| `AUTH_REALM`, `AUTH_AUDIENCE` | Realm, erwartete Audience | |
| `ALLOW_ORIGIN` | erlaubte Browser-Origins, kommagetrennt | nur `https://`, kein `*`; `http://localhost:8080` ist **nicht** mehr automatisch erlaubt |
| `SMTP_HOST`, `EMAIL_SENDER_ADDRESS` | Mailversand (oder bewusst `EMAIL_DISABLED=true`) | `SMTP_TLS=none` verboten |
| `TEAM_DEEPLINK_BASE_URL`, `ADMIN_TEAM_LINK_BASE_URL` | Frontend-Links in Mails | `https://` |

### Optional

| Variable | Standard | Bedeutung |
|---|---|---|
| `ADDR` | `0.0.0.0:3000` | Adresse |
| `DB_MAX_CONNECTIONS` | 10 | Poolgröße je Pod |
| `DB_ACQUIRE_TIMEOUT_SECONDS` | 5 | Wartezeit auf eine Verbindung, danach 503 + `Retry-After` |
| `DB_STATEMENT_TIMEOUT_SECONDS` | 15 | Abbruch einer einzelnen Anweisung (Migrationen ausgenommen) |
| `JWKS_REFRESH_SECONDS` | 600 | Aktualisierung der Keycloak-Schlüssel (mindestens 30) |
| `RATE_LIMIT_PER_SECOND`, `RATE_LIMIT_BURST` | 50, 200 | je Client-IP und Pod: so viele Anfragen **pro Sekunde** dauerhaft, Burst bis zum zweiten Wert. (Bis Version 0.x bedeutete der Wert fälschlich „eine Anfrage alle N Sekunden“: 10 hieß also 0,1 pro Sekunde nach 20 im Burst, das war die Ursache der 429er bei normaler Nutzung.) |
| `RATE_LIMIT_SENSITIVE_PER_MINUTE`, `RATE_LIMIT_SENSITIVE_BURST` | 20, 15 | zusätzlicher, strengerer Eimer je Client-IP für `POST team` (Anmeldung), `…/verify`, `…/resend-verification`, `…/cancel`: sie lösen Mails aus bzw. ändern Daten. Mehrere Gäste hinter derselben IP (Veranstaltungs-WLAN) teilen sich den Eimer |
| `MAIL_PROVIDER_LINE` | leer | eine Zeile mit Name, Anschrift und Kontakt des Betreibers im Fuß jeder Mail (neben den Links auf Impressum und Datenschutzerklärung der Teilnehmerseite) |
| `TRUSTED_PROXY_HOPS` | 1 in Produktion, sonst 0 | Anzahl der Proxys vor dem Dienst (siehe 3.) |
| `REQUEST_TIMEOUT_SECONDS` | 30 | |
| `MAX_CONCURRENT_REQUESTS` | 512 | gleichzeitig bearbeitete Requests je Pod |
| `HSTS` | an in Produktion | `Strict-Transport-Security` |
| `DESIGN_WRITES_PER_MINUTE_PER_PROJECT` u. a. | 30 / 20 / 300 / 60 | Limits der Designs |
| `SMTP_PORT`, `SMTP_TLS` (`starttls`\|`tls`\|`none`), `SMTP_USERNAME`, `SMTP_PASSWORD` | 587/465, `starttls` | |
| `EMAIL_TEMPLATES_DIR`, `EMAIL_DEFAULT_LANGUAGE` (`de`\|`en`) | Image: fest eingebaut, `de` | |
| `EMAIL_WORKER_POLL_INTERVAL_SECONDS`, `_BATCH_SIZE`, `_LEASE_SECONDS`, `_MAX_ATTEMPTS` | 10, 10, 120, 5 | |
| `RETENTION_*` | siehe `docs/DATENSCHUTZ.md` | Löschfristen, Trockenlauf, Schalter |
| `OTEL_*`, `RUST_LOG`, `LOG_FORMAT`, `BUILD_REVISION` | siehe `docs/OBSERVABILITY.md` | |
| `INVITATIONS_PER_ADDRESS_PER_HOUR` | 5 | Einladungsmails je Empfängeradresse und Stunde (Schutz vor Mail-Flooding über die öffentliche Registrierung) |
| `DISABLE_RATE_LIMIT` | aus | **nur Tests/Entwicklung**, hebt auch die Mail-Obergrenze und die Design-Limits je Nutzer auf. Wie bisher schaltet jeder gesetzte Wert ein (`true`, `1`, auch leer); nur `false`, `0`, `no`, `off` schalten aus. In Produktion startet der Dienst nicht, wenn es eingeschaltet ist. Kontrolle: Header `x-ratelimit-limit` ist 10000 (an) statt 20 (aus) |

## 2. Was bereits abgesichert ist

| Bereich | Maßnahme |
|---|---|
| Authentifizierung | RS256, Issuer, Audience, `exp`/`nbf`/`sub` Pflicht, nur Access-Tokens (`typ=Bearer`), 30 s Toleranz |
| Schlüsselrotation | Keycloak-Schlüssel werden regelmäßig und bei unbekannter `kid` (höchstens alle 30 s) neu geladen; bei Ausfall bleiben die alten gültig |
| Teilnehmer-Zugang | geheimer Token, Vergleich in konstanter Zeit, Token muss eine zufällige UUID v4 sein (nicht die Null-UUID) |
| Missbrauch | Rate-Limit je Client-IP mit vertrauenswürdiger Proxy-Zählung (`X-Forwarded-For` von rechts), Obergrenze für Einladungsmails je Adresse, Größen-/Zeitlimits, Concurrency-Limit |
| Antwortheader | `nosniff`, `X-Frame-Options: DENY`, CSP `default-src 'none'`, `Referrer-Policy`, `Cache-Control: no-store`, HSTS; auch an 429/408/Panic-Antworten |
| CORS | explizite Origins, **vor** dem Rate-Limit, damit auch 429 für das Frontend lesbar ist (`Retry-After` ist freigegeben) |
| Robustheit | Panics werden zu 500, Pool-Timeout wird zu 503 mit `Retry-After`, Graceful Shutdown (5 s Drain, `ready` wird vorher rot) |
| Datenbank | Timeouts, Leerlauf-Transaktionen werden nach 60 s beendet, langsame Anweisungen werden gemeldet; Migrationen auf eigener Verbindung |
| Health | `/health/live` ohne Abhängigkeiten, `/health/ready` aus dem Cache (ruft Keycloak **nicht** bei jedem Aufruf) |
| Fehler | interne Fehlertexte gehen nie an den Client |
| Lieferkette | `cargo audit`, SBOM, Signatur, Provenance in der CI; Renovate führt Major-Updates und sicherheitsrelevante Crates nicht automatisch zusammen; Updates erst nach 7 Tagen |
| Daten | Löschkonzept, Export, Löschung, kein Personenbezug in Telemetrie (`docs/DATENSCHUTZ.md`) |

## 3. Betriebscheckliste vor dem Livegang

**Netzwerk/Ingress**
- [ ] TLS am Ingress, nur TLS 1.2+; HTTP leitet um. Der Dienst selbst spricht HTTP.
- [ ] `TRUSTED_PROXY_HOPS` entspricht der Zahl der Proxys, die `X-Forwarded-For`
      **anhängen**. Der Ingress muss einen vom Client mitgeschickten Header
      nicht löschen (die Zählung von rechts ist dagegen sicher), aber der Dienst
      darf **nicht direkt** aus dem Internet erreichbar sein (NetworkPolicy/Security
      Group nur vom Ingress). Bei falschem Wert sehen alle Clients gleich aus
      (zu strenges Limit) oder jeder kann sich eine neue IP geben.
- [ ] Rate-Limits sind **je Pod im Speicher**: bei N Pods gilt effektiv N-fach.
      Für strengere globale Grenzen zusätzlich am Ingress/WAF drosseln
      (empfohlen: strengere Grenze für `POST .../team/*`, `.../resend-verification`).
- [ ] Request-Body-Größe am Ingress begrenzen (die App begrenzt ebenfalls).
- [ ] Zugriffsprotokolle des Proxys höchstens 7 Tage aufbewahren.

**Betrieb**
- [ ] Probes: Liveness `GET /health/live`, Readiness `GET /health/ready`;
      `terminationGracePeriodSeconds` ≥ 30 (5 s Drain + laufende Requests + Telemetrie-Flush).
- [ ] Ressourcen-Limits setzen; mindestens 2 Replikas (Rolling Update ohne Ausfall).
- [ ] Datenbank: eigener Benutzer **ohne** Superuser-Rechte (DDL nur für die
      Migration, siehe unten), Verschlüsselung der Verbindung (`sslmode=require`
      in `DATABASE_URL`), Backups mit Aufbewahrung ≤ 30 Tage, regelmäßig Restore testen.
- [ ] Migrationen laufen beim Start (sqlx sperrt per Advisory-Lock, mehrere Pods
      sind sicher). Für striktere Trennung: Migration als eigener Job mit dem
      DDL-Benutzer, die App mit einem Benutzer ohne DDL-Rechte betreiben.
- [ ] Secrets (`DATABASE_URL`, `SMTP_PASSWORD`) aus dem Secret-Store, nicht im Image/Repo.
- [ ] Keycloak: Schlüsselrotation aktiv, Brute-Force-Schutz, MFA für Organisatoren,
      Audience-Mapper für `AUTH_AUDIENCE`, ID-Tokens haben eine andere Audience.
- [ ] Alarme aus `tests/infra/alerts.yml` in Betrieb, ein Mensch ist erreichbar.
- [ ] Erstes Ausrollen mit `RETENTION_DRY_RUN=true` (siehe `docs/DATENSCHUTZ.md#betrieb`).
- [ ] SPF/DKIM/DMARC für die Absenderdomain, sonst landen Einladungen im Spam.

**Recht** (siehe `docs/DATENSCHUTZ.md`)
- [ ] Datenschutzerklärung mit Empfängern (andere Teilnehmer), Fristen, Rechten.
- [ ] Einwilligung für Ernährungshinweise (Art. 9) im Frontend.
- [ ] AV-Verträge, Verarbeitungsverzeichnis, Prozess für Datenpannen (72 h).
- [ ] Impressum (§ 5 DDG) im Frontend; keine Cookies/Tracker ohne Einwilligung (§ 25 TDDDG).
- [ ] Lizenzen der Abhängigkeiten gegen die eigene Lizenz prüfen (z. B. `cargo deny check licenses`).

## 4. Weitere Rechtsbereiche (kurz geprüft)

| Thema | Einschätzung |
|---|---|
| NIS2 / KRITIS | trifft kleine Veranstaltungsplattformen voraussichtlich nicht |
| Cyber Resilience Act | gilt für Produkte mit digitalen Elementen; ein selbst betriebener Webdienst ist in der Regel nicht erfasst. Beobachten, falls die Software an Dritte weitergegeben wird |
| Barrierefreiheitsstärkungsgesetz | betrifft vor allem Verbraucher-E-Commerce und das Frontend; bei einem unentgeltlichen Angebot meist nicht einschlägig, im Zweifel prüfen |
| Urheber-/Lizenzrecht | Lizenzen der Abhängigkeiten und der **hochgeladenen Bilder** (Designs): Nutzungsbedingungen, die die Rechte beim Hochladenden belassen und einen Meldeweg für Rechtsverletzungen nennen (DSA-Hinweisverfahren, wenn öffentlich zugänglich) |
| Aufbewahrungspflichten (HGB/AO) | betreffen diese Daten nicht (keine Rechnungen/Buchungen); entsprechende Daten, falls später ergänzt, getrennt behandeln |

Alle Einschätzungen sind keine Rechtsberatung.

## 5. Bekannte Einschränkungen und Empfehlungen

1. **Teilnehmer-Tokens im Klartext in der Datenbank.** Besser: nur den
   SHA-256-Hash speichern (ein 122-Bit-Zufallstoken braucht kein langsames
   Hash-Verfahren). Voraussetzung: der Server erzeugt den Token (heute wählt ihn der
   Client) und „Bestätigungsmail erneut senden" muss einen **neuen** Token
   erzeugen (der alte lässt sich aus dem Hash nicht wiederherstellen). Das ändert
   den API-Vertrag, deshalb noch nicht umgesetzt.
2. **Auth je Route.** Die Berechtigungsprüfung hängt an jeder Route einzeln. Ein
   Vertragstest (`tests/api/security`) prüft, dass jede in `openapi/swagger.yml`
   als „nur Bearer" dokumentierte Operation ohne Token 401 liefert. Neue Routen
   müssen dokumentiert werden, sonst sieht der Test sie nicht.
3. **Rate-Limit im Speicher je Pod** (siehe oben).
4. **Registrierung ohne Bestätigung der Mailadresse** ist möglich (der
   Veranstalter kann `require_email_verification` verlangen). Die Einladung geht
   an die angegebene Adresse (begrenzt auf 5 pro Stunde je Adresse).
5. **Sprache der Mails:** Die Projektsprache existiert nicht mehr (Tabelle
   `plan_config` entfiel), Mails erscheinen in `EMAIL_DEFAULT_LANGUAGE`.
6. **Vorherige Benachrichtigung vor der Projektlöschung** (365 Tage) gibt es
   nicht; Organisatoren können vorher exportieren (`GET /me/export`). Wer das
   möchte, kann eine Hinweismail über `admin_notification_email` ergänzen.
7. **Pods starten nur, wenn Keycloak beim Start erreichbar ist** (die Schlüssel
   werden einmal geholt; danach genügt ein Ausfall von Keycloak für bis zu 1 Stunde,
   bevor `/health/ready` rot wird).
