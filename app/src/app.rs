//! egui-Oberfläche gemäss docs/UI Design (Screens Hell/Dunkel).
//! Dünne Schicht über nema-core — die gesamte Logik liegt in nema-core und ist dort getestet.

use crate::theme::{self, Mode, Palette};
use crate::widgets::{self, Button, Col, Icon, Msg, Status};
use eframe::egui;
use egui::{pos2, vec2, Align, CornerRadius, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use nema_core::crypto;
use nema_core::csv_import;
use nema_core::formats;
use nema_core::mapping;
use nema_core::person::Person;
use nema_core::project::{OutputDirs, ProjectMeta, ProjectVault};
use nema_core::roster::{self, Roster};
use nema_core::runs;
use nema_core::store::{KeyMode, StoreError, VaultStore};
use nema_core::uuid::Uuid;
use std::path::{Path, PathBuf};

#[derive(PartialEq, Clone, Copy)]
enum Screen {
    Setup,
    Unlock,
    Main,
}

mod classes;
mod project_view;

use project_view::{DocItem, DropTarget, Outcome};

/// Was rechts neben der Seitenleiste steht.
#[derive(PartialEq, Clone, Copy, Debug)]
enum View {
    /// Das gewählte Projekt mit seinen drei Schritten
    Project,
    /// Klassen & Begriffe (für alle Projekte)
    Classes,
    /// Protokoll aller Läufe
    Log,
}


/// Offene Rückfrage (Bestätigungs-Dialog).
#[derive(PartialEq, Clone, Copy)]
enum Confirm {
    None,
    DeleteProject,
    DeleteClass(Uuid),
}

/// Meldung im Ergebnis eines Laufs.
struct ResultItem {
    kind: Msg,
    head: String,
    detail: String,
}

pub struct App {
    dir: PathBuf,
    screen: Screen,
    store: Option<VaultStore>,
    /// OS-Schlüsselbund nutzbar? Einmal beim Start geprüft (D-Bus-Roundtrip).
    keychain_ok: bool,

    // Theme
    mode: Mode,
    mode_override: Option<Mode>,
    applied_mode: Option<Mode>,
    fonts_ready: bool,
    logo_light: Option<egui::TextureHandle>,
    logo_dark: Option<egui::TextureHandle>,

    // Setup
    setup_keychain: bool,
    setup_pw1: String,
    setup_pw2: String,
    setup_msg: String,
    setup_tried: bool,
    show_pw1: bool,
    show_pw2: bool,

    // Unlock
    unlock_pw: String,
    /// Hinweis, wenn der Schlüsselbund nicht klappt (Warnung).
    unlock_msg: String,
    /// Fehler am Passwortfeld (falsches Passwort).
    unlock_pw_err: String,
    show_pw_unlock: bool,
    focus_unlock_pw: bool,

    // Main
    projects: Vec<ProjectMeta>,
    selected: Option<Uuid>,
    vault: Option<ProjectVault>,
    view: View,
    status: String,
    status_kind: Status,
    confirm: Confirm,
    dialog_focus: bool,

    // Klassen (Lernenden-Verwaltung, projektübergreifend)
    roster: Roster,
    sel_class: Option<Uuid>,
    new_class: String,
    /// Klasse, die gerade umbenannt wird, und der Name im Eingabefeld.
    rename_class: Option<(Uuid, String)>,
    rename_focus: bool,
    cf_first: String,
    cf_last: String,
    cf_email: String,
    cf_matr: String,
    /// Name für «Einzelpersonen als Klasse speichern» im Projekt.
    promote_name: String,
    new_term: String,

    // Personen
    pf_first: String,
    pf_last: String,
    pf_email: String,
    pf_matr: String,
    delim: char,

    show_persons: bool,

    // Schritt 2: anonymisieren
    docs: Vec<DocItem>,
    run_label: String,
    export_outcome: Option<Outcome>,
    /// Review des letzten Exports (Vorschläge, Funde der Schlusskontrolle)
    review: Option<nema_core::review::Review>,

    // Schritt 3: Namen zurückholen
    back_docs: Vec<DocItem>,
    return_outcome: Option<Outcome>,

    /// Schritt, dessen «Einfügen» geklickt wurde
    paste_into: Option<DropTarget>,
    /// Liest im Dateimanager kopierte Dateien (in Tests ersetzt).
    clipboard_files: fn() -> Result<Vec<PathBuf>, String>,
    /// Öffnet einen Ordner im Dateimanager (in Tests ersetzt).
    open_path: fn(&Path) -> std::io::Result<()>,
}

/// Dekodiert ein PNG (include_bytes!) als Textur.
fn png_texture(ctx: &egui::Context, name: &str, bytes: &'static [u8]) -> egui::TextureHandle {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().expect("gültiges PNG");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("PNG-Grösse")];
    let info = reader.next_frame(&mut buf).expect("PNG-Frame");
    let (w, h) = (info.width as usize, info.height as usize);
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => {
            let mut v = Vec::with_capacity(w * h * 4);
            for px in buf[..info.buffer_size()].as_chunks::<3>().0 {
                v.extend_from_slice(px);
                v.push(255);
            }
            v
        }
        other => panic!("ununterstütztes PNG-Format: {other:?}"),
    };
    let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
    let options = egui::TextureOptions {
        mipmap_mode: Some(egui::TextureFilter::Linear),
        ..egui::TextureOptions::LINEAR
    };
    ctx.load_texture(name, egui::ImageData::Color(std::sync::Arc::new(img)), options)
}

