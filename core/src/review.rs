//! Review eines Exports (A6, A8, A9, A15).
//!
//! Nach dem Export sammelt das Review alles, was ein Mensch entscheiden muss:
//! Tippfehler-Varianten, klein geschriebene Namen, die Wörter sind,
//! wahrscheinliche Benutzernamen, Funde der Schlusskontrolle, Codes, die
//! schon im Original standen, und Dateien, die sich nicht durchsuchen liessen.
//! Jeder Eintrag hat eine Quelle, eine Stelle und, wo möglich, einen Vorschlag.
//!
//! Entscheidungen: «ersetzen» (mit dem Vorschlag) oder «unbedenklich». Beide
//! gelten für diesen Export. Bestätigte Ersetzungen werden je Datei gemerkt
//! und bei jedem Durchgang alle wieder angewendet: Die Ausgabe wird aus dem
//! Original neu geschrieben, mit allen bisher bestätigten Treffern (A8).
//! Treffer in Datei- und Ordnernamen benennen die Ausgabe um (A9).
//!
//! Nach jedem Durchgang läuft die Schlusskontrolle erneut. Was als
//! unbedenklich markiert ist, zählt dort nicht mehr als Fund. Freigegeben
//! wird der Export erst, wenn nichts mehr offen ist.

use crate::audit::Finding;
use crate::fuzzy::{FuzzyHit, Source};
use crate::person::NamePart;
use crate::project::ProjectVault;
use crate::spelling::fold;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Entscheidung zu einem Eintrag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Open,
    Replaced,
    Harmless,
}

/// Ein Eintrag im Review.
#[derive(Debug, Clone)]
pub struct Item {
    pub source: Source,
    /// Original (None bei Funden ohne bekannte Quelle)
    pub input: Option<PathBuf>,
    /// Datei im Export
    pub output: PathBuf,
    /// Stelle, z.B. «Absatz 3», «Seite 2», «Dateiname»
    pub location: String,
    /// gefundener Text
    pub matched: String,
    /// Name aus der Liste, zu dem der Treffer gehört
    pub identifier: String,
    /// vorgeschlagene Ersetzung (Code); None: nur «unbedenklich» möglich
    pub replacement: Option<String>,
    pub context: String,
    pub similarity: Option<f32>,
    pub decision: Decision,
    /// in der Oberfläche angehakt
    pub selected: bool,
}

impl Item {
    fn from_hit(hit: FuzzyHit, input: &Path, output: &Path) -> Self {
        Item {
            source: hit.source,
            input: Some(input.to_path_buf()),
            output: output.to_path_buf(),
            location: hit.location,
            matched: hit.matched,
            identifier: hit.identifier,
            replacement: Some(hit.replacement),
            context: hit.context,
            similarity: Some(hit.similarity),
            decision: Decision::Open,
            selected: true,
        }
    }

    /// In einem Datei- oder Ordnernamen gefunden?
    pub fn in_name(&self) -> bool {
        self.location == NAME_FILE || self.location.starts_with(NAME_DIR)
    }
}

const NAME_FILE: &str = "Dateiname";
const NAME_DIR: &str = "Ordnername";

/// Review eines Exports. Lebt nur im Arbeitsspeicher.
pub struct Review {
    /// Export-Ordner
    pub folder: PathBuf,
    files: Vec<PathBuf>,
    outputs: Vec<Option<PathBuf>>,
    pub items: Vec<Item>,
    /// bestätigte Ersetzungen je Original (Inhalt)
    confirmed: HashMap<PathBuf, Vec<(String, String)>>,
    /// bestätigte Ersetzungen in Datei- und Ordnernamen (für alle Dateien)
    confirmed_names: Vec<(String, String)>,
    /// Bestätigte Tippfehler und Benutzernamen für künftige Exporte bei der
    /// Person speichern
    pub remember: bool,
}

/// Ergebnis eines Durchgangs.
#[derive(Debug, Default)]
pub struct Applied {
    /// neu geschriebene Dateien
    pub rewritten: usize,
    /// Fehler je Datei (ohne Namen)
    pub errors: Vec<(PathBuf, String)>,
}

