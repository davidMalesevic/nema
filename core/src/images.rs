//! Eingebettete Bilder: Metadaten entfernen und zählen.
//!
//! Fotos und Screenshots tragen oft Autorennamen, Kameradaten oder den Ort
//! (EXIF, XMP, IPTC, Kommentare). Nema entfernt diese Angaben aus JPEG und
//! PNG und behält nur die Ausrichtung, damit das Bild nicht kippt. Was im
//! Bild selbst zu sehen ist (Namen, Gesichter, Unterschriften), erkennt Nema
//! nicht: Bilder werden darum gezählt und gemeldet.

/// Endungen, die als Bild zählen.
const IMAGE_EXTS: [&str; 15] = ["png", "jpg", "jpeg", "jpe", "gif", "bmp", "tif", "tiff", "emf", "wmf", "emz", "wmz", "svg", "webp", "heic"];

/// Ist dieser Teil eines Pakets ein Bild?
pub(crate) fn is_image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let ext = lower.rsplit('.').next().unwrap_or("");
    lower.contains('.') && IMAGE_EXTS.contains(&ext)
}

/// Entfernt Metadaten aus JPEG oder PNG. None: kein JPEG/PNG oder nicht lesbar
/// (dann bleibt das Bild, die Schlusskontrolle durchsucht es trotzdem).
pub(crate) fn strip_metadata(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        strip_jpeg(bytes)
    } else if bytes.starts_with(PNG_SIG) {
        strip_png(bytes)
    } else {
        None
    }
}

const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn strip_jpeg(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![0xFF, 0xD8];
    let mut orientation = None;
    let mut i = 2;
    let mut header_done = false;
    while i < b.len() {
        if b[i] != 0xFF {
            return None;
        }
        // Füllbytes
        let mut m = i + 1;
        while m < b.len() && b[m] == 0xFF {
            m += 1;
        }
        let marker = *b.get(m)?;
        let seg_start = m + 1;
        if marker == 0xDA || marker == 0xD9 {
            // Bilddaten: Rest unverändert
            if !header_done {
                insert_orientation(&mut out, orientation);
            }
            out.extend_from_slice(&b[i..]);
            return Some(out);
        }
        if (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            out.extend_from_slice(&b[i..seg_start]);
            i = seg_start;
            continue;
        }
        let len = u16::from_be_bytes([*b.get(seg_start)?, *b.get(seg_start + 1)?]) as usize;
        let end = seg_start + len;
        if len < 2 || end > b.len() {
            return None;
        }
        let data = &b[seg_start + 2..end];
        let keep = match marker {
            0xE0 | 0xE2 | 0xEE => true, // JFIF, ICC-Profil, Adobe (Farbumwandlung)
            0xE1 => {
                if let Some(tiff) = data.strip_prefix(b"Exif\0\0") {
                    orientation = orientation.or_else(|| exif_orientation(tiff));
                }
                false
            }
            0xE3..=0xEF | 0xFE => false, // übrige APPn (XMP, IPTC/Photoshop …), Kommentar
            _ => true,
        };
        if !keep && !header_done && marker != 0xE1 {
            // nichts
        }
        if keep {
            // Ausrichtung nach JFIF/APP0 einfügen, vor allem anderen
            if !header_done && marker != 0xE0 {
                insert_orientation(&mut out, orientation);
                header_done = true;
            }
            out.extend_from_slice(&b[i..end]);
        }
        i = end;
    }
    None
}

fn insert_orientation(out: &mut Vec<u8>, orientation: Option<u16>) {
    if let Some(o) = orientation.filter(|&o| o != 1) {
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&minimal_tiff(o));
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
    }
}

/// TIFF-Block mit nur einem Eintrag: Orientation.
fn minimal_tiff(orientation: u16) -> Vec<u8> {
    let mut t = b"MM\0*".to_vec();
    t.extend_from_slice(&8u32.to_be_bytes());
    t.extend_from_slice(&1u16.to_be_bytes());
    t.extend_from_slice(&0x0112u16.to_be_bytes());
    t.extend_from_slice(&3u16.to_be_bytes());
    t.extend_from_slice(&1u32.to_be_bytes());
    t.extend_from_slice(&orientation.to_be_bytes());
    t.extend_from_slice(&[0, 0]);
    t.extend_from_slice(&0u32.to_be_bytes());
    t
}

