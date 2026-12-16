//! Rendert alle Screens headless (Hell + Dunkel) als PNG, zum Vergleich mit
//! docs/UI Design. Braucht eine GPU bzw. einen Software-Renderer, darum `#[ignore]`:
//!
//!     cargo test -p nema-app shots -- --ignored
//!
//! Ausgabe: target/shots/ (oder $NEMA_SHOT_DIR). Arbeitet nur in einem
//! temporären Tresor und ohne Zugriff auf den OS-Schlüsselbund.

use super::*;
use nema_core::runs::{RunDirection, RunEntry, RunRecord};

fn save_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("PNG anlegen");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().expect("PNG-Header").write_image_data(rgba).expect("PNG-Daten");
}

fn demo_store(dir: &std::path::Path) -> VaultStore {
    let _ = std::fs::remove_dir_all(dir);
    let store = VaultStore::init(dir, false, Some("demo-passwort-1")).expect("Demo-Tresor");
    let mut v = store.create_project("Klassenarbeit 2026").expect("Projekt");
    for (first, last, mail, matr) in [
        ("Anna", "Müller", Some("a.mueller@schule.ch"), Some("2024-017")),
        ("Jonas", "Keller", Some("j.keller@schule.ch"), Some("2024-021")),
        ("Mara", "Frei", None, None),
    ] {
        let mut person = Person::new(first, last);
        person.emails.extend(mail.map(str::to_string));
        person.matriculation = matr.map(str::to_string);
        if last == "Müller" {
            person.add_variant("Müler", nema_core::person::NamePart::Last);
        }
        v.persons.push(person);
    }
    // Klassen: die ersten beiden Personen gehören zur Klasse «INF 24a», Mara ist Einzelperson
    let mut roster = Roster::default();
    let class = roster.add_class_with("INF 24a", v.persons[..2].to_vec());
    let other = roster.add_class("MED 25b");
    for (first, last) in [("Lea", "Baumann"), ("Noah", "Gerber"), ("Sara", "Hug"), ("Tim", "Wyss")] {
        roster.class_mut(other).expect("Klasse").persons.push(Person::new(first, last));
    }
    roster.add_term("Berufsschule Musterstadt").expect("Begriff");
    store.save_roster(&roster).expect("Klassen speichern");
    v.link_class(class, &roster);
    store.save_project(&v).expect("speichern");
    store.create_project("Probe Mathe 3b").expect("Projekt 2");

    let run = |when: &str, label: &str, project: &str, direction, files: usize, repl: usize, tokens: &[&str]| RunRecord {
        id: Uuid::new_v4(),
        project_id: v.id,
        project_name: project.to_string(),
        label: label.to_string(),
        direction,
        created_at: when.parse().expect("Zeitstempel"),
        entries: (0..files)
            .map(|i| RunEntry {
                source: format!("arbeit_{i}.docx"),
                output: format!("arbeit_{i}_anonym.docx"),
                replacements: if i == 0 { repl } else { 0 },
                replaced_tokens: if i == 0 { tokens.iter().map(|s| s.to_string()).collect() } else { Vec::new() },
                residuals: Vec::new(),
                warnings: Vec::new(),
                error: None,
                audit_findings: 0,
            })
            .collect(),
        notes: Vec::new(),
    };
    for r in [
        run("2026-10-28T14:20:00Z", "Test Geschichte", "Klassenarbeit 2026", RunDirection::Anonymize, 2, 4, &["LE-K7M", "LE-3BD"]),
        run("2026-11-05T09:31:00Z", "Probe Mathe 3b", "Probe Mathe 3b", RunDirection::Anonymize, 3, 7, &["LE-QW4", "LE-9HT"]),
        run("2026-11-12T16:05:00Z", "Klassenarbeit 1", "Klassenarbeit 2026", RunDirection::Deanonymize, 5, 12, &["LE-K7M", "LE-RC6", "LE-3BD"]),
        run("2026-11-13T12:48:00Z", "Klassenarbeit 1", "Klassenarbeit 2026", RunDirection::Anonymize, 5, 12, &["LE-K7M", "LE-RC6", "LE-3BD"]),
    ] {
        store.log_run(&r).expect("Lauf protokollieren");
    }
    store
}

fn hit(location: &str, context: &str, matched: &str, replacement: &str, similarity: f32) -> nema_core::review::Item {
    nema_core::review::Item {
        source: nema_core::fuzzy::Source::Tippfehler,
        input: Some(PathBuf::from("/tmp/arbeit.docx")),
        output: PathBuf::from("/tmp/Nema/arbeit_anonym.docx"),
        location: location.into(),
        matched: matched.into(),
        identifier: replacement.into(),
        replacement: Some(replacement.into()),
        context: context.into(),
        similarity: Some(similarity),
        decision: nema_core::review::Decision::Open,
        selected: true,
    }
}

