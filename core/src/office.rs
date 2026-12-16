//! Excel (.xlsx), PowerPoint (.pptx) und OpenDocument (.odt/.ods/.odp).
//!
//! Alle drei sind ZIP-Archive aus XML-Teilen. Jeder XML-Teil wird zerlegt in
//! - Absätze (`<a:p>`, `<si>`, `<text:p>` …), deren Text-Runs zusammen
//!   durchsucht werden, weil ein Name über mehrere Runs verteilt sein kann,
//! - alle übrigen Textknoten und
//! - alle Attributwerte: Blattnamen, Alt-Texte von Bildern, Kommentar-Autoren,
//!   Hyperlinks (mailto:…), Pivot-Caches.
//!
//! Metadaten (Autor, zuletzt geändert von …) werden geleert, Vorschaubilder
//! (zeigen die erste Seite mit Namen) entfernt.
//!
//! Excel: Zahlenzellen bleiben unangetastet (sonst wäre die Datei kaputt).
//! Steht in einer Zahlenzelle genau eine Matrikelnummer, wird die Zelle zu
//! einer Textzelle mit dem Pseudonym.

use crate::formats::{FileStats, Options};
use crate::fuzzy::{find_fuzzy, FuzzyHit, DEFAULT_THRESHOLD};
use crate::matcher::{build_matcher, Matcher};
use crate::textview::{self, Decode, Hits, Seg};
use regex::Regex;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::OnceLock;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeKind {
    /// Word (.docx): wird über `docx` aufgerufen (Änderungsverfolgung, Autoren)
    Docx,
    Xlsx,
    Pptx,
    /// OpenDocument: Text, Tabelle, Präsentation
    Odf,
}

/// Wie ein XML-Teil zerlegt wird.
pub(crate) struct XmlCfg {
    /// Absatz-Elemente: Text darin wird zusammenhängend durchsucht.
    pub para: &'static [&'static str],
    /// Text-Elemente innerhalb eines Absatzes (leer: jeder Textknoten).
    pub text: &'static [&'static str],
    /// Textknoten durchsuchen (sonst nur Attribute)
    pub text_nodes: bool,
    /// Attribute durchsuchen
    pub attrs: bool,
    /// Nur diese Attribute (leer: alle ausser `skip_attrs` und xmlns)
    pub only_attrs: &'static [&'static str],
    pub skip_attrs: &'static [&'static str],
    /// Excel-Tabellenblatt: `<v>` nur in Formel-Textzellen (t="str") durchsuchen
    pub xlsx_cells: bool,
}

/// Word: Absätze `w:p` (verschachtelt in Textfeldern), dazu DrawingML-Absätze
/// in Diagrammen und SmartArt. Alle übrigen Textknoten (Feldcodes, Diagramm-
/// Caches, customXml) und Attribute werden einzeln durchsucht.
const DOCX: XmlCfg = XmlCfg {
    para: &["w:p", "a:p"],
    text: &["w:t", "a:t"],
    text_nodes: true,
    attrs: true,
    only_attrs: &[],
    skip_attrs: &[],
    xlsx_cells: false,
};

const PPTX: XmlCfg = XmlCfg {
    para: &["a:p"],
    text: &["a:t"],
    text_nodes: true,
    attrs: true,
    only_attrs: &[],
    skip_attrs: &[],
    xlsx_cells: false,
};

const XLSX: XmlCfg = XmlCfg {
    para: &["si", "is", "text", "a:p"],
    text: &["t", "a:t"],
    text_nodes: true,
    attrs: true,
    only_attrs: &[],
    skip_attrs: &[],
    xlsx_cells: false,
};

const ODF: XmlCfg = XmlCfg {
    para: &["text:p", "text:h"],
    text: &[],
    text_nodes: true,
    attrs: true,
    only_attrs: &[],
    // Zahlen-/Datumswerte von Zellen: ein Pseudonym dort machte die Datei kaputt
    skip_attrs: &["office:value", "office:date-value", "office:time-value", "office:boolean-value"],
    xlsx_cells: false,
};

/// Elemente, die innerhalb eines Absatzes als Wortgrenze zählen
/// (Word: Tabulator, Zeilenumbruch, Wagenrücklauf, absoluter Tabulator).
const SPACE_ELEMENTS: [&str; 6] = ["s", "tab", "br", "line-break", "cr", "ptab"];
/// Elemente, die als Bindestrich zählen (Words geschützter Bindestrich).
/// `w:softHyphen` zählt als nichts und braucht darum keinen Eintrag.
const HYPHEN_ELEMENTS: [&str; 1] = ["noBreakHyphen"];

/// Reine Zahl («12», «-3.5», «1.71E-2»)? In Attributen und Strukturwerten sind
/// das IDs, Indizes, Koordinaten oder Zähler: eine gleichlautende
/// Matrikelnummer dort zu ersetzen, machte die Datei kaputt. Excel schreibt
/// Diagramm-Layouts in Exponentialschreibweise.
fn is_number(s: &str) -> bool {
    fn unsigned(s: &str, dot: bool) -> bool {
        !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || (dot && c == '.')) && s.chars().any(|c| c.is_ascii_digit())
    }
    let s = s.trim();
    let s = s.strip_prefix(['-', '+']).unwrap_or(s);
    match s.split_once(['e', 'E']) {
        Some((mant, exp)) => unsigned(mant, true) && unsigned(exp.strip_prefix(['-', '+']).unwrap_or(exp), false),
        None => unsigned(s, true),
    }
}

/// Attribute, deren Wert sichtbarer Text ist (Blattname, Alt-Text) — dort
/// wird auch eine reine Zahl ersetzt.
const TEXT_ATTRS: [&str; 4] = ["name", "descr", "title", "displayName"];

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Passt `name` auf einen Eintrag? Einträge ohne Präfix vergleichen den lokalen
/// Namen (Excel-Dateien aus manchen Programmen schreiben `<x:si>`).
fn name_in(name: &str, list: &[&str]) -> bool {
    list.iter().any(|n| *n == name || (!n.contains(':') && local(name) == *n))
}

