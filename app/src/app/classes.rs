//! Klassen & Begriffe: Lernende einmal erfassen, in allen Projekten verwenden.

use super::*;

impl App {
    pub(super) fn create_class(&mut self) {
        let name = self.new_class.trim().to_string();
        if name.is_empty() {
            return;
        }
        if self.roster.classes.iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
            self.set_status(Status::Error, format!("Die Klasse «{name}» gibt es schon."));
            return;
        }
        let id = self.roster.add_class(name.clone());
        if self.roster_changed() {
            self.sel_class = Some(id);
            self.new_class.clear();
            self.set_status(Status::Success, format!("Klasse «{name}» angelegt."));
        }
    }

    pub(super) fn rename_class(&mut self, id: Uuid, name: &str) -> bool {
        let name = name.trim().to_string();
        if name.is_empty() {
            self.set_status(Status::Error, "Bitte einen Namen für die Klasse eingeben.");
            return false;
        }
        if self.roster.classes.iter().any(|c| c.id != id && c.name.eq_ignore_ascii_case(&name)) {
            self.set_status(Status::Error, format!("Die Klasse «{name}» gibt es schon."));
            return false;
        }
        let Some(class) = self.roster.class_mut(id) else { return true };
        if class.name == name {
            return true;
        }
        let old = std::mem::replace(&mut class.name, name.clone());
        if self.roster_changed() {
            self.set_status(Status::Success, format!("Klasse «{old}» heisst jetzt «{name}»."));
        }
        true
    }

    pub(super) fn delete_class(&mut self, id: Uuid) {
        self.roster.remove_class(id);
        if self.roster_changed() {
            self.sel_class = self.roster.classes.first().map(|c| c.id);
            self.set_status(Status::Success, "Klasse gelöscht.");
        }
    }

    pub(super) fn ui_classes(&mut self, ui: &mut Ui, p: &Palette, mode: Mode) {
        ui.spacing_mut().item_spacing.y = 2.0;
        widgets::h2(ui, p, "Klassen");
        widgets::lede(ui, p, "Lernende einmal erfassen und in beliebig vielen Projekten verwenden.");
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(8.0);

        // Klassenwahl
        let mut select = None;
        if !self.roster.classes.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for c in &self.roster.classes {
                    let label = format!("{} · {}", c.name, c.persons.len());
                    if widgets::chip(ui, p, self.sel_class == Some(c.id), false, &label).clicked() {
                        select = Some(c.id);
                    }
                }
            });
        }
        if let Some(id) = select {
            self.sel_class = Some(id);
            self.rename_class = None;
        }
        let mut create = false;
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
            ui.allocate_ui_with_layout(vec2(260.0, 36.0), Layout::top_down(Align::Min), |ui| {
                if widgets::text_field(ui, p, &mut self.new_class, "Neue Klasse, z.B. INF 24a", false).lost_focus() && enter {
                    create = true;
                }
            });
            if Button::secondary("Klasse anlegen").icon(Icon::Plus).show(ui, p).clicked() {
                create = true;
            }
        });
        if create {
            self.create_class();
        }
        ui.add_space(8.0);

        let Some(class) = self.sel_class.and_then(|id| self.roster.class(id)).cloned() else {
            widgets::empty_state(ui, p, Icon::UserPlus, "Noch keine Klasse — oben eine Klasse anlegen und danach die Namensliste importieren.");
            ui.add_space(16.0);
            self.ui_terms(ui, p, mode);
            return;
        };

        // Kopf der gewählten Klasse: Name links, Import (Hauptaktion) rechts
        let mut import = false;
        let mut delete_class = false;
        let mut start_rename = false;
        let mut save_rename = false;
        let mut cancel_rename = false;
        let renaming = self.rename_class.as_ref().is_some_and(|(id, _)| *id == class.id);
        if renaming {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
                let (_, name) = self.rename_class.as_mut().unwrap();
                ui.allocate_ui_with_layout(vec2(260.0, 36.0), Layout::top_down(Align::Min), |ui| {
                    let field = widgets::text_field(ui, p, name, "Name der Klasse", false);
                    if std::mem::take(&mut self.rename_focus) {
                        field.request_focus();
                    }
                    if field.lost_focus() {
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            save_rename = true;
                        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            cancel_rename = true;
                        }
                    }
                });
                save_rename |= Button::primary("Speichern").small().show(ui, p).clicked();
                cancel_rename |= Button::secondary("Abbrechen").small().show(ui, p).clicked();
            });
        } else {
            // Rechts zuerst anordnen, damit links der Hinweis gekürzt wird statt überlappt.
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::right_to_left(Align::Center), |ui| {
                import = Button::primary("Namensliste importieren…").icon(Icon::File).show(ui, p).clicked();
                delim_combo(ui, p, &mut self.delim);
                ui.label(RichText::new("Trennzeichen").font(widgets::medium(13.0)).color(p.text));
                ui.add_space(8.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    widgets::h3(ui, p, &class.name);
                    start_rename = Button::secondary("Umbenennen").small().show(ui, p).clicked();
                    let replaced = if roster::class_name_is_replaced(&class.name) {
                        format!("{} Lernende · in Unterlagen ersetzt (Code je Projekt)", class.persons.len())
                    } else {
                        format!("{} Lernende · Name zu kurz, bleibt in Unterlagen stehen", class.persons.len())
                    };
                    ui.add(egui::Label::new(RichText::new(replaced).font(widgets::body(13.0)).color(p.muted)).truncate());
                });
            });
        }
        ui.add_space(4.0);

        let mut to_delete = None;
        if class.persons.is_empty() {
            widgets::empty_state(ui, p, Icon::UserPlus, "Noch keine Lernenden — Liste importieren oder einzeln hinzufügen.");
        } else {
            let cols = [
                Col::flex("Nachname", 1.1),
                Col::flex("Vorname", 1.0),
                Col::flex("E-Mail", 1.6),
                Col::flex("Matrikel", 0.9),
                Col::flex("Schreibweisen", 1.2),
                Col::fixed("Aktion", 88.0).right(),
            ];
            let mut drop_variant = None;
            widgets::table(ui, p, &cols, class.persons.len(), |ui, r, c| {
                let person = &class.persons[r];
                match c {
                    0 => widgets::cell(ui, p, &person.last_name),
                    1 => widgets::cell(ui, p, &person.first_name),
                    2 => widgets::cell(ui, p, if person.emails.is_empty() { "—".to_string() } else { person.emails.join(", ") }),
                    3 => widgets::cell(ui, p, person.matriculation.clone().unwrap_or_else(|| "—".into())),
                    4 => {
                        if let Some(text) = super::variants_cell(ui, p, person) {
                            drop_variant = Some((person.id, text));
                        }
                    }
                    _ => {
                        if widgets::link_button(ui, p, "löschen").clicked() {
                            to_delete = Some(person.id);
                        }
                    }
                }
            });
            if let Some((id, text)) = drop_variant {
                if let Some(person) = self.roster.class_mut(class.id).and_then(|c| c.persons.iter_mut().find(|x| x.id == id)) {
                    person.remove_variant(&text);
                }
                if self.roster_changed() {
                    self.set_status(Status::Neutral, format!("Schreibweise «{text}» entfernt. Sie wird künftig nicht mehr automatisch ersetzt."));
                }
            }
        }
        ui.add_space(8.0);
        let add = person_form(ui, p, mode, [&mut self.cf_last, &mut self.cf_first, &mut self.cf_email, &mut self.cf_matr]);
        ui.add_space(8.0);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), |ui| {
            delete_class = Button::danger("Klasse löschen").small().show(ui, p).clicked();
        });

        // Aktionen anwenden
        if start_rename {
            self.rename_class = Some((class.id, class.name.clone()));
            self.rename_focus = true;
        }
        if save_rename {
            if let Some((id, name)) = self.rename_class.clone() {
                if self.rename_class(id, &name) {
                    self.rename_class = None;
                }
            }
        }
        if cancel_rename {
            self.rename_class = None;
        }
        if import {
            if let Some(path) = rfd::FileDialog::new().add_filter("Listen", &["csv", "txt", "tsv"]).pick_file() {
                match std::fs::read_to_string(&path) {
                    Ok(text) => match csv_import::parse(&text, self.delim) {
                        Ok(inputs) => {
                            let n = inputs.len();
                            if let Some(c) = self.roster.class_mut(class.id) {
                                c.persons.extend(inputs.into_iter().map(|i| i.into_person()));
                            }
                            if self.roster_changed() {
                                self.set_status(Status::Success, format!("Namensliste importiert — {n} Lernende in «{}».", class.name));
                            }
                        }
                        Err(e) => self.set_status(Status::Error, format!("Importfehler: {e}")),
                    },
                    Err(e) => self.set_status(Status::Error, format!("Lesefehler: {e}")),
                }
            }
        }
        if add {
            if let Some(person) = take_person(&mut self.cf_first, &mut self.cf_last, &mut self.cf_email, &mut self.cf_matr) {
                if let Some(c) = self.roster.class_mut(class.id) {
                    c.persons.push(person);
                }
                if self.roster_changed() {
                    self.set_status(Status::Success, "Lernende Person hinzugefügt.");
                }
            }
        }
        if let Some(id) = to_delete {
            if let Some(c) = self.roster.class_mut(class.id) {
                c.persons.retain(|x| x.id != id);
            }
            if self.roster_changed() {
                self.set_status(Status::Neutral, "Aus der Klasse entfernt. In bestehenden Projekten bleibt die Person als Einzelperson.");
            }
        }
        if delete_class {
            self.confirm = Confirm::DeleteClass(class.id);
            self.dialog_focus = true;
        }
        ui.add_space(16.0);
        self.ui_terms(ui, p, mode);
    }

    /// Weitere Begriffe (Schulname, Ort, Lehrperson …), die in allen Projekten ersetzt werden.
    pub(super) fn ui_terms(&mut self, ui: &mut Ui, p: &Palette, mode: Mode) {
        let mut add = false;
        let mut remove = None;
        theme::card(p, mode).show(ui, |ui| {
            ui.set_width(ui.available_width());
            widgets::h3(ui, p, "Weitere Begriffe ersetzen");
            widgets::muted(
                ui,
                p,
                "Z.B. Schulname, Ort, Lehrbetriebe oder Name der Lehrperson. Sie werden in allen Projekten durch einen Code ersetzt (in jedem Projekt ein anderer) und beim Zurückholen wieder eingesetzt. Die Namen der Klassen eines Projekts werden automatisch ersetzt. Was hier nicht steht, ersetzt Nema nicht.",
            );
            ui.add_space(4.0);
            if !self.roster.terms.is_empty() {
                let cols = [Col::flex("Begriff", 3.0), Col::fixed("Aktion", 88.0).right()];
                let terms = &self.roster.terms;
                widgets::table(ui, p, &cols, terms.len(), |ui, r, c| match c {
                    0 => widgets::cell(ui, p, &terms[r].text),
                    _ => {
                        if widgets::link_button(ui, p, "löschen").clicked() {
                            remove = Some(terms[r].id);
                        }
                    }
                });
                ui.add_space(4.0);
            }
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), Layout::left_to_right(Align::Center), |ui| {
                ui.allocate_ui_with_layout(vec2(320.0, 36.0), Layout::top_down(Align::Min), |ui| {
                    if widgets::text_field(ui, p, &mut self.new_term, "Begriff, z.B. Berufsschule Musterstadt", false).lost_focus() && enter {
                        add = true;
                    }
                });
                if Button::secondary("Hinzufügen").show(ui, p).clicked() {
                    add = true;
                }
            });
        });
        if add && !self.new_term.trim().is_empty() {
            let text = self.new_term.trim().to_string();
            if self.roster.add_term(&text).is_some() {
                if self.roster_changed() {
                    self.new_term.clear();
                    self.set_status(Status::Success, format!("Begriff «{text}» wird ab jetzt ersetzt."));
                }
            } else {
                self.set_status(
                    Status::Error,
                    format!("«{text}» ist zu kurz (mindestens {} Zeichen) oder schon erfasst.", roster::MIN_TERM_LEN),
                );
            }
        }
        if let Some(id) = remove {
            self.roster.remove_term(id);
            if self.roster_changed() {
                self.set_status(Status::Neutral, "Begriff entfernt. In älteren Unterlagen lässt er sich weiterhin zurückholen.");
            }
        }
    }
}
