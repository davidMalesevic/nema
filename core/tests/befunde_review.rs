//! Befunde zu Review und Kontrolle (A6, A8, A9, A15). A6 braucht nur
//! Schnittstellen aus 0.1.6; die übrigen prüfen das neue Review in `core`
//! (in 0.1.6 lag die Logik in der Oberfläche).

mod common;
use common::*;
use nema_core::formats::scan_fuzzy;
use nema_core::mapping::person_mapping;
use nema_core::roster::Roster;
use nema_core::{runs, Person, ProjectVault, VaultStore};

fn project(persons: Vec<Person>) -> ProjectVault {
    let mut roster = Roster::default();
    let class = roster.add_class_with("INF 24a", persons);
    let mut v = ProjectVault::new("Test");
    v.link_class(class, &roster);
    v
}

/// A6: Benutzernamen wie `nmuster`, `ninamuster`, auch in Pfaden, erscheinen
/// im Review.
#[test]
fn a6_usernames_are_suggested() {
    let v = project(vec![Person::new("Nina", "Muster")]);
    let d = TmpDir::new("a6");
    let f = d.join("abgabe.txt");
    std::fs::write(&f, "Login nmuster, Pfad C:\\Users\\ninamuster\\Desktop, Kürzel n.muster und musternina.").unwrap();
    let hits = scan_fuzzy(&f, &person_mapping(&v, true)).unwrap();
    let found: Vec<String> = hits.iter().map(|h| h.matched.to_lowercase()).collect();
    for u in ["nmuster", "ninamuster", "n.muster", "musternina"] {
        assert!(found.iter().any(|x| x == u), "{u} fehlt: {found:?}");
    }
}

// ------------------------------------------------------------ ab hier neue Schnittstellen

use nema_core::fuzzy::Source;
use nema_core::review::{Decision, Review};

struct Setup {
    _d: TmpDir,
    _store: VaultStore,
    vault: ProjectVault,
    files: Vec<std::path::PathBuf>,
    export: runs::Export,
}

fn export(name: &str, persons: &[(&str, &str)], files: &[(&str, &str)]) -> Setup {
    let d = TmpDir::new(name);
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut v = store.create_project("Test").unwrap();
    for (f, l) in persons {
        v.persons.push(Person::new(*f, *l));
    }
    store.save_project(&v).unwrap();
    let orig = d.join("orig");
    let mut paths = Vec::new();
    for (rel, text) in files {
        let p = orig.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        paths.push(p);
    }
    let export = runs::export_anonymized(&store, v.id, "Export", &paths, &d.join("export")).unwrap();
    let vault = store.load_project(v.id).unwrap();
    Setup { _d: d, _store: store, vault, files: paths, export }
}

fn select(r: &mut Review, matched: &str) {
    for i in &mut r.items {
        i.selected = i.matched == matched && i.decision == Decision::Open;
    }
}

/// A8: Review in zwei Durchgängen. Der zweite Durchgang behält den ersten.
#[test]
fn a8_two_passes_keep_both() {
    let s = export("a8", &[("Nina", "Muster")], &[("a.txt", "Abgabe von Ninna. Später korrigiert von Mustter.")]);
    let mut r = Review::new(&s.vault, &s.files, &s.export);
    assert!(r.items.iter().any(|i| i.matched == "Ninna") && r.items.iter().any(|i| i.matched == "Mustter"), "{:?}", r.items);
    select(&mut r, "Ninna");
    assert_eq!(r.apply_selected(&s.vault).rewritten, 1);
    select(&mut r, "Mustter");
    assert_eq!(r.apply_selected(&s.vault).rewritten, 1);
    let out = std::fs::read_to_string(s.export.outputs[0].as_ref().unwrap()).unwrap();
    assert!(!out.contains("Ninna") && !out.contains("Mustter"), "{out}");
}