/// Zerlegt einen XML-Teil in Suchgruppen (siehe Moduldoku).
pub(crate) fn xml_groups(xml: &str, cfg: &XmlCfg) -> Vec<Vec<Seg>> {
    let b = xml.as_bytes();
    let len = b.len();
    let mut out: Vec<Vec<Seg>> = Vec::new();
    let mut stack: Vec<&str> = Vec::new();
    // offene Absätze: (Stapeltiefe, Abschnitte)
    let mut paras: Vec<(usize, Vec<Seg>)> = Vec::new();
    let mut cell_is_str = false;
    let find = |from: usize, pat: &str| xml[from..].find(pat).map_or(len, |e| from + e);

    let mut i = 0;
    while i < len {
        if b[i] != b'<' {
            // Textknoten
            let end = find(i, "<");
            let parent = stack.last().copied().unwrap_or("");
            let text = &xml[i..end];
            let skip_value = cfg.xlsx_cells && local(parent) == "v" && !cell_is_str;
            let visible = in_para_text(parent, text, cfg, &paras);
            // Zahlen ausserhalb von Fliesstext sind Strukturwerte (Seitenzahl, Diagramm-Cache …)
            let structural_number = !visible && is_number(text);
            if cfg.text_nodes && !skip_value && !structural_number && (!text.trim().is_empty() || visible) {
                push_text(&mut out, &mut paras, cfg, parent, Seg::new(i, end, Decode::Xml), text);
            }
            i = end;
            continue;
        }
        let rest = &xml[i..];
        if rest.starts_with("<!--") {
            let end = find(i + 4, "-->");
            if cfg.text_nodes && !xml[i + 4..end].trim().is_empty() {
                out.push(vec![Seg::new(i + 4, end, Decode::Raw)]);
            }
            i = (end + 3).min(len);
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let end = find(i + 9, "]]>");
            if cfg.text_nodes {
                let parent = stack.last().copied().unwrap_or("");
                push_text(&mut out, &mut paras, cfg, parent, Seg::new(i + 9, end, Decode::Raw), &xml[i + 9..end]);
            }
            i = (end + 3).min(len);
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            i = (find(i, ">") + 1).min(len);
            continue;
        }
        if rest.starts_with("</") {
            let gt = find(i, ">");
            let name = xml[i + 2..gt].trim();
            if let Some(pos) = stack.iter().rposition(|n| *n == name) {
                stack.truncate(pos);
            }
            while paras.last().is_some_and(|(d, _)| *d > stack.len()) {
                let (_, g) = paras.pop().expect("nicht leer");
                if !g.is_empty() {
                    out.push(g);
                }
            }
            i = (gt + 1).min(len);
            continue;
        }
        // Start-Tag
        let mut j = i + 1;
        while j < len && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
            j += 1;
        }
        let name = &xml[i + 1..j];
        let mut self_closing = false;
        let mut t_attr: Option<&str> = None;
        loop {
            while j < len && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= len {
                break;
            }
            if b[j] == b'>' {
                j += 1;
                break;
            }
            if xml[j..].starts_with("/>") {
                self_closing = true;
                j += 2;
                break;
            }
            let an_start = j;
            while j < len && b[j] != b'=' && !b[j].is_ascii_whitespace() && b[j] != b'>' && b[j] != b'/' {
                j += 1;
            }
            let attr = &xml[an_start..j];
            while j < len && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= len || b[j] != b'=' {
                if j < len && b[j] == b'/' && !xml[j..].starts_with("/>") {
                    j += 1;
                }
                if attr.is_empty() && j < len && b[j] != b'>' && b[j] != b'/' {
                    j += 1; // unbekanntes Zeichen überspringen
                }
                continue;
            }
            j += 1;
            while j < len && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= len || (b[j] != b'"' && b[j] != b'\'') {
                continue;
            }
            let quote = b[j] as char;
            let vs = j + 1;
            let ve = xml[vs..].find(quote).map_or(len, |e| vs + e);
            if attr == "t" || local(attr) == "t" {
                t_attr = Some(&xml[vs..ve]);
            }
            let wanted = if cfg.only_attrs.is_empty() {
                cfg.attrs && !attr.starts_with("xmlns") && !cfg.skip_attrs.contains(&attr)
            } else {
                name_in(attr, cfg.only_attrs)
            };
            if wanted && vs < ve && !(is_number(&xml[vs..ve]) && !TEXT_ATTRS.contains(&local(attr))) {
                out.push(vec![Seg::new(vs, ve, Decode::Xml)]);
            }
            j = (ve + 1).min(len);
        }
        if cfg.xlsx_cells && local(name) == "c" {
            cell_is_str = t_attr == Some("str");
        }
        if let Some((_, group)) = paras.last_mut() {
            if cfg.text_nodes && SPACE_ELEMENTS.contains(&local(name)) {
                group.push(Seg::new(j, j, Decode::Space));
            } else if cfg.text_nodes && HYPHEN_ELEMENTS.contains(&local(name)) {
                group.push(Seg::new(j, j, Decode::Hyphen));
            }
        }
        if !self_closing {
            stack.push(name);
            if cfg.text_nodes && name_in(name, cfg.para) {
                paras.push((stack.len(), Vec::new()));
            }
        }
        i = j;
    }
    while let Some((_, g)) = paras.pop() {
        if !g.is_empty() {
            out.push(g);
        }
    }
    out
}

/// Gehört ein Textknoten zum Text des offenen Absatzes? Auch reine Leerzeichen
/// zählen (ein Run mit « » trennt Vor- und Nachname), Einrückungen nicht.
fn in_para_text(parent: &str, text: &str, cfg: &XmlCfg, paras: &[(usize, Vec<Seg>)]) -> bool {
    if paras.is_empty() || text.is_empty() {
        return false;
    }
    if cfg.text.is_empty() {
        !(text.trim().is_empty() && text.contains('\n'))
    } else {
        name_in(parent, cfg.text)
    }
}

fn push_text(out: &mut Vec<Vec<Seg>>, paras: &mut [(usize, Vec<Seg>)], cfg: &XmlCfg, parent: &str, seg: Seg, text: &str) {
    let joined = in_para_text(parent, text, cfg, paras);
    match paras.last_mut() {
        Some((_, group)) if joined => group.push(seg),
        _ if !text.trim().is_empty() => out.push(vec![seg]),
        _ => {}
    }
}

fn cfg_for(kind: OfficeKind) -> &'static XmlCfg {
    match kind {
        OfficeKind::Docx => &DOCX,
        OfficeKind::Xlsx => &XLSX,
        OfficeKind::Pptx => &PPTX,
        OfficeKind::Odf => &ODF,
    }
}

fn is_xml_part(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".xml") || n.ends_with(".rels") || n.ends_with(".vml") || n.ends_with(".svg")
}

/// Teile, die ganz wegfallen: Vorschaubilder und eigene Dokumenteigenschaften.
fn is_dropped(name: &str) -> bool {
    name.starts_with("docProps/thumbnail.") || name.starts_with("Thumbnails/") || name == "docProps/custom.xml"
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("gültiger Regex"))
}

/// Verweise auf entfernte Teile (Vorschaubild, eigene Eigenschaften) aus `_rels/.rels` streichen.
pub(crate) fn drop_removed_rels(xml: &str) -> String {
    static REL: OnceLock<Regex> = OnceLock::new();
    re(&REL, r#"<Relationship\b[^>]*Target="/?docProps/(thumbnail\.[a-z]+|custom\.xml)"[^>]*/>"#).replace_all(xml, "").into_owned()
}

/// Kommentarautoren einer Datei: jede Person bekommt eine Nummer, damit
/// Kommentare verschiedener Personen unterscheidbar bleiben («Autor 1»,
/// «Autor 2»). Gilt für alle Teile derselben Datei (Word verknüpft
/// `comments.xml` und `people.xml` über den Namen).
#[derive(Default)]
pub(crate) struct Authors(Vec<String>);

impl Authors {
    fn number(&mut self, name: &str) -> usize {
        let key = textview::unescape_xml(name).trim().to_lowercase();
        match self.0.iter().position(|a| *a == key) {
            Some(i) => i + 1,
            None => {
                self.0.push(key);
                self.0.len()
            }
        }
    }
    pub(crate) fn label(&mut self, name: &str) -> String {
        format!("Autor {}", self.number(name))
    }
}

/// Zeitstempel, die das Format verlangt, bekommen diesen neutralen Wert.
pub(crate) const NEUTRAL_DATE: &str = "2000-01-01T00:00:00Z";

const CORE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"></cp:coreProperties>"#;

/// Elemente aus `app.xml`, die bleiben dürfen (Name des Programms, sonst nichts).
pub(crate) const APP_XML_ALLOWED: [&str; 2] = ["Application", "AppVersion"];
/// Elemente aus `meta.xml`, die bleiben dürfen.
pub(crate) const META_XML_ALLOWED: [&str; 1] = ["meta:generator"];

/// Inhalt eines einfachen Elements (ohne Kinder), falls vorhanden.
fn simple_element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let close = xml[open..].find(&format!("</{tag}>"))?;
    let v = &xml[open..open + close];
    (!v.contains('<')).then_some(v)
}

