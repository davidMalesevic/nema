//! DOCX-Anonymisierung und De-Anonymisierung.
//!
//! .docx ist ein ZIP aus XML-Teilen. Alle XML-Teile (Text, Kopf- und
//! Fusszeilen, Kommentare, Fussnoten, Diagramme, SmartArt, customXml …) laufen
//! durch dieselbe Zerlegung wie Excel und PowerPoint (`office::xml_groups`):
//! - Ein Absatz (`w:p`) wird über alle Runs hinweg durchsucht. Tabulator,
//!   Zeilenumbruch (`w:tab`, `w:br`, `w:cr`, `w:ptab`) trennen Wörter,
//!   `w:noBreakHyphen` zählt als Bindestrich. Absätze in Textfeldern sind
//!   eigene Absätze, der Text danach gehört wieder zum äusseren.
//! - Feldcodes, Diagramm-Caches und Attribute (Alt-Texte, Listeneinträge)
//!   werden einzeln durchsucht, bei Beziehungen nur externe Ziele (mailto:).
//! - Änderungsverfolgung wird übernommen: Gelöschtes fällt weg, Eingefügtes
//!   bleibt und wird anonymisiert.
//! - Autoren, Initialen und Anmeldedaten (`people.xml`) werden neutralisiert,
//!   Dokumenteigenschaften geleert, eingebettete Office-Dateien rekursiv
//!   verarbeitet.
//! - De-Anonymisierung läuft denselben Code mit umgedrehtem Mapping.

