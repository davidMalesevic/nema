//! Projekt (z.B. eine Klasse) mit Personen und ihren Codes.
//! Wird als `ProjectVault` verschlüsselt auf Platte gespeichert.
//!
//! Jeder vergebene Platzhalter steht mit Person, Art und Originaltext in
//! `placeholders`. Die Tabelle wächst nur: Fällt ein Namensteil weg, wird eine
//! Klasse gelöst oder eine Person entfernt, bleibt der Eintrag (inaktiv)
//! erhalten, damit ältere Exporte lesbar bleiben.

use crate::person::{name_parts, Person};
use crate::pseudonym::{self, CodeError};
use crate::roster::{self, Roster};
use crate::spelling::fold;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Unterordner im Projektordner, in dem Nema seine Ausgaben ablegt.
pub const OUTPUT_FOLDER: &str = "Nema";

/// Ordner, die Nema im Projektordner anlegt und selbst verwaltet.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputDirs {
    /// `<Projektordner>/Nema` — enthält alle folgenden.
    pub root: PathBuf,
    /// Anonymisierte Exporte, je Lauf ein Unterordner: geht an die KI.
    pub for_ai: PathBuf,
    /// Hier legt man die bewerteten Dateien von der KI ab.
    pub from_ai: PathBuf,
    /// De-anonymisierte Ergebnisse, je Lauf ein Unterordner.
    pub with_names: PathBuf,
}

impl OutputDirs {
    pub fn in_folder(folder: &Path) -> Self {
        let root = folder.join(OUTPUT_FOLDER);
        Self {
            for_ai: root.join("Für die KI"),
            from_ai: root.join("Von der KI zurück"),
            with_names: root.join("Mit Namen"),
            root,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

/// Aktuelle Version der Projektdatei. Version 2: Codes statt erfundener Namen.
/// Dateien mit höherer Version werden abgelehnt statt überschrieben.
pub const CURRENT_VERSION: u32 = 2;

/// Art eines Platzhalters.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlaceholderKind {
    /// «Vorname Nachname» → Grundcode `LE-K7M`
    Full,
    /// «Nachname, Vorname» → `LE-K7M-NNVN`
    LastFirst,
    /// Nachname → `LE-K7M-NN`
    Last,
    /// Vorname → `LE-K7M-VN`
    First,
    /// n-ter Teil eines mehrteiligen Vornamens → `LE-K7M-VN1` …
    FirstPart(u8),
    /// n-ter Teil eines mehrteiligen Nachnamens → `LE-K7M-NN1` …
    LastPart(u8),
    /// n-te E-Mail-Adresse → `le-k7m-em@anonym.invalid`, `le-k7m-em2@…`
    Email(u8),
    /// Teil vor dem @ der n-ten E-Mail-Adresse → `LE-K7M-EM`, `LE-K7M-EM2`
    EmailLocal(u8),
    /// Matrikelnummer → `PN-…`
    Matriculation,
    /// Name oder Namensteil, der auf mehrere Personen passt → `MN-…`
    Ambiguous,
    /// Klassenname → `KL-…`
    Class,
    /// Begriff aus der Verwaltung → `BG-…`
    Term,
}

/// Ein vergebener Platzhalter.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Placeholder {
    /// So steht er im Export (Bindestrich-Form)
    pub code: String,
    pub kind: PlaceholderKind,
    #[serde(default)]
    pub person_id: Option<Uuid>,
    /// Klasse oder Begriff, zu dem der Platzhalter gehört
    #[serde(default)]
    pub source_id: Option<Uuid>,
    /// Originaltext; korrigierte Schreibweisen aktualisieren ihn
    pub original: String,
    /// Beim Anonymisieren verwenden. Inaktive Einträge gelten nur noch für
    /// den Rückweg.
    #[serde(default)]
    pub active: bool,
}

/// Code im heutigen Format (`XX-` und drei Zeichen mit Prüfregel)?
fn is_current_code(code: &str) -> bool {
    code.len() == 6 && code.as_bytes()[2] == b'-' && pseudonym::is_valid_core(&code[3..])
}

/// Suffix eines Personen-Platzhalters (Bindestrich-Form).
fn person_code(base: &str, kind: PlaceholderKind) -> String {
    let n = |i: u8| if i <= 1 { String::new() } else { i.to_string() };
    match kind {
        PlaceholderKind::Full => base.to_string(),
        PlaceholderKind::LastFirst => format!("{base}-NNVN"),
        PlaceholderKind::Last => format!("{base}-NN"),
        PlaceholderKind::First => format!("{base}-VN"),
        PlaceholderKind::FirstPart(i) => format!("{base}-VN{i}"),
        PlaceholderKind::LastPart(i) => format!("{base}-NN{i}"),
        PlaceholderKind::Email(i) => format!("{}-em{}@anonym.invalid", base.to_lowercase(), n(i)),
        PlaceholderKind::EmailLocal(i) => format!("{base}-EM{}", n(i)),
        _ => base.to_string(),
    }
}

/// Erfundener Name aus Projekten vor Version 2. Bleibt nur für den Rückweg
/// älterer Exporte gespeichert; neue Projekte bekommen keine mehr.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PseudonymAssignment {
    pub person_id: Uuid,
    pub first_name: String,
    pub last_name: String,
}

