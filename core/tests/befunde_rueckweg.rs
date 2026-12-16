//! Befunde zum Rückweg (B1, B4, B5, C4). Diese Tests gehen über einen alten
//! Export mit erfundenen Namen (Version 1) und brauchen nur Schnittstellen,
//! die es schon in 0.1.6 gab: dort schlagen sie fehl.

mod common;
use common::*;
use nema_core::{runs, Person, PseudonymAssignment, VaultStore};
use std::path::PathBuf;

/// Tresor mit einer Person und ihrem erfundenen Namen aus Version 1.
fn legacy_store(d: &TmpDir, first: &str, last: &str, pseudo: (&str, &str)) -> (VaultStore, nema_core::uuid::Uuid) {
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut v = store.create_project("Test").unwrap();
    let p = Person::new(first, last);
    v.pseudonyms.push(PseudonymAssignment { person_id: p.id, first_name: pseudo.0.into(), last_name: pseudo.1.into() });
    v.persons.push(p);
    store.save_project(&v).unwrap();
    (store, v.id)
}

fn back(store: &VaultStore, id: nema_core::uuid::Uuid, d: &TmpDir, file: PathBuf) -> PathBuf {
    let (rec, folder) = runs::deanonymize_files(store, id, "zurück", std::slice::from_ref(&file), &d.join("back")).unwrap();
    folder.join(&rec.entries[0].output)
}

/// B1: Erfundene Namen sind normale Wörter. «max. 2 Punkte» darf nicht zu
/// «Nina. 2 Punkte» werden, «zu lang» nicht zu «zu Muster».
#[test]
fn b1_pseudonym_words_stay_words() {
    let d = TmpDir::new("b1");
    let (store, id) = legacy_store(&d, "Nina", "Muster", ("Max", "Lang"));
    let f = d.join("feedback.txt");
    std::fs::write(&f, "Max Lang: max. 2 Punkte, der Text ist zu lang. Gut, Max.").unwrap();
    let out = std::fs::read_to_string(back(&store, id, &d, f)).unwrap();
    assert_eq!(out, "Nina Muster: max. 2 Punkte, der Text ist zu lang. Gut, Nina.");
}

/// B4: Namen mit Zeichen ausserhalb von WinAnsi im PDF.
#[test]
fn b4_pdf_keeps_non_winansi_letters() {
    if !pdfium_or_skip() {
        return;
    }
    let d = TmpDir::new("b4");
    let (store, id) = legacy_store(&d, "Amra", "Hodžić", ("Vera", "Lindner"));
    let f = d.join("bewertet.pdf");
    pdf_fixture(&f, "Bewertung Vera Lindner: gut");
    let out = back(&store, id, &d, f);
    let text = page_text(&out);
    assert!(text.contains("Amra Hodžić"), "{text}");
}

/// B5: Ein langer Name an der Stelle eines kurzen Platzhalters wird nicht
/// unlesbar gestaucht (höchstens auf 80 %, Schrift höchstens auf 70 %). Am
/// Zeilenende weicht er nach rechts aus.
#[test]
fn b5_pdf_long_name_stays_readable() {
    if !pdfium_or_skip() {
        return;
    }
    let d = TmpDir::new("b5");
    let (store, id) = legacy_store(&d, "Alexandra", "Hofmann-Zimmermann", ("Eva", "Ott"));
    let f = d.join("bewertet.pdf");
    pdf_fixture(&f, "Bewertung: Eva Ott");
    let out = back(&store, id, &d, f);
    let (scale, size) = name_object(&out, "Hofmann").expect("Name sichtbar im PDF");
    assert!(scale >= 0.79, "gestaucht auf {:.0} %", scale * 100.0);
    assert!(size >= 0.69 * 12.0, "Schrift {size}");
}

