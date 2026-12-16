//! Codes erkennen (Rückweg).
//!
//! Auf dem Rückweg werden Codes über ein eigenes Muster gesucht und in der
//! Platzhalter-Tabelle nachgeschlagen, nicht über den Namens-Matcher mit seinen
//! Schreibvarianten:
//!
//! - Gross- und Kleinschreibung egal (`le-k7m-vn`).
//! - Jeder Strich zählt: `-`, `_`, U+2010 bis U+2015, U+2212. Word und
//!   KI-Werkzeuge tauschen den Bindestrich gerne aus. Words geschützter
//!   Bindestrich `<w:noBreakHyphen/>` kommt als U+2011 an (siehe `textview`).
//! - Ein Zeilenumbruch nach dem Strich wird überbrückt («LE-» / «K7M» am
//!   Zeilenende im PDF).
//! - Nur ganze Codes: links und rechts kein Buchstabe und keine Ziffer; `_`
//!   und Satzzeichen trennen. Ein angehängtes Genitiv-s bleibt erhalten
//!   (`LE-K7M-VNs` → «Ninas»).
//! - Unbekannte Endungen gehören nicht zum Code: `LE-K7M-Note` → «Nina
//!   Muster-Note», `Feedback_LE-K7M-V2` → «Feedback_Nina Muster-V2» (D4).
//! - Text, der wie ein Code aussieht, aber nicht im Projekt steht (`LE-K7N`,
//!   `LE-K7MN`, `LE-K7M-VN3`), bleibt stehen. Nie wird der ähnlichste Code
//!   eingesetzt (D5); `suspicious` findet solche Stellen fürs Melden.

use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Striche, die als Bindestrich im Code gelten.
/// U+0002 und U+FFFE: so meldet PDFium einen Trennstrich am Zeilenende.
const DASHES: &str = r"\-_\u{2010}-\u{2015}\u{2212}\x02\u{FFFE}";

fn code_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        let d = format!("[{DASHES}](?:\r?\n)?");
        Regex::new(&format!(r"(?i)(LE|MN|KL|BG|PN){d}([A-Z0-9]{{3}})(?:{d}([A-Z0-9]+))?")).expect("gültig")
    })
}

fn email_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"(?i)(?:LE|MN)[{DASHES}][A-Z0-9]{{3}}[{DASHES}]EM\d?@anonym\.invalid\b")).expect("gültig"))
}

/// Endungen, die nema selbst vergibt. Steht eine davon hinter einem Code und
/// ist der ganze Code unbekannt, bleibt alles stehen (statt nur den Grundcode
/// zu ersetzen).
fn is_own_suffix(s: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:NNVN|NN|VN|EM)\d?$").expect("gültig")).is_match(s)
}

/// Einheitliche Form eines Codes: Grossbuchstaben, `-` als Strich.
pub fn normalize(code: &str) -> String {
    code.chars()
        .filter(|c| *c != '\r' && *c != '\n')
        .map(|c| if matches!(c, '_' | '\u{2212}' | '\u{2}' | '\u{FFFE}') || ('\u{2010}'..='\u{2015}').contains(&c) { '-' } else { c.to_ascii_uppercase() })
        .collect()
}

fn is_word(c: Option<char>) -> bool {
    c.is_some_and(char::is_alphanumeric)
}

/// Ein gefundener Code.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeHit {
    pub start: usize,
    pub end: usize,
    /// Code in einheitlicher Form (Schlüssel der Tabelle)
    pub code: String,
    /// Originaltext samt angehängtem Genitiv-s
    pub repl: String,
    /// In der Form für Bezeichner geschrieben (`LE_K7M_VN`)
    pub identifier: bool,
}

/// Code → Originaltext.
#[derive(Debug, Default, Clone)]
pub struct CodeTable {
    map: HashMap<String, (String, String)>,
}

