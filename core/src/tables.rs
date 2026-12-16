//! Tabellenzeilen mit Vor- und Nachname in getrennten Spalten.
//!
//! Heissen zwei Lernende Nina, bekommt «Nina» allein einen `MN`-Code. In einer
//! Tabelle mit den Spalten Vorname | Nachname | Note könnte die KI die Zeile
//! dann niemandem mehr zuordnen. Passen Vor- und Nachname einer Zeile
//! zusammen auf genau eine Person, bekommen diese Zellen darum die
//! Personen-Codes (`LE-K7M-VN`, `LE-K7M-NN`).
//!
//! Gilt für CSV/TSV, Excel und OpenDocument-Tabellen. Die übrigen Zellen
//! ersetzt danach der normale Durchlauf.

use crate::mapping::Pair;
use crate::spelling::fold;
use crate::textview::Hits;
use regex::Regex;
use std::sync::OnceLock;

/// Das einzige Namenspaar, dessen Vor- und Nachname in zwei verschiedenen
/// Zellen der Zeile stehen.
pub(crate) fn unique_pair<'a>(cells: &[String], pairs: &'a [Pair]) -> Option<&'a Pair> {
    let folded: Vec<String> = cells.iter().map(|c| fold(c.trim())).collect();
    let mut found = pairs.iter().filter(|p| {
        let (f, l) = (fold(&p.first), fold(&p.last));
        folded.iter().enumerate().any(|(i, a)| *a == f && folded.iter().enumerate().any(|(j, b)| i != j && *b == l))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Code für eine Zelle der Zeile: Vorname → `-VN`, Nachname → `-NN`.
pub(crate) fn cell_code(cell: &str, pair: &Pair) -> Option<(String, String)> {
    let c = fold(cell.trim());
    if c == fold(&pair.first) {
        Some((pair.first.clone(), pair.first_code()))
    } else if c == fold(&pair.last) {
        Some((pair.last.clone(), pair.last_code()))
    } else {
        None
    }
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("gültiger Regex"))
}

// ------------------------------------------------------------ CSV

/// Trennzeichen aus der ersten Zeile: das häufigste von `;`, `,` und Tab.
fn delimiter(text: &str) -> char {
    let first = text.lines().next().unwrap_or("");
    [';', '\t', ','].into_iter().max_by_key(|d| first.matches(*d).count()).unwrap_or(';')
}

/// Zellen einer CSV-Zeile als Byte-Bereiche des Inhalts (ohne Anführungszeichen).
fn csv_cells(line: &str, delim: char) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            c if c == delim && !quoted => {
                out.push((start, i));
                start = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push((start, line.len()));
    out.into_iter()
        .map(|(s, e)| {
            let cell = &line[s..e];
            let trimmed = cell.trim();
            let inner = trimmed.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(trimmed);
            let off = s + cell.find(inner).unwrap_or(0);
            (off, off + inner.len())
        })
        .collect()
}

/// CSV/TSV: Zeilen mit eindeutigem Namenspaar vorab ersetzen.
pub(crate) fn csv_rows(text: &str, pairs: &[Pair], hits: &mut Hits) -> Option<String> {
    if pairs.is_empty() {
        return None;
    }
    let delim = delimiter(text);
    let mut out = String::with_capacity(text.len());
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let cells = csv_cells(line, delim);
        let texts: Vec<String> = cells.iter().map(|(s, e)| line[*s..*e].to_string()).collect();
        let Some(pair) = unique_pair(&texts, pairs) else {
            out.push_str(line);
            continue;
        };
        let mut last = 0;
        for ((s, e), cell) in cells.iter().zip(&texts) {
            if let Some((key, code)) = cell_code(cell, pair) {
                out.push_str(&line[last..*s]);
                out.push_str(&code);
                last = *e;
                hits.add(&key);
                changed = true;
            }
        }
        out.push_str(&line[last..]);
    }
    changed.then_some(out)
}

// ------------------------------------------------------------ Excel

