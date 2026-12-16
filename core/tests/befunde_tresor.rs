//! Befunde zum Tresor (Phase 7): Dateien an ihren Platz gebunden, Argon2-
//! Parameter gespeichert, Passwortlänge, Dateirechte.

mod common;
use common::*;
use nema_core::VaultStore;

/// Die Datei von Projekt A darf sich nicht als Projekt B laden lassen.
#[test]
fn project_file_swap_is_detected() {
    let d = TmpDir::new("tausch");
    let dir = d.join("vault");
    let store = VaultStore::init(&dir, false, Some("passwort-123")).unwrap();
    let a = store.create_project("A").unwrap();
    let b = store.create_project("B").unwrap();
    let pa = dir.join("projects").join(format!("{}.nema", a.id));
    let pb = dir.join("projects").join(format!("{}.nema", b.id));
    std::fs::copy(&pa, &pb).unwrap();
    assert!(store.load_project(b.id).is_err(), "Datei von A als B geladen");
}

/// Klassenliste und Protokoll dürfen sich nicht gegenseitig ersetzen lassen.
#[test]
fn file_kind_swap_is_detected() {
    let d = TmpDir::new("tausch-art");
    let dir = d.join("vault");
    let store = VaultStore::init(&dir, false, Some("passwort-123")).unwrap();
    // Index (Liste von Projekten) und Klassenliste: beides JSON, gleicher Schlüssel
    store.save_roster(&Default::default()).unwrap();
    std::fs::copy(dir.join("index.nema"), dir.join("runs.nema")).unwrap();
    assert!(store.list_runs().is_err(), "Index als Protokoll geladen");
}

/// Ein neues Backup-Passwort braucht mindestens 12 Zeichen.
#[test]
fn new_password_needs_12_chars() {
    let d = TmpDir::new("pw");
    assert!(VaultStore::init(&d.join("v"), false, Some("elf-zeichen")).is_err());
    assert!(VaultStore::init(&d.join("w"), false, Some("zwoelf-zeich")).is_ok());
}

/// Die Argon2-Parameter stehen in key.meta.
#[test]
fn argon2_params_in_key_meta() {
    let d = TmpDir::new("argon");
    let dir = d.join("vault");
    VaultStore::init(&dir, false, Some("passwort-123")).unwrap();
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("key.meta")).unwrap()).unwrap();
    assert!(meta.get("argon2").is_some(), "{meta}");
}

/// Unix: Tresordateien 0600, Ordner 0700.
#[cfg(unix)]
#[test]
fn vault_permissions() {
    use std::os::unix::fs::PermissionsExt;
    let d = TmpDir::new("rechte");
    let dir = d.join("vault");
    let store = VaultStore::init(&dir, false, Some("passwort-123")).unwrap();
    store.create_project("A").unwrap();
    store.save_roster(&Default::default()).unwrap();
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("projects")), 0o700);
    for e in std::fs::read_dir(&dir).unwrap().chain(std::fs::read_dir(dir.join("projects")).unwrap()) {
        let p = e.unwrap().path();
        if p.is_file() {
            assert_eq!(mode(&p), 0o600, "{}", p.display());
        }
    }
}
