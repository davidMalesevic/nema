//! Befund A16: Metadaten bleiben stehen, wenn der Name nicht auf der
//! Klassenliste steht (z.B. das Windows-Konto einer Familie). Der Benutzer
//! «Familie Huber» / «fhuber» steht absichtlich nicht im Mapping.

mod common;
use common::*;
use nema_core::formats::process_file;

fn clean(bytes: &[u8]) -> bool {
    !contains_ci(bytes, "Huber")
}

fn part(out: &std::path::Path, name: &str) -> String {
    read_part_str(out, name).unwrap_or_default()
}

const CORE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/"><dc:creator>Familie Huber</dc:creator><cp:category>Huber privat</cp:category><cp:contentStatus>Entwurf Huber</cp:contentStatus><dc:identifier>fhuber-1</dc:identifier><cp:revision>17</cp:revision><dcterms:created>2026-03-01T10:00:00Z</dcterms:created><dcterms:modified>2026-03-02T11:00:00Z</dcterms:modified></cp:coreProperties>"#;
const APP: &[u8] = br#"<?xml version="1.0"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Template>C:\Users\fhuber\AppData\Roaming\Microsoft\Templates\Normal.dotm</Template><TotalTime>123</TotalTime><HyperlinkBase>file:///C:/Users/fhuber/</HyperlinkBase><Application>Microsoft Office Word</Application><Company>Huber AG</Company></Properties>"#;

/// Alle OOXML-Formate: core.xml und app.xml enthalten danach nur Erlaubtes.
#[test]
fn a16_ooxml_core_and_app_properties() {
    let d = TmpDir::new("a16-props");
    for (ext, main) in [("docx", "word/document.xml"), ("xlsx", "xl/workbook.xml"), ("pptx", "ppt/presentation.xml")] {
        let inp = d.join(&format!("in.{ext}"));
        make_zip(&inp, &[("[Content_Types].xml", b"<Types/>"), (main, b"<x/>"), ("docProps/core.xml", CORE), ("docProps/app.xml", APP)]);
        let out = d.join(&format!("out.{ext}"));
        process_file(&inp, &out, &nina_mapping()).unwrap();
        let core = part(&out, "docProps/core.xml");
        let app = part(&out, "docProps/app.xml");
        assert!(clean(core.as_bytes()) && clean(app.as_bytes()), "{ext}: {core} {app}");
        for gone in ["2026-03", "revision", "identifier"] {
            assert!(!core.contains(gone), "{ext}: {gone} in {core}");
        }
        for gone in ["Template", "TotalTime", "HyperlinkBase"] {
            assert!(!app.contains(gone), "{ext}: {gone} in {app}");
        }
    }
}

