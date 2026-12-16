//! Anonymisierungs-Läufe (Runs) + Audit-Log.
//!
//! Ein Lauf exportiert ausgewählte Prüfungen anonymisiert in einen Ordner
//! (dieser Ordner ist für die KI bestimmt und enthält nur Pseudonyme).
//! Jeder Lauf wird im verschlüsselten Audit-Log (`runs.nema` im Tresor)
//! protokolliert — ausschließlich mit Pseudonymen, nie mit Klarnamen.
//!
//! De-Anonymisieren läuft als eigener Lauf in Gegenrichtung.

use crate::formats::{self, FormatError};
use crate::mapping;
use crate::store::{StoreError, VaultStore};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum RunError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Format(#[from] FormatError),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("Projekt nicht gefunden")]
    ProjectNotFound,
    #[error("kein unterstütztes Dokument in {0}")]
    NoDocuments(String),
    #[error(transparent)]
    Codes(#[from] crate::pseudonym::CodeError),
}

fn load(store: &VaultStore, id: Uuid) -> Result<crate::project::ProjectVault, RunError> {
    store.load_project(id).map_err(|e| match e {
        StoreError::NotFound(_) => RunError::ProjectNotFound,
        other => RunError::Store(other),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunDirection {
    Anonymize,
    Deanonymize,
}

impl RunDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunDirection::Anonymize => "anonymisiert",
            RunDirection::Deanonymize => "de-anonymisiert",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunEntry {
    /// Pfad der Quelle relativ zum Lauf-Ordner, nur mit Pseudonymen
    pub source: String,
    /// Pfad der Ausgabe relativ zum Lauf-Ordner, nur mit Pseudonymen
    pub output: String,
    pub replacements: usize,
    /// nur Pseudonyme (bzw. beim De-Anonymisieren: die ersetzten Klarnamen
    /// werden NICHT geloggt — hier stehen die Such-Treffer der Gegenrichtung)
    pub replaced_tokens: Vec<String>,
    /// PDF: Platzhalter der Treffer, die nach der Ersetzung noch im Text der
    /// Ausgabe standen. Nie der gefundene Text.
    pub residuals: Vec<String>,
    /// Hinweise ohne Namen (z.B. im ZIP übersprungene Dateien)
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Die Datei liess sich nicht verarbeiten (Fehlermeldung ohne Namen).
    /// Es gibt dann keine Ausgabe.
    #[serde(default)]
    pub error: Option<String>,
    /// Anzahl Funde und Verdachtsfälle der Schlusskontrolle in dieser Datei
    /// (nur die Zahl, nie der Text).
    #[serde(default)]
    pub audit_findings: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_name: String,
    pub label: String,
    pub direction: RunDirection,
    pub created_at: DateTime<Utc>,
    pub entries: Vec<RunEntry>,
    /// Hinweise zum ganzen Lauf, ohne Namen (z.B. Personen aus dem letzten
    /// Export, die in der Rückgabe fehlen; nur Codes)
    #[serde(default)]
    pub notes: Vec<String>,
}

/// Namensanfang der Export-Ordner (neutral, ohne Bezeichnung).
pub const EXPORT_FOLDER_PREFIX: &str = "Nema-Export";
/// Vorsilbe, solange ein Export noch geprüft werden muss. Erst wenn die
/// Schlusskontrolle nichts findet und kein Review offen ist (oder alle
/// Restpunkte bestätigt sind), wird sie entfernt.
pub const REVIEW_PREFIX: &str = "PRUEFEN_";

/// Ergebnis eines Exports.
pub struct Export {
    pub record: RunRecord,
    /// Export-Ordner, zunächst mit `REVIEW_PREFIX`
    pub folder: PathBuf,
    /// Tatsächliche Ausgabepfade je Eintrag (None: Datei fehlgeschlagen).
    /// Nur im Arbeitsspeicher; im Protokoll stehen geschwärzte Pfade.
    pub outputs: Vec<Option<PathBuf>>,
    /// Ergebnis der Schlusskontrolle (Klartext nur im Arbeitsspeicher)
    pub findings: Vec<crate::audit::Finding>,
    /// Originale, in denen schon vor dem Export Text wie ein Code dieses
    /// Projekts steht (Datei, Anzahl)
    pub preexisting: Vec<(PathBuf, usize)>,
}

/// Stellen in den Originalen, die schon wie ein Code dieses Projekts aussehen
/// (Datei → Anzahl). Beim Zurückholen würden sie ersetzt; darum vor dem
/// Export melden.
pub fn existing_codes(vault: &crate::project::ProjectVault, files: &[PathBuf]) -> Vec<(PathBuf, usize)> {
    let codes: Vec<String> = vault.placeholders.iter().flat_map(|p| [p.code.clone(), p.code.replace('-', "_")]).collect();
    if codes.is_empty() {
        return Vec::new();
    }
    let needles = crate::audit::Needles::new(codes);
    files
        .iter()
        .filter_map(|f| {
            let n = crate::audit::check_file(f, &needles).ok()?.into_iter().filter(|x| x.level == crate::audit::Level::Fund).count();
            (n > 0).then(|| (f.clone(), n))
        })
        .collect()
}

/// Schlusskontrolle eines Export-Ordners.
pub fn check_export(vault: &crate::project::ProjectVault, folder: &Path) -> std::io::Result<Vec<crate::audit::Finding>> {
    crate::audit::check_folder(folder, &crate::audit::Needles::from_vault(vault))
}

/// Prüft einen Export-Ordner erneut (z.B. nach übernommenen Tippfehlern) und
/// gibt ihn frei, wenn die Kontrolle nichts findet und kein Review offen ist.
/// Rückgabe: aktueller Ordner und Funde.
pub fn finalize_export(
    vault: &crate::project::ProjectVault,
    folder: &Path,
    review_open: bool,
) -> std::io::Result<(PathBuf, Vec<crate::audit::Finding>)> {
    let findings = check_export(vault, folder)?;
    if findings.is_empty() && !review_open {
        return Ok((release_export(folder)?, findings));
    }
    Ok((folder.to_path_buf(), findings))
}

/// Gibt einen geprüften Export frei: entfernt `REVIEW_PREFIX` aus dem
/// Ordnernamen. Rückgabe: neuer Pfad.
pub fn release_export(folder: &Path) -> std::io::Result<PathBuf> {
    let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some(rest) = name.strip_prefix(REVIEW_PREFIX) else { return Ok(folder.to_path_buf()) };
    let target = folder.with_file_name(rest);
    if target.exists() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "Ziel-Ordner existiert schon"));
    }
    std::fs::rename(folder, &target)?;
    Ok(target)
}

/// Dateisystem-sicherer Ordnername aus einem Label.
pub fn safe_folder_name(label: &str) -> String {
    let mut s: String = label
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    s.truncate(60);
    if s.is_empty() {
        s = "lauf".to_string();
    }
    s
}

/// Aus den ersetzten Bezeichnern die tatsächlich verwendeten Ziel-Tokens
/// (Pseudonyme) ableiten — ohne Klarnamen zu loggen.
/// Ersetzte Platzhalter fürs Protokoll: beim Export die Codes (Werte), beim
/// Rückweg die gefundenen Codes bzw. erfundenen Namen (Schlüssel), nie die
/// eingesetzten Klarnamen.
fn used_tokens(per_identifier: &std::collections::HashMap<String, usize>, mapping: &[(String, String)], direction: RunDirection) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (k, count) in per_identifier {
        if *count == 0 {
            continue;
        }
        if let Some((mk, v)) = mapping.iter().find(|(mk, _)| mk.to_lowercase() == k.to_lowercase()) {
            let v = if direction == RunDirection::Anonymize { v } else { mk };
            if !out.contains(v) {
                out.push(v.clone());
            }
        }
    }
    out.sort();
    out
}

