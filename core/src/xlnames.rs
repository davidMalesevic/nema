//! Excel auf dem Rückweg: Blattnamen, definierte Namen, Tabellennamen und
//! Formeln (C4).
//!
//! Ein eingesetzter Name kann einen Bezeichner ungültig machen: Blattnamen
//! haben höchstens 31 Zeichen und keine `[]:*?/\`, Tabellennamen und
//! definierte Namen keine Leerzeichen und Bindestriche; alle müssen eindeutig
//! sein. Dann bleibt der Platzhalter im Namen und in allen Bezügen stehen und
//! wird gemeldet. In Formeln bekommt ein Blattname Anführungszeichen, wenn er
//! sie braucht, Apostrophe werden verdoppelt.
//!
//! Ablauf je Teil: Formeln und Namensattribute werden vor der allgemeinen
//! Ersetzung durch Marken ersetzt und danach mit dem hier berechneten Wert
//! wieder eingesetzt. So kann die allgemeine Ersetzung sie nicht verändern.

use crate::matcher::Matcher;
use crate::textview::{escape_xml_attr, unescape_xml};
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("gültiger Regex"))
}

/// Ersetzt Platzhalter in einem Namen oder Text: mit Codes über die Tabelle
/// (immer der echte Name, auch bei `LE_K7M`), sonst über den Matcher.
pub(crate) struct Restorer<'a> {
    pub matcher: &'a Matcher,
    pub table: Option<crate::codes::CodeTable>,
}

impl Restorer<'_> {
    pub fn text(&self, s: &str) -> String {
        match &self.table {
            Some(t) => {
                let mut out = String::new();
                let mut last = 0;
                for h in t.find_all(s) {
                    out.push_str(&s[last..h.start]);
                    out.push_str(&h.repl);
                    last = h.end;
                }
                out.push_str(&s[last..]);
                out
            }
            None => self.matcher.replace_all(s, |_| {}).unwrap_or_else(|| s.to_string()),
        }
    }
}

/// Neue Namen für Blätter und für definierte Namen samt Tabellennamen
/// (alter Name klein → neuer Name). Fehlt ein Eintrag, bleibt der Name.
#[derive(Default)]
pub(crate) struct Names {
    sheets: HashMap<String, String>,
    names: HashMap<String, String>,
    /// Hinweise (nur Zahlen, keine Namen)
    pub kept: usize,
}

fn valid_sheet(s: &str) -> bool {
    let n = s.chars().count();
    (1..=31).contains(&n) && !s.contains(['[', ']', ':', '*', '?', '/', '\\']) && !s.starts_with('\'') && !s.ends_with('\'') && !s.eq_ignore_ascii_case("History")
}

fn valid_name(s: &str) -> bool {
    static NAME: OnceLock<Regex> = OnceLock::new();
    static CELL: OnceLock<Regex> = OnceLock::new();
    let name = re(&NAME, r"^[\p{L}_\\][\p{L}\p{N}_.\\]*$");
    let cell = re(&CELL, r"(?i)^(?:[A-Z]{1,3}\d+|R\d*C\d*|R|C)$");
    s.chars().count() <= 255 && name.is_match(s) && !cell.is_match(s)
}

/// Braucht der Blattname in Formeln Anführungszeichen?
fn needs_quotes(s: &str) -> bool {
    static SIMPLE: OnceLock<Regex> = OnceLock::new();
    static CELL: OnceLock<Regex> = OnceLock::new();
    !re(&SIMPLE, r"^[\p{L}_][\p{L}\p{N}_.]*$").is_match(s) || re(&CELL, r"(?i)^(?:[A-Z]{1,3}\d+|R\d*C\d*)$").is_match(s)
}

pub(crate) fn sheet_ref(name: &str) -> String {
    if needs_quotes(name) {
        format!("'{}'", name.replace('\'', "''"))
    } else {
        name.to_string()
    }
}

