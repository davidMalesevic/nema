//! Gespeicherte Schreibweisen (0.2.1): Im Review bestätigte Tippfehler und
//! Benutzernamen werden bei der Person gemerkt und künftig ohne Review ersetzt.

mod common;
use common::*;
use nema_core::fuzzy::Source;
use nema_core::review::{Decision, Review};
use nema_core::{runs, Person, VaultStore};
use std::path::PathBuf;
use uuid::Uuid;

struct Setup {
    d: TmpDir,
    store: VaultStore,
    class: Uuid,
    project: Uuid,
}

fn setup(name: &str, persons: &[(&str, &str)]) -> Setup {
    let d = TmpDir::new(name);
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut roster = store.load_roster().unwrap();
    let class = roster.add_class_with("INF 24a", persons.iter().map(|(f, l)| Person::new(*f, *l)).collect());
    store.save_roster(&roster).unwrap();
    let project = new_project(&store, class, "Erste Prüfung");
    Setup { d, store, class, project }
}

fn new_project(store: &VaultStore, class: Uuid, name: &str) -> Uuid {
    let mut v = store.create_project(name).unwrap();
    v.link_class(class, &store.load_roster().unwrap());
    store.save_project(&v).unwrap();
    v.id
}

/// Export einer Datei; gibt Review, Ausgabetext und Originalpfad zurück.
fn export(s: &Setup, project: Uuid, tag: &str, text: &str) -> (Review, String, PathBuf) {
    let f = s.d.join(&format!("in-{tag}/abgabe.txt"));
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, text).unwrap();
    let e = runs::export_anonymized(&s.store, project, tag, std::slice::from_ref(&f), &s.d.join(&format!("out-{tag}"))).unwrap();
    let vault = s.store.load_project(project).unwrap();
    let r = Review::new(&vault, std::slice::from_ref(&f), &e);
    let out = std::fs::read_to_string(e.outputs[0].as_ref().unwrap()).unwrap();
    (r, out, e.outputs[0].clone().unwrap())
}

fn confirm(s: &Setup, project: Uuid, r: &mut Review, matched: &str) {
    for i in &mut r.items {
        i.selected = i.matched == matched && i.decision == Decision::Open;
    }
    assert!(r.items.iter().any(|i| i.selected), "{matched} nicht im Review: {:?}", r.items);
    r.apply_selected(&s.store.load_project(project).unwrap());
}

fn code(s: &Setup, project: Uuid, last: &str) -> String {
    let v = s.store.load_project(project).unwrap();
    v.code_for(v.persons.iter().find(|p| p.last_name == last).unwrap().id).unwrap().to_string()
}

/// Einmal bestätigt, beim nächsten Export ohne Review ersetzt, auch in
/// einem anderen Projekt derselben Klasse; zurück kommt der richtige Name.
#[test]
fn confirmed_typo_is_remembered() {
    let s = setup("merken", &[("Nina", "Muster"), ("Max", "Lang")]);
    let (mut r, _, _) = export(&s, s.project, "a", "Abgabe von Ninna, korrigiert von Mustter.");
    confirm(&s, s.project, &mut r, "Ninna");
    confirm(&s, s.project, &mut r, "Mustter");
    assert_eq!(r.remember_variants(&s.store, s.project).unwrap(), 2);
    // gespeichert in der Klassenliste
    let roster = s.store.load_roster().unwrap();
    let nina = roster.class(s.class).unwrap().persons.iter().find(|p| p.last_name == "Muster").unwrap();
    assert_eq!(nina.variants.len(), 2, "{:?}", nina.variants);

    // nächster Export im selben Projekt: ersetzt, kein Review-Eintrag
    let c = code(&s, s.project, "Muster");
    let (r, out, path) = export(&s, s.project, "b", "Ninna und MUSTTER.");
    assert_eq!(out, format!("{c}-VN und {c}-NN."));
    assert!(!r.items.iter().any(|i| i.source == Source::Tippfehler), "{:?}", r.items);

    // Rückweg: der richtige Name
    let (_, back) = runs::deanonymize_files(&s.store, s.project, "zurück", &[path], &s.d.join("back")).unwrap();
    let back_file = std::fs::read_dir(&back).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_to_string(back_file).unwrap(), "Nina und Muster.");

    // anderes Projekt derselben Klasse
    let other = new_project(&s.store, s.class, "Zweite Prüfung");
    let c2 = code(&s, other, "Muster");
    let (_, out, _) = export(&s, other, "c", "Von Ninna.");
    assert_eq!(out, format!("Von {c2}-VN."));
}