/// Gespeicherte Schreibweisen einer Person als Links; Rückgabe: angeklickte
/// (zum Entfernen).
fn variants_cell(ui: &mut Ui, p: &Palette, person: &Person) -> Option<String> {
    if person.variants.is_empty() {
        widgets::cell(ui, p, "—");
        return None;
    }
    let mut removed = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for v in &person.variants {
            if widgets::text_link(ui, p, &format!("{} ×", v.text)).on_hover_text("Schreibweise entfernen").clicked() {
                removed = Some(v.text.clone());
            }
        }
    });
    removed
}

fn file_name(f: &std::path::Path) -> String {
    f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| f.display().to_string())
}

impl App {
    pub fn new() -> Self {
        let mut app = Self::blank(VaultStore::default_dir(), crypto::keychain_backend_available());
        if VaultStore::is_initialized(&app.dir) {
            match VaultStore::unlock(&app.dir) {
                Ok(store) => app.enter_main(store),
                Err(e) => {
                    if matches!(e, StoreError::KeychainMismatch) {
                        app.unlock_msg = format!("{e} — bitte einmal mit dem Backup-Passwort entsperren, danach klappt es wieder per Schlüsselbund.");
                        app.focus_unlock_pw = true;
                    }
                    app.screen = Screen::Unlock;
                }
            }
        }
        app
    }

    /// Leerer Zustand ohne Zugriff auf Tresor oder Schlüsselbund.
    fn blank(dir: PathBuf, keychain_ok: bool) -> Self {
        Self {
            dir,
            screen: Screen::Setup,
            store: None,
            keychain_ok,
            mode: Mode::Light,
            mode_override: None,
            applied_mode: None,
            fonts_ready: false,
            logo_light: None,
            logo_dark: None,
            setup_keychain: keychain_ok,
            setup_pw1: String::new(),
            setup_pw2: String::new(),
            setup_msg: String::new(),
            setup_tried: false,
            show_pw1: false,
            show_pw2: false,
            unlock_pw: String::new(),
            unlock_msg: String::new(),
            unlock_pw_err: String::new(),
            show_pw_unlock: false,
            focus_unlock_pw: true,
            projects: Vec::new(),
            selected: None,
            vault: None,
            view: View::Project,
            status: String::new(),
            status_kind: Status::Neutral,
            confirm: Confirm::None,
            dialog_focus: false,
            roster: Roster::default(),
            sel_class: None,
            new_class: String::new(),
            rename_class: None,
            rename_focus: false,
            cf_first: String::new(),
            cf_last: String::new(),
            cf_email: String::new(),
            cf_matr: String::new(),
            promote_name: String::new(),
            new_term: String::new(),
            pf_first: String::new(),
            pf_last: String::new(),
            pf_email: String::new(),
            pf_matr: String::new(),
            delim: ';',
            show_persons: false,
            docs: Vec::new(),
            run_label: String::new(),
            export_outcome: None,
            review: None,
            back_docs: Vec::new(),
            return_outcome: None,
            paste_into: None,
            clipboard_files: read_clipboard_files,
            open_path: project_view::open_in_file_manager,
        }
    }

    fn enter_main(&mut self, store: VaultStore) {
        self.projects = store.list_projects().unwrap_or_default();
        match store.load_roster() {
            Ok(roster) => self.roster = roster,
            Err(e) => self.set_status(Status::Error, format!("Klassen nicht lesbar: {e}")),
        }
        self.sel_class = self.roster.classes.first().map(|c| c.id);
        self.store = Some(store);
        self.screen = Screen::Main;
        if let Some(id) = self.projects.first().map(|p| p.id) {
            self.select_project(id);
        }
    }

    fn select_project(&mut self, id: Uuid) {
        if self.selected != Some(id) {
            // Listen und Ergebnisse gehören zum Projekt und wandern nicht mit.
            self.docs.clear();
            self.back_docs.clear();
            self.export_outcome = None;
            self.return_outcome = None;
            self.review = None;
            self.run_label.clear();
        }
        self.selected = Some(id);
        self.vault = self.store.as_ref().and_then(|s| s.load_project(id).ok());
        self.sync_current_project();
        self.rescan();
    }

    /// Legt den Projektordner fest (None = entfernen) und speichert das Projekt.
    fn set_project_folder(&mut self, folder: Option<PathBuf>) {
        let (Some(store), Some(mut vault)) = (self.store.clone(), self.vault.clone()) else { return };
        vault.folder = folder;
        if let Err(e) = store.save_project(&vault) {
            self.set_status(Status::Error, format!("Speichern fehlgeschlagen: {e}"));
            return;
        }
        let shown = vault.folder.as_deref().map(widgets::display_path);
        self.vault = Some(vault);
        self.docs.clear();
        self.back_docs.clear();
        self.rescan();
        match shown {
            Some(dir) => self.set_status(Status::Success, format!("Projektordner: {dir} — {} Prüfungen gefunden.", self.docs.len())),
            None => self.set_status(Status::Neutral, "Projektordner entfernt."),
        }
    }

    /// Übernimmt Änderungen aus den verknüpften Klassen ins geöffnete Projekt.
    fn sync_current_project(&mut self) {
        let (Some(store), Some(mut vault)) = (self.store.clone(), self.vault.clone()) else { return };
        if vault.sync_with_roster(&self.roster) {
            match store.save_project(&vault) {
                Ok(()) => self.vault = Some(vault),
                Err(e) => self.set_status(Status::Error, format!("Speichern fehlgeschlagen: {e}")),
            }
        }
    }

    /// Speichert die Klassen und gleicht das geöffnete Projekt ab. false bei Fehler.
    fn roster_changed(&mut self) -> bool {
        if let Some(store) = self.store.clone() {
            if let Err(e) = store.save_roster(&self.roster) {
                self.set_status(Status::Error, format!("Klassen speichern fehlgeschlagen: {e}"));
                return false;
            }
        }
        self.sync_current_project();
        true
    }