/// `app.xml` neu: nur das Programm.
fn rewrite_app_xml(xml: &str) -> String {
    let mut out = String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes">"#);
    for tag in APP_XML_ALLOWED {
        if let Some(v) = simple_element(xml, tag) {
            out.push_str(&format!("<{tag}>{v}</{tag}>"));
        }
    }
    out.push_str("</Properties>");
    out
}

/// `meta.xml` neu: nur das Programm, die ODF-Version bleibt.
fn rewrite_meta_xml(xml: &str) -> String {
    static VERSION: OnceLock<Regex> = OnceLock::new();
    let version = re(&VERSION, r#"office:version="([^"]*)""#).captures(xml).map_or("1.2".to_string(), |c| c[1].to_string());
    let mut out = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-meta xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0" office:version="{version}"><office:meta>"#
    );
    for tag in META_XML_ALLOWED {
        if let Some(v) = simple_element(xml, tag) {
            out.push_str(&format!("<{tag}>{v}</{tag}>"));
        }
    }
    out.push_str("</office:meta></office:document-meta>");
    out
}

/// Ersetzt in jedem Start-Tag, das `name_attr` trägt, die Personenangaben:
/// `name_attr` → «Autor N», `initials_attr` → «AN», `id_attrs` → «autor-N»,
/// `provider_attrs` → «None»; `drop_attrs` (Zeitstempel) fallen weg.
struct PersonAttrs<'a> {
    name_attr: &'a str,
    initials_attr: &'a [&'a str],
    id_attrs: &'a [&'a str],
    provider_attrs: &'a [&'a str],
    drop_attrs: &'a [&'a str],
    neutral_date_attrs: &'a [&'a str],
}