/// Word: Initialen, people.xml, docVars, Pfad zur Vorlage.
#[test]
fn a16_word_initials_people_docvars_template() {
    let d = TmpDir::new("a16-word");
    let comments = br#"<w:comments xmlns:w="x"><w:comment w:id="0" w:author="Familie Huber" w:date="2026-03-01T10:00:00Z" w:initials="FH"><w:p><w:r><w:t>Bitte nochmals</w:t></w:r></w:p></w:comment></w:comments>"#;
    let people = br#"<w15:people xmlns:w15="x"><w15:person w15:author="Familie Huber"><w15:presenceInfo w15:providerId="Windows Live" w15:userId="fhuber"/></w15:person></w15:people>"#;
    let settings = br#"<w:settings xmlns:w="x" xmlns:r="r"><w:attachedTemplate r:id="rId1"/><w:docVars><w:docVar w:name="Ersteller" w:val="Familie Huber"/></w:docVars><w:defaultTabStop w:val="708"/></w:settings>"#;
    let rels = br#"<Relationships xmlns="x"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/attachedTemplate" Target="file:///C:\Users\fhuber\AppData\Roaming\Microsoft\Templates\Normal.dotm" TargetMode="External"/></Relationships>"#;
    let inp = d.join("in.docx");
    docx_with(
        &inp,
        "<w:p><w:r><w:t>Text</w:t></w:r></w:p>",
        &[("word/comments.xml", comments), ("word/people.xml", people), ("word/settings.xml", settings), ("word/_rels/settings.xml.rels", rels)],
    );
    let out = d.join("out.docx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let c = part(&out, "word/comments.xml");
    assert!(clean(c.as_bytes()) && !c.contains("\"FH\"") && !c.contains("2026-03"), "{c}");
    assert!(c.contains("Bitte nochmals"), "{c}");
    let p = part(&out, "word/people.xml");
    assert!(clean(p.as_bytes()), "{p}");
    let s = part(&out, "word/settings.xml");
    assert!(clean(s.as_bytes()) && !s.contains("docVar") && s.contains("defaultTabStop"), "{s}");
    let r = part(&out, "word/_rels/settings.xml.rels");
    assert!(clean(r.as_bytes()), "{r}");
}

/// Excel: Autoren klassischer Kommentare, persons, fileSharing userName.
#[test]
fn a16_excel_comment_authors_persons_filesharing() {
    let d = TmpDir::new("a16-xlsx");
    let wb = br#"<workbook xmlns="x"><fileSharing userName="Familie Huber" readOnlyRecommended="1"/><sheets><sheet name="Tabelle1" sheetId="1"/></sheets></workbook>"#;
    let comments = br#"<comments xmlns="x"><authors><author>Familie Huber</author></authors><commentList><comment ref="A1" authorId="0"><text><r><t>gut</t></r></text></comment></commentList></comments>"#;
    let persons = br#"<personList xmlns="x"><person displayName="Familie Huber" id="{P1}" userId="fhuber" providerId="Windows Live"/></personList>"#;
    let inp = d.join("in.xlsx");
    make_zip(&inp, &[("[Content_Types].xml", b"<Types/>"), ("xl/workbook.xml", wb), ("xl/comments1.xml", comments), ("xl/persons/person.xml", persons)]);
    let out = d.join("out.xlsx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    for p in ["xl/workbook.xml", "xl/comments1.xml", "xl/persons/person.xml"] {
        let x = part(&out, p);
        assert!(clean(x.as_bytes()), "{p}: {x}");
    }
    assert!(part(&out, "xl/workbook.xml").contains("readOnlyRecommended"));
    assert!(part(&out, "xl/persons/person.xml").contains(r#"id="{P1}""#), "Verweis bleibt");
}

/// PowerPoint: Kommentarautoren.
#[test]
fn a16_pptx_comment_authors() {
    let d = TmpDir::new("a16-pptx");
    let authors = br#"<p:cmAuthorLst xmlns:p="x"><p:cmAuthor id="0" name="Familie Huber" initials="FH" lastIdx="1" clrIdx="0"/></p:cmAuthorLst>"#;
    let inp = d.join("in.pptx");
    make_zip(&inp, &[("[Content_Types].xml", b"<Types/>"), ("ppt/commentAuthors.xml", authors)]);
    let out = d.join("out.pptx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let a = part(&out, "ppt/commentAuthors.xml");
    assert!(clean(a.as_bytes()) && !a.contains("\"FH\"") && a.contains(r#"id="0""#), "{a}");
}

/// OpenDocument: Kommentarautor, Vorlage, Zeiten.
#[test]
fn a16_odf_annotation_template_times() {
    let d = TmpDir::new("a16-odf");
    let content = br#"<office:document-content xmlns:office="o" xmlns:dc="d" xmlns:text="t"><office:body><office:text><text:p>Antwort<office:annotation><dc:creator>Familie Huber</dc:creator><dc:date>2026-03-01T10:00:00</dc:date><text:p>Notiz</text:p></office:annotation></text:p></office:text></office:body></office:document-content>"#;
    let meta = br#"<office:document-meta xmlns:office="o" xmlns:meta="m" xmlns:xlink="l" office:version="1.3"><office:meta><meta:generator>LibreOffice</meta:generator><meta:template xlink:href="file:///home/fhuber/Vorlagen/Pruefung.ott" xlink:title="Huber"/><meta:creation-date>2026-03-01T10:00:00</meta:creation-date><meta:editing-duration>PT2H</meta:editing-duration></office:meta></office:document-meta>"#;
    let inp = d.join("in.odt");
    make_zip(&inp, &[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", content), ("meta.xml", meta)]);
    let out = d.join("out.odt");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let c = part(&out, "content.xml");
    assert!(clean(c.as_bytes()) && c.contains("Notiz") && c.contains("Antwort") && !c.contains("2026-03"), "{c}");
    let m = part(&out, "meta.xml");
    assert!(clean(m.as_bytes()) && !m.contains("template") && !m.contains("creation-date") && !m.contains("editing-duration"), "{m}");
}

/// PDF: /Metadata an einer Seite.
#[test]
fn a16_pdf_page_metadata() {
    if !pdfium_or_skip() {
        return;
    }
    use lopdf::{dictionary, Document, Object, Stream};
    let d = TmpDir::new("a16-pdf");
    let inp = d.join("in.pdf");
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let xmp = doc.add_object(Stream::new(dictionary! {"Type" => "Metadata", "Subtype" => "XML"}, b"<x:xmpmeta><dc:creator>Familie Huber</dc:creator></x:xmpmeta>".to_vec()));
    let content = doc.add_object(Stream::new(dictionary! {}, b"BT ET".to_vec()));
    let page = doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages_id, "Contents" => content, "Metadata" => xmp, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()]});
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1}));
    let cat = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", cat);
    doc.save(&inp).unwrap();
    let out = d.join("out.pdf");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let raw = lopdf::Document::load(&out).unwrap();
    for obj in raw.objects.values() {
        if let Object::Stream(s) = obj {
            assert!(clean(&s.decompressed_content().unwrap_or_else(|_| s.content.clone())));
        }
    }
}

/// Kommentare von zwei Personen: Texte bleiben, Autoren neutral und
/// unterscheidbar, Verweise gültig.
#[test]
fn a16_two_comment_authors_stay_distinguishable() {
    let d = TmpDir::new("a16-two");
    // Word
    let comments = br#"<w:comments xmlns:w="x"><w:comment w:id="0" w:author="Familie Huber" w:initials="FH"><w:p><w:r><w:t>Erster Kommentar</w:t></w:r></w:p></w:comment><w:comment w:id="1" w:author="Lehrer Keller" w:initials="LK"><w:p><w:r><w:t>Zweiter Kommentar</w:t></w:r></w:p></w:comment><w:comment w:id="2" w:author="Familie Huber" w:initials="FH"><w:p><w:r><w:t>Dritter Kommentar</w:t></w:r></w:p></w:comment></w:comments>"#;
    let people = br#"<w15:people xmlns:w15="x"><w15:person w15:author="Familie Huber"/><w15:person w15:author="Lehrer Keller"/></w15:people>"#;
    let body = r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:t>Antwort</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#;
    let inp = d.join("in.docx");
    docx_with(&inp, body, &[("word/comments.xml", comments), ("word/people.xml", people)]);
    let out = d.join("out.docx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let c = part(&out, "word/comments.xml");
    for t in ["Erster Kommentar", "Zweiter Kommentar", "Dritter Kommentar"] {
        assert!(c.contains(t), "{t}: {c}");
    }
    assert!(!c.contains("Huber") && !c.contains("Keller"), "{c}");
    let authors: Vec<&str> = c.split("w:author=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(authors.len(), 3);
    assert_eq!(authors[0], authors[2], "gleiche Person, gleicher Autor");
    assert_ne!(authors[0], authors[1], "verschiedene Personen unterscheidbar");
    let p = part(&out, "word/people.xml");
    for a in &authors {
        assert!(p.contains(&format!("w15:author=\"{a}\"")), "people.xml passt zu den Kommentaren: {p}");
    }
    assert!(part(&out, "word/document.xml").contains(r#"w:commentReference w:id="0""#));

    // Excel (moderne Kommentare): personId bleibt gültig
    let persons = br#"<personList xmlns="x"><person displayName="Familie Huber" id="{P1}" userId="fhuber" providerId="AD"/><person displayName="Lehrer Keller" id="{P2}" userId="lkeller" providerId="AD"/></personList>"#;
    let threaded = br#"<ThreadedComments xmlns="x"><threadedComment ref="A1" dT="2026-03-01T10:00:00.00" personId="{P1}" id="{C1}"><text>Erster Kommentar</text></threadedComment><threadedComment ref="A1" dT="2026-03-01T11:00:00.00" personId="{P2}" id="{C2}" parentId="{C1}"><text>Zweiter Kommentar</text></threadedComment></ThreadedComments>"#;
    let inp = d.join("in.xlsx");
    make_zip(&inp, &[("[Content_Types].xml", b"<Types/>"), ("xl/persons/person.xml", persons), ("xl/threadedComments/threadedComment1.xml", threaded)]);
    let out = d.join("out.xlsx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let p = part(&out, "xl/persons/person.xml");
    assert!(!p.contains("Huber") && !p.contains("Keller") && !p.contains("fhuber"), "{p}");
    assert!(p.contains("{P1}") && p.contains("{P2}"), "{p}");
    let names: Vec<&str> = p.split("displayName=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1]);
    let t = part(&out, "xl/threadedComments/threadedComment1.xml");
    assert!(t.contains("Erster Kommentar") && t.contains("Zweiter Kommentar") && t.contains(r#"personId="{P2}""#) && !t.contains("2026-03"), "{t}");

    // PowerPoint: authorId bleibt gültig
    let authors = br#"<p:cmAuthorLst xmlns:p="x"><p:cmAuthor id="0" name="Familie Huber" initials="FH" lastIdx="1" clrIdx="0"/><p:cmAuthor id="1" name="Lehrer Keller" initials="LK" lastIdx="1" clrIdx="1"/></p:cmAuthorLst>"#;
    let cm = br#"<p:cmLst xmlns:p="x"><p:cm authorId="0" dt="2026-03-01T10:00:00.000" idx="1"><p:pos x="10" y="10"/><p:text>Erster Kommentar</p:text></p:cm><p:cm authorId="1" dt="2026-03-01T11:00:00.000" idx="1"><p:pos x="10" y="10"/><p:text>Zweiter Kommentar</p:text></p:cm></p:cmLst>"#;
    let inp = d.join("in.pptx");
    make_zip(&inp, &[("[Content_Types].xml", b"<Types/>"), ("ppt/commentAuthors.xml", authors), ("ppt/comments/comment1.xml", cm)]);
    let out = d.join("out.pptx");
    process_file(&inp, &out, &nina_mapping()).unwrap();
    let a = part(&out, "ppt/commentAuthors.xml");
    let names: Vec<&str> = a.split(" name=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(names.len(), 2);
    assert_ne!(names[0], names[1]);
    assert!(!a.contains("Huber") && !a.contains("Keller") && a.contains(r#"id="1""#), "{a}");
    let c = part(&out, "ppt/comments/comment1.xml");
    assert!(c.contains("Erster Kommentar") && c.contains("Zweiter Kommentar") && c.contains(r#"authorId="1""#) && !c.contains("2026-03"), "{c}");
}
