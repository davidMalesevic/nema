//! Projekt (z.B. eine Klasse) mit Personen und Pseudonym-Zuordnung.
//! Wird als `ProjectVault` verschlüsselt auf Platte gespeichert.

use crate::person::Person;
use crate::pseudonym;
use crate::roster::{self, Roster};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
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

/// Begriff (Klassenname, Schulname …) und sein Platzhalter in diesem Projekt.
/// `active = false`: wird nicht mehr ersetzt, bleibt aber für das
/// De-Anonymisieren älterer Unterlagen bekannt.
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
    /// Hex-kodierter 32-Byte-Seed für die deterministische Pseudonym-Vergabe.
    pub seed: String,
    /// Alle Personen des Projekts: die Lernenden der verknüpften Klassen
    /// (gleiche ID wie in der Klasse) plus einzeln hinzugefügte.
    #[serde(default)]
    pub persons: Vec<Person>,
    #[serde(default)]
    pub pseudonyms: Vec<PseudonymAssignment>,
    /// Verknüpfte Klassen aus der Lernenden-Verwaltung.
    #[serde(default)]
    pub class_ids: Vec<Uuid>,
    /// Zusätzlich ersetzte Begriffe: Namen der verknüpften Klassen und die
    /// Begriffe aus der Lernenden-Verwaltung. Wird beim Abgleich neu aufgebaut.
    #[serde(default)]
    pub terms: Vec<TermAssignment>,
    /// Ordner, in dem die Unterlagen des Projekts liegen: Datei-Dialoge
    /// starten dort, die Zielordner werden darin vorgeschlagen.
    #[serde(default)]
    pub folder: Option<PathBuf>,
}

impl ProjectVault {
    pub fn new(name: impl Into<String>) -> Self {
        let mut seed = [0u8; 32];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut seed);
        Self {
            version: 1,
            id: Uuid::new_v4(),
            name: name.into(),
            created_at: Utc::now(),
            seed: hex::encode(seed),
            persons: Vec::new(),
            pseudonyms: Vec::new(),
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
        changed |= self.ensure_pseudonyms();
        changed
    }

    /// Baut die Begriffsliste aus den verknüpften Klassen und den Begriffen der
    /// Verwaltung neu auf. Nicht mehr gültige Einträge bleiben inaktiv erhalten.
    fn sync_terms(&mut self, roster: &Roster) -> bool {
        let before = self.terms.clone();
        let mut wanted: Vec<(String, String)> = Vec::new();
        for class in self.class_ids.iter().filter_map(|id| roster.class(*id)) {
            if roster::class_name_is_replaced(&class.name) {
                wanted.push((class.name.trim().to_string(), roster::class_placeholder(class.id)));
            }
        }
        for term in &roster.terms {
            if term.text.trim().chars().count() >= roster::MIN_TERM_LEN {
                wanted.push((term.text.trim().to_string(), roster::term_placeholder(term.id)));
            }
        }
        for t in &mut self.terms {
            t.active = false;
        }
        for (text, replacement) in wanted {
            match self.terms.iter_mut().find(|t| t.replacement == replacement) {
                Some(t) => {
                    t.text = text;
                    t.active = true;
                }
                None => self.terms.push(TermAssignment { text, replacement, active: true }),
            }
        }
        self.terms != before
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
    /// Die Pseudonym-Zuordnungen bleiben erhalten: wird die Klasse später
    /// wieder verknüpft, gelten dieselben Pseudonyme.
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
    }

