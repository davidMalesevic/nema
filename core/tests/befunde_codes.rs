//! Befunde zu Codes und Datenmodell (C6).

use nema_core::mapping::{anonymize_mapping, apply_to_text};
mod common;
use common::*;
use nema_core::runs;
use nema_core::VaultStore;
use nema_core::roster::Roster;
use nema_core::{Person, ProjectVault};

/// C6: Platzhalter für Klassen, Begriffe und Matrikelnummern dürfen nicht in
/// jedem Projekt gleich sein (sonst lassen sich Exporte verschiedener
/// Projekte verknüpfen).
#[test]
fn c6_placeholders_differ_between_projects() {
    let mut roster = Roster::default();
    let mut p = Person::new("Nina", "Muster");
    p.matriculation = Some("123456".into());
    let class = roster.add_class_with("INF 24a", vec![p]);
    roster.add_term("Berufsschule Beispielstadt").unwrap();

    let text = "INF 24a, Berufsschule Beispielstadt, Matrikel 123456";
    let words = |s: &str| s.split([' ', ',']).filter(|w| w.contains('-')).map(str::to_string).collect::<Vec<_>>();
    // Codes sind zufällig: zwei Projekte können zufällig denselben ziehen
    // (1 zu 529). Geprüft wird darum über zehn Projekte, dass die Codes
    // je Art nicht immer gleich sind (in 0.1.6 waren sie es).
    let results: Vec<Vec<String>> = (0..10)
        .map(|i| {
            let mut v = ProjectVault::new(&format!("Projekt {i}"));
            v.link_class(class, &roster);
            words(&apply_to_text(text, &anonymize_mapping(&v)))
        })
        .collect();
    for kind in 0..3 {
        assert_eq!(results[0].len(), 3, "{:?}", results[0]);
        let mut distinct: Vec<&String> = results.iter().map(|r| &r[kind]).collect();
        distinct.sort();
        distinct.dedup();
        assert!(distinct.len() >= 5, "Platzhalter wiederholen sich über Projekte: {results:?}");
    }
}


/// Zuerst speichern, dann exportieren: Codes, die erst beim Export vergeben
/// werden, stehen danach im Tresor.
#[test]
fn codes_are_saved_before_export() {
    let d = TmpDir::new("codes-save");
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut vault = store.create_project("Test").unwrap();
    vault.persons.push(Person::new("Nina", "Muster"));
    store.save_project(&vault).unwrap(); // ohne Codes gespeichert
    let work = d.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let f = work.join("a.txt");
    std::fs::write(&f, "Abgabe von Nina Muster").unwrap();
    let export = runs::export_anonymized(&store, vault.id, "Lauf", &[f], &d.join("out")).unwrap();
    let out = std::fs::read_to_string(export.folder.join("a_anonym.txt")).unwrap();
    let saved = store.load_project(vault.id).unwrap();
    let code = saved.code_for(saved.persons[0].id).expect("Code gespeichert").to_string();
    assert_eq!(out, format!("Abgabe von {code}"));
}

/// Schlägt das Speichern fehl, bricht der Export ab und schreibt nichts.
#[cfg(unix)]
#[test]
fn export_aborts_when_codes_cannot_be_saved() {
    use std::os::unix::fs::PermissionsExt;
    let d = TmpDir::new("codes-fail");
    let vault_dir = d.join("vault");
    let store = VaultStore::init(&vault_dir, false, Some("passwort-123")).unwrap();
    let mut vault = store.create_project("Test").unwrap();
    vault.persons.push(Person::new("Nina", "Muster"));
    store.save_project(&vault).unwrap();
    let work = d.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let f = work.join("a.txt");
    std::fs::write(&f, "Abgabe von Nina Muster").unwrap();
    let projects = vault_dir.join("projects");
    let file = projects.join(format!("{}.nema", vault.id));
    let saved = std::fs::read(&file).unwrap();
    std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out_root = d.join("out");
    let res = runs::export_anonymized(&store, vault.id, "Lauf", &[f], &out_root);
    std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(res, Err(runs::RunError::Store(_))), "Export trotz Speicherfehler: {:?}", res.as_ref().err());
    assert!(!out_root.exists() || std::fs::read_dir(&out_root).unwrap().next().is_none(), "nichts geschrieben");
    // alte Tresordatei unverändert und lesbar
    assert_eq!(std::fs::read(&file).unwrap(), saved);
    assert_eq!(store.load_project(vault.id).unwrap().persons.len(), 1);
}
