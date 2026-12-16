//! Schlusskontrolle: öffnet jede erzeugte Datei neu und sucht nach Namen.
//!
//! Die Kontrolle ist bewusst unabhängig von der Ersetzung: Sie hat eigene
//! Zerleger für XML, ZIP, PDF, Text und Binärdaten und benutzt vom Rest nur
//! die Normalisierung `spelling::fold` (Gross-/Kleinschreibung, Akzente,
//! Umlaute). Würde sie die Textzerlegung der Ersetzung wiederverwenden,
//! übersähe sie dieselben Fehler.
//!
//! - XML-Teile werden in zwei Sichten geprüft: Tags durch Leerzeichen ersetzt
//!   und Tags ersatzlos entfernt (ein Name über mehrere Runs). Attributwerte
//!   ebenfalls.
//! - PDF: Seitentext, alle Zeichenketten in Objekten, alle Streams.
//! - Binärteile (Bilder, OLE): Namen ab fünf Zeichen als UTF-8, Windows-1252
//!   und UTF-16.
//! - Datei-, Ordner- und ZIP-Eintragsnamen, eingebettete Dateien.
//! - Metadaten: Felder, die Nema leert oder neutralisiert, müssen fehlen, leer
//!   oder neutral sein, egal ob ein Name aus der Liste darin steht (A16).
//!
//! Zwei Stufen: ein ganzes Wort ist ein **Fund**, ein Name ab fünf Zeichen
//! mitten im Wort («NinaMuster», «nmuster») ein **Verdacht**.
//!
//! Ergebnisse enthalten den gefundenen Text nur im Arbeitsspeicher, für die
//! Anzeige. Sie sind absichtlich nicht serialisierbar und kommen nie ins
//! Protokoll.

use crate::project::ProjectVault;
use crate::spelling::fold;
use regex::bytes::{Regex as BytesRegex, RegexBuilder as BytesRegexBuilder};
use regex::{Regex, RegexBuilder};
use std::io::Read;
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Name mitten im Wort, ab fünf Zeichen
    Verdacht,
    /// Name als ganzes Wort, oder ein Metadatenfeld, das nicht neutral ist
    Fund,
}

impl Level {
    pub fn as_str(&self) -> &'static str {
        match self {
            Level::Fund => "Fund",
            Level::Verdacht => "Verdacht",
        }
    }
}

/// Ein Fund der Schlusskontrolle. Enthält Klartext: nie protokollieren.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Datei, relativ zum geprüften Ordner
    pub file: PathBuf,
    /// Stelle in der Datei, z.B. «word/header1.xml», «Seite 2», «Zeile 4», «Dateiname»
    pub location: String,
    pub level: Level,
    /// Gefundener Name oder beanstandetes Metadatenfeld (nur zur Anzeige)
    pub what: String,
}

/// Wonach gesucht wird.
pub struct Needles {
    /// gefaltet (siehe `fold`), längste zuerst, mit Originaltext
    items: Vec<(String, String)>,
    text_re: Option<Regex>,
    binary_re: Option<BytesRegex>,
}

/// Kürzeste Länge (Zeichen), ab der ein Name mitten im Wort und in
/// Binärdaten gesucht wird.
const MIN_INNER: usize = 5;

/// Gefaltet ohne Umlaut-Umschreibung: «Müller» → «muller» (die Ersetzung
/// findet auch den Vokal ohne Punkte).
fn fold_bare(s: &str) -> String {
    let stripped: String = s.nfd().filter(|c| !('\u{300}'..='\u{36F}').contains(c)).collect();
    fold(&stripped)
}

impl Needles {
    /// Alle Namen, Namensteile, E-Mail-Adressen, E-Mail-Teile und
    /// Matrikelnummern der Personen eines Projekts, auch mehrdeutige.
    pub fn from_vault(vault: &ProjectVault) -> Self {
        let mut texts = Vec::new();
        for p in &vault.persons {
            texts.extend(p.identifiers());
            for part in [&p.first_name, &p.last_name] {
                texts.extend(crate::person::name_parts(part));
            }
        }
        Self::new(texts)
    }

