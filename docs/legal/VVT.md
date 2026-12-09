# Verzeichnis der Verarbeitungstätigkeiten (Art. 30 DSGVO)

Stand 2026-11-27. Betreiber: [Name, Anschrift, Kontakt]. Datenschutzbeauftragter: [Name/Kontakt oder „nicht bestellt, siehe DSFA_SCHWELLWERT.md“].

## A. Betreiber als Verantwortlicher (Art. 30 Abs. 1)

| Nr. | Tätigkeit | Zweck | Betroffene | Datenkategorien | Empfänger | Drittland | Löschfrist | TOM |
|---|---|---|---|---|---|---|---|---|
| A1 | Konten der Organisatoren (Keycloak) | Anmeldung, Zuordnung der Projekte | Organisatoren | Kennung (`sub`), E-Mail, Passwort-Hash, Sitzungen | Hoster | [nein] | bis Kontolöschung | TOM.md |
| A2 | Projektdaten der Organisatoren (Event, Gänge, Plan, Gestaltung) | Bereitstellung der Anwendung | Organisatoren | Projektname, Termine, Admin-Benachrichtigungsadresse | Hoster | [nein] | 365 Tage nach Event oder Kontolöschung | TOM.md |
| A3 | Annahme der Nutzungsbedingungen | Nachweis der Vereinbarung inkl. AVV | Organisatoren | Version, Zeitpunkt, Kennung | – | [nein] | mit dem Konto | TOM.md |
| A4 | Server-Logs am Proxy | Betrieb, Sicherheit, Fehlersuche | Besucher | IP-Adresse, Zeitpunkt, URL (ohne Fragment/Token), Statuscode | Hoster | [nein] | [7] Tage | TOM.md |
| A5 | Sicherheitsvorfälle | Meldepflichten, Rechenschaft | Betroffene | siehe DATENPANNEN.md | Aufsichtsbehörde | – | 3 Jahre | – |

Rechtsgrundlagen: A1–A3 Art. 6 Abs. 1 lit. b, A3 auch lit. f, A4 lit. f, A5 lit. c.

## B. Betreiber als Auftragsverarbeiter (Art. 30 Abs. 2)

Verantwortliche: die Organisatoren der Events (Name und Kontakt je Event im Anmeldelink, Tabelle `share`: `organizer_*`).

| Nr. | Verarbeitung | Kategorien | Datenkategorien | Drittland | Löschung | TOM |
|---|---|---|---|---|---|---|
| B1 | Anmeldung und Verwaltung der Teams und ihrer Personen (Tabelle `person`: Hauptperson und Mitglieder mit eigenem Schlüssel) | Teilnehmende, Teammitglieder | Teamname, Adresse, Personenzahl, Altersbestätigung (Zeitpunkt); je Person: Name, E-Mail, Telefon | [nein] | 30 Tage nach Event, spätestens 450 Tage nach Anmeldung; sofort bei Absage | TOM.md |
| B2 | Ernährungsangaben (Art. 9) je Person mit Einwilligungsnachweis der Person selbst | wie B1 | Freitext, Zeitpunkt, Textversion | [nein] | wie B1; sofort bei Widerruf | TOM.md |
| B3 | Routenplanung und Plan | wie B1 | Zuordnung Gastgeber/Gäste | [nein] | wie B1 | TOM.md |
| B4 | E-Mail-Versand (Einladung, Bestätigung, Route) | wie B1 | E-Mail, Teamname, Link | [nein] | Outbox: Token/Secret nach Versand, Zeile nach 14 Tagen | TOM.md |
| B5 | Änderungsprotokoll | wie B1 | Feldänderungen (ohne `diets`) | [nein] | bei Absage anonymisiert, sonst wie B1 | TOM.md |

Unterauftragsverarbeiter: [Hoster, Standort], [Mail-Dienst, Standort] (siehe DIENSTLEISTER.md).
Allgemeine Beschreibung der Maßnahmen: TOM.md.