impl Review {
    /// Durchsucht die Originale eines Exports (Inhalt, Datei- und
    /// Ordnernamen) und übernimmt die Funde der Schlusskontrolle und Codes,
    /// die schon im Original standen.
    pub fn new(vault: &ProjectVault, files: &[PathBuf], export: &crate::runs::Export) -> Self {
        let mut r = Review {
            folder: export.folder.clone(),
            files: files.to_vec(),
            outputs: export.outputs.clone(),
            items: Vec::new(),
            confirmed: HashMap::new(),
            confirmed_names: Vec::new(),
            remember: true,
        };
        let mapping = crate::mapping::person_mapping(vault, true);
        let base = crate::formats::output_base(files);
        for (f, out) in files.iter().zip(&export.outputs) {
            let Some(out) = out else { continue };
            match crate::formats::scan_fuzzy(f, &mapping) {
                Ok(hits) => r.items.extend(hits.into_iter().map(|h| Item::from_hit(h, f, out))),
                Err(e) => r.items.push(Item {
                    source: Source::NichtDurchsucht,
                    input: Some(f.clone()),
                    output: out.clone(),
                    location: "ganze Datei".into(),
                    matched: String::new(),
                    identifier: String::new(),
                    replacement: None,
                    context: format!("Tippfehler-Suche nicht möglich: {}", crate::runs::error_text(&e)),
                    similarity: None,
                    decision: Decision::Open,
                    selected: false,
                }),
            }
            // Datei- und Ordnernamen (A9): `_`, `-` und `.` trennen Wörter
            let mut names: Vec<(String, String)> = Vec::new();
            if let Some(stem) = f.file_stem() {
                names.push((NAME_FILE.into(), stem.to_string_lossy().into_owned()));
            }
            if let Some(rel) = base.as_ref().and_then(|b| f.parent()?.strip_prefix(b).ok()) {
                for c in rel.components() {
                    names.push((NAME_DIR.into(), c.as_os_str().to_string_lossy().into_owned()));
                }
            }
            for (loc, name) in names {
                let spaced: String = name.chars().map(|c| if matches!(c, '_' | '-' | '.') { ' ' } else { c }).collect();
                for mut h in crate::fuzzy::find_fuzzy(&spaced, &mapping, crate::fuzzy::DEFAULT_THRESHOLD) {
                    // Benutzernamen mit Trennzeichen («n.muster») im Originalnamen suchen
                    if h.source == Source::Benutzername {
                        continue;
                    }
                    h.location = loc.clone();
                    h.context = name.clone();
                    let item = Item::from_hit(h, f, out);
                    if !r.items.iter().any(|i| i.in_name() && i.matched == item.matched && i.output == item.output) {
                        r.items.push(item);
                    }
                }
                for mut h in crate::fuzzy::find_fuzzy(&name, &mapping, crate::fuzzy::DEFAULT_THRESHOLD).into_iter().filter(|h| h.source == Source::Benutzername) {
                    h.location = loc.clone();
                    h.context = name.clone();
                    r.items.push(Item::from_hit(h, f, out));
                }
            }
        }
        for (f, n) in &export.preexisting {
            let out = files.iter().position(|x| x == f).and_then(|i| export.outputs[i].clone()).unwrap_or_else(|| r.folder.clone());
            r.items.push(Item {
                source: Source::CodeImOriginal,
                input: Some(f.clone()),
                output: out,
                location: "Inhalt".into(),
                matched: String::new(),
                identifier: String::new(),
                replacement: None,
                context: format!("{n} Stelle(n) sehen schon im Original wie ein Code dieses Projekts aus. Beim Zurückholen würden sie durch Namen ersetzt."),
                similarity: None,
                decision: Decision::Open,
                selected: false,
            });
        }
        r.set_findings(&export.findings);
        r
    }

    /// Review aus fertigen Einträgen (für Vorschaubilder und Tests der Oberfläche).
    pub fn from_items(folder: PathBuf, items: Vec<Item>) -> Self {
        Review { folder, files: Vec::new(), outputs: Vec::new(), items, confirmed: HashMap::new(), confirmed_names: Vec::new(), remember: true }
    }