fn main_app(store: &VaultStore, mode: Mode) -> App {
    let mut app = App::blank(PathBuf::from("/home/demo/.local/share/nema"), true);
    app.mode_override = Some(mode);
    app.open_path = |_| Ok(());
    app.enter_main(store.clone());
    app
}

/// Wie nach einem Export mit vier möglichen Tippfehlern.
fn with_export(app: &mut App, home: &std::path::Path) {
    let root = home.join("Dokumente/Schule/Klassenarbeit_2026");
    app.vault.as_mut().expect("Projekt").folder = Some(root.clone());
    app.docs = (1..=5)
        .map(|i| DocItem { path: root.join(format!("Abgaben/Arbeit_{i}_Gruppe_A.docx")), selected: i != 3 })
        .collect();
    let mut items = vec![
        hit("Absatz 3", "…Müler unterschrieb…", "Müler", "LE-K7M-NN", 0.91),
        hit("Seite 2", "…Frau Kelller notierte…", "Kelller", "LE-3BD-NN", 0.88),
        hit("Absatz 7", "…Anna Mühler hat…", "Mühler", "LE-K7M-NN", 0.84),
    ];
    items[1].selected = false;
    app.review = Some(nema_core::review::Review::from_items(root.join("Nema/Für die KI/PRUEFEN_Nema-Export_20261215-101500"), items));
    app.export_outcome = Some(Outcome {
        folder: root.join("Nema/Für die KI/PRUEFEN_Nema-Export_20261215-101500"),
        items: vec![
            ResultItem {
                kind: Msg::Warning,
                head: "Fertig, aber bitte prüfen, bevor du den Ordner weitergibst.".into(),
                detail: "4 Dateien, 12 Ersetzungen  →  ~/Dokumente/Schule/Klassenarbeit_2026/Nema/Für die KI/PRUEFEN_Nema-Export_20261215-101500".into(),
            },
        ],
    });
    app.set_status(Status::Warning, "Anonymisiert: 4 Dateien, 12 Ersetzungen, 3 Punkte zu prüfen");
}

/// Sicherheitsnetz: kein Zugriff auf den echten OS-Schlüsselbund, kein echter Tresor.
fn isolate() {
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent-nema-tests");
}

/// Klicks und Tastatur auf den selbst gemalten Bedienelementen (ohne Rendering).
#[test]
fn bedienung() {
    use egui_kittest::kittest::Queryable as _;
    isolate();
    let tmp = std::env::temp_dir().join(format!("nema-ui-test-{}", std::process::id()));
    let store = demo_store(&tmp);
    let app = main_app(&store, Mode::Light);
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1024.0, 900.0))
        .build_state(|ctx, app: &mut App| app.ui(ctx), app);
    harness.run_steps(4);

    // Ansichten in der Seitenleiste
    harness.get_by_label("Protokoll").click();
    harness.run_steps(3);
    assert_eq!(harness.state().view, View::Log);
    harness.get_by_label("Klassen & Begriffe").click();
    harness.run_steps(3);
    assert_eq!(harness.state().view, View::Classes);
    harness.get_by_label("Klassenarbeit 2026").click();
    harness.run_steps(3);
    assert_eq!(harness.state().view, View::Project);

    // Schritt 1: Klasse im Projekt verknüpfen und wieder lösen
    assert_eq!(harness.state().vault.as_ref().unwrap().persons.len(), 3);
    harness.get_by_label("MED 25b · 4").click();
    harness.run_steps(3);
    assert_eq!(harness.state().vault.as_ref().unwrap().persons.len(), 7);
    harness.get_by_label("MED 25b · 4").click();
    harness.run_steps(3);
    assert_eq!(harness.state().vault.as_ref().unwrap().persons.len(), 3);
    harness.get_by_label("Klassen verwalten").click();
    harness.run_steps(3);
    assert_eq!(harness.state().view, View::Classes);

    // Projekt in der Seitenleiste wählen
    let second = harness.state().projects[1].id;
    harness.get_by_label("Probe Mathe 3b").click();
    harness.run_steps(3);
    assert_eq!(harness.state().selected, Some(second));
    assert_eq!(harness.state().view, View::Project);

    // Dialog «Projekt löschen»: Abbrechen und Esc lassen alles stehen
    harness.get_by_label("Projekt löschen").click();
    harness.run_steps(3);
    assert!((harness.state().confirm != Confirm::None));
    harness.get_by_label("Abbrechen").click();
    harness.run_steps(3);
    assert!(harness.state().confirm == Confirm::None);
    assert_eq!(harness.state().projects.len(), 2);

    harness.get_by_label("Projekt löschen").click();
    harness.run_steps(3);
    harness.key_press(egui::Key::Escape);
    harness.run_steps(3);
    assert!(harness.state().confirm == Confirm::None);
    assert_eq!(harness.state().projects.len(), 2);

    // Bestätigen per Tastatur: Fokus liegt auf «Abbrechen», Shift+Tab → «Projekt löschen», Enter
    harness.get_by_label("Projekt löschen").click();
    harness.run_steps(3);
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    harness.run_steps(2);
    harness.key_press(egui::Key::Enter);
    harness.run_steps(3);
    assert!(harness.state().confirm == Confirm::None);
    assert_eq!(harness.state().projects.len(), 1);
    assert_eq!(harness.state().projects[0].name, "Klassenarbeit 2026");
    assert!(harness.state().vault.is_some(), "nach dem Löschen ist das verbleibende Projekt offen");

    let _ = std::fs::remove_dir_all(&tmp);
}

