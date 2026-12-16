//! Aufbau der Ersetzungsliste: Originaltext → Code (und zurück).
//!
//! Die Codes stehen in der Platzhalter-Tabelle des Projekts
//! (`ProjectVault::placeholders`), vergeben von `ProjectVault::sync_codes`.
//! Hier wird daraus nur die Liste für den Matcher gebaut.

use crate::project::{PlaceholderKind, ProjectVault};
use crate::spelling::fold;
use std::collections::HashMap;
use uuid::Uuid;

fn clean_name(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// E-Mail-Teil eines erfundenen Namens (Version 1, nur Rückweg).
fn legacy_email_local(first: &str, last: &str) -> String {
    format!("{}.{}", clean_name(first), clean_name(last))
}

/// `PN-`-Wert aus Version 1, aus der Personen-ID abgeleitet (C6). Nur noch für
/// den Rückweg älterer Exporte.
pub fn legacy_matriculation(person_id: Uuid) -> String {
    let b = person_id.as_bytes();
    let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    format!("PN-{n:08X}")
}

/// Erstes Zeichen eines Steuereintrags im Mapping. Steuereinträge sind keine
/// Suchtexte (der Matcher überspringt sie), sondern Namenspaare einer Person:
/// Schlüssel `\u{1}Vorname\u{1}Nachname`, Wert der Grundcode. Gebraucht für
/// Dateinamen («Beispiel_Nina» → Grundcode) und Tabellenzeilen mit Vor- und
/// Nachname in getrennten Spalten.
pub const PAIR_MARK: char = '\u{1}';

/// Erstes Zeichen eines Steuereintrags, der die Suchart festlegt (siehe
/// `MODE_CODES`, `MODE_EXACT`). Der Wert ist leer.
pub const MODE_MARK: char = '\u{2}';
/// Rückweg: Codes über ein eigenes Muster suchen und nachschlagen (`codes`).
pub const MODE_CODES: &str = "\u{2}codes";
/// Rückweg alter Exporte: erfundene Namen nur in genau dieser Schreibweise
/// ersetzen («max. 2 Punkte» bleibt, B1).
pub const MODE_EXACT: &str = "\u{2}exakt";

/// Erstes Zeichen eines Steuereintrags mit einem wahrscheinlichen
/// Benutzernamen (`\u{3}nmuster` → Grundcode). Nicht automatisch ersetzt,
/// nur im Review vorgeschlagen (A6).
pub const USER_MARK: char = '\u{3}';

/// Steuereintrag statt Suchtext?
pub fn is_control(key: &str) -> bool {
    key.starts_with(PAIR_MARK) || key.starts_with(MODE_MARK) || key.starts_with(USER_MARK)
}

/// Wahrscheinliche Benutzernamen einer Person: `nmuster`, `n.muster`,
/// `ninamuster`, `musternina`, `nina.muster`, `muster.nina`, `mustern`
/// (erster Teil des Vornamens, Nachname ohne Leer- und Bindestriche). Kürzer
/// als fünf Zeichen: weggelassen.
pub fn usernames(first: &str, last: &str) -> Vec<String> {
    let f: String = first.split([' ', '-']).find(|x| !x.is_empty()).unwrap_or("").to_string();
    let l: String = last.split([' ', '-']).filter(|x| !x.is_empty()).collect();
    let Some(i) = f.chars().next() else { return Vec::new() };
    if l.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = [
        format!("{i}{l}"),
        format!("{i}.{l}"),
        format!("{i}_{l}"),
        format!("{f}{l}"),
        format!("{l}{f}"),
        format!("{f}.{l}"),
        format!("{f}_{l}"),
        format!("{l}.{f}"),
        format!("{l}{i}"),
    ]
    .into_iter()
    .filter(|u| u.chars().count() >= 5)
    .collect();
    out.dedup();
    out
}

/// Ein Namenspaar aus dem Mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub first: String,
    pub last: String,
    /// Grundcode, z.B. `LE-K7M`
    pub base: String,
}

impl Pair {
    pub fn first_code(&self) -> String {
        format!("{}-VN", self.base)
    }
    pub fn last_code(&self) -> String {
        format!("{}-NN", self.base)
    }
}