/// B5, ohne Platz: Folgt gleich weiterer Text, bleibt der Platzhalter
/// stehen und wird gemeldet.
#[test]
fn b5_pdf_no_room_keeps_placeholder() {
    if !pdfium_or_skip() {
        return;
    }
    let d = TmpDir::new("b5-eng");
    let (store, id) = legacy_store(&d, "Alexandra", "Hofmann-Zimmermann", ("Eva", "Ott"));
    let f = d.join("bewertet.pdf");
    pdf_fixture(&f, "Eva Ott: gut");
    let (rec, folder) = runs::deanonymize_files(&store, id, "zurück", std::slice::from_ref(&f), &d.join("back")).unwrap();
    let text = page_text(&folder.join(&rec.entries[0].output));
    assert!(text.contains("Eva Ott: gut"), "{text}");
    assert!(rec.entries[0].warnings.iter().any(|w| w.contains("keinen Platz")), "{:?}", rec.entries[0].warnings);
}

/// C4: Ein eingesetzter Blattname länger als 31 Zeichen macht die Datei
/// kaputt: Platzhalter stehen lassen (und melden).
#[test]
fn c4_excel_sheet_name_limit() {
    let d = TmpDir::new("c4");
    let (store, id) = legacy_store(&d, "Alexandra", "Hofmann-Zimmermann", ("Eva", "Ott"));
    let f = d.join("noten.xlsx");
    make_zip(
        &f,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/workbook.xml", br#"<workbook><sheets><sheet name="Noten Eva Ott" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row r="1"><c r="A1"><f>'Noten Eva Ott'!B1</f><v>1</v></c></row></sheetData></worksheet>"#),
        ],
    );
    let out = back(&store, id, &d, f);
    let wb = read_part_str(&out, "xl/workbook.xml").unwrap();
    let names: Vec<String> = regex::Regex::new(r#"<sheet name="([^"]*)""#).unwrap().captures_iter(&wb).map(|c| c[1].to_string()).collect();
    for n in &names {
        assert!(n.chars().count() <= 31, "Blattname zu lang: {n}");
    }
    // Formel zeigt weiterhin auf das Blatt
    let sheet = read_part_str(&out, "xl/worksheets/sheet1.xml").unwrap();
    let rec = store.list_runs().unwrap().pop().unwrap();
    assert!(rec.entries[0].warnings.iter().any(|w| w.contains("ungültig")), "gemeldet: {:?}", rec.entries[0].warnings);
    assert!(sheet.contains(&format!("<f>'{}'!B1</f>", names[0])), "{sheet}");
}

fn page_text(path: &std::path::Path) -> String {
    let pdfium = nema_core::pdf::pdfium_instance().unwrap();
    let doc = pdfium.load_pdf_from_file(path, None).unwrap();
    doc.pages().iter().map(|p| p.text().unwrap().all()).collect::<Vec<_>>().join("\n")
}

/// Sichtbares Textobjekt mit `needle`: (waagrechte Stauchung, Schriftgrösse).
fn name_object(path: &std::path::Path, needle: &str) -> Option<(f32, f32)> {
    use pdfium_render::prelude::*;
    let pdfium = nema_core::pdf::pdfium_instance().unwrap();
    let doc = pdfium.load_pdf_from_file(path, None).unwrap();
    let page = doc.pages().get(0).unwrap();
    for o in page.objects().iter() {
        let Some(t) = o.as_text_object() else { continue };
        if !t.text().contains(needle) || t.render_mode() == PdfPageTextRenderMode::Invisible {
            continue;
        }
        let m = o.matrix().unwrap();
        let (a, d) = (m.a(), m.d());
        return Some((a / d, t.unscaled_font_size().value * d));
    }
    None
}

/// C1 auf dem Rückweg: Das Protokoll nennt die ersetzten Platzhalter, nie die
/// eingesetzten Namen.
#[test]
fn c1_return_log_has_no_names() {
    let d = TmpDir::new("c1-rueck");
    let (store, id) = legacy_store(&d, "Nina", "Muster", ("Vera", "Lindner"));
    let f = d.join("feedback.txt");
    std::fs::write(&f, "Vera Lindner: gut").unwrap();
    back(&store, id, &d, f);
    let runs = store.list_runs().unwrap();
    let logged = format!("{:?}", runs.last().unwrap());
    assert!(!logged.contains("Nina") && !logged.contains("Muster"), "{logged}");
}

// ------------------------------------------------------------ ab hier neue Schnittstellen (Codes)