static TEST_CLIPBOARD: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

fn test_clipboard() -> Result<Vec<PathBuf>, String> {
    Ok(TEST_CLIPBOARD.lock().unwrap().clone())
}

/// Der ganze Ablauf über die Oberfläche: Projekt aus Ordner, Prüfungen werden
/// eingelesen, anonymisieren, bewertete Dateien zurückholen; dazu Einfügen und Drop.
#[test]
fn ablauf_mit_projektordner() {
    use egui_kittest::kittest::Queryable as _;
    isolate();
    let tmp = std::env::temp_dir().join(format!("nema-ui-ablauf-{}", std::process::id()));
    let store = demo_store(&tmp.join("tresor"));
    let docs = tmp.join("Prüfungen M349");
    std::fs::create_dir_all(docs.join("Nema/Für die KI/alt")).unwrap();
    std::fs::write(docs.join("a.txt"), "Prüfung von Anna Müller\n").unwrap();
    // «Jonnas»: echter Tippfehler, damit das Review offen bleibt
    std::fs::write(docs.join("b.md"), "# Jonas Keller, Mitarbeit Jonnas\n").unwrap();
    std::fs::write(docs.join("notiz.doc"), b"").unwrap();
    std::fs::write(docs.join("Nema/Für die KI/alt/x.txt"), "alt").unwrap();

    let mut app = main_app(&store, Mode::Light);
    app.create_project_in(docs.clone());
    assert_eq!(app.projects.len(), 3);
    assert_eq!(app.vault.as_ref().unwrap().name, "Prüfungen M349");
    let names = |list: &[DocItem]| list.iter().map(|d| super::file_name(&d.path)).collect::<Vec<_>>();
    assert_eq!(names(&app.docs), ["a.txt", "b.md"], "Prüfungen eingelesen, Nemas Ausgaben und Unbekanntes nicht");
    // nochmals derselbe Ordner: öffnet das bestehende Projekt
    app.create_project_in(docs.clone());
    assert_eq!(app.projects.len(), 3);

    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(1024.0, 2400.0))
        .build_state(|ctx, app: &mut App| app.ui(ctx), app);
    harness.run_steps(4);

    // Ohne Personen kein Export
    harness.get_by_label("2 Dateien anonymisieren").click();
    harness.run_steps(3);
    assert!(harness.state().export_outcome.is_none());
    harness.get_by_label("INF 24a · 2").click();
    harness.run_steps(3);
    assert_eq!(harness.state().vault.as_ref().unwrap().persons.len(), 2);

    // Schritt 2: anonymisieren
    harness.get_by_label("2 Dateien anonymisieren").click();
    harness.run_steps(3);
    let export = harness.state().export_outcome.as_ref().expect("Export-Ergebnis").folder.clone();
    assert!(export.starts_with(docs.join("Nema/Für die KI")), "{}", export.display());
    // Review offen (mögliche Tippfehler): Ordner bleibt zur Prüfung markiert
    let export_name = export.file_name().unwrap().to_string_lossy().into_owned();
    assert!(harness.state().review.as_ref().is_some_and(|r| !r.is_done()), "{:?}", harness.state().review.as_ref().map(|r| &r.items));
    assert!(export_name.starts_with(nema_core::runs::REVIEW_PREFIX), "{export_name}");
    // Tippfehler ersetzen: Schreibweise wird bei der Person gemerkt, der Ordner freigegeben
    harness.get_by_label("Ausgewählte ersetzen").click();
    harness.run_steps(3);
    let jonas = |app: &App| app.roster.classes.iter().flat_map(|c| c.persons.iter()).find(|p| p.last_name == "Keller").cloned().unwrap();
    assert_eq!(jonas(harness.state()).variants.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(), ["Jonnas"], "{}", harness.state().status);
    assert!(harness.state().review.as_ref().is_some_and(|r| r.is_done()));
    let export = harness.state().export_outcome.as_ref().unwrap().folder.clone();
    assert!(!export.file_name().unwrap().to_string_lossy().starts_with(nema_core::runs::REVIEW_PREFIX));
    let vault = harness.state().vault.clone().unwrap();
    let anna = vault.code_for(vault.persons.iter().find(|p| p.last_name == "Müller").unwrap().id).unwrap().to_string();
    let out: Vec<PathBuf> = std::fs::read_dir(&export).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(out.len(), 2);
    let a_out = out.iter().find(|p| p.extension().unwrap() == "txt").unwrap();
    let text = std::fs::read_to_string(a_out).unwrap();
    assert!(text.contains(&anna) && !text.contains("Müller"), "{text}");
    assert_eq!(std::fs::read_to_string(docs.join("a.txt")).unwrap(), "Prüfung von Anna Müller\n", "Original unverändert");

    // Schritt 3: bewertete Datei in die Ablage legen, neu einlesen, Namen einsetzen
    let inbox = docs.join("Nema/Von der KI zurück");
    std::fs::create_dir_all(&inbox).unwrap();
    std::fs::write(inbox.join("bewertet.txt"), format!("Note 5.5 für {anna}\n")).unwrap();
    harness.get_all_by_label("Neu einlesen").nth(1).unwrap().click();
    harness.run_steps(3);
    assert_eq!(names(&harness.state().back_docs), ["bewertet.txt"]);
    harness.get_by_label("Namen in 1 Datei einsetzen").click();
    harness.run_steps(3);
    let back = harness.state().return_outcome.as_ref().unwrap_or_else(|| panic!("{}", harness.state().status)).folder.clone();
    assert!(back.starts_with(docs.join("Nema/Mit Namen")), "{}", back.display());
    let restored = std::fs::read_to_string(back.join("bewertet_deanonym.txt")).unwrap();
    assert_eq!(restored, "Note 5.5 für Anna Müller\n");
    assert_eq!(store.list_runs().unwrap().len(), 6, "beide Läufe im Protokoll");

    // Einfügen aus der Zwischenablage (wie Dolphin): nur Dokumente, keine Doppelten
    *TEST_CLIPBOARD.lock().unwrap() = vec![docs.join("a.txt"), docs.join("notiz.doc"), tmp.join("tresor")];
    harness.state_mut().clipboard_files = test_clipboard;
    harness.get_all_by_label("Einfügen").next().unwrap().click();
    harness.run_steps(3);
    assert_eq!(names(&harness.state().docs), ["a.txt", "b.md"]);
    assert!(harness.state().status_kind == Status::Warning, "notiz.doc übersprungen");
    TEST_CLIPBOARD.lock().unwrap().clear();
    harness.get_all_by_label("Einfügen").nth(1).unwrap().click();
    harness.run_steps(3);
    assert!(harness.state().status_kind == Status::Warning, "leere Zwischenablage → Hinweis");

    // Pfad per Strg+V über Schritt 3 → dorthin
    let step3 = harness.get_by_label("Ablage öffnen").rect().center();
    harness.hover_at(step3);
    let extra = tmp.join("zurueck.txt");
    std::fs::write(&extra, "x").unwrap();
    let url = format!("file://{}", extra.display());
    harness.event(egui::Event::Paste(url));
    harness.run_steps(3);
    assert_eq!(names(&harness.state().back_docs), ["bewertet.txt", "zurueck.txt"]);

    // Projektwechsel: Listen und Ergebnisse wandern nicht mit
    harness.get_by_label("Probe Mathe 3b").click();
    harness.run_steps(3);
    assert!(harness.state().docs.is_empty() && harness.state().export_outcome.is_none());
    assert!(harness.state().vault.as_ref().unwrap().folder.is_none(), "Altprojekt ohne Ordner");
    harness.get_by_label("Prüfungen M349").click();
    harness.run_steps(3);
    assert_eq!(names(&harness.state().docs), ["a.txt", "b.md"]);

    let _ = std::fs::remove_dir_all(&tmp);
}