/// Die Namenspaare im Mapping (siehe `PAIR_MARK`).
pub fn pairs(mapping: &[(String, String)]) -> Vec<Pair> {
    mapping
        .iter()
        .filter_map(|(k, v)| {
            let rest = k.strip_prefix(PAIR_MARK)?;
            let (first, last) = rest.split_once(PAIR_MARK)?;
            Some(Pair { first: first.to_string(), last: last.to_string(), base: v.clone() })
        })
        .collect()
}

/// Sieht `s` aus wie ein Code (`LE-K7M`, `LE-K7M-VN2`, `KL-B3D`)?
pub fn is_code(s: &str) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"^(?:LE|MN|KL|BG|PN)[-_][A-Z0-9]{3}(?:[-_][A-Z0-9]{1,5})?$").expect("gültig")).is_match(s)
}

/// Dasselbe Mapping mit Codes in der Form für Bezeichner (`LE_K7M_VN`):
/// für Quellcode und Excel-Blattnamen, Tabellennamen, definierte Namen und
/// Formeln. Ein Bindestrich wäre dort ein Minus oder ungültig (D1–D3).
/// E-Mail-Platzhalter bleiben, wie sie sind.
pub fn identifier_form(mapping: &[(String, String)]) -> Vec<(String, String)> {
    mapping.iter().map(|(k, v)| (k.clone(), if is_code(v) { v.replace('-', "_") } else { v.clone() })).collect()
}

fn sort_longest_first(list: &mut [(String, String)]) {
    list.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
}

/// Vorwärts-Mapping (Anonymisierung): Personen, Klassen und Begriffe → Code.
pub fn anonymize_mapping(vault: &ProjectVault) -> Vec<(String, String)> {
    let mut out = person_forward(vault);
    out.extend(person_pairs(vault));
    for t in vault.placeholders.iter().filter(|p| p.active && matches!(p.kind, PlaceholderKind::Class | PlaceholderKind::Term)) {
        // Personen-Bezeichner haben Vorrang, falls ein Begriff gleich lautet
        if !out.iter().any(|(k, _)| k.eq_ignore_ascii_case(&t.original)) {
            out.push((t.original.clone(), t.code.clone()));
        }
    }
    sort_longest_first(&mut out);
    out
}

/// Nur die Personen-Bezeichner, für die Suche nach Tippfehlern (Review).
/// Begriffe bleiben aussen vor: «INF 24b» soll nicht als Tippfehler von
/// «INF 24a» vorgeschlagen werden.
pub fn person_mapping(vault: &ProjectVault, anonymize: bool) -> Vec<(String, String)> {
    if anonymize {
        let mut out = person_forward(vault);
        // Benutzernamen nur für Personen mit eindeutigem vollem Namen
        for (key, base) in person_pairs(vault) {
            let Some((first, last)) = key.trim_start_matches(PAIR_MARK).split_once(PAIR_MARK) else { continue };
            for u in usernames(first, last) {
                out.push((format!("{USER_MARK}{u}"), base.clone()));
            }
        }
        out
    } else {
        person_reverse(vault)
    }
}

fn apply(text: &str, mapping: &[(String, String)], whole_words: bool) -> String {
    crate::matcher::Matcher::cached(mapping, whole_words)
        .ok()
        .and_then(|m| m.replace_all(text, |_| {}))
        .unwrap_or_else(|| text.to_string())
}

/// Wendet ein Mapping auf einen Text an, mit denselben Regeln wie im Dokument
/// (ohne Gross-/Kleinschreibung, längste zuerst, nur ganze Wörter).
pub fn apply_to_text(text: &str, mapping: &[(String, String)]) -> String {
    apply(text, mapping, true)
}

/// Dateiname (ohne Endung) für die Ausgabe: Namen ersetzt, Pfadtrenner entschärft.
/// Hier wird auch mitten im Wort ersetzt («MüllerAnna_Pruefung»): im Dateinamen
/// wäre ein stehen gebliebener Name schlimmer als ein verändertes Wort.
pub fn output_stem(stem: &str, mapping: &[(String, String)]) -> String {
    let stem = replace_name_pairs(stem, mapping);
    let s: String = apply(&stem, mapping, false)
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    if s.trim().is_empty() {
        "datei".to_string()
    } else {
        s
    }
}

