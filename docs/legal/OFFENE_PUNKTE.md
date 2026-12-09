# Offene Punkte und anwaltlicher Prüfbedarf

Nicht einschätzbar ohne konkrete Angaben des Betreibers oder bewusst nicht durch den Code lösbar.

## Muss geklärt werden (Angaben fehlen)
1. **Wer ist Betreiber?** Rechtsform, Anschrift, Vertretung, Register, USt-ID, Beschäftigtenzahl (Impressum, § 36 VSBG).
2. **Entgelt?** Nutzungsbedingungen regeln keine Vergütung. Werden Entgelte oder Provisionen erhoben, sind Preisangaben, ggf. §§ 312i, 312j, 312g BGB und das BFSG neu zu prüfen.
3. **Hoster, Serverstandort, Mail-Dienst:** Namen in `config.json`, AV-Verträge, Drittland.
4. **Welche Organisatoren?** Vereine/Firmen oder Privatpersonen (Haushaltsausnahme, Art. 2 Abs. 2 lit. c DSGVO). Bei Firmen ist der AV-Vertrag klar; bei Privatpersonen ist die Einordnung des Betreibers zu prüfen.

## Anwaltlich prüfen lassen
1. **Rollenmodell** Organisator = Verantwortlicher, Betreiber = Auftragsverarbeiter plus eigener Verantwortlicher. Alternative: gemeinsame Verantwortlichkeit (Art. 26). Der Betreiber legt wesentliche Mittel fest (Fristen, Sichtbarkeit zwischen Teams, Mailversand): ein Teil der Literatur sähe das als Mitentscheidung. Folge für Texte: Art. 26 Abs. 2 (wesentlicher Inhalt der Vereinbarung) wäre zu veröffentlichen.
2. **AV-Vertrag in den Nutzungsbedingungen:** reicht die Form (Online-Annahme, Textform, Art. 28 Abs. 9), sind Unterauftragsverarbeiter-Genehmigung und Prüfrechte so wirksam geregelt?
3. **Haftungsklausel** (§§ 305 ff. BGB, insbesondere § 309 Nr. 7 und § 307): gegenüber Verbrauchern und Unternehmern. Kardinalpflichten-Formulierung und „Event-Schäden“-Absatz.
4. **Impressum:** zweiter Kommunikationsweg, Anbieterbegriff bei unentgeltlichem Dienst („in der Regel gegen Entgelt“ in § 5 Abs. 1 DDG), Verweise.
5. **VSBG § 36:** Pflicht zum Hinweis, Wortlaut für `vsbg_notice`.
6. **DSA:** Ist die Anwendung ein Hosting-Dienst im Sinne des DSA (Speicherung von Informationen der Organisatoren, Anzeige gegenüber Teilnehmenden)? Wenn ja: Kontaktstelle, Meldeverfahren, Begründung von Entscheidungen. Der Entwurf (Impressum Abschnitt „Inhalte und Hinweise“, Nutzungsbedingungen Abschnitt 7) deckt das Nötigste ab, aber nicht die Details.
7. **Art. 9 DSGVO:** Reicht die Einwilligung für die Weitergabe der Ernährungsangaben an Gastgeber (Zweckbindung, Widerruf, Daten Dritter im Freitext)? Alternative: Auswahlfelder statt Freitext (Betreiber hat Freitext bewusst beibehalten).
8. **Altersgrenze 18+** als Teilnahmebedingung des Veranstalters: Formulierung gegenüber Minderjährigen, Jugendschutz bei Alkohol in privaten Räumen.
9. **Lebensmittelrecht:** Private häusliche Zubereitung durch Gastgeber ist in der Regel kein Lebensmittelunternehmen (Regelmäßigkeit, Organisation, Entgelt). Das gilt nicht mehr, wenn Veranstalter Speisen oder Getränke verkaufen oder Gastgeber regelmäßig gegen Entgelt kochen. Im Zweifel mit der Lebensmittelüberwachung klären.
10. **Rechtsprechung zu Art. 82 DSGVO** (immaterieller Schadensersatz, Kontrollverlust) und zu Gesundheitsdaten bei der Anmeldung zu Veranstaltungen: aktuell prüfen lassen.

## Zum Personenmodell (neu)
1. **Daten Dritter durch die Hauptperson:** Die Hauptperson kann Name, E-Mail und Telefon von Mitgliedern eintragen (Bequemlichkeit). Rechtsgrundlage Art. 6 Abs. 1 lit. b/f; die Person wird per E-Mail informiert (Art. 14), sofern eine Adresse angegeben ist. Ohne E-Mail-Adresse informiert nur die Hauptperson (weitergegebener Link). Anwaltlich prüfen, ob das reicht.
2. **Der Link eines Mitglieds geht an die Hauptperson.** Technisch kann die Hauptperson mit ihm auch Ernährungsangaben „für“ das Mitglied eintragen und dessen Einwilligung anklicken. Das lässt sich nicht verhindern, die Anwendung verbietet es aber den eigenen Schlüsseln (Team-Schlüssel kann keine Ernährungsangaben setzen) und weist in den Texten darauf hin. Wer das ausschließen will, verschickt Links nur per E-Mail (Link wird dann nicht angezeigt): kleine Änderung, geht zulasten der Bequemlichkeit.
3. **Ernährungsangaben des Organisators** (für eine Person eingetragen) haben keinen Einwilligungsnachweis und werden nicht an Gastgeber weitergegeben.
4. **E-Mail-Bestätigung** gilt nur für die Hauptperson (Team-Ebene). Mails an Mitglieder sind unbestätigt.

## Bewusst offen gelassen (technisch möglich, aber noch nicht umgesetzt)
- **Tokens im Klartext:** `team.access_token` liegt im Klartext in der Datenbank (ein Datenbankleck ermöglicht Übernahme aller Teams). Lösung wäre ein server-erzeugter Schlüssel mit Hash-Speicherung; das ändert die API und die Mail-Links. Die Mail-Warteschlange löscht Token und Bestätigungsgeheimnis nach dem Versand.
- **CSP mit `unsafe-inline` für Skripte** (das Bootstrap-Skript des Dioxus-Bundles ist inline); Hash-Lösung braucht Browser-Test.
- **Zeitliche Staffelung der Adressen:** nicht umgesetzt. Der Organisator gibt den Plan durch die Wahl eines Designs frei; Teams in Prüfung oder ohne bestätigte E-Mail sehen ihn nie.
- **Datenübertragbarkeit für Teams:** Export als JSON vorhanden, Format nicht standardisiert.
