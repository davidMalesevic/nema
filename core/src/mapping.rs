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

fn sort_longest_first(list: &mut [(String, String)]) {
    list.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
}

/// Vorwärts-Mapping (Anonymisierung): Personen, Klassen und Begriffe → Code.
pub fn anonymize_mapping(vault: &ProjectVault) -> Vec<(String, String)> {
    let mut out = person_forward(vault);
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
        person_forward(vault)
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
    let s: String = apply(stem, mapping, false)
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    if s.trim().is_empty() {
        "datei".to_string()
    } else {
        s
    }
}

/// Personen: (Originaltext, Code).
/// Texte, die auf mehrere Personen passen, werden übersprungen.
/// Namensteile (`-VN1` …) kommen erst mit dem neuen Hinweg dazu.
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
            Email(_) => 4,
            EmailLocal(_) => 5,
            Matriculation => 6,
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
    let mut out: Vec<(String, String)> = map
        .into_iter()
        .filter(|(k, _)| !ambiguous.contains(k))
        .map(|(_, (_, orig, code, _))| (orig, code))
        .collect();
    sort_longest_first(&mut out);
    out
}

/// Rückwärts-Mapping (De-Anonymisierung): alle je vergebenen Codes, auch
/// inaktive, plus die erfundenen Namen aus Version 1.
pub fn deanonymize_mapping(vault: &ProjectVault) -> Vec<(String, String)> {
    let mut out = person_reverse(vault);
    for t in vault.placeholders.iter().filter(|p| p.person_id.is_none() && p.kind != PlaceholderKind::Ambiguous) {
        if !out.iter().any(|(k, _)| k.eq_ignore_ascii_case(&t.code)) {
            out.push((t.code.clone(), t.original.clone()));
        }
    }
    sort_longest_first(&mut out);
    out
}

/// Personen rückwärts: Code → Originaltext; dazu die erfundenen Namen aus
/// Version 1 → heutiger Name. Mehrdeutige erfundene Namen werden ausgelassen.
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
        for (real, code) in &fwd {
            assert!(rev.iter().any(|(c, r)| c == code && r == real), "{code}");
        }
    }

    #[test]
    fn duplicate_first_name_is_ambiguous_and_skipped() {
        let mut v = ProjectVault::new("Test");
        v.persons.push(Person::new("Anna", "Müller"));
        v.persons.push(Person::new("Anna", "Schulz"));
        v.sync_codes().unwrap();
        let m = anonymize_mapping(&v);
        // "anna" allein darf nicht einer Person zugeordnet werden
        assert!(!m.iter().any(|(k, _)| k == "Anna"));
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
        let stem = output_stem("Müller_Anna_Pruefung", &anonymize_mapping(&v));
        assert_eq!(stem, format!("{code}-NN_{code}-VN_Pruefung"));
        let back = output_stem(&stem, &deanonymize_mapping(&v));
        assert_eq!(back, "Müller_Anna_Pruefung");
    }

    /// Projekte aus Version 1: die erfundenen Namen gehen weiterhin zurück.
    #[test]
    fn legacy_pseudonyms_still_deanonymize() {
        let mut v = vault_with_person();
        let id = v.persons[0].id;
        v.pseudonyms.push(PseudonymAssignment { person_id: id, first_name: "Vera".into(), last_name: "Lindner".into() });
        let rev = deanonymize_mapping(&v);
        assert_eq!(apply_to_text("Vera Lindner (vera.lindner@anonym.invalid)", &rev), "Anna Müller (anna.mueller@schule.ch)");
        assert!(!anonymize_mapping(&v).iter().any(|(_, c)| c.contains("Vera")), "neue Exporte nur mit Codes");
    }
}
