//! Projektansicht: ein Projekt = ein Ordner, darin drei Schritte.
//!
//! 1. Wer schreibt? (Klassen und Personen mit Codes)
//! 2. Für die KI anonymisieren (Prüfungen aus dem Projektordner → `Nema/Für die KI/…`)
//! 3. Namen zurückholen (bewertete Dateien → `Nema/Mit Namen/…`)

use super::*;

/// Datei in der Liste von Schritt 2 oder 3, mit Auswahl.
#[derive(Clone)]
pub(super) struct DocItem {
    pub path: PathBuf,
    pub selected: bool,
}

/// Ergebnis eines Laufs, direkt unter dem Schritt angezeigt.
/// Anfang der Ergebniszeilen der Schlusskontrolle.
const AUDIT_HEAD: &str = "Schlusskontrolle";

pub(super) struct Outcome {
    pub folder: PathBuf,
    pub items: Vec<ResultItem>,
}

/// Schritt, in den gezogene oder eingefügte Dateien gehen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum DropTarget {
    Export,
    Return,
}

impl App {
    /// Liest die Dateilisten von Schritt 2 und 3 neu aus dem Projektordner.
    /// Bereits abgewählte Dateien bleiben abgewählt, von aussen hinzugefügte bleiben.
    pub(super) fn rescan(&mut self) {
        let Some(vault) = self.vault.as_ref() else {
            self.docs.clear();
            self.back_docs.clear();
            return;
        };
        let Some(dirs) = vault.output_dirs() else {
            self.docs.clear();
            self.back_docs.clear();
            return;
        };
        let folder = vault.folder.clone().unwrap_or_default();
        let (found, _) = collect_documents(&folder, std::slice::from_ref(&dirs.root));
        merge_scan(&mut self.docs, found, &folder);
        let (back, _) = if dirs.from_ai.is_dir() { collect_documents(&dirs.from_ai, &[]) } else { Default::default() };
        merge_scan(&mut self.back_docs, back, &dirs.from_ai);
    }