impl PseudonymAssignment {
    pub fn full(&self) -> String {
        format!("{} {}", self.first_name, self.last_name)
    }
    pub fn last_first(&self) -> String {
        format!("{}, {}", self.last_name, self.first_name)
    }
}

/// Begriff (Klassenname, Schulname …) und sein Platzhalter aus Projekten vor
/// Version 2. Wird beim Öffnen in `placeholders` übernommen (inaktiv).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TermAssignment {
    pub text: String,
    pub replacement: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectVault {
    pub version: u32,
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
    /// Seed der früheren Pseudonym-Vergabe (vor Version 2). Wird nicht mehr
    /// verwendet: Codes werden zufällig vergeben und gespeichert.
    #[serde(default)]
    pub seed: String,
    /// Alle Personen des Projekts: die Lernenden der verknüpften Klassen
    /// (gleiche ID wie in der Klasse) plus einzeln hinzugefügte.
    #[serde(default)]
    pub persons: Vec<Person>,
    /// Erfundene Namen aus Version 1, nur für den Rückweg.
    #[serde(default)]
    pub pseudonyms: Vec<PseudonymAssignment>,
    /// Alle je vergebenen Platzhalter (Codes), wächst nur.
    #[serde(default)]
    pub placeholders: Vec<Placeholder>,
    /// Verknüpfte Klassen aus der Lernenden-Verwaltung.
    #[serde(default)]
    pub class_ids: Vec<Uuid>,
    /// Begriffe aus Version 1; beim Öffnen nach `placeholders` übernommen.
    #[serde(default)]
    pub terms: Vec<TermAssignment>,
    /// Ordner, in dem die Unterlagen des Projekts liegen: Datei-Dialoge
    /// starten dort, die Zielordner werden darin vorgeschlagen.
    #[serde(default)]
    pub folder: Option<PathBuf>,
}

