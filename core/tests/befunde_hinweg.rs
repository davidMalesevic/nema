//! Befunde zum Hinweg (Phase 3): A1–A5, B2, B3, C2.
//! Die Tests benutzen nur Funktionen, die es schon in 0.1.6 gab, damit sie
//! sich gegen den alten Stand ausführen lassen.

mod common;
use common::*;
use nema_core::formats::process_file;
use nema_core::mapping::{anonymize_mapping, apply_to_text, deanonymize_mapping, output_stem};
use nema_core::roster::Roster;
use nema_core::{Person, ProjectVault};

fn project(persons: Vec<Person>) -> ProjectVault {
    let mut roster = Roster::default();
    let class = roster.add_class_with("INF 24a", persons);
    let mut v = ProjectVault::new("Test");
    v.link_class(class, &roster);
    v
}

fn anon(v: &ProjectVault, text: &str) -> String {
    apply_to_text(text, &anonymize_mapping(v))
}

/// Text, Excel-Zelle und Dateiname: `name` darf nirgends stehen bleiben.
fn assert_gone_everywhere(v: &ProjectVault, text: &str, name: &str) {
    let out = anon(v, text);
    assert!(!contains_ci(out.as_bytes(), name), "Text: {out}");
    let d = TmpDir::new("hinweg");
    let inp = d.join("in.xlsx");
    let ss = format!("<sst><si><t>Name</t></si><si><t>{name}</t></si></sst>");
    make_zip(
        &inp,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/sharedStrings.xml", ss.as_bytes()),
            ("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c></row><row r="2"><c r="A2" t="s"><v>1</v></c></row></sheetData></worksheet>"#),
        ],
    );
    let out = d.join("out.xlsx");
    process_file(&inp, &out, &anonymize_mapping(v)).unwrap();
    let s = read_part_str(&out, "xl/sharedStrings.xml").unwrap();
    assert!(!contains_ci(s.as_bytes(), name), "Excel-Spalte: {s}");
}

/// A1: Zwei Lernende heissen Nina.
#[test]
fn a1_same_first_name() {
    let v = project(vec![Person::new("Nina", "Muster"), Person::new("Nina", "Beispiel")]);
    assert_gone_everywhere(&v, "Nina hat abgegeben.", "Nina");
    let stem = output_stem("Beispiel_Nina", &anonymize_mapping(&v));
    assert!(!stem.contains("Nina"), "Dateiname: {stem}");
}

/// A2: Zwei Lernende heissen Muster.
#[test]
fn a2_same_last_name() {
    let v = project(vec![Person::new("Nina", "Muster"), Person::new("Tom", "Muster")]);
    assert_gone_everywhere(&v, "Frau Muster fehlt.", "Muster");
}

/// A3: Zwei Lernende heissen beide Nina Muster.
#[test]
fn a3_same_full_name() {
    let v = project(vec![Person::new("Nina", "Muster"), Person::new("Nina", "Muster")]);
    assert_gone_everywhere(&v, "Abgabe von Nina Muster.", "Nina Muster");
    assert_gone_everywhere(&v, "Abgabe von Nina Muster.", "Muster");
}

/// A4: In der Liste steht «Nina Maria», im Text nur «Nina».
#[test]
fn a4_part_of_first_name() {
    let v = project(vec![Person::new("Nina Maria", "Muster")]);
    let out = anon(&v, "Nina hat gut gearbeitet, Maria auch.");
    assert!(!out.contains("Nina") && !out.contains("Maria"), "{out}");
}

/// A5: In der Liste steht «Beispiel-Muster», im Text «Beispiel» oder «Muster».
#[test]
fn a5_part_of_double_last_name() {
    let v = project(vec![Person::new("Nina", "Beispiel-Muster")]);
    let out = anon(&v, "Frau Beispiel und Herr Muster.");
    assert!(!out.contains("Beispiel") && !out.contains("Muster"), "{out}");
    // Namenszusätze und kurze Teile nicht einzeln
    let v = project(vec![Person::new("Lea", "von Ah")]);
    let out = anon(&v, "von hier, ah so, Lea von Ah.");
    assert!(out.starts_with("von hier, ah so, ") && !out.contains("Ah."), "{out}");
}