/// Orientation-Tag (0x0112) aus dem ersten IFD eines TIFF-Blocks.
pub(crate) fn exif_orientation(t: &[u8]) -> Option<u16> {
    let le = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |o: usize| -> Option<u16> {
        let b = [*t.get(o)?, *t.get(o + 1)?];
        Some(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let u32_at = |o: usize| -> Option<u32> {
        let b = [*t.get(o)?, *t.get(o + 1)?, *t.get(o + 2)?, *t.get(o + 3)?];
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    let ifd = u32_at(4)? as usize;
    let n = u16_at(ifd)? as usize;
    (0..n).find_map(|k| {
        let e = ifd + 2 + k * 12;
        (u16_at(e)? == 0x0112).then(|| u16_at(e + 8)).flatten()
    })
}

/// PNG: Text-Chunks (tEXt, zTXt, iTXt), eXIf und tIME entfernen. Eine
/// Ausrichtung aus eXIf bleibt als minimaler eXIf-Chunk erhalten.
fn strip_png(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = PNG_SIG.to_vec();
    let mut i = PNG_SIG.len();
    let mut orientation = None;
    while i + 8 <= b.len() {
        let len = u32::from_be_bytes(b[i..i + 4].try_into().ok()?) as usize;
        let typ = &b[i + 4..i + 8];
        let end = i + 12 + len;
        if end > b.len() {
            return None;
        }
        match typ {
            b"tEXt" | b"zTXt" | b"iTXt" | b"tIME" => {}
            b"eXIf" => orientation = exif_orientation(&b[i + 8..i + 8 + len]),
            b"IDAT" | b"IEND" if orientation.is_some_and(|o| o != 1) => {
                let data = minimal_tiff(orientation.take().unwrap_or(1));
                push_png_chunk(&mut out, b"eXIf", &data);
                out.extend_from_slice(&b[i..end]);
            }
            _ => out.extend_from_slice(&b[i..end]),
        }
        i = end;
    }
    Some(out)
}

fn push_png_chunk(out: &mut Vec<u8>, typ: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(data);
    let mut crc_input = typ.to_vec();
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Eingebettete Bilder in Text-Dateien: data:-URIs (HTML, Markdown, SVG) und
/// Bildausgaben in Notebooks.
pub(crate) fn count_in_text(text: &str) -> usize {
    let data_uris = text.matches("data:image/").count();
    let svg_images = text.matches("<image").count();
    let notebook = text.matches("\"image/png\"").count() + text.matches("\"image/jpeg\"").count();
    data_uris.max(svg_images) + notebook
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(orientation: u16) -> Vec<u8> {
        let mut tiff = b"II*\0".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        tiff.extend_from_slice(&1u16.to_le_bytes());
        tiff.extend_from_slice(&0x0112u16.to_le_bytes());
        tiff.extend_from_slice(&3u16.to_le_bytes());
        tiff.extend_from_slice(&1u32.to_le_bytes());
        tiff.extend_from_slice(&orientation.to_le_bytes());
        tiff.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        tiff.extend_from_slice(b"Artist Nina Muster");
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend_from_slice(&tiff);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2];
        out.extend_from_slice(&[0xFF, 0xE1]);
        out.extend_from_slice(&((app1.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(&app1);
        out.extend_from_slice(&[0xFF, 0xED, 0, 8]);
        out.extend_from_slice(b"Muster");
        out.extend_from_slice(&[0xFF, 0xDB, 0, 3, 7, 0xFF, 0xDA, 0, 2, 9, 9, 0xFF, 0xD9]);
        out
    }

    #[test]
    fn jpeg_metadata_removed_orientation_kept() {
        let clean = strip_metadata(&jpeg(6)).unwrap();
        assert!(!String::from_utf8_lossy(&clean).contains("Muster"));
        // Ausrichtung wieder lesbar, JFIF und Tabellen erhalten
        let pos = clean.windows(6).position(|w| w == b"Exif\0\0").unwrap();
        assert_eq!(exif_orientation(&clean[pos + 6..]), Some(6));
        assert_eq!(&clean[2..4], &[0xFF, 0xE0]);
        assert!(clean.ends_with(&[0xFF, 0xDB, 0, 3, 7, 0xFF, 0xDA, 0, 2, 9, 9, 0xFF, 0xD9]));
        // Ausrichtung 1: kein EXIF mehr
        let plain = strip_metadata(&jpeg(1)).unwrap();
        assert!(!plain.windows(4).any(|w| w == b"Exif"));
    }

    #[test]
    fn png_text_chunks_removed() {
        let mut png = PNG_SIG.to_vec();
        push_png_chunk(&mut png, b"IHDR", &[0; 13]);
        push_png_chunk(&mut png, b"tEXt", b"Author\0Nina Muster");
        push_png_chunk(&mut png, b"eXIf", &minimal_tiff(3));
        push_png_chunk(&mut png, b"IDAT", &[1, 2, 3]);
        push_png_chunk(&mut png, b"IEND", &[]);
        let clean = strip_metadata(&png).unwrap();
        assert!(!String::from_utf8_lossy(&clean).contains("Muster"));
        let pos = clean.windows(4).position(|w| w == b"eXIf").unwrap();
        assert_eq!(exif_orientation(&clean[pos + 4..]), Some(3));
        assert!(clean.windows(4).any(|w| w == b"IDAT"));
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
    }

    #[test]
    fn image_names() {
        assert!(is_image_name("word/media/image1.JPEG") && is_image_name("Pictures/a.svg"));
        assert!(!is_image_name("word/document.xml") && !is_image_name("jpeg"));
    }
}