#[test]
#[ignore = "braucht GPU/Software-Renderer; schreibt PNGs nach target/shots"]
fn shots() {
    isolate();
    let out = std::env::var("NEMA_SHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/shots"));
    std::fs::create_dir_all(&out).expect("Ausgabeordner");
    let ppp: f32 = std::env::var("NEMA_SHOT_PPP").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let tmp = std::env::temp_dir().join(format!("nema-shots-{}", std::process::id()));
    let store = demo_store(&tmp);
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());

    type Scene = (&'static str, f32, fn(&VaultStore, Mode, &std::path::Path) -> App);
    let scenes: &[Scene] = &[
        ("01-setup", 680.0, |_, mode, _| {
            let mut app = App::blank(PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share/nema"), true);
            app.mode_override = Some(mode);
            app.setup_pw1 = "geheim-12345".into();
            app.setup_pw2 = "geheim".into();
            app
        }),
        ("02-unlock", 680.0, |_, mode, _| {
            let mut app = App::blank(PathBuf::from("/x"), true);
            app.mode_override = Some(mode);
            app.screen = Screen::Unlock;
            app.unlock_pw = "geheim-12345".into();
            app.unlock_msg = "Schlüsselbund nicht verfügbar — bitte Backup-Passwort eingeben.".into();
            app
        }),
        ("03-projekt", 900.0, |store, mode, home| {
            let mut app = main_app(store, mode);
            let root = home.join("Dokumente/Schule/Klassenarbeit_2026");
            app.vault.as_mut().expect("Projekt").folder = Some(root.clone());
            app.docs = (1..=4).map(|i| DocItem { path: root.join(format!("Arbeit_{i}.docx")), selected: true }).collect();
            app.set_status(Status::Success, "Projekt «Klassenarbeit_2026» angelegt, 4 Prüfungen gefunden. Als Nächstes die Klasse wählen.");
            app
        }),
        ("04-projekt-ohne-ordner", 680.0, |store, mode, _| {
            let mut app = main_app(store, mode);
            let id = app.projects[1].id;
            app.select_project(id);
            app
        }),
        ("05-nach-export", 1400.0, |store, mode, home| {
            let mut app = main_app(store, mode);
            with_export(&mut app, home);
            app
        }),
        ("06-personen", 1000.0, |store, mode, home| {
            let mut app = main_app(store, mode);
            app.vault.as_mut().expect("Projekt").folder = Some(home.join("Dokumente/Schule/Klassenarbeit_2026"));
            app.show_persons = true;
            app
        }),
        ("07-protokoll", 680.0, |store, mode, _| {
            let mut app = main_app(store, mode);
            app.view = View::Log;
            app
        }),
        ("08-dialog", 680.0, |store, mode, _| {
            let mut app = main_app(store, mode);
            app.confirm = Confirm::DeleteProject;
            app.dialog_focus = true;
            app
        }),
        ("09-schmal-protokoll", 600.0, |store, mode, _| {
            let mut app = main_app(store, mode);
            app.view = View::Log;
            app
        }),
        ("11-klassen", 900.0, |store, mode, _| {
            let mut app = main_app(store, mode);
            app.view = View::Classes;
            app
        }),
        ("12-klasse-umbenennen", 900.0, |store, mode, _| {
            let mut app = main_app(store, mode);
            app.view = View::Classes;
            app.rename_class = app.sel_class.map(|id| (id, "INF 24b".into()));
            app
        }),
        ("10-breit-protokoll", 720.0, |store, mode, _| {
            let mut app = main_app(store, mode);
            app.view = View::Log;
            app
        }),
    ];

    for (name, height, build) in scenes {
        for (suffix, mode) in [("hell", Mode::Light), ("dunkel", Mode::Dark)] {
            let mut app = build(&store, mode, &home);
            let width = if name.starts_with("09") {
                900.0
            } else if name.starts_with("10") {
                1280.0
            } else {
                1024.0
            };
            let mut harness = egui_kittest::Harness::builder()
                .with_size(egui::vec2(width, *height))
                .with_pixels_per_point(ppp)
                .wgpu()
                .build(move |ctx| app.ui(ctx));
            harness.run_steps(6);
            let image = harness.render().expect("Rendern");
            let path = out.join(format!("{name}-{suffix}.png"));
            save_png(&path, image.width(), image.height(), image.as_raw());
            println!("geschrieben: {}", path.display());
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