/// B2: Ein früheres Pseudonym entspricht einem echten Vornamen, der wegen A1
/// stehen blieb; auf dem Rückweg wird daraus eine andere Person.
#[test]
fn b2_left_name_does_not_turn_into_other_person() {
    let mut roster = Roster::default();
    let class = roster.add_class_with("INF 24a", vec![Person::new("Nina", "Muster"), Person::new("Nina", "Beispiel"), Person::new("Tobias", "Keller")]);
    let tobias = roster.class(class).unwrap().persons[2].id;
    let mut v = ProjectVault::new("Test");
    // Version 1 hat Tobias zufällig den Namen «Nina Lang» gegeben
    v.pseudonyms.push(nema_core::PseudonymAssignment { person_id: tobias, first_name: "Nina".into(), last_name: "Lang".into() });
    v.link_class(class, &roster);
    let there = anon(&v, "Nina hat abgegeben.");
    let back = apply_to_text(&there, &deanonymize_mapping(&v));
    assert!(!back.contains("Tobias"), "{there} → {back}");
}

/// B3: Zwei E-Mail-Adressen einer Person kommen beide richtig zurück.
#[test]
fn b3_two_email_addresses() {
    let mut p = Person::new("Nina", "Muster");
    p.emails = vec!["nina@schule.ch".into(), "nmuster@privat.ch".into()];
    let v = project(vec![p]);
    let text = "Schule: nina@schule.ch, privat: nmuster@privat.ch";
    let there = anon(&v, text);
    assert!(!there.contains("schule.ch") && !there.contains("privat.ch"), "{there}");
    assert_eq!(apply_to_text(&there, &deanonymize_mapping(&v)), text);
}

/// C2: Echte Namen, die Wörter sind, machen den Text unverständlich.
#[test]
fn c2_names_that_are_words() {
    let v = project(vec![Person::new("Max", "Lang")]);
    let out = anon(&v, "Max Lang: max. 2 Punkte, Text zu lang. Lang hat abgegeben.");
    assert!(out.contains("max. 2 Punkte, Text zu lang."), "{out}");
    assert!(!out.contains("Max Lang") && !out.contains("Lang hat"), "{out}");
}

/// Name mit Apostroph als Blattname in einer Formel: Excel verdoppelt dort
/// den Apostroph (`'Zoé D''Amico'!B1`). Auch dort muss er verschwinden.
#[test]
fn apostrophe_name_in_formula() {
    let v = project(vec![Person::new("Zoé", "D'Amico")]);
    let d = TmpDir::new("apostroph");
    let inp = d.join("in.xlsx");
    make_zip(
        &inp,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/workbook.xml", r#"<workbook><sheets><sheet name="Zoé D'Amico" sheetId="1" r:id="rId1"/></sheets></workbook>"#.as_bytes()),
            ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row r="1"><c r="A1"><f>'Zoé D''Amico'!B1</f><v>1</v></c></row></sheetData></worksheet>"#.as_bytes()),
        ],
    );
    let out = d.join("out.xlsx");
    process_file(&inp, &out, &anonymize_mapping(&v)).unwrap();
    for part in ["xl/workbook.xml", "xl/worksheets/sheet1.xml"] {
        let x = read_part_str(&out, part).unwrap();
        assert!(!x.contains("Amico") && !x.contains("Zoé"), "{part}: {x}");
    }
}

// ------------------------------------------------------------ ab hier neue Schnittstellen

fn ninas() -> ProjectVault {
    project(vec![Person::new("Nina", "Muster"), Person::new("Nina", "Beispiel")])
}

fn code(v: &ProjectVault, last: &str) -> String {
    v.code_for(v.persons.iter().find(|p| p.last_name == last).unwrap().id).unwrap().to_string()
}

/// Dateiname mit Vor- und Nachname derselben Person → nur der Grundcode.
#[test]
fn file_name_pair_becomes_base_code() {
    let v = ninas();
    let d = TmpDir::new("namen");
    let files = vec![d.join("Beispiel_Nina.docx"), d.join("nina-muster.pdf")];
    let out = nema_core::formats::output_paths(&files, &d.join("out"), &anonymize_mapping(&v), "_anonym");
    let names: Vec<String> = out.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, [format!("{}_anonym.docx", code(&v, "Beispiel")), format!("{}_anonym.pdf", code(&v, "Muster"))]);
}

