//! Die Beispiele aus dem README («Was ersetzt wird») stimmen.

mod common;
use common::*;
use nema_core::mapping::anonymize_mapping;
use nema_core::{Person, ProjectVault};

#[test]
fn readme_examples() {
    let mut v = ProjectVault::new("Test");
    let mut p = Person::new("Nina", "Muster");
    p.emails.push("nina.muster@schule.ch".into());
    v.persons.push(p);
    v.sync_codes().unwrap();
    let c = v.code_for(v.persons[0].id).unwrap().to_string();
    let d = TmpDir::new("readme");
    let src = d.join("Muster_Nina.txt");
    std::fs::write(&src, "Nina Muster hat Aufgabe 3 gelöst. Muster, Nina. Nina. Muster. nina.muster@schule.ch").unwrap();
    let m = anonymize_mapping(&v);
    let out = nema_core::formats::output_paths(std::slice::from_ref(&src), &d.join("export"), &m, "_anonym");
    std::fs::create_dir_all(out[0].parent().unwrap()).unwrap();
    nema_core::formats::process_file(&src, &out[0], &m).unwrap();
    let text = std::fs::read_to_string(&out[0]).unwrap();
    assert_eq!(text, format!("{c} hat Aufgabe 3 gelöst. {c}-NNVN. {c}-VN. {c}-NN. {}-em@anonym.invalid", c.to_lowercase()));
    let ident = c.replace('-', "_");
    assert_eq!(out[0].file_name().unwrap().to_string_lossy(), format!("{c}_anonym.txt"));
    let py = d.join("a.py");
    std::fs::write(&py, "nina = 1\n").unwrap();
    nema_core::formats::process_file(&py, &d.join("b.py"), &m).unwrap();
    assert_eq!(std::fs::read_to_string(d.join("b.py")).unwrap(), format!("{ident}_VN = 1\n"));
}