/// Texte aus `xl/sharedStrings.xml`, in Reihenfolge.
pub(crate) fn shared_strings(xml: &str) -> Vec<String> {
    static SI: OnceLock<Regex> = OnceLock::new();
    static T: OnceLock<Regex> = OnceLock::new();
    static PH: OnceLock<Regex> = OnceLock::new();
    let si = re(&SI, r"(?s)<(?:\w+:)?si\b[^>]*?(?:/>|>(.*?)</(?:\w+:)?si>)");
    let t = re(&T, r"(?s)<(?:\w+:)?t\b[^>]*?(?:/>|>(.*?)</(?:\w+:)?t>)");
    let ph = re(&PH, r"(?s)<(?:\w+:)?rPh\b.*?</(?:\w+:)?rPh>");
    si.captures_iter(xml)
        .map(|c| {
            let body = c.get(1).map_or("", |m| m.as_str());
            let body = ph.replace_all(body, "");
            t.captures_iter(&body).map(|t| crate::textview::unescape_xml(t.get(1).map_or("", |m| m.as_str()))).collect()
        })
        .collect()
}

/// Excel-Blatt: Zellen einer Zeile mit eindeutigem Namenspaar werden zu
/// Textzellen mit eigenem Text (`inlineStr`): Eine Zelle mit Verweis auf
/// `sharedStrings` teilte ihren Text mit allen anderen gleichen Zellen.
pub(crate) fn xlsx_rows(xml: &str, shared: &[String], pairs: &[Pair], hits: &mut Hits) -> String {
    static ROW: OnceLock<Regex> = OnceLock::new();
    static CELL: OnceLock<Regex> = OnceLock::new();
    static T_ATTR: OnceLock<Regex> = OnceLock::new();
    static V: OnceLock<Regex> = OnceLock::new();
    static T: OnceLock<Regex> = OnceLock::new();
    if pairs.is_empty() {
        return xml.to_string();
    }
    let row = re(&ROW, r"(?s)<(?:\w+:)?row\b[^>]*?(?:/>|>.*?</(?:\w+:)?row>)");
    let cell = re(&CELL, r"(?s)<((?:\w+:)?)c\b([^>]*?)(?:/>|>(.*?)</(?:\w+:)?c>)");
    let t_attr = re(&T_ATTR, r#"\st="([^"]*)""#);
    let v = re(&V, r"(?s)<(?:\w+:)?v>([^<]*)</(?:\w+:)?v>");
    let t = re(&T, r"(?s)<(?:\w+:)?t\b[^>]*>([^<]*)</(?:\w+:)?t>");
    row.replace_all(xml, |r: &regex::Captures| {
        let row_xml = &r[0];
        let texts: Vec<String> = cell
            .captures_iter(row_xml)
            .map(|c| {
                let attrs = c.get(2).map_or("", |m| m.as_str());
                let body = c.get(3).map_or("", |m| m.as_str());
                if body.contains(":f>") || body.contains("<f>") || body.contains("<f ") {
                    return String::new();
                }
                match t_attr.captures(attrs).map(|t| t[1].to_string()).as_deref() {
                    Some("s") => v.captures(body).and_then(|v| v[1].trim().parse::<usize>().ok()).and_then(|i| shared.get(i).cloned()).unwrap_or_default(),
                    Some("inlineStr") => t.captures_iter(body).map(|t| crate::textview::unescape_xml(&t[1])).collect(),
                    Some("str") => v.captures(body).map(|v| crate::textview::unescape_xml(&v[1])).unwrap_or_default(),
                    _ => String::new(),
                }
            })
            .collect();
        let Some(pair) = unique_pair(&texts, pairs) else { return row_xml.to_string() };
        let mut i = 0;
        cell.replace_all(row_xml, |c: &regex::Captures| {
            let text = &texts[i];
            i += 1;
            match cell_code(text, pair) {
                Some((key, code)) if !text.is_empty() => {
                    hits.add(&key);
                    let prefix = &c[1];
                    let attrs = t_attr.replace_all(c.get(2).map_or("", |m| m.as_str()), "").into_owned();
                    let attrs = attrs.trim_end_matches('/');
                    format!("<{prefix}c{attrs} t=\"inlineStr\"><{prefix}is><{prefix}t>{code}</{prefix}t></{prefix}is></{prefix}c>")
                }
                _ => c[0].to_string(),
            }
        })
        .into_owned()
    })
    .into_owned()
}

// ------------------------------------------------------------ OpenDocument

/// OpenDocument-Tabelle: Zellen einer Zeile mit eindeutigem Namenspaar
/// bekommen den Personen-Code als Text.
pub(crate) fn ods_rows(xml: &str, pairs: &[Pair], hits: &mut Hits) -> String {
    static ROW: OnceLock<Regex> = OnceLock::new();
    static CELL: OnceLock<Regex> = OnceLock::new();
    static TAGS: OnceLock<Regex> = OnceLock::new();
    if pairs.is_empty() || !xml.contains("<table:table-row") {
        return xml.to_string();
    }
    let row = re(&ROW, r"(?s)<table:table-row\b[^>]*?(?:/>|>.*?</table:table-row>)");
    let cell = re(&CELL, r"(?s)<table:table-cell\b([^>]*?)(?:/>|>(.*?)</table:table-cell>)");
    let tags = re(&TAGS, r"<[^>]*>");
    row.replace_all(xml, |r: &regex::Captures| {
        let row_xml = &r[0];
        let texts: Vec<String> = cell
            .captures_iter(row_xml)
            .map(|c| {
                let attrs = c.get(1).map_or("", |m| m.as_str());
                if attrs.contains("table:formula") {
                    return String::new();
                }
                crate::textview::unescape_xml(&tags.replace_all(c.get(2).map_or("", |m| m.as_str()), ""))
            })
            .collect();
        let Some(pair) = unique_pair(&texts, pairs) else { return row_xml.to_string() };
        let mut i = 0;
        cell.replace_all(row_xml, |c: &regex::Captures| {
            let text = &texts[i];
            i += 1;
            match cell_code(text, pair) {
                Some((key, code)) if !text.is_empty() => {
                    hits.add(&key);
                    let attrs = c.get(1).map_or("", |m| m.as_str()).trim_end_matches('/');
                    format!("<table:table-cell{attrs}><text:p>{code}</text:p></table:table-cell>")
                }
                _ => c[0].to_string(),
            }
        })
        .into_owned()
    })
    .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs() -> Vec<Pair> {
        vec![
            Pair { first: "Nina".into(), last: "Muster".into(), base: "LE-BBB".into() },
            Pair { first: "Nina".into(), last: "Beispiel".into(), base: "LE-CCC".into() },
        ]
    }

    #[test]
    fn csv_row_with_unique_pair() {
        let mut hits = Hits::default();
        let text = "Vorname;Nachname;Note\nNina;Muster;5.5\n\"Nina\";Beispiel;4\nNina;Andere;3\n";
        let out = csv_rows(text, &pairs(), &mut hits).unwrap();
        assert_eq!(out, "Vorname;Nachname;Note\nLE-BBB-VN;LE-BBB-NN;5.5\n\"LE-CCC-VN\";LE-CCC-NN;4\nNina;Andere;3\n");
        assert_eq!(hits.replacements, 4);
    }

    #[test]
    fn shared_strings_text() {
        let ss = shared_strings(r#"<sst><si><t>Nina</t></si><si><r><t>Mus</t></r><r><t>ter</t></r><rPh><t>x</t></rPh></si><si/></sst>"#);
        assert_eq!(ss, ["Nina", "Muster", ""]);
    }

    #[test]
    fn xlsx_row_cells_become_inline() {
        let shared = vec!["Nina".to_string(), "Muster".to_string()];
        let xml = r#"<row r="2"><c r="A2" s="1" t="s"><v>0</v></c><c r="B2" t="s"><v>1</v></c><c r="C2"><v>5.5</v></c></row><row r="3"><c r="A3" t="s"><v>0</v></c></row>"#;
        let mut hits = Hits::default();
        let out = xlsx_rows(xml, &shared, &pairs(), &mut hits);
        assert!(out.contains(r#"<c r="A2" s="1" t="inlineStr"><is><t>LE-BBB-VN</t></is></c>"#), "{out}");
        assert!(out.contains(r#"<c r="B2" t="inlineStr"><is><t>LE-BBB-NN</t></is></c>"#), "{out}");
        assert!(out.contains(r#"<c r="A3" t="s"><v>0</v></c>"#), "Zeile ohne Paar bleibt: {out}");
    }

    #[test]
    fn ods_row_cells() {
        let xml = r#"<table:table-row><table:table-cell office:value-type="string"><text:p>Muster</text:p></table:table-cell><table:table-cell office:value-type="string"><text:p><text:span>Nina</text:span></text:p></table:table-cell></table:table-row>"#;
        let mut hits = Hits::default();
        let out = ods_rows(xml, &pairs(), &mut hits);
        assert!(out.contains("<text:p>LE-BBB-NN</text:p>") && out.contains("<text:p>LE-BBB-VN</text:p>"), "{out}");
    }
}