/// Enthält die Datei (samt Name) einen Code dieses Projekts?
fn has_codes(path: &Path, table: &crate::codes::CodeTable) -> bool {
    let tokens = crate::audit::suspicious_codes(path).unwrap_or_default();
    tokens.iter().any(|t| {
        let n = crate::codes::normalize(t);
        table.contains(&n) || n.get(..6).is_some_and(|base| table.contains(base))
    })
}

/// Hinweise nach dem Rückweg einer Datei (ohne Namen, nur Codes).
fn return_warnings(vault: &crate::project::ProjectVault, input: &Path, output: &Path, old: bool, stats: &formats::FileStats, table: &crate::codes::CodeTable) -> Vec<String> {
    let mut out = Vec::new();
    if old {
        out.push("Keine Codes gefunden: alte Platzhalter (erfundene Namen) ersetzt, nur in genau dieser Schreibweise. Einzelne Wörter können falsch ersetzt sein, bitte durchsehen.".to_string());
    }
    // Was noch wie ein Code aussieht, wurde nicht zurückgeholt (D5)
    let left = crate::audit::suspicious_codes(output).unwrap_or_default();
    if !left.is_empty() {
        out.push(format!(
            "{} Stelle(n) sehen aus wie ein Code, gehören aber zu keinem Eintrag dieses Projekts oder konnten nicht eingesetzt werden; sie stehen noch da: {}. Bitte von Hand prüfen.",
            left.len(),
            left.join(", ")
        ));
    }
    // Zuordnung: Code im Dateinamen gegen den einzigen Personen-Code im Inhalt
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let in_name: Vec<String> = table.find_all(&stem).into_iter().map(|h| h.code).collect();
    let name_persons = persons_of(vault, &in_name);
    let content_persons = persons_of(vault, stats.per_identifier.keys());
    if let ([(n, name_code)], [(c, content_code)]) = (name_persons.as_slice(), content_persons.as_slice()) {
        if n != c {
            out.push(format!(
                "Der Code im Dateinamen ({name_code}) passt nicht zum einzigen Personen-Code im Inhalt ({content_code}). Bitte prüfen, ob die KI die Codes verwechselt hat."
            ));
        }
    }
    out
}