impl Names {
    /// Aus `xl/workbook.xml` und den Tabellen-Teilen der Eingabe.
    pub fn collect(workbook: &str, tables: &[String], r: &Restorer) -> Self {
        static SHEET: OnceLock<Regex> = OnceLock::new();
        static DEFINED: OnceLock<Regex> = OnceLock::new();
        static TABLE: OnceLock<Regex> = OnceLock::new();
        let sheet = re(&SHEET, r#"<(?:\w+:)?sheet\b[^>]*?\sname="([^"]*)""#);
        let defined = re(&DEFINED, r#"<(?:\w+:)?definedName\b[^>]*?\sname="([^"]*)""#);
        let table = re(&TABLE, r#"<(?:\w+:)?table\b[^>]*?\s(?:name|displayName)="([^"]*)""#);
        let mut out = Names::default();

        let old_sheets: Vec<String> = sheet.captures_iter(workbook).map(|c| unescape_xml(&c[1])).collect();
        let mut final_sheets: Vec<String> = Vec::new();
        for old in &old_sheets {
            let new = r.text(old);
            let clash = |n: &str| final_sheets.iter().chain(old_sheets.iter().filter(|o| r.text(o) == **o)).any(|f| f.eq_ignore_ascii_case(n));
            if new != *old && valid_sheet(&new) && !clash(&new) {
                out.sheets.insert(old.to_lowercase(), new.clone());
                final_sheets.push(new);
            } else {
                if new != *old {
                    out.kept += 1;
                }
                final_sheets.push(old.clone());
            }
        }

        let mut old_names: Vec<String> = defined.captures_iter(workbook).map(|c| unescape_xml(&c[1])).collect();
        for t in tables {
            for c in table.captures_iter(t) {
                let n = unescape_xml(&c[1]);
                if !old_names.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
                    old_names.push(n);
                }
            }
        }
        let mut final_names: Vec<String> = Vec::new();
        for old in &old_names {
            // «_xlnm.Print_Area» u.ä. sind eingebaut
            if old.starts_with("_xlnm.") {
                continue;
            }
            let new = r.text(old);
            let clash = final_names.iter().chain(old_names.iter().filter(|o| r.text(o) == **o)).any(|f| f.eq_ignore_ascii_case(&new));
            if new != *old && valid_name(&new) && !clash {
                out.names.insert(old.to_lowercase(), new.clone());
                final_names.push(new);
            } else {
                if new != *old {
                    out.kept += 1;
                }
                final_names.push(old.clone());
            }
        }
        out
    }

    fn sheet(&self, old: &str) -> Option<&String> {
        self.sheets.get(&old.to_lowercase())
    }

    fn name(&self, old: &str) -> Option<&String> {
        self.names.get(&old.to_lowercase())
    }

    /// Formel mit neuen Blatt- und Bezeichnernamen; Texte in Anführungszeichen
    /// und Spaltennamen in `[...]` wie gewöhnlicher Text.
    pub fn formula(&self, f: &str, r: &Restorer) -> String {
        static TOKEN: OnceLock<Regex> = OnceLock::new();
        let token = re(
            &TOKEN,
            r#"(?x)
              "(?:[^"]|"")*"                                  # Text
            | '(?:[^']|'')+'!                                 # Blatt in Anführungszeichen
            | \[[^\]]*\]                                      # Spalte einer Tabelle
            | [\p{L}_\\][\p{L}\p{N}_.\\]*!                    # Blatt
            | [\p{L}_\\][\p{L}\p{N}_.\\]*                     # Name, Funktion, Zellbezug
            "#,
        );
        let mut out = String::with_capacity(f.len());
        let mut last = 0;
        for m in token.find_iter(f) {
            out.push_str(&f[last..m.start()]);
            last = m.end();
            let t = m.as_str();
            let new = if let Some(inner) = t.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
                format!("\"{}\"", r.text(&inner.replace("\"\"", "\"")).replace('"', "\"\""))
            } else if let Some(inner) = t.strip_prefix('\'').and_then(|t| t.strip_suffix("'!")) {
                let old = inner.replace("''", "'");
                match self.sheet(&old) {
                    Some(n) => format!("{}!", sheet_ref(n)),
                    None => t.to_string(),
                }
            } else if t.starts_with('[') {
                r.text(t)
            } else if let Some(name) = t.strip_suffix('!') {
                match self.sheet(name) {
                    Some(n) => format!("{}!", sheet_ref(n)),
                    None => t.to_string(),
                }
            } else {
                self.name(t).cloned().unwrap_or_else(|| t.to_string())
            };
            out.push_str(&new);
        }
        out.push_str(&f[last..]);
        out
    }

    /// Ersetzt in `xml` Formeln und Namensattribute durch Marken. Rückgabe:
    /// (maskierter Text, Werte für `unmask`).
    pub fn mask(&self, xml: &str, r: &Restorer) -> (String, Vec<String>) {
        static F: OnceLock<Regex> = OnceLock::new();
        static TAG: OnceLock<Regex> = OnceLock::new();
        static ATTR: OnceLock<Regex> = OnceLock::new();
        let f = re(&F, r"(<(?:[A-Za-z_][\w.-]*:)?(?:f|definedName)\b[^>/]*>)([^<]+)(</(?:[A-Za-z_][\w.-]*:)?(?:f|definedName)>)");
        let tag = re(&TAG, r"<(?:[A-Za-z_][\w.-]*:)?(?:sheet|definedName|table|worksheetSource)\b[^>]*>");
        let attr = re(&ATTR, r#"(\s(?:name|displayName|sheet)=")([^"]*)(")"#);
        let mut slots: Vec<String> = Vec::new();
        let mark = |value: String, slots: &mut Vec<String>| {
            slots.push(value);
            format!("\u{E000}{}\u{E001}", slots.len() - 1)
        };
        // erst Attribute in den Start-Tags, dann Formeln
        let step1 = tag.replace_all(xml, |c: &regex::Captures| {
            let t = &c[0];
            let is_sheet_tag = t.trim_start_matches('<').split([' ', '>', '/']).next().is_some_and(|n| n.ends_with("sheet") || n.ends_with("worksheetSource"));
            attr.replace_all(t, |a: &regex::Captures| {
                let old = unescape_xml(&a[2]);
                let is_sheet = is_sheet_tag || a[1].trim_start().starts_with("sheet");
                let new = if is_sheet { self.sheet(&old) } else { self.name(&old) }.cloned().unwrap_or(old);
                format!("{}{}{}", &a[1], mark(escape_xml_attr(&new), &mut slots), &a[3])
            })
            .into_owned()
        });
        let step2 = f.replace_all(&step1, |c: &regex::Captures| {
            let new = self.formula(&unescape_xml(&c[2]), r);
            format!("{}{}{}", &c[1], mark(escape_text(&new), &mut slots), &c[3])
        });
        (step2.into_owned(), slots)
    }
}

