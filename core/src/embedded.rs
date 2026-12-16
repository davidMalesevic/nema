//! Eingebettete Inhalte in Paketen (Word, Excel, PowerPoint, OpenDocument):
//! Bilder werden gezählt und von Metadaten befreit, eingebettete Office-
//! Dateien rekursiv verarbeitet, nicht lesbare Objekte (OLE, `.bin`) gemeldet.

use crate::formats::{self, FileStats, FormatError, Options};
use crate::images;

/// Endungen eingebetteter Dateien, die Nema selbst verarbeitet.
const NESTED_EXTS: [&str; 10] = ["docx", "docm", "xlsx", "xlsm", "pptx", "pptm", "odt", "ods", "odp", "pdf"];

/// Behandelt einen Teil, falls er eingebettet ist. None: normaler Teil.
pub(crate) fn handle(name: &str, buf: &[u8], mapping: &[(String, String)], opts: Options, stats: &mut FileStats) -> Result<Option<Vec<u8>>, FormatError> {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    if images::is_image_name(&lower) {
        stats.images += 1;
        if ext == "svg" {
            // SVG ist Text: Namen darin wie in jeder XML-Datei ersetzen
            let mut hits = crate::textview::Hits::default();
            let out = crate::textfile::process_bytes(buf, crate::textfile::TextKind::Xml, mapping, &mut hits)?;
            stats.merge(FileStats::from_hits(hits));
            return Ok(Some(out));
        }
        let cleaned = if opts.anonymize { images::strip_metadata(buf) } else { None };
        return Ok(Some(cleaned.unwrap_or_else(|| buf.to_vec())));
    }
    if NESTED_EXTS.contains(&ext) {
        let Some(inner) = opts.nested() else {
            stats.unreadable_embedded += 1;
            return Ok(Some(buf.to_vec()));
        };
        let tmp = crate::archive::TempDir::new()?;
        let inp = tmp.0.join(format!("in.{ext}"));
        let out = tmp.0.join(format!("out.{ext}"));
        std::fs::write(&inp, buf)?;
        return Ok(Some(match formats::process_file_with(&inp, &out, mapping, inner) {
            Ok(s) => {
                stats.merge(s);
                std::fs::read(&out)?
            }
            Err(FormatError::TooLarge) => return Err(FormatError::TooLarge),
            Err(_) => {
                stats.unreadable_embedded += 1;
                buf.to_vec()
            }
        }));
    }
    let embedded_dir = lower.contains("/embeddings/") || lower.starts_with("objectreplacements/");
    if ext == "bin" || (embedded_dir && !lower.ends_with(".xml") && !lower.ends_with(".rels")) {
        stats.unreadable_embedded += 1;
        return Ok(Some(buf.to_vec()));
    }
    Ok(None)
}