use crate::formats::{FileStats, FormatError, Options};
use crate::office::{self, OfficeKind};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DocxError {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("ZIP: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("UTF-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
    #[error("Regex: {0}")]
    Regex(#[from] regex::Error),
}

/// Verarbeitet ein DOCX mit dem Mapping (suchtext → ersatz) für den Hinweg.
pub fn process_docx(input: &Path, output: &Path, mapping: &[(String, String)]) -> Result<FileStats, FormatError> {
    process_docx_with(input, output, mapping, Options::ANONYMIZE)
}

pub(crate) fn process_docx_with(input: &Path, output: &Path, mapping: &[(String, String)], opts: Options) -> Result<FileStats, FormatError> {
    office::process_office(input, output, OfficeKind::Docx, mapping, opts)
}

/// Scannt ein DOCX nach unscharfen Namen-Treffern (Tippfehler).
pub fn scan_fuzzy_docx(input: &Path, mapping: &[(String, String)]) -> Result<Vec<crate::fuzzy::FuzzyHit>, FormatError> {
    office::scan_fuzzy_office(input, OfficeKind::Docx, mapping)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Open,
    Close,
    Empty,
}

/// Alle Tags eines XML-Texts: (Start, Ende, Name, Art). Kommentare, CDATA und
/// Verarbeitungsanweisungen werden übersprungen, `>` in Attributwerten zählt nicht.
fn tags(xml: &str) -> Vec<(usize, usize, &str, TagKind)> {
    let b = xml.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(rel) = xml[i..].find('<') {
        let s = i + rel;
        let rest = &xml[s..];
        let skip_to = |pat: &str| xml[s..].find(pat).map_or(xml.len(), |e| s + e + pat.len());
        if rest.starts_with("<!--") {
            i = skip_to("-->");
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            i = skip_to("]]>");
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            i = skip_to(">");
            continue;
        }
        let close = rest.starts_with("</");
        let name_start = s + if close { 2 } else { 1 };
        let mut j = name_start;
        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
            j += 1;
        }
        let name = &xml[name_start..j];
        let mut quote: Option<u8> = None;
        while j < b.len() {
            match (quote, b[j]) {
                (Some(q), c) if c == q => quote = None,
                (Some(_), _) => {}
                (None, b'"') | (None, b'\'') => quote = Some(b[j]),
                (None, b'>') => break,
                _ => {}
            }
            j += 1;
        }
        let end = (j + 1).min(b.len());
        let kind = if close {
            TagKind::Close
        } else if xml[..end].ends_with("/>") {
            TagKind::Empty
        } else {
            TagKind::Open
        };
        out.push((s, end, name, kind));
        i = end;
    }
    out
}

/// Elemente, die samt Inhalt wegfallen (gelöschter Text, alte Formatierung).
const REMOVE_BLOCKS: [&str; 9] = [
    "w:del", "w:moveFrom", "w:rPrChange", "w:pPrChange", "w:sectPrChange",
    "w:tblPrChange", "w:tcPrChange", "w:trPrChange", "w:cellPrChange",
];
/// Elemente, deren Inhalt bleibt (eingefügter Text).
const UNWRAP: [&str; 2] = ["w:ins", "w:moveTo"];

/// Nimmt alle Änderungsverfolgungen an: gelöschte Inhalte entfernen,
/// eingefügte auspacken. Ein selbstschliessendes Element (z.B. eine gelöschte
/// Absatzmarke `<w:del …/>` in `w:rPr`) entfernt nur sich selbst.
pub(crate) fn accept_revisions(xml: &str) -> String {
    if !REMOVE_BLOCKS.iter().chain(UNWRAP.iter()).any(|t| xml.contains(&format!("<{t}"))) {
        return xml.to_string();
    }
    let tags = tags(xml);
    let mut cut: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < tags.len() {
        let (s, e, name, kind) = tags[i];
        if REMOVE_BLOCKS.contains(&name) {
            match kind {
                TagKind::Empty | TagKind::Close => cut.push((s, e)),
                TagKind::Open => {
                    // passendes Ende suchen, gleichnamige Verschachtelung beachten
                    let mut depth = 0usize;
                    let mut k = i;
                    let mut end = xml.len();
                    while k < tags.len() {
                        let (_, ke, kn, kk) = tags[k];
                        if kn == name {
                            match kk {
                                TagKind::Open => depth += 1,
                                TagKind::Close => {
                                    depth -= 1;
                                    if depth == 0 {
                                        end = ke;
                                        break;
                                    }
                                }
                                TagKind::Empty => {}
                            }
                        }
                        k += 1;
                    }
                    cut.push((s, end));
                    i = k;
                }
            }
        } else if UNWRAP.contains(&name) {
            cut.push((s, e));
        }
        i += 1;
    }
    let mut out = String::with_capacity(xml.len());
    let mut last = 0;
    for (s, e) in cut {
        if s < last {
            continue;
        }
        out.push_str(&xml[last..s]);
        last = e;
    }
    out.push_str(&xml[last..]);
    out
}

/// XML-Maskierung für Textinhalt.
pub fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipArchive, ZipWriter};

    /// Baut ein minimales DOCX (ZIP) mit gegebenem document.xml + core.xml.
    fn make_docx(path: &Path, document_xml: &str, core_xml: &str) {
        let f = std::fs::File::create(path).unwrap();
        let mut w = ZipWriter::new(f);
        let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("[Content_Types].xml", opt).unwrap();
        w.write_all(b"<?xml version=\"1.0\"?><Types/>").unwrap();
        w.start_file("word/document.xml", opt).unwrap();
        w.write_all(document_xml.as_bytes()).unwrap();
        w.start_file("docProps/core.xml", opt).unwrap();
        w.write_all(core_xml.as_bytes()).unwrap();
        w.finish().unwrap();
    }

    fn read_docx_part(path: &Path, part: &str) -> String {
        let f = std::fs::File::open(path).unwrap();
        let mut a = ZipArchive::new(f).unwrap();
        let mut e = a.by_name(part).unwrap();
        let mut s = String::new();
        e.read_to_string(&mut s).unwrap();
        s
    }

    const CORE_XML: &str = r#"<?xml version="1.0"?>
<cp:coreProperties xmlns:cp="x" xmlns:dc="y">
  <dc:creator>Anna Müller</dc:creator>
  <cp:lastModifiedBy>Anna Müller</cp:lastModifiedBy>
  <dcterms:created>2026-01-01</dcterms:created>
