# Dienstleister, Verträge, Drittland

| Dienst | Rolle | Daten | Vertrag nötig | Standort | Status |
|---|---|---|---|---|---|
| Hoster/Cloud: [Name] | Auftragsverarbeiter des Betreibers | alles (Datenbank, Logs, Backups) | AV-Vertrag Art. 28 | [Land] | [ ] geschlossen |
| E-Mail-Dienst: [Name] | Auftragsverarbeiter | E-Mail-Adresse, Nachrichteninhalt (Teamname, Link) | AV-Vertrag Art. 28 | [Land] | [ ] geschlossen |
| Keycloak | vom Betreiber selbst betrieben | Konten der Organisatoren | – (läuft beim Hoster) | [Land] | |
| Adresssuche Nominatim / OpenStreetMap Foundation | **eigener Verantwortlicher** (Browser des Nutzers ruft direkt auf) | eingegebene Adresse bzw. Koordinaten, IP-Adresse des Nutzers | kein AV-Vertrag; Information in der Datenschutzerklärung | Vereinigtes Königreich | Angemessenheitsbeschluss (siehe unten) |
| Observability-Backend (falls extern) | Auftragsverarbeiter | Metriken/Traces ohne Personendaten | AV-Vertrag, wenn Personenbezug möglich | [Land] | [ ] |

## Hinweise
- **Drittland:** Für das Vereinigte Königreich besteht ein Angemessenheitsbeschluss der EU-Kommission, Ende 2025 bis 2031 verlängert. Bei Hostern oder Mail-Diensten mit Sitz oder Muttergesellschaft außerhalb der EU: Angemessenheitsbeschluss oder Standardvertragsklauseln und Transfer-Folgenabschätzung dokumentieren; Datenschutzerklärung (Abschnitt „Empfänger“) anpassen.
- **Adresssuche:** Der Browser ruft den Dienst direkt auf. So verteilt sich die Last auf die IP-Adressen der Nutzer (kein Engpass an einem Server) und der Betreiber gibt keine Adressen an den Dienst weiter. Folgen: (1) Die Datenschutzerklärung nennt den Empfänger (ist geschehen). (2) Die CSP erlaubt den Dienst nur über `GEOCODER_ORIGIN` (Standard: öffentlicher Nominatim), `config.json` → `geocoder_url` muss dazu passen. (3) Der Browser sendet für diese Anfrage nur den Origin als Referrer, damit der Dienst die Anwendung erkennt. (4) Die Nutzungsrichtlinie des öffentlichen Dienstes erlaubt nur gelegentliche Nutzung (etwa eine Anfrage pro Sekunde für die gesamte Anwendung, keine Autovervollständigung, Namensnennung „© OpenStreetMap contributors“; ist geschehen). Bei vielen Anmeldungen: eigenen Nominatim betreiben oder einen Anbieter mit Vertrag wählen und `geocoder_url` + `GEOCODER_ORIGIN` ändern, ohne Code zu ändern. Bei einem Anbieter, der im Auftrag des Betreibers verarbeitet, wäre ein AV-Vertrag nötig und die Datenschutzerklärung anzupassen.
- **Prüfen vor Go-Live:** Stimmen Namen und Standorte in `config.json` (`hosting_provider`, `server_location`, `mail_provider`) mit den Verträgen überein?