    /// Name der verknüpften Klasse, zu der die Person gehört (sonst None = Einzelperson).
    pub fn class_of<'a>(&self, person_id: Uuid, roster: &'a Roster) -> Option<&'a str> {
        self.class_ids
            .iter()
            .filter_map(|id| roster.class(*id))
            .find(|c| c.persons.iter().any(|p| p.id == person_id))
            .map(|c| c.name.as_str())
    }

    /// Vergibt für alle Personen ohne Zuordnung ein Pseudonym.
    /// Rückgabe: true, wenn sich etwas geändert hat.
    pub fn ensure_pseudonyms(&mut self) -> bool {
        let mut changed = false;
        let mut taken: HashSet<(String, String)> = self
            .pseudonyms
            .iter()
            .map(|p| (p.first_name.clone(), p.last_name.clone()))
            .collect();
        for person in &self.persons {
            if self.pseudonyms.iter().any(|p| p.person_id == person.id) {
                continue;
            }
            let (first, last) = pseudonym::generate(&self.seed, person.id, &taken);
            taken.insert((first.clone(), last.clone()));
            self.pseudonyms.push(PseudonymAssignment {
                person_id: person.id,
                first_name: first,
                last_name: last,
            });
            changed = true;
        }
        changed
    }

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

    #[test]
    fn pseudonyms_stable_and_complete() {
        let mut v = ProjectVault::new("Mathe 10a");
        v.persons.push(Person::new("Anna", "Müller"));
        v.persons.push(Person::new("Ben", "Schulz"));
        assert!(v.ensure_pseudonyms());
        assert!(!v.ensure_pseudonyms(), "beim zweiten Lauf keine Änderung");
        assert_eq!(v.pseudonyms.len(), 2);

        // deterministisch: frische Vault mit gleichem Seed erzeugt gleiche Pseudonyme
        let mut v2 = ProjectVault::new("Kopie");
        v2.seed = v.seed.clone();
        v2.persons = v.persons.clone();
        v2.ensure_pseudonyms();
        assert_eq!(v.pseudonyms, v2.pseudonyms);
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
        assert_eq!(v.pseudonyms.len(), 3);
        assert!(!v.sync_with_roster(&roster), "ohne Änderung kein erneuter Abgleich");
        let anna = roster.class(a).unwrap().persons[0].id;
        let pseudo = v.assignment_for(anna).unwrap().clone();
        assert_eq!(v.class_of(anna, &roster), Some("INF 24a"));

        // Neue Lernende und Korrekturen kommen im Projekt an, das Pseudonym bleibt
        roster.class_mut(a).unwrap().persons[0].last_name = "Mueller".into();
        roster.class_mut(a).unwrap().persons.push(Person::new("Cem", "Yilmaz"));
        assert!(v.sync_with_roster(&roster));
        assert_eq!(v.persons.len(), 4);
        assert_eq!(v.person(anna).unwrap().last_name, "Mueller");
        assert_eq!(v.assignment_for(anna), Some(&pseudo));

        // Aus der Klasse entfernt: bleibt als Einzelperson im Projekt
        roster.class_mut(a).unwrap().persons.retain(|p| p.id != anna);
        v.sync_with_roster(&roster);
        assert!(v.person(anna).is_some());
        assert_eq!(v.class_of(anna, &roster), None);

        // Verknüpfung lösen entfernt die Klassen-Lernenden, nicht die Einzelpersonen
        v.unlink_class(a, &roster);
        assert_eq!(v.persons.len(), 2);
        assert!(v.person(anna).is_some());

        // Wieder verknüpfen: gleiche Pseudonyme wie zuvor
        let ben = roster.class(a).unwrap().persons[0].id;
        let ben_pseudo = v.assignment_for(ben).unwrap().clone();
        v.link_class(a, &roster);
        assert_eq!(v.assignment_for(ben), Some(&ben_pseudo));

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
        let placeholder = roster::class_placeholder(a);
        let term = |v: &ProjectVault| v.terms.iter().find(|t| t.replacement == placeholder).cloned().unwrap();
        assert_eq!(term(&v).text, "INF 24a");

        roster.class_mut(a).unwrap().name = "INF 25b".into();
        assert!(v.sync_with_roster(&roster));
        let t = term(&v);
        assert_eq!((t.text.as_str(), t.active), ("INF 25b", true));
        assert_eq!(v.terms.iter().filter(|t| t.replacement == placeholder).count(), 1);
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