    fn set_status(&mut self, kind: Status, text: impl Into<String>) {
        self.status_kind = kind;
        self.status = text.into();
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        if self.logo_light.is_none() {
            self.logo_light = Some(png_texture(ctx, "nema-icon-light", include_bytes!("../../packaging/nema-icon-light.png")));
        }
        if self.logo_dark.is_none() {
            self.logo_dark = Some(png_texture(ctx, "nema-icon-dark", include_bytes!("../../packaging/nema-icon-dark.png")));
        }
    }

    fn logo(&self) -> Option<egui::TextureId> {
        let tex = if self.mode == Mode::Dark { &self.logo_dark } else { &self.logo_light };
        tex.as_ref().map(|t| t.id())
    }

    /// Ein Frame der Oberfläche (unabhängig von eframe, damit headless testbar).
    pub fn ui(&mut self, ctx: &egui::Context) {
        if !self.fonts_ready {
            // Fonts werden erst im nächsten Frame aktiv: bis dahin nichts zeichnen.
            theme::install_fonts(ctx);
            self.fonts_ready = true;
            ctx.request_repaint();
            return;
        }
        let mode = self.mode_override.unwrap_or_else(|| theme::system_mode(ctx));
        if self.applied_mode != Some(mode) {
            theme::apply(ctx, mode);
            self.applied_mode = Some(mode);
        }
        self.mode = mode;
        self.ensure_textures(ctx);
        match self.screen {
            Screen::Setup => self.ui_setup(ctx),
            Screen::Unlock => self.ui_unlock(ctx),
            Screen::Main => self.ui_main(ctx),
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui(ctx);
    }
}

// ---------------------------------------------------------------- Setup & Unlock

/// Zentrierte Spalte (440 px) wie in den Screens.
fn centered_column(ctx: &egui::Context, p: &Palette, add_contents: impl FnOnce(&mut Ui)) {
    egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg)).show(ctx, |ui| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let w = 440.0_f32.min(ui.available_width() - 32.0);
            let side = ((ui.available_width() - w) / 2.0).max(0.0);
            ui.add_space(32.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(side);
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    add_contents(ui);
                });
            });
            ui.add_space(32.0);
        });
    });
}

/// Eigene Scroll-Position je Ansicht.
fn view_salt(view: View) -> &'static str {
    match view {
        View::Project => "view-project",
        View::Classes => "view-classes",
        View::Log => "view-log",
    }
}

fn logo_image(ui: &mut Ui, logo: Option<egui::TextureId>, size: f32) {
    if let Some(id) = logo {
        ui.vertical_centered(|ui| {
            ui.image((id, vec2(size, size)));
        });
    }
}

/// Radio-Optionskarte im Setup (`.nm-opt`).
fn option_card(ui: &mut Ui, p: &Palette, selected: bool, enabled: bool, title: &str, tag: Option<&str>, desc: &str) -> bool {
    let w = ui.available_width();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 66.0), sense);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, enabled, selected, title));
    let radius = CornerRadius::same(theme::RADIUS_LG);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("hover"), enabled && resp.hovered() && !selected, theme::HOVER_SECONDS);
    let fill = if enabled { theme::mix(p.surface, p.hover, t) } else { p.sunken };
    let stroke = if selected && enabled {
        Stroke::new(2.0_f32, p.text)
    } else if enabled {
        Stroke::new(1.0_f32, p.border_input)
    } else {
        Stroke::new(1.0_f32, p.border)
    };
    let painter = ui.painter();
    painter.rect(rect, radius, fill, stroke, StrokeKind::Inside);

    // Radio
    let c = pos2(rect.left() + 12.0 + 8.0, rect.top() + 12.0 + 11.0);
    let on = selected && enabled;
    painter.circle(c, 7.5, p.surface, Stroke::new(1.5_f32, if on { p.primary } else { p.border_input }));
    if on {
        painter.circle_filled(c, 4.0, p.primary);
    }

    // Titel, Tag, Beschreibung
    let x = rect.left() + 12.0 + 16.0 + 12.0;
    let title_color = if enabled { p.text } else { p.muted };
    let g = painter.layout_no_wrap(title.to_owned(), widgets::semibold(15.0), title_color);
    let title_w = g.size().x;
    painter.galley(pos2(x, rect.top() + 12.0 + (22.0 - g.size().y) / 2.0), g, title_color);
    if let Some(tag) = tag {
        let tg = painter.layout_no_wrap(tag.to_owned(), widgets::medium(12.0), p.text);
        let tr = Rect::from_min_size(pos2(x + title_w + 8.0, rect.top() + 13.0), vec2(tg.size().x + 16.0, 20.0));
        painter.rect(tr, CornerRadius::same(10), p.sunken, Stroke::new(1.0_f32, p.border), StrokeKind::Inside);
        painter.galley(tr.center() - tg.size() / 2.0, tg, p.text);
    }
    let dg = painter.layout_no_wrap(desc.to_owned(), widgets::body(13.0), p.muted);
    painter
        .with_clip_rect(rect.shrink(8.0))
        .galley(pos2(x, rect.top() + 12.0 + 22.0 + (18.0 - dg.size().y) / 2.0), dg, p.muted);

    if resp.has_focus() {
        widgets::focus_ring(ui, p, rect, theme::RADIUS_LG);
    }
    let clicked = resp.clicked();
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    clicked
}

impl App {
    fn try_create_vault(&mut self) {
        self.setup_tried = true;
        self.setup_msg.clear();
        if self.setup_pw1.chars().count() < MIN_PW || self.setup_pw1 != self.setup_pw2 {
            return; // Fehler stehen inline an den Feldern
        }
        match VaultStore::init(&self.dir, self.setup_keychain, Some(self.setup_pw1.as_str())) {
            Ok(store) => self.enter_main(store),
            Err(e) => self.setup_msg = format!("Fehler: {e}"),
        }
    }

