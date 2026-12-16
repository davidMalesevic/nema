//! Schlusskontrolle (Phase 1): Sie findet jede Stelle aus A7, A10–A14 und
//! A16 in einer unbereinigten Datei und meldet in der bereinigten nichts.

mod common;
use common::*;
use nema_core::audit::{check_file, check_folder, Finding, Level, Needles};
use nema_core::formats::process_file;
use std::path::Path;

fn needles() -> Needles {
    Needles::new(
        ["Nina Muster", "Muster, Nina", "Nina", "Muster", "Beispiel-Muster", "Beispiel", "nina.muster@schule.ch", "nina.muster", "123456"]
            .map(String::from),
    )
}

fn findings(path: &Path) -> Vec<Finding> {
    check_file(path, &needles()).unwrap()
}

fn has(found: &[Finding], location_part: &str) -> bool {
    found.iter().any(|f| f.location.contains(location_part))
}

/// Prüft: Kontrolle meldet jede erwartete Stelle vorher, nachher nichts.
fn before_after(inp: &Path, expected: &[&str]) {
    let before = findings(inp);
    for e in expected {
        assert!(has(&before, e), "Stelle {e} nicht gemeldet: {before:#?}");
    }
    let ext = inp.extension().unwrap().to_string_lossy().into_owned();
    let out = inp.with_file_name(format!("bereinigt.{ext}"));
    process_file(inp, &out, &nina_mapping()).unwrap();
    let after = findings(&out);
    assert!(after.is_empty(), "nach der Bereinigung: {after:#?}");
}

#[test]
fn kontrolle_a10_a11_word() {
    let d = TmpDir::new("k-a10");
    let header = br#"<w:hdr xmlns:w="x"><w:p><w:r><w:t>Nina</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>Modul</w:t></w:r></w:p></w:hdr>"#;
    let body = r#"<w:p><w:r><w:t>Zeile</w:t><w:br/><w:t>Muster</w:t></w:r></w:p><w:p><w:r><w:pict><v:textbox><w:txbxContent><w:p><w:r><w:t>Feld</w:t></w:r></w:p></w:txbxContent></v:textbox></w:pict></w:r><w:r><w:t>Abgabe von Ni</w:t></w:r><w:r><w:t>na</w:t></w:r></w:p>"#;
    let inp = d.join("in.docx");
    docx_with(&inp, body, &[("word/header1.xml", header)]);
    before_after(&inp, &["word/header1.xml", "word/document.xml"]);
}

