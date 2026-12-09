# Observability: Logs, Metriken, Traces

Alle drei Signale laufen **über denselben Weg**: OpenTelemetry (OTLP/gRPC) zum
Collector. Die Anwendung kennt keine Backends (Tempo, Loki, Prometheus) und
öffnet keinen `/metrics`-Port am Internet. Der Collector entscheidet, wohin
Daten gehen (`tests/infra/collector-config.yaml`).

```
tcc-api ──OTLP──► Collector ──► Tempo      (Traces)
                            ├─► Loki       (Logs)
                            └─► Prometheus (Metriken) ──► Alarme, Grafana
```

Die Konfiguration erfolgt ausschließlich über Standardvariablen, nichts ist fest
verdrahtet:

| Variable | Bedeutung |
|---|---|
| `OTEL_SDK_DISABLED=true` | kein Export (nur Konsolen-Log) |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | Collector, Standard `http://localhost:4317` |
| `OTEL_SERVICE_NAME` | Standard `tcc-api` |
| `OTEL_RESOURCE_ATTRIBUTES` | zusätzliche Attribute (z. B. `k8s.namespace.name=...`) |
| `OTEL_TRACES_SAMPLER`, `OTEL_TRACES_SAMPLER_ARG` | Sampling, z. B. `parentbased_traceidratio` / `0.1` |
| `OTEL_METRIC_EXPORT_INTERVAL` | Millisekunden, Standard 60000 |
| `RUST_LOG` | Log-Level, Standard `info` |
| `LOG_FORMAT=json\|text` | Konsole: Standard `json` in Produktion, sonst `text` |
| `BUILD_REVISION` | Git-Commit, erscheint als Ressourcen-Attribut |

Jedes Signal trägt dieselben Ressourcen-Attribute: `service.name`,
`service.version`, `service.instance.id` (Pod), `deployment.environment.name`.

## Ein Request, ein Faden

Die Middleware `src/telemetry/http.rs` (äußerste Schicht, sieht also auch
abgewiesene Requests) macht pro Request:

* **Request-ID** (`X-Request-Id`): übernommen, wenn sie harmlos aussieht
  (höchstens 64 Zeichen aus `A-Za-z0-9_-`), sonst neu erzeugt; kommt in der
  Antwort zurück und steht in Span und Log. Ein Nutzer, der „Request abc" meldet,
  führt direkt zum Trace und den Logzeilen.
* **Trace-Kontext** (W3C `traceparent`): Der Span wird Kind des Frontend-Spans,
  Traces von Frontend und API hängen zusammen. CORS erlaubt `traceparent`.
* **Ein Span** `http.request` mit `http.request.method`, `http.route`
  (Vorlage, nie der konkrete Pfad), `http.response.status_code`,
  `request.id`; Status `ERROR` bei 5xx.
* **Ein Access-Log-Eintrag** (`event.name=http.access`): Level `ERROR` bei 5xx,
  `WARN` bei 401/403/429, `DEBUG` für Health-Probes, sonst `INFO`.
* **Metriken** `http.server.request.duration`, `http.server.active_requests`.

Hintergrundjobs und der Mail-Worker folgen demselben Muster: ein Span je Lauf
(`job.run` mit `job.name`, `mail.send` mit `email.type`, `outbox.id`), Zähler und
Dauer.

## Konventionen

**Namen.** Punktnotation nach den OpenTelemetry-Konventionen
(`http.route`, `db.client.connections.usage`). Alles Eigene beginnt mit `tcc.`.

**Logs.**
* Immer strukturierte Felder, kein Text zum Parsen: `warn!(event.name = "auth.rejected", auth.failure = "invalid_token", "...")`.
* `event.name` benennt das Ereignis stabil (`http.access`, `auth.rejected`,
  `retention.run`, `email.send_failed`, `privacy.team_erased`, `job.failed`,
  `panic`). Danach sucht man, nicht nach dem Meldungstext.
* `security=true` kennzeichnet Sicherheitsereignisse (Anmeldung abgewiesen,
  fehlende Berechtigung). Darauf lassen sich Alarme bauen.
* Level: `ERROR` = ein Mensch muss handeln (5xx, Job schlägt fehl, Panic).
  `WARN` = ungewöhnlich, aber behandelt (401/403/429, Mail-Retry,
  Schlüsselaktualisierung fehlgeschlagen). `INFO` = normaler Betrieb (Start,
  Ende eines Laufs, ein Access-Log je Request). `DEBUG` = Diagnose.
* **Nie** loggen: Tokens, Passwörter, Header, Bodies, Query-Strings, IPs,
  Mailadressen, Telefon, Adressen. Der Test `src/log_safety_tests.rs` prüft das
  für `tracing::instrument` (Parameter wie `payload`, `claims`, `mail`,
  `recipient_email` müssen mit `skip(...)` ausgeschlossen sein).
* Fehler **einmal** loggen, dort, wo sie behandelt werden; nicht in jeder
  Schicht erneut.