    pub fn new(texts: impl IntoIterator<Item = String>) -> Self {
        let mut items: Vec<(String, String)> = Vec::new();
        for t in texts {
            let t = t.trim().to_string();
            if t.is_empty() {
                continue;
            }
            for f in [fold(&t), fold_bare(&t)] {
                if !f.is_empty() && !items.iter().any(|(x, _)| *x == f) {
                    items.push((f, t.clone()));
                }
            }
        }
        items.sort_by_key(|(f, _)| std::cmp::Reverse(f.len()));
        let text_re = (!items.is_empty()).then(|| {
            let pat = items.iter().map(|(f, _)| regex::escape(f)).collect::<Vec<_>>().join("|");
            RegexBuilder::new(&pat).size_limit(256 << 20).build().expect("gültiges Muster")
        });
        let binary_re = binary_regex(&items);
        Self { items, text_re, binary_re }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    fn original(&self, folded: &str) -> String {
        self.items.iter().find(|(f, _)| f == folded).map_or_else(|| folded.to_string(), |(_, o)| o.clone())
    }

    /// Treffer in einem Text: (Stufe, Name, Zeile ab 1).
    fn search_text(&self, text: &str) -> Vec<(Level, String, usize)> {
        let mut out = Vec::new();
        let Some(re) = &self.text_re else { return out };
        let hay = fold(text);
        let mut pos = 0;
        while pos <= hay.len() {
            let Some(m) = re.find_at(&hay, pos) else { break };
            let needle = m.as_str();
            let before = hay[..m.start()].chars().next_back();
            let mut after = hay[m.end()..].chars();
            let next = after.next();
            let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
            // angehängtes Genitiv-s gehört noch zum Namen
            let right_ok = !word(next) || (next == Some('s') && !word(after.next()));
            let whole = !word(before) && right_ok;
            let digits_only = needle.chars().all(|c| c.is_ascii_digit() || c == '-' || c == '.');
            let level = if whole {
                Some(Level::Fund)
            } else if needle.chars().count() >= MIN_INNER && !digits_only {
                Some(Level::Verdacht)
            } else {
                None
            };
            match level {
                Some(l) => {
                    out.push((l, self.original(needle), hay[..m.start()].matches('\n').count() + 1));
                    pos = m.end();
                }
                None => pos = m.start() + hay[m.start()..].chars().next().map_or(1, char::len_utf8),
            }
        }
        out
    }

    /// Treffer in Binärdaten (nur Namen ab fünf Zeichen).
    fn search_binary(&self, data: &[u8]) -> Vec<(Level, String)> {
        let mut out = Vec::new();
        let Some(re) = &self.binary_re else { return out };
        for m in re.find_iter(data) {
            let len = m.end() - m.start();
            let zeros = m.as_bytes().iter().filter(|&&b| b == 0).count();
            let utf16 = zeros * 2 + 1 >= len;
            let alnum = |i: Option<usize>| i.and_then(|i| data.get(i)).is_some_and(|b| b.is_ascii_alphanumeric());
            // Nachbarzeichen: bei UTF-16 das Byte mit dem Buchstaben (LE: vorne, BE: hinten)
            let le = utf16 && m.as_bytes().first().is_some_and(|&b| b != 0);
            let (before, after) = if !utf16 {
                (m.start().checked_sub(1), Some(m.end()))
            } else if le {
                (m.start().checked_sub(2), Some(m.end()))
            } else {
                (m.start().checked_sub(1), Some(m.end() + 1))
            };
            let whole = !alnum(before) && !alnum(after);
            let printable: String = m.as_bytes().iter().filter(|b| **b != 0).map(|&b| char::from(b)).collect();
            out.push((if whole { Level::Fund } else { Level::Verdacht }, printable));
        }
        out
    }
}

/// Byte-Muster für Namen ab fünf Zeichen: UTF-8, Windows-1252, UTF-16LE/BE.
fn binary_regex(items: &[(String, String)]) -> Option<BytesRegex> {
    let mut alts: Vec<String> = Vec::new();
    let esc = |bytes: &[u8]| bytes.iter().map(|b| format!("\\x{b:02X}")).collect::<String>();
    let mut push = |s: &str| {
        if s.chars().count() < MIN_INNER || s.chars().all(|c| c.is_ascii_digit()) {
            return;
        }
        let utf8 = esc(s.as_bytes());
        if !alts.contains(&utf8) {
            alts.push(utf8);
        }
        if s.chars().all(|c| (c as u32) <= 0xFF) {
            let cp: Vec<u8> = s.chars().map(|c| c as u8).collect();
            let cp = esc(&cp);
            if !alts.contains(&cp) {
                alts.push(cp);
            }
        }
        let le: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
        alts.push(esc(&le));
        alts.push(esc(&be));
    };
    for (folded, original) in items {
        push(folded);
        push(original);
        push(&original.to_uppercase());
        // Grossbuchstabe am Anfang («Muster»)
        let mut c = original.chars();
        if let Some(first) = c.next() {
            push(&format!("{}{}", first.to_uppercase(), c.as_str().to_lowercase()));
        }
    }
    if alts.is_empty() {
        return None;
    }
    alts.sort_by_key(|a| std::cmp::Reverse(a.len()));
    alts.dedup();
    // (?i-u): ASCII ohne Rücksicht auf Gross-/Kleinschreibung
    BytesRegexBuilder::new(&format!("(?i-u)(?:{})", alts.join("|"))).size_limit(512 << 20).build().ok()
}

// ------------------------------------------------------------ Decoder (eigene)

/// Benannte Entitäten für Buchstaben: Buchstabe + Akzent.
fn named_entity(name: &str) -> Option<String> {
    let simple = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "shy" => "",
        "szlig" => "ss",
        "AElig" => "AE",
        "aelig" => "ae",
        "OElig" => "OE",
        "oelig" => "oe",
        _ => "",
    };
    if !simple.is_empty() || matches!(name, "shy") {
        return Some(simple.to_string());
    }
    let marks = [("uml", '\u{308}'), ("acute", '\u{301}'), ("grave", '\u{300}'), ("circ", '\u{302}'), ("tilde", '\u{303}'), ("cedil", '\u{327}'), ("ring", '\u{30A}'), ("caron", '\u{30C}'), ("slash", '\u{338}'), ("strok", '\u{335}')];
    let mut chars = name.chars();
    let base = chars.next().filter(char::is_ascii_alphabetic)?;
    let rest = chars.as_str();
    marks.iter().find(|(m, _)| *m == rest).map(|(_, mark)| format!("{base}{mark}"))
}

