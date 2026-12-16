//! Befunde zum Lauf: defekte Datei (C7).

mod common;
use common::*;
use nema_core::runs;
use nema_core::{Person, VaultStore};

#[test]
fn c7_broken_file_does_not_abort_run() {
    let d = TmpDir::new("c7");
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut vault = store.create_project("Test").unwrap();
    vault.persons.push(Person::new("Nina", "Muster"));
    vault.sync_codes().unwrap();
    store.save_project(&vault).unwrap();

    let work = d.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let good = work.join("a_gut.docx");
    docx_with(&good, "<w:p><w:r><w:t>Nina Muster</w:t></w:r></w:p>", &[]);
    let bad = work.join("b_kaputt.docx");
    std::fs::write(&bad, b"kein zip").unwrap();
    let out_root = d.join("out");
    let res = runs::export_anonymized(&store, vault.id, "Lauf", &[good, bad], &out_root);
    let runs::Export { record: rec, folder, .. } = res.expect("Lauf läuft trotz defekter Datei durch");
    assert!(rec.entries[1].error.is_some(), "Fehler pro Datei protokolliert");
    assert_eq!(rec.entries.len(), 2);
    assert!(folder.join("a_gut_anonym.docx").exists());
    assert!(!folder.join("b_kaputt_anonym.docx").exists(), "unfertige Ausgabe gelöscht");
    let runs = store.list_runs().unwrap();
    assert_eq!(runs.len(), 1, "Lauf protokolliert");
}