/// Tresor mit Personen; Codes sind vergeben und gespeichert.
fn code_store(d: &TmpDir, persons: &[(&str, &str)]) -> (VaultStore, nema_core::ProjectVault) {
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut v = store.create_project("Test").unwrap();
    for (f, l) in persons {
        v.persons.push(Person::new(*f, *l));
    }
    v.sync_codes().unwrap();
    store.save_project(&v).unwrap();
    (store, v)
}

fn code(v: &nema_core::ProjectVault, last: &str) -> String {
    v.code_for(v.persons.iter().find(|p| p.last_name == last).unwrap().id).unwrap().to_string()
}

fn back_rec(store: &VaultStore, v: &nema_core::ProjectVault, d: &TmpDir, files: &[PathBuf]) -> (runs::RunRecord, PathBuf) {
    runs::deanonymize_files(store, v.id, "zurück", files, &d.join("back")).unwrap()
}

/// D4–D6 und Schreibweisen: andere Striche, geschützter Bindestrich,
/// klein geschrieben, Genitiv-s, Satzende, fremde Endungen. Unbekannte und
/// vertauschte Codes bleiben stehen und werden gemeldet.
#[test]
fn d4_d5_d6_code_forms() {
    let d = TmpDir::new("formen");
    let (store, v) = code_store(&d, &[("Nina", "Muster")]);
    let c = code(&v, "Muster");
    // D5: Zeichendreher ergibt nie einen gültigen Code
    // zwei verschiedene Zeichen vertauschen (bei gleichen Zeichen wäre es derselbe Code)
    let core: Vec<char> = c[3..].chars().collect();
    let mut t = core.clone();
    match [(0, 1), (1, 2), (0, 2)].into_iter().find(|&(i, j)| core[i] != core[j]) {
        Some((i, j)) => t.swap(i, j),
        // drei gleiche Zeichen (z.B. LE-777): stattdessen das erste ändern
        None => t[0] = nema_core::pseudonym::ALPHABET.chars().find(|x| *x != core[0]).unwrap(),
    }
    let swapped = format!("LE-{}", t.iter().collect::<String>());
    assert!(!nema_core::pseudonym::is_valid_core(&swapped[3..]));
    // ein Zeichen geändert: nie gültig, nie der Code der Person
    let other = nema_core::pseudonym::ALPHABET.chars().find(|x| *x != core[2]).unwrap();
    let typo = format!("LE-{}{}{other}", core[0], core[1]);
    assert!(!nema_core::pseudonym::is_valid_core(&typo[3..]));
    let lower = c.to_lowercase();
    let text = format!(
        "{c}-VN schreibt. {lower}-vn auch. {nb}\u{2011}VN, {en}\u{2013}NN. {c}-VNs Lösung. Zum Schluss {c}.\n{c}-Note {swapped} {typo} {c}-VN3",
        nb = c.replace('-', "\u{2011}"),
        en = c.replace('-', "\u{2013}"),
    );
    let txt = d.join(&format!("Feedback_{c}-V2.txt"));
    std::fs::write(&txt, &text).unwrap();
    // Word: Code mit <w:noBreakHyphen/> und auf zwei Runs verteilt
    let docx = d.join("brief.docx");
    let (p, rest) = c.split_at(2);
    docx_with(
        &docx,
        &format!(r#"<w:p><w:r><w:t>Liebe </w:t></w:r><w:r><w:t>{p}</w:t></w:r><w:r><w:noBreakHyphen/><w:t>{}</w:t></w:r><w:r><w:t>-VN,</w:t></w:r></w:p>"#, &rest[1..]),
        &[],
    );
    let (rec, folder) = back_rec(&store, &v, &d, &[txt, docx]);
    let names: Vec<&str> = rec.entries.iter().map(|e| e.output.as_str()).collect();
    let txt_out = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).find(|p| p.extension().unwrap() == "txt").unwrap();
    assert_eq!(txt_out.file_name().unwrap().to_string_lossy(), "Feedback_Nina Muster-V2_deanonym.txt", "D4 ({names:?})");
    let out = std::fs::read_to_string(&txt_out).unwrap();
    assert_eq!(
        out,
        format!("Nina schreibt. Nina auch. Nina, Muster. Ninas Lösung. Zum Schluss Nina Muster.\nNina Muster-Note {swapped} {typo} {c}-VN3")
    );
    let w = &rec.entries.iter().find(|e| e.output.ends_with(".txt")).unwrap().warnings;
    let note = w.iter().find(|w| w.contains("wie ein Code")).expect("unbekannte Codes gemeldet");
    for s in [swapped.as_str(), typo.as_str(), &format!("{c}-VN3")] {
        assert!(note.contains(s), "{s} fehlt in: {note}");
    }
    let doc = read_part_str(&folder.join("brief_deanonym.docx"), "word/document.xml").unwrap();
    let plain: String = regex::Regex::new("<[^>]+>").unwrap().replace_all(&doc, "").into_owned();
    assert_eq!(plain, "Liebe Nina,", "D6: {doc}");
}

