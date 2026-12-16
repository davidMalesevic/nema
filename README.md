<p align="center">
  <img src="packaging/nema-logo.png" alt="Nema" width="300">
</p>

<p align="center">
  <b>Prüfungen anonymisieren, extern bewerten lassen, Namen zurückholen.</b><br>
  Alle Namen bleiben lokal und verschlüsselt auf deinem Gerät.
</p>

<p align="center">
  <a href="https://github.com/davidMalesevic/nema/releases/latest"><b>Download: Windows · macOS · Linux</b></a>
</p>

---

Nema ist eine Desktop-App für Lehrpersonen. Sie ersetzt in Prüfungen und Abgaben
(Word, PDF, Excel, PowerPoint, OpenDocument, Text, Code und ZIP) die Namen der Lernenden durch Codes wie `LE-K7M`, damit du die Unterlagen einer KI zur
Bewertung geben kannst, ohne Personendaten herauszugeben. Die bewerteten Unterlagen
holst du danach zurück, und Nema setzt die echten Namen wieder ein.

Die App sendet selbst nichts ins Internet. Was du der KI gibst, entscheidest du.

> **Gib der KI nur den einzelnen Export-Ordner** (`Nema/Für die KI/Nema-Export_…`),
> nie den ganzen Projektordner. Dort liegen auch die Originale und «Mit Namen».

![Projektseite: Klassen wählen, anonymisieren, Namen zurückholen](docs/screenshots/projekt-hell.png)

## Testversion: bitte beachten

Nema ist in einer frühen Testphase. Danke, dass du mithilfst.

- **Arbeite mit Kopien**, nicht mit dem einzigen Original einer Prüfung.
- **Schau den Export an, bevor du ihn weitergibst.** Nema findet Namen in der
  erfassten Schreibweise und schlägt ähnliche Schreibweisen zum Prüfen vor.
  Spitznamen, Handschrift und gescannte PDFs (reine Bilder) erkennt es nicht.
- **Merk dir das Backup-Passwort.** Ohne Schlüsselbund und ohne Passwort ist der
  Tresor nicht mehr lesbar, und damit die Zuordnung Code ↔ Name.