/// Fehlermeldung fürs Protokoll. Die Meldungen der Formate nennen keine
/// Dateiinhalte; Pfade kommen nur bei fehlender PDFium-Bibliothek vor.
pub(crate) fn error_text(e: &FormatError) -> String {
    match e {
        FormatError::Zip(_) => "Datei ist beschädigt oder kein gültiges Archiv".to_string(),
        FormatError::Pdf(crate::pdf::PdfError::LibraryNotFound(_)) => "PDFium-Bibliothek nicht gefunden".to_string(),
        FormatError::Pdf(_) => "PDF liess sich nicht lesen oder schreiben".to_string(),
        other => other.to_string(),
    }
}

/// Exportiert Dateien anonymisiert in einen neuen Lauf-Ordner
/// (`PRUEFEN_Nema-Export_…`), prüft ihn mit der Schlusskontrolle und loggt den Lauf.
pub fn export_anonymized(
    store: &VaultStore,
    project_id: Uuid,
    label: &str,
    files: &[PathBuf],
    out_root: &Path,
) -> Result<Export, RunError> {
    let mut vault = load(store, project_id)?;
    // Zuerst speichern, dann exportieren: Keine Datei mit Codes schreiben, die
    // nicht schon im Tresor stehen. Schlägt das Speichern fehl, bricht der
    // Export ab.
    if vault.sync_codes()? {
        store.save_project(&vault)?;
    }
    let preexisting = existing_codes(&vault, files);
    let mapping = mapping::anonymize_mapping(&vault);
    debug_assert!(mapping.iter().all(|(_, code)| vault.placeholders.iter().any(|p| &p.code == code)));
    let (mut record, folder, outputs) = run_files(&RunParams {
        vault: &vault,
        label,
        files,
        out_root,
        in_root: None,
        mapping: &mapping,
        legacy: &[],
        direction: RunDirection::Anonymize,
        suffix: "_anonym",
    })?;
    let findings = check_export(&vault, &folder)?;
    for (entry, f) in record.entries.iter_mut().zip(files) {
        if let Some((_, n)) = preexisting.iter().find(|(p, _)| p == f) {
            entry.warnings.push(format!(
                "Enthält schon vor dem Export {n} Stelle(n), die wie ein Code dieses Projekts aussehen. Beim Zurückholen würden sie durch Namen ersetzt."
            ));
        }
    }
    for (entry, out) in record.entries.iter_mut().zip(&outputs) {
        if let Some(rel) = out.as_ref().and_then(|o| o.strip_prefix(&folder).ok()) {
            entry.audit_findings = findings.iter().filter(|f| f.file.starts_with(rel) || rel.starts_with(&f.file)).count();
        }
    }
    store.log_run(&record)?;
    Ok(Export { record, folder, outputs, findings, preexisting })
}

/// Personen (Grundcode `LE-…`) zu den Codes in `codes`.
fn persons_of<'a>(vault: &crate::project::ProjectVault, codes: impl IntoIterator<Item = &'a String>) -> Vec<(Uuid, String)> {
    let mut out: Vec<(Uuid, String)> = Vec::new();
    for c in codes {
        let n = crate::codes::normalize(c);
        let Some(p) = vault.placeholders.iter().find(|p| crate::codes::normalize(&p.code) == n) else { continue };
        let Some(id) = p.person_id else { continue };
        let Some(base) = vault.code_for(id) else { continue };
        if !out.iter().any(|(i, _)| *i == id) {
            out.push((id, base.to_string()));
        }
    }
    out
}