    fn ui_setup(&mut self, ctx: &egui::Context) {
        let p = theme::palette(self.mode);
        let logo = self.logo();
        let kc = self.keychain_ok;
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let mut submit = enter && ctx.memory(|m| m.focused().is_none());
        let location = format!("Speicherort: {}", widgets::display_path(&self.dir));

        centered_column(ctx, &p, |ui| {
            logo_image(ui, logo, 56.0);
            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                widgets::h1(ui, &p, "Verschlüsselten Tresor anlegen");
                widgets::lede(ui, &p, "Verschlüsselten Tresor für die Namenslisten anlegen. Alle Namen bleiben lokal und verschlüsselt auf diesem Gerät.");
            });
            ui.add_space(8.0);

            let kc_desc = if kc { "Der Tresor wird über das Betriebssystem entsperrt." } else { "Auf diesem Gerät nicht verfügbar." };
            if option_card(ui, &p, self.setup_keychain, kc, "OS-Schlüsselbund", kc.then_some("Empfohlen"), kc_desc) {
                self.setup_keychain = true;
            }
            if option_card(ui, &p, !self.setup_keychain, true, "Nur Backup-Passwort", None, "Das Passwort wird bei jedem Start verlangt.") {
                self.setup_keychain = false;
            }
            ui.add_space(8.0);

            let too_short = self.setup_tried && self.setup_pw1.chars().count() < MIN_PW;
            let mismatch = (self.setup_tried || !self.setup_pw2.is_empty()) && self.setup_pw1 != self.setup_pw2;
            ui.spacing_mut().item_spacing.y = 6.0;

            widgets::field_label(ui, &p, &format!("Backup-Passwort (min. {MIN_PW} Zeichen)"));
            let r1 = widgets::password_field(ui, &p, &mut self.setup_pw1, "", too_short, &mut self.show_pw1);
            if too_short {
                widgets::error_line(ui, &p, &format!("Das Passwort braucht mindestens {MIN_PW} Zeichen"));
            } else {
                widgets::help(ui, &p, "Fallback, falls der Schlüsselbund mal nicht verfügbar ist. Wer eine Kopie der Datei «key.meta» hat, kann ohne Begrenzung Passwörter ausprobieren: Wähle ein langes Passwort, das du nirgends sonst verwendest, z.B. vier zufällige Wörter.");
            }
            ui.add_space(6.0);

            widgets::field_label(ui, &p, "Passwort wiederholen");
            let r2 = widgets::password_field(ui, &p, &mut self.setup_pw2, "", mismatch, &mut self.show_pw2);
            if mismatch {
                widgets::error_line(ui, &p, "Passwörter stimmen nicht überein");
            }
            if (r1.lost_focus() || r2.lost_focus()) && enter {
                submit = true;
            }
            ui.add_space(10.0);

            if Button::primary("Tresor erstellen").icon(Icon::Lock).block().show(ui, &p).clicked() {
                submit = true;
            }
            if !self.setup_msg.is_empty() {
                ui.add_space(6.0);
                widgets::message(ui, &p, Msg::Error, &self.setup_msg);
            }
            ui.add_space(10.0);

            // Speicherort: Ordner-Icon + Mono-Pfad, zentriert
            let font = widgets::mono(13.0);
            let shown = widgets::elide_middle(ui.painter(), &location, &font, ui.available_width() - 24.0);
            let g = ui.painter().layout_no_wrap(shown, font, p.muted);
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            let x = rect.center().x - (22.0 + g.size().x) / 2.0;
            let ic = Rect::from_min_size(pos2(x, rect.center().y - 8.0), vec2(16.0, 16.0));
            widgets::paint_icon(ui.painter(), Icon::Folder, ic, p.muted, 1.5);
            ui.painter().galley(pos2(x + 22.0, rect.center().y - g.size().y / 2.0), g, p.muted);
        });

        if submit {
            self.try_create_vault();
        }
    }

    fn ui_unlock(&mut self, ctx: &egui::Context) {
        let p = theme::palette(self.mode);
        let logo = self.logo();
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let mut unlock_pw = enter && ctx.memory(|m| m.focused().is_none());
        let mut unlock_kc = false;

        centered_column(ctx, &p, |ui| {
            ui.add_space(24.0);
            logo_image(ui, logo, 64.0);
            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                widgets::h1(ui, &p, "Tresor entsperren");
                widgets::lede(ui, &p, "Alle Namen bleiben lokal und verschlüsselt auf diesem Gerät.");
            });
            ui.add_space(8.0);

            if Button::primary("Per OS-Schlüsselbund entsperren").icon(Icon::Lock).block().show(ui, &p).clicked() {
                unlock_kc = true;
            }
            if !self.unlock_msg.is_empty() {
                ui.add_space(4.0);
                widgets::message(ui, &p, Msg::Warning, &self.unlock_msg);
            }
            ui.add_space(4.0);
            widgets::divider(ui, &p, "oder Backup-Passwort");
            ui.add_space(4.0);

            ui.spacing_mut().item_spacing.y = 6.0;
            widgets::field_label(ui, &p, "Backup-Passwort");
            let has_err = !self.unlock_pw_err.is_empty();
            let r = widgets::password_field(ui, &p, &mut self.unlock_pw, "", has_err, &mut self.show_pw_unlock);
            if std::mem::take(&mut self.focus_unlock_pw) {
                r.request_focus();
            }
            if r.changed() {
                self.unlock_pw_err.clear();
            }
            if r.lost_focus() && enter {
                unlock_pw = true;
            }
            if !self.unlock_pw_err.is_empty() {
                widgets::error_line(ui, &p, &self.unlock_pw_err);
            }
            ui.add_space(6.0);
            if Button::secondary("Entsperren").block().show(ui, &p).clicked() {
                unlock_pw = true;
            }
        });

        if unlock_kc {
            match VaultStore::unlock(&self.dir) {
                Ok(store) => self.enter_main(store),
                Err(e) => {
                    self.unlock_msg = format!("Schlüsselbund nicht verfügbar ({e}) — bitte Backup-Passwort eingeben.");
                    self.focus_unlock_pw = true;
                }
            }
        }
        if unlock_pw && self.screen == Screen::Unlock {
            match VaultStore::unlock_with_password(&self.dir, &self.unlock_pw) {
                Ok(store) => self.enter_main(store),
                Err(e) => {
                    self.unlock_pw_err = format!("{e}");
                    self.focus_unlock_pw = true;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- Hauptfenster

impl App {
    fn ui_main(&mut self, ctx: &egui::Context) {
        let p = theme::palette(self.mode);
        let mode = self.mode;

        // Statusleiste unten (über die ganze Breite)
        let status_text = if self.status.is_empty() { "Bereit." } else { self.status.as_str() };
        widgets::status_bar(ctx, &p, if self.status.is_empty() { Status::Neutral } else { self.status_kind }, status_text);

        // Seitenleiste: Projekte, darunter Klassen und Protokoll
        egui::SidePanel::left("nema-projects")
            .exact_width(theme::SIDEBAR_WIDTH)
            .resizable(false)
            .frame(egui::Frame::new().fill(p.surface).inner_margin(Margin::same(16)))
            .show(ctx, |ui| self.ui_sidebar(ui, &p));

        // Inhalt
        let view = self.view;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg)).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt(view_salt(view)).auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin::same(24)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match view {
                        View::Project => self.ui_project(ui, &p, mode),
                        View::Classes => self.ui_classes(ui, &p, mode),
                        View::Log => self.ui_log(ui, &p),
                    }
                });
            });
        });

        // Bestätigungs-Dialoge
        if self.confirm != Confirm::None {
            let (title, body, action) = match self.confirm {
                Confirm::DeleteClass(id) => {
                    let (name, count) = self.roster.class(id).map(|c| (c.name.clone(), c.persons.len())).unwrap_or_default();
                    (
                        "Klasse löschen?",
                        format!("Die Klasse «{name}» mit {count} Lernenden wird gelöscht. In Projekten, die sie verwenden, bleiben die Lernenden als Einzelpersonen erhalten."),
                        "Klasse löschen",
                    )
                }
                _ => {
                    let (name, count) = self.vault.as_ref().map(|v| (v.name.clone(), v.persons.len())).unwrap_or_default();
                    (
                        "Projekt löschen?",
                        format!("Das Projekt «{name}» mit {count} Personen und ihren Codes wird gelöscht. Die Dateien im Projektordner bleiben, die Namen in älteren Exporten lassen sich danach aber nicht mehr zurückholen."),
                        "Projekt löschen",
                    )
                }
            };
            let focus = std::mem::take(&mut self.dialog_focus);
            match widgets::confirm_dialog(ctx, &p, mode, title, &body, action, focus) {
                Some(true) => match std::mem::replace(&mut self.confirm, Confirm::None) {
                    Confirm::DeleteProject => self.delete_selected_project(),
                    Confirm::DeleteClass(id) => self.delete_class(id),
                    Confirm::None => {}
                },
                Some(false) => self.confirm = Confirm::None,
                None => {}
            }
        }
    }

    fn ui_sidebar(&mut self, ui: &mut Ui, p: &Palette) {
        let mode_label = match self.store.as_ref().map(|s| s.mode()) {
            Some(KeyMode::Keychain) => "OS-Schlüsselbund",
            Some(KeyMode::Password) => "Backup-Passwort",
            None => "?",
        };
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.label(RichText::new("PROJEKTE").font(widgets::semibold(13.0)).color(p.muted).extra_letter_spacing(0.5));
        ui.add_space(4.0);

        // Fuss: Button 36 + 16 + Trenner 1 + 12 + 2 Einträge (38 + 4) + 12 + Pill 28
        const FOOTER_H: f32 = 36.0 + 16.0 + 1.0 + 12.0 + 2.0 * 42.0 + 12.0 + 28.0;
        let list_h = (ui.available_height() - FOOTER_H - 12.0).max(38.0);
        let mut to_select = None;
        egui::ScrollArea::vertical()
            .id_salt("projects")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.projects.is_empty() {
                    widgets::muted(ui, p, "Noch keine Projekte.");
                }
                for proj in &self.projects {
                    let active = self.view == View::Project && self.selected == Some(proj.id);
                    if widgets::project_item(ui, p, &proj.name, active).clicked() {
                        to_select = Some(proj.id);
                    }
                }
            });
        if let Some(id) = to_select {
            self.select_project(id);
            self.view = View::Project;
        }

        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(12.0);
        let create = Button::secondary("Neues Projekt…")
            .icon(Icon::Plus)
            .block()
            .show(ui, p)
            .on_hover_text("Ordner mit den Prüfungen wählen — er wird zum Projekt.")
            .clicked();
        if create {
            if let Some(folder) = rfd::FileDialog::new().set_title("Ordner mit den Prüfungen wählen").pick_folder() {
                self.create_project_in(folder);
            }
        }
        ui.add_space(16.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0_f32, p.border));
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        if widgets::project_item(ui, p, "Klassen & Begriffe", self.view == View::Classes).clicked() {
            self.view = View::Classes;
        }
        if widgets::project_item(ui, p, "Protokoll", self.view == View::Log).clicked() {
            self.view = View::Log;
        }
        ui.add_space(12.0);
        widgets::vault_pill(ui, p, mode_label);
    }

    /// Legt ein Projekt für `folder` an (Name = Ordnername) und öffnet es.
    /// Gibt es für den Ordner schon ein Projekt, wird dieses geöffnet.
    fn create_project_in(&mut self, folder: PathBuf) {
        let Some(store) = self.store.clone() else { return };
        let existing = self
            .projects
            .iter()
            .find(|m| store.load_project(m.id).ok().and_then(|v| v.folder).as_ref() == Some(&folder))
            .map(|m| m.id);
        if let Some(id) = existing {
            self.select_project(id);
            self.view = View::Project;
            self.set_status(Status::Neutral, "Für diesen Ordner gibt es schon ein Projekt — es ist jetzt geöffnet.");
            return;
        }
        let base = folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Projekt".into());
        let mut name = base.clone();
        let mut n = 2;
        while self.projects.iter().any(|m| m.name.eq_ignore_ascii_case(&name)) {
            name = format!("{base} ({n})");
            n += 1;
        }
        let result = store.create_project(&name).and_then(|mut v| {
            v.folder = Some(folder);
            store.save_project(&v).map(|_| v.id)
        });
        match result {
            Ok(id) => {
                self.projects = store.list_projects().unwrap_or_default();
                self.select_project(id);
                self.view = View::Project;
                self.show_persons = false;
                let hint = if self.roster.classes.is_empty() { "Als Nächstes eine Klasse anlegen." } else { "Als Nächstes die Klasse wählen." };
                self.set_status(Status::Success, format!("Projekt «{name}» angelegt, {} Prüfungen gefunden. {hint}", self.docs.len()));
            }
            Err(e) => self.set_status(Status::Error, format!("Fehler: {e}")),
        }
    }

    fn delete_selected_project(&mut self) {
        let (Some(id), Some(store)) = (self.selected, self.store.clone()) else { return };
        match store.delete_project(id) {
            Ok(()) => {
                self.projects = store.list_projects().unwrap_or_default();
                self.selected = None;
                self.vault = None;
                if let Some(id) = self.projects.first().map(|p| p.id) {
                    self.select_project(id);
                }
                self.set_status(Status::Success, "Projekt gelöscht. Die Dateien im Projektordner bleiben.");
            }
            Err(e) => self.set_status(Status::Error, format!("Löschen fehlgeschlagen: {e}")),
        }
    }

}