/// Enthält eine Datei Codes, gelten nur die Codes; ohne Codes gilt das alte
/// Mapping mit erfundenen Namen, mit Hinweis.
#[test]
fn codes_win_over_old_names() {
    let d = TmpDir::new("alt-neu");
    let (store, mut v) = code_store(&d, &[("Nina", "Muster"), ("Tom", "Keller")]);
    let tom = v.persons[1].id;
    v.pseudonyms.push(PseudonymAssignment { person_id: tom, first_name: "Max".into(), last_name: "Lang".into() });
    store.save_project(&v).unwrap();
    let c = code(&v, "Muster");
    let new = d.join("neu.txt");
    std::fs::write(&new, format!("{c}: Max Lang hat max. 2 Punkte")).unwrap();
    let old = d.join("alt.txt");
    std::fs::write(&old, "Max Lang hat max. 2 Punkte").unwrap();
    let (rec, folder) = back_rec(&store, &v, &d, &[new, old]);
    assert_eq!(std::fs::read_to_string(folder.join("neu_deanonym.txt")).unwrap(), "Nina Muster: Max Lang hat max. 2 Punkte");
    assert_eq!(std::fs::read_to_string(folder.join("alt_deanonym.txt")).unwrap(), "Tom Keller hat max. 2 Punkte");
    let w_old = &rec.entries.iter().find(|e| e.source == "alt.txt").unwrap().warnings;
    assert!(w_old.iter().any(|w| w.contains("alte Platzhalter")), "{w_old:?}");
    let w_new = &rec.entries.iter().find(|e| e.source == "neu.txt").unwrap().warnings;
    assert!(!w_new.iter().any(|w| w.contains("alte Platzhalter")), "{w_new:?}");
}

/// Zuordnung: Code im Dateinamen passt nicht zum einzigen Personen-Code im
/// Inhalt; Personen aus dem letzten Export fehlen in der Rückgabe.
#[test]
fn assignment_checks() {
    let d = TmpDir::new("zuordnung");
    let (store, v) = code_store(&d, &[("Nina", "Muster"), ("Tom", "Keller"), ("Lea", "Graf")]);
    let (n, t) = (code(&v, "Muster"), code(&v, "Keller"));
    // Export mit allen drei
    let orig = d.join("orig");
    std::fs::create_dir_all(&orig).unwrap();
    let files: Vec<PathBuf> = ["Nina Muster", "Tom Keller", "Lea Graf"]
        .iter()
        .map(|name| {
            let f = orig.join(format!("{name}.txt"));
            std::fs::write(&f, format!("Abgabe von {name}")).unwrap();
            f
        })
        .collect();
    runs::export_anonymized(&store, v.id, "Export", &files, &d.join("export")).unwrap();
    // Rückgabe: Ninas Datei mit Toms Code im Inhalt, Lea fehlt
    let ret = d.join("ret");
    std::fs::create_dir_all(&ret).unwrap();
    let a = ret.join(format!("{n}_anonym.txt"));
    std::fs::write(&a, format!("Bewertung für {t}: gut")).unwrap();
    let (rec, _) = back_rec(&store, &v, &d, &[a]);
    let w = &rec.entries[0].warnings;
    assert!(w.iter().any(|w| w.contains("passt nicht") && w.contains(&n) && w.contains(&t)), "{w:?}");
    let lea = code(&v, "Graf");
    assert!(rec.notes.iter().any(|x| x.contains(&lea) && !x.contains(&t)), "{:?}", rec.notes);
    // Anzeige in der App mit Namen, das Protokoll ohne
    assert!(runs::with_names(&v, &rec.notes[0]).contains(&format!("{lea} (Lea Graf)")));
    // Protokoll ohne Namen
    let logged = format!("{:?}", store.list_runs().unwrap().last().unwrap());
    for name in ["Nina", "Muster", "Tom", "Keller", "Lea", "Graf"] {
        assert!(!logged.contains(name), "{name} im Protokoll: {logged}");
    }
}