/// Vor- und Nachname derselben Person nebeneinander, in beliebiger
/// Reihenfolge, getrennt durch `_`, `-`, Punkt, Leerzeichen oder nichts
/// («Beispiel_Nina», «nina.beispiel», «NinaBeispiel»): nur der Grundcode.
fn replace_name_pairs(stem: &str, mapping: &[(String, String)]) -> String {
    let mut out = stem.to_string();
    for p in pairs(mapping) {
        // auch innerhalb mehrteiliger Namen beliebige Trenner («jan_peter_frei»)
        let flex = |name: &str| name.split([' ', '-']).filter(|x| !x.is_empty()).map(crate::spelling::key_pattern).collect::<Vec<_>>().join(r"[_\-. ]?");
        let (f, l) = (flex(&p.first), flex(&p.last));
        let pattern = format!(r"(?i)(?:{f}[_\-. ]?{l}|{l}[_\-. ]?{f})");
        let Ok(re) = regex::Regex::new(&pattern) else { continue };
        let mut result = String::with_capacity(out.len());
        let mut last = 0;
        for m in re.find_iter(&out) {
            // links und rechts kein Buchstabe (wie bei ganzen Wörtern; `_` trennt)
            let left = out[..m.start()].chars().next_back().is_some_and(crate::spelling::is_word_char);
            let right = out[m.end()..].chars().next().is_some_and(crate::spelling::is_word_char);
            if left || right {
                continue;
            }
            result.push_str(&out[last..m.start()]);
            result.push_str(&p.base);
            last = m.end();
        }
        result.push_str(&out[last..]);
        out = result;
    }
    out
}

/// Namenspaare aller Personen als Steuereinträge (siehe `PAIR_MARK`). Paare,
/// die auf mehrere Personen passen (gleicher voller Name), fehlen.
fn person_pairs(vault: &ProjectVault) -> Vec<(String, String)> {
    let mut seen: HashMap<(String, String), Option<String>> = HashMap::new();
    for person in &vault.persons {
        let (first, last) = (person.first_name.trim(), person.last_name.trim());
        let Some(base) = vault.code_for(person.id) else { continue };
        if first.is_empty() || last.is_empty() {
            continue;
        }
        seen.entry((first.to_string(), last.to_string()))
            .and_modify(|e| *e = None)
            .or_insert_with(|| Some(base.to_string()));
    }
    let folded: Vec<(String, String)> = seen.keys().map(|(f, l)| (fold(f), fold(l))).collect();
    seen.into_iter()
        .filter(|((f, l), _)| folded.iter().filter(|(a, b)| *a == fold(f) && *b == fold(l)).count() == 1)
        .filter_map(|((f, l), base)| Some((format!("{PAIR_MARK}{f}{PAIR_MARK}{l}"), base?)))
        .collect()
}

