//! Gesamttest Datenschutz: eine erfundene Klasse mit zwei gleichen Vornamen,
//! zwei gleichen Nachnamen, Doppelname, zwei Vornamen, Umlaut, Akzent, «ć»,
//! Namenszusatz, Nachname aus zwei Buchstaben und Max Lang. Export in allen
//! Formaten; danach meldet die Schlusskontrolle nichts.

mod common;
use common::*;
use nema_core::{runs, Person, VaultStore};

const PERSONS: &[(&str, &str)] = &[
    ("Nina", "Muster"),
    ("Nina", "Beispiel"),
    ("Tom", "Keller"),
    ("Lea", "Keller"),
    ("Sara", "Graf-Lüthi"),
    ("Jan Peter", "Frei"),
    ("Jürg", "Müller"),
    ("Zoé", "Ferrand"),
    ("Ivana", "Petrović"),
    ("Moritz", "von Arx"),
    ("Kim", "Vu"),
    ("Max", "Lang"),
];

/// Text mit allen Namen in verschiedenen Formen (gross geschrieben: klein
/// geschriebene häufige Wörter gehören ins Review, siehe C2).
fn text() -> String {
    "Abgaben: Nina Muster, Nina Beispiel, Nina, Muster, Beispiel. Tom Keller und Lea Keller; Keller, Tom; Lea. \
     Sara Graf-Lüthi (Graf, Lüthi), Jan Peter Frei: Jan, Peter, Frei. Jürg Müller alias Mueller. \
     Zoé Ferrand, Zoe. Ivana Petrović, Petrovic. Moritz von Arx, Arx. Kim Vu, Vu. Max Lang, Lang, Max."
        .to_string()
}

/// Nur ASCII (die PDF-Testdatei hat eine einfache Schrift ohne «ć»).
fn ascii_text() -> String {
    "Abgaben: Nina Muster, Nina, Tom Keller, Keller, Sara Graf, Jan Peter Frei, Juerg Mueller, Zoe Ferrand, Ivana Petrovic, Moritz von Arx, Kim Vu, Max Lang".to_string()
}