/// Für die Anzeige (nur im Arbeitsspeicher, nie im Protokoll): Grundcodes
/// von Personen in einem Hinweis mit Namen ergänzen, «LE-K7M» →
/// «LE-K7M (Nina Muster)».
pub fn with_names(vault: &crate::project::ProjectVault, text: &str) -> String {
    let mut out = text.to_string();
    for p in &vault.persons {
        if let Some(code) = vault.code_for(p.id) {
            let re = regex::Regex::new(&format!(r"{}\b(?:[-_](?:VN|NN))?", regex::escape(code))).expect("gültig");
            out = re.replace_all(&out, |c: &regex::Captures| format!("{} ({})", &c[0], p.full_name())).into_owned();
        }
    }
    out
}

/// Rückweg: Personen aus dem letzten Export, die in der Rückgabe fehlen,
/// melden; dann protokollieren.
fn finish_return(store: &VaultStore, vault: &crate::project::ProjectVault, (mut record, folder, _): (RunRecord, PathBuf, Vec<Option<PathBuf>>)) -> Result<(RunRecord, PathBuf), RunError> {
    let runs = store.list_runs().unwrap_or_default();
    if let Some(last) = runs.iter().rev().find(|r| r.project_id == vault.id && r.direction == RunDirection::Anonymize) {
        let exported = persons_of(vault, last.entries.iter().flat_map(|e| &e.replaced_tokens));
        let returned = persons_of(vault, record.entries.iter().flat_map(|e| &e.replaced_tokens));
        let mut missing: Vec<String> = exported.into_iter().filter(|(id, _)| !returned.iter().any(|(r, _)| r == id)).map(|(_, c)| c).collect();
        missing.sort();
        if !missing.is_empty() {
            record.notes.push(format!(
                "{} Person(en) aus dem letzten Export kommen in der Rückgabe nicht vor: {}. Fehlt eine Datei, oder hat die KI Codes verwechselt?",
                missing.len(),
                missing.join(", ")
            ));
        }
    }
    store.log_run(&record)?;
    Ok((record, folder))
}

/// De-anonymisiert alle unterstützten Dateien in einem Lauf-Ordner samt
/// Unterordnern zurück in `out_dir` (eigener Unterordner pro Lauf, gleiche
/// Ordnerstruktur) und loggt den Lauf. Rückgabe: (RunRecord, Ordnerpfad).
pub fn deanonymize_folder(
    store: &VaultStore,
    project_id: Uuid,
    label: &str,
    folder: &Path,
    out_dir: &Path,
) -> Result<(RunRecord, PathBuf), RunError> {
    let vault = load(store, project_id)?;
    let mapping = mapping::deanonymize_mapping(&vault);
    let legacy = mapping::legacy_mapping(&vault);
    let files = collect_supported(folder)?;
    if files.is_empty() {
        return Err(RunError::NoDocuments(folder.display().to_string()));
    }
    let r = run_files(&RunParams {
        vault: &vault,
        label,
        files: &files,
        out_root: out_dir,
        in_root: Some(folder),
        mapping: &mapping,
        legacy: &legacy,
        direction: RunDirection::Deanonymize,
        suffix: "_deanonym",
    })?;
    finish_return(store, &vault, r)
}

/// De-anonymisiert einzelne Dateien (z.B. per Drag & Drop) in einen neuen
/// Unterordner von `out_dir` und loggt den Lauf.
pub fn deanonymize_files(
    store: &VaultStore,
    project_id: Uuid,
    label: &str,
    files: &[PathBuf],
    out_dir: &Path,
) -> Result<(RunRecord, PathBuf), RunError> {
    let vault = load(store, project_id)?;
    let mapping = mapping::deanonymize_mapping(&vault);
    let legacy = mapping::legacy_mapping(&vault);
    // Für die Pfade im Protokoll: gemeinsamer Elternordner der Dateien.
    let common = common_parent(files);
    let r = run_files(&RunParams {
        vault: &vault,
        label,
        files,
        out_root: out_dir,
        in_root: common.as_deref(),
        mapping: &mapping,
        legacy: &legacy,
        direction: RunDirection::Deanonymize,
        suffix: "_deanonym",
    })?;
    finish_return(store, &vault, r)
}