    pub(super) fn ui_project(&mut self, ui: &mut Ui, p: &Palette, mode: Mode) {
        let Some(vault) = self.vault.clone() else {
            widgets::empty_state(ui, p, Icon::Folder, "Noch kein Projekt — links «Neues Projekt…» klicken und den Ordner mit den Prüfungen wählen.");
            return;
        };

        // Kopf: Name, Projektordner, Löschen
        let mut change_folder = false;
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
            if Button::danger("Projekt löschen").small().show(ui, p).clicked() {
                self.confirm = Confirm::DeleteProject;
                self.dialog_focus = true;
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                widgets::h2(ui, p, &vault.name);
            });
        });
        if let Some(folder) = &vault.folder {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let path_w = (ui.available_width() - 210.0).max(80.0);
                ui.allocate_ui_with_layout(vec2(path_w, 28.0), Layout::left_to_right(Align::Center), |ui| {
                    widgets::path_line(ui, p, Icon::Folder, &widgets::display_path(folder));
                });
                if Button::secondary("Öffnen").small().show(ui, p).clicked() {
                    self.open_folder(folder);
                }
                change_folder = Button::secondary("Ändern…").small().show(ui, p).clicked();
            });
        }
        ui.add_space(8.0);

        self.ui_step_people(ui, p, mode);
        ui.add_space(12.0);

        let Some(dirs) = vault.output_dirs() else {
            theme::card(p, mode).show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::h3(ui, p, "Projektordner fehlt");
                widgets::muted(
                    ui,
                    p,
                    "Wähle den Ordner, in dem die Prüfungen liegen. Nema liest sie dort ein und legt die Ergebnisse im Unterordner «Nema» ab — Zielordner wählst du danach keine mehr.",
                );
                ui.add_space(4.0);
                change_folder |= Button::primary("Projektordner festlegen…").icon(Icon::Folder).show(ui, p).clicked();
            });
            if change_folder {
                if let Some(picked) = rfd::FileDialog::new().pick_folder() {
                    self.set_project_folder(Some(picked));
                }
            }
            return;
        };

        self.ui_step_export(ui, p, mode, &vault, &dirs);
        ui.add_space(12.0);
        let return_rect = self.ui_step_return(ui, p, mode, &vault, &dirs);

        if change_folder {
            if let Some(picked) = dialog_at(vault.folder.as_deref()).pick_folder() {
                self.set_project_folder(Some(picked));
            }
        }

        // Per Drag & Drop oder Strg+V: in den Schritt unter dem Mauszeiger.
        let incoming = incoming_paths(ui.ctx());
        if !incoming.is_empty() {
            let pointer = ui.ctx().input(|i| i.pointer.latest_pos());
            let target = drop_target(return_rect, pointer);
            self.accept_paths(target, incoming);
        }
        if let Some(target) = self.paste_into.take() {
            match (self.clipboard_files)() {
                Ok(paths) if !paths.is_empty() => self.accept_paths(target, paths),
                Ok(_) => self.set_status(Status::Warning, "In der Zwischenablage liegen keine Dateien — im Dateimanager markieren und Strg+C drücken."),
                Err(e) => self.set_status(Status::Error, format!("Zwischenablage nicht lesbar: {e}")),
            }
        }
    }

    // ------------------------------------------------------------ Schritt 1

    fn ui_step_people(&mut self, ui: &mut Ui, p: &Palette, mode: Mode) {
        let Some(mut vault) = self.vault.clone() else { return };
        let Some(store) = self.store.clone() else { return };
        let mut dirty = false;
        let n = vault.persons.len();
        let sub = match n {
            0 => "Klassen anklicken, deren Lernende vorkommen".to_string(),
            1 => "1 Person mit Code".to_string(),
            n => format!("{n} Personen mit Codes"),
        };
        let mut goto_classes = false;
        let mut toggle = false;
        widgets::step_card(ui, p, mode, 1, n > 0, "Wer kommt in den Prüfungen vor?", &sub, |ui| {
            if self.roster.classes.is_empty() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.label(RichText::new("Noch keine Klassen erfasst.").font(widgets::body(14.0)).color(p.muted));
                    goto_classes = Button::primary("Klasse anlegen…").small().show(ui, p).clicked();
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    for c in &self.roster.classes {
                        let linked = vault.class_ids.contains(&c.id);
                        let label = format!("{} · {}", c.name, c.persons.len());
                        if widgets::chip(ui, p, linked, true, &label).clicked() {
                            if linked {
                                vault.unlink_class(c.id, &self.roster);
                            } else {
                                vault.link_class(c.id, &self.roster);
                            }
                            dirty = true;
                        }
                    }
                    goto_classes = widgets::text_link(ui, p, "Klassen verwalten").clicked();
                });
            }
            ui.add_space(4.0);
            let label = if self.show_persons { "Personen & Codes ausblenden" } else { "Personen & Codes anzeigen, Einzelperson hinzufügen" };
            toggle = widgets::text_link(ui, p, label).clicked();
            if self.show_persons {
                ui.add_space(4.0);
                dirty |= self.ui_person_table(ui, p, mode, &mut vault, &store);
            }
        });
        if toggle {
            self.show_persons = !self.show_persons;
        }
        if goto_classes {
            self.view = View::Classes;
        }
        // Nur speichern, wenn sich etwas geändert hat (nicht in jedem Frame).
        let codes_changed = match vault.sync_codes() {
            Ok(changed) => changed,
            Err(e) => {
                self.set_status(Status::Error, e.to_string());
                false
            }
        };
        if codes_changed || dirty {
            match store.save_project(&vault) {
                Ok(()) => self.vault = Some(vault),
                Err(e) => self.set_status(Status::Error, format!("Speichern fehlgeschlagen: {e}")),
            }
        }
    }

    /// Personen des Projekts mit Codes, Einzelperson hinzufügen, Einzelpersonen als Klasse speichern.
    /// Rückgabe: Projekt geändert.
    fn ui_person_table(&mut self, ui: &mut Ui, p: &Palette, mode: Mode, vault: &mut ProjectVault, store: &VaultStore) -> bool {
        let mut dirty = false;
        if !vault.persons.is_empty() {
            let cols = [
                Col::flex("Nachname", 1.1),
                Col::flex("Vorname", 1.0),
                Col::flex("E-Mail", 1.2),
                Col::flex("Klasse", 0.8),
                Col::flex("Code", 0.8),
                Col::flex("Schreibweisen", 1.5),
                Col::fixed("Aktion", 88.0).right(),
            ];
            let mut to_delete = None;
            let mut drop_variant = None;
            widgets::table(ui, p, &cols, vault.persons.len(), |ui, r, c| {
                let person = &vault.persons[r];
                let class = vault.class_of(person.id, &self.roster);
                match c {
                    0 => widgets::cell(ui, p, &person.last_name),
                    1 => widgets::cell(ui, p, &person.first_name),
                    2 => widgets::cell(ui, p, if person.emails.is_empty() { "—".to_string() } else { person.emails.join(", ") }),
                    3 => match class {
                        Some(name) => widgets::cell(ui, p, name),
                        None => {
                            ui.add(egui::Label::new(RichText::new("einzeln").font(widgets::body(14.0)).color(p.muted)).truncate());
                        }
                    },
                    4 => widgets::cell_mono_line(ui, p, vault.code_for(person.id).unwrap_or("—").to_string()),
                    5 => {
                        if let Some(text) = super::variants_cell(ui, p, person) {
                            drop_variant = Some((person.id, text));
                        }
                    }
                    _ => {
                        // Lernende einer Klasse werden über die Klasse verwaltet
                        if class.is_none() && widgets::link_button(ui, p, "löschen").clicked() {
                            to_delete = Some(person.id);
                        }
                    }
                }
            });
            if let Some((id, text)) = drop_variant {
                // in der Klasse (sonst käme sie beim Abgleich zurück) und im Projekt
                let mut in_roster = false;
                for c in &mut self.roster.classes {
                    for x in c.persons.iter_mut().filter(|x| x.id == id) {
                        x.remove_variant(&text);
                        in_roster = true;
                    }
                }
                if in_roster {
                    if let Err(e) = store.save_roster(&self.roster) {
                        self.set_status(Status::Error, format!("Klassen speichern fehlgeschlagen: {e}"));
                    }
                }
                if let Some(x) = vault.persons.iter_mut().find(|x| x.id == id) {
                    x.remove_variant(&text);
                }
                dirty = true;
                self.set_status(Status::Neutral, format!("Schreibweise «{text}» entfernt."));
            }
            if let Some(id) = to_delete {
                // Codes und frühere erfundene Namen bleiben für den Rückweg gespeichert
                vault.persons.retain(|x| x.id != id);
                dirty = true;
                self.set_status(Status::Neutral, "Person entfernt.");
            }
            ui.add_space(8.0);
            let dups = vault.duplicate_full_names();
            if !dups.is_empty() {
                widgets::message(
                    ui,
                    p,
                    Msg::Warning,
                    &format!(
                        "Gleicher Name bei mehreren Personen: {}. Im Export steht dafür ein gemeinsamer Code (MN-…); der Name allein genügt nicht zur Zuordnung. Ergänze z.B. eine E-Mail-Adresse oder prüfe die Zuordnung selbst.",
                        dups.join(", ")
                    ),
                );
                ui.add_space(8.0);
            }
        }

        ui.label(RichText::new("Einzelne Person nur für dieses Projekt").font(widgets::medium(13.0)).color(p.muted));
        if person_form(ui, p, mode, [&mut self.pf_last, &mut self.pf_first, &mut self.pf_email, &mut self.pf_matr]) {
            if let Some(person) = take_person(&mut self.pf_first, &mut self.pf_last, &mut self.pf_email, &mut self.pf_matr) {
                vault.persons.push(person);
                dirty = true;
                self.set_status(Status::Success, "Person hinzugefügt.");
            }
        }

        // Einzelpersonen (z.B. aus älteren Projekten) als Klasse übernehmen
        let singles: Vec<Person> = vault.persons.iter().filter(|x| vault.class_of(x.id, &self.roster).is_none()).cloned().collect();
        let mut promote = false;
        if singles.len() >= 2 {
            ui.add_space(8.0);
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new(format!("{} Personen ohne Klasse:", singles.len())).font(widgets::body(13.0)).color(p.muted));
                ui.allocate_ui_with_layout(vec2(220.0, 36.0), Layout::top_down(Align::Min), |ui| {
                    if widgets::text_field(ui, p, &mut self.promote_name, "Name der Klasse", false).lost_focus() && enter {
                        promote = true;
                    }
                });
                if Button::secondary("Als Klasse speichern").show(ui, p).clicked() {
                    promote = true;
                }
            });
        }
        if promote {
            let name = self.promote_name.trim().to_string();
            if name.is_empty() {
                self.set_status(Status::Error, "Bitte einen Namen für die Klasse eingeben.");
            } else if self.roster.classes.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
                self.set_status(Status::Error, format!("Die Klasse «{name}» gibt es schon."));
            } else {
                // gleiche Personen-IDs: die Codes dieses Projekts bleiben gültig
                let n = singles.len();
                let id = self.roster.add_class_with(name.clone(), singles);
                match store.save_roster(&self.roster) {
                    Ok(()) => {
                        vault.class_ids.push(id);
                        dirty = true;
                        self.promote_name.clear();
                        self.set_status(Status::Success, format!("Klasse «{name}» mit {n} Lernenden gespeichert."));
                    }
                    Err(e) => {
                        self.roster.remove_class(id);
                        self.set_status(Status::Error, format!("Klassen speichern fehlgeschlagen: {e}"));
                    }
                }
            }
        }
        dirty
    }

    // ------------------------------------------------------------ Schritt 2

    fn ui_step_export(&mut self, ui: &mut Ui, p: &Palette, mode: Mode, vault: &ProjectVault, dirs: &OutputDirs) {
        let folder = vault.folder.clone().unwrap_or_default();
        let n_sel = self.docs.iter().filter(|d| d.selected).count();
        let has_persons = !vault.persons.is_empty();
        let done = self.export_outcome.is_some();
        let sub = format!("Prüfungen aus dem Projektordner → Nema/{}", file_name(&dirs.for_ai));
        let mut add_files = false;
        let mut rescan = false;
        let mut export = false;
        let mut open = None;
        let mut action = ReviewAction::None;
        widgets::step_card(ui, p, mode, 2, done, "Für die KI anonymisieren", &sub, |ui| {
            if self.docs.is_empty() {
                widgets::muted(ui, p, "Im Projektordner liegen keine Prüfungen (Word, PDF, Excel, PowerPoint, Text, ZIP …). Lege sie dort ab und klicke «Neu einlesen», oder ziehe sie hierher.");
            } else {
                doc_list(ui, p, "export-docs", &mut self.docs, &folder);
            }
            ui.horizontal_wrapped(|ui| {
                add_files = Button::secondary("Dateien hinzufügen…").icon(Icon::File).small().show(ui, p).clicked();
                if paste_button(ui, p) {
                    self.paste_into = Some(DropTarget::Export);
                }
                rescan = Button::secondary("Neu einlesen").small().show(ui, p).clicked();
            });
            ui.add_space(4.0);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                widgets::field_label(ui, p, "Bezeichnung fürs Protokoll (optional)");
                ui.allocate_ui_with_layout(vec2(ui.available_width().min(420.0), 36.0), Layout::top_down(Align::Min), |ui| {
                    widgets::text_field(ui, p, &mut self.run_label, &vault.name, false);
                });
            });
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let label = match n_sel {
                    0 => "Anonymisieren".to_string(),
                    1 => "1 Datei anonymisieren".to_string(),
                    n => format!("{n} Dateien anonymisieren"),
                };
                export = Button::primary(&label).enabled(n_sel > 0 && has_persons).show(ui, p).clicked();
                let hint = if !has_persons {
                    "Zuerst in Schritt 1 die Klasse wählen."
                } else if n_sel == 0 {
                    "Keine Datei ausgewählt."
                } else {
                    "Originale bleiben unverändert."
                };
                ui.label(RichText::new(hint).font(widgets::body(13.0)).color(p.muted));
            });
            if let Some(outcome) = &self.export_outcome {
                ui.add_space(8.0);
                open = outcome_view(ui, p, outcome, "Export-Ordner öffnen");
                widgets::help(ui, p, "Gib der KI nur diesen einen Export-Ordner, nie den ganzen Projektordner: Dort liegen auch die Originale und «Mit Namen».");
                if let Some(review) = self.review.as_mut().filter(|r| !r.items.is_empty()) {
                    ui.add_space(8.0);
                    action = review_view(ui, p, review);
                }
            }
        });

        if add_files {
            if let Some(picked) = dialog_at(Some(&folder)).add_filter("Unterstützte Dateien", &formats::supported_extensions()).pick_files() {
                self.accept_paths(DropTarget::Export, picked);
            }
        }
        if rescan {
            self.rescan();
            self.set_status(Status::Neutral, format!("{} Dateien im Projektordner gefunden.", self.docs.len()));
        }
        if export {
            self.export_run(vault, dirs);
        }
        if let Some(dir) = open {
            self.open_folder(&dir);
        }
        match action {
            ReviewAction::Replace => self.apply_review(),
            ReviewAction::Harmless => self.mark_harmless(),
            ReviewAction::None => {}
        }
    }

    fn export_run(&mut self, vault: &ProjectVault, dirs: &OutputDirs) {
        let Some(store) = self.store.clone() else { return };
        let files: Vec<PathBuf> = self.docs.iter().filter(|d| d.selected).map(|d| d.path.clone()).collect();
        if files.is_empty() {
            self.set_status(Status::Error, "Bitte Prüfungen auswählen.");
            return;
        }
        let label = if self.run_label.trim().is_empty() { vault.name.clone() } else { self.run_label.trim().to_string() };
        self.review = None;
        match runs::export_anonymized(&store, vault.id, &label, &files, &dirs.for_ai) {
            Ok(export) => {
                // Review aus core: Vorschläge, Funde der Schlusskontrolle, Codes im Original
                let fresh = store.load_project(vault.id).unwrap_or_else(|_| vault.clone());
                let review = nema_core::review::Review::new(&fresh, &files, &export);
                let runs::Export { record: rec, folder, outputs, .. } = export;
                let mut items = Vec::new();
                let total: usize = rec.entries.iter().map(|e| e.replacements).sum();
                let residuals = rec.entries.iter().any(|e| !e.residuals.is_empty());
                // Einträge, in denen kein Personen-Code eingesetzt wurde
                let person_tokens: Vec<String> = mapping::person_mapping(vault, true).into_iter().map(|(_, v)| v).collect();
                let no_person = rec.entries.iter().filter(|e| !e.replaced_tokens.iter().any(|t| person_tokens.contains(t))).count();
                let summary = format!("{} Dateien, {} Ersetzungen  →  {}", rec.entries.len(), total, widgets::display_path(&folder));
                let failed = rec.entries.iter().filter(|e| e.error.is_some()).count();
                let ok = !residuals && no_person == 0 && review.is_done() && failed == 0;
                items.push(ResultItem {
                    kind: if ok { Msg::Success } else { Msg::Warning },
                    head: if ok { "Fertig.".into() } else { "Fertig, aber bitte prüfen, bevor du den Ordner weitergibst.".into() },
                    detail: summary,
                });
                for (e, out) in rec.entries.iter().zip(&outputs) {
                    if let Some(err) = &e.error {
                        let head = out.as_deref().map_or_else(|| e.source.clone(), file_name);
                        items.push(ResultItem { kind: Msg::Error, head, detail: format!("Nicht verarbeitet: {err}") });
                        continue;
                    }
                    let mut notes = Vec::new();
                    if !e.replaced_tokens.iter().any(|t| person_tokens.contains(t)) {
                        notes.push(NO_PERSON_WARNING.to_string());
                    }
                    if !e.residuals.is_empty() {
                        notes.push(format!("ACHTUNG {} Platzhalter stehen nicht im erkannten Text: {}", e.residuals.len(), e.residuals.join(", ")));
                    }
                    notes.extend(e.warnings.iter().cloned());
                    if !notes.is_empty() {
                        items.push(ResultItem { kind: Msg::Warning, head: e.output.clone(), detail: notes.join(" — ") });
                    }
                }
                let mut status = format!("Anonymisiert: {} Dateien, {} Ersetzungen", rec.entries.len(), total);
                if no_person > 0 {
                    status.push_str(&format!(", {no_person} ohne erkannte Person — bitte prüfen"));
                }
                if !review.is_done() {
                    status.push_str(&format!(", {} Punkte zu prüfen", review.open()));
                }
                let warn = no_person > 0 || residuals || failed > 0 || !review.is_done();
                self.set_status(if warn { Status::Warning } else { Status::Success }, status);
                self.export_outcome = Some(Outcome { folder, items });
                self.review = Some(review);
                self.finish_export();
            }
            Err(e) => self.set_status(Status::Error, format!("Anonymisieren fehlgeschlagen: {e}")),
        }
    }

    /// Ausgewählte Vorschläge übernehmen: Ausgaben aus dem Original neu
    /// schreiben (mit allen bisher bestätigten Treffern), dann erneut kontrollieren.
    fn apply_review(&mut self) {
        let Some(vault) = self.fresh_vault() else { return };
        let Some(review) = self.review.as_mut() else { return };
        let result = review.apply_selected(&vault);
        if let Some(outcome) = self.export_outcome.as_mut() {
            for (f, err) in &result.errors {
                outcome.items.push(ResultItem { kind: Msg::Error, head: file_name(f), detail: format!("Nicht neu geschrieben: {err}") });
            }
        }
        let mut status = format!("Übernommen: {} Dateien neu geschrieben.", result.rewritten);
        // bestätigte Schreibweisen bei den Personen merken (Klasse und Projekt)
        if let Some(store) = self.store.clone() {
            match review.remember_variants(&store, vault.id) {
                Ok(0) => {}
                Ok(n) => {
                    status.push_str(&format!(" {n} Schreibweise(n) für künftige Exporte gemerkt."));
                    if let Ok(r) = store.load_roster() {
                        self.roster = r;
                    }
                    self.vault = store.load_project(vault.id).ok().or(self.vault.take());
                }
                Err(e) => status.push_str(&format!(" Schreibweisen nicht gespeichert: {e}")),
            }
        }
        self.set_status(Status::Success, status);
        self.recheck_review(&vault);
    }

    /// Ausgewählte Einträge als unbedenklich markieren (gilt für diesen Export).
    fn mark_harmless(&mut self) {
        let Some(vault) = self.fresh_vault() else { return };
        let Some(review) = self.review.as_mut() else { return };
        let n = review.mark_selected_harmless();
        self.set_status(Status::Neutral, format!("{n} Einträge als unbedenklich markiert."));
        self.recheck_review(&vault);
    }

    fn fresh_vault(&self) -> Option<ProjectVault> {
        let id = self.vault.as_ref()?.id;
        self.store.as_ref().and_then(|s| s.load_project(id).ok()).or_else(|| self.vault.clone())
    }

    /// Schlusskontrolle nach einem Review-Durchgang erneut ausführen.
    fn recheck_review(&mut self, vault: &ProjectVault) {
        if let Some(review) = self.review.as_mut() {
            if let Err(e) = review.recheck(vault) {
                self.set_status(Status::Error, format!("Schlusskontrolle fehlgeschlagen: {e}"));
                return;
            }
        }
        self.finish_export();
    }

    /// Zeigt das Ergebnis der Schlusskontrolle. Ist nichts mehr offen, wird
    /// der Ordner freigegeben («PRUEFEN_» fällt weg).
    fn finish_export(&mut self) {
        let Some(review) = self.review.as_mut() else { return };
        let Some(outcome) = self.export_outcome.as_mut() else { return };
        outcome.items.retain(|i| !i.head.starts_with(AUDIT_HEAD));
        let findings = review.open_findings().count();
        let open = review.open();
        if open == 0 {
            // bewusst keine Garantie: nur was in der Liste steht, wird gesucht
            outcome.items.push(ResultItem {
                kind: Msg::Success,
                head: format!("{AUDIT_HEAD}: nichts gefunden"),
                detail: "In diesem Export wurden keine Namen aus deiner Liste gefunden. Bilder, Handschrift und Namen, die nicht in der Liste stehen, prüft Nema nicht.".into(),
            });
            match runs::release_export(&outcome.folder) {
                Ok(folder) => {
                    review.moved_to(&folder);
                    outcome.folder = folder;
                }
                Err(e) => outcome.items.push(ResultItem { kind: Msg::Error, head: AUDIT_HEAD.into(), detail: format!("Ordner nicht freigegeben: {e}") }),
            }
        } else {
            let detail = if findings > 0 {
                format!("{findings} Stelle(n) im Export enthalten noch Namen aus deiner Liste, dazu {} weitere Punkte zum Prüfen. Siehe Liste unten. Der Ordner bleibt mit «{}» markiert.", open - findings, runs::REVIEW_PREFIX)
            } else {
                format!("{open} Punkte zum Prüfen, siehe Liste unten. Der Ordner bleibt mit «{}» markiert, bis alle erledigt sind.", runs::REVIEW_PREFIX)
            };
            outcome.items.push(ResultItem { kind: if findings > 0 { Msg::Error } else { Msg::Warning }, head: format!("{AUDIT_HEAD}: noch offen"), detail });
        }
    }

    // ------------------------------------------------------------ Schritt 3

    fn ui_step_return(&mut self, ui: &mut Ui, p: &Palette, mode: Mode, vault: &ProjectVault, dirs: &OutputDirs) -> Rect {
        let n_sel = self.back_docs.iter().filter(|d| d.selected).count();
        let done = self.return_outcome.is_some();
        let sub = format!("Bewertete Dateien → Nema/{}", file_name(&dirs.with_names));
        let mut open_inbox = false;
        let mut pick_files = false;
        let mut pick_folder = false;
        let mut rescan = false;
        let mut clear = false;
        let mut run = false;
        let mut open = None;
        let rect = widgets::step_card(ui, p, mode, 3, done, "Namen zurückholen", &sub, |ui| {
            widgets::muted(
                ui,
                p,
                format!("Lege die bewerteten Dateien der KI in «Nema/{}» und klicke «Neu einlesen» — oder ziehe sie hierher.", file_name(&dirs.from_ai)),
            );
            ui.add_space(4.0);
            if !self.back_docs.is_empty() {
                let base = common_base(&self.back_docs).unwrap_or_else(|| dirs.from_ai.clone());
                doc_list(ui, p, "return-docs", &mut self.back_docs, &base);
            }
            ui.horizontal_wrapped(|ui| {
                open_inbox = Button::secondary("Ablage öffnen").icon(Icon::Folder).small().show(ui, p).clicked();
                pick_files = Button::secondary("Dateien wählen…").icon(Icon::File).small().show(ui, p).clicked();
                pick_folder = Button::secondary("Ordner wählen…").icon(Icon::Folder).small().show(ui, p).clicked();
                if paste_button(ui, p) {
                    self.paste_into = Some(DropTarget::Return);
                }
                rescan = Button::secondary("Neu einlesen").small().show(ui, p).clicked();
                clear = Button::secondary("Liste leeren").small().enabled(!self.back_docs.is_empty()).show(ui, p).clicked();
            });
            ui.add_space(4.0);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let label = match n_sel {
                    0 => "Namen einsetzen".to_string(),
                    1 => "Namen in 1 Datei einsetzen".to_string(),
                    n => format!("Namen in {n} Dateien einsetzen"),
                };
                run = Button::primary(&label).enabled(n_sel > 0).show(ui, p).clicked();
            });
            if let Some(outcome) = &self.return_outcome {
                ui.add_space(8.0);
                open = outcome_view(ui, p, outcome, "Ergebnis öffnen");
            }
        });

        if open_inbox {
            self.open_folder(&dirs.from_ai);
        }
        if pick_files {
            if let Some(picked) = dialog_at(Some(&dirs.from_ai)).add_filter("Unterstützte Dateien", &formats::supported_extensions()).pick_files() {
                self.accept_paths(DropTarget::Return, picked);
            }
        }
        if pick_folder {
            if let Some(picked) = dialog_at(Some(&dirs.from_ai)).pick_folder() {
                self.accept_paths(DropTarget::Return, vec![picked]);
            }
        }
        if rescan {
            self.rescan();
            self.set_status(Status::Neutral, format!("{} Dateien zum Zurückholen.", self.back_docs.len()));
        }
        if clear {
            self.back_docs.clear();
        }
        if run {
            self.return_run(vault, dirs);
        }
        if let Some(dir) = open {
            self.open_folder(&dir);
        }
        rect
    }

    fn return_run(&mut self, vault: &ProjectVault, dirs: &OutputDirs) {
        let Some(store) = self.store.clone() else { return };
        let files: Vec<PathBuf> = self.back_docs.iter().filter(|d| d.selected).map(|d| d.path.clone()).collect();
        if files.is_empty() {
            self.set_status(Status::Error, "Bitte Dateien zum Zurückholen wählen.");
            return;
        }
        let label = if self.run_label.trim().is_empty() { vault.name.clone() } else { self.run_label.trim().to_string() };
        match runs::deanonymize_files(&store, vault.id, &label, &files, &dirs.with_names) {
            Ok((rec, folder)) => {
                let total: usize = rec.entries.iter().map(|e| e.replacements).sum();
                let named = |t: &str| runs::with_names(vault, t);
                let mut notes: Vec<ResultItem> = Vec::new();
                for n in &rec.notes {
                    notes.push(ResultItem { kind: Msg::Warning, head: "Zuordnung prüfen".into(), detail: named(n) });
                }
                for e in &rec.entries {
                    if let Some(err) = &e.error {
                        notes.push(ResultItem { kind: Msg::Error, head: e.source.clone(), detail: err.clone() });
                    } else if e.replacements == 0 {
                        notes.push(ResultItem { kind: Msg::Warning, head: e.source.clone(), detail: "Kein Code dieses Projekts gefunden — stammt die Datei aus einem anderen Projekt?".into() });
                    }
                    if !e.warnings.is_empty() {
                        notes.push(ResultItem { kind: Msg::Warning, head: e.source.clone(), detail: named(&e.warnings.join(" — ")) });
                    }
                }
                let head = if notes.is_empty() { "Fertig — die echten Namen stehen wieder drin." } else { "Fertig, aber bitte die Hinweise unten prüfen." };
                let mut items = vec![ResultItem {
                    kind: if notes.is_empty() { Msg::Success } else { Msg::Warning },
                    head: head.into(),
                    detail: format!("{} Dateien, {} Ersetzungen  →  {}", rec.entries.len(), total, widgets::display_path(&folder)),
                }];
                items.extend(notes);
                self.set_status(Status::Success, format!("Namen eingesetzt: {} Dateien, {} Ersetzungen", rec.entries.len(), total));
                self.return_outcome = Some(Outcome { folder, items });
            }
            Err(e) => self.set_status(Status::Error, format!("Zurückholen fehlgeschlagen: {e}")),
        }
    }

    // ------------------------------------------------------------ Dateien annehmen

    /// Übernimmt gezogene, eingefügte oder gewählte Pfade in Schritt 2 oder 3.
    /// Ordner werden samt Unterordnern eingesammelt, Nemas eigene Ausgaben übersprungen.
    pub(super) fn accept_paths(&mut self, target: DropTarget, paths: Vec<PathBuf>) {
        let skip: Vec<PathBuf> = match target {
            DropTarget::Export => self.vault.as_ref().and_then(|v| v.output_dirs()).map(|d| d.root).into_iter().collect(),
            DropTarget::Return => Vec::new(),
        };
        let mut docs = Vec::new();
        let mut skipped = Vec::new();
        for path in paths {
            if path.is_dir() {
                let (found, not_supported) = collect_documents(&path, &skip);
                docs.extend(found);
                skipped.extend(not_supported);
            } else if formats::is_supported(&path) {
                docs.push(path);
            } else {
                skipped.push(path);
            }
        }
        let (list, step) = match target {
            DropTarget::Export => (&mut self.docs, "Anonymisieren"),
            DropTarget::Return => (&mut self.back_docs, "Namen zurückholen"),
        };
        let mut added = 0;
        for path in docs {
            match list.iter_mut().find(|d| d.path == path) {
                Some(d) => d.selected = true,
                None => {
                    list.push(DocItem { path, selected: true });
                    added += 1;
                }
            }
        }
        let mut msg = match added {
            0 => "Keine neuen unterstützten Dateien dabei.".to_string(),
            1 => format!("1 Datei zu «{step}» hinzugefügt."),
            n => format!("{n} Dateien zu «{step}» hinzugefügt."),
        };
        if let Some(s) = formats::summarize_skipped(&skipped) {
            msg.push_str(&format!(" Übersprungen: {s}."));
        }
        let kind = if added == 0 || !skipped.is_empty() { Status::Warning } else { Status::Success };
        self.set_status(kind, msg);
    }

    /// Öffnet einen Ordner im Dateimanager (legt ihn bei Bedarf an).
    pub(super) fn open_folder(&mut self, dir: &Path) {
        if let Err(e) = std::fs::create_dir_all(dir).and_then(|_| (self.open_path)(dir)) {
            self.set_status(Status::Error, format!("Ordner lässt sich nicht öffnen: {e}"));
        }
    }
}