/// Hinweg: Formel mit dem Matcher für Bezeichner. Blattnamen in
/// Anführungszeichen werden entschlüsselt (`''` → `'`), ersetzt und wieder
/// in Anführungszeichen gesetzt; alles andere wird direkt ersetzt.
pub(crate) fn anonymize_formula(f: &str, ident: &Matcher, hits: &mut crate::textview::Hits) -> String {
    static QUOTED: OnceLock<Regex> = OnceLock::new();
    let quoted = re(&QUOTED, r"'((?:[^']|'')+)'!");
    let mut plain = |s: &str| ident.replace_all(s, |h| hits.add(&h.key)).unwrap_or_else(|| s.to_string());
    let mut out = String::with_capacity(f.len());
    let mut last = 0;
    for c in quoted.captures_iter(f) {
        let m = c.get(0).expect("Gruppe 0");
        out.push_str(&plain(&f[last..m.start()]));
        let name = c[1].replace("''", "'");
        let new = plain(&name);
        out.push_str(&if new == name { m.as_str().to_string() } else { format!("'{}'!", new.replace('\'', "''")) });
        last = m.end();
    }
    out.push_str(&plain(&f[last..]));
    out
}

/// Text in einem Element: nur `&`, `<`, `>` (Apostrophe in Formeln bleiben lesbar).
pub(crate) fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Setzt die Werte für die Marken aus `Names::mask` wieder ein.
pub(crate) fn unmask(xml: &str, slots: &[String]) -> String {
    static MARK: OnceLock<Regex> = OnceLock::new();
    re(&MARK, "\u{E000}(\\d+)\u{E001}")
        .replace_all(xml, |c: &regex::Captures| c[1].parse::<usize>().ok().and_then(|i| slots.get(i)).cloned().unwrap_or_default())
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restorer(m: &std::sync::Arc<Matcher>) -> Restorer<'_> {
        Restorer {
            matcher: m,
            table: Some(crate::codes::CodeTable::new(&[
                ("LE-K7M".into(), "Nina Muster".into()),
                ("LE-K7M-VN".into(), "Nina".into()),
                ("LE-3BD".into(), "Alexandra Hofmann-Zimmermann Grüter".into()),
            ])),
        }
    }

    #[test]
    fn names_and_formulas() {
        let m = crate::matcher::build_matcher(&[]).unwrap();
        let r = restorer(&m);
        let wb = r#"<workbook><sheets><sheet name="LE_K7M_VN" sheetId="1"/><sheet name="LE_K7M" sheetId="2"/><sheet name="Noten LE-3BD" sheetId="3"/></sheets><definedNames><definedName name="Note_LE_K7M_VN">LE_K7M_VN!$A$2</definedName><definedName name="Note_LE_K7M">'LE_K7M'!$A$2</definedName></definedNames></workbook>"#;
        let n = Names::collect(wb, &[r#"<table name="Punkte_LE_K7M_VN" displayName="Punkte_LE_K7M_VN"/>"#.into()], &r);
        assert_eq!(n.kept, 2, "zu langer Blattname, Name mit Leerzeichen");
        assert_eq!(
            n.formula(r#"LE_K7M_VN!A2+'LE_K7M'!B1+'Noten LE-3BD'!C1+SUM(Punkte_LE_K7M_VN[Note])+Note_LE_K7M+"LE-K7M""#, &r),
            r#"Nina!A2+'Nina Muster'!B1+'Noten LE-3BD'!C1+SUM(Punkte_Nina[Note])+Note_LE_K7M+"Nina Muster""#
        );
        let (masked, slots) = n.mask(wb, &r);
        assert!(!masked.contains("LE_"), "{masked}");
        let back = unmask(&masked, &slots);
        assert!(back.contains(r#"<sheet name="Nina" sheetId="1"/><sheet name="Nina Muster" sheetId="2"/><sheet name="Noten LE-3BD""#), "{back}");
        assert!(back.contains(r#"<definedName name="Note_Nina">Nina!$A$2</definedName><definedName name="Note_LE_K7M">'Nina Muster'!$A$2</definedName>"#), "{back}");
    }

    #[test]
    fn quotes_and_apostrophes() {
        assert_eq!(sheet_ref("Nina"), "Nina");
        assert_eq!(sheet_ref("Nina Muster"), "'Nina Muster'");
        assert_eq!(sheet_ref("D'Amico"), "'D''Amico'");
        assert_eq!(sheet_ref("AB12"), "'AB12'");
        assert!(!valid_sheet("Noten Alexandra Hofmann-Zimmermann"));
        assert!(valid_name("Note_Zoé") && !valid_name("Note_Nina Muster") && !valid_name("A1"));
    }
}