impl ProjectVault {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            version: CURRENT_VERSION,
            id: Uuid::new_v4(),
            name: name.into(),
            created_at: Utc::now(),
            seed: String::new(),
            persons: Vec::new(),
            pseudonyms: Vec::new(),
            placeholders: Vec::new(),
            class_ids: Vec::new(),
            terms: Vec::new(),
            folder: None,
        }
    }

    /// Vorgeschlagene Zielordner, falls ein Projektordner gesetzt ist.
    pub fn output_dirs(&self) -> Option<OutputDirs> {
        self.folder.as_deref().map(OutputDirs::in_folder)
    }

    /// Gleicht das Projekt mit den verknüpften Klassen ab:
    /// neue Lernende kommen dazu, geänderte Angaben werden übernommen.
    /// Wer aus einer Klasse entfernt wurde (oder deren Klasse gelöscht wurde),
    /// bleibt als Einzelperson im Projekt, damit ältere Unterlagen weiterhin
    /// de-anonymisiert werden können. Rückgabe: true, wenn sich etwas geändert hat.
    pub fn sync_with_roster(&mut self, roster: &Roster) -> bool {
        let mut changed = false;
        let before = self.class_ids.len();
        self.class_ids.retain(|id| roster.class(*id).is_some());
        changed |= self.class_ids.len() != before;

        for class_id in &self.class_ids {
            let Some(class) = roster.class(*class_id) else { continue };
            for person in &class.persons {
                match self.persons.iter_mut().find(|p| p.id == person.id) {
                    Some(existing) if existing != person => {
                        *existing = person.clone();
                        changed = true;
                    }
                    Some(_) => {}
                    None => {
                        self.persons.push(person.clone());
                        changed = true;
                    }
                }
            }
        }
        changed |= self.sync_terms(roster);
        // Ist der Vorrat erschöpft, bricht der nächste Export mit klarer
        // Meldung ab (`sync_codes` dort erneut).
        changed |= self.sync_codes().unwrap_or(true);
        changed
    }

    /// Gleicht Klassennamen und Begriffe der Verwaltung ab. Neue bekommen
    /// einen zufälligen Code dieses Projekts, umbenannte behalten ihn. Nicht
    /// mehr gültige Einträge bleiben inaktiv erhalten.
    fn sync_terms(&mut self, roster: &Roster) -> bool {
        let before = self.placeholders.clone();
        let mut wanted: Vec<(PlaceholderKind, Uuid, String)> = Vec::new();
        for class in self.class_ids.iter().filter_map(|id| roster.class(*id)) {
            if roster::class_name_is_replaced(&class.name) {
                wanted.push((PlaceholderKind::Class, class.id, class.name.trim().to_string()));
            }
        }
        for term in &roster.terms {
            if term.text.trim().chars().count() >= roster::MIN_TERM_LEN {
                wanted.push((PlaceholderKind::Term, term.id, term.text.trim().to_string()));
            }
        }
        for p in self.placeholders.iter_mut().filter(|p| matches!(p.kind, PlaceholderKind::Class | PlaceholderKind::Term)) {
            p.active = false;
        }
        for (kind, source, text) in wanted {
            let found = self.placeholders.iter_mut().find(|p| p.kind == kind && p.source_id == Some(source) && is_current_code(&p.code));
            match found {
                Some(p) => {
                    p.original = text;
                    p.active = true;
                }
                None => {
                    let prefix = if kind == PlaceholderKind::Class { pseudonym::CLASS } else { pseudonym::TERM };
                    // erschöpft (529 Klassen oder Begriffe): nicht ersetzt, die
                    // Schlusskontrolle findet sie nicht (keine Personen)
                    let Ok(code) = pseudonym::allocate(prefix, &self.taken_cores(prefix)) else { continue };
                    self.placeholders.push(Placeholder { code, kind, person_id: None, source_id: Some(source), original: text, active: true });
                }
            }
        }
        self.placeholders != before
    }

    /// Verknüpft eine Klasse und übernimmt ihre Lernenden.
    pub fn link_class(&mut self, class_id: Uuid, roster: &Roster) {
        if roster.class(class_id).is_some() && !self.class_ids.contains(&class_id) {
            self.class_ids.push(class_id);
        }
        self.sync_with_roster(roster);
    }

    /// Löst die Verknüpfung und entfernt die Lernenden dieser Klasse aus dem
    /// Projekt (ausser sie gehören zu einer anderen verknüpften Klasse).
    /// Die Codes bleiben erhalten: wird die Klasse später wieder verknüpft,
    /// gelten dieselben Codes.
    pub fn unlink_class(&mut self, class_id: Uuid, roster: &Roster) {
        self.class_ids.retain(|id| *id != class_id);
        if let Some(class) = roster.class(class_id) {
            let keep: HashSet<Uuid> = self
                .class_ids
                .iter()
                .filter_map(|id| roster.class(*id))
                .flat_map(|c| c.persons.iter().map(|p| p.id))
                .collect();
            let gone: HashSet<Uuid> = class.persons.iter().map(|p| p.id).filter(|id| !keep.contains(id)).collect();
            self.persons.retain(|p| !gone.contains(&p.id));
        }
        self.sync_terms(roster);
        let _ = self.sync_codes();
    }

    /// Name der verknüpften Klasse, zu der die Person gehört (sonst None = Einzelperson).
    pub fn class_of<'a>(&self, person_id: Uuid, roster: &'a Roster) -> Option<&'a str> {
        self.class_ids
            .iter()
            .filter_map(|id| roster.class(*id))
            .find(|c| c.persons.iter().any(|p| p.id == person_id))
            .map(|c| c.name.as_str())
    }

    /// Vergebene Codes (ohne Präfix) im Vorrat von `prefix`.
    fn taken_cores(&self, prefix: &str) -> HashSet<String> {
        let pool = pseudonym::pool_of(prefix);
        self.placeholders
            .iter()
            .filter(|p| pool.iter().any(|pre| p.code.len() >= 6 && p.code[..2].eq_ignore_ascii_case(pre) && p.code.as_bytes()[2] == b'-'))
            .filter_map(|p| pseudonym::core_of(&p.code))
            .collect()
    }

    /// Grundcode einer Person (`LE-K7M`), falls vergeben.
    pub fn code_for(&self, person_id: Uuid) -> Option<&str> {
        self.placeholders
            .iter()
            .find(|p| p.person_id == Some(person_id) && p.kind == PlaceholderKind::Full)
            .map(|p| p.code.as_str())
    }

    /// Platzhalter, die eine Person heute braucht: (Art, Originaltext).
    fn wanted_for(person: &Person) -> Vec<(PlaceholderKind, String)> {
        use PlaceholderKind::*;
        let mut out = vec![(Full, person.full_name()), (Last, person.last_name.trim().to_string())];
        if !person.first_name.trim().is_empty() {
            out.push((LastFirst, person.last_first()));
            out.push((First, person.first_name.trim().to_string()));
        }
        for (i, part) in name_parts(&person.first_name).into_iter().enumerate() {
            out.push((FirstPart(i as u8 + 1), part));
        }
        for (i, part) in name_parts(&person.last_name).into_iter().enumerate() {
            out.push((LastPart(i as u8 + 1), part));
        }
        for (i, email) in person.emails.iter().map(|e| e.trim()).filter(|e| !e.is_empty()).enumerate() {
            out.push((Email(i as u8 + 1), email.to_string()));
            if let Some(local) = email.split('@').next().filter(|l| !l.is_empty()) {
                out.push((EmailLocal(i as u8 + 1), local.to_string()));
            }
        }
        if let Some(m) = person.matriculation.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            out.push((Matriculation, m.to_string()));
        }
        out.retain(|(_, t)| !t.trim().is_empty());
        out
    }

    /// Vergibt fehlende Codes und gleicht die Tabelle mit den Personen ab:
    /// - jede Person bekommt einen Grundcode, der bleibt;
    /// - korrigierte Schreibweisen aktualisieren den Originaltext;
    /// - weggefallene Namensteile und entfernte Personen werden inaktiv;
    /// - Texte, die auf mehrere Personen passen, bekommen einen `MN`-Code.
    ///
    /// Rückgabe: true, wenn sich etwas geändert hat. Vor einem Export
    /// aufrufen und speichern (siehe `runs::export_anonymized`).
    pub fn sync_codes(&mut self) -> Result<bool, CodeError> {
        use PlaceholderKind::*;
        let before = self.placeholders.clone();
        let present: HashSet<Uuid> = self.persons.iter().map(|p| p.id).collect();
        for p in self.placeholders.iter_mut().filter(|p| p.person_id.is_some()) {
            p.active = false;
        }
        let persons = self.persons.clone();
        for person in &persons {
            let base = match self.code_for(person.id) {
                Some(c) => c.to_string(),
                None => pseudonym::allocate(pseudonym::PERSON, &self.taken_cores(pseudonym::PERSON))?,
            };
            for (kind, original) in Self::wanted_for(person) {
                // frühere `PN-`-Werte (Version 1) sind nur für den Rückweg da
                let current = |p: &Placeholder| kind != Matriculation || is_current_code(&p.code);
                match self.placeholders.iter_mut().find(|p| p.person_id == Some(person.id) && p.kind == kind && current(p)) {
                    Some(p) => {
                        p.original = original;
                        p.active = true;
                    }
                    None => {
                        let code = if kind == Matriculation {
                            pseudonym::allocate(pseudonym::MATRICULATION, &self.taken_cores(pseudonym::MATRICULATION))?
                        } else {
                            person_code(&base, kind)
                        };
                        self.placeholders.push(Placeholder { code, kind, person_id: Some(person.id), source_id: None, original, active: true });
                    }
                }
            }
        }
        debug_assert!(self.placeholders.iter().filter(|p| p.active).all(|p| p.person_id.is_none_or(|id| present.contains(&id))));

        // Mehrdeutige Texte: Namen und Namensteile, die bei mehreren Personen
        // vorkommen (auch Vorname bei der einen, Nachname bei der anderen)
        let mut owners: HashMap<String, (String, HashSet<Uuid>)> = HashMap::new();
        for p in self.placeholders.iter().filter(|p| p.active) {
            let (Some(id), Full | LastFirst | Last | First | FirstPart(_) | LastPart(_) | EmailLocal(_)) = (p.person_id, p.kind) else { continue };
            owners.entry(fold(&p.original)).or_insert_with(|| (p.original.clone(), HashSet::new())).1.insert(id);
        }
        let mut ambiguous: Vec<(String, String)> = owners.into_iter().filter(|(_, (_, ids))| ids.len() > 1).map(|(k, (orig, _))| (k, orig)).collect();
        ambiguous.sort();
        for p in self.placeholders.iter_mut().filter(|p| p.kind == Ambiguous) {
            p.active = false;
        }
        for (key, original) in ambiguous {
            match self.placeholders.iter_mut().find(|p| p.kind == Ambiguous && fold(&p.original) == key) {
                Some(p) => p.active = true,
                None => {
                    let code = pseudonym::allocate(pseudonym::AMBIGUOUS, &self.taken_cores(pseudonym::AMBIGUOUS))?;
                    self.placeholders.push(Placeholder { code, kind: Ambiguous, person_id: None, source_id: None, original, active: true });
                }
            }
        }
        Ok(self.placeholders != before)
    }

    /// Stellt ein Projekt aus Version 1 um: Begriffe und die früheren
    /// `PN-`-Werte kommen als inaktive Einträge in die Tabelle, die erfundenen
    /// Namen bleiben für den Rückweg. Danach bekommen alle Personen Codes.
    /// Rückgabe: true, wenn umgestellt wurde.
    pub fn migrate(&mut self) -> bool {
        if self.version >= CURRENT_VERSION {
            return false;
        }
        for t in std::mem::take(&mut self.terms) {
            let kind = if t.replacement.starts_with("KL-") { PlaceholderKind::Class } else { PlaceholderKind::Term };
            if !self.placeholders.iter().any(|p| p.code == t.replacement) {
                self.placeholders.push(Placeholder { code: t.replacement, kind, person_id: None, source_id: None, original: t.text, active: false });
            }
        }
        for person in &self.persons {
            if let Some(m) = person.matriculation.as_deref().filter(|m| !m.trim().is_empty()) {
                let code = crate::mapping::legacy_matriculation(person.id);
                self.placeholders.push(Placeholder { code, kind: PlaceholderKind::Matriculation, person_id: Some(person.id), source_id: None, original: m.to_string(), active: false });
            }
        }
        self.version = CURRENT_VERSION;
        let _ = self.sync_codes();
        true
    }

    /// Volle Namen, die mehrere Personen tragen. Der Name allein genügt dann
    /// nicht zur Zuordnung: Im Export steht für ihn ein `MN`-Code.
    pub fn duplicate_full_names(&self) -> Vec<String> {
        let mut seen: HashMap<String, (String, usize)> = HashMap::new();
        for p in &self.persons {
            let e = seen.entry(fold(&p.full_name())).or_insert_with(|| (p.full_name(), 0));
            e.1 += 1;
        }
        let mut out: Vec<String> = seen.into_values().filter(|(_, n)| *n > 1).map(|(name, _)| name).collect();
        out.sort();
        out
    }

    /// Erfundener Name aus Version 1 (nur noch für den Rückweg).
    pub fn assignment_for(&self, person_id: Uuid) -> Option<&PseudonymAssignment> {
        self.pseudonyms.iter().find(|p| p.person_id == person_id)
    }

    pub fn person(&self, id: Uuid) -> Option<&Person> {
        self.persons.iter().find(|p| p.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1000 zufällige Projekte mit je 60 Personen (einige mit gleichem
    /// Vornamen, also mit MN-Codes) und eines mit 300: alle Codes gültig,
    /// eindeutig, paarweise in mindestens zwei Zeichen verschieden und nie
    /// durch einen Zeichendreher ineinander überführbar.
    #[test]
    fn random_projects_have_distinct_codes() {
        fn check(n: usize, round: usize) {
            let mut v = ProjectVault::new("Test");
            for i in 0..n {
                let first = if i % 10 == 0 { "Nina".to_string() } else { format!("Vorname{round}x{i}") };
                v.persons.push(Person::new(&first, format!("Nachname{i}")));
            }
            v.sync_codes().unwrap();
            let mut cores: Vec<Vec<char>> = v
                .placeholders
                .iter()
                .filter(|p| matches!(p.kind, PlaceholderKind::Full | PlaceholderKind::Ambiguous))
                .map(|p| {
                    assert!(pseudonym::is_valid_core(&p.code[3..6]), "{}", p.code);
                    p.code[3..6].chars().collect()
                })
                .collect();
            let len = cores.len();
            cores.sort();
            cores.dedup();
            assert_eq!(cores.len(), len, "LE und MN eindeutig");
            for (i, a) in cores.iter().enumerate() {
                for b in &cores[i + 1..] {
                    assert!(a.iter().zip(b).filter(|(x, y)| x != y).count() >= 2, "{a:?} {b:?}");
                    for (x, y) in [(0, 1), (1, 2), (0, 2)] {
                        let mut t = a.clone();
                        t.swap(x, y);
                        assert_ne!(&t, b, "Dreher {a:?} → {b:?}");
                    }
                }
            }
        }
        for round in 0..1000 {
            check(60, round);
        }
        check(300, 0);
    }

    #[test]
    fn codes_stable_and_complete() {
        let mut v = ProjectVault::new("Mathe 10a");
        v.persons.push(Person::new("Anna", "Müller"));
        v.persons.push(Person::new("Ben", "Schulz"));
        assert!(v.sync_codes().unwrap());
        assert!(!v.sync_codes().unwrap(), "beim zweiten Lauf keine Änderung");
        assert!(v.pseudonyms.is_empty(), "keine erfundenen Namen");
        let a = v.code_for(v.persons[0].id).unwrap().to_string();
        let b = v.code_for(v.persons[1].id).unwrap().to_string();
        assert_ne!(a, b);
        for c in [&a, &b] {
            assert!(c.starts_with("LE-") && pseudonym::is_valid_core(&c[3..]), "{c}");
        }
        let codes: Vec<&str> = v.placeholders.iter().filter(|p| p.person_id == Some(v.persons[0].id)).map(|p| p.code.as_str()).collect();
        for want in [a.clone(), format!("{a}-NNVN"), format!("{a}-NN"), format!("{a}-VN")] {
            assert!(codes.contains(&want.as_str()), "{want} fehlt: {codes:?}");
        }
        // jeder Platzhalter steht für genau einen Originaltext
        let mut seen = HashSet::new();
        assert!(v.placeholders.iter().all(|p| seen.insert(p.code.clone())));

        // nicht aus Seed, ID oder Reihenfolge abgeleitet: gleiche Personen in
        // neuem Projekt bekommen andere Codes (praktisch immer)
        let mut w = ProjectVault::new("Kopie");
        w.persons = v.persons.clone();
        w.sync_codes().unwrap();
        let mut differ = w.code_for(v.persons[0].id) != Some(a.as_str());
        differ |= w.code_for(v.persons[1].id) != Some(b.as_str());
        assert!(differ);
    }

    #[test]
    fn codes_survive_corrections_parts_and_removal() {
        let mut v = ProjectVault::new("Test");
        let mut p = Person::new("Nina Maria", "Beispiel-Muster");
        p.emails = vec!["nina@schule.ch".into(), "nmuster@privat.ch".into()];
        p.matriculation = Some("123456".into());
        let id = p.id;
        v.persons.push(p);
        v.sync_codes().unwrap();
        let base = v.code_for(id).unwrap().to_string();
        let code_of = |v: &ProjectVault, kind| v.placeholders.iter().find(|p| p.person_id == Some(id) && p.kind == kind).cloned().unwrap();
        use PlaceholderKind::*;
        assert_eq!(code_of(&v, FirstPart(2)).code, format!("{base}-VN2"));
        assert_eq!(code_of(&v, LastPart(1)).original, "Beispiel");
        assert_eq!(code_of(&v, Email(2)).code, format!("{}-em2@anonym.invalid", base.to_lowercase()));
        assert_eq!(code_of(&v, EmailLocal(1)).code, format!("{base}-EM"));
        let pn = code_of(&v, Matriculation).code;
        assert!(pn.starts_with("PN-") && pseudonym::is_valid_core(&pn[3..]));

        // Korrektur: Originaltext aktualisiert, Code bleibt; weggefallener Teil inaktiv
        v.persons[0].first_name = "Nina".into();
        v.persons[0].last_name = "Beispiel-Mustér".into();
        assert!(v.sync_codes().unwrap());
        assert_eq!(v.code_for(id), Some(base.as_str()));
        assert_eq!(code_of(&v, LastPart(2)).original, "Mustér");
        let vn2 = code_of(&v, FirstPart(2));
        assert!(!vn2.active && vn2.original == "Maria", "bleibt für alte Exporte");

        // Neue Person macht «Nina» mehrdeutig: MN-Code, alte Codes bleiben
        v.persons.push(Person::new("Nina", "Andere"));
        v.sync_codes().unwrap();
        let mn = v.placeholders.iter().find(|p| p.kind == Ambiguous && p.original == "Nina").unwrap().clone();
        assert!(mn.code.starts_with("MN-") && mn.active);
        assert_ne!(mn.code[3..], base[3..], "LE und MN teilen den Vorrat");
        assert_eq!(code_of(&v, First).code, format!("{base}-VN"));

        // Person entfernt: Einträge bleiben, inaktiv; MN wird inaktiv
        v.persons.retain(|p| p.id == id);
        v.sync_codes().unwrap();
        assert!(v.placeholders.iter().filter(|p| p.person_id == Some(id)).any(|p| p.active));
        assert!(!v.placeholders.iter().find(|p| p.code == mn.code).unwrap().active);
        v.persons.clear();
        v.sync_codes().unwrap();
        assert!(v.placeholders.iter().all(|p| !p.active));
        assert!(v.placeholders.iter().any(|p| p.code == base), "Tabelle wächst nur");
    }

    #[test]
    fn vorname_of_one_nachname_of_other_is_ambiguous() {
        let mut v = ProjectVault::new("Test");
        v.persons.push(Person::new("Martin", "Keller"));
        v.persons.push(Person::new("Sara", "Martin"));
        v.sync_codes().unwrap();
        assert!(v.placeholders.iter().any(|p| p.kind == PlaceholderKind::Ambiguous && p.original == "Martin"));
    }

    #[test]
    fn classes_sync_into_project() {
        let mut roster = Roster::default();
        let a = roster.add_class("INF 24a");
        roster.class_mut(a).unwrap().persons.push(Person::new("Anna", "Müller"));
        roster.class_mut(a).unwrap().persons.push(Person::new("Ben", "Schulz"));

        let mut v = ProjectVault::new("Modul 319");
        v.persons.push(Person::new("Gast", "Einzeln"));
        v.link_class(a, &roster);
        assert_eq!(v.persons.len(), 3);
        assert!(v.persons.iter().all(|p| v.code_for(p.id).is_some()));
        assert!(!v.sync_with_roster(&roster), "ohne Änderung kein erneuter Abgleich");
        let anna = roster.class(a).unwrap().persons[0].id;
        let code = v.code_for(anna).unwrap().to_string();
        assert_eq!(v.class_of(anna, &roster), Some("INF 24a"));

        // Neue Lernende und Korrekturen kommen im Projekt an, das Pseudonym bleibt
        roster.class_mut(a).unwrap().persons[0].last_name = "Mueller".into();
        roster.class_mut(a).unwrap().persons.push(Person::new("Cem", "Yilmaz"));
        assert!(v.sync_with_roster(&roster));
        assert_eq!(v.persons.len(), 4);
        assert_eq!(v.person(anna).unwrap().last_name, "Mueller");
        assert_eq!(v.code_for(anna), Some(code.as_str()));

        // Aus der Klasse entfernt: bleibt als Einzelperson im Projekt
        roster.class_mut(a).unwrap().persons.retain(|p| p.id != anna);
        v.sync_with_roster(&roster);
        assert!(v.person(anna).is_some());
        assert_eq!(v.class_of(anna, &roster), None);

        // Verknüpfung lösen entfernt die Klassen-Lernenden, nicht die Einzelpersonen
        v.unlink_class(a, &roster);
        assert_eq!(v.persons.len(), 2);
        assert!(v.person(anna).is_some());

        // Wieder verknüpfen: gleiche Codes wie zuvor
        let ben = roster.class(a).unwrap().persons[0].id;
        let ben_code = v.code_for(ben).unwrap().to_string();
        v.link_class(a, &roster);
        assert_eq!(v.code_for(ben), Some(ben_code.as_str()));

        // Klasse gelöscht: Lernende bleiben, Verknüpfung verschwindet
        roster.remove_class(a);
        assert!(v.sync_with_roster(&roster));
        assert!(v.class_ids.is_empty());
        assert_eq!(v.persons.len(), 4);
    }

    #[test]
    fn renamed_class_keeps_placeholder() {
        let mut roster = Roster::default();
        let a = roster.add_class("INF 24a");
        let mut v = ProjectVault::new("Modul 319");
        v.link_class(a, &roster);
        let term = |v: &ProjectVault| v.placeholders.iter().find(|t| t.source_id == Some(a)).cloned().unwrap();
        let placeholder = term(&v).code;
        assert!(placeholder.starts_with("KL-") && pseudonym::is_valid_core(&placeholder[3..]), "{placeholder}");
        assert_eq!(term(&v).original, "INF 24a");

        roster.class_mut(a).unwrap().name = "INF 25b".into();
        assert!(v.sync_with_roster(&roster));
        let t = term(&v);
        assert_eq!((t.original.as_str(), t.active, t.code.as_str()), ("INF 25b", true, placeholder.as_str()));
        assert_eq!(v.placeholders.iter().filter(|t| t.code == placeholder).count(), 1);
    }

    #[test]
    fn old_project_files_load_without_classes() {
        let mut v = ProjectVault::new("Alt");
        v.persons.push(Person::new("Anna", "Müller"));
        let mut json = serde_json::to_value(&v).unwrap();
        json.as_object_mut().unwrap().remove("class_ids");
        let loaded: ProjectVault = serde_json::from_value(json).unwrap();
        assert!(loaded.class_ids.is_empty());
        assert_eq!(loaded.persons.len(), 1);
    }

    #[test]
    fn project_folder_is_optional_and_suggests_output_dirs() {
        let mut v = ProjectVault::new("Alt");
        let mut json = serde_json::to_value(&v).unwrap();
        json.as_object_mut().unwrap().remove("folder");
        let loaded: ProjectVault = serde_json::from_value(json).unwrap();
        assert!(loaded.folder.is_none());
        assert!(loaded.output_dirs().is_none());

        v.folder = Some(PathBuf::from("/home/lp/M349"));
        let dirs = v.output_dirs().unwrap();
        assert_eq!(dirs.root, PathBuf::from("/home/lp/M349/Nema"));
        for d in [&dirs.for_ai, &dirs.from_ai, &dirs.with_names] {
            assert!(d.starts_with(&dirs.root));
        }
        let back: ProjectVault = serde_json::from_value(serde_json::to_value(&v).unwrap()).unwrap();
        assert_eq!(back.folder, v.folder);
    }
}