/// Nachgebildete KI-Korrektur: Grundcode in Excel, Word (auf zwei Runs
/// verteilt) und ZIP-Dateinamen, Kommentare mit «max.», «zu lang», «gross»
/// und «März». Die Namen sind eingesetzt, die Kommentare unverändert.
#[test]
fn ai_correction_comes_back() {
    let d = TmpDir::new("ki");
    let (store, v) = code_store(&d, &[("Max", "Lang"), ("Lea", "Gross"), ("Nina", "März")]);
    let (m, l, n) = (code(&v, "Lang"), code(&v, "Gross"), code(&v, "März"));
    let comment = "Antwort max. 2 Sätze, Text zu lang, Schrift zu gross, Abgabe im März.";
    let xlsx = d.join("Noten_anonym_korrigiert.xlsx");
    let ss = format!("<sst><si><t>{m}</t></si><si><t>{comment}</t></si><si><t>{l}-VN</t></si></sst>");
    make_zip(
        &xlsx,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/sharedStrings.xml", ss.as_bytes()),
            ("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row></sheetData></worksheet>"#),
        ],
    );
    let docx = d.join("Feedback.docx");
    let (a, b) = n.split_at(4);
    docx_with(&docx, &format!(r#"<w:p><w:r><w:t>{a}</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>{b}</w:t></w:r><w:r><w:t>: {comment}</w:t></w:r></w:p>"#), &[]);
    let zip = d.join("Rueckgabe.zip");
    make_zip(&zip, &[(&format!("{m}/{l}_Feedback.txt"), comment.as_bytes())]);
    let (rec, folder) = back_rec(&store, &v, &d, &[xlsx, docx, zip]);
    for e in &rec.entries {
        assert!(e.error.is_none() && !e.warnings.iter().any(|w| w.contains("wie ein Code")), "{e:?}");
    }
    let ss = read_part_str(&folder.join("Noten_anonym_korrigiert_deanonym.xlsx"), "xl/sharedStrings.xml").unwrap();
    assert_eq!(ss, format!("<sst><si><t>Max Lang</t></si><si><t>{comment}</t></si><si><t>Lea</t></si></sst>"));
    let doc = read_part_str(&folder.join("Feedback_deanonym.docx"), "word/document.xml").unwrap();
    let plain: String = regex::Regex::new("<[^>]+>").unwrap().replace_all(&doc, "").into_owned();
    assert_eq!(plain, format!("Nina März: {comment}"));
    let names: Vec<String> = all_parts(&folder.join("Rueckgabe_deanonym.zip")).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["Max Lang/Lea Gross_Feedback.txt"]);
}

/// Excel hin und zurück: Blattnamen, Tabellen, definierte Namen und Formeln
/// sind danach gültig und wie im Original.
#[test]
fn excel_names_roundtrip() {
    let d = TmpDir::new("excel-rund");
    let (store, v) = code_store(&d, &[("Nina", "Muster"), ("Zoé", "D'Amico")]);
    let orig = d.join("orig");
    std::fs::create_dir_all(&orig).unwrap();
    let inp = orig.join("Noten.xlsx");
    let wb = r#"<workbook><sheets><sheet name="Nina" sheetId="1" r:id="rId1"/><sheet name="Zoé D'Amico" sheetId="2" r:id="rId2"/></sheets><definedNames><definedName name="Note_Nina">Nina!$A$2</definedName></definedNames></workbook>"#;
    let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1"><f>Nina!A2+'Zoé D''Amico'!B1</f><v>1</v></c><c r="B1"><f>SUM(Punkte_Nina[Note])+Note_Nina</f><v>2</v></c></row></sheetData></worksheet>"#;
    let table = r#"<table id="1" name="Punkte_Nina" displayName="Punkte_Nina" ref="A1:B3"><tableColumns count="1"><tableColumn id="1" name="Note"/></tableColumns></table>"#;
    make_zip(
        &inp,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/workbook.xml", wb.as_bytes()),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
            ("xl/tables/table1.xml", table.as_bytes()),
        ],
    );
    let export = runs::export_anonymized(&store, v.id, "Export", &[inp], &d.join("export")).unwrap();
    let out = export.outputs[0].clone().unwrap();
    let anon_wb = read_part_str(&out, "xl/workbook.xml").unwrap();
    assert!(!anon_wb.contains("Nina") && !anon_wb.contains("Amico"), "{anon_wb}");
    let (_, folder) = back_rec(&store, &v, &d, &[out]);
    let back = folder.join("Noten_anonym_deanonym.xlsx");
    let unesc = |s: String| s.replace("&apos;", "'");
    assert_eq!(unesc(read_part_str(&back, "xl/workbook.xml").unwrap()), wb);
    assert_eq!(unesc(read_part_str(&back, "xl/worksheets/sheet1.xml").unwrap()), sheet);
    assert_eq!(read_part_str(&back, "xl/tables/table1.xml").unwrap(), table);
}

