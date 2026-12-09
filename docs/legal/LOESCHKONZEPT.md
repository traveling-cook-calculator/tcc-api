# Löschkonzept

| Daten | Löschauslöser | Frist | Wie |
|---|---|---|---|
| Team (Adresse, Mail, Telefon, Personenzahl, Ernährung, Nachweise) | **Absage durch das Team** (= Löschung) | sofort | `cancel_by_token`: alle Personen des Teams (Hauptperson und Mitglieder) gelöscht, Adresse geleert, Outbox-Mails des Teams gelöscht, Audit-Einträge anonymisiert. Bleiben: Teamname, Notizen des Organisators, Status/Zeitpunkt der Absage |
| Weitere Person im Team | Person selbst (eigener Link), Hauptperson oder Organisator | sofort, jederzeit, auch nach der Bearbeitungsfrist | `DELETE .../person/{id}`; die Hauptperson wird nur mit dem Team gelöscht |
| Ernährungsangaben einzeln | Widerruf (Feld leeren oder „Ernährungsangaben löschen“) | sofort, auch nach Bearbeitungsfrist | `update_by_token`; Einwilligungsnachweis wird mitgelöscht |
| Alle Teamdaten eines Events | Retention-Job | 30 Tage nach `occur` | `erase_participants_of_project`: Teams, Notizen, Adressen, Audit-Einträge, Mails, Plan, Anmeldelink |
| Alle Teamdaten (Höchstfrist) | Retention-Job | 450 Tage nach Anmeldung des ältesten Teams, unabhängig vom Eventdatum | wie oben |
| Abgesagte Teams (vom Organisator abgesagt, Altbestand) | Retention-Job | 14 Tage | Kontaktfelder geleert |
| Projekt des Organisators | Retention-Job oder Organisator | 365 Tage nach Event | Projekt, Gänge, Designs, Bilder |
| Konto des Organisators | Organisator („Konto“ → Löschen) | sofort | `DELETE /me?confirm=true`; löscht Projekte, Teilnehmerdaten und Annahme der Nutzungsbedingungen. Das Keycloak-Konto wird getrennt gelöscht |
| Mail-Warteschlange | Versand / Retention | Token und Secret nach Versand; Zeile 14 Tage nach Versand | `complete_success`, Retention |
| Löschprotokoll | Retention | 3 Jahre | enthält keine Personendaten und keine IDs |
| Server-Logs (Proxy) | Log-Rotation | [7] Tage | am Proxy |
| Backups | Rotation | [Tage] | überschreiben; gelöschte Daten verschwinden spätestens nach dieser Frist |

Gesetzliche Aufbewahrungspflichten: für Teilnehmerdaten nicht ersichtlich (keine Rechnungen/Buchungen in der Anwendung). Entstehen Entgelte außerhalb oder innerhalb der Anwendung, sind steuerliche Aufbewahrungsfristen für diese Unterlagen getrennt zu regeln (Anwalt/Steuerberater).

Das Eventdatum (`occur`) ist auf höchstens 12 Monate in der Zukunft begrenzt, damit die Frist nicht beliebig verschoben werden kann.