/// A9: Tippfehler in Datei- und Ordnernamen; bestätigt benennen sie die
/// Ausgabe um.
#[test]
fn a9_typos_in_names() {
    let s = export("a9", &[("Anna", "Müller")], &[("Mueler/Mueler_Abgabe.txt", "Inhalt ohne Namen."), ("Mueler/andere.txt", "nichts"), ("liste.txt", "nichts")]);
    let mut r = Review::new(&s.vault, &s.files, &s.export);
    let locs: Vec<&str> = r.items.iter().filter(|i| i.matched == "Mueler").map(|i| i.location.as_str()).collect();
    assert!(locs.contains(&"Dateiname") && locs.contains(&"Ordnername"), "{:?}", r.items);
    select(&mut r, "Mueler");
    r.apply_selected(&s.vault);
    r.recheck(&s.vault).unwrap();
    let mut all = Vec::new();
    let mut stack = vec![s.export.folder.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            all.push(p.strip_prefix(&s.export.folder).unwrap().to_string_lossy().into_owned());
            if p.is_dir() {
                stack.push(p);
            }
        }
    }
    assert!(all.iter().all(|p| !p.contains("Mueler")), "{all:?}");
    assert_eq!(all.iter().filter(|p| p.ends_with(".txt")).count(), 3, "{all:?}");
    assert!(r.is_done(), "{:?}", r.items);
}

/// «Unbedenklich»: erledigt für diesen Export, kein Fund mehr in der
/// Schlusskontrolle; dann ist das Review fertig.
#[test]
fn harmless_clears_finding() {
    let s = export("harmlos", &[("Max", "Lang")], &[("a.txt", "Max Lang: max. 2 Punkte.")]);
    assert!(!s.export.findings.is_empty(), "Kontrolle meldet «max»");
    let mut r = Review::new(&s.vault, &s.files, &s.export);
    assert!(r.items.iter().any(|i| i.source == Source::Kleinschreibung && i.matched == "max"), "{:?}", r.items);
    assert!(r.open_findings().count() > 0);
    for i in &mut r.items {
        i.selected = i.source == Source::Kleinschreibung;
    }
    r.mark_selected_harmless();
    r.recheck(&s.vault).unwrap();
    assert_eq!(r.open_findings().count(), 0, "{:?}", r.items);
    assert!(r.is_done(), "{:?}", r.items);
    // Original unverändert im Export: «max.» steht noch da
    assert!(std::fs::read_to_string(s.export.outputs[0].as_ref().unwrap()).unwrap().contains("max. 2"));
}

/// Datei nicht lesbar bei der Tippfehler-Suche: wird gemeldet, nicht übergangen.
#[test]
fn unreadable_file_is_reported() {
    let s = export("unlesbar", &[("Nina", "Muster")], &[("a.txt", "Nina Muster")]);
    std::fs::remove_file(&s.files[0]).unwrap();
    let r = Review::new(&s.vault, &s.files, &s.export);
    assert!(r.items.iter().any(|i| i.source == Source::NichtDurchsucht && i.decision == Decision::Open), "{:?}", r.items);
    assert!(!r.is_done());
}

/// A15: Findet die Kontrolle etwas, ist der Export nicht fertig; die Funde
/// stehen mit Datei und Stelle im Review.
#[test]
fn a15_findings_block_release() {
    let d = TmpDir::new("a15");
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut v = store.create_project("Test").unwrap();
    v.persons.push(Person::new("Nina", "Muster"));
    store.save_project(&v).unwrap();
    // Name in einem eingebetteten Objekt, das Nema nicht lesen kann (UTF-16)
    let utf16: Vec<u8> = "Nina Muster".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let f = d.join("a.docx");
    docx_with(&f, "<w:p><w:r><w:t>Text</w:t></w:r></w:p>", &[("word/embeddings/oleObject1.bin", &utf16)]);
    let export = runs::export_anonymized(&store, v.id, "Export", std::slice::from_ref(&f), &d.join("export")).unwrap();
    let vault = store.load_project(v.id).unwrap();
    let r = Review::new(&vault, &[f], &export);
    let found: Vec<_> = r.open_findings().collect();
    assert!(!found.is_empty() && !r.is_done(), "{:?}", r.items);
    assert!(found.iter().all(|i| i.output.starts_with(&export.folder) && !i.location.is_empty()), "{found:?}");
    let _ = &store;
}