/// Längster gemeinsamer Elternordner aller Dateien.
fn common_parent(files: &[PathBuf]) -> Option<PathBuf> {
    let mut iter = files.iter().filter_map(|f| f.parent());
    let mut common = iter.next()?.to_path_buf();
    for p in iter {
        while !p.starts_with(&common) {
            if !common.pop() {
                return None;
            }
        }
    }
    Some(common)
}

/// Alle unterstützten Dateien in `dir` samt Unterordnern, sortiert; versteckte
/// Einträge und Office-Sperrdateien (`~$…`) ausgenommen.
fn collect_supported(dir: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d)?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.starts_with("~$") {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() && formats::is_supported(&e.path()) {
                out.push(e.path());
            }
        }
    }
    out.sort();
    Ok(out)
}

/// «a/b_anonym.docx» → «a/b.docx»
fn without_suffix(path: &str, suffix: &str) -> String {
    match path.rfind(suffix) {
        Some(i) if !suffix.is_empty() => format!("{}{}", &path[..i], &path[i + suffix.len()..]),
        _ => path.to_string(),
    }
}

/// «a/b.docx» → «a/b_deanonym.docx»
fn with_suffix(path: &str, suffix: &str) -> String {
    let name_start = path.rfind('/').map_or(0, |i| i + 1);
    match path[name_start..].rfind('.') {
        Some(dot) if dot > 0 => {
            let dot = name_start + dot;
            format!("{}{suffix}{}", &path[..dot], &path[dot..])
        }
        _ => format!("{path}{suffix}"),
    }
}

/// Pfad relativ zu `base` mit `/` als Trenner (fürs Protokoll).
fn rel_string(path: &Path, base: &Path) -> String {
    path.strip_prefix(base).unwrap_or(path).to_string_lossy().replace('\\', "/")
}

struct RunParams<'a> {
    vault: &'a crate::project::ProjectVault,
    label: &'a str,
    files: &'a [PathBuf],
    out_root: &'a Path,
    /// Eingangsordner (De-Anonymisieren), für relative Pfade im Protokoll
    in_root: Option<&'a Path>,
    mapping: &'a [(String, String)],
    /// Rückweg: Mapping für alte Exporte ohne Codes (siehe `mapping::legacy_mapping`)
    legacy: &'a [(String, String)],
    direction: RunDirection,
    suffix: &'a str,
}