**Traces.**
* Neue Funktionen der Schichten `application` und `infrastructure` bekommen
  `#[tracing::instrument(skip(self, executor, ...))]`; Parameter mit
  Personenbezug immer überspringen.
* Datenbankabfragen erscheinen als Spans der Repository-Funktion. Langsame
  Anweisungen (> 1 s) meldet sqlx als `WARN`, ohne Parameterwerte.

**Metriken.**
* Attribute haben **wenige feste Werte** (Routenvorlage, Grund, Ergebnis).
  Niemals IDs, Namen, Adressen, IPs: das erzeugt unbegrenzt viele Zeitreihen
  und Personenbezug im Metrik-Backend.
* Neue Metrik: in `src/telemetry/metrics.rs` anlegen (ein Ort), mit Einheit und
  Beschreibung.

## Metriken

Namen im Prometheus (Punkte werden zu `_`, Zähler bekommen `_total`).

| Metrik | Typ | Attribute | Bedeutung |
|---|---|---|---|
| `http.server.request.duration` | Histogramm (s) | Methode, `http.route`, Statuscode | Dauer; daraus Rate, Fehlerquote, p95 |
| `http.server.active_requests` | Zähler hoch/runter | Methode | laufende Requests |
| `tcc.auth.failures` | Zähler | `reason` (`missing_header`, `invalid_header`, `invalid_token`, `missing_permission`) | abgewiesene Anmeldungen |
| `tcc.rate_limit.rejected` | Zähler | `scope` (`ip`, `application`) | gedrosselte Requests |
| `tcc.jwks.refresh` | Zähler | `outcome` | Aktualisierung der Keycloak-Schlüssel |
| `db.client.connections.usage` / `.max` | Gauge | `state` (`used`, `idle`) | Verbindungspool |
| `tcc.job.runs`, `tcc.job.duration` | Zähler, Histogramm | `job.name`, `outcome` (`ok`, `error`, `skipped`) | Hintergrundjobs |
| `tcc.retention.deleted` | Zähler | `kind` | Menge gelöschter Daten je Art |
| `tcc.email.processed` | Zähler | `type`, `outcome` (`sent`, `retry`, `failed`, `dropped`) | Mailversand |
| `tcc.email.queue.pending` | Gauge | | Mails in der Warteschlange |
| `tcc.teams.created` | Zähler | `actor` (`admin`, `participant`) | Registrierungen |
| `tcc.privacy.requests` | Zähler | `type` (`export`, `erase_team`, `erase_account`) | Betroffenenanfragen |

## Alarme

Regeln in `tests/infra/alerts.yml` (für Produktion in den eigenen Alertmanager
übernehmen). Schwellen sind Ausgangswerte und nach den ersten Wochen
anzupassen.

| Alarm | Bedeutung / erste Schritte |
|---|---|
| `TccApiHighErrorRate` | > 5 % 5xx: Logs mit `level=ERROR` und `request.id` der betroffenen Antworten ansehen, Trace öffnen |
| `TccApiPoolTimeouts`, `TccApiDatabasePoolSaturated` | Datenbank langsam oder Pool zu klein (`DB_MAX_CONNECTIONS`); `WARN`-Logs „slow statement" suchen |
| `TccApiSlow` | p95 > 2 s: Trace einer langsamen Route ansehen |
| `TccApiAuthFailureSpike` | viele abgewiesene Tokens: `auth.failure` unterscheiden (Client defekt oder Angriff?) |
| `TccApiRateLimitingActive` | länger gedrosselt: Missbrauch oder Limit zu eng; Proxy-Konfiguration (`TRUSTED_PROXY_HOPS`) prüfen |
| `TccApiSigningKeyRefreshFailing` | Keycloak nicht erreichbar; nach einer Schlüsselrotation scheitern sonst alle Anmeldungen |
| `TccApiRetentionNotRunning` / `Failing` | personenbezogene Daten werden nicht gelöscht: siehe `docs/DATENSCHUTZ.md#betrieb` |
| `TccApiMailQueueGrowing`, `TccApiMailsFailing` | SMTP-Problem; `email.send_failed` mit `error.class` ansehen |

## Lokal ausprobieren

```bash
docker compose -f tests/infra/docker-compose.yaml up -d
OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4317 cargo run
# Grafana http://localhost:5000: Datenquellen Tempo/Loki/Prometheus,
# Dashboard "TCC API"; Prometheus http://localhost:9090
```

In Grafana führt ein Trace in Tempo über „Logs for this span" zu den Loki-Logs
(`tracesToLogsV2` ist eingerichtet).

## Wenn etwas fehlt

* Keine Daten im Collector: `OTEL_SDK_DISABLED` gesetzt? Endpunkt erreichbar
  (gRPC, Port 4317)? Der Export-Fehler wird bewusst nicht ausgegeben (kein Log
  über das Log); beim Start erscheint nur, wenn ein Exporter nicht angelegt
  werden konnte (stderr).
* Beim Beenden (SIGTERM) werden Puffer geleert (bis 5 s je Signal): die letzten
  Requests gehen nicht verloren.