/// Öffnet `dir` im Dateimanager des Systems.
pub(super) fn open_in_file_manager(dir: &Path) -> std::io::Result<()> {
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(cmd).arg(dir).spawn().map(|_| ())
}

/// Übernimmt das Ergebnis eines Ordner-Scans: Neues kommt ausgewählt dazu,
/// die Auswahl bestehender Einträge bleibt; Dateien aus `base`, die es nicht
/// mehr gibt, fallen weg. Von anderswo hinzugefügte Dateien bleiben.
fn merge_scan(list: &mut Vec<DocItem>, found: Vec<PathBuf>, base: &Path) {
    list.retain(|d| !d.path.starts_with(base) || found.contains(&d.path));
    for path in found {
        if !list.iter().any(|d| d.path == path) {
            list.push(DocItem { path, selected: true });
        }
    }
}

/// Gemeinsamer Elternordner der Liste (für kurze Anzeige).
fn common_base(list: &[DocItem]) -> Option<PathBuf> {
    let mut iter = list.iter().filter_map(|d| d.path.parent());
    let mut base = iter.next()?.to_path_buf();
    for p in iter {
        while !p.starts_with(&base) {
            if !base.pop() {
                return None;
            }
        }
    }
    Some(base)
}

/// Dateiliste mit Checkboxen (Pfade relativ zu `base`), Alle/Keine, höchstens ~8 Zeilen hoch.
fn doc_list(ui: &mut Ui, p: &Palette, id: &str, list: &mut [DocItem], base: &Path) {
    let n_sel = list.iter().filter(|d| d.selected).count();
    let n_all = list.len();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.label(RichText::new(format!("{n_sel} von {n_all} ausgewählt")).font(widgets::body(13.0)).color(p.muted));
        if widgets::text_link(ui, p, "alle").clicked() {
            list.iter_mut().for_each(|d| d.selected = true);
        }
        if widgets::text_link(ui, p, "keine").clicked() {
            list.iter_mut().for_each(|d| d.selected = false);
        }
    });
    egui::Frame::new()
        .fill(p.sunken)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_MD))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt(id).max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for d in list.iter_mut() {
                    let shown = d.path.strip_prefix(base).map_or_else(|_| widgets::display_path(&d.path), |r| r.to_string_lossy().to_string());
                    widgets::checkbox_row(ui, p, &mut d.selected, &shown);
                }
            });
        });
    ui.add_space(4.0);
}