/// Verarbeitet die Dateien eines Laufs. Protokolliert noch nicht.
fn run_files(p: &RunParams<'_>) -> Result<(RunRecord, PathBuf, Vec<Option<PathBuf>>), RunError> {
    let RunParams { vault, label, files, out_root, in_root, mapping, legacy, direction, suffix } = *p;
    let stamp = Utc::now().format("%Y%m%d-%H%M%S");
    // Der Export-Ordner geht an die KI: neutraler Name, die Bezeichnung steht nur im Protokoll.
    // Zurück (lokal, mit Klarnamen) darf der Ordner die Bezeichnung tragen.
    let folder_name = match direction {
        RunDirection::Anonymize => format!("{REVIEW_PREFIX}{EXPORT_FOLDER_PREFIX}_{stamp}"),
        RunDirection::Deanonymize => format!("{}_{}", safe_folder_name(label), stamp),
    };
    let folder = out_root.join(folder_name);
    std::fs::create_dir_all(&folder)?;

    // Rückweg: Dateien ohne Codes dieses Projekts sind alte Exporte mit
    // erfundenen Namen. Enthält eine Datei Codes, gelten nur die Codes.
    let table = crate::codes::CodeTable::new(mapping);
    let old: Vec<bool> = files
        .iter()
        .map(|f| direction == RunDirection::Deanonymize && !legacy.is_empty() && !has_codes(f, &table))
        .collect();
    let outputs: Vec<PathBuf> = {
        let new = formats::output_paths(files, &folder, mapping, suffix);
        if old.contains(&true) {
            let by_legacy = formats::output_paths(files, &folder, legacy, suffix);
            new.into_iter().zip(by_legacy).zip(&old).map(|((n, l), o)| if *o { l } else { n }).collect()
        } else {
            new
        }
    };
    let opts = match direction {
        RunDirection::Anonymize => formats::Options::ANONYMIZE,
        RunDirection::Deanonymize => formats::Options::DEANONYMIZE,
    };
    let needles = crate::audit::Needles::from_vault(vault);
    let mut entries = Vec::new();
    let mut written = Vec::new();
    for ((f, out), old) in files.iter().zip(&outputs).zip(old) {
        if let Some(dir) = out.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mapping = if old { legacy } else { mapping };
        // Eine defekte Datei bricht den Lauf nicht ab: unfertige Ausgabe weg, melden
        let (mut stats, error) = match formats::process_file_with(f, out, mapping, opts) {
            Ok(s) => (s, None),
            Err(e) => {
                let _ = std::fs::remove_file(out);
                (formats::FileStats::default(), Some(error_text(&e)))
            }
        };
        if direction == RunDirection::Deanonymize && error.is_none() {
            stats.warnings.extend(return_warnings(vault, f, out, old, &stats, &table));
        }
        let tokens = used_tokens(&stats.per_identifier, mapping, direction);
        let out_rel = rel_string(out, &folder);
        // Im Protokoll stehen nur pseudonyme Pfade, nie die mit Klarnamen.
        let (logged_source, logged_output) = match direction {
            RunDirection::Anonymize => (without_suffix(&out_rel, suffix), out_rel),
            RunDirection::Deanonymize => {
                let src = rel_string(f, in_root.unwrap_or(Path::new("")));
                let with_suffix = with_suffix(&src, suffix);
                (src, with_suffix)
            }
        };
        written.push(error.is_none().then(|| out.clone()));
        // Kein Klartext im Protokoll, auch wenn ein Name im Pfad stehen blieb
        entries.push(RunEntry {
            source: crate::audit::redact_path(&logged_source, &needles),
            output: crate::audit::redact_path(&logged_output, &needles),
            replacements: stats.replacements,
            replaced_tokens: tokens,
            residuals: stats.residual_matches,
            warnings: stats.warnings,
            error,
            audit_findings: 0,
        });
    }

    let record = RunRecord {
        id: Uuid::new_v4(),
        project_id: vault.id,
        project_name: crate::audit::redact_text(&vault.name, &needles),
        label: crate::audit::redact_text(label, &needles),
        direction,
        created_at: Utc::now(),
        entries,
        notes: Vec::new(),
    };
    Ok((record, folder, written))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::person::Person;
    use crate::store::VaultStore;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("nema-runs-test-{}-{name}", Uuid::new_v4()))
    }

    fn make_docx(path: &Path, text: &str) {
        let doc = format!(
            r#"<?xml version="1.0"?>
<w:document xmlns:w="x"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"#
        );
        let f = std::fs::File::create(path).unwrap();
        let mut w = ZipWriter::new(f);
        let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        w.start_file("word/document.xml", opt).unwrap();
        w.write_all(doc.as_bytes()).unwrap();
        w.finish().unwrap();
    }

    fn read_docx_text(path: &Path) -> String {
        let f = std::fs::File::open(path).unwrap();
        let mut a = zip::ZipArchive::new(f).unwrap();
        let mut e = a.by_name("word/document.xml").unwrap();
        let mut s = String::new();
        std::io::Read::read_to_string(&mut e, &mut s).unwrap();
        s
    }

    /// Tresor mit einer Person; Rückgabe enthält ihren Grundcode.
    fn setup() -> (PathBuf, VaultStore, Uuid, String) {
        let dir = tmp("vault");
        let store = VaultStore::init(&dir, false, Some("passwort-123")).unwrap();
        let mut vault = store.create_project("Mathe 10a").unwrap();
        vault.persons.push(Person::new("Anna", "Müller"));
        vault.sync_codes().unwrap();
        let pseudo = vault.code_for(vault.persons[0].id).unwrap().to_string();
        store.save_project(&vault).unwrap();
        let id = vault.id;
        (dir, store, id, pseudo)
    }

    #[test]
    fn export_then_deanonymize_roundtrip_and_log() {
        let (dir, store, pid, pseudo) = setup();
        let work = tmp("work");
        std::fs::create_dir_all(&work).unwrap();
        let f1 = work.join("pruefung1.docx");
        make_docx(&f1, "Prüfung von Anna Müller");

        let out_root = tmp("export");
        std::fs::create_dir_all(&out_root).unwrap();
        let Export { record, folder, findings, .. } = export_anonymized(&store, pid, "Klassenarbeit 1", std::slice::from_ref(&f1), &out_root).unwrap();
        assert!(findings.is_empty(), "{findings:?}");
        assert_eq!(record.direction, RunDirection::Anonymize);
        assert_eq!(record.entries.len(), 1);
        assert_eq!(record.entries[0].replacements, 1);
        // nur Pseudonym im Log, kein Klarname
        assert!(record.entries[0].replaced_tokens.iter().all(|t| !t.contains("Müller")));
        let anon_file = folder.join("pruefung1_anonym.docx");
        let txt = read_docx_text(&anon_file);
        assert!(!txt.contains("Müller"), "exportierter Text: {txt}");
        assert!(txt.contains(&pseudo), "exportierter Text: {txt}, erwartet Pseudonym: {pseudo}");

        // Audit-Log: verschlüsselt, ohne Klarnamen
        let raw = std::fs::read(dir.join("runs.nema")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Müller"));
        let runs = store.list_runs().unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].label, "Klassenarbeit 1");

        // De-Anonymisieren des Lauf-Ordners
        let back_dir = tmp("back");
        std::fs::create_dir_all(&back_dir).unwrap();
        let (rec2, back_folder) = deanonymize_folder(&store, pid, "Klassenarbeit 1 zurück", &folder, &back_dir).unwrap();
        assert_eq!(rec2.direction, RunDirection::Deanonymize);
        let back_file = back_folder.join("pruefung1_anonym_deanonym.docx");
        let txt2 = read_docx_text(&back_file);
        assert!(txt2.contains("Anna Müller"), "zurück: {txt2}");

        let runs = store.list_runs().unwrap();
        assert_eq!(runs.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&work);
        let _ = std::fs::remove_dir_all(&out_root);
        let _ = std::fs::remove_dir_all(&back_dir);
    }

    #[test]
    fn export_hides_names_in_file_and_folder_names() {
        let (dir, store, pid, _) = setup();
        let vault = store.load_project(pid).unwrap();
        let a = vault.code_for(vault.persons[0].id).unwrap().to_string();
        let work = tmp("work");
        std::fs::create_dir_all(&work).unwrap();
        let f1 = work.join("Müller_Anna.docx");
        make_docx(&f1, "Prüfung von Anna Müller");
        let out_root = tmp("export");
        std::fs::create_dir_all(&out_root).unwrap();

        let Export { record, folder, findings, .. } = export_anonymized(&store, pid, "INF 24a Müller", std::slice::from_ref(&f1), &out_root).unwrap();
        // zuerst zur Prüfung markiert, erst nach sauberer Kontrolle freigegeben
        assert!(folder.file_name().unwrap().to_string_lossy().starts_with(&format!("{REVIEW_PREFIX}{EXPORT_FOLDER_PREFIX}")));
        assert!(findings.is_empty(), "{findings:?}");
        let folder = release_export(&folder).unwrap();
        let folder_name = folder.file_name().unwrap().to_string_lossy().to_string();
        assert!(folder_name.starts_with(EXPORT_FOLDER_PREFIX), "{folder_name}");
        // Bezeichnung mit Namen kommt nicht ins Protokoll
        assert!(!record.label.contains("Müller"), "{}", record.label);
        assert!(!folder_name.contains("INF") && !folder_name.contains("Müller"), "{folder_name}");
        let names: Vec<String> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        // Vor- und Nachname im Dateinamen: nur der Grundcode
        assert_eq!(names, vec![format!("{a}_anonym.docx")]);
        assert!(!record.entries[0].source.contains("Müller") && !record.entries[0].output.contains("Müller"));

        // zurück: Dateiname und Inhalt tragen wieder den echten Namen, das Protokoll nicht
        let back_dir = tmp("back");
        std::fs::create_dir_all(&back_dir).unwrap();
        let (rec2, back_folder) = deanonymize_folder(&store, pid, "zurück", &folder, &back_dir).unwrap();
        // der Grundcode steht für «Vorname Nachname»
        let back_file = back_folder.join("Anna Müller_anonym_deanonym.docx");
        assert!(back_file.exists(), "{:?}", std::fs::read_dir(&back_folder).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
        assert!(read_docx_text(&back_file).contains("Anna Müller"));
        assert!(!rec2.entries[0].source.contains("Müller") && !rec2.entries[0].output.contains("Müller"));
        let raw = std::fs::read(dir.join("runs.nema")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Müller"));

        for d in [&dir, &work, &out_root, &back_dir] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn subfolders_text_formats_and_roundtrip() {
        let (dir, store, pid, pseudo) = setup();
        let work = tmp("work");
        // Moodle-Download: zwei «Abgabe»-Dateien in Ordnern mit Namen
        for sub in ["Anna Müller_1_assignsubmission_file_", "Gast_2_assignsubmission_file_"] {
            std::fs::create_dir_all(work.join(sub)).unwrap();
        }
        let f1 = work.join("Anna Müller_1_assignsubmission_file_/Abgabe.md");
        let f2 = work.join("Gast_2_assignsubmission_file_/Abgabe.md");
        let f3 = work.join("Gast_2_assignsubmission_file_/bewertung.csv");
        std::fs::write(&f1, "# Abgabe von Anna M&uuml;ller\n").unwrap();
        std::fs::write(&f2, "# Abgabe\n").unwrap();
        std::fs::write(&f3, "Name;Note\nMüller, Anna;5.5\n").unwrap();
        let out_root = tmp("export");
        let files = vec![f1, f2, f3];
        let Export { record: rec, folder, .. } = export_anonymized(&store, pid, "Moodle", &files, &out_root).unwrap();
        assert_eq!(rec.entries.len(), 3);
        let vault = store.load_project(pid).unwrap();
        let a = vault.code_for(vault.persons[0].id).unwrap().to_string();
        let anon_dir = folder.join(format!("{}_1_assignsubmission_file_", pseudo));
        let md = std::fs::read_to_string(anon_dir.join("Abgabe_anonym.md")).unwrap();
        assert_eq!(md, format!("# Abgabe von {pseudo}\n"));
        assert!(folder.join("Gast_2_assignsubmission_file_/Abgabe_anonym.md").exists(), "zweite Abgabe überschreibt die erste nicht");
        let csv = std::fs::read_to_string(folder.join("Gast_2_assignsubmission_file_/bewertung_anonym.csv")).unwrap();
        assert!(csv.contains(&format!("{a}-NNVN")) && !csv.contains("Müller"), "{csv}");
        // Protokoll: relative Pfade, nur Pseudonyme; Tokens erkannt (Gross-/Kleinschreibung egal)
        assert_eq!(rec.entries[0].output, format!("{pseudo}_1_assignsubmission_file_/Abgabe_anonym.md"));
        assert_eq!(rec.entries[0].source, format!("{pseudo}_1_assignsubmission_file_/Abgabe.md"));
        assert_eq!(rec.entries[0].replaced_tokens, vec![pseudo.clone()]);
        assert!(rec.entries.iter().all(|e| !e.source.contains("Müller") && !e.output.contains("Müller")));

        // Rückweg: auch Unterordner, Struktur bleibt
        let back_dir = tmp("back");
        let (rec2, back) = deanonymize_folder(&store, pid, "zurück", &folder, &back_dir).unwrap();
        assert_eq!(rec2.entries.len(), 3);
        let md_back = std::fs::read_to_string(back.join("Anna Müller_1_assignsubmission_file_/Abgabe_anonym_deanonym.md")).unwrap();
        assert_eq!(md_back, "# Abgabe von Anna Müller\n");
        assert!(rec2.entries.iter().all(|e| !e.source.contains("Müller") && !e.output.contains("Müller")), "{:?}", rec2.entries);
        assert!(rec2.entries.iter().any(|e| e.output == format!("{pseudo}_1_assignsubmission_file_/Abgabe_anonym_deanonym.md")));
        for d in [&dir, &work, &out_root, &back_dir] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn deanonymize_single_files() {
        let (dir, store, pid, pseudo) = setup();
        let work = tmp("work");
        std::fs::create_dir_all(work.join("a")).unwrap();
        let f1 = work.join("a/bewertet.docx");
        make_docx(&f1, &format!("Bewertung für {pseudo}"));
        let out = tmp("back");
        let (rec, folder) = deanonymize_files(&store, pid, "zurück", std::slice::from_ref(&f1), &out).unwrap();
        assert_eq!(rec.direction, RunDirection::Deanonymize);
        assert_eq!(rec.entries[0].source, "bewertet.docx");
        assert!(read_docx_text(&folder.join("bewertet_deanonym.docx")).contains("Anna Müller"));
        assert_eq!(common_parent(&[work.join("a/x"), work.join("b/y")]), Some(work.clone()));
        for d in [&dir, &work, &out] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn suffix_helpers() {
        assert_eq!(without_suffix("a_anonym/b_anonym.docx", "_anonym"), "a_anonym/b.docx");
        assert_eq!(with_suffix("a.b/c.docx", "_x"), "a.b/c_x.docx");
        assert_eq!(with_suffix("a.b/c", "_x"), "a.b/c_x");
    }

    #[test]
    fn safe_folder_name_sanitizes() {
        assert_eq!(safe_folder_name("Klasse 10a / Prüfung 1"), "Klasse_10a___Prüfung_1");
        assert_eq!(safe_folder_name(""), "lauf");
    }
}