/// Entitäten (XML, HTML), JSON-Escapes und LaTeX-Akzente auflösen.
fn decode_all(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let b = s.as_bytes();
    while i < s.len() {
        let rest = &s[i..];
        if b[i] == b'&' {
            if let Some(semi) = rest[1..].find(';').filter(|&p| p > 0 && p <= 10) {
                let name = &rest[1..1 + semi];
                let decoded = if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(String::from)
                } else if let Some(dec) = name.strip_prefix('#') {
                    dec.parse().ok().and_then(char::from_u32).map(String::from)
                } else {
                    named_entity(name)
                };
                if let Some(d) = decoded {
                    out.push_str(&d);
                    i += semi + 2;
                    continue;
                }
            }
        }
        if b[i] == b'\\' {
            if let Some(hex) = rest.get(2..6).filter(|_| rest.starts_with("\\u")) {
                if let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                    out.push(c);
                    i += 6;
                    continue;
                }
            }
            // LaTeX: \"u \"{u} \'e \v{s} \ss
            let tex: &[(char, char)] = &[('"', '\u{308}'), ('\'', '\u{301}'), ('`', '\u{300}'), ('^', '\u{302}'), ('~', '\u{303}'), ('v', '\u{30C}'), ('c', '\u{327}')];
            let mut it = rest[1..].chars();
            if let Some(acc) = it.next() {
                if let Some((_, mark)) = tex.iter().find(|(a, _)| *a == acc) {
                    let after = it.as_str();
                    let (base, used) = match after.strip_prefix('{') {
                        Some(x) => (x.chars().next(), 3),
                        None => (after.chars().next().filter(|_| !matches!(acc, 'v' | 'c')), 1),
                    };
                    if let Some(base) = base.filter(char::is_ascii_alphabetic) {
                        out.push(base);
                        out.push(*mark);
                        i += 2 + used - 1 + base.len_utf8() + usize::from(used == 3);
                        continue;
                    }
                }
                if rest[1..].starts_with("ss") {
                    out.push_str("ss");
                    i += 3;
                    continue;
                }
            }
        }
        let c = rest.chars().next().expect("nicht leer");
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Zwei Sichten eines XML-Texts (Tags → Leerzeichen, Tags → nichts) und die
/// Attributwerte, je entschlüsselt.
fn xml_views(xml: &str) -> [String; 3] {
    let mut spaced = String::with_capacity(xml.len());
    let mut joined = String::with_capacity(xml.len());
    let mut attrs = String::new();
    let mut i = 0;
    let b = xml.as_bytes();
    while i < xml.len() {
        if b[i] == b'<' {
            let rest = &xml[i..];
            let end = if rest.starts_with("<!--") {
                // Kommentarinhalt ist Text
                let close = rest.find("-->").map_or(xml.len(), |e| i + e);
                for c in xml[(i + 4).min(close)..close].bytes() {
                    attrs.push(char::from(c));
                }
                attrs.push('\n');
                (close + 3).min(xml.len())
            } else if rest.starts_with("<![CDATA[") {
                let e = rest.find("]]>").map_or(xml.len(), |e| i + e);
                spaced.push_str(&xml[i + 9..e]);
                joined.push_str(&xml[i + 9..e]);
                (e + 3).min(xml.len())
            } else {
                // Tag bis zum schliessenden '>' ausserhalb von Anführungszeichen
                let mut j = i + 1;
                let mut quote = None;
                while j < xml.len() {
                    match (quote, b[j]) {
                        (Some(q), c) if c == q => {
                            quote = None;
                            attrs.push('\n');
                        }
                        (Some(_), c) => attrs.push(char::from(c)),
                        (None, b'"') | (None, b'\'') => quote = Some(b[j]),
                        (None, b'>') => break,
                        _ => {}
                    }
                    j += 1;
                }
                (j + 1).min(xml.len())
            };
            spaced.push(' ');
            i = end;
            continue;
        }
        let next = xml[i..].find('<').map_or(xml.len(), |p| i + p);
        spaced.push_str(&xml[i..next]);
        joined.push_str(&xml[i..next]);
        i = next;
    }
    // Attribut-Bytes wurden einzeln übernommen: als UTF-8 neu lesen
    let attrs = String::from_utf8_lossy(&attrs.chars().map(|c| c as u32 as u8).collect::<Vec<u8>>()).into_owned();
    [decode_all(&spaced), decode_all(&joined), decode_all(&attrs)]
}