/// Tabellen: Vor- und Nachname in getrennten Spalten, Vorname mehrdeutig →
/// Personen-Codes statt MN (CSV, Excel, OpenDocument).
#[test]
fn table_rows_resolve_ambiguous_first_names() {
    let v = ninas();
    let (m, b) = (code(&v, "Muster"), code(&v, "Beispiel"));
    let mapping = anonymize_mapping(&v);
    let d = TmpDir::new("zeilen");

    let csv = d.join("liste.csv");
    std::fs::write(&csv, "Vorname;Nachname;Note\nNina;Muster;5.5\nNina;Beispiel;4\n").unwrap();
    let out = d.join("liste_anonym.csv");
    process_file(&csv, &out, &mapping).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), format!("Vorname;Nachname;Note\n{m}-VN;{m}-NN;5.5\n{b}-VN;{b}-NN;4\n"));

    let xlsx = d.join("liste.xlsx");
    make_zip(
        &xlsx,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/sharedStrings.xml", b"<sst><si><t>Nina</t></si><si><t>Muster</t></si><si><t>Beispiel</t></si></sst>"),
            ("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="2"><c r="A2" t="s"><v>0</v></c><c r="B2" t="s"><v>2</v></c></row><row r="3"><c r="A3" t="s"><v>0</v></c></row></sheetData></worksheet>"#),
        ],
    );
    let out = d.join("liste_anonym.xlsx");
    process_file(&xlsx, &out, &mapping).unwrap();
    let sheet = read_part_str(&out, "xl/worksheets/sheet1.xml").unwrap();
    for want in [format!("<t>{m}-VN</t>"), format!("<t>{m}-NN</t>"), format!("<t>{b}-VN</t>"), format!("<t>{b}-NN</t>")] {
        assert!(sheet.contains(&want), "{want}: {sheet}");
    }
    // Zeile 3 hat nur «Nina»: bleibt Verweis auf sharedStrings, dort MN
    let ss = read_part_str(&out, "xl/sharedStrings.xml").unwrap();
    assert!(ss.contains("<t>MN-"), "{ss}");

    let ods = d.join("liste.ods");
    let content = br#"<office:document-content><office:body><table:table><table:table-row><table:table-cell office:value-type="string"><text:p>Muster</text:p></table:table-cell><table:table-cell office:value-type="string"><text:p>Nina</text:p></table:table-cell></table:table-row></table:table></office:body></office:document-content>"#;
    make_zip(&ods, &[("mimetype", b"application/vnd.oasis.opendocument.spreadsheet"), ("content.xml", content)]);
    let out = d.join("liste_anonym.ods");
    process_file(&ods, &out, &mapping).unwrap();
    let c = read_part_str(&out, "content.xml").unwrap();
    assert!(c.contains(&format!("<text:p>{m}-NN</text:p>")) && c.contains(&format!("<text:p>{m}-VN</text:p>")), "{c}");
}

/// D1: Python bleibt nach dem Export gültig. Ohne Python schlägt der Test
/// fehl, ausser `NEMA_SKIP_PYTHON=1` ist gesetzt.
#[test]
fn d1_python_stays_valid() {
    let v = project(vec![Person::new("Nina", "Muster")]);
    let d = TmpDir::new("python");
    let src = d.join("nina_muster.py");
    std::fs::write(&src, "# Abgabe von Nina Muster\nnina_punkte = 5\nmuster = nina_punkte - 1\nprint(f\"Nina: {nina_punkte}\")\n").unwrap();
    let mapping = anonymize_mapping(&v);
    let out_path = nema_core::formats::output_paths(std::slice::from_ref(&src), &d.join("out"), &mapping, "_anonym").remove(0);
    let base = code(&v, "Muster");
    assert_eq!(out_path.file_name().unwrap().to_string_lossy(), format!("{}.py", base.replace('-', "_")), "Unterstrich-Form, kein _anonym");
    std::fs::create_dir_all(out_path.parent().unwrap()).unwrap();
    process_file(&src, &out_path, &mapping).unwrap();
    let out = std::fs::read_to_string(&out_path).unwrap();
    assert!(!out.contains("Nina") && !out.contains("nina") && !out.contains("muster ="), "{out}");
    assert!(out.contains(&format!("{}_VN_punkte = 5", base.replace('-', "_"))), "{out}");
    if std::env::var("NEMA_SKIP_PYTHON").as_deref() == Ok("1") {
        return;
    }
    let status = std::process::Command::new("python3")
        .args(["-c", "import ast,sys; ast.parse(open(sys.argv[1], encoding='utf-8').read())"])
        .arg(&out_path)
        .status()
        .expect("python3 nicht gefunden (NEMA_SKIP_PYTHON=1 zum Überspringen)");
    assert!(status.success(), "Python-Syntaxfehler: {out}");
}