fn neutralize_people(xml: &str, cfg: &PersonAttrs, authors: &mut Authors) -> String {
    static TAG: OnceLock<Regex> = OnceLock::new();
    static ATTR: OnceLock<Regex> = OnceLock::new();
    let tag_re = re(&TAG, r"<[A-Za-z_][^<>]*>");
    let attr_re = re(&ATTR, r#"\s([A-Za-z_][\w.:-]*)\s*=\s*"([^"]*)""#);
    tag_re
        .replace_all(xml, |c: &regex::Captures| {
            let tag = &c[0];
            let attrs: Vec<(String, String)> = attr_re.captures_iter(tag).map(|a| (a[1].to_string(), a[2].to_string())).collect();
            let name = attrs.iter().find(|(k, _)| k == cfg.name_attr).map(|(_, v)| v.clone());
            let has_drop = attrs.iter().any(|(k, _)| cfg.drop_attrs.contains(&k.as_str()) || cfg.neutral_date_attrs.contains(&k.as_str()));
            if name.is_none() && !has_drop {
                return tag.to_string();
            }
            let n = name.as_deref().map(|v| authors.number(v));
            attr_re
                .replace_all(tag, |a: &regex::Captures| {
                    let k = &a[1];
                    let v = if k == cfg.name_attr {
                        format!("Autor {}", n.unwrap_or(0))
                    } else if cfg.initials_attr.contains(&k) {
                        n.map_or("A".into(), |n| format!("A{n}"))
                    } else if cfg.id_attrs.contains(&k) {
                        n.map_or("autor".into(), |n| format!("autor-{n}"))
                    } else if cfg.provider_attrs.contains(&k) {
                        "None".into()
                    } else if cfg.neutral_date_attrs.contains(&k) {
                        NEUTRAL_DATE.into()
                    } else if cfg.drop_attrs.contains(&k) {
                        return String::new();
                    } else {
                        return a[0].to_string();
                    };
                    format!(" {k}=\"{v}\"")
                })
                .into_owned()
        })
        .into_owned()
}

/// Inhalt von Elementen durch «Autor N» ersetzen (`<author>`, `<dc:creator>`).
fn neutralize_element_names(xml: &str, tag_local: &str, authors: &mut Authors) -> String {
    let re = Regex::new(&format!(r"(?s)<((?:\w+:)?{tag_local})(\s[^>]*)?>([^<]*)</((?:\w+:)?{tag_local})>")).expect("gültiger Regex");
    re.replace_all(xml, |c: &regex::Captures| {
        let attrs = c.get(2).map_or("", |m| m.as_str());
        format!("<{}{attrs}>{}</{}>", &c[1], authors.label(&c[3]), &c[4])
    })
    .into_owned()
}

/// Ganze Elemente entfernen (mit Inhalt oder selbstschliessend).
fn remove_elements(xml: &str, tags: &[&str]) -> String {
    let mut out = xml.to_string();
    for tag in tags {
        let re = Regex::new(&format!(r"(?s)<{tag}\b[^>]*?(?:/>|>.*?</{tag}>)")).expect("gültiger Regex");
        out = re.replace_all(&out, "").into_owned();
    }
    out
}

/// Metadaten bereinigen, bevor gesucht wird — unabhängig von der Namensliste:
/// Eigenschaften werden mit dem kleinsten gültigen Inhalt neu geschrieben,
/// Autoren, Initialen und Benutzerkennungen neutralisiert (A16).
fn sanitize_part(name: &str, xml: &str, kind: OfficeKind, authors: &mut Authors) -> String {
    match name {
        "docProps/core.xml" => return CORE_XML.to_string(),
        "docProps/app.xml" => return rewrite_app_xml(xml),
        "meta.xml" => return rewrite_meta_xml(xml),
        "_rels/.rels" => return drop_removed_rels(xml),
        "META-INF/manifest.xml" => {
            static THUMB: OnceLock<Regex> = OnceLock::new();
            return re(&THUMB, r#"<manifest:file-entry\b[^>]*manifest:full-path="Thumbnails/[^"]*"[^>]*/>"#).replace_all(xml, "").into_owned();
        }
        _ => {}
    }
    let mut out = xml.to_string();
    match kind {
        OfficeKind::Docx if name.starts_with("word/") => {
            out = crate::docx::accept_revisions(&out);
            let cfg = PersonAttrs {
                name_attr: "w:author",
                initials_attr: &["w:initials"],
                id_attrs: &[],
                provider_attrs: &[],
                drop_attrs: &["w:date", "w16cex:dateUtc"],
                neutral_date_attrs: &[],
            };
            out = neutralize_people(&out, &cfg, authors);
            if name == "word/people.xml" {
                out = neutralize_people(&out, &PersonAttrs { name_attr: "w15:author", ..cfg }, authors);
                out = remove_elements(&out, &["w15:presenceInfo"]);
            }
            if name == "word/settings.xml" {
                // Dokumentvariablen, Pfad zur Vorlage, Seriendruck-Datenquelle
                out = remove_elements(&out, &["w:docVars", "w:attachedTemplate", "w:mailMerge"]);
            }
            if name == "word/commentsExtensible.xml" {
                out = neutralize_people(&out, &PersonAttrs { name_attr: "-", ..cfg }, authors);
            }
        }
        OfficeKind::Xlsx => {
            if name == "xl/workbook.xml" {
                static ABS_PATH_BLOCK: OnceLock<Regex> = OnceLock::new();
                let block = re(
                    &ABS_PATH_BLOCK,
                    r#"(?s)<mc:AlternateContent\b[^>]*>\s*<mc:Choice\b[^>]*>\s*<(?:\w+:)?absPath\b[^>]*?(?:/>|>.*?</(?:\w+:)?absPath>)\s*</mc:Choice>\s*</mc:AlternateContent>"#,
                );
                out = block.replace_all(&out, "").into_owned();
                out = remove_elements(&out, &["x15ac:absPath"]);
                // Name dessen, der den Schreibschutz gesetzt hat
                static USER: OnceLock<Regex> = OnceLock::new();
                static SHARING: OnceLock<Regex> = OnceLock::new();
                let user = re(&USER, r#"\s(?:userName|algorithmName_userName)="[^"]*""#);
                out = re(&SHARING, r"<(?:\w+:)?fileSharing\b[^>]*>").replace_all(&out, |c: &regex::Captures| user.replace_all(&c[0], "").into_owned()).into_owned();
            }
            if name.starts_with("xl/persons/") {
                let cfg = PersonAttrs {
                    name_attr: "displayName",
                    initials_attr: &[],
                    id_attrs: &["userId"],
                    provider_attrs: &["providerId"],
                    drop_attrs: &[],
                    neutral_date_attrs: &[],
                };
                out = neutralize_people(&out, &cfg, authors);
            }
            if name.starts_with("xl/threadedComments/") {
                let cfg = PersonAttrs { name_attr: "-", initials_attr: &[], id_attrs: &[], provider_attrs: &[], drop_attrs: &["dT"], neutral_date_attrs: &[] };
                out = neutralize_people(&out, &cfg, authors);
            }
            if name.starts_with("xl/comments") {
                out = neutralize_element_names(&out, "author", authors);
            }
            if name.starts_with("xl/revisions/") {
                let cfg = PersonAttrs { name_attr: "userName", initials_attr: &[], id_attrs: &[], provider_attrs: &[], drop_attrs: &[], neutral_date_attrs: &["dateTime"] };
                out = neutralize_people(&out, &cfg, authors);
            }
        }
        OfficeKind::Pptx => {
            if name == "ppt/commentAuthors.xml" || name == "ppt/authors.xml" {
                let cfg = PersonAttrs {
                    name_attr: "name",
                    initials_attr: &["initials"],
                    id_attrs: &["userId"],
                    provider_attrs: &["providerId"],
                    drop_attrs: &[],
                    neutral_date_attrs: &[],
                };
                out = neutralize_people(&out, &cfg, authors);
            }
            if name.starts_with("ppt/comments/") {
                // klassisch: dt freiwillig; modern: created verlangt
                let cfg = PersonAttrs { name_attr: "-", initials_attr: &[], id_attrs: &[], provider_attrs: &[], drop_attrs: &["dt"], neutral_date_attrs: &["created"] };
                out = neutralize_people(&out, &cfg, authors);
            }
        }
        OfficeKind::Odf if name.ends_with(".xml") => {
            // Kommentare und Änderungsverfolgung: Autor, Initialen, Datum
            out = neutralize_element_names(&out, "creator", authors);
            // dc:date verlangt office:change-info: neutralisieren statt entfernen
            static DC_DATE: OnceLock<Regex> = OnceLock::new();
            out = re(&DC_DATE, r"(?s)<dc:date>[^<]*</dc:date>").replace_all(&out, "<dc:date>2000-01-01T00:00:00</dc:date>").into_owned();
            static INITIALS: OnceLock<Regex> = OnceLock::new();
            out = re(&INITIALS, r"(?s)<meta:creator-initials>[^<]*</meta:creator-initials>").replace_all(&out, "").into_owned();
            out = neutralize_local_paths(&out, "xlink:href");
        }
        _ => {}
    }
    out
}

/// Excel: Zahlenzelle, die genau eine Matrikelnummer enthält → Textzelle mit Pseudonym.
fn convert_numeric_ids(xml: &str, matcher: &Matcher, hits: &mut Hits) -> String {
    static CELL: OnceLock<Regex> = OnceLock::new();
    let cell = re(
        &CELL,
        r"<((?:[A-Za-z_][\w.-]*:)?)c(\s[^>]*?)?>\s*<(?:[A-Za-z_][\w.-]*:)?v>([^<]*)</(?:[A-Za-z_][\w.-]*:)?v>\s*</(?:[A-Za-z_][\w.-]*:)?c>",
    );
    static T_ATTR: OnceLock<Regex> = OnceLock::new();
    let t_attr = re(&T_ATTR, r#"\st="([^"]*)""#);
    cell.replace_all(xml, |c: &regex::Captures| {
        let whole = c[0].to_string();
        let prefix = &c[1];
        let attrs = c.get(2).map_or("", |m| m.as_str());
        if t_attr.captures(attrs).is_some_and(|t| &t[1] != "n") {
            return whole;
        }
        let value = c[3].trim();
        let found = matcher.find_all(value);
        match found.as_slice() {
            [f] if f.start == 0 && f.end == value.len() => {
                hits.add(&f.key);
                let attrs = t_attr.replace_all(attrs, "");
                let t = textview::escape_xml_attr(&f.repl);
                format!("<{prefix}c{attrs} t=\"inlineStr\"><{prefix}is><{prefix}t>{t}</{prefix}t></{prefix}is></{prefix}c>")
            }
            _ => whole,
        }
    })
    .into_owned()
}

/// OpenDocument-Tabelle: Zahlenzelle, deren Wert genau eine Matrikelnummer
/// ist → Textzelle (der Wert stünde sonst weiter im Attribut `office:value`;
/// den Text im Absatz ersetzt danach der normale Durchlauf).
fn convert_odf_numeric_ids(xml: &str, matcher: &Matcher) -> String {
    static CELL: OnceLock<Regex> = OnceLock::new();
    static VALUE: OnceLock<Regex> = OnceLock::new();
    static TYPE: OnceLock<Regex> = OnceLock::new();
    let cell = re(&CELL, r"<table:table-cell\b[^>]*>");
    let value = re(&VALUE, r#"\soffice:value="([^"]*)""#);
    let vtype = re(&TYPE, r#"((?:office|calcext):value-type)="float""#);
    cell.replace_all(xml, |c: &regex::Captures| {
        let tag = &c[0];
        let Some(v) = value.captures(tag) else { return tag.to_string() };
        let found = matcher.find_all(&v[1]);
        match found.as_slice() {
            [f] if f.start == 0 && f.end == v[1].len() && vtype.is_match(tag) => {
                let tag = value.replace(tag, "");
                vtype.replace_all(&tag, "$1=\"string\"").into_owned()
            }
            _ => tag.to_string(),
        }
    })
    .into_owned()
}

/// Was ein Teil ausser dem Matcher braucht.
struct PartCtx<'a> {
    /// Matcher mit Codes in der Form für Bezeichner (`LE_K7M_VN`)
    ident: &'a Matcher,
    /// Namenspaare für Tabellenzeilen
    pairs: &'a [crate::mapping::Pair],
    /// Excel: Texte aus `sharedStrings.xml`
    shared: &'a [String],
    /// Excel auf dem Rückweg: Blatt-, Tabellen- und definierte Namen (C4)
    back: Option<(&'a crate::xlnames::Names, &'a crate::xlnames::Restorer<'a>)>,
}

/// Ersetzt mit der Form für Bezeichner, wo ein Bindestrich ungültig wäre (D2,
/// D3): Formeln (`<f>`, `<c:f>`), Tabellennamen, Pivot-Quellen. Blattnamen
/// und definierte Namen stehen in `xl/workbook.xml`, das ganz so übersetzt wird.
fn replace_identifiers(xml: &str, ident: &Matcher, hits: &mut Hits) -> String {
    static F: OnceLock<Regex> = OnceLock::new();
    static TAG: OnceLock<Regex> = OnceLock::new();
    static ATTR: OnceLock<Regex> = OnceLock::new();
    let f = re(&F, r"<((?:[A-Za-z_][\w.-]*:)?)f\b[^>/]*>([^<]+)</(?:[A-Za-z_][\w.-]*:)?f>");
    let tag = re(&TAG, r"<(?:[A-Za-z_][\w.-]*:)?(?:table|worksheetSource)\b[^>]*>");
    let attr = re(&ATTR, r#"\s(?:name|displayName|sheet)="([^"]*)""#);
    // Formeln Bezug für Bezug: Blattnamen in Anführungszeichen mit
    // verdoppelten Apostrophen («'Zoé D''Amico'!B1») erst entschlüsseln
    let xml = &f
        .replace_all(xml, |c: &regex::Captures| {
            let whole = &c[0];
            let content = &c[2];
            let new = crate::xlnames::anonymize_formula(&textview::unescape_xml(content), ident, hits);
            let start = c.get(2).expect("Gruppe 2").start() - c.get(0).expect("Gruppe 0").start();
            format!("{}{}{}", &whole[..start], crate::xlnames::escape_text(&new), &whole[start + content.len()..])
        })
        .into_owned();
    let mut groups: Vec<Vec<Seg>> = Vec::new();
    for t in tag.find_iter(xml) {
        for a in attr.captures_iter(t.as_str()) {
            let m = a.get(1).expect("Gruppe 1");
            groups.push(vec![Seg::new(t.start() + m.start(), t.start() + m.end(), Decode::Xml)]);
        }
    }
    groups.sort_by_key(|g| g[0].start);
    textview::replace_groups(xml, &groups, ident, &textview::escape_xml_attr, hits).unwrap_or_else(|| xml.clone())
}

/// Ersetzt in einem XML-Teil. None, wenn sich nichts geändert hat.
fn transform_part(name: &str, xml: &str, kind: OfficeKind, matcher: &Matcher, ctx: &PartCtx, hits: &mut Hits, authors: &mut Authors) -> Option<String> {
    let mut cur = sanitize_part(name, xml, kind, authors);
    if name.to_ascii_lowercase().ends_with(".rels") {
        cur = replace_external_targets(&cur, matcher, hits);
        return (cur != xml).then_some(cur);
    }
    // Teilnamen im Paket: eine Änderung dort machte die Datei kaputt
    if name == "[Content_Types].xml" || name == "META-INF/manifest.xml" {
        return (cur != xml).then_some(cur);
    }
    // Excel zurück: Formeln und Namen vor der allgemeinen Ersetzung schützen
    let mut slots = Vec::new();
    if let (OfficeKind::Xlsx, Some((names, restorer))) = (kind, ctx.back) {
        let (masked, s) = names.mask(&cur, restorer);
        cur = masked;
        slots = s;
    }
    let sheet = kind == OfficeKind::Xlsx && name.starts_with("xl/worksheets/");
    if sheet && ctx.back.is_none() {
        cur = crate::tables::xlsx_rows(&cur, ctx.shared, ctx.pairs, hits);
        cur = convert_numeric_ids(&cur, matcher, hits);
    }
    if kind == OfficeKind::Odf && name.ends_with("content.xml") {
        cur = crate::tables::ods_rows(&cur, ctx.pairs, hits);
        cur = convert_odf_numeric_ids(&cur, matcher);
    }
    if ctx.back.is_none() && (kind == OfficeKind::Xlsx || name.contains("/charts/")) {
        cur = replace_identifiers(&cur, ctx.ident, hits);
    }
    // Blattnamen und definierte Namen: ganzer Teil in der Form für Bezeichner
    let matcher = if kind == OfficeKind::Xlsx && name == "xl/workbook.xml" && ctx.back.is_none() { ctx.ident } else { matcher };
    let base = cfg_for(kind);
    let cfg = XmlCfg { xlsx_cells: sheet, ..*base };
    if let Some(new) = textview::replace_groups(&cur, &xml_groups(&cur, &cfg), matcher, &textview::escape_xml_attr, hits) {
        cur = new;
    }
    if !slots.is_empty() {
        cur = crate::xlnames::unmask(&cur, &slots);
    }
    (cur != xml).then_some(cur)
}

const LINK_TARGETS: XmlCfg = XmlCfg {
    para: &[],
    text: &[],
    text_nodes: false,
    attrs: true,
    only_attrs: &["Target"],
    skip_attrs: &[],
    xlsx_cells: false,
};

/// Beziehungen: nur externe Ziele übersetzen (mailto:, Pfade mit Benutzernamen).
/// Interne Ziele zeigen auf Teile im Paket; geänderte Namen dort machten die
/// Datei kaputt.
pub(crate) fn replace_external_targets(xml: &str, matcher: &Matcher, hits: &mut Hits) -> String {
    static REL: OnceLock<Regex> = OnceLock::new();
    re(&REL, r"<(?:\w+:)?Relationship\b[^>]*>")
        .replace_all(xml, |c: &regex::Captures| {
            let tag = &c[0];
            if !tag.contains(r#"TargetMode="External""#) {
                return tag.to_string();
            }
            // lokale Pfade (Vorlage, verknüpfte Dateien) verraten den Benutzernamen
            let tag = neutralize_local_paths(tag, "Target");
            let tag = tag.as_str();
            textview::replace_groups(tag, &xml_groups(tag, &LINK_TARGETS), matcher, &textview::escape_xml_attr, hits).unwrap_or_else(|| tag.to_string())
        })
        .into_owned()
}

/// Ein Verweis auf eine lokale Datei («file:», «C:\», «\\server», «/home»)?
pub(crate) fn is_local_path(v: &str) -> bool {
    let v = textview::unescape_xml(v);
    let b = v.as_bytes();
    v.to_ascii_lowercase().starts_with("file:")
        || v.starts_with("\\\\")
        || v.starts_with('/')
        || (b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
}

/// Neutraler Ersatz für entfernte lokale Pfade.
pub(crate) const REMOVED_PATH: &str = "file:///entfernt";

/// Lokale Pfade im Attribut `attr` durch `REMOVED_PATH` ersetzen.
fn neutralize_local_paths(xml: &str, attr: &str) -> String {
    let re = Regex::new(&format!(r#"(\s{}\s*=\s*")([^"]*)(")"#, regex::escape(attr))).expect("gültiger Regex");
    re.replace_all(xml, |c: &regex::Captures| {
        if is_local_path(&c[2]) {
            format!("{}{REMOVED_PATH}{}", &c[1], &c[3])
        } else {
            c[0].to_string()
        }
    })
    .into_owned()
}

/// Grösste entpackte Grösse eines Teils (Schutz vor ZIP-Bomben).
pub(crate) const MAX_ENTRY_BYTES: u64 = 512 << 20;
/// Grösste entpackte Gesamtgrösse eines Archivs.
pub(crate) const MAX_TOTAL_BYTES: u64 = 2 << 30;

/// Schreibt ein ZIP neu: `f(name, bytes)` liefert den neuen Inhalt, None = Teil weglassen.
/// Die Kompression je Eintrag bleibt (ODF verlangt `mimetype` unkomprimiert an erster Stelle).
pub(crate) fn rewrite_zip(
    input: &Path,
    output: &Path,
    mut f: impl FnMut(&str, Vec<u8>) -> Result<Option<Vec<u8>>, crate::formats::FormatError>,
) -> Result<(), crate::formats::FormatError> {
    let mut archive = ZipArchive::new(std::fs::File::open(input)?)?;
    let mut writer = ZipWriter::new(std::fs::File::create(output)?);
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let method = if entry.compression() == CompressionMethod::Stored { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let buf = read_limited(entry, &mut total)?;
        if let Some(new) = f(&name, buf)? {
            writer.start_file(name, SimpleFileOptions::default().compression_method(method))?;
            writer.write_all(&new)?;
        }
    }
    writer.finish()?;
    Ok(())
}

/// Liest einen ZIP-Eintrag mit Grössengrenzen.
pub(crate) fn read_limited(entry: impl Read, total: &mut u64) -> Result<Vec<u8>, crate::formats::FormatError> {
    let mut buf = Vec::new();
    entry.take(MAX_ENTRY_BYTES + 1).read_to_end(&mut buf)?;
    *total += buf.len() as u64;
    if buf.len() as u64 > MAX_ENTRY_BYTES || *total > MAX_TOTAL_BYTES {
        return Err(crate::formats::FormatError::TooLarge);
    }
    Ok(buf)
}

pub(crate) fn process_office(input: &Path, output: &Path, kind: OfficeKind, mapping: &[(String, String)], opts: Options) -> Result<FileStats, crate::formats::FormatError> {
    let matcher = build_matcher(mapping)?;
    let ident = build_matcher(&crate::mapping::identifier_form(mapping))?;
    let pairs = crate::mapping::pairs(mapping);
    let shared = if kind == OfficeKind::Xlsx && opts.anonymize { read_shared_strings(input) } else { Vec::new() };
    let mut stats = FileStats::default();
    // Excel zurück: neue Blatt-, Tabellen- und definierte Namen vorab bestimmen
    let restorer = crate::xlnames::Restorer {
        matcher: &matcher,
        table: mapping.iter().any(|(k, _)| k == crate::mapping::MODE_CODES).then(|| crate::codes::CodeTable::new(mapping)),
    };
    let names = (kind == OfficeKind::Xlsx && !opts.anonymize).then(|| {
        let parts = read_parts(input, |n| n == "xl/workbook.xml" || (n.starts_with("xl/tables/") && n.ends_with(".xml")));
        let workbook = parts.iter().find(|(n, _)| n == "xl/workbook.xml").map(|(_, x)| x.clone()).unwrap_or_default();
        let tables: Vec<String> = parts.into_iter().filter(|(n, _)| n != "xl/workbook.xml").map(|(_, x)| x).collect();
        crate::xlnames::Names::collect(&workbook, &tables, &restorer)
    });
    if let Some(n) = names.as_ref().filter(|n| n.kept > 0) {
        stats.warnings.push(format!(
            "Excel: {} Blatt-, Tabellen- oder Bereichsname(n) wären mit dem echten Namen ungültig (zu lang, doppelt oder mit unerlaubten Zeichen). Dort steht weiter der Platzhalter, auch in den Formeln.",
            n.kept
        ));
    }
    let ctx = PartCtx { ident: &ident, pairs: &pairs, shared: &shared, back: names.as_ref().map(|n| (n, &restorer)) };
    let mut hits = Hits::default();
    let mut authors = Authors::default();
    rewrite_zip(input, output, |name, buf| {
        if is_dropped(name) {
            return Ok(None);
        }
        if let Some(handled) = crate::embedded::handle(name, &buf, mapping, opts, &mut stats)? {
            return Ok(Some(handled));
        }
        if !is_xml_part(name) {
            return Ok(Some(buf));
        }
        let Ok(xml) = String::from_utf8(buf.clone()) else { return Ok(Some(buf)) };
        Ok(Some(match transform_part(name, &xml, kind, &matcher, &ctx, &mut hits, &mut authors) {
            Some(new) => new.into_bytes(),
            None => buf,
        }))
    })?;
    stats.merge(FileStats::from_hits(hits));
    Ok(stats)
}

/// XML-Teile der Eingabe, deren Name `want` erfüllt.
fn read_parts(input: &Path, want: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    let Ok(mut zip) = std::fs::File::open(input).map_err(|_| ()).and_then(|f| zip::ZipArchive::new(f).map_err(|_| ())) else { return Vec::new() };
    let mut out = Vec::new();
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        let name = entry.name().to_string();
        if !want(&name) {
            continue;
        }
        let mut s = String::new();
        if entry.take(MAX_ENTRY_BYTES).read_to_string(&mut s).is_ok() {
            out.push((name, s));
        }
    }
    out
}

/// Texte aus `xl/sharedStrings.xml` der Eingabe (für Tabellenzeilen).
fn read_shared_strings(input: &Path) -> Vec<String> {
    let read = || -> Option<String> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(input).ok()?).ok()?;
        let entry = zip.by_name("xl/sharedStrings.xml").ok()?;
        let mut s = String::new();
        entry.take(MAX_ENTRY_BYTES).read_to_string(&mut s).ok()?;
        Some(s)
    };
    read().map(|xml| crate::tables::shared_strings(&xml)).unwrap_or_default()
}

/// Teile mit sichtbarem Inhalt (für die Tippfehler-Suche; Designs, Schriften
/// und Metadaten würden nur Fehlalarme wie «Arial» ≈ «Ariel» liefern).
fn is_content_part(name: &str, kind: OfficeKind) -> bool {
    match kind {
        OfficeKind::Docx => {
            name.starts_with("word/")
                && !["styles", "stylesWithEffects", "fontTable", "settings", "webSettings", "numbering", "people", "theme/", "_rels/"]
                    .iter()
                    .any(|p| name["word/".len()..].starts_with(p))
        }
        OfficeKind::Pptx => ["ppt/slides/", "ppt/notesSlides/", "ppt/comments/"].iter().any(|p| name.starts_with(p)),
        OfficeKind::Xlsx => ["xl/sharedStrings.xml", "xl/worksheets/", "xl/comments", "xl/threadedComments/", "xl/drawings/"]
            .iter()
            .any(|p| name.starts_with(p)),
        OfficeKind::Odf => name == "content.xml" || name == "styles.xml",
    }
}

/// Lesbare Fundstelle: «Folie 3», «Blatt 2», «Inhalt» …
fn friendly_part(name: &str) -> String {
    let num = |prefix: &str| {
        name.strip_prefix(prefix)
            .and_then(|r| r.strip_suffix(".xml"))
            .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
            .map(str::to_string)
    };
    if let Some(n) = num("ppt/slides/slide") {
        format!("Folie {n}")
    } else if let Some(n) = num("ppt/notesSlides/notesSlide") {
        format!("Notizen {n}")
    } else if let Some(n) = num("xl/worksheets/sheet") {
        format!("Blatt {n}")
    } else if name == "xl/sharedStrings.xml" {
        "Zelltexte".into()
    } else if name.contains("omments") {
        "Kommentare".into()
    } else if name == "content.xml" {
        "Inhalt".into()
    } else if name == "styles.xml" {
        "Kopf-/Fusszeilen".into()
    } else if name.starts_with("word/header") {
        "Kopfzeile".into()
    } else if name.starts_with("word/footer") {
        "Fusszeile".into()
    } else {
        name.to_string()
    }
}

pub(crate) fn scan_fuzzy_office(input: &Path, kind: OfficeKind, mapping: &[(String, String)]) -> Result<Vec<FuzzyHit>, crate::formats::FormatError> {
    let mut archive = ZipArchive::new(std::fs::File::open(input)?)?;
    let cfg = XmlCfg { attrs: false, ..*cfg_for(kind) };
    let mut hits = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        let name = entry.name().to_string();
        if !is_content_part(&name, kind) || !is_xml_part(&name) {
            continue;
        }
        let buf = read_limited(entry, &mut total)?;
        let Ok(xml) = String::from_utf8(buf) else { continue };
        let xml = if kind == OfficeKind::Docx { crate::docx::accept_revisions(&xml) } else { xml };
        let sheet = kind == OfficeKind::Xlsx && name.starts_with("xl/worksheets/");
        let cfg = XmlCfg { xlsx_cells: sheet, ..cfg };
        for (gi, group) in xml_groups(&xml, &cfg).iter().enumerate() {
            let (text, _) = textview::group_text(&xml, group);
            for mut h in find_fuzzy(&text, mapping, DEFAULT_THRESHOLD) {
                h.location = if kind == OfficeKind::Docx && name == "word/document.xml" {
                    format!("{name}, Absatz {}", gi + 1)
                } else {
                    friendly_part(&name)
                };
                hits.push(h);
            }
        }
    }
    Ok(hits)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    pub(crate) fn make_zip(path: &Path, parts: &[(&str, &str)]) {
        let mut w = ZipWriter::new(std::fs::File::create(path).unwrap());
        for (name, content) in parts {
            let method = if *name == "mimetype" { CompressionMethod::Stored } else { CompressionMethod::Deflated };
            w.start_file(*name, SimpleFileOptions::default().compression_method(method)).unwrap();
            w.write_all(content.as_bytes()).unwrap();
        }
        w.finish().unwrap();
    }

    pub(crate) fn read_part(path: &Path, part: &str) -> Option<String> {
        let mut a = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut e = a.by_name(part).ok()?;
        let mut s = String::new();
        e.read_to_string(&mut s).unwrap();
        Some(s)
    }

    fn tmp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("nema-office-test-{}-{name}", uuid::Uuid::new_v4()))
    }

    fn map() -> Vec<(String, String)> {
        vec![
            ("Anna Müller".into(), "Lea Roth".into()),
            ("Müller Anna".into(), "Roth Lea".into()),
            ("Müller".into(), "Roth".into()),
            ("anna.mueller@schule.ch".into(), "lea.roth@anonym.invalid".into()),
            ("123456".into(), "PN-0000ABCD".into()),
        ]
    }

    fn groups_text(xml: &str, cfg: &XmlCfg) -> Vec<String> {
        xml_groups(xml, cfg).iter().map(|g| textview::group_text(xml, g).0).collect()
    }

    #[test]
    fn tokenizer_groups() {
        let xml = r#"<?xml version="1.0"?><p:sld xmlns:a="x"><a:p><a:r><a:t>Anna</a:t></a:r><a:r><a:t> </a:t></a:r><a:r><a:t>M&#252;ller</a:t></a:r><a:br/><a:r><a:t>x</a:t></a:r></a:p>
  <p:cNvPr id="4" descr="Foto von Anna"/><!-- Kommentar --></p:sld>"#;
        let g = groups_text(xml, &PPTX);
        assert!(g.contains(&"Anna Müller x".to_string()), "{g:?}");
        assert!(g.contains(&"Foto von Anna".to_string()), "{g:?}");
        assert!(g.contains(&" Kommentar ".to_string()), "{g:?}");
        assert!(!g.contains(&"x".to_string()), "xmlns wird nicht durchsucht: {g:?}");
    }

    #[test]
    fn exponent_numbers_are_structural() {
        for n in ["1.7141916169281145E-2", "1E5", "-2.5e+3", "+1", "12", "-3.5"] {
            assert!(is_number(n), "{n}");
        }
        for n in ["", "E", "1E", "e5", "Anna", "1.2.3a", "1-2", "Nan"] {
            assert!(!is_number(n), "{n}");
        }
        let m = build_matcher(&[("1".into(), "4711".into())]).unwrap();
        let xml = r#"<c:chart><c:y val="1.7141916169281145E-2"/><c:v>1E-3</c:v><a:p><a:r><a:t>1</a:t></a:r></a:p></c:chart>"#;
        let out = textview::replace_groups(xml, &xml_groups(xml, &XLSX), &m, &textview::escape_xml_attr, &mut Hits::default()).unwrap();
        assert_eq!(out, r#"<c:chart><c:y val="1.7141916169281145E-2"/><c:v>1E-3</c:v><a:p><a:r><a:t>4711</a:t></a:r></a:p></c:chart>"#);
    }

    #[test]
    fn numbers_only_in_visible_text() {
        let m = build_matcher(&[("123456".into(), "PN-0000ABCD".into())]).unwrap();
        let xml = r#"<p:sld><a:off x="123456" y="5"/><p:cNvPr id="123456" name="123456"/><a:p><a:r><a:t>Matrikel 123456</a:t></a:r></a:p><c:v>123456</c:v><Pages>123456</Pages></p:sld>"#;
        let out = textview::replace_groups(xml, &xml_groups(xml, &PPTX), &m, &textview::escape_xml_attr, &mut Hits::default()).unwrap();
        assert_eq!(
            out,
            r#"<p:sld><a:off x="123456" y="5"/><p:cNvPr id="123456" name="PN-0000ABCD"/><a:p><a:r><a:t>Matrikel PN-0000ABCD</a:t></a:r></a:p><c:v>123456</c:v><Pages>123456</Pages></p:sld>"#
        );
    }

    #[test]
    fn pptx_slides_notes_alt_text_and_meta() {
        let inp = tmp("in.pptx");
        let out = tmp("out.pptx");
        make_zip(
            &inp,
            &[
                ("[Content_Types].xml", "<Types/>"),
                ("_rels/.rels", r#"<Relationships><Relationship Id="rId1" Target="ppt/presentation.xml"/><Relationship Id="rId2" Target="docProps/thumbnail.jpeg"/></Relationships>"#),
                ("docProps/thumbnail.jpeg", "JPEG"),
                ("docProps/core.xml", "<cp:coreProperties><dc:creator>Anna Müller</dc:creator><dc:date>2026</dc:date></cp:coreProperties>"),
                ("ppt/slides/slide1.xml", r#"<p:sld><a:p><a:r><a:t>Anna </a:t></a:r><a:r><a:rPr b="1"/><a:t>Müller</a:t></a:r></a:p><p:cNvPr id="2" descr="Anna Müller am Pult"/></p:sld>"#),
                ("ppt/notesSlides/notesSlide1.xml", "<p:notes><a:p><a:r><a:t>Mail an anna.mueller@schule.ch</a:t></a:r></a:p></p:notes>"),
                ("ppt/slides/_rels/slide1.xml.rels", r#"<Relationships><Relationship Id="rId9" TargetMode="External" Target="mailto:anna.mueller@schule.ch"/></Relationships>"#),
            ],
        );
        let hits = process_office(&inp, &out, OfficeKind::Pptx, &map(), Options::ANONYMIZE).unwrap();
        let slide = read_part(&out, "ppt/slides/slide1.xml").unwrap();
        assert_eq!(slide, r#"<p:sld><a:p><a:r><a:t>Lea Roth</a:t></a:r><a:r><a:rPr b="1"/><a:t></a:t></a:r></a:p><p:cNvPr id="2" descr="Lea Roth am Pult"/></p:sld>"#);
        assert!(read_part(&out, "ppt/notesSlides/notesSlide1.xml").unwrap().contains("lea.roth@anonym.invalid"));
        assert!(read_part(&out, "ppt/slides/_rels/slide1.xml.rels").unwrap().contains("mailto:lea.roth@anonym.invalid"));
        assert!(read_part(&out, "docProps/thumbnail.jpeg").is_none(), "Vorschaubild entfernt");
        assert!(!read_part(&out, "_rels/.rels").unwrap().contains("thumbnail"));
        let core = read_part(&out, "docProps/core.xml").unwrap();
        // A16: Eigenschaften neu geschrieben, auch ohne Datum
        assert!(!core.contains("Müller") && !core.contains("2026") && core.contains("<cp:coreProperties"), "{core}");
        assert_eq!(hits.replacements, 4);
        for f in [&inp, &out] {
            let _ = std::fs::remove_file(f);
        }
    }

    #[test]
    fn xlsx_strings_sheet_names_and_numbers() {
        let inp = tmp("in.xlsx");
        let out = tmp("out.xlsx");
        make_zip(
            &inp,
            &[
                ("xl/workbook.xml", r#"<workbook><sheets><sheet name="Müller Anna" sheetId="1" r:id="rId1"/></sheets><definedNames><definedName name="x">'Müller Anna'!$A$1</definedName></definedNames></workbook>"#),
                ("xl/sharedStrings.xml", r#"<sst count="2"><si><t>Anna Müller</t></si><si><r><t>Anna</t></r><r><rPr><b/></rPr><t xml:space="preserve"> Müller</t></r></si></sst>"#),
                (
                    "xl/worksheets/sheet1.xml",
                    r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>123456</v></c><c r="C1" s="2"><v>1234567</v></c><c r="D1" t="str"><f>A1</f><v>Anna Müller</v></c><c r="E1" t="inlineStr"><is><t>Müller</t></is></c></row></sheetData></worksheet>"#,
                ),
            ],
        );
        process_office(&inp, &out, OfficeKind::Xlsx, &map(), Options::ANONYMIZE).unwrap();
        let wb = read_part(&out, "xl/workbook.xml").unwrap();
        assert!(wb.contains(r#"name="Roth Lea""#) && wb.contains("'Roth Lea'!$A$1"), "{wb}");
        let ss = read_part(&out, "xl/sharedStrings.xml").unwrap();
        assert_eq!(ss.matches("Lea Roth").count(), 2, "{ss}");
        assert!(!ss.contains("Müller"), "{ss}");
        let sheet = read_part(&out, "xl/worksheets/sheet1.xml").unwrap();
        assert!(sheet.contains(r#"<c r="A1" t="s"><v>0</v></c>"#), "Index bleibt: {sheet}");
        assert!(sheet.contains(r#"<c r="B1" t="inlineStr"><is><t>PN-0000ABCD</t></is></c>"#), "Matrikel: {sheet}");
        assert!(sheet.contains("<v>1234567</v>"), "andere Zahl bleibt: {sheet}");
        assert!(sheet.contains("<v>Lea Roth</v>") && sheet.contains("<t>Roth</t>"), "{sheet}");
        for f in [&inp, &out] {
            let _ = std::fs::remove_file(f);
        }
    }

    #[test]
    fn odf_text_meta_and_mimetype() {
        let inp = tmp("in.odt");
        let out = tmp("out.odt");
        make_zip(
            &inp,
            &[
                ("mimetype", "application/vnd.oasis.opendocument.text"),
                ("content.xml", r#"<office:document-content><office:body><text:p text:style-name="P1">Von <text:span text:style-name="T1">Anna</text:span><text:s/>Müller</text:p><table:table-cell office:value-type="float" office:value="123456"><text:p>123456</text:p></table:table-cell></office:body></office:document-content>"#),
                ("meta.xml", "<office:meta><meta:initial-creator>Anna Müller</meta:initial-creator><meta:user-defined meta:name=\"Schüler\">Anna</meta:user-defined><meta:generator>LibreOffice</meta:generator></office:meta>"),
                ("Thumbnails/thumbnail.png", "PNG"),
                ("META-INF/manifest.xml", r#"<manifest:manifest><manifest:file-entry manifest:full-path="/" manifest:media-type="x"/><manifest:file-entry manifest:full-path="Thumbnails/thumbnail.png" manifest:media-type="image/png"/></manifest:manifest>"#),
            ],
        );
        process_office(&inp, &out, OfficeKind::Odf, &map(), Options::ANONYMIZE).unwrap();
        let content = read_part(&out, "content.xml").unwrap();
        assert!(content.contains(r#"Von <text:span text:style-name="T1">Lea</text:span><text:s/>Roth</text:p>"#) || content.contains("Lea Roth"), "{content}");
        assert!(content.contains(r#"<table:table-cell office:value-type="string"><text:p>PN-0000ABCD</text:p>"#), "Matrikel-Zelle wird Textzelle: {content}");
        assert!(!content.contains("123456"), "{content}");
        let meta = read_part(&out, "meta.xml").unwrap();
        assert!(!meta.contains("Anna") && !meta.contains("Müller") && meta.contains("LibreOffice"), "{meta}");
        assert!(read_part(&out, "Thumbnails/thumbnail.png").is_none());
        assert!(!read_part(&out, "META-INF/manifest.xml").unwrap().contains("Thumbnails"));
        // mimetype bleibt erster, unkomprimierter Eintrag
        let mut a = ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let first = a.by_index(0).unwrap();
        assert_eq!((first.name(), first.compression()), ("mimetype", CompressionMethod::Stored));
        for f in [&inp, &out] {
            let _ = std::fs::remove_file(f);
        }
    }

    #[test]
    fn fuzzy_only_in_content() {
        let inp = tmp("in.pptx");
        make_zip(
            &inp,
            &[
                ("ppt/theme/theme1.xml", r#"<a:theme><a:latin typeface="Müler"/></a:theme>"#),
                ("ppt/slides/slide3.xml", "<p:sld><a:p><a:r><a:t>Hier steht Müler.</a:t></a:r></a:p></p:sld>"),
            ],
        );
        let hits = scan_fuzzy_office(&inp, OfficeKind::Pptx, &map()).unwrap();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].location, "Folie 3");
        let _ = std::fs::remove_file(&inp);
    }
}