/// Sichtbarer Text einer Datei für den Vergleich: Textdateien ganz, Office
/// ohne Tags, Excel als Zellwerte nach Zelle, ZIP als Einträge.
fn visible(path: &std::path::Path) -> Vec<String> {
    let ext = path.extension().unwrap().to_string_lossy().to_lowercase();
    let strip = |x: &str| regex::Regex::new("<[^>]+>").unwrap().replace_all(x, "").replace("&apos;", "'").replace("&amp;", "&");
    match ext.as_str() {
        "docx" => vec![strip(&read_part_str(path, "word/document.xml").unwrap())],
        "pptx" => vec![strip(&read_part_str(path, "ppt/slides/slide1.xml").unwrap())],
        "odt" => vec![strip(&read_part_str(path, "content.xml").unwrap())],
        "xlsx" => {
            let ss = read_part_str(path, "xl/sharedStrings.xml").unwrap_or_default();
            let shared: Vec<String> = regex::Regex::new(r"<si>(.*?)</si>").unwrap().captures_iter(&ss).map(|c| strip(&c[1])).collect();
            let sheet = read_part_str(path, "xl/worksheets/sheet1.xml").unwrap();
            let cell = regex::Regex::new(r#"<c r="([A-Z]+\d+)"([^>]*)>(.*?)</c>"#).unwrap();
            let v = regex::Regex::new(r"<v>(.*?)</v>").unwrap();
            cell.captures_iter(&sheet)
                .map(|c| {
                    let val = if c[2].contains(r#"t="s""#) {
                        shared[v.captures(&c[3]).unwrap()[1].parse::<usize>().unwrap()].clone()
                    } else if c[2].contains("inlineStr") {
                        strip(&c[3])
                    } else {
                        v.captures(&c[3]).map(|x| x[1].to_string()).unwrap_or_default()
                    };
                    format!("{}={}", &c[1], val)
                })
                .collect()
        }
        "zip" => all_parts(path).into_iter().map(|(n, b)| format!("{}: {}", n.split('/').next_back().unwrap_or(&n).len(), String::from_utf8_lossy(&b))).collect(),
        _ => vec![std::fs::read_to_string(path).unwrap()],
    }
}

/// Hin und zurück ohne Änderung: Texte und Zellwerte wie im Original
/// (Quellcode: Namen als Bezeichner mit `_`, Gross-/Kleinschreibung
/// vereinheitlicht).
#[test]
fn roundtrip_unchanged() {
    let d = TmpDir::new("rundlauf");
    let persons = [("Nina", "Muster"), ("Nina", "Beispiel"), ("Tom", "Keller"), ("Jürg", "Müller"), ("Zoé", "Ferrand"), ("Moritz", "von Arx"), ("Kim", "Vu"), ("Sara", "Graf-Lüthi")];
    let (store, v) = code_store(&d, &persons);
    let text = "Nina Muster und Nina Beispiel. Nina hat abgegeben. Keller, Tom. Jürg Müller, Zoé Ferrand, Moritz von Arx, Kim Vu, Sara Graf-Lüthi. Müllers Heft, Graf und Lüthi.";
    let x = |s: &str| s.replace('&', "&amp;");
    let orig = d.join("orig");
    std::fs::create_dir_all(&orig).unwrap();
    let mut files = Vec::new();
    let mut add = |name: &str, f: &dyn Fn(&std::path::Path)| {
        let p = orig.join(name);
        f(&p);
        files.push(p);
    };
    add("a.txt", &|p| std::fs::write(p, text).unwrap());
    add("b.md", &|p| std::fs::write(p, format!("# {text}\n")).unwrap());
    add("c.csv", &|p| std::fs::write(p, "Vorname;Nachname\nNina;Muster\nNina;Beispiel\nTom;Keller\n").unwrap());
    add("d.docx", &|p| docx_with(p, &format!("<w:p><w:r><w:t>{}</w:t></w:r></w:p>", x(text)), &[]));
    add("e.pptx", &|p| {
        let slide = format!("<p:sld><a:p><a:r><a:t>{}</a:t></a:r></a:p></p:sld>", x(text));
        make_zip(p, &[("[Content_Types].xml", b"<Types/>"), ("ppt/slides/slide1.xml", slide.as_bytes())]);
    });
    add("f.odt", &|p| {
        let c = format!("<office:document-content><office:body><office:text><text:p>{}</text:p></office:text></office:body></office:document-content>", x(text));
        make_zip(p, &[("mimetype", b"application/vnd.oasis.opendocument.text"), ("content.xml", c.as_bytes())]);
    });
    add("g.xlsx", &|p| {
        let mut ss = String::from("<sst>");
        let mut rows = String::new();
        for (i, (f, l)) in persons.iter().enumerate() {
            ss.push_str(&format!("<si><t>{f}</t></si><si><t>{l}</t></si>"));
            let r = i + 1;
            rows.push_str(&format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>{}</v></c><c r="B{r}" t="s"><v>{}</v></c><c r="C{r}"><v>{r}</v></c></row>"#, 2 * i, 2 * i + 1));
        }
        ss.push_str(&format!("<si><t>{}</t></si></sst>", x(text)));
        rows.push_str(&format!(r#"<row r="20"><c r="A20" t="s"><v>{}</v></c></row>"#, 2 * persons.len()));
        make_zip(
            p,
            &[
                ("[Content_Types].xml", b"<Types/>"),
                ("xl/sharedStrings.xml", ss.as_bytes()),
                ("xl/worksheets/sheet1.xml", format!("<worksheet><sheetData>{rows}</sheetData></worksheet>").as_bytes()),
            ],
        );
    });
    add("h.zip", &|p| make_zip(p, &[("Abgabe/notiz.txt", text.as_bytes())]));
    add("i.py", &|p| std::fs::write(p, "nina_punkte = 5\nkeller = nina_punkte + 1\n").unwrap());

    let export = runs::export_anonymized(&store, v.id, "Export", &files, &d.join("export")).unwrap();
    for e in &export.record.entries {
        assert!(e.error.is_none(), "{e:?}");
    }
    assert!(export.findings.is_empty(), "{:#?}", export.findings);
    let (rec, back) = runs::deanonymize_folder(&store, v.id, "zurück", &export.folder, &d.join("back")).unwrap();
    for e in &rec.entries {
        assert!(e.error.is_none() && e.warnings.is_empty(), "{e:?}");
    }
    for (f, out) in files.iter().zip(&export.outputs) {
        let rel = out.as_ref().unwrap().strip_prefix(&export.folder).unwrap().to_string_lossy().into_owned();
        let e = rec.entries.iter().find(|e| e.source == rel).unwrap();
        let returned = back.join(&e.output);
        let returned = if returned.exists() {
            returned
        } else {
            // Dateiname mit Namen: Ausgabe steht mit Klarnamen auf der Platte
            std::fs::read_dir(&back).unwrap().map(|x| x.unwrap().path()).find(|p| p.extension() == f.extension()).unwrap()
        };
        let (a, b) = (visible(f), visible(&returned));
        if f.extension().unwrap() == "py" {
            assert_eq!(a.join("").to_lowercase(), b.join("").to_lowercase(), "{f:?}");
        } else {
            assert_eq!(a, b, "{f:?}");
        }
    }
}

/// Nach dem Export kommt eine Person dazu, die «Nina» mehrdeutig macht, und
/// eine Klasse wird entfernt: alte Codes bleiben, der alte Export kommt
/// weiterhin richtig zurück.
#[test]
fn old_export_survives_project_changes() {
    use nema_core::roster::Roster;
    let d = TmpDir::new("aenderungen");
    let store = VaultStore::init(&d.join("vault"), false, Some("passwort-123")).unwrap();
    let mut roster = Roster::default();
    let a = roster.add_class_with("INF 24a", vec![Person::new("Nina", "Muster")]);
    let b = roster.add_class_with("INF 24b", vec![Person::new("Tom", "Keller")]);
    let mut v = store.create_project("Test").unwrap();
    v.link_class(a, &roster);
    v.link_class(b, &roster);
    store.save_project(&v).unwrap();
    let orig = d.join("orig");
    std::fs::create_dir_all(&orig).unwrap();
    let f = orig.join("a.txt");
    let text = "Nina Muster (INF 24a) und Tom Keller (INF 24b). Nina gut, Tom auch.";
    std::fs::write(&f, text).unwrap();
    let export = runs::export_anonymized(&store, v.id, "Export", &[f], &d.join("export")).unwrap();
    let before = store.load_project(v.id).unwrap().placeholders;

    let mut v = store.load_project(v.id).unwrap();
    v.persons.push(Person::new("Nina", "Andere"));
    v.unlink_class(b, &roster);
    v.sync_codes().unwrap();
    store.save_project(&v).unwrap();
    let after = store.load_project(v.id).unwrap().placeholders;
    for p in &before {
        assert!(after.iter().any(|q| q.code == p.code && q.original == p.original), "{} verloren", p.code);
    }
    let (rec, folder) = runs::deanonymize_folder(&store, v.id, "zurück", &export.folder, &d.join("back")).unwrap();
    assert_eq!(std::fs::read_to_string(folder.join(&rec.entries[0].output)).unwrap(), text);
}

/// PDF: Code am Zeilenende getrennt («LE-» / «K7M-VN»): wird erkannt.
#[test]
fn pdf_code_split_at_line_end() {
    if !pdfium_or_skip() {
        return;
    }
    use lopdf::{dictionary, Document, Object, Stream};
    let d = TmpDir::new("pdf-trennung");
    let (store, v) = code_store(&d, &[("Nina", "Muster")]);
    let c = code(&v, "Muster");
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"});
    let content = format!("BT /F1 12 Tf 50 700 Td (Bewertung von LE-) Tj 0 -16 Td ({}-VN: gut) Tj ET", &c[3..]);
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.into_bytes()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages_id, "Contents" => content_id,
        "Resources" => dictionary! {"Font" => dictionary! {"F1" => font_id}},
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    });
    doc.objects.insert(pages_id, Object::Dictionary(dictionary! {"Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1}));
    let catalog = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages_id});
    doc.trailer.set("Root", catalog);
    let f = d.join("bewertet.pdf");
    doc.save(&f).unwrap();
    let (rec, folder) = back_rec(&store, &v, &d, &[f]);
    let text = page_text(&folder.join(&rec.entries[0].output));
    assert!(text.contains("Nina"), "{text}");
    assert!(!text.contains(&c[3..]), "{text}");
    assert_eq!(rec.entries[0].replacements, 1, "{:?}", rec.entries[0]);
}