impl App {
    fn ui_log(&mut self, ui: &mut Ui, p: &Palette) {
        ui.spacing_mut().item_spacing.y = 2.0;
        widgets::h2(ui, p, "Nur Codes, nie Klarnamen");
        widgets::lede(ui, p, "Verschlüsselt gespeichert. Enthält nur Codes, Dateinamen ohne Namen und Zähler — keine Klarnamen.");
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(8.0);
        let Some(store) = self.store.clone() else {
            widgets::empty_state(ui, p, Icon::Lock, "Kein Tresor geladen.");
            return;
        };
        let run_list = match store.list_runs() {
            Ok(list) => list,
            Err(e) => {
                widgets::message(ui, p, Msg::Error, &format!("Protokoll nicht lesbar: {e}"));
                return;
            }
        };
        if run_list.is_empty() {
            widgets::empty_state(ui, p, Icon::File, "Noch keine Läufe protokolliert.");
            return;
        }
        // Standardbreite: Datum/Uhrzeit und Label/Projekt je zweizeilig, damit nichts mitten
        // im Wort umbricht. Ab ca. 1150 px Fensterbreite: alle Spalten einzeln wie im Screen.
        let compact = ui.available_width() < 880.0;
        let newest_first = |row: usize| &run_list[run_list.len() - 1 - row];
        let direction = |ui: &mut Ui, r: &runs::RunRecord| {
            let ic = if r.direction == runs::RunDirection::Anonymize { Icon::ArrowRight } else { Icon::ArrowLeft };
            widgets::tag(ui, p, Some(ic), r.direction.as_str());
        };
        let files = |r: &runs::RunRecord| r.entries.len().to_string();
        let replacements = |r: &runs::RunRecord| r.entries.iter().map(|e| e.replacements).sum::<usize>().to_string();
        let tokens = |r: &runs::RunRecord| {
            let t: Vec<&str> = r.entries.iter().flat_map(|e| e.replaced_tokens.iter().map(|s| s.as_str())).collect();
            t.join(", ")
        };
        let second_line = |ui: &mut Ui, text: String| {
            ui.add(egui::Label::new(RichText::new(text).font(widgets::body(13.0)).color(p.muted)).truncate());
        };
        if compact {
            let cols = [
                Col::fixed("Zeit", 100.0),
                Col::fixed("Richtung", 148.0),
                Col::flex("Label · Projekt", 1.6),
                Col::fixed("Dateien", 80.0).right(),
                Col::fixed("Ersetzungen", 108.0).right(),
                Col::flex("Tokens", 1.0),
            ];
            widgets::table(ui, p, &cols, run_list.len(), |ui, row, c| {
                let r = newest_first(row);
                match c {
                    0 => {
                        widgets::cell(ui, p, r.created_at.format("%d.%m.%Y").to_string());
                        second_line(ui, r.created_at.format("%H:%M").to_string());
                    }
                    1 => direction(ui, r),
                    2 => {
                        widgets::cell(ui, p, &r.label);
                        second_line(ui, r.project_name.clone());
                    }
                    3 => widgets::cell(ui, p, files(r)),
                    4 => widgets::cell(ui, p, replacements(r)),
                    _ => widgets::cell_mono(ui, p, tokens(r)),
                }
            });
        } else {
            let cols = [
                Col::fixed("Zeit", 140.0),
                Col::fixed("Richtung", 148.0),
                Col::flex("Label", 1.0),
                Col::flex("Projekt", 1.0),
                Col::fixed("Dateien", 80.0).right(),
                Col::fixed("Ersetzungen", 108.0).right(),
                Col::flex("Tokens", 1.0),
            ];
            widgets::table(ui, p, &cols, run_list.len(), |ui, row, c| {
                let r = newest_first(row);
                match c {
                    0 => widgets::cell(ui, p, r.created_at.format("%d.%m.%Y %H:%M").to_string()),
                    1 => direction(ui, r),
                    2 => widgets::cell_wrap(ui, p, &r.label),
                    3 => widgets::cell_wrap(ui, p, &r.project_name),
                    4 => widgets::cell(ui, p, files(r)),
                    5 => widgets::cell(ui, p, replacements(r)),
                    _ => widgets::cell_mono(ui, p, tokens(r)),
                }
            });
        }
    }
}