// ------------------------------------------------------------ Prüfen

struct Ctx<'a> {
    needles: &'a Needles,
    out: Vec<Finding>,
    /// Statt Namen Stellen suchen, die wie ein Code aussehen (Rückweg)
    codes: bool,
}

impl Ctx<'_> {
    fn add(&mut self, file: &Path, location: impl Into<String>, level: Level, what: impl Into<String>) {
        let f = Finding { file: file.to_path_buf(), location: location.into(), level, what: what.into() };
        if !self.out.contains(&f) {
            self.out.push(f);
        }
    }

    /// `line_numbers`: Stelle mit «Zeile N»; `numbers`: auch reine Zahlen
    /// (Matrikelnummern) suchen, nicht in Attributen (dort sind Zahlen Masse).
    fn text(&mut self, file: &Path, location: &str, text: &str, line_numbers: bool, numbers: bool) {
        if self.codes {
            for what in crate::codes::suspicious(text) {
                self.add(file, location.to_string(), Level::Fund, what);
            }
            return;
        }
        // Excel verdoppelt Apostrophe in Blattnamen in Formeln («'D''Amico'!A1»)
        let undoubled = text.contains("''").then(|| text.replace("''", "'"));
        for t in std::iter::once(text).chain(undoubled.as_deref()) {
            for (level, what, line) in self.needles.search_text(t) {
                if !numbers && what.chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let loc = if line_numbers { format!("{location}Zeile {line}") } else { location.to_string() };
                self.add(file, loc, level, what);
            }
        }
    }

    fn binary(&mut self, file: &Path, location: &str, data: &[u8]) {
        if self.codes {
            return;
        }
        for (level, what) in self.needles.search_binary(data) {
            self.add(file, location, level, what);
        }
    }

    fn metadata(&mut self, file: &Path, location: &str, problem: impl Into<String>) {
        if self.codes {
            return;
        }
        self.add(file, location, Level::Fund, format!("Metadaten: {}", problem.into()));
    }
}