#[test]
fn kontrolle_a12_word_parts_and_embedded() {
    let d = TmpDir::new("k-a12");
    let inner = zip_bytes(&[("[Content_Types].xml", b"<Types/>"), ("xl/sharedStrings.xml", br#"<sst><si><t>Nina Muster</t></si></sst>"#)]);
    let chart = br#"<c:chartSpace xmlns:c="x"><c:v>Nina Muster</c:v></c:chartSpace>"#;
    let smart = br#"<dgm:dataModel xmlns:dgm="x" xmlns:a="y"><a:t>Nina</a:t><a:t> Muster</a:t></dgm:dataModel>"#;
    let custom = br#"<Pruefung><Schueler>Nina Muster</Schueler></Pruefung>"#;
    let inp = d.join("in.docx");
    docx_with(
        &inp,
        "<w:p><w:r><w:t>Text</w:t></w:r></w:p>",
        &[
            ("word/charts/chart1.xml", chart),
            ("word/diagrams/data1.xml", smart),
            ("customXml/item1.xml", custom),
            ("word/embeddings/Tabelle1.xlsx", &inner),
        ],
    );
    before_after(&inp, &["word/charts/chart1.xml", "word/diagrams/data1.xml", "customXml/item1.xml", "word/embeddings/Tabelle1.xlsx › xl/sharedStrings.xml"]);
}

#[test]
fn kontrolle_a7_image_metadata() {
    let d = TmpDir::new("k-a7");
    let jpeg = jpeg_with_exif("Nina Muster", 1);
    let inp = d.join("in.docx");
    docx_with(&inp, "<w:p><w:r><w:t>Foto</w:t></w:r></w:p>", &[("word/media/image1.jpeg", &jpeg)]);
    before_after(&inp, &["word/media/image1.jpeg"]);
}

#[test]
fn kontrolle_a14_excel() {
    let d = TmpDir::new("k-a14");
    let wb = br#"<workbook xmlns:mc="m" xmlns:x15ac="x"><mc:AlternateContent><mc:Choice Requires="x15"><x15ac:absPath url="C:\Users\fhuber\Documents\"/></mc:Choice></mc:AlternateContent><sheets><sheet name="Tabelle1" sheetId="1"/></sheets></workbook>"#;
    let persons = br#"<personList xmlns="x"><person displayName="N. Muster" id="{1}" userId="nmuster" providerId="AD"/></personList>"#;
    let inp = d.join("in.xlsx");
    make_zip(&inp, &[("[Content_Types].xml", b"<Types/>"), ("xl/workbook.xml", wb), ("xl/persons/person.xml", persons)]);
    let before = findings(&inp);
    // absPath mit fremdem Benutzernamen: nur über die Metadatenprüfung erkennbar
    assert!(before.iter().any(|f| f.location.contains("xl/workbook.xml") && f.what.contains("absPath")), "{before:#?}");
    assert!(has(&before, "xl/persons/person.xml"));
    before_after(&inp, &[]);
}

#[test]
fn kontrolle_a13_pdf() {
    if !pdfium_or_skip() {
        return;
    }
    let d = TmpDir::new("k-a13");
    let inp = d.join("in.pdf");
    pdf_fixture(&inp, "Abgabe von Nina Muster");
    let before = findings(&inp);
    assert!(has(&before, "Seite 1"), "Seitentext: {before:#?}");
    assert!(before.iter().any(|f| f.location.starts_with("PDF-Objekt")), "Objekte: {before:#?}");
    assert!(before.iter().any(|f| f.what.contains("Anhang")), "Anhang: {before:#?}");
    before_after(&inp, &[]);
}

/// A16: Jedes Metadatenfeld wird gemeldet, auch wenn der Name (Huber) nicht
/// auf der Liste steht.
#[test]
fn kontrolle_a16_metadata_without_listed_name() {
    let d = TmpDir::new("k-a16");
    let core = br#"<cp:coreProperties xmlns:cp="c" xmlns:dc="d"><dc:creator>Familie Huber</dc:creator><cp:revision>3</cp:revision></cp:coreProperties>"#;
    let app = br#"<Properties xmlns="x"><Template>Normal.dotm</Template><Application>Word</Application></Properties>"#;
    let comments = br#"<w:comments xmlns:w="x"><w:comment w:id="0" w:author="Familie Huber" w:date="2026-03-01T10:00:00Z" w:initials="FH"><w:p><w:r><w:t>gut</w:t></w:r></w:p></w:comment></w:comments>"#;
    let settings = br#"<w:settings xmlns:w="x"><w:docVars><w:docVar w:name="a" w:val="b"/></w:docVars></w:settings>"#;
    let rels = br#"<Relationships xmlns="x"><Relationship Id="rId1" Type="t" Target="file:///C:/Users/fhuber/Normal.dotm" TargetMode="External"/></Relationships>"#;
    let inp = d.join("in.docx");
    docx_with(
        &inp,
        "<w:p><w:r><w:t>Text</w:t></w:r></w:p>",
        &[
            ("docProps/core.xml", core),
            ("docProps/app.xml", app),
            ("word/comments.xml", comments),
            ("word/settings.xml", settings),
            ("word/_rels/settings.xml.rels", rels),
        ],
    );
    let before = findings(&inp);
    let meta = |loc: &str, what: &str| before.iter().any(|f| f.location == loc && f.level == Level::Fund && f.what.contains(what));
    assert!(meta("docProps/core.xml", "creator"), "{before:#?}");
    assert!(meta("docProps/core.xml", "revision"), "{before:#?}");
    assert!(meta("docProps/app.xml", "Template"), "{before:#?}");
    assert!(meta("word/comments.xml", "author"), "{before:#?}");
    assert!(meta("word/comments.xml", "initials"), "{before:#?}");
    assert!(meta("word/comments.xml", "Zeitstempel"), "{before:#?}");
    assert!(meta("word/settings.xml", "docVars"), "{before:#?}");
    assert!(meta("word/_rels/settings.xml.rels", "lokaler Pfad"), "{before:#?}");
    before_after(&inp, &[]);

    // OpenDocument
    let content = br#"<office:document-content xmlns:office="o" xmlns:dc="d" xmlns:text="t"><text:p>A<office:annotation><dc:creator>Familie Huber</dc:creator><dc:date>2026-03-01T10:00:00</dc:date><text:p>Notiz</text:p></office:annotation></text:p></office:document-content>"#;
    let meta_xml = br#"<office:document-meta xmlns:office="o" xmlns:meta="m" office:version="1.3"><office:meta><meta:generator>LO</meta:generator><meta:creation-date>2026-03-01T10:00:00</meta:creation-date><meta:editing-duration>PT2H</meta:editing-duration></office:meta></office:document-meta>"#;
    let inp = d.join("in.odt");
    make_zip(&inp, &[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", content), ("meta.xml", meta_xml)]);
    let before = findings(&inp);
    assert!(before.iter().any(|f| f.location == "content.xml" && f.what.contains("creator")), "{before:#?}");
    assert!(before.iter().any(|f| f.location == "meta.xml" && f.what.contains("creation-date")), "{before:#?}");
    before_after(&inp, &[]);
}

/// Verdacht: Name mitten im Wort; Funde in Datei- und Ordnernamen; Text mit
/// Entitäten und JSON-Escapes; UTF-16 in Binärdaten.
#[test]
fn kontrolle_levels_names_and_encodings() {
    let d = TmpDir::new("k-stufen");
    let root = d.join("export");
    std::fs::create_dir_all(root.join("Nina")).unwrap();
    std::fs::write(root.join("Nina/a.txt"), "Benutzer nmuster hat abgegeben").unwrap();
    std::fs::write(root.join("b.json"), r#"{"name": "Nin\u0061"}"#).unwrap();
    std::fs::write(root.join("c.html"), "<p>Ni&shy;na Must&#101;r</p>").unwrap();
    let utf16: Vec<u8> = "\u{0}\u{1}Beispiel\u{0}".encode_utf16().flat_map(u16::to_le_bytes).collect();
    std::fs::write(root.join("d.bin"), utf16).unwrap();
    std::fs::write(root.join("e.txt"), "Muster für die Prüfung\nMatrikel 123456").unwrap();
    let found = check_folder(&root, &needles()).unwrap();
    // als Pfad vergleichen: unter Windows steht «Nina\a.txt»
    let at = |file: &str, loc: &str, level: Level| found.iter().any(|f| f.file == std::path::Path::new(file) && f.location.contains(loc) && f.level == level);
    assert!(at("Nina", "Ordnername", Level::Fund), "{found:#?}");
    assert!(at("Nina/a.txt", "Zeile 1", Level::Verdacht), "{found:#?}");
    assert!(at("b.json", "", Level::Fund), "{found:#?}");
    assert!(at("c.html", "", Level::Fund), "{found:#?}");
    assert!(at("d.bin", "Inhalt", Level::Fund), "{found:#?}");
    assert!(at("e.txt", "Zeile 2", Level::Fund), "Matrikelnummer: {found:#?}");

    // Gegenprobe: saubere Dateien, Codes und neutrale Metadaten
    let clean = d.join("sauber");
    std::fs::create_dir_all(&clean).unwrap();
    std::fs::write(clean.join("LE-K7M_anonym.txt"), "Abgabe von LE-K7M (le-k7m-em@anonym.invalid), Mappe 3, Note 5.5.").unwrap();
    let found = check_folder(&clean, &needles()).unwrap();
    assert!(found.is_empty(), "{found:#?}");
}

/// Name mit Apostroph in einer Excel-Formel: dort verdoppelt (`D''Amico`).
/// Die Kontrolle findet ihn trotzdem.
#[test]
fn apostrophe_doubled_in_formula_is_found() {
    let d = TmpDir::new("apostroph");
    let f = d.join("a.xlsx");
    make_zip(&f, &[("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row r="1"><c r="A1"><f>'LE_TGX_VN D''Amico'!B1</f></c></row></sheetData></worksheet>"#)]);
    let found = nema_core::audit::check_file(&f, &nema_core::audit::Needles::new(["D'Amico".to_string()])).unwrap();
    assert!(found.iter().any(|x| x.what == "D'Amico"), "{found:?}");
}