impl CodeTable {
    /// Aus einer Liste (Code, Originaltext); Einträge, die kein Code sind,
    /// werden übergangen.
    pub fn new(entries: &[(String, String)]) -> Self {
        let mut map = HashMap::new();
        for (code, orig) in entries {
            if looks_like_code(code) {
                map.insert(normalize(code), (code.clone(), orig.clone()));
            }
        }
        Self { map }
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn contains(&self, code: &str) -> bool {
        self.map.contains_key(&normalize(code))
    }

    fn get(&self, code: &str) -> Option<&(String, String)> {
        self.map.get(code)
    }

    /// Alle bekannten Codes von links nach rechts, ohne Überlappung.
    pub fn find_all(&self, text: &str) -> Vec<CodeHit> {
        let mut out = Vec::new();
        if self.map.is_empty() {
            return out;
        }
        // E-Mail-Platzhalter zuerst (enthalten einen Code)
        for m in email_re().find_iter(text) {
            if is_word(text[..m.start()].chars().next_back()) {
                continue;
            }
            if let Some((_, orig)) = self.get(&normalize(m.as_str())) {
                out.push(CodeHit { start: m.start(), end: m.end(), code: m.as_str().to_lowercase(), repl: orig.clone(), identifier: false });
            }
        }
        let taken = out.clone();
        let inside = |s: usize| taken.iter().any(|h| s >= h.start && s < h.end);
        for c in code_re().captures_iter(text) {
            let m = c.get(0).expect("Gruppe 0");
            if inside(m.start()) || is_word(text[..m.start()].chars().next_back()) {
                continue;
            }
            if let Some(hit) = self.resolve(text, &c) {
                out.push(hit);
            }
        }
        out.sort_by_key(|h| h.start);
        out
    }

    fn resolve(&self, text: &str, c: &regex::Captures) -> Option<CodeHit> {
        let m = c.get(0).expect("Gruppe 0");
        let core = c.get(2).expect("Gruppe 2");
        let base = normalize(&text[m.start()..core.end()]);
        let make = |end: usize, code: String, genitive: bool| {
            let (_, orig) = self.get(&code)?;
            let mut repl = orig.clone();
            if genitive {
                repl.push('s');
            }
            let identifier = text[m.start()..end].contains('_');
            Some(CodeHit { start: m.start(), end, code, repl, identifier })
        };
        // Genitiv-s oder Wortende nach `pos`
        let tail = |pos: usize| -> Option<bool> {
            let mut rest = text[pos..].chars();
            match rest.next() {
                n if !is_word(n) => Some(false),
                Some('s') if !is_word(rest.next()) => Some(true),
                _ => None,
            }
        };
        if let Some(suffix) = c.get(3) {
            let s = suffix.as_str();
            let full = format!("{base}-{}", s.to_ascii_uppercase());
            if self.get(&full).is_some() && !is_word(text[suffix.end()..].chars().next()) {
                return make(suffix.end(), full, false);
            }
            if let Some(stem) = s.strip_suffix('s') {
                let full = format!("{base}-{}", stem.to_ascii_uppercase());
                if !stem.is_empty() && self.get(&full).is_some() && !is_word(text[suffix.end()..].chars().next()) {
                    return make(suffix.end(), full, true);
                }
            }
            if is_own_suffix(&s.to_ascii_uppercase()) || is_word(text[suffix.end()..].chars().next()) {
                return None; // unbekannter Code: stehen lassen
            }
            // fremde Endung («-Note», «-V2»): nur der Grundcode
            return make(core.end(), base, false);
        }
        let genitive = tail(core.end())?;
        make(core.end() + usize::from(genitive), base, genitive)
    }
}

/// Sieht `s` als Ganzes aus wie ein Code (oder E-Mail-Platzhalter)?
pub fn looks_like_code(s: &str) -> bool {
    let whole = |re: &Regex| re.find(s).is_some_and(|m| m.start() == 0 && m.end() == s.len());
    whole(email_re()) || whole(code_re())
}

/// Stellen, die wie ein Code aussehen, auch fehlerhafte: «LE-K7N», «LE K7M»,
/// «LE-K7MN», «le_k7m». Für die Meldung nach dem Rückweg: was hier nach der
/// Ersetzung noch steht, wurde nicht zurückgeholt.
pub fn suspicious(text: &str) -> Vec<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    // Präfix gross (oder ganzer Code klein mit Strich), Strich oder ein
    // Leerzeichen, 2 bis 4 Zeichen aus Ziffern und Grossbuchstaben
    let re = RE.get_or_init(|| {
        Regex::new(&format!(
            r"(?:(?:LE|MN|KL|BG|PN)(?:[{DASHES}]|[{DASHES}]?\r?\n| )[A-Z0-9]{{2,4}}|(?i:le|mn|kl|bg|pn)[{DASHES}][a-z0-9]{{3}})(?:[{DASHES}][A-Za-z0-9]{{1,5}})?\b"
        ))
        .expect("gültig")
    });
    re.find_iter(text)
        .filter(|m| !is_word(text[..m.start()].chars().next_back()))
        .filter(|m| {
            let t = m.as_str();
            // mindestens eine Ziffer oder alles Grossbuchstaben (nicht «le man»)
            t.chars().skip(3).any(|c| c.is_ascii_digit()) || t.chars().skip(3).filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase())
        })
        .map(|m| m.as_str().replace(['\r', '\n'], ""))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> CodeTable {
        CodeTable::new(&[
            ("LE-K7M".into(), "Nina Muster".into()),
            ("LE-K7M-VN".into(), "Nina".into()),
            ("LE-K7M-NN".into(), "Muster".into()),
            ("LE-K7M-VN1".into(), "Maria".into()),
            ("le-k7m-em@anonym.invalid".into(), "nina@schule.ch".into()),
            ("KL-B3D".into(), "INF 24a".into()),
        ])
    }

    fn apply(text: &str) -> String {
        let mut out = String::new();
        let mut last = 0;
        for h in table().find_all(text) {
            out.push_str(&text[last..h.start]);
            out.push_str(&h.repl);
            last = h.end;
        }
        out.push_str(&text[last..]);
        out
    }

    #[test]
    fn dashes_case_and_genitive() {
        assert_eq!(apply("LE-K7M-VN, le-k7m-vn, LE\u{2011}K7M\u{2011}VN, LE\u{2013}K7M, LE_K7M_NN."), "Nina, Nina, Nina, Nina Muster, Muster.");
        assert_eq!(apply("LE-K7M-VNs Lösung, LE-K7Ms Arbeit"), "Ninas Lösung, Nina Musters Arbeit");
        assert_eq!(apply("Klasse KL-B3D: gut."), "Klasse INF 24a: gut.");
        assert_eq!(apply("Mail an le-k7m-em@anonym.invalid."), "Mail an nina@schule.ch.");
        assert_eq!(apply("Zeilenende LE-\nK7M-VN"), "Zeilenende Nina");
    }

    #[test]
    fn only_whole_codes() {
        // D4: fremde Endungen gehören nicht zum Code
        assert_eq!(apply("LE-K7M-Note"), "Nina Muster-Note");
        assert_eq!(apply("Feedback_LE-K7M-V2"), "Feedback_Nina Muster-V2");
        assert_eq!(apply("XLE-K7M, LE-K7MN, LE-K7M-VN3, LE-K7N, LE K7M"), "XLE-K7M, LE-K7MN, LE-K7M-VN3, LE-K7N, LE K7M");
    }

    #[test]
    fn suspicious_finds_near_misses() {
        let s = suspicious("LE-K7N, LE K7M, LE-K7MN, le-7km, LE-K7M-VN3 – aber nicht: le man, Kleber, LE-");
        assert_eq!(s, ["LE-K7N", "LE K7M", "LE-K7MN", "le-7km", "LE-K7M-VN3"]);
    }
}