- Rückmeldungen gerne als [Issue](https://github.com/davidMalesevic/nema/issues)
  oder direkt an mich: was unklar war, was nicht ersetzt wurde, was abgestürzt ist.

## Installation

Lade die Datei für dein System von der [Release-Seite](https://github.com/davidMalesevic/nema/releases/latest).

| System | Datei | So startest du |
|---|---|---|
| **Windows** 10/11 | `nema-windows-x64.zip` | ZIP entpacken, im Ordner `Nema` die Datei `Nema.exe` starten. `pdfium.dll` muss im selben Ordner bleiben. |
| **macOS** 11+ (Intel und Apple Silicon) | `nema-macos-universal.dmg` | DMG öffnen, Nema in den Ordner «Programme» ziehen, von dort starten. |
| **Linux** x86_64 | `nema-linux-x86_64.AppImage` | Datei ausführbar machen (`chmod +x`) und starten. Braucht GTK 3. |

Zu jedem Release gehört eine Datei `SHA256SUMS`. Damit prüfst du, ob dein
Download unverändert ist: `shasum -a 256 -c SHA256SUMS --ignore-missing`
(macOS, Linux) bzw. `Get-FileHash nema-windows-x64.zip` (Windows, Wert mit der
Datei vergleichen).

Die App ist noch nicht signiert, darum warnen Windows und macOS beim ersten Start:

- **Windows:** Im blauen Fenster «Der Computer wurde durch Windows geschützt» auf
  *Weitere Informationen* und dann *Trotzdem ausführen* klicken.
- **macOS:** Den ersten Start blockiert macOS. Öffne danach *Systemeinstellungen →
  Datenschutz & Sicherheit* und klicke bei Nema auf *Dennoch öffnen*. Falls das nicht
  angeboten wird, hilft im Terminal:
  `xattr -dr com.apple.quarantine /Applications/Nema.app`

## Erste Schritte

Ein Projekt ist ein Ordner auf deinem Gerät, z. B. der Ordner einer Prüfung mit den
Abgaben. Nema liest die Prüfungen dort ein und legt alles, was es erzeugt, im
Unterordner `Nema` ab:

```
Klassenarbeit 2026/          ← dein Ordner mit den Prüfungen (bleibt unverändert)
  Nema/
    Für die KI/…             ← anonymisierte Exporte, je Lauf ein Ordner
    Von der KI zurück/       ← hier legst du die bewerteten Dateien ab
    Mit Namen/…              ← die Ergebnisse mit echten Namen
```

1. **Tresor anlegen.** Beim ersten Start wählst du, ob der Tresor über den
   Schlüsselbund deines Betriebssystems entsperrt wird, und setzt ein Backup-Passwort.
2. **Klasse erfassen** (links *Klassen & Begriffe*). Klasse anlegen, Namensliste
   importieren (CSV oder TXT, z. B. `Nachname;Vorname;E-Mail`) oder Lernende einzeln
   eintragen. Das machst du einmal pro Klasse.
3. **Neues Projekt…** (links) und den Ordner mit den Prüfungen wählen. Danach führt
   die Projektseite durch drei Schritte:
   1. **Wer kommt vor?** Die Klassen anklicken, die dazugehören.
   2. **Für die KI anonymisieren.** Die Prüfungen aus dem Ordner sind schon
      ausgewählt, ein Klick exportiert sie nach `Nema/Für die KI`. Darunter
      erscheint das **Review**: Tippfehler-Varianten, wahrscheinliche
      Benutzernamen (`nmuster`), Namen, die auch gewöhnliche Wörter sind, und
      alles, was die Schlusskontrolle im Export noch findet, je mit Datei und
      Stelle. Du ersetzt einen Punkt durch den vorgeschlagenen Code oder
      markierst ihn als unbedenklich (gilt nur für diesen Export). Solange
      etwas offen ist, beginnt der Ordnername mit `PRUEFEN_`.
      Den Export-Ordner gibst du der KI deiner Wahl, nur diesen Ordner.
   3. **Namen zurückholen.** Die bewerteten Dateien nach `Nema/Von der KI zurück`
      legen (oder ins Fenster ziehen), «Namen einsetzen»: das Ergebnis liegt in
      `Nema/Mit Namen`.

| Neues Projekt | Nach dem Export |
|---|---|
| ![Projektseite mit den drei Schritten](docs/screenshots/projekt-hell.png) | ![Export mit Tippfehler-Prüfung](docs/screenshots/export-hell.png) |

![Klassen & Begriffe im dunklen Design](docs/screenshots/klassen-dunkel.png)

## Was ersetzt wird

Jede Person bekommt pro Projekt einen eigenen **Code**, z. B. `LE-K7M`. Derselbe
Code gilt in allen Dateien des Projekts; in einem anderen Projekt hat die Person
einen anderen. Aus «Nina Muster hat Aufgabe 3 gelöst» wird «LE-K7M hat Aufgabe 3
gelöst».

| Im Original | Im Export |
|---|---|
| Nina Muster | `LE-K7M` |
| Muster, Nina | `LE-K7M-NNVN` |
| Nina (nur Vorname) | `LE-K7M-VN` |
| Muster (nur Nachname) | `LE-K7M-NN` |
| nina.muster@schule.ch | `le-k7m-em@anonym.invalid` (bleibt eine gültige Adresse) |
| Matrikelnummer 21-123-456 | `PN-…` |
| Vorname, den zwei Personen tragen | `MN-…` (mehrdeutig, kommt beim Rückweg zurück) |
| Klasse «INF 24a» | `KL-…` |
| eigener Begriff (Schule, Ort, Lehrperson) | `BG-…` |
| `nina = 1` in Code (Bezeichner) | `LE_K7M_VN = 1` |
| Datei `Muster_Nina.docx` | `LE-K7M_anonym.docx` |

- **Personen:** Vollname, «Nachname, Vorname», Vor- und Nachname einzeln, E-Mail-Adresse
  und Matrikelnummer. Gross- und Kleinschreibung spielt keine Rolle. Ein Name, der
  auch ein häufiges Wort ist («Max», «Rose»), wird klein geschrieben nicht
  ersetzt, sondern im Review vorgeschlagen.
- **Nur ganze Wörter:** «Tim» wird nicht in «Optimierung» ersetzt. Ein Genitiv-s
  gehört dazu («Annas Lösung»).
- **Tabellenzeilen:** Stehen Vor- und Nachname einer Person in einer Zeile in
  getrennten Spalten (CSV, Excel, OpenDocument), bekommen beide Zellen denselben
  Code mit `-VN` bzw. `-NN`, damit die Zeile der Person zugeordnet bleibt.
- **Klassennamen** der Klassen eines Projekts (ab 4 Zeichen) und **eigene Begriffe**
  wie Schulname, Ort oder Lehrperson (*Klassen & Begriffe*, unten).
- **Datei- und Ordnernamen:** Namen darin werden zu Codes. Der Export-Ordner
  bekommt einen neutralen Namen. Unterordner (z. B. ein Ordner pro Abgabe)
  werden mit übersetzten Namen nachgebildet, damit sich zwei `Abgabe.docx`
  nicht überschreiben.
- **Word (DOCX):** Text in Dokument, Kopf- und Fusszeilen, Fussnoten und Kommentaren,
  auch wenn Word einen Namen intern zerstückelt hat. Änderungsverfolgung wird
  übernommen, Autor und weitere Metadaten werden entfernt, auch wenn darin
  kein Name aus der Liste steht. Auch Alt-Texte von Bildern und Links
  (`mailto:`) werden übersetzt.
- **PDF:** Seiten ohne Namen bleiben unverändert. Eine Seite mit Namen baut Nema
  neu auf: Sie wird als Bild gerendert, die Namen werden im Bild weiss übermalt,
  die Codes kommen als sichtbarer Text darauf, der übrige Text als unsichtbare
  Textebene (durchsuchbar und für die KI lesbar). Solche Seiten sehen leicht
  unschärfer aus als vorher. Metadaten, Anhänge und Kommentarautoren werden
  entfernt. Namen, die das PDF auf mehrere Textstücke verteilt, meldet Nema.
- **Excel (XLSX), PowerPoint (PPTX), OpenDocument (ODT, ODS, ODP):** Zellen, Folien,
  Sprechernotizen, Kommentare, Blattnamen (auch in Formeln), Tabellen und
  Diagramme, Alt-Texte, Links und Metadaten. Vorschaubilder werden entfernt. Eine
  Matrikelnummer in einer Zahlenzelle wird zur Textzelle mit dem Code.
- **Text und Code:** TXT, Markdown, CSV/TSV, JSON, Jupyter-Notebooks, HTML, XML/SVG,
  LaTeX/BibTeX, YAML und gängiger Quellcode (Python, Java, JavaScript/TypeScript, C#,
  C/C++, SQL, PHP …). Im Quellcode bleibt ein Bezeichner ein gültiger Bezeichner
  (`LE_K7M`). Die Zeichenkodierung bleibt erhalten (auch Windows-1252 aus
  Excel), maskierte Namen wie `M&uuml;ller` oder `M\u00fcller` werden gefunden.
- **ZIP** (z. B. Sammel-Download aus Moodle oder Teams): jede Datei darin wird
  einzeln verarbeitet. Dateien in nicht unterstützten Formaten kommen nicht ins
  Ergebnis, Nema meldet sie.
- **Rückweg:** Nema sucht in den bewerteten Dateien die Codes dieses Projekts,
  auch klein geschrieben, mit anderem Bindestrich oder am Zeilenende umbrochen,
  und setzt die Namen ein. Text, der nur fast wie ein Code aussieht
  («LE K7M», «LE-K7MN»), ersetzt Nema nicht, sondern meldet ihn. Codes sind so
  gewählt, dass ein vertauschtes oder falsches Zeichen nie einen anderen
  gültigen Code ergibt. Fehlt eine Person aus dem Export in der Rückgabe, steht
  das im Ergebnis.
- **Tippfehler** («Müler») ersetzt Nema nicht von selbst: Sie erscheinen im
  Review und werden erst nach deiner Bestätigung übernommen, auch in Datei-
  und Ordnernamen.
- **Gespeicherte Schreibweisen:** Einen im Review ersetzten Tippfehler oder
  Benutzernamen merkt sich Nema bei der Person (abschaltbar im Review). In
  künftigen Exporten, auch in anderen Projekten derselben Klasse, wird er ohne
  Rückfrage ersetzt. Die Schreibweisen stehen in der Personenliste und lassen
  sich dort mit einem Klick entfernen. «Unbedenklich» und klein geschriebene
  Wörter merkt sich Nema nicht. Passt eine Schreibweise auf zwei Personen,
  ersetzt Nema sie nicht, sondern legt sie wieder vor.

### Code-Format: Anweisung für die KI

Diesen Absatz kannst du der KI zusammen mit dem Export geben:

```text
Die Namen der Lernenden sind durch Codes ersetzt, z. B. LE-K7M. Ein Code besteht
aus zwei Buchstaben, einem Bindestrich und drei Zeichen, manchmal mit einer
Endung (LE-K7M-VN, LE-K7M-NN, LE-K7M-NNVN). In Programmcode steht er mit
Unterstrichen (LE_K7M_VN), E-Mail-Adressen sehen so aus: le-k7m-em@anonym.invalid.
Andere Präfixe: MN, KL, BG, PN.
- Übernimm jeden Code genau so, wie er im Text steht: gleiche Buchstaben,
  gleiche Bindestriche, gleiche Endung.
- Kürze keinen Code, übersetze ihn nicht, ergänze ihn nicht und erfinde keine
  neuen Codes oder Namen.
- Wenn du eine Person nennst, verwende ihren Code. Schreibe den Code nicht in
  Anführungszeichen und trenne ihn nicht über zwei Zeilen.
```

### Grenzen

- **Nur was in der Liste steht:** Nema sucht die erfassten Namen, Klassen und
  Begriffe. Hinweise auf eine Person im Antworttext, etwa der eigene Lehrbetrieb,
  der Wohnort oder ein Hobby, werden nur ersetzt, wenn du sie als *Begriff*
  erfasst hast. Die Meldung «In diesem Export wurden keine Namen aus deiner Liste
  gefunden» ist darum keine Garantie, dass der Export keine Personendaten enthält.
- **Bilder:** Handschrift, Gesichter und Text in Bildern (auch gescannte PDFs)
  erkennt Nema nicht.
- **Reihenfolge:** Die Reihenfolge von Zeilen, Dateien und Abgaben bleibt erhalten.
  Ist eine Liste alphabetisch nach Namen sortiert, lässt sich daraus ein Name
  erraten.
- **Pseudonymisiert, nicht anonym:** Solange die Zuordnung Code ↔ Name im Tresor
  existiert, sind die Daten pseudonymisiert und nicht anonym im strengen Sinn.
- Alte Office-Formate (DOC, XLS, PPT), RTF, Apple-Formate und E-Mails verarbeitet
  Nema nicht. Beim Hinzufügen steht, wie man sie umwandelt.
- Reine Zahlen ersetzt Nema nur in sichtbarem Text, nicht in Formeln oder internen
  Werten der Office-Dateien.
- Andere Schreibweisen (Spitznamen, «INF24a» statt «INF 24a», gebeugte Formen wie
  «Müllern») werden nicht exakt erkannt. Ähnliche Schreibweisen schlägt das
  Review vor, Spitznamen nicht.
- Sehr kurze Klassennamen wie «3b» bleiben stehen, weil sonst auch «Aufgabe 3b»
  verändert würde.
- Hat im PDF ein eingesetzter Name auch verkleinert keinen Platz, bleibt der
  Code stehen und Nema meldet es.

## Sicherheit

- Klassen, Namenslisten und die Zuordnung Name ↔ Code liegen in einem
  **verschlüsselten Tresor** (AES-256-GCM) im Datenordner der App
  (`%APPDATA%\nema`, `~/Library/Application Support/nema`, `~/.local/share/nema`).
- Der Schlüssel liegt im **Schlüsselbund des Betriebssystems** (Windows Credential
  Manager, macOS Keychain, Linux Secret Service) und zusätzlich, mit deinem
  **Backup-Passwort** geschützt (Argon2id, mindestens 12 Zeichen), im Tresor
  (`key.meta`). Wer eine Kopie dieser Datei hat, kann ohne Begrenzung Passwörter
  ausprobieren: Wähle ein langes Passwort, das du nirgends sonst verwendest.
- Jede Tresordatei ist an ihren Platz gebunden (Dateityp und Projekt-ID gehen
  in die Prüfsumme ein). Vertauschte oder kopierte Dateien lehnt Nema ab.
- Unter macOS und Linux sind Tresordateien nur für deinen Benutzer lesbar
  (Dateien 0600, Ordner 0700).
- Das **Protokoll** enthält nur Codes, Dateinamen ohne Namen und Zähler, keine Klarnamen.
- Keine Netzwerkzugriffe, keine Telemetrie.

### Umstellung auf Codes (ab Version 0.2)

- Beim ersten Öffnen eines älteren Projekts legt Nema eine **verschlüsselte
  Sicherung** der Projektdatei an (`projects/<id>.v1-sicherung.nema`) und
  stellt das Projekt dann auf Codes um. Die erfundenen Namen und alten
  Platzhalter bleiben gespeichert, ältere Exporte lassen sich weiter zurückholen.
- **Danach das Projekt nicht mehr mit Nema 0.1.6 oder älter öffnen.** Diese
  Versionen prüfen das Dateiformat nicht und würden die Codes beim nächsten
  Speichern verlieren. Neuere Versionen lehnen Dateien eines neueren Formats ab,
  statt sie zu überschreiben.
- Ältere Tresordateien (Format `NEM1`) liest Nema weiter und schreibt sie beim
  nächsten Speichern im neuen Format `NEM2`. Ältere Backup-Passwörter unter
  12 Zeichen funktionieren weiter.
- Tresordateien werden atomar geschrieben (temporäre Datei, dann umbenennen):
  Ein Absturz beim Speichern zerstört die Zuordnung nicht.

## Entwicklung

Rust-Workspace mit zwei Crates:

```
core/        nema-core: gesamte Logik, ohne Oberfläche, mit Tests
app/         nema-app: Oberfläche (egui), dünne Schicht über nema-core
packaging/   Logo, Icons, AppImage-Skript, macOS-Bundle-Daten
docs/        Design-Vorgaben (Tokens, Brief) und Screenshots
```

```sh
cargo run -p nema-app                     # starten
cargo test --workspace                    # Tests
cargo clippy --workspace --all-targets    # Lints
cargo build --release -p nema-app         # Release-Build

# Alle Screens als PNG rendern (hell und dunkel), nach target/shots/
cargo test -p nema-app shots -- --ignored
```

Unter Linux braucht der Build die Entwicklungspakete von GTK 3 und D-Bus
(Debian/Ubuntu: `libgtk-3-dev libdbus-1-dev`).

**PDFium:** Die PDF-Verarbeitung braucht Googles PDFium (`pdfium.dll`,
`libpdfium.dylib`, `libpdfium.so`) von
[pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases). Die App
sucht sie in der Umgebungsvariable `NEMA_PDFIUM_LIB`, dann neben der ausführbaren
Datei, dann im Systempfad. `nema-app --check-pdfium` prüft, ob sie gefunden wird.
Die PDF-Tests laufen nur, wenn `NEMA_PDFIUM_LIB` gesetzt ist.

**Releases:** Ein Tag `v*` baut über GitHub Actions die Downloads für alle drei
Systeme (`.github/workflows/release.yml`).

## Rechte

© David Malesevic. Alle Rechte vorbehalten; der Code steht (noch) unter keiner
Open-Source-Lizenz.

Schrift: [Switzer](https://www.fontshare.com/fonts/switzer) von Indian Type Foundry
(Fontshare), in die App eingebettet. PDF-Verarbeitung: PDFium (BSD-Lizenz).
Für Namen, die beim Zurückholen in ein PDF eingesetzt werden, bettet Nema
[Noto Sans](https://notofonts.github.io/) (Version 2.015) ein, unter der SIL Open
Font License 1.1 (`core/assets/NotoSans-OFL.txt`). Die Schrift kommt nur in PDFs,
die Nema zurückgibt, und macht sie um rund 430 KB grösser.
