//! Befunde aus Phase 1: Lücken in den Formaten (A7, A10–A14, C5, C7).
//! Jeder Test hält fest, was in 0.1.6 schiefging.

mod common;
use common::*;
use nema_core::formats::process_file;

fn no_name(bytes: &[u8]) -> bool {
    !contains_ci(bytes, "Nina") && !contains_ci(bytes, "Muster")
}

/// A10: Tabulator, Zeilenumbruch und geschützter Bindestrich in Word sind Wortgrenzen.
#[test]
fn a10_word_tab_break_and_nobreak_hyphen() {
    let d = TmpDir::new("a10");
    let header = br#"<w:hdr xmlns:w="x"><w:p><w:r><w:t>Nina Muster</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>Modul 319</w:t></w:r></w:p></w:hdr>"#;
    let body = r#"<w:p><w:r><w:t>Vorname</w:t><w:tab/><w:t>Nina</w:t></w:r></w:p><w:p><w:r><w:t>Zeile</w:t><w:br/><w:t>Muster</w:t></w:r></w:p><w:p><w:r><w:t>Frau Beispiel</w:t><w:noBreakHyphen/><w:t>Muster schreibt</w:t></w:r></w:p>"#;
    let inp = d.join("in.docx");
    docx_with(&inp, body, &[("word/header1.xml", header)]);
    let out = d.join("out.docx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let h = read_part(&out, "word/header1.xml").unwrap();
    assert!(no_name(&h), "Kopfzeile: {}", String::from_utf8_lossy(&h));
    assert!(contains_ci(&h, "Modul 319"));
    let doc = read_part(&out, "word/document.xml").unwrap();
    assert!(no_name(&doc), "Text: {}", String::from_utf8_lossy(&doc));
    assert!(contains_ci(&doc, "LE-CCC-NN"), "geschützter Bindestrich: {}", String::from_utf8_lossy(&doc));
    assert!(contains_ci(&doc, "Vorname") && contains_ci(&doc, "Zeile"));
}

/// A11: Text nach einem Textfeld im selben Absatz wird durchsucht.
#[test]
fn a11_text_after_textbox() {
    let d = TmpDir::new("a11");
    let body = r#"<w:p><w:r><w:t>Vor dem Feld</w:t></w:r><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:t>Im Feld</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r><w:r><w:t>Abgabe von Nina Muster</w:t></w:r></w:p>"#;
    let inp = d.join("in.docx");
    docx_with(&inp, body, &[]);
    let out = d.join("out.docx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let doc = read_part(&out, "word/document.xml").unwrap();
    assert!(no_name(&doc), "{}", String::from_utf8_lossy(&doc));
    assert!(contains_ci(&doc, "Im Feld") && contains_ci(&doc, "Abgabe von LE-BBB"));
}

/// A12: people.xml, Diagramme, SmartArt, customXml, cp:category, eingebettete Excel-Datei.
#[test]
fn a12_word_other_parts_and_embedded() {
    let d = TmpDir::new("a12");
    let inner = zip_bytes(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/sharedStrings.xml", br#"<sst><si><t>Nina Muster</t></si></sst>"#),
    ]);
    let people = br#"<w15:people xmlns:w15="x"><w15:person w15:author="Nina Muster"><w15:presenceInfo w15:providerId="AD" w15:userId="S::nina.muster@schule.ch::1234"/></w15:person></w15:people>"#;
    let chart = br#"<c:chartSpace xmlns:c="x" xmlns:a="y"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Punkte Nina Muster</a:t></a:r></a:p></c:rich></c:tx></c:title><c:ser><c:cat><c:strRef><c:strCache><c:pt idx="0"><c:v>Nina Muster</c:v></c:pt></c:strCache></c:strRef></c:cat></c:ser></c:chart></c:chartSpace>"#;
    let smart = br#"<dgm:dataModel xmlns:dgm="x" xmlns:a="y"><dgm:ptLst><dgm:pt><dgm:t><a:p><a:r><a:t>Nina</a:t></a:r><a:r><a:t> Muster</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst></dgm:dataModel>"#;
    let custom = br#"<Pruefung><Schueler>Nina Muster</Schueler></Pruefung>"#;
    let core = br#"<cp:coreProperties xmlns:cp="x" xmlns:dc="y"><cp:category>Nina Muster</cp:category></cp:coreProperties>"#;
    let comments = br#"<w:comments xmlns:w="x"><w:comment w:id="0" w:author="Lehrer" w:initials="NM"><w:p><w:r><w:t>ok</w:t></w:r></w:p></w:comment></w:comments>"#;
    let inp = d.join("in.docx");
    docx_with(
        &inp,
        "<w:p><w:r><w:t>Text</w:t></w:r></w:p>",
        &[
            ("word/people.xml", people),
            ("word/charts/chart1.xml", chart),
            ("word/diagrams/data1.xml", smart),
            ("customXml/item1.xml", custom),
            ("docProps/core.xml", core),
            ("word/comments.xml", comments),
            ("word/embeddings/Microsoft_Excel_Worksheet.xlsx", &inner),
        ],
    );
    let out = d.join("out.docx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    for part in ["word/people.xml", "word/charts/chart1.xml", "word/diagrams/data1.xml", "customXml/item1.xml", "docProps/core.xml"] {
        let b = read_part(&out, part).unwrap_or_default();
        assert!(no_name(&b), "{part}: {}", String::from_utf8_lossy(&b));
    }
    let c = read_part_str(&out, "word/comments.xml").unwrap();
    assert!(!c.contains("NM"), "Initialen: {c}");
    let emb = read_part(&out, "word/embeddings/Microsoft_Excel_Worksheet.xlsx").unwrap();
    let p = d.join("emb.xlsx");
    std::fs::write(&p, emb).unwrap();
    let ss = read_part(&p, "xl/sharedStrings.xml").unwrap();
    assert!(no_name(&ss), "eingebettet: {}", String::from_utf8_lossy(&ss));
}

/// A7: Bilder werden mit EXIF-Autor übernommen und nicht gemeldet.
#[test]
fn a7_image_metadata_and_warning() {
    let d = TmpDir::new("a7");
    let jpeg = jpeg_with_exif("Nina Muster", 6);
    let inp = d.join("in.docx");
    docx_with(&inp, "<w:p><w:r><w:t>Foto</w:t></w:r></w:p>", &[("word/media/image1.jpeg", &jpeg)]);
    let out = d.join("out.docx");
    let stats = process_file(&inp, &out, &nina_mapping()).unwrap();
    let img = read_part(&out, "word/media/image1.jpeg").unwrap();
    assert!(no_name(&img), "EXIF/Kommentar mit Namen übernommen");
    let w = stats.warnings.join(" ");
    assert!(w.contains("1 eingebettetes Bild") && w.contains("selbst prüfen"), "Warnungen: {w}");
}

/// A14: absPath und persons in Excel.
#[test]
fn a14_xlsx_abspath_and_persons() {
    let d = TmpDir::new("a14");
    let wb = br#"<workbook xmlns:mc="m" xmlns:x15ac="x"><mc:AlternateContent><mc:Choice Requires="x15"><x15ac:absPath url="C:\Users\nmuster\Documents\M319\" xmlns:x15ac="x"/></mc:Choice></mc:AlternateContent><sheets><sheet name="Tabelle1" sheetId="1"/></sheets></workbook>"#;
    let persons = br#"<personList xmlns="x"><person displayName="N. Muster" id="{1}" userId="nmuster@schule.ch" providerId="AD"/></personList>"#;
    let inp = d.join("in.xlsx");
    make_zip(&inp, &[("[Content_Types].xml", b"<Types/>"), ("xl/workbook.xml", wb), ("xl/persons/person.xml", persons)]);
    let out = d.join("out.xlsx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let wb = read_part_str(&out, "xl/workbook.xml").unwrap();
    assert!(!wb.contains("nmuster") && !wb.contains("absPath"), "{wb}");
    let p = read_part_str(&out, "xl/persons/person.xml").unwrap();
    assert!(!p.contains("Muster") && !p.contains("nmuster"), "{p}");
}

/// C5: Eine gelöschte Absatzmarke (selbstschliessendes w:del) löscht keine Antworten.
#[test]
fn c5_tracked_changes_keep_answers() {
    let d = TmpDir::new("c5");
    let body = r#"<w:p><w:pPr><w:rPr><w:del w:id="1" w:author="Lehrer" w:date="2026-01-01T00:00:00Z"/></w:rPr></w:pPr><w:r><w:t>Antwort eins</w:t></w:r></w:p><w:p><w:r><w:t>Antwort zwei</w:t></w:r></w:p><w:p><w:del w:id="2" w:author="Lehrer"><w:r><w:delText>gestrichen</w:delText></w:r></w:del><w:r><w:t>Antwort drei</w:t></w:r></w:p>"#;
    let inp = d.join("in.docx");
    docx_with(&inp, body, &[]);
    let out = d.join("out.docx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let doc = read_part_str(&out, "word/document.xml").unwrap();
    for a in ["Antwort eins", "Antwort zwei", "Antwort drei"] {
        assert!(doc.contains(a), "{a} fehlt: {doc}");
    }
    assert!(!doc.contains("gestrichen"), "{doc}");
}

/// A13: PDF-Lesezeichen, Kommentare, Links, Formularfelder und Anhänge.
#[test]
fn a13_pdf_bookmarks_annotations_forms_attachments() {
    if !pdfium_or_skip() {
        return;
    }
    let d = TmpDir::new("a13");
    let inp = d.join("in.pdf");
    pdf_fixture(&inp, "Hallo Welt");
    let out = d.join("out.pdf");
    let stats = process_file(&inp, &out, &nina_mapping()).unwrap();
    let doc = lopdf::Document::load(&out).unwrap();
    for (id, obj) in &doc.objects {
        let mut texts = Vec::new();
        collect_strings(obj, &mut texts);
        if let lopdf::Object::Stream(s) = obj {
            texts.push(s.decompressed_content().unwrap_or_else(|_| s.content.clone()));
        }
        for t in texts {
            assert!(no_name(&decode_pdf_string(&t)), "Objekt {id:?}: {}", String::from_utf8_lossy(&t));
        }
    }
    let w = stats.warnings.join(" ");
    assert!(w.contains("Anhang"), "Anhang gemeldet: {w}");
}

fn decode_pdf_string(b: &[u8]) -> Vec<u8> {
    if b.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = b[2..].chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units).into_bytes()
    } else {
        b.to_vec()
    }
}

fn collect_strings(obj: &lopdf::Object, out: &mut Vec<Vec<u8>>) {
    match obj {
        lopdf::Object::String(s, _) => out.push(s.clone()),
        lopdf::Object::Array(a) => a.iter().for_each(|o| collect_strings(o, out)),
        lopdf::Object::Dictionary(d) => d.iter().for_each(|(_, o)| collect_strings(o, out)),
        lopdf::Object::Stream(s) => s.dict.iter().for_each(|(_, o)| collect_strings(o, out)),
        _ => {}
    }
}

/// PDF mit Seitentext `page_text` und Namen in Lesezeichen, Kommentar (samt
/// Darstellung), Link, Formularfeld und Anhang.
pub fn pdf_fixture(path: &std::path::Path, page_text: &str) {
    use lopdf::{dictionary, Document, Object, Stream};
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"});
    let resources = dictionary! {"Font" => dictionary! {"F1" => font_id}};
    let content = format!("BT /F1 12 Tf 50 700 Td ({page_text}) Tj ET");
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    let rect = |y: i64| -> Vec<Object> { vec![50.into(), y.into(), 250.into(), (y + 20).into()] };
    let bbox: Vec<Object> = vec![0.into(), 0.into(), 200.into(), 20.into()];
    let ap = doc.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => bbox.clone(), "Resources" => resources.clone()},
        b"BT /F1 10 Tf 2 5 Td (Nina Muster) Tj ET".to_vec(),
    ));
    let note = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "FreeText", "Rect" => rect(600),
        "Contents" => Object::string_literal("Gut gemacht, Nina Muster"),
        "T" => Object::string_literal("Nina Muster"),
        "DA" => Object::string_literal("/F1 10 Tf 0 g"),
        "AP" => dictionary! {"N" => ap},
    });
    let link = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Link", "Rect" => rect(560),
        "A" => dictionary! {"S" => "URI", "URI" => Object::string_literal("mailto:nina.muster@schule.ch")},
    });
    let ap2 = doc.add_object(Stream::new(
        dictionary! {"Type" => "XObject", "Subtype" => "Form", "BBox" => bbox, "Resources" => resources.clone()},
        b"/Tx BMC BT /F1 10 Tf 2 5 Td (Nina Muster) Tj ET EMC".to_vec(),
    ));
    let field = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "Rect" => rect(520),
        "T" => Object::string_literal("Name"), "V" => Object::string_literal("Nina Muster"),
        "TU" => Object::string_literal("Name eintragen"),
        "DA" => Object::string_literal("/F1 10 Tf 0 g"),
        "AP" => dictionary! {"N" => ap2},
    });
    let ef = doc.add_object(Stream::new(dictionary! {"Type" => "EmbeddedFile"}, b"Notizen zu Nina Muster".to_vec()));
    let filespec = doc.add_object(dictionary! {
        "Type" => "Filespec", "F" => Object::string_literal("Nina_Muster.txt"),
        "UF" => Object::string_literal("Nina_Muster.txt"), "EF" => dictionary! {"F" => ef},
    });
    let attach = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "FileAttachment", "Rect" => rect(480), "FS" => filespec,
        "Contents" => Object::string_literal("Anhang"),
    });
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id, "Resources" => resources,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        "Annots" => vec![note.into(), link.into(), field.into(), attach.into()],
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1}));
    let outlines_id = doc.new_object_id();
    let item = doc.add_object(dictionary! {
        "Title" => Object::string_literal("Antwort von Nina Muster"), "Parent" => outlines_id,
        "Dest" => vec![page_id.into(), "Fit".into()],
    });
    doc.objects.insert(outlines_id, Object::Dictionary(dictionary! {"Type" => "Outlines", "First" => item, "Last" => item, "Count" => 1}));
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => pages_id, "Outlines" => outlines_id,
        "AcroForm" => dictionary! {"Fields" => vec![field.into()], "DA" => Object::string_literal("/F1 10 Tf 0 g")},
        "Names" => dictionary! {"EmbeddedFiles" => dictionary! {"Names" => vec![Object::string_literal("Nina_Muster.txt"), filespec.into()]}},
    });
    doc.trailer.set("Root", catalog);
    doc.save(path).unwrap();
}