// ---------------------------------------------------------------- Helfer

/// Trennzeichen-Dropdown für den Listen-Import.
fn delim_combo(ui: &mut Ui, p: &Palette, delim: &mut char) {
    let label = if *delim == '\t' { "Tab".to_string() } else { delim.to_string() };
    egui::ComboBox::from_id_salt("delim")
        .width(64.0)
        .selected_text(RichText::new(label).font(widgets::body(14.0)).color(p.text))
        .show_ui(ui, |ui| {
            ui.selectable_value(delim, ';', ";");
            ui.selectable_value(delim, ',', ",");
            ui.selectable_value(delim, '\t', "Tab");
        });
}

/// Formular-Karte «Person hinzufügen»: Felder [Nachname, Vorname, E-Mail, Matrikel].
/// Rückgabe: true bei Klick auf «Hinzufügen» oder Enter in einem Feld.
fn person_form(ui: &mut Ui, p: &Palette, mode: Mode, values: [&mut String; 4]) -> bool {
    let mut add = false;
    theme::card(p, mode).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let gap = 12.0;
        let btn_w = 124.0;
        let fields_w = (ui.available_width() - btn_w - 4.0 * gap).max(200.0);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 60.0), Layout::left_to_right(Align::Max), |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let labels = [("Nachname", 1.0), ("Vorname", 1.0), ("E-Mail (optional)", 1.3), ("Matrikel (optional)", 1.0)];
            for (value, (label, weight)) in values.into_iter().zip(labels) {
                let w = (fields_w * weight / 4.3).floor();
                ui.allocate_ui_with_layout(vec2(w, 60.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(w);
                    ui.spacing_mut().item_spacing.y = 6.0;
                    widgets::field_label(ui, p, label);
                    if widgets::text_field(ui, p, value, "", false).lost_focus() && enter {
                        add = true;
                    }
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Max), |ui| {
                if Button::secondary("Hinzufügen").show(ui, p).clicked() {
                    add = true;
                }
            });
        });
    });
    add
}