/// Prüft alle Dateien in `root` samt Unterordnern (auch Datei- und Ordnernamen).
pub fn check_folder(root: &Path, needles: &Needles) -> std::io::Result<Vec<Finding>> {
    let mut ctx = Ctx { needles, out: Vec::new(), codes: false };
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let path = e.path();
            let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type()?.is_dir() {
                ctx.text(&rel, "Ordnername", &name, false, true);
                stack.push(path);
            } else {
                ctx.text(&rel, "Dateiname", &name, false, true);
                let data = std::fs::read(&path)?;
                check_bytes(&mut ctx, &rel, &name, &data, "", 0);
            }
        }
    }
    ctx.out.sort_by(|a, b| a.file.cmp(&b.file).then(b.level.cmp(&a.level)).then(a.location.cmp(&b.location)));
    Ok(ctx.out)
}

/// Prüft eine einzelne Datei.
pub fn check_file(path: &Path, needles: &Needles) -> std::io::Result<Vec<Finding>> {
    let mut ctx = Ctx { needles, out: Vec::new(), codes: false };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let rel = PathBuf::from(&name);
    ctx.text(&rel, "Dateiname", &name, false, true);
    let data = std::fs::read(path)?;
    check_bytes(&mut ctx, &rel, &name, &data, "", 0);
    Ok(ctx.out)
}

/// Stellen in einer Datei (samt Dateiname), die wie ein Code aussehen, auch
/// fehlerhafte (siehe `codes::suspicious`): nach dem Rückweg das, was nicht
/// zurückgeholt wurde. Jeder Text einmal, in der Reihenfolge des Auftretens.
pub fn suspicious_codes(path: &Path) -> std::io::Result<Vec<String>> {
    let empty = Needles::new(Vec::<String>::new());
    let mut ctx = Ctx { needles: &empty, out: Vec::new(), codes: true };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let rel = PathBuf::from(&name);
    ctx.text(&rel, "Dateiname", &name, false, true);
    check_bytes(&mut ctx, &rel, &name, &std::fs::read(path)?, "", 0);
    let mut out: Vec<String> = Vec::new();
    for f in ctx.out {
        if !out.contains(&f.what) {
            out.push(f.what);
        }
    }
    Ok(out)
}

const MAX_DEPTH: u8 = 4;

fn ext_of(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// Prüft den Inhalt einer Datei (oder eines eingebetteten Teils).
fn check_bytes(ctx: &mut Ctx, file: &Path, name: &str, data: &[u8], prefix: &str, depth: u8) {
    let ext = ext_of(name);
    if data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06") {
        check_zip(ctx, file, data, prefix, depth);
    } else if data.starts_with(b"%PDF") || ext == "pdf" {
        check_pdf(ctx, file, data, prefix);
    } else if is_texty(&ext, data) {
        let (text, _) = crate::textfile::decode(data);
        let markup = text.trim_start().starts_with('<') || matches!(ext.as_str(), "xml" | "rels" | "vml" | "svg" | "html" | "htm" | "xhtml");
        if markup {
            let [spaced, joined, attrs] = xml_views(&text);
            ctx.text(file, prefix, &spaced, false, true);
            ctx.text(file, prefix, &joined, false, true);
            ctx.text(file, prefix, &attrs, false, false);
        } else {
            ctx.text(file, prefix, &text, true, true);
            ctx.text(file, prefix, &decode_all(&text), true, true);
        }
    } else {
        ctx.binary(file, if prefix.is_empty() { "Inhalt" } else { prefix }, data);
    }
}

fn is_texty(ext: &str, data: &[u8]) -> bool {
    if crate::formats::format_of(Path::new(&format!("x.{ext}"))).is_some_and(|f| matches!(f, crate::formats::Format::Text(_))) {
        return true;
    }
    matches!(ext, "xml" | "rels" | "vml" | "svg")
        || (!data.is_empty() && data.iter().take(4096).all(|&b| b != 0) && std::str::from_utf8(&data[..data.len().min(4096)]).is_ok())
}