#[test]
fn whole_class_all_formats_nothing_left() {
    let d = TmpDir::new("klasse");
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut vault = store.create_project("Test").unwrap();
    for (f, l) in PERSONS {
        let mut p = Person::new(*f, *l);
        if *l == "Muster" {
            p.emails = vec!["nina.muster@schule.ch".into(), "nmuster@privat.ch".into()];
        }
        vault.persons.push(p);
    }
    store.save_project(&vault).unwrap();

    let work = d.join("Abgaben");
    std::fs::create_dir_all(&work).unwrap();
    let t = text();
    let x = |s: &str| s.replace('&', "&amp;");
    let mut files = Vec::new();

    let docx = work.join("Muster_Nina.docx");
    let header = r#"<w:hdr xmlns:w="x"><w:p><w:r><w:t>Nina Muster</w:t><w:tab/><w:t>Modul 319</w:t></w:r></w:p></w:hdr>"#;
    let comments = br#"<w:comments xmlns:w="x"><w:comment w:id="0" w:author="Tom Keller" w:initials="TK"><w:p><w:r><w:t>Gut, Lea Keller</w:t></w:r></w:p></w:comment></w:comments>"#;
    let inner = zip_bytes(&[("[Content_Types].xml", b"<Types/>"), ("xl/sharedStrings.xml", b"<sst><si><t>Jan Peter Frei</t></si></sst>")]);
    docx_with(
        &docx,
        &format!(r#"<w:p><w:r><w:t>{}</w:t></w:r></w:p><w:p><w:r><w:pict><v:textbox><w:txbxContent><w:p><w:r><w:t>Feld</w:t></w:r></w:p></w:txbxContent></v:textbox></w:pict></w:r><w:r><w:t>Zoé Ferrand</w:t></w:r></w:p><w:p><w:ins w:author="Max Lang"><w:r><w:t>Ivana Petrović</w:t></w:r></w:ins></w:p>"#, x(&t)),
        &[("word/header1.xml", header.as_bytes()), ("word/comments.xml", comments), ("word/embeddings/Tabelle.xlsx", &inner)],
    );
    files.push(docx);

    let xlsx = work.join("Noten.xlsx");
    let mut ss = String::from("<sst>");
    let mut rows = String::new();
    for (i, (f, l)) in PERSONS.iter().enumerate() {
        ss.push_str(&format!("<si><t>{f}</t></si><si><t>{l}</t></si>"));
        let r = i + 1;
        rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>{}</v></c><c r="B{r}" t="s"><v>{}</v></c><c r="C{r}"><v>5</v></c></row>"#, 2 * i, 2 * i + 1));
    }
    ss.push_str("</sst>");
    make_zip(
        &xlsx,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/workbook.xml", br#"<workbook><sheets><sheet name="Nina Muster" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/sharedStrings.xml", ss.as_bytes()),
            ("xl/worksheets/sheet1.xml", format!("<worksheet><sheetData>{rows}</sheetData></worksheet>").as_bytes()),
        ],
    );
    files.push(xlsx);

    let pptx = work.join("Vortrag Tom Keller.pptx");
    let slide = format!(r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#, x(&t));
    make_zip(&pptx, &[("[Content_Types].xml", b"<Types/>"), ("ppt/slides/slide1.xml", slide.as_bytes())]);
    files.push(pptx);

    let odt = work.join("Bericht.odt");
    let content = format!(r#"<office:document-content><office:body><office:text><text:p>{}</text:p></office:text></office:body></office:document-content>"#, x(&t));
    make_zip(&odt, &[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", content.as_bytes())]);
    files.push(odt);

    if pdfium_or_skip() {
        let pdf = work.join("Kim_Vu.pdf");
        pdf_fixture(&pdf, &ascii_text());
        files.push(pdf);
    }

    let csv = work.join("Liste.csv");
    let mut c = String::from("Vorname;Nachname;E-Mail\n");
    for (f, l) in PERSONS {
        c.push_str(&format!("{f};{l};\n"));
    }
    c.push_str("Nina;Muster;nina.muster@schule.ch\n");
    std::fs::write(&csv, c).unwrap();
    files.push(csv);

    let md = work.join("Notizen.md");
    std::fs::write(&md, format!("# Notizen\n\n{t}\n\nKontakt: nmuster@privat.ch\n")).unwrap();
    files.push(md);

    let py = work.join("jan_peter_frei.py");
    std::fs::write(&py, format!("# {t}\nnina_punkte = 5\nkeller_tom = 'Tom Keller'\n")).unwrap();
    files.push(py);

    let zip = work.join("Abgabe Ivana Petrović.zip");
    let inner_docx = d.join("inner.docx");
    docx_with(&inner_docx, "<w:p><w:r><w:t>Moritz von Arx</w:t></w:r></w:p>", &[]);
    make_zip(
        &zip,
        &[
            ("Ivana_Petrovic/Notiz.txt", t.as_bytes()),
            ("Ivana_Petrovic/Max Lang.docx", &std::fs::read(&inner_docx).unwrap()),
        ],
    );
    files.push(zip);

    // Gegenprobe: in den Originalen findet die Kontrolle jeden Namen
    let saved = store.load_project(vault.id).unwrap();
    let needles = nema_core::audit::Needles::from_vault(&saved);
    let originals = nema_core::audit::check_folder(&work, &needles).unwrap();
    for (f, l) in PERSONS {
        for name in [f, l] {
            let key = name.split([' ', '-']).next_back().unwrap();
            assert!(originals.iter().any(|x| x.what.contains(key)), "{name} in den Originalen nicht gefunden");
        }
    }
    for f in &files {
        let rel = f.strip_prefix(&work).unwrap();
        assert!(originals.iter().any(|x| x.file.starts_with(rel)), "{rel:?} ohne Fund");
    }

    let export = runs::export_anonymized(&store, vault.id, "Lauf", &files, &d.join("out")).unwrap();
    for e in &export.record.entries {
        assert!(e.error.is_none(), "{}: {:?}", e.source, e.error);
    }
    assert!(export.findings.is_empty(), "Schlusskontrolle: {:#?}", export.findings);
    let names: Vec<String> = std::fs::read_dir(&export.folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), files.len(), "{names:?}");
    let saved = store.load_project(vault.id).unwrap();
    let jan = saved.code_for(saved.persons.iter().find(|p| p.last_name == "Frei").unwrap().id).unwrap().replace('-', "_");
    assert!(names.contains(&format!("{jan}.py")), "mehrteiliger Vorname im Dateinamen: {names:?}");
}