/// Baut aus den Formularfeldern eine Person und leert sie. None, wenn kein Name eingegeben ist.
fn take_person(first: &mut String, last: &mut String, email: &mut String, matr: &mut String) -> Option<Person> {
    if first.trim().is_empty() && last.trim().is_empty() {
        return None;
    }
    let mut person = Person::new(first.trim(), last.trim());
    if !email.trim().is_empty() {
        person.emails.push(email.trim().to_string());
    }
    if !matr.trim().is_empty() {
        person.matriculation = Some(matr.trim().to_string());
    }
    first.clear();
    last.clear();
    email.clear();
    matr.clear();
    Some(person)
}

/// Alle unterstützten Dateien in `dir` samt Unterordnern, sortiert, und die
/// übrigen (für die Meldung «übersprungen»). Versteckte Einträge, Office-
/// Sperrdateien (`~$…`) und Symlinks fallen still weg, ebenso die Ordner in
/// `skip` (Nemas eigene Ausgaben) — ausser `dir` liegt selbst darin.
fn collect_documents(dir: &Path, skip: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let skip: &[PathBuf] = if skip.iter().any(|s| dir.starts_with(s)) { &[] } else { skip };
    let mut out = Vec::new();
    let mut skipped = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.starts_with("~$") || name.eq_ignore_ascii_case("Thumbs.db") || name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                if !skip.contains(&path) {
                    stack.push(path);
                }
            } else if ft.is_file() {
                if formats::is_supported(&path) {
                    out.push(path);
                } else {
                    skipped.push(path);
                }
            }
        }
    }
    out.sort();
    (out, skipped)
}

/// Datei-Dialog, der im nächstgelegenen existierenden Ordner von `start` öffnet.
fn dialog_at(start: Option<&Path>) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    match start.and_then(|s| s.ancestors().find(|a| a.is_dir())) {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    }
}

/// Pfade, die in diesem Frame per Drag & Drop oder Strg+V ankamen.
/// Eingefügt wird nur, wenn gerade kein Textfeld die Tastatur hat.
fn incoming_paths(ctx: &egui::Context) -> Vec<PathBuf> {
    let typing = ctx.wants_keyboard_input();
    ctx.input(|i| {
        let mut out: Vec<PathBuf> = i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect();
        if !typing {
            for event in &i.events {
                if let egui::Event::Paste(text) = event {
                    out.extend(paths_from_clipboard(text));
                }
            }
        }
        out
    })
}