fn check_zip(ctx: &mut Ctx, file: &Path, data: &[u8], prefix: &str, depth: u8) {
    if depth >= MAX_DEPTH {
        ctx.add(file, prefix.to_string(), Level::Verdacht, "zu tief verschachtelt, nicht geprüft");
        return;
    }
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(data)) else {
        ctx.binary(file, prefix, data);
        return;
    };
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let name = entry.name().to_string();
        if entry.is_dir() {
            continue;
        }
        let mut buf = Vec::new();
        if entry.take(crate::office::MAX_ENTRY_BYTES).read_to_end(&mut buf).is_err() {
            ctx.add(file, format!("{prefix}{name}"), Level::Verdacht, "nicht lesbar");
            continue;
        }
        let loc = format!("{prefix}{name}");
        ctx.text(file, &format!("{prefix}ZIP-Eintrag"), &name, false, true);
        check_metadata(ctx, file, &loc, &name, &buf);
        check_bytes(ctx, file, &name, &buf, &format!("{loc} › "), depth + 1);
    }
}

// ------------------------------------------------------------ Metadaten (A16)

fn is_neutral_person(v: &str) -> bool {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(?:|Autor \d+|A\d*|autor(?:-\d+)?|None|anonymisiert)$").expect("gültig")).is_match(v.trim())
}