/// D2, D3: Blattnamen, Formeln, Tabellennamen und definierte Namen bleiben gültig.
#[test]
fn d2_d3_excel_names_stay_valid() {
    let v = project(vec![Person::new("Nina", "Muster")]);
    let d = TmpDir::new("excel-namen");
    let inp = d.join("in.xlsx");
    make_zip(
        &inp,
        &[
            ("[Content_Types].xml", b"<Types/>"),
            ("xl/workbook.xml", br#"<workbook><sheets><sheet name="Nina" sheetId="1" r:id="rId1"/><sheet name="Nina Muster" sheetId="2" r:id="rId2"/></sheets><definedNames><definedName name="Note_Nina">Nina!$A$2</definedName></definedNames></workbook>"#),
            ("xl/worksheets/sheet1.xml", br#"<worksheet><sheetData><row r="1"><c r="A1"><f>Nina!A2+'Nina Muster'!B1</f><v>1</v></c><c r="B1"><f>SUM(Punkte_Nina[Note])+Note_Nina</f><v>2</v></c></row></sheetData></worksheet>"#),
            ("xl/tables/table1.xml", br#"<table id="1" name="Punkte_Nina" displayName="Punkte_Nina" ref="A1:B3"><tableColumns count="1"><tableColumn id="1" name="Note"/></tableColumns></table>"#),
        ],
    );
    let out = d.join("out.xlsx");
    process_file(&inp, &out, &anonymize_mapping(&v)).unwrap();
    let base = code(&v, "Muster").replace('-', "_");
    let wb = read_part_str(&out, "xl/workbook.xml").unwrap();
    assert!(wb.contains(&format!(r#"<sheet name="{base}_VN""#)) && wb.contains(&format!(r#"<sheet name="{base}""#)), "{wb}");
    assert!(wb.contains(&format!(r#"name="Note_{base}_VN">{base}_VN!$A$2<"#)), "{wb}");
    let sheet = read_part_str(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sheet.contains(&format!("<f>{base}_VN!A2+'{base}'!B1</f>")), "{sheet}");
    assert!(sheet.contains(&format!("SUM(Punkte_{base}_VN[Note])+Note_{base}_VN")), "{sheet}");
    let t = read_part_str(&out, "xl/tables/table1.xml").unwrap();
    assert!(t.contains(&format!(r#"name="Punkte_{base}_VN" displayName="Punkte_{base}_VN""#)), "{t}");
    // gültige Excel-Namen: Buchstabe oder _, dann Buchstaben, Ziffern, _ und .
    let valid = regex::Regex::new(r#"(?:name|displayName)="([^"]*)""#).unwrap();
    for c in valid.captures_iter(&format!("{wb}{t}")) {
        let n = &c[1];
        assert!(!n.contains('-') && n.len() <= 255, "ungültiger Name {n}");
    }
}

/// C2: klein geschriebene häufige Wörter kommen ins Review.
#[test]
fn c2_lowercase_words_go_to_review() {
    let v = project(vec![Person::new("Max", "Lang")]);
    let d = TmpDir::new("review");
    let f = d.join("a.txt");
    std::fs::write(&f, "Max Lang: max. 2 Punkte, Text zu lang.").unwrap();
    let hits = nema_core::formats::scan_fuzzy(&f, &nema_core::mapping::person_mapping(&v, true)).unwrap();
    let found: Vec<&str> = hits.iter().map(|h| h.matched.as_str()).collect();
    assert!(found.contains(&"max") && found.contains(&"lang"), "{found:?}");
}

/// Gleicher voller Name bei zwei Personen: Warnung in Schritt 1.
#[test]
fn duplicate_full_names_are_reported() {
    let v = project(vec![Person::new("Nina", "Muster"), Person::new("Nina", "Muster"), Person::new("Tom", "Muster")]);
    assert_eq!(v.duplicate_full_names(), ["Nina Muster"]);
}

/// Text, der schon im Original wie ein Code des Projekts aussieht, wird gemeldet.
#[test]
fn existing_codes_in_originals_are_reported() {
    let v = project(vec![Person::new("Nina", "Muster")]);
    let base = code(&v, "Muster");
    let d = TmpDir::new("vorhanden");
    let (a, b) = (d.join("a.txt"), d.join("b.txt"));
    std::fs::write(&a, format!("Siehe {base}-VN und {}", base.replace('-', "_"))).unwrap();
    std::fs::write(&b, "nichts").unwrap();
    let found = nema_core::runs::existing_codes(&v, &[a.clone(), b]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, a);
    assert!(found[0].1 >= 2);
}