/// Benutzernamen werden als Grundcode gemerkt.
#[test]
fn confirmed_username_is_remembered() {
    let s = setup("benutzer", &[("Nina", "Muster")]);
    let (mut r, _, _) = export(&s, s.project, "a", "Login ninamuster");
    confirm(&s, s.project, &mut r, "ninamuster");
    assert_eq!(r.remember_variants(&s.store, s.project).unwrap(), 1);
    let c = code(&s, s.project, "Muster");
    let (_, out, _) = export(&s, s.project, "b", "Login ninamuster");
    assert_eq!(out, format!("Login {c}"));
}

/// «Unbedenklich», abgeschaltetes Merken und Wörter in Kleinschreibung
/// werden nicht gespeichert.
#[test]
fn only_confirmed_replacements_are_remembered() {
    let s = setup("nicht-merken", &[("Nina", "Muster"), ("Max", "Lang")]);
    let (mut r, _, _) = export(&s, s.project, "a", "Ninna. Mustter. max. 2 Punkte.");
    for i in &mut r.items {
        i.selected = i.matched == "Ninna" || i.source == Source::Kleinschreibung;
    }
    r.mark_selected_harmless();
    confirm(&s, s.project, &mut r, "Mustter");
    r.remember = false;
    assert_eq!(r.remember_variants(&s.store, s.project).unwrap(), 0);
    r.remember = true;
    assert_eq!(r.remember_variants(&s.store, s.project).unwrap(), 1);
    let v = s.store.load_project(s.project).unwrap();
    let all: Vec<&str> = v.persons.iter().flat_map(|p| p.variants.iter().map(|v| v.text.as_str())).collect();
    assert_eq!(all, ["Mustter"]);
}

/// Passt eine gespeicherte Schreibweise auf zwei Personen, wird sie nicht
/// ersetzt, sondern wieder zum Prüfen vorgelegt.
#[test]
fn ambiguous_variant_is_not_replaced() {
    let s = setup("mehrdeutig", &[("Anna", "Müller"), ("Lea", "Mühler")]);
    let mut roster = s.store.load_roster().unwrap();
    for p in &mut roster.classes[0].persons {
        assert!(p.add_variant("Müler", nema_core::person::NamePart::Last));
    }
    s.store.save_roster(&roster).unwrap();
    let mut v = s.store.load_project(s.project).unwrap();
    v.sync_with_roster(&roster);
    s.store.save_project(&v).unwrap();
    let (r, out, _) = export(&s, s.project, "a", "Abgabe Müler.");
    assert!(out.contains("Müler"), "{out}");
    assert!(r.items.iter().any(|i| i.matched == "Müler"), "{:?}", r.items);
}

/// Eine Schreibweise, die selbst ein Name ist, wird nicht gespeichert.
#[test]
fn variant_equal_to_name_is_rejected() {
    let mut p = Person::new("Nina", "Muster");
    assert!(!p.add_variant("nina", nema_core::person::NamePart::First));
    assert!(!p.add_variant("Muster, Nina", nema_core::person::NamePart::LastFirst));
    assert!(!p.add_variant("Ni", nema_core::person::NamePart::First));
    assert!(p.add_variant("Ninna", nema_core::person::NamePart::First));
    assert!(!p.add_variant("NINNA", nema_core::person::NamePart::First));
}