/// Im Dateimanager kopierte Dateien aus dem Text der Zwischenablage: eine Zeile
/// je Datei, als Pfad oder `file://`-URL (Dolphin, Nautilus …). Nur Existierendes.
fn paths_from_clipboard(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter_map(|line| {
            let path = match line.strip_prefix("file://") {
                Some(rest) => {
                    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
                    // file:///C:/… → C:/…
                    #[cfg(windows)]
                    let rest = rest.strip_prefix('/').filter(|r| r.get(1..2) == Some(":")).unwrap_or(rest);
                    PathBuf::from(percent_decode(rest)?)
                }
                None => PathBuf::from(line),
            };
            (path.is_absolute() && path.exists()).then_some(path)
        })
        .collect()
}

/// Im Dateimanager kopierte Dateien aus der Zwischenablage. Dolphin legt nur
/// `text/uri-list` ab, das egui nicht liest (Strg+V kommt dann gar nicht an);
/// Nautilus u.a. legen Pfade als Text ab.
fn read_clipboard_files() -> Result<Vec<PathBuf>, String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    let files: Vec<PathBuf> = clipboard.get().file_list().unwrap_or_default().into_iter().filter(|p| p.exists()).collect();
    if !files.is_empty() {
        return Ok(files);
    }
    Ok(clipboard.get_text().map(|t| paths_from_clipboard(&t)).unwrap_or_default())
}

/// `%20` → ` ` usw.; None bei kaputter Kodierung.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Button «Einfügen»: übernimmt im Dateimanager kopierte Dateien/Ordner.
fn paste_button(ui: &mut Ui, p: &Palette) -> bool {
    Button::secondary("Einfügen")
        .small()
        .show(ui, p)
        .on_hover_text("Im Dateimanager kopierte Dateien oder Ordner übernehmen (dort Strg+C)")
        .clicked()
}

/// Kontext in Mono, der Treffer hervorgehoben (`.nm-mark`).
fn context_cell(ui: &mut Ui, p: &Palette, context: &str, matched: &str) {
    let font = widgets::mono(13.0);
    let plain = |ui: &mut Ui, s: &str| {
        if !s.is_empty() {
            ui.label(RichText::new(s).font(font.clone()).color(p.text));
        }
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        match (!matched.is_empty()).then(|| context.find(matched)).flatten() {
            Some(idx) => {
                plain(ui, &context[..idx]);
                let g = ui.painter().layout_no_wrap(matched.to_owned(), font.clone(), p.warning_text);
                let (rect, _) = ui.allocate_exact_size(vec2(g.size().x + 6.0, 20.0), Sense::hover());
                ui.painter().rect(
                    rect.shrink2(vec2(1.0, 0.0)),
                    CornerRadius::same(2),
                    p.warning_bg,
                    Stroke::new(1.0_f32, p.warning),
                    StrokeKind::Inside,
                );
                ui.painter().galley(rect.center() - g.size() / 2.0, g, p.warning_text);
                plain(ui, &context[idx + matched.len()..]);
            }
            None => plain(ui, context),
        }
    });
}

/// Mindestlänge für ein neues Backup-Passwort
const MIN_PW: usize = nema_core::store::MIN_PASSWORD_CHARS;

const NO_PERSON_WARNING: &str = "ACHTUNG: keine Person aus dem Projekt erkannt — fehlt sie in der Klassenliste oder ist ihr Name dort anders geschrieben? Datei nicht weitergeben, bevor das geklärt ist.";

#[cfg(test)]
mod shots;

#[cfg(test)]
mod tests {
    use super::{collect_documents, paths_from_clipboard, percent_decode};

    #[test]
    fn collect_documents_walks_subfolders_and_filters() {
        let dir = std::env::temp_dir().join(format!("nema-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["a", "b/c", ".hidden"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        for f in ["z.pdf", "a/x.docx", "b/c/y.PDF", "a/notiz.txt", "a/alt.doc", "a/~$x.docx", ".hidden/geheim.pdf", "b/.versteckt.docx"] {
            std::fs::write(dir.join(f), b"").unwrap();
        }
        let (docs, skipped) = collect_documents(&dir, &[]);
        let found: Vec<String> = docs
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(found, ["a/notiz.txt", "a/x.docx", "b/c/y.PDF", "z.pdf"]);
        assert_eq!(skipped, [dir.join("a/alt.doc")]);

        // Ausgabeordner werden übersprungen — ausser man sammelt direkt darin
        let skip = [dir.join("b")];
        assert_eq!(collect_documents(&dir, &skip).0.len(), 3);
        assert_eq!(collect_documents(&dir.join("b"), &skip).0.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clipboard_paths() {
        assert_eq!(percent_decode("/a%20b/%C3%BC").as_deref(), Some("/a b/ü"));
        assert_eq!(percent_decode("/kaputt%2"), None);

        let dir = std::env::temp_dir().join(format!("nema-clip {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Prüfung.pdf");
        std::fs::write(&file, b"").unwrap();
        let url = format!("file://{}", file.display()).replace(' ', "%20").replace('ü', "%C3%BC");
        let text = format!("{url}\r\n{}\n\nkein Pfad\n/gibt/es/nicht.pdf\nrelativ.pdf", dir.display());
        assert_eq!(paths_from_clipboard(&text), vec![file.clone(), dir.clone()]);
        assert!(paths_from_clipboard("Hallo Welt").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Liest die echte Zwischenablage (vorher im Dateimanager Dateien kopieren).
    /// Gibt nur Anzahl und Endungen aus, nie Dateinamen.
    #[test]
    #[ignore = "liest die echte Zwischenablage"]
    fn echte_zwischenablage() {
        let files = super::read_clipboard_files().expect("Zwischenablage");
        let exts: Vec<String> = files
            .iter()
            .map(|f| if f.is_dir() { "Ordner".into() } else { f.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default() })
            .collect();
        println!("ZWISCHENABLAGE: {} Einträge: {exts:?}", files.len());
    }
}
