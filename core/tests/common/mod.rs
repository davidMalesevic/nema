//! Gemeinsame Helfer für die Integrationstests. Nur erfundene Namen, nur
//! temporäre Ordner. Tresore immer mit `VaultStore::init(dir, false, …)`:
//! Integrationstests verwenden den echten Schlüsselbund-Eintrag und dürfen ihn
//! nie anfassen.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Eindeutiger Pfad im Temp-Ordner.
pub fn tmp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("nema-it-{}-{name}", uuid::Uuid::new_v4()))
}

/// Temp-Ordner, der beim Verlassen gelöscht wird.
pub struct TmpDir(pub PathBuf);

impl TmpDir {
    pub fn new(name: &str) -> Self {
        let p = tmp(name);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    pub fn join(&self, s: &str) -> PathBuf {
        self.0.join(s)
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn make_zip(path: &Path, parts: &[(&str, &[u8])]) {
    let mut w = ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, content) in parts {
        let method = if *name == "mimetype" { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        w.start_file(*name, SimpleFileOptions::default().compression_method(method)).unwrap();
        w.write_all(content).unwrap();
    }
    w.finish().unwrap();
}

pub fn zip_bytes(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let p = tmp("z.zip");
    make_zip(&p, parts);
    let b = std::fs::read(&p).unwrap();
    let _ = std::fs::remove_file(&p);
    b
}

pub fn read_part(path: &Path, part: &str) -> Option<Vec<u8>> {
    let mut a = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut e = a.by_name(part).ok()?;
    let mut s = Vec::new();
    e.read_to_end(&mut s).unwrap();
    Some(s)
}

pub fn read_part_str(path: &Path, part: &str) -> Option<String> {
    read_part(path, part).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Alle Teile eines ZIP als (Name, Inhalt).
pub fn all_parts(path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut a = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut out = Vec::new();
    for i in 0..a.len() {
        let mut e = a.by_index(i).unwrap();
        let mut b = Vec::new();
        e.read_to_end(&mut b).unwrap();
        out.push((e.name().to_string(), b));
    }
    out
}

/// Word-Dokument mit document.xml und weiteren Teilen.
pub fn docx_with(path: &Path, body: &str, extra: &[(&str, &[u8])]) {
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    let mut parts: Vec<(&str, &[u8])> = vec![("[Content_Types].xml", b"<Types/>"), ("word/document.xml", doc.as_bytes())];
    parts.extend_from_slice(extra);
    make_zip(path, &parts);
}

/// Mapping wie aus einem Projekt mit einer Person «Nina Muster», unabhängig von
/// der Code-Vergabe.
pub fn nina_mapping() -> Vec<(String, String)> {
    [
        ("Nina Muster", "LE-BBB"),
        ("Muster, Nina", "LE-BBB-NNVN"),
        ("Nina", "LE-BBB-VN"),
        ("Muster", "LE-BBB-NN"),
        ("Beispiel-Muster", "LE-CCC-NN"),
        ("nina.muster@schule.ch", "le-bbb-em@anonym.invalid"),
        ("nina.muster", "LE-BBB-EM"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

pub fn contains_ci(hay: &[u8], needle: &str) -> bool {
    let h = String::from_utf8_lossy(hay).to_lowercase();
    h.contains(&needle.to_lowercase())
}

/// Ist PDFium verfügbar? Mit `NEMA_REQUIRE_PDFIUM=1` ist ein Fehlen ein Fehler,
/// sonst wird der Test laut übersprungen.
pub fn pdfium_or_skip() -> bool {
    if nema_core::pdf::pdfium_instance().is_ok() {
        return true;
    }
    if std::env::var("NEMA_REQUIRE_PDFIUM").is_ok_and(|v| v == "1") {
        panic!("PDFium fehlt, aber NEMA_REQUIRE_PDFIUM=1");
    }
    eprintln!("SKIP: kein libpdfium (NEMA_PDFIUM_LIB nicht gesetzt)");
    false
}

/// Minimales JPEG: SOI, APP1 (EXIF mit Artist und Ausrichtung), etwas Bilddaten, EOI.
pub fn jpeg_with_exif(artist: &str, orientation: u16) -> Vec<u8> {
    // TIFF (little endian) mit zwei Einträgen: Orientation (0x0112), Artist (0x013B)
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II*\0");
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    // Orientation SHORT
    tiff.extend_from_slice(&0x0112u16.to_le_bytes());
    tiff.extend_from_slice(&3u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&[0, 0]);
    // Artist ASCII, Daten nach dem IFD
    let artist_bytes = [artist.as_bytes(), b"\0"].concat();
    let data_off = 8 + 2 + 2 * 12 + 4;
    tiff.extend_from_slice(&0x013Bu16.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&(artist_bytes.len() as u32).to_le_bytes());
    tiff.extend_from_slice(&(data_off as u32).to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(&artist_bytes);
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&tiff);
    let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
    out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(&app1);
    // Kommentar-Segment mit Namen
    let com = format!("Foto: {artist}");
    out.extend_from_slice(&[0xFF, 0xFE]);
    out.extend_from_slice(&((com.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(com.as_bytes());
    // SOS + Daten + EOI
    out.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0x11, 0x22, 0x33, 0xFF, 0xD9]);
    out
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
