# Anforderungen an die Mails (Recherche, Stand November 2026)

*Keine Rechtsberatung.* Die Punkte unten sind der Stand der Recherche (u. a. IHK-Merkblätter, e-recht24,
Datenschutz-Notizen) und bilden ab, was die Vorlagen in `email_templates/` umsetzen. Bei Unsicherheit
(Rechtsform, gewerbliche Nutzung) bitte juristisch prüfen lassen.

| Thema | Anforderung | Umsetzung |
|---|---|---|
| Anbieterkennzeichnung (§ 5 DDG) | gilt für geschäftsmäßige Telemedien (Webseite). Für Mails gibt es keine eigene Impressumspflicht, üblich und empfohlen ist die Angabe oder ein Link im Fuß | Fuß jeder Mail: Link auf das **Impressum** der Teilnehmerseite plus Zeile `MAIL_PROVIDER_LINE` (Betreiber, Anschrift, Kontakt) |
| Kommerzielle Kommunikation (§ 6 DDG, § 7 UWG) | Absender erkennbar, Betreff nicht irreführend, Werbung nur mit Einwilligung | die Mails sind Transaktions-/Service-Mails ohne Werbung; Absender und Anlass stehen im Fuß, der Betreff nennt den Inhalt |
| Informationspflichten (Art. 13 DSGVO) | bei Erhebung der Daten (Anmeldeseite) | Anmeldeseite hat den Hinweis; Mails verweisen im Fuß auf die **Datenschutzerklärung**, nennen den Anlass („weil bei der Anmeldung diese Adresse angegeben wurde“) und, was bei unbekannter Anmeldung zu tun ist |
| Datenminimierung (Art. 5, 25 DSGVO) | nur nötige Daten in der Mail | Einladung enthält nur Teamname, Projektname und Links; Routenmail nur die Stationen des Teams |
| Barrierefreiheit (BFSG seit 28.06.2025; Maßstab EN 301 549 / WCAG 2.1 AA) | das BFSG gilt für bestimmte B2C-Dienstleistungen (u. a. E-Commerce) und kennt Ausnahmen für Kleinstunternehmen; ob es hier greift, hängt vom Betreiber ab. Als Qualitätsmaßstab dient WCAG 2.1 AA | `lang`-Attribut, `<title>`, eine `<h1>`, semantische Tabellen (`<th scope>`, `<caption>`), Layout-Tabellen mit `role="presentation"`, Kontrast ≥ 4,5:1 (Test erzwingt es auch für Farben aus dem Design), Schrift ≥ 14 px, 16 px im Fließtext, Links unterstrichen und mit sprechendem Text, große Schaltflächen (≥ 44 px), keine Information nur durch Farbe oder Bild, vollständige **Text-Alternative** (multipart/alternative) |
| Zustellbarkeit/Sicherheit | SPF/DKIM/DMARC des Absenders | Betrieb (nicht Teil des Codes) |
| Betreff-Sicherheit | keine Zeilenumbrüche aus Nutzereingaben | Steuerzeichen im Betreff werden ersetzt |

Design-Bezug: Die Routenmail nimmt Hintergrundfarbe, die größte Fläche als Akzentfarbe und die Schrift der größten
Überschrift aus dem **aktiven Design** des Projekts (`application/mail/theme.rs`). Ein Canvas lässt sich in
Mail-Clients nicht abbilden (keine Web-Fonts, keine freie Positionierung) und wäre als Bild nicht barrierefrei;
deshalb ist der Plan eine echte Tabelle, und der Link „Plan im Browser ansehen“ führt zur Ansicht im vollen Design.
Ohne aktives Design gibt es weder Plan noch Routenmails.