/// Attribute (lokaler Name, Wert) aller Start-Tags mit dem lokalen Namen `tag`
/// (leer: alle Tags).
fn attrs_of<'a>(xml: &'a str, tag: &str) -> Vec<(&'a str, &'a str)> {
    static TAG: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static ATTR: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let tag_re = TAG.get_or_init(|| Regex::new(r"<([A-Za-z_][\w.:-]*)([^<>]*)>").expect("gültig"));
    let attr_re = ATTR.get_or_init(|| Regex::new(r#"([A-Za-z_][\w.:-]*)\s*=\s*"([^"]*)""#).expect("gültig"));
    let mut out = Vec::new();
    for c in tag_re.captures_iter(xml) {
        let name = c.get(1).map_or("", |m| m.as_str());
        if !tag.is_empty() && local(name) != tag {
            continue;
        }
        let body = c.get(2).map_or("", |m| m.as_str());
        for a in attr_re.captures_iter(body) {
            out.push((local(a.get(1).map_or("", |m| m.as_str())), a.get(2).map_or("", |m| m.as_str())));
        }
    }
    out
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Kindelemente mit Text eines Elements (lokale Namen).
fn child_elements(xml: &str) -> Vec<(String, String)> {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?s)<([A-Za-z_][\w.:-]*)(?:\s[^>]*)?>([^<]*)</([A-Za-z_][\w.:-]*)>").expect("gültig"));
    re.captures_iter(xml).map(|c| (c[1].to_string(), c[2].trim().to_string())).collect()
}

/// Felder, die Nema leert oder neutralisiert: fehlen, leer oder neutral?
fn check_metadata(ctx: &mut Ctx, file: &Path, loc: &str, name: &str, data: &[u8]) {
    let Ok(xml) = std::str::from_utf8(data) else { return };
    match name {
        "docProps/core.xml" => {
            for (tag, value) in child_elements(xml) {
                if !value.is_empty() {
                    ctx.metadata(file, loc, format!("{tag} ist nicht leer"));
                }
            }
        }
        "docProps/app.xml" => {
            for (tag, _) in child_elements(xml) {
                if tag != "Properties" && !crate::office::APP_XML_ALLOWED.contains(&tag.as_str()) {
                    ctx.metadata(file, loc, format!("{tag} vorhanden"));
                }
            }
        }
        "docProps/custom.xml" => ctx.metadata(file, loc, "eigene Dokumenteigenschaften vorhanden"),
        "meta.xml" => {
            for (tag, _) in child_elements(xml) {
                if !matches!(tag.as_str(), "office:meta" | "office:document-meta") && !crate::office::META_XML_ALLOWED.contains(&tag.as_str()) {
                    ctx.metadata(file, loc, format!("{tag} vorhanden"));
                }
            }
            for bad in ["<meta:template", "<meta:user-defined", "<meta:hyperlink-behaviour"] {
                if xml.contains(bad) {
                    ctx.metadata(file, loc, format!("{} vorhanden", &bad[1..]));
                }
            }
        }
        _ => {}
    }
    // Personenangaben in Attributen
    for (attr, value) in attrs_of(xml, "") {
        let person_attr = matches!(attr, "author" | "initials" | "userId" | "userName" | "providerId")
            || (attr == "displayName" && name.starts_with("xl/persons/"))
            || (attr == "name" && (name == "ppt/commentAuthors.xml" || name == "ppt/authors.xml"));
        if person_attr && !is_neutral_person(value) {
            ctx.metadata(file, loc, format!("{attr}=\"{value}\""));
        }
        let dated = name.starts_with("word/") || name.contains("omments");
        if dated && matches!(attr, "date" | "dateUtc" | "dT" | "dt" | "created") && !value.starts_with("2000-01-01") {
            ctx.metadata(file, loc, format!("Zeitstempel {attr}"));
        }
        if matches!(attr, "Target" | "href" | "url") && crate::office::is_local_path(value) && value != crate::office::REMOVED_PATH {
            ctx.metadata(file, loc, format!("lokaler Pfad in {attr}"));
        }
    }
    // Personenangaben in Elementen
    for (tag, value) in child_elements(xml) {
        let l = local(&tag);
        if matches!(l, "author" | "creator" | "creator-initials") && name != "docProps/core.xml" && !is_neutral_person(&value) {
            ctx.metadata(file, loc, format!("{tag}: {value}"));
        }
        if l == "date" && tag.starts_with("dc:") && name != "docProps/core.xml" && !value.starts_with("2000-01-01") {
            ctx.metadata(file, loc, "Zeitstempel dc:date");
        }
    }
    static BAD: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let bad = BAD.get_or_init(|| Regex::new(r"<(?:\w+:)?(docVars|attachedTemplate|mailMerge|absPath|presenceInfo)\b").expect("gültig"));
    for c in bad.captures_iter(xml) {
        ctx.metadata(file, loc, format!("{} vorhanden", &c[1]));
    }
    if name.starts_with("docProps/thumbnail") || name.starts_with("Thumbnails/") {
        ctx.metadata(file, loc, "Vorschaubild vorhanden");
    }
}

// ------------------------------------------------------------ PDF

fn check_pdf(ctx: &mut Ctx, file: &Path, data: &[u8], prefix: &str) {
    // Seitentext über PDFium (falls vorhanden)
    if let Ok(pdfium) = crate::pdf::pdfium_instance() {
        if let Ok(doc) = pdfium.load_pdf_from_byte_slice(data, None) {
            for (i, page) in doc.pages().iter().enumerate() {
                if let Ok(t) = page.text() {
                    ctx.text(file, &format!("{prefix}Seite {}", i + 1), &t.all(), false, true);
                }
            }
        }
    }
    let Ok(doc) = lopdf::Document::load_mem(data) else {
        ctx.binary(file, prefix, data);
        return;
    };
    let loc = format!("{prefix}PDF");
    if doc.trailer.has(b"Info") {
        ctx.metadata(file, &loc, "Info-Dictionary vorhanden");
    }
    for (id, obj) in &doc.objects {
        let oloc = format!("{prefix}PDF-Objekt {}", id.0);
        let dict = match obj {
            lopdf::Object::Dictionary(d) => Some(d),
            lopdf::Object::Stream(s) => Some(&s.dict),
            _ => None,
        };
        if let Some(d) = dict {
            if d.has(b"Metadata") {
                ctx.metadata(file, &oloc, "/Metadata vorhanden");
            }
            if d.has(b"EmbeddedFiles") || matches!(d.get(b"Type"), Ok(lopdf::Object::Name(n)) if n == b"EmbeddedFile") {
                ctx.metadata(file, &oloc, "Anhang vorhanden");
            }
            let annot = d.has(b"Rect") && d.has(b"Subtype") && !matches!(d.get(b"Subtype"), Ok(lopdf::Object::Name(n)) if n == b"Widget");
            if annot {
                if let Ok(lopdf::Object::String(t, _)) = d.get(b"T") {
                    let t = crate::pdf::decode_pdf_text(t);
                    if !is_neutral_person(&t) {
                        ctx.metadata(file, &oloc, format!("Kommentarautor {t}"));
                    }
                }
            }
        }
        let mut strings = Vec::new();
        collect_strings(obj, &mut strings);
        for s in strings {
            ctx.text(file, &oloc, &crate::pdf::decode_pdf_text(&s), false, true);
        }
        if let lopdf::Object::Stream(s) = obj {
            let content = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
            let latin: String = content.iter().map(|&b| char::from(b)).collect();
            if latin.contains(" Tj") || latin.contains("TJ") || latin.starts_with('<') {
                ctx.text(file, &oloc, &latin, false, true);
            }
            ctx.binary(file, &oloc, &content);
        }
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

// ------------------------------------------------------------ Protokoll

/// Ersetzt jeden Pfadteil, in dem ein Name steht, durch «(Name entfernt)».
/// Für Protokolleinträge: dort darf kein Klartext stehen.
pub fn redact_path(path: &str, needles: &Needles) -> String {
    path.split('/')
        .map(|part| if needles.search_text(part).is_empty() { part.to_string() } else { "(Name entfernt)".to_string() })
        .collect::<Vec<_>>()
        .join("/")
}

/// Wie `redact_path`, für freien Text (Bezeichnungen).
pub fn redact_text(text: &str, needles: &Needles) -> String {
    if needles.search_text(text).is_empty() {
        text.to_string()
    } else {
        "(Bezeichnung enthält einen Namen)".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn needles() -> Needles {
        Needles::new(["Nina Muster", "Nina", "Muster", "Muster, Nina", "nina.muster@schule.ch", "nina.muster", "Hodžić", "123456"].map(String::from))
    }

    fn levels(text: &str) -> Vec<(Level, String)> {
        needles().search_text(text).into_iter().map(|(l, w, _)| (l, w)).collect()
    }

    #[test]
    fn whole_words_and_inner() {
        assert_eq!(levels("Abgabe von NINA."), vec![(Level::Fund, "Nina".into())]);
        assert_eq!(levels("Ninas Heft"), vec![(Level::Fund, "Nina".into())]);
        assert_eq!(levels("Mustermann"), vec![(Level::Verdacht, "Muster".into())]);
        assert_eq!(levels("nmuster"), vec![(Level::Verdacht, "Muster".into())]);
        // kurze Namen mitten im Wort: kein Fund (Ninon, Ninabach …)
        assert!(levels("Ninabach").is_empty());
        assert!(levels("LE-K7M und le-k7m-em@anonym.invalid").is_empty());
        assert_eq!(levels("Hodzic"), vec![(Level::Fund, "Hodžić".into())]);
        // Zahlen mitten in Zahlen sind kein Verdacht
        assert!(levels("x1234567").is_empty());
    }

    #[test]
    fn decoders_and_xml_views() {
        assert_eq!(fold(&decode_all("M&uuml;ller M\\\"uller M&#252;ller")), "mueller mueller mueller");
        let [spaced, joined, attrs] = xml_views(r#"<w:p><w:r><w:t>Ni</w:t></w:r><w:r><w:t>na</w:t></w:r><w:tab/><w:t>Mu</w:t><w:t>ster</w:t><x a="Nina Muster"/></w:p>"#);
        assert!(!spaced.contains("Nina"));
        assert!(joined.contains("NinaMuster"), "{joined}");
        assert!(attrs.contains("Nina Muster"), "{attrs}");
    }

    #[test]
    fn binary_encodings() {
        let n = needles();
        let utf16: Vec<u8> = "xx Muster yy".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(!n.search_binary(&utf16).is_empty());
        assert!(!n.search_binary(b"\x00\x01MUSTER\x00").is_empty());
        assert!(n.search_binary(b"\x00\x01Nina\x00").is_empty(), "unter fünf Zeichen nicht binär");
    }

    #[test]
    fn redaction() {
        let n = needles();
        assert_eq!(redact_path("LE-K7M/Nina_Abgabe_anonym.docx", &n), "LE-K7M/(Name entfernt)");
        assert_eq!(redact_text("Modul 319", &n), "Modul 319");
    }
}