/// Ergebnis-Meldungen und Button zum Öffnen des Ordners. Rückgabe: zu öffnender Ordner.
fn outcome_view(ui: &mut Ui, p: &Palette, outcome: &Outcome, open_label: &str) -> Option<PathBuf> {
    for item in &outcome.items {
        widgets::message_with(ui, p, item.kind, |ui, fg| {
            ui.add(egui::Label::new(RichText::new(&item.head).font(widgets::semibold(14.0)).color(fg)).wrap());
            ui.add(egui::Label::new(RichText::new(&item.detail).font(widgets::body(14.0)).color(fg)).wrap());
        });
    }
    Button::secondary(open_label).icon(Icon::Folder).small().show(ui, p).clicked().then(|| outcome.folder.clone())
}

/// Was im Review geklickt wurde.
#[derive(Clone, Copy, PartialEq)]
enum ReviewAction {
    None,
    Replace,
    Harmless,
}

/// Offene Punkte des Reviews: Quelle, Stelle, Vorschlag.
fn review_view(ui: &mut Ui, p: &Palette, review: &mut nema_core::review::Review) -> ReviewAction {
    use nema_core::review::Decision;
    let open: Vec<usize> = (0..review.items.len()).filter(|&i| review.items[i].decision == Decision::Open).collect();
    let done = review.items.len() - open.len();
    let n_sel = open.iter().filter(|&&i| review.items[i].selected).count();
    let mut action = ReviewAction::None;
    if open.is_empty() {
        widgets::muted(ui, p, format!("Review erledigt ({done} Punkte entschieden)."));
        return action;
    }
    widgets::message(
        ui,
        p,
        Msg::Warning,
        &format!(
            "{} Punkte zum Prüfen{}. «Ersetzen» setzt den vorgeschlagenen Code ein. «Unbedenklich» gilt nur für diesen Export und für diesen Namen in dieser Datei.",
            open.len(),
            if done > 0 { format!(" ({done} erledigt)") } else { String::new() }
        ),
    );
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.label(RichText::new(format!("{n_sel} von {} ausgewählt", open.len())).font(widgets::body(13.0)).color(p.muted));
        if widgets::text_link(ui, p, "alle").clicked() {
            open.iter().for_each(|&i| review.items[i].selected = true);
        }
        if widgets::text_link(ui, p, "keine").clicked() {
            open.iter().for_each(|&i| review.items[i].selected = false);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if Button::secondary("Als unbedenklich markieren").small().enabled(n_sel > 0).show(ui, p).clicked() {
                action = ReviewAction::Harmless;
            }
            let can_replace = open.iter().any(|&i| review.items[i].selected && review.items[i].replacement.is_some());
            if Button::primary("Ausgewählte ersetzen").small().enabled(can_replace).show(ui, p).clicked() {
                action = ReviewAction::Replace;
            }
        });
    });
    widgets::checkbox(ui, p, &mut review.remember, "Ersetzte Tippfehler und Benutzernamen bei der Person merken und künftig ohne Rückfrage ersetzen");
    let cols = [
        Col::fixed("", 40.0),
        Col::fixed("Quelle", 130.0),
        Col::flex("Fundstelle", 1.3),
        Col::flex("Kontext", 1.6),
        Col::flex("Vorschlag", 1.5),
    ];
    widgets::table(ui, p, &cols, open.len(), |ui, r, c| {
        let item = &mut review.items[open[r]];
        match c {
            0 => {
                let label = format!("{} {}", item.source.label(), item.matched);
                widgets::checkbox(ui, p, &mut item.selected, &label);
            }
            1 => widgets::cell_wrap(ui, p, item.source.label()),
            2 => widgets::cell_wrap(ui, p, format!("{} · {}", file_name(&item.output), item.location)),
            3 => {
                if item.matched.is_empty() {
                    widgets::cell_wrap(ui, p, item.context.clone());
                } else {
                    context_cell(ui, p, &item.context, &item.matched);
                }
            }
            _ => match &item.replacement {
                Some(repl) => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(RichText::new(&item.matched).font(widgets::body(14.0)).color(p.text));
                        widgets::icon(ui, Icon::ArrowRight, p.muted);
                        ui.label(RichText::new(repl).font(widgets::semibold(14.0)).color(p.text));
                    });
                }
                None => widgets::cell(ui, p, "selbst prüfen"),
            },
        }
    });
    action
}