</cp:coreProperties>"#;

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("nema-docx-test-{}-{name}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn replaces_name_split_across_runs() {
        let doc = r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body>
<w:p><w:r><w:t>Das ist </w:t></w:r><w:r><w:t>Anna </w:t></w:r><w:r><w:t>Müller</w:t></w:r><w:r><w:t> und sie rechnet.</w:t></w:r></w:p>
</w:body></w:document>"#;
        let inp = tmp("in.docx");
        let outp = tmp("out.docx");
        make_docx(&inp, doc, CORE_XML);
        let mapping = vec![("Anna Müller".to_string(), "Leo Roth".to_string())];
        let stats = process_docx(&inp, &outp, &mapping).unwrap();
        assert_eq!(stats.replacements, 1);
        let result = read_docx_part(&outp, "word/document.xml");
        assert!(result.contains("Leo Roth"), "Ergebnis: {result}");
        // Pseudonym genau einmal (nicht pro Run wiederholt)
        assert_eq!(result.matches("Leo Roth").count(), 1, "Ergebnis: {result}");
        assert!(!result.contains("Müller"), "Ergebnis: {result}");
        // Struktur erhalten: noch 4 Runs
        assert_eq!(result.matches("<w:r>").count(), 4);
        // Metadaten bereinigt, Datum bleibt
        let core = read_docx_part(&outp, "docProps/core.xml");
        assert!(!core.contains("Anna Müller"));
        // A16: auch Zeitangaben fallen weg, core.xml bleibt gültig
        assert!(!core.contains("2026-01-01") && core.contains("<cp:coreProperties"), "{core}");
        let _ = std::fs::remove_file(&inp);
        let _ = std::fs::remove_file(&outp);
    }

    #[test]
    fn case_insensitive_and_roundtrip() {
        let doc = r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body>
<w:p><w:r><w:t>ANNA MÜLLER hat abgegeben.</w:t></w:r></w:p>
</w:body></w:document>"#;
        let inp = tmp("in.docx");
        let mid = tmp("mid.docx");
        let outp = tmp("out.docx");
        make_docx(&inp, doc, CORE_XML);
        let fwd = vec![("Anna Müller".to_string(), "Leo Roth".to_string())];
        process_docx(&inp, &mid, &fwd).unwrap();
        let anon = read_docx_part(&mid, "word/document.xml");
        assert!(anon.contains("Leo Roth"), "anon: {anon}");
        let rev = vec![("Leo Roth".to_string(), "Anna Müller".to_string())];
        let stats = process_docx(&mid, &outp, &rev).unwrap();
        assert_eq!(stats.replacements, 1);
        let back = read_docx_part(&outp, "word/document.xml");
        assert!(back.contains("ANNA MÜLLER") || back.contains("Anna Müller"), "back: {back}");
        for f in [&inp, &mid, &outp] { let _ = std::fs::remove_file(f); }
    }

    #[test]
    fn tracked_changes_accepted_and_anonymized() {
        let doc = r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body>
<w:p>
  <w:ins w:id="1" w:author="Anna Müller"><w:r><w:t>Anna Müller</w:t></w:r></w:ins>
  <w:del w:id="2" w:author="Anna Müller"><w:r><w:delText>Anna Müller</w:delText></w:r></w:del>
</w:p>
</w:body></w:document>"#;
        let inp = tmp("in.docx");
        let outp = tmp("out.docx");
        make_docx(&inp, doc, CORE_XML);
        let mapping = vec![("Anna Müller".to_string(), "Leo Roth".to_string())];
        process_docx(&inp, &outp, &mapping).unwrap();
        let result = read_docx_part(&outp, "word/document.xml");
        assert!(result.contains("Leo Roth"), "result: {result}");
        assert!(!result.contains("w:del"), "del entfernt: {result}");
        assert!(!result.contains("w:ins "), "ins ausgepackt: {result}");
        assert!(!result.contains("Anna Müller"));
        let _ = std::fs::remove_file(&inp);
        let _ = std::fs::remove_file(&outp);
    }

    #[test]
    fn header_footer_and_comment_author() {
        let doc = r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body><w:p><w:r><w:t>Text</w:t></w:r></w:p></w:body></w:document>"#;
        let header = r#"<?xml version="1.0"?>
<w:hdr xmlns:w="x"><w:p><w:r><w:t>Prüfung von Anna Müller</w:t></w:r></w:p></w:hdr>"#;
        let comments = r#"<?xml version="1.0"?>
<w:comments xmlns:w="x"><w:comment w:id="0" w:author="Anna Müller"><w:p><w:r><w:t>gut</w:t></w:r></w:p></w:comment></w:comments>"#;
        let inp = tmp("in.docx");
        let outp = tmp("out.docx");
        let f = std::fs::File::create(&inp).unwrap();
        let mut w = ZipWriter::new(f);
        let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (n, c) in [("word/document.xml", doc), ("word/header1.xml", header), ("word/comments.xml", comments)] {
            w.start_file(n, opt).unwrap();
            w.write_all(c.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let mapping = vec![("Anna Müller".to_string(), "Leo Roth".to_string())];
        process_docx(&inp, &outp, &mapping).unwrap();
        let h = read_docx_part(&outp, "word/header1.xml");
        assert!(h.contains("Leo Roth") && !h.contains("Anna Müller"), "header: {h}");
        let c = read_docx_part(&outp, "word/comments.xml");
        assert!(c.contains("w:author=\"Autor 1\"") && !c.contains("Müller"), "comments: {c}");
        let _ = std::fs::remove_file(&inp);
        let _ = std::fs::remove_file(&outp);
    }

    #[test]
    fn alt_text_and_hyperlinks() {
        let doc = r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body><w:p><w:r><w:drawing><wp:docPr id="1" name="Bild 1" descr="Foto von Anna Müller"/></w:drawing></w:r><w:r><w:t>Anna Müller</w:t></w:r></w:p></w:body></w:document>"#;
        let rels = r#"<Relationships><Relationship Id="rId5" Type="hyperlink" Target="mailto:anna.mueller@schule.ch" TargetMode="External"/></Relationships>"#;
        let inp = tmp("in.docx");
        let outp = tmp("out.docx");
        let f = std::fs::File::create(&inp).unwrap();
        let mut w = ZipWriter::new(f);
        let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (n, c) in [("word/document.xml", doc), ("word/_rels/document.xml.rels", rels), ("docProps/thumbnail.jpeg", "JPEG")] {
            w.start_file(n, opt).unwrap();
            w.write_all(c.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let mapping = vec![
            ("Anna Müller".to_string(), "Leo Roth".to_string()),
            ("anna.mueller@schule.ch".to_string(), "leo.roth@anonym.invalid".to_string()),
        ];
        let stats = process_docx(&inp, &outp, &mapping).unwrap();
        assert_eq!(stats.replacements, 3);
        let d = read_docx_part(&outp, "word/document.xml");
        assert!(d.contains(r#"descr="Foto von Leo Roth""#) && d.contains("<w:t>Leo Roth</w:t>") && !d.contains("Müller"), "{d}");
        let r = read_docx_part(&outp, "word/_rels/document.xml.rels");
        assert!(r.contains("mailto:leo.roth@anonym.invalid"), "{r}");
        let mut a = ZipArchive::new(std::fs::File::open(&outp).unwrap()).unwrap();
        assert!(a.by_name("docProps/thumbnail.jpeg").is_err());
        let _ = std::fs::remove_file(&inp);
        let _ = std::fs::remove_file(&outp);
    }

    #[test]
    fn scan_fuzzy_finds_typo() {
        let doc = r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body>
<w:p><w:r><w:t>Hier hat Müler unterschrieben.</w:t></w:r></w:p>
<w:p><w:r><w:t>Anna Müller war auch da.</w:t></w:r></w:p>
</w:body></w:document>"#;
        let inp = tmp("in.docx");
        make_docx(&inp, doc, CORE_XML);
        let mapping = vec![("Anna Müller".to_string(), "Leo Roth".to_string()), ("Müller".to_string(), "Roth".to_string())];
        let hits = scan_fuzzy_docx(&inp, &mapping).unwrap();
        assert!(hits.iter().any(|h| h.matched == "Müler" && h.location.contains("Absatz 1")), "hits: {hits:?}");
        assert!(!hits.iter().any(|h| h.matched == "Anna Müller"), "exakter Treffer darf nicht fuzzy sein: {hits:?}");
        let _ = std::fs::remove_file(&inp);
    }

    #[test]
    fn empty_mapping_is_noop() {
        let doc = r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body><w:p><w:r><w:t>Anna Müller</w:t></w:r></w:p></w:body></w:document>"#;
        let inp = tmp("in.docx");
        let outp = tmp("out.docx");
        make_docx(&inp, doc, CORE_XML);
        let stats = process_docx(&inp, &outp, &[]).unwrap();
        assert_eq!(stats.replacements, 0);
        let result = read_docx_part(&outp, "word/document.xml");
        assert!(result.contains("Anna Müller"));
        let _ = std::fs::remove_file(&inp);
        let _ = std::fs::remove_file(&outp);
    }
}