/// Personen: (Originaltext, Code). Texte, die auf mehrere Personen passen
/// (gleicher Vorname, Vorname der einen und Nachname der anderen, gleicher
/// voller Name), bekommen ihren `MN`-Code statt eines Personen-Codes.
fn person_forward(vault: &ProjectVault) -> Vec<(String, String)> {
    use PlaceholderKind::*;
    // gefalteter Text → (Rang der Art, Original, Code, Person)
    let mut map: HashMap<String, (u8, String, String, Uuid)> = HashMap::new();
    let mut ambiguous: Vec<String> = Vec::new();
    for p in vault.placeholders.iter().filter(|p| p.active) {
        let Some(id) = p.person_id else { continue };
        let rank = match p.kind {
            Full => 0,
            LastFirst => 1,
            Last => 2,
            First => 3,
            LastPart(_) => 4,
            FirstPart(_) => 5,
            Email(_) => 6,
            EmailLocal(_) => 7,
            Matriculation => 8,
            _ => continue,
        };
        let key = fold(&p.original);
        match map.get(&key) {
            Some((_, _, _, other)) if *other != id => ambiguous.push(key),
            Some((r, ..)) if *r <= rank => {}
            _ => {
                map.insert(key, (rank, p.original.clone(), p.code.clone(), id));
            }
        }
    }
    let mn: HashMap<String, &str> = vault
        .placeholders
        .iter()
        .filter(|p| p.active && p.kind == Ambiguous)
        .map(|p| (fold(&p.original), p.code.as_str()))
        .collect();
    // Gespeicherte Schreibweisen: nur wenn sie auf genau eine Person passen
    // und keinem Namen gleichen; sonst bleiben sie fürs Review.
    let mut variants: HashMap<String, Option<(String, String)>> = HashMap::new();
    for person in &vault.persons {
        for v in &person.variants {
            let key = fold(&v.text);
            let Some(code) = variant_code(vault, person.id, v.part) else { continue };
            if map.contains_key(&key) || mn.contains_key(&key) {
                continue;
            }
            variants
                .entry(key)
                .and_modify(|e| {
                    if e.as_ref().is_some_and(|(_, c)| c != &code) {
                        *e = None;
                    }
                })
                .or_insert_with(|| Some((v.text.clone(), code)));
        }
    }
    let mut out: Vec<(String, String)> = map
        .into_iter()
        .filter_map(|(k, (_, orig, code, _))| {
            if ambiguous.contains(&k) {
                // ohne MN-Code (Vorrat erschöpft) lieber auslassen als falsch zuordnen
                mn.get(&k).map(|c| (orig, c.to_string()))
            } else {
                Some((orig, code))
            }
        })
        .collect();
    out.extend(variants.into_values().flatten());
    sort_longest_first(&mut out);
    out
}

/// Code für eine gespeicherte Schreibweise: der Code des Namensteils.
fn variant_code(vault: &ProjectVault, person: Uuid, part: crate::person::NamePart) -> Option<String> {
    use crate::person::NamePart;
    let kind = match part {
        NamePart::Full | NamePart::User => PlaceholderKind::Full,
        NamePart::LastFirst => PlaceholderKind::LastFirst,
        NamePart::First => PlaceholderKind::First,
        NamePart::Last => PlaceholderKind::Last,
    };
    vault
        .placeholders
        .iter()
        .find(|p| p.active && p.person_id == Some(person) && p.kind == kind)
        .map(|p| p.code.clone())
}

/// Rückwärts-Mapping (De-Anonymisierung): alle je vergebenen Codes, auch
/// inaktive, als Code → Originaltext. Der Steuereintrag `MODE_CODES` lässt
/// den Matcher Codes über ihr eigenes Muster suchen (siehe `codes`).
pub fn deanonymize_mapping(vault: &ProjectVault) -> Vec<(String, String)> {
    let mut out = vec![(MODE_CODES.to_string(), String::new())];
    out.extend(vault.placeholders.iter().filter(|p| crate::codes::looks_like_code(&p.code)).map(|p| (p.code.clone(), p.original.clone())));
    out
}

/// Rückweg eines alten Exports (Version 1, ohne Codes): erfundene Namen,
/// frühere Begriffs-Platzhalter und `PN-`-Werte → Originaltext, nur in genau
/// dieser Schreibweise (`MODE_EXACT`). Leer, wenn das Projekt nie erfundene
/// Namen oder alte Platzhalter hatte.
pub fn legacy_mapping(vault: &ProjectVault) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = person_reverse(vault).into_iter().filter(|(k, _)| !crate::codes::looks_like_code(k)).collect();
    for p in vault.placeholders.iter().filter(|p| !crate::codes::looks_like_code(&p.code)) {
        if !out.iter().any(|(k, _)| *k == p.code) {
            out.push((p.code.clone(), p.original.clone()));
        }
    }
    if out.is_empty() {
        return out;
    }
    sort_longest_first(&mut out);
    out.insert(0, (MODE_EXACT.to_string(), String::new()));
    out
}