/// Schritt unter dem Mauszeiger: über Schritt 3 → zurückholen, sonst anonymisieren.
pub(super) fn drop_target(return_rect: Rect, pointer: Option<egui::Pos2>) -> DropTarget {
    match pointer {
        Some(pos) if return_rect.contains(pos) => DropTarget::Return,
        _ => DropTarget::Export,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_scan_keeps_choices() {
        let base = PathBuf::from("/p");
        let mut list = vec![
            DocItem { path: base.join("a.docx"), selected: false },
            DocItem { path: base.join("weg.docx"), selected: true },
            DocItem { path: PathBuf::from("/anders/x.pdf"), selected: true },
        ];
        merge_scan(&mut list, vec![base.join("a.docx"), base.join("neu.pdf")], &base);
        let got: Vec<(String, bool)> = list.iter().map(|d| (d.path.display().to_string(), d.selected)).collect();
        assert_eq!(got, [("/p/a.docx".into(), false), ("/anders/x.pdf".into(), true), ("/p/neu.pdf".into(), true)]);
    }

    #[test]
    fn drop_goes_to_step_under_pointer() {
        let ret = Rect::from_min_max(pos2(0.0, 300.0), pos2(100.0, 400.0));
        assert_eq!(drop_target(ret, Some(pos2(50.0, 350.0))), DropTarget::Return);
        assert_eq!(drop_target(ret, Some(pos2(50.0, 100.0))), DropTarget::Export);
        assert_eq!(drop_target(ret, None), DropTarget::Export);
    }
}