    /// Noch nicht entschiedene Einträge.
    pub fn open(&self) -> usize {
        self.items.iter().filter(|i| i.decision == Decision::Open).count()
    }

    /// Nichts mehr offen: der Export darf freigegeben werden.
    pub fn is_done(&self) -> bool {
        self.open() == 0
    }

    /// Ausgewählte offene Einträge als unbedenklich markieren.
    pub fn mark_selected_harmless(&mut self) -> usize {
        let mut n = 0;
        for i in self.items.iter_mut().filter(|i| i.selected && i.decision == Decision::Open) {
            i.decision = Decision::Harmless;
            i.selected = false;
            n += 1;
        }
        n
    }

    /// Ausgewählte offene Einträge mit Vorschlag ersetzen. Die betroffenen
    /// Ausgaben werden aus dem Original neu geschrieben, mit allen bisher
    /// bestätigten Ersetzungen (A8); Treffer in Namen benennen um (A9).
    /// Danach läuft die Schlusskontrolle erneut.
    pub fn apply_selected(&mut self, vault: &ProjectVault) -> Applied {
        let mut touched: Vec<PathBuf> = Vec::new();
        let mut names_changed = false;
        for i in self.items.iter_mut().filter(|i| i.selected && i.decision == Decision::Open) {
            let (Some(repl), Some(input)) = (i.replacement.clone(), i.input.clone()) else { continue };
            let pair = (i.matched.clone(), repl);
            if i.in_name() {
                if !self.confirmed_names.contains(&pair) {
                    self.confirmed_names.push(pair);
                }
                names_changed = true;
            } else {
                let list = self.confirmed.entry(input.clone()).or_default();
                if !list.contains(&pair) {
                    list.push(pair);
                }
                if !touched.contains(&input) {
                    touched.push(input);
                }
            }
            i.decision = Decision::Replaced;
            i.selected = false;
        }
        let base = crate::mapping::anonymize_mapping(vault);
        let mut name_mapping = base.clone();
        name_mapping.extend(self.confirmed_names.iter().cloned());
        let new_paths = crate::formats::output_paths(&self.files, &self.folder, &name_mapping, "_anonym");
        let mut result = Applied::default();
        for (idx, f) in self.files.iter().enumerate() {
            let Some(old) = self.outputs[idx].clone() else { continue };
            let new = &new_paths[idx];
            let moved = names_changed && *new != old;
            if !moved && !touched.contains(f) {
                continue;
            }
            let mut mapping = name_mapping.clone();
            mapping.extend(self.confirmed.get(f).into_iter().flatten().cloned());
            if let Some(dir) = new.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            match crate::formats::process_file(f, new, &mapping) {
                Ok(_) => {
                    result.rewritten += 1;
                    if moved {
                        let _ = std::fs::remove_file(&old);
                        remove_empty_dirs(old.parent(), &self.folder);
                        for i in self.items.iter_mut().filter(|i| i.output == old) {
                            i.output = new.clone();
                        }
                        self.outputs[idx] = Some(new.clone());
                    }
                }
                Err(e) => result.errors.push((f.clone(), crate::runs::error_text(&e))),
            }
        }
        result
    }