/// Personen rückwärts: Code → Originaltext; dazu die erfundenen Namen aus
/// Version 1 → heutiger Name. Mehrdeutige erfundene Namen werden ausgelassen.
/// (Nur für die Tippfehler-Suche und, ohne Codes, für alte Exporte.)
fn person_reverse(vault: &ProjectVault) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vault
        .placeholders
        .iter()
        .filter(|p| p.person_id.is_some())
        .map(|p| (p.code.clone(), p.original.clone()))
        .collect();
    // Version 1: erfundener Name → echter Name
    let mut legacy: HashMap<String, Option<String>> = HashMap::new();
    for a in &vault.pseudonyms {
        let Some(person) = vault.person(a.person_id) else { continue };
        let mut pairs = vec![(a.full(), person.full_name()), (a.last_first(), person.last_first()), (a.last_name.clone(), person.last_name.clone())];
        if !person.first_name.is_empty() {
            pairs.push((a.first_name.clone(), person.first_name.clone()));
        }
        if let Some(email) = person.emails.first() {
            let local = legacy_email_local(&a.first_name, &a.last_name);
            pairs.push((format!("{local}@anonym.invalid"), email.clone()));
            if let Some(l) = email.split('@').next() {
                pairs.push((local, l.to_string()));
            }
        }
        for (pseudo, real) in pairs {
            let e = legacy.entry(pseudo.to_lowercase()).or_insert_with(|| Some(real.clone()));
            if e.as_deref().is_some_and(|r| !r.eq_ignore_ascii_case(&real)) {
                *e = None;
            }
        }
    }
    let originals: HashMap<String, String> = vault.pseudonyms.iter().flat_map(|a| [(a.full().to_lowercase(), a.full()), (a.last_first().to_lowercase(), a.last_first()), (a.first_name.to_lowercase(), a.first_name.clone()), (a.last_name.to_lowercase(), a.last_name.clone())]).collect();
    for (key, real) in legacy {
        let Some(real) = real else { continue };
        let pseudo = originals.get(&key).cloned().unwrap_or(key);
        if !out.iter().any(|(k, _)| k.eq_ignore_ascii_case(&pseudo)) {
            out.push((pseudo, real));
        }
    }
    sort_longest_first(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::person::Person;
    use crate::project::PseudonymAssignment;

    fn vault_with_person() -> ProjectVault {
        let mut v = ProjectVault::new("Test");
        let mut p = Person::new("Anna", "Müller");
        p.emails.push("anna.mueller@schule.ch".into());
        p.matriculation = Some("M-2024-017".into());
        v.persons.push(p);
        v.sync_codes().unwrap();
        v
    }

    #[test]
    fn forward_mapping_covers_all_variants() {
        let v = vault_with_person();
        let m = anonymize_mapping(&v);
        let code = v.code_for(v.persons[0].id).unwrap().to_string();
        let lower = code.to_lowercase();
        let get = |needle: &str| m.iter().find(|(k, _)| k == needle).map(|(_, v)| v.clone());
        assert_eq!(get("Anna Müller"), Some(code.clone()));
        assert_eq!(get("Müller, Anna"), Some(format!("{code}-NNVN")));
        assert_eq!(get("Anna"), Some(format!("{code}-VN")));
        assert_eq!(get("Müller"), Some(format!("{code}-NN")));
        assert_eq!(get("anna.mueller@schule.ch"), Some(format!("{lower}-em@anonym.invalid")));
        assert_eq!(get("anna.mueller"), Some(format!("{code}-EM")));
        let pn = get("M-2024-017").unwrap();
        assert!(pn.starts_with("PN-") && pn.len() == 6, "{pn}");
    }

    #[test]
    fn reverse_mapping_inverts() {
        let v = vault_with_person();
        let fwd = anonymize_mapping(&v);
        let rev = deanonymize_mapping(&v);
        for (real, code) in fwd.iter().filter(|(k, _)| !is_control(k)) {
            assert!(rev.iter().any(|(c, r)| c == code && r == real), "{code}");
        }
    }

    #[test]
    fn duplicate_first_name_gets_mn_code() {
        let mut v = ProjectVault::new("Test");
        v.persons.push(Person::new("Anna", "Müller"));
        v.persons.push(Person::new("Anna", "Schulz"));
        v.sync_codes().unwrap();
        let m = anonymize_mapping(&v);
        // «Anna» allein gehört keiner Person: MN-Code (A1)
        let anna = m.iter().find(|(k, _)| k == "Anna").map(|(_, c)| c.clone()).unwrap();
        assert!(anna.starts_with("MN-"), "{anna}");
        // volle Namen schon
        assert!(m.iter().any(|(k, _)| k == "Anna Müller"));
        assert!(m.iter().any(|(k, _)| k == "Anna Schulz"));
    }

    #[test]
    fn terms_are_replaced_and_restored() {
        use crate::roster::Roster;
        let mut roster = Roster::default();
        let class = roster.add_class_with("INF 24a", vec![Person::new("Anna", "Müller")]);
        let short = roster.add_class_with("3b", vec![Person::new("Ben", "Schulz")]);
        roster.add_term("Berufsschule Bern").unwrap();
        assert!(roster.add_term("ab").is_none(), "zu kurz");

        let mut v = ProjectVault::new("Modul 319");
        v.link_class(class, &roster);
        v.link_class(short, &roster);
        let fwd = anonymize_mapping(&v);
        let text = "Berufsschule Bern, Klasse inf 24a, Aufgabe 3b: Anna Müller";
        let anon = apply_to_text(text, &fwd);
        assert!(!anon.contains("Bern") && !anon.to_lowercase().contains("inf 24a") && !anon.contains("Müller"), "{anon}");
        assert!(anon.contains("Aufgabe 3b"), "kurze Klassennamen bleiben stehen: {anon}");
        assert!(anon.contains("KL-") && anon.contains("BG-") && anon.contains("LE-"), "{anon}");

        let back = apply_to_text(&anon, &deanonymize_mapping(&v));
        assert_eq!(back, "Berufsschule Bern, Klasse INF 24a, Aufgabe 3b: Anna Müller");

        // Tippfehler-Suche kennt nur Personen
        assert!(person_mapping(&v, true).iter().all(|(k, _)| k != "INF 24a"));

        // Klasse entfernt: wird nicht mehr ersetzt, aber alte Platzhalter gehen noch zurück
        v.unlink_class(class, &roster);
        assert!(!anonymize_mapping(&v).iter().any(|(k, _)| k == "INF 24a"));
        assert!(apply_to_text(&anon, &deanonymize_mapping(&v)).contains("INF 24a"));
    }

    #[test]
    fn file_names_are_anonymised() {
        let v = vault_with_person();
        let code = v.code_for(v.persons[0].id).unwrap();
        let m = anonymize_mapping(&v);
        // Vor- und Nachname nebeneinander: nur der Grundcode
        for stem in ["Müller_Anna_Pruefung", "anna.mueller_Pruefung", "AnnaMüller_Pruefung", "Anna Müller_Pruefung", "Müller-Anna_Pruefung"] {
            assert_eq!(output_stem(stem, &m), format!("{code}_Pruefung"), "{stem}");
        }
        assert_eq!(output_stem("Müller_Pruefung_Anna", &m), format!("{code}-NN_Pruefung_{code}-VN"));
        let back = output_stem(&format!("{code}_Pruefung"), &deanonymize_mapping(&v));
        assert_eq!(back, "Anna Müller_Pruefung");
    }

    /// Projekte aus Version 1: die erfundenen Namen gehen weiterhin zurück.
    #[test]
    fn legacy_pseudonyms_still_deanonymize() {
        let mut v = vault_with_person();
        let id = v.persons[0].id;
        v.pseudonyms.push(PseudonymAssignment { person_id: id, first_name: "Vera".into(), last_name: "Lindner".into() });
        let rev = legacy_mapping(&v);
        assert_eq!(apply_to_text("Vera Lindner (vera.lindner@anonym.invalid)", &rev), "Anna Müller (anna.mueller@schule.ch)");
        // genaue Schreibweise: «vera» klein bleibt (B1)
        assert_eq!(apply_to_text("Vera, vera", &rev), "Anna, vera");
        assert!(!deanonymize_mapping(&v).iter().any(|(k, _)| k.contains("Vera")), "Codes und alte Namen getrennt");
        assert!(!anonymize_mapping(&v).iter().any(|(_, c)| c.contains("Vera")), "neue Exporte nur mit Codes");
    }
}