    /// Ersetzte Tippfehler und Benutzernamen als (Person, Schreibweise,
    /// Namensteil). Nicht dabei: «unbedenklich», klein geschriebene Wörter,
    /// Vorschläge mit MN-Code (mehrdeutig) und Teile von Namen.
    pub fn learned(&self, vault: &ProjectVault) -> Vec<(uuid::Uuid, String, NamePart)> {
        use crate::project::PlaceholderKind as K;
        let mut out: Vec<(uuid::Uuid, String, NamePart)> = Vec::new();
        for i in self.items.iter().filter(|i| i.decision == Decision::Replaced) {
            let user = match i.source {
                Source::Tippfehler => false,
                Source::Benutzername => true,
                _ => continue,
            };
            let Some(code) = &i.replacement else { continue };
            let Some(p) = vault.placeholders.iter().find(|p| p.code.eq_ignore_ascii_case(code)) else { continue };
            let Some(person) = p.person_id else { continue };
            let part = match (&p.kind, user) {
                (K::Full, true) => NamePart::User,
                (K::Full, false) => NamePart::Full,
                (K::LastFirst, _) => NamePart::LastFirst,
                (K::First, _) => NamePart::First,
                (K::Last, _) => NamePart::Last,
                _ => continue,
            };
            let entry = (person, i.matched.trim().to_string(), part);
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
        out
    }

    /// Bestätigte Schreibweisen bei den Personen speichern: in der
    /// Klassenliste (gilt dann in allen Projekten) und im Projekt. Gibt die
    /// Zahl neu gespeicherter Schreibweisen zurück. Nichts, wenn `remember` aus ist.
    pub fn remember_variants(&self, store: &crate::store::VaultStore, project: uuid::Uuid) -> Result<usize, crate::store::StoreError> {
        if !self.remember {
            return Ok(0);
        }
        let mut vault = store.load_project(project)?;
        let learned = self.learned(&vault);
        if learned.is_empty() {
            return Ok(0);
        }
        let mut roster = store.load_roster()?;
        let (mut n, mut roster_changed) = (0, false);
        for (id, text, part) in &learned {
            for class in &mut roster.classes {
                if let Some(p) = class.persons.iter_mut().find(|p| p.id == *id) {
                    roster_changed |= p.add_variant(text, *part);
                }
            }
            if let Some(p) = vault.persons.iter_mut().find(|p| p.id == *id) {
                if p.add_variant(text, *part) {
                    n += 1;
                }
            }
        }
        if roster_changed {
            store.save_roster(&roster)?;
        }
        if n > 0 {
            store.save_project(&vault)?;
        }
        Ok(n)
    }

    /// Schlusskontrolle des Export-Ordners erneut ausführen.
    pub fn recheck(&mut self, vault: &ProjectVault) -> std::io::Result<()> {
        let findings = crate::runs::check_export(vault, &self.folder)?;
        self.set_findings(&findings);
        Ok(())
    }

    /// Ordner wurde freigegeben (umbenannt): Pfade nachführen.
    pub fn moved_to(&mut self, folder: &Path) {
        let old = std::mem::replace(&mut self.folder, folder.to_path_buf());
        let fix = |p: &mut PathBuf| {
            if let Ok(rel) = p.strip_prefix(&old) {
                *p = folder.join(rel);
            }
        };
        for i in &mut self.items {
            fix(&mut i.output);
        }
        for o in self.outputs.iter_mut().flatten() {
            fix(o);
        }
    }

    /// Unbedenklich markierter Eintrag, der diesen Fund erklärt (gleiche
    /// Datei, gleicher Name)?
    fn explains(&self, f: &Finding) -> bool {
        let file = self.folder.join(&f.file);
        let what = fold(&f.what);
        self.items.iter().any(|i| {
            i.decision == Decision::Harmless
                && i.source != Source::Kontrolle
                && i.output == file
                && (fold(&i.identifier) == what || fold(&i.matched).contains(&what))
        })
    }

    /// Funde der Schlusskontrolle übernehmen; frühere Entscheidungen zu
    /// gleichen Funden bleiben.
    fn set_findings(&mut self, findings: &[Finding]) {
        let old: Vec<Item> = self.items.iter().filter(|i| i.source == Source::Kontrolle).cloned().collect();
        self.items.retain(|i| i.source != Source::Kontrolle);
        for f in findings {
            if self.explains(f) {
                continue;
            }
            let output = self.folder.join(&f.file);
            let decision = old
                .iter()
                .find(|o| o.output == output && o.location == f.location && o.matched == f.what)
                .map_or(Decision::Open, |o| o.decision);
            self.items.push(Item {
                source: Source::Kontrolle,
                input: None,
                output,
                location: f.location.clone(),
                matched: f.what.clone(),
                identifier: f.what.clone(),
                replacement: None,
                context: f.level.as_str().to_string(),
                similarity: None,
                decision,
                selected: false,
            });
        }
    }

    /// Offene Funde der Schlusskontrolle.
    pub fn open_findings(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| i.source == Source::Kontrolle && i.decision == Decision::Open)
    }
}

/// Leere Ordner bis hinauf zu `root` (ausschliesslich) entfernen.
fn remove_empty_dirs(mut dir: Option<&Path>, root: &Path) {
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
}
