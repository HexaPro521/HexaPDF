//! The window: all pages next to each other, or one page to put something on.

#[cfg(not(target_arch = "wasm32"))]
use crate::recovery::Recovery;
#[cfg(target_arch = "wasm32")]
use crate::web::Recovery;
use crate::app::{App, Dialog, Words, For, INKS, Next, SHADES, Tool, View, count};
use crate::forms::Ask;
use crate::draw::{Drawer, Key as Pic};
use crate::mark::{BASE, FAINT, Kind, LINE, Mark, P, turned, turned_size, unturned, width};
use eframe::egui::{self, Align2, Button, Color32, FontId, Frame, Id, Key, KeyboardShortcut, Margin, Modal, Modifiers, Painter, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, ViewportCommand, pos2, vec2};
use hexa_ui::{PDF, Palette, primary};
use std::collections::HashMap;

/// The name of the font of text on pages.
const PAGE: &str = "page";
/// How wide the small pages are drawn.
const SMALL: u32 = 260;

/// Pages that were drawn.
struct Shelf {
    drawer: Drawer,
    /// None: it cannot be drawn. The number says when it was last seen.
    done: HashMap<Pic, (Option<egui::TextureHandle>, u64)>,
    want: Vec<(Pic, usize)>,
    pictures: HashMap<u64, egui::TextureHandle>,
    frame: u64,
}
impl Shelf {
    /// The page at about this width, or what there is of it. Err: it cannot be drawn.
    fn page(&mut self, app: &App, p: &crate::pdf::Page, wide: u32) -> Result<Option<egui::TextureId>, ()> {
        let (id, old, _) = app.look(p.source);
        let key = (id, p.page, wide);
        if let Some((t, seen)) = self.done.get_mut(&key) {
            *seen = self.frame;
            return t.as_ref().map(|t| Some(t.id())).ok_or(());
        }
        self.want.push((key, p.source));
        let near = self.done.iter_mut().filter(|(k, _)| (k.0 == id || k.0 == old) && k.1 == p.page).min_by_key(|(k, _)| (k.0 != id, k.2.abs_diff(wide)));
        Ok(near.and_then(|(_, (t, seen))| {
            *seen = self.frame;
            t.as_ref().map(|t| t.id())
        }))
    }
    fn turn_over(&mut self, app: &App, ctx: &egui::Context) {
        while let Some((k, r)) = self.drawer.take() {
            let t = r.ok().map(|i| ctx.load_texture("page", egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i), egui::TextureOptions::LINEAR));
            self.done.insert(k, (t, self.frame));
        }
        if let Some((k, s)) = self.want.iter().find(|(k, _)| !self.done.contains_key(k)) {
            let (id, _, bytes) = app.look(*s);
            if id == k.0 {
                self.drawer.ask(*k, bytes);
            }
        }
        self.want.clear();
        // Large ones take much memory, so only a few stay.
        for (large, most) in [(true, 5), (false, 300)] {
            let mut old: Vec<(u64, Pic)> = self.done.iter().filter(|(k, _)| (k.2 > SMALL) == large).map(|(k, v)| (v.1, *k)).collect();
            if old.len() > most {
                old.sort_unstable();
                let n = old.len() - most;
                old.iter().take(n).filter(|o| o.0 < self.frame).for_each(|o| drop(self.done.remove(&o.1)));
            }
        }
        self.frame += 1;
    }
}

/// What the pointer is doing on the page.
#[derive(Clone, PartialEq)]
enum Drag {
    Pan,
    Shift(P),
    /// The corner that stays, and where the pointer was.
    Scale(P, P),
    New(Mark),
    /// Two fingers were down: wait until they are gone.
    Rest,
}

pub struct Gui {
    pub app: App,
    shelf: Shelf,
    title: String,
    dark: Option<Option<bool>>,
    zoom: f32,
    pan: Vec2,
    drag: Option<Drag>,
    /// Pages that are carried to another place, and where they would go.
    carry: Option<usize>,
}

fn pal(ctx: &egui::Context) -> Palette {
    Palette::new(&PDF, ctx.global_style().visuals.dark_mode)
}
fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}
fn keys_text(t: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    let mac = crate::web::on_mac();
    #[cfg(not(target_arch = "wasm32"))]
    let mac = cfg!(target_os = "macos");
    if mac { t.replace("Ctrl", "Cmd") } else { t.into() }
}

impl Gui {
    pub fn new(cc: &eframe::CreationContext, app: App) -> Gui {
        let ctx = &cc.egui_ctx;
        // The window may use the font of the system, but text on pages looks as it will in the file.
        let mut fonts = hexa_ui::fonts();
        fonts.font_data.insert(PAGE.into(), std::sync::Arc::new(egui::FontData::from_static(crate::mark::FONT)));
        fonts.families.insert(egui::FontFamily::Name(PAGE.into()), vec![PAGE.into()]);
        ctx.set_fonts(fonts);
        hexa_ui::install(ctx, &PDF);
        hexa_ui::motion(ctx, app.animated());
        let shelf = Shelf { drawer: Drawer::new(ctx), done: HashMap::new(), want: vec![], pictures: HashMap::new(), frame: 0 };
        Gui { app, shelf, title: String::new(), dark: None, zoom: 1.0, pan: Vec2::ZERO, drag: None, carry: None }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let app = &mut self.app;
        app.now = ctx.input(|i| i.time);
        let on = app.animated();
        if (ctx.global_style().animation_time > 0.0) != on {
            hexa_ui::motion(&ctx, on);
        }
        if self.dark != Some(app.settings.dark) {
            self.dark = Some(app.settings.dark);
            ctx.set_theme(match app.settings.dark {
                None => egui::ThemePreference::System,
                Some(true) => egui::ThemePreference::Dark,
                Some(false) => egui::ThemePreference::Light,
            });
        }
        if ctx.input(|i| i.viewport().close_requested()) && !app.quit {
            app.drop_empty();
            if app.dirty() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                app.guard(Next::Quit);
            } else {
                app.quit = true;
            }
        }
        #[cfg(target_arch = "wasm32")]
        crate::web::update(app, &ctx);
        #[cfg(not(target_arch = "wasm32"))]
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            let what = if app.pages.is_empty() { For::Open } else { For::Add };
            app.read(f.path(), what);
        }
        if let Some((_, end)) = &app.toast {
            let left = (*end - app.now) as f32;
            if left < 0.0 { app.toast = None } else { ctx.request_repaint_after_secs(left + 0.05) }
        }
        if app.dialog == Dialog::None && !egui::Popup::is_any_open(&ctx) {
            self.keys(&ctx);
        }

        let p = pal(&ctx);
        let bar = |x: i8, y: i8| Frame::new().inner_margin(Margin::symmetric(x, y)).fill(p.panel);
        hexa_ui::follow_touch(&ctx);
        hexa_ui::strip(ui, &PDF);
        Panel::top("menu").frame(bar(6, 2)).show(ui, |ui| hexa_ui::swipe(ui, "menu", |ui| self.menu(ui)));
        if self.app.pages.is_empty() {
            egui::CentralPanel::default().frame(Frame::new().fill(p.bg)).show(ui, |ui| self.start(ui, p));
        } else {
            let mut view = self.app.view();
            let names = [(View::Pages, "All pages"), (View::Edit, "Edit page")];
            if hexa_ui::narrow(&ctx) {
                Panel::bottom("views").frame(bar(4, 0)).show(ui, |ui| hexa_ui::pages(ui, &mut view, &names));
            } else {
                Panel::top("views").frame(bar(6, 0)).show(ui, |ui| {
                    let left = (ui.available_width() - 300.0) / 2.0;
                    ui.horizontal(|ui| {
                        ui.add_space(left);
                        ui.allocate_ui(vec2(300.0, 40.0), |ui| hexa_ui::pages(ui, &mut view, &names));
                    });
                });
            }
            if view != self.app.view() {
                self.app.drop_empty();
                self.app.mark = None;
                if view == View::Edit {
                    // The first chosen page is the one that is meant.
                    let at = self.app.pages.iter().position(|p| self.app.chosen.contains(&p.id)).unwrap_or(self.app.at);
                    self.open_page(at);
                } else {
                    self.app.view = Some(view);
                    self.app.chosen = self.app.pages.get(self.app.at).map(|p| p.id).into_iter().collect();
                }
            }
            if let Some((t, _)) = &self.app.toast {
                Panel::bottom("said").frame(bar(10, 5)).show(ui, |ui| ui.label(t));
            }
            match self.app.view() {
                View::Pages => {
                    Panel::bottom("tools").frame(bar(6, 5)).show(ui, |ui| hexa_ui::swipe(ui, "tools", |ui| self.page_tools(ui)));
                    egui::CentralPanel::default().frame(Frame::new().fill(p.bg)).show(ui, |ui| self.grid(ui, p));
                }
                View::Edit => {
                    Panel::bottom("tools").frame(bar(6, 5)).show(ui, |ui| self.mark_tools(ui));
                    Panel::top("where").frame(bar(6, 4)).show(ui, |ui| hexa_ui::swipe(ui, "where", |ui| self.where_bar(ui)));
                    egui::CentralPanel::default().frame(Frame::new().fill(p.bg)).show(ui, |ui| self.page(ui, p));
                }
            }
        }
        self.dialogs(&ctx);

        let app = &mut self.app;
        #[cfg(target_arch = "wasm32")]
        crate::web::can_go_back(app.dialog != Dialog::None || app.view() == View::Edit || !app.chosen.is_empty() || egui::Popup::is_any_open(&ctx));
        if !ctx.input(|i| i.pointer.any_down()) && !ctx.text_edit_focused() {
            app.commit();
            app.autosave();
        }
        if app.dirty() && app.recovery.is_some() {
            ctx.request_repaint_after_secs(5.0);
        }
        app.store_settings();
        #[cfg(target_arch = "wasm32")]
        if let Some(what) = app.pick.take() {
            crate::web::pick(&ctx, what);
        }
        if !app.refresh() {
            ctx.request_repaint_after_secs(0.1);
        }
        self.shelf.turn_over(app, &ctx);
        let t = app.title();
        if t != self.title {
            #[cfg(target_arch = "wasm32")]
            crate::web::state(&t, app.dirty());
            ctx.send_viewport_cmd(ViewportCommand::Title(t.clone()));
            self.title = t;
        }
        if app.quit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn open_page(&mut self, at: usize) {
        self.app.drop_empty();
        self.app.edit(at);
        (self.zoom, self.pan, self.drag) = (1.0, Vec2::ZERO, None);
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        let (none, ctrl, shift) = (Modifiers::NONE, Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::SHIFT);
        let app = &mut self.app;
        if hit(shift, Key::S) {
            app.save(true);
        }
        if hit(ctrl, Key::S) {
            app.save(false);
        }
        if hit(ctrl, Key::O) {
            app.guard(Next::Ask);
        }
        if hit(none, Key::F1) {
            app.dialog = Dialog::Help;
        }
        if app.view() == View::Edit && app.field.is_some() {
            if hit(Modifiers::SHIFT, Key::Tab) {
                app.next_field(true);
            } else if hit(none, Key::Tab) {
                app.next_field(false);
            }
        }
        if ctx.text_edit_focused() {
            return;
        }
        if app.view() == View::Edit && app.field.is_some() && ctx.memory(|m| m.focused().is_none()) && hit(none, Key::Space) {
            app.flip();
        }
        if hit(shift, Key::Z) || hit(ctrl, Key::Y) {
            app.step(false);
        }
        if hit(ctrl, Key::Z) {
            app.step(true);
        }
        let last = app.pages.len().saturating_sub(1);
        match app.view() {
            View::Pages => {
                if hit(ctrl, Key::A) {
                    app.choose_all();
                }
                if hit(ctrl, Key::D) {
                    app.duplicate();
                }
                if hit(none, Key::Delete) {
                    app.delete();
                }
                if hit(Modifiers::ALT, Key::ArrowLeft) {
                    app.nudge(false);
                }
                if hit(Modifiers::ALT, Key::ArrowRight) {
                    app.nudge(true);
                }
                if hit(none, Key::Escape) {
                    app.chosen.clear();
                }
                if hit(none, Key::Enter) && let Some(at) = app.pages.iter().position(|p| app.chosen.contains(&p.id)) {
                    self.open_page(at);
                }
            }
            View::Edit => {
                if hit(none, Key::Delete) || hit(none, Key::Backspace) {
                    app.remove_mark();
                }
                if hit(none, Key::Escape) {
                    if app.mark.is_some() || app.field.is_some() || app.tool() != Tool::Move {
                        (app.mark, app.field, app.tool) = (None, None, Some(Tool::Move));
                    } else {
                        app.view = Some(View::Pages);
                    }
                }
                let at = app.at;
                if hit(none, Key::PageDown) && at < last {
                    self.open_page(at + 1);
                } else if hit(none, Key::PageUp) && at > 0 {
                    self.open_page(at - 1);
                }
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        fn item(ui: &mut Ui, on: bool, name: &str, keys: &str) -> bool {
            ui.add_enabled(on, Button::new(name).shortcut_text(keys_text(keys))).clicked()
        }
        let app = &mut self.app;
        let any = !app.pages.is_empty();
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if item(ui, true, "Open…", "Ctrl+O") {
                    app.guard(Next::Ask);
                }
                if item(ui, true, "Add files…", "") {
                    app.ask(For::Add);
                }
                if item(ui, true, "Add an empty page", "") {
                    app.add_empty();
                }
                ui.separator();
                if item(ui, any, "Save", "Ctrl+S") {
                    app.save(false);
                }
                if item(ui, any, "Save as…", "Ctrl+Shift+S") {
                    app.save(true);
                }
                if item(ui, any && !app.chosen.is_empty(), "Save chosen pages as…", "") {
                    app.save_chosen();
                }
                if item(ui, app.pages.len() > 1, "Split into files…", "") {
                    app.dialog = Dialog::Split(1);
                }
                if cfg!(not(target_arch = "wasm32")) {
                    ui.separator();
                    if item(ui, true, "Quit", "") {
                        app.guard(Next::Quit);
                    }
                }
            });
            ui.menu_button("Edit", |ui| {
                if item(ui, app.can_undo(), "Undo", "Ctrl+Z") {
                    app.step(true);
                }
                if item(ui, app.can_redo(), "Redo", "Ctrl+Y") {
                    app.step(false);
                }
                ui.separator();
                if item(ui, any && app.view() == View::Pages, "Choose all pages", "Ctrl+A") {
                    app.choose_all();
                }
                ui.separator();
                if item(ui, any, "Page numbers…", "") {
                    app.dialog = Dialog::Words(Words::numbers());
                }
                if item(ui, any, "Words across the pages…", "") {
                    app.dialog = Dialog::Words(Words::across());
                }
            });
            ui.menu_button("View", |ui| {
                ui.menu_button("Theme", |ui| {
                    for (name, v) in [("Dark", Some(true)), ("Light", Some(false)), ("Like the system", None)] {
                        ui.radio_value(&mut app.settings.dark, v, name);
                    }
                });
                let mut on = app.animated();
                if ui.checkbox(&mut on, "Animations").changed() {
                    app.settings.motion = Some(on);
                }
            });
            if ui.button("Help").clicked() {
                app.dialog = Dialog::Help;
            }
        });
    }

    fn start(&mut self, ui: &mut Ui, p: Palette) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.28);
            ui.heading("Change a PDF file");
            ui.label(RichText::new("Join, sort and turn pages. Write, sign, highlight and black out.").color(p.dim));
            ui.add_space(14.0);
            if hexa_ui::primary_sized(ui, &PDF, "Open a PDF or picture", vec2(200.0, 38.0)).clicked() {
                self.app.guard(Next::Ask);
            }
            ui.add_space(4.0);
            if ui.add(Button::new("Join several files").min_size(vec2(200.0, 32.0))).clicked() {
                self.app.ask(For::Add);
            }
            ui.add_space(14.0);
            ui.label(RichText::new("Your files stay on this device.").color(p.dim).small());
        });
    }

    // ---------- all pages ----------
    fn page_tools(&mut self, ui: &mut Ui) {
        let app = &mut self.app;
        if primary(ui, &PDF, "Save").clicked() {
            app.save(false);
        }
        if ui.button("Add files").clicked() {
            app.ask(For::Add);
        }
        ui.separator();
        let some = !app.chosen.is_empty();
        if !some {
            if ui.button("Choose all").clicked() {
                app.choose_all();
            }
            ui.label(RichText::new(format!("Choose pages to change them. Open one with a double {}.", if hexa_ui::touched(ui.ctx()) { "tap" } else { "click" })).weak());
            return;
        }
        ui.label(RichText::new(format!("{} chosen", count(app.chosen.len()))).weak());
        if ui.button("Turn left").clicked() {
            app.turn(3);
        }
        if ui.button("Turn right").clicked() {
            app.turn(1);
        }
        if ui.button("Earlier").clicked() {
            app.nudge(false);
        }
        if ui.button("Later").clicked() {
            app.nudge(true);
        }
        if ui.button("Copy").clicked() {
            app.duplicate();
        }
        if ui.button("Delete").clicked() {
            app.delete();
        }
        if ui.button("Save these").clicked() {
            app.save_chosen();
        }
        if ui.button("Choose none").clicked() {
            app.chosen.clear();
        }
    }

    fn grid(&mut self, ui: &mut Ui, p: Palette) {
        let touch = hexa_ui::touched(ui.ctx());
        let mut open = None;
        ScrollArea::vertical().id_salt("grid").auto_shrink(false).show(ui, |ui| {
            let all = ui.available_width();
            let gap = 10.0;
            let n = ((all - gap) / (if hexa_ui::narrow(ui.ctx()) { 118.0 } else { 160.0 } + gap)).floor().max(2.0);
            let w = ((all - gap) / n - gap).min(190.0);
            let tile = vec2(w, w * 1.3 + 24.0);
            let left = (all - n * (w + gap) + gap) / 2.0;
            let rows = self.app.pages.len().div_ceil(n as usize);
            let (area, _) = ui.allocate_exact_size(vec2(all, rows as f32 * (tile.y + gap) + 2.0 * gap), Sense::hover());
            let place = |i: usize| Rect::from_min_size(area.min + vec2(left + (i % n as usize) as f32 * (w + gap), gap + (i / n as usize) as f32 * (tile.y + gap)), tile);
            for i in 0..self.app.pages.len() {
                let r = place(i);
                let pg = self.app.pages[i].clone();
                let on = self.app.chosen.contains(&pg.id);
                // Fingers scroll by dragging, so pages are carried with the mouse only.
                let resp = ui.interact(r, Id::unique(("page", pg.id)), if touch { Sense::click() } else { Sense::click_and_drag() });
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("Page {}", i + 1)));
                if resp.clicked() {
                    self.choose(i, touch, ui.input(|i| i.modifiers));
                }
                if resp.double_clicked() {
                    open = Some(i);
                }
                if resp.drag_started() && !self.app.chosen.contains(&pg.id) {
                    self.app.chosen = [pg.id].into();
                }
                if resp.dragged() && let Some(at) = ui.input(|i| i.pointer.latest_pos()) {
                    let k = (0..self.app.pages.len()).min_by(|a, b| place(*a).center().distance(at).total_cmp(&place(*b).center().distance(at))).unwrap_or(0);
                    self.carry = Some(if at.x > place(k).center().x { k + 1 } else { k });
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if resp.drag_stopped() && let Some(to) = self.carry.take() {
                    self.app.bring(to);
                }
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let paint = ui.painter();
                if on {
                    paint.rect(r, 8.0, p.select, Stroke::new(1.5, p.accent), StrokeKind::Inside);
                } else if resp.hovered() || resp.has_focus() {
                    paint.rect_filled(r, 8.0, p.panel);
                }
                let v = turned_size(self.app.sources[pg.source].sizes[pg.page], pg.turn);
                let k = ((tile.x - 16.0) / v[0]).min((tile.y - 36.0) / v[1]);
                let sheet = Rect::from_center_size(pos2(r.center().x, r.top() + 8.0 + (tile.y - 36.0) / 2.0), vec2(v[0], v[1]) * k);
                self.sheet(&ui.painter_at(r), &pg, sheet, SMALL, p);
                ui.painter().text(pos2(r.center().x, r.bottom() - 13.0), Align2::CENTER_CENTER, i + 1, FontId::proportional(12.5), if on { p.text } else { p.dim });
            }
            if let Some(to) = self.carry {
                let (r, x) = if to > 0 && to % n as usize == 0 || to >= self.app.pages.len() { (place(to - 1), 1.0) } else { (place(to), -1.0) };
                let x = if x > 0.0 { r.right() + gap / 2.0 } else { r.left() - gap / 2.0 };
                ui.painter().vline(x, r.y_range(), Stroke::new(3.0, p.accent));
            }
        });
        if let Some(i) = open {
            self.open_page(i);
        }
    }
    fn choose(&mut self, i: usize, touch: bool, m: Modifiers) {
        let app = &mut self.app;
        let id = app.pages[i].id;
        let from = app.last.and_then(|l| app.pages.iter().position(|p| p.id == l));
        if m.shift && let Some(f) = from {
            app.chosen = app.pages[f.min(i)..=f.max(i)].iter().map(|p| p.id).collect();
            return;
        }
        if touch || m.command {
            if !app.chosen.remove(&id) {
                app.chosen.insert(id);
            }
        } else {
            app.chosen = [id].into();
        }
        app.last = Some(id);
    }

    /// Draws a page with everything on it into a box of its shape.
    fn sheet(&mut self, paint: &Painter, pg: &crate::pdf::Page, r: Rect, wide: u32, p: Palette) {
        let size = self.app.sources[pg.source].sizes[pg.page];
        let k = r.width() / turned_size(size, pg.turn)[0];
        let at = |q: P| {
            let q = turned(q, size, pg.turn);
            r.min + vec2(q[0], q[1]) * k
        };
        paint.rect_filled(r, 0.0, Color32::WHITE);
        match self.shelf.page(&self.app, pg, wide) {
            Ok(Some(t)) => quad(paint, t, [[0.0, 0.0], [size[0], 0.0], size, [0.0, size[1]]].map(at)),
            Ok(None) => {}
            Err(()) => drop(paint.text(r.center(), Align2::CENTER_CENTER, "Cannot be drawn", FontId::proportional(12.0), Color32::DARK_RED)),
        }
        for m in pg.marks.iter() {
            self.mark(paint, m, size, pg.turn, k, &at);
        }
        paint.rect_stroke(r, 0.0, Stroke::new(1.0, p.line), StrokeKind::Outside);
    }

    fn mark(&mut self, paint: &Painter, m: &Mark, size: P, turn: u8, k: f32, at: &dyn Fn(P) -> Pos2) {
        let c = if m.faint { rgb(m.color).gamma_multiply(FAINT) } else { rgb(m.color) };
        let area = |a: P, b: P| Rect::from_two_pos(at(a), at(b));
        match &m.kind {
            Kind::Text { at: a, text, size: s } => {
                let start = turned(*a, size, m.turn);
                let angle = (turn as f32 - m.turn as f32) * std::f32::consts::FRAC_PI_2;
                for (i, line) in text.split('\n').enumerate().filter(|(_, l)| !l.trim().is_empty()) {
                    let base = at(unturned([start[0], start[1] + s * (BASE + LINE * i as f32)], size, m.turn));
                    // Exactly as wide as it will be in the file.
                    let lay = |px: f32| paint.layout_no_wrap(line.into(), FontId::new(px, egui::FontFamily::Name(PAGE.into())), c);
                    let first = lay(s * k);
                    let g = lay(s * k * (width(line, *s) * k / first.size().x.max(0.1)).clamp(0.5, 2.0));
                    let up = g.rows.first().and_then(|r| r.glyphs.first()).map_or(0.0, |g| g.pos.y);
                    let from = base - egui::emath::Rot2::from_angle(angle) * vec2(0.0, up);
                    paint.add(egui::epaint::TextShape::new(from, g, c).with_angle(angle));
                }
            }
            Kind::Ink { lines, width } => {
                for l in lines {
                    let l: Vec<Pos2> = l.iter().map(|p| at(*p)).collect();
                    // Round ends, as in the file.
                    for e in [l.first(), l.last()].into_iter().flatten() {
                        paint.circle_filled(*e, width * k / 2.0, c);
                    }
                    paint.add(Shape::line(l, Stroke::new(width * k, c)));
                }
            }
            Kind::Shade { a, b } => drop(paint.rect_filled(area(*a, *b), 0.0, c.gamma_multiply(0.65))),
            Kind::Frame { a, b, width } => drop(paint.rect_stroke(area(*a, *b), 0.0, Stroke::new(width * k, c), StrokeKind::Middle)),
            Kind::Black { a, b } => drop(paint.rect_filled(area(*a, *b), 0.0, Color32::BLACK)),
            Kind::Image { picture, .. } => {
                let t = self.shelf.pictures.entry(picture.id).or_insert_with(|| {
                    let i = &picture.rgba;
                    // Graphics systems have a largest size, and the screen is not larger than this anyway.
                    let small = (i.width().max(i.height()) > 1600).then(|| image::DynamicImage::ImageRgba8((**i).clone()).resize(1600, 1600, image::imageops::FilterType::Triangle).into_rgba8());
                    let i = small.as_ref().unwrap_or(i);
                    paint.ctx().load_texture("mark", egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i), egui::TextureOptions::LINEAR)
                });
                quad(paint, t.id(), m.corners(size).map(at));
            }
        }
    }

    // ---------- one page ----------
    fn where_bar(&mut self, ui: &mut Ui) {
        let (at, n) = (self.app.at, self.app.pages.len());
        if ui.add_enabled(at > 0, Button::new("Previous")).clicked() {
            self.open_page(at - 1);
        }
        ui.label(format!("{} of {n}", at + 1));
        if ui.add_enabled(at + 1 < n, Button::new("Next")).clicked() {
            self.open_page(at + 1);
        }
        ui.separator();
        if ui.button("−").on_hover_text("Smaller").clicked() {
            self.zoom /= 1.3;
        }
        if ui.button("Whole page").clicked() {
            (self.zoom, self.pan) = (1.0, Vec2::ZERO);
        }
        if ui.button("+").on_hover_text("Larger").clicked() {
            self.zoom *= 1.3;
        }
        ui.separator();
        if ui.button("Turn").clicked() && let Some(p) = self.app.pages.get_mut(at) {
            p.turn = (p.turn + 1) % 4;
        }
    }

    fn mark_tools(&mut self, ui: &mut Ui) {
        self.about_mark(ui);
        hexa_ui::swipe(ui, "marks", |ui| {
            let app = &mut self.app;
            if primary(ui, &PDF, "Save").clicked() {
                app.save(false);
            }
            ui.separator();
            if ui.button("Sign").clicked() {
                app.dialog = Dialog::Sign { lines: app.settings.signature.clone().unwrap_or_default(), keep: app.settings.signature.is_some() };
            }
            if ui.button("Picture").clicked() {
                app.ask(For::Picture);
            }
            ui.separator();
            for (t, name, tip) in [
                (Tool::Move, "Move", "Move and change what you put on the page"),
                (Tool::Write, "Write", "Click where the text goes"),
                (Tool::Pen, "Draw", "Draw by hand"),
                (Tool::Shade, "Highlight", "Drag over the words"),
                (Tool::Frame, "Box", "Drag to draw a box"),
                (Tool::Tick, "Tick", "Click to put a tick"),
                (Tool::Black, "Black out", "Drag over what nobody may see. When you save, it is removed from the file."),
            ] {
                if ui.selectable_label(app.tool() == t, name).on_hover_text(tip).clicked() {
                    app.drop_empty();
                    app.tool = Some(t);
                    (app.mark, app.field) = (None, None);
                }
            }
        });
    }

    /// What to write into the selected field of a form.
    fn about_field(&mut self, ui: &mut Ui) {
        let app = &mut self.app;
        let (Some((s, _)), Some(f)) = (app.field, app.field().cloned()) else { return };
        let now = app.value(s, &f);
        let label = if f.name.trim().is_empty() { "Field".to_string() } else { f.name.clone() };
        let focus = std::mem::take(&mut app.write);
        let write = |ui: &mut Ui, app: &mut App, lines: bool, most: usize| {
            let mut t = now.clone();
            let e = if lines { egui::TextEdit::multiline(&mut t).desired_rows(2) } else { egui::TextEdit::singleline(&mut t) };
            let e = if most > 0 { e.char_limit(most) } else { e };
            let r = ui.add(e.id_salt(("field", s, f.note)).desired_width(f32::INFINITY).hint_text("Write here"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &label));
            if focus {
                r.request_focus();
            }
            if r.changed() {
                app.fill(t);
            }
        };
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Next field").on_hover_text("Tab").clicked() {
                    app.next_field(false);
                }
                if ui.button("Previous field").on_hover_text("Shift+Tab").clicked() {
                    app.next_field(true);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.add(egui::Label::new(&label).truncate()));
            });
        });
        match &f.ask {
            Ask::Text { lines, most } => write(ui, app, *lines, *most),
            Ask::Tick | Ask::Radio => {
                let mut on = now == f.on;
                let was = on;
                if f.ask == Ask::Tick { ui.checkbox(&mut on, "Ticked") } else { ui.radio_value(&mut on, true, "Chosen") };
                if on != was {
                    app.flip();
                }
            }
            Ask::Choice { options, free, .. } => {
                if *free {
                    write(ui, app, false, 0);
                }
                let shown = options.iter().find(|o| o.0 == now).map_or(now.as_str(), |o| &o.1);
                let shown = if shown.trim().is_empty() { "Choose" } else { shown };
                egui::ComboBox::from_id_salt(("choice", s, f.note)).selected_text(shown).width(ui.available_width().min(320.0)).truncate().show_ui(ui, |ui| {
                    if ui.selectable_label(now.is_empty(), "Nothing").clicked() {
                        app.fill(String::new());
                    }
                    for (v, t) in options {
                        if ui.selectable_label(*v == now, if t.trim().is_empty() { "(empty)" } else { t }).clicked() {
                            app.fill(v.clone());
                        }
                    }
                });
            }
        }
        ui.add_space(3.0);
    }

    /// Colour, size and text of what is selected, or of what comes next.
    fn about_mark(&mut self, ui: &mut Ui) {
        // The field takes room from the page, which must not jump while something is dragged.
        let still = self.drag.is_none();
        if self.app.field.is_some() && self.app.mark.is_none() {
            return self.about_field(ui);
        }
        let app = &mut self.app;
        let m = app.selected().cloned();
        let kind = m.as_ref().map(|m| &m.kind);
        if let Some(Kind::Text { text, .. }) = kind && still {
            let mut t = text.clone();
            let r = ui.add(egui::TextEdit::multiline(&mut t).desired_rows(1).desired_width(f32::INFINITY).hint_text("Write here"));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Text"));
            if std::mem::take(&mut app.write) {
                r.request_focus();
            }
            if r.changed() {
                app.change(|m| {
                    if let Kind::Text { text, .. } = &mut m.kind {
                        *text = t;
                    }
                });
            }
            ui.add_space(3.0);
        }
        let tool = app.tool();
        let shade = matches!(kind, Some(Kind::Shade { .. })) || m.is_none() && tool == Tool::Shade;
        let colors = match kind {
            Some(Kind::Image { .. } | Kind::Black { .. }) => false,
            Some(_) => true,
            None => !matches!(tool, Tool::Move | Tool::Black),
        };
        let words = matches!(kind, Some(Kind::Text { .. })) || m.is_none() && tool == Tool::Write;
        let lines = matches!(kind, Some(Kind::Ink { .. } | Kind::Frame { .. })) || m.is_none() && matches!(tool, Tool::Pen | Tool::Frame);
        // This row is always there, also when it only says what to do.
        hexa_ui::swipe(ui, "about", |ui| {
            ui.set_min_height(ui.spacing().interact_size.y.max(24.0));
            if m.is_none() && tool == Tool::Move {
                ui.label(RichText::new(if app.fields().is_empty() { "Click something you put on the page to change it." } else { "Click a field to fill it in." }).weak());
                if !app.fields().is_empty() && ui.button("First field").clicked() {
                    app.field = None;
                    app.next_field(false);
                }
            }
            if colors {
                let now = m.as_ref().map_or(app.settings.color, |m| m.color);
                for (i, c) in if shade { &SHADES[..] } else { &INKS[..] }.iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(ui.spacing().interact_size.y.max(24.0)), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, now == *c, format!("Colour {}", i + 1)));
                    ui.painter().circle(r.center(), 9.0, rgb(*c), Stroke::new(1.0, ui.visuals().weak_text_color()));
                    if if m.is_none() && shade { i == 0 } else { now == *c } || resp.has_focus() {
                        ui.painter().circle_stroke(r.center(), 11.5, Stroke::new(1.5, ui.visuals().text_color()));
                    }
                    if resp.clicked() {
                        if !shade {
                            app.settings.color = *c;
                        }
                        app.change(|m| m.color = *c);
                    }
                }
            }
            if words {
                let mut s = match kind { Some(Kind::Text { size, .. }) => *size, _ => app.settings.size };
                if ui.add(egui::DragValue::new(&mut s).range(4.0..=400.0).speed(0.25).max_decimals(0).suffix(" pt")).on_hover_text("Size of the text").changed() {
                    app.settings.size = s;
                    app.change(|m| if let Kind::Text { size, .. } = &mut m.kind { *size = s });
                }
                for (name, by) in [("Smaller", 0.85), ("Larger", 1.18)] {
                    if ui.button(name).clicked() {
                        s = (s * by).round().clamp(4.0, 400.0);
                        app.settings.size = s;
                        app.change(|m| if let Kind::Text { size, .. } = &mut m.kind { *size = s });
                    }
                }
            }
            if lines {
                for (name, w) in [("Thin", 1.0), ("Medium", 2.0), ("Thick", 5.0)] {
                    let now = match kind { Some(Kind::Ink { width, .. } | Kind::Frame { width, .. }) => *width, _ => app.settings.width };
                    if ui.selectable_label(now == w, name).clicked() {
                        app.settings.width = w;
                        app.change(|m| if let Kind::Ink { width, .. } | Kind::Frame { width, .. } = &mut m.kind { *width = w });
                    }
                }
            }
            if m.is_none() && tool == Tool::Black {
                ui.label(RichText::new("The page becomes a picture when you save, so nothing stays under the box.").weak());
            }
            if m.is_some() && ui.button("Remove").clicked() {
                app.remove_mark();
            }
        });
        ui.add_space(3.0);
    }

    fn page(&mut self, ui: &mut Ui, p: Palette) {
        let (area, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "The page"));
        let Some(pg) = self.app.pages.get(self.app.at).cloned() else { return };
        let size = self.app.size();
        let v = turned_size(size, pg.turn);
        let fit = ((area.width() - 24.0) / v[0]).min((area.height() - 24.0) / v[1]).max(0.01);
        let before = self.zoom;

        // ---------- moving around ----------
        let fingers = ui.input(|i| i.multi_touch());
        let mut around = area.center();
        if let Some(t) = &fingers {
            self.zoom *= t.zoom_delta;
            self.pan += t.translation_delta;
            around = t.center_pos;
            self.drag = Some(Drag::Rest);
        } else if resp.hovered() {
            let (z, s, at) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), i.pointer.hover_pos()));
            self.pan += s;
            if z != 1.0 {
                self.zoom *= z;
                around = at.unwrap_or(around);
            }
        }
        self.zoom = self.zoom.clamp(0.5, 12.0);
        if self.zoom != before {
            // What is under the pointer stays there.
            let off = around - area.center() - self.pan;
            self.pan -= off * (self.zoom / before - 1.0);
        }
        let k = fit * self.zoom;
        let full = vec2(v[0], v[1]) * k;
        let room = ((full - area.size()) / 2.0 + Vec2::splat(12.0)).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-room, room);
        let sheet = Rect::from_center_size(area.center() + self.pan, full);
        let to = |q: P| { let q = turned(q, size, pg.turn); sheet.min + vec2(q[0], q[1]) * k };
        let from = |q: Pos2| { let q = (q - sheet.min) / k; unturned([q.x, q.y], size, pg.turn) };
        let inside = |q: P| [q[0].clamp(0.0, size[0]), q[1].clamp(0.0, size[1])];

        // ---------- the page ----------
        let paint = ui.painter_at(area);
        let ppp = ui.ctx().pixels_per_point();
        // The page is drawn upright and turned here, so its own width counts.
        let most = ui.input(|i| i.max_texture_side).min(4096) as f32;
        let wide = ((size[0] * k * ppp / 300.0).ceil() * 300.0).min(most).min(most * size[0] / size[1]).max(300.0);
        self.sheet(&paint, &pg, sheet, wide as u32, p);
        let fields = if matches!(self.app.tool(), Tool::Move | Tool::Write) { self.app.fields() } else { vec![] };
        let place = |app: &App, i: usize| {
            let r = app.sources[pg.source].fields[i].rect;
            Rect::from_two_pos(to([r[0], r[1]]), to([r[2], r[3]]))
        };
        for &i in &fields {
            let r = place(&self.app, i);
            paint.rect_filled(r, 0.0, p.accent.gamma_multiply(0.12));
            if self.app.field == Some((pg.source, i)) {
                paint.rect_stroke(r, 0.0, Stroke::new(2.0, p.accent), StrokeKind::Outside);
            }
        }
        let near = if hexa_ui::touched(ui.ctx()) { 18.0 } else { 8.0 };
        let handle = |m: &Mark| to(m.corners(size)[2]);
        if let Some(m) = self.app.selected() {
            let mut c: Vec<Pos2> = m.corners(size).map(to).into();
            paint.add(Shape::closed_line(std::mem::take(&mut c), Stroke::new(1.5, p.accent)));
            paint.circle(handle(m), 6.0, Color32::WHITE, Stroke::new(2.0, p.accent));
        }
        let hit = |at: Pos2| pg.marks.iter().rev().find(|m| {
            let b = m.bounds(size);
            Rect::from_two_pos(to([b[0], b[1]]), to([b[2], b[3]])).expand(near / 2.0).contains(at)
        }).map(|m| m.id);

        // ---------- the pointer ----------
        let app = &mut self.app;
        let tool = app.tool();
        let color = if tool == Tool::Shade { SHADES[0] } else { app.settings.color };
        let now = ui.input(|i| i.pointer.interact_pos());
        if resp.drag_started_by(egui::PointerButton::Primary) && self.drag.is_none() && let Some(o) = ui.input(|i| i.pointer.press_origin()) {
            let q = inside(from(o));
            let grip = app.selected().filter(|m| handle(m).distance(o) < near + 4.0).map(|m| m.corners(size)[0]);
            self.drag = Some(match tool {
                _ if grip.is_some() => Drag::Scale(grip.unwrap_or_default(), from(o)),
                Tool::Pen => Drag::New(Mark::new(Kind::Ink { lines: vec![vec![q]], width: app.settings.width }, color, pg.turn)),
                Tool::Shade => Drag::New(Mark::new(Kind::Shade { a: q, b: q }, color, pg.turn)),
                Tool::Frame => Drag::New(Mark::new(Kind::Frame { a: q, b: q, width: app.settings.width }, color, pg.turn)),
                Tool::Black => Drag::New(Mark::new(Kind::Black { a: q, b: q }, [0; 3], pg.turn)),
                Tool::Move | Tool::Write | Tool::Tick => match hit(o) {
                    Some(id) => {
                        (app.mark, app.field) = (Some(id), None);
                        Drag::Shift(from(o))
                    }
                    None => Drag::Pan,
                },
            });
        }
        if let (Some(d), Some(at)) = (&mut self.drag, now) {
            let q = from(at);
            match d {
                Drag::Pan => self.pan += resp.drag_delta(),
                Drag::Shift(was) => {
                    let by = [q[0] - was[0], q[1] - was[1]];
                    *was = q;
                    if by != [0.0; 2] {
                        app.change(|m| m.shift(by));
                    }
                }
                Drag::Scale(corner, was) => {
                    let f = |i: usize| {
                        let (a, b) = (was[i] - corner[i], q[i] - corner[i]);
                        if a.abs() < 0.5 { 1.0 } else { (b / a).max(2.0 / a.abs()) }
                    };
                    let (x, y, c) = (f(0), f(1), *corner);
                    if (x, y) != (1.0, 1.0) {
                        app.change(|m| m.scale(c, x, y));
                        // Where the corner is now, so that the next step starts there.
                        if let Some(m) = app.selected() {
                            *was = m.corners(size)[2];
                        }
                    }
                }
                Drag::New(m) => {
                    let q = inside(q);
                    match &mut m.kind {
                        Kind::Ink { lines, .. } => {
                            let l = &mut lines[0];
                            if l.last().is_none_or(|e| (e[0] - q[0]).hypot(e[1] - q[1]) * k > 1.5) {
                                l.push(q);
                            }
                        }
                        Kind::Shade { b, .. } | Kind::Frame { b, .. } | Kind::Black { b, .. } => *b = q,
                        _ => {}
                    }
                }
                Drag::Rest => {}
            }
        }
        if let Some(Drag::New(m)) = self.drag.clone() {
            self.mark(&paint, &m, size, pg.turn, k, &to);
        }
        let app = &mut self.app;
        if !ui.input(|i| i.pointer.any_down()) && fingers.is_none() && let Some(d) = self.drag.take() && let Drag::New(m) = d {
            let b = m.bounds(size);
            // A box without a size was a click.
            if matches!(m.kind, Kind::Ink { .. }) || ((b[2] - b[0]) * k > 3.0 && (b[3] - b[1]) * k > 3.0) {
                app.put(m);
                if tool == Tool::Pen {
                    app.mark = None;
                }
            }
        }
        if resp.clicked() && let Some(at) = now {
            let q = from(at);
            let old = hit(at);
            app.drop_empty();
            // Small boxes are hard to meet with a finger.
            let on = |grow: f32| fields.iter().copied().find(|i| place(app, *i).expand(grow).contains(at));
            let field = on(0.0).or_else(|| on(near / 2.0)).filter(|_| old.is_none());
            app.field = None;
            match tool {
                Tool::Write | Tool::Move if field.is_some() => app.touch_field(field.unwrap_or_default()),
                Tool::Write => {
                    let words = old.filter(|id| app.pages[app.at].marks.iter().any(|m| m.id == *id && matches!(m.kind, Kind::Text { .. })));
                    if words.is_some() {
                        app.mark = words;
                    } else if sheet.contains(at) {
                        let s = app.settings.size;
                        let u = turned(q, size, pg.turn);
                        let a = unturned([u[0], u[1] - s * LINE / 2.0], size, pg.turn);
                        app.put(Mark::new(Kind::Text { at: a, text: String::new(), size: s }, color, pg.turn));
                    }
                    app.write = true;
                }
                Tool::Tick if sheet.contains(at) => {
                    let u = turned(q, size, pg.turn);
                    let s = app.settings.size;
                    let l = [[-0.45, 0.0], [-0.12, 0.35], [0.5, -0.45]].map(|d: P| unturned([u[0] + d[0] * s, u[1] + d[1] * s], size, pg.turn));
                    app.put(Mark::new(Kind::Ink { lines: vec![l.to_vec()], width: s / 7.0 }, color, pg.turn));
                    app.mark = None;
                }
                Tool::Pen if sheet.contains(at) => {
                    app.put(Mark::new(Kind::Ink { lines: vec![vec![q]], width: app.settings.width }, color, pg.turn));
                    app.mark = None;
                }
                _ => app.mark = old,
            }
        }
        if resp.double_clicked() && tool == Tool::Move && matches!(app.selected().map(|m| &m.kind), Some(Kind::Text { .. })) {
            app.write = true;
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(match tool {
                Tool::Write => egui::CursorIcon::Text,
                Tool::Move => egui::CursorIcon::Default,
                _ => egui::CursorIcon::Crosshair,
            });
        }
    }

    // ---------- dialogs ----------
    fn dialogs(&mut self, ctx: &egui::Context) {
        let app = &mut self.app;
        let mut d = app.dialog.clone();
        if d == Dialog::None {
            return;
        }
        let mut close = false;
        let r = Modal::new(Id::unique("dialog")).frame(Frame::popup(&ctx.global_style()).inner_margin(16)).show(ctx, |ui| {
            ui.set_max_width(hexa_ui::fit(ui.ctx(), 460.0));
            match &mut d {
                Dialog::Message(t) => {
                    ui.label(t.as_str());
                    ui.add_space(10.0);
                    close = primary(ui, &PDF, "OK").clicked() || ui.input(|i| i.key_pressed(Key::Enter));
                }
                Dialog::Unsaved(next) => {
                    ui.heading("Save your changes?");
                    ui.label(format!("{} has changes that are not saved.", app.stem()));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if primary(ui, &PDF, "Save").clicked() {
                            app.dialog = Dialog::None;
                            if app.save(false) {
                                app.go(next.clone());
                            }
                        }
                        if ui.button("Don't save").clicked() {
                            app.go(next.clone());
                        }
                        close = ui.button("Cancel").clicked();
                    });
                }
                Dialog::Recover(files) => {
                    ui.heading("Unsaved work was found");
                    ui.label("HexaPDF did not close normally. You can go on where you stopped.");
                    ui.add_space(8.0);
                    let mut done = None;
                    for (i, f) in files.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if primary(ui, &PDF, "Recover").clicked() {
                                done = Some((i, true));
                            }
                            if ui.button("Delete").clicked() {
                                done = Some((i, false));
                            }
                            ui.label(Recovery::time(f).unwrap_or_default());
                        });
                    }
                    ui.add_space(8.0);
                    // What is left is offered again at the next start.
                    close = ui.button("Later").clicked();
                    if let Some((i, wanted)) = done {
                        let f = files.remove(i);
                        if wanted {
                            app.recover(&f);
                        } else {
                            Recovery::discard(&f);
                            app.dialog = if files.is_empty() { Dialog::None } else { Dialog::Recover(files.clone()) };
                        }
                    }
                }
                Dialog::Password { path, bytes, what, text, wrong } => {
                    ui.heading("Password");
                    ui.label(format!("{} is locked. Saved again, it has no password.", crate::app::file_name(path)));
                    let r = ui.add(egui::TextEdit::singleline(text).password(true).desired_width(f32::INFINITY));
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Password"));
                    if ui.memory(|m| m.focused().is_none()) && !r.lost_focus() {
                        r.request_focus();
                    }
                    if *wrong {
                        ui.label(RichText::new("That is not the password.").color(ui.visuals().error_fg_color));
                    }
                    ui.add_space(8.0);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if primary(ui, &PDF, "Open").clicked() || enter {
                            app.dialog = Dialog::None;
                            let (p, b, w, t) = (path.clone(), bytes.clone(), *what, text.clone());
                            app.take(&p, b, w, &t);
                        }
                        close = ui.button("Cancel").clicked();
                    });
                }
                Dialog::Sign { lines, keep } => {
                    ui.heading("Sign");
                    ui.label("Draw your signature with the mouse, a pen or a finger.");
                    let w = ui.available_width();
                    let (r, resp) = ui.allocate_exact_size(vec2(w, w * 0.42), Sense::drag());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "Signature"));
                    ui.painter().rect(r, 6.0, Color32::WHITE, Stroke::new(1.0, ui.visuals().weak_text_color()), StrokeKind::Inside);
                    ui.painter().hline(r.x_range().shrink(20.0), r.bottom() - r.height() * 0.25, Stroke::new(1.0, Color32::from_gray(190)));
                    if let Some(at) = resp.interact_pointer_pos() {
                        let at = r.shrink(3.0).clamp(at);
                        let q = [(at.x - r.left()) / w, (at.y - r.top()) / w];
                        if resp.drag_started() {
                            lines.push(vec![q]);
                        } else if let Some(l) = lines.last_mut() && l.last().is_some_and(|e| (e[0] - q[0]).hypot(e[1] - q[1]) > 0.003) {
                            l.push(q);
                        }
                    }
                    for l in lines.iter() {
                        let l: Vec<Pos2> = l.iter().map(|q| r.min + vec2(q[0], q[1]) * w).collect();
                        ui.painter().add(Shape::line(l, Stroke::new(2.2, rgb(app.settings.color))));
                    }
                    ui.checkbox(keep, "Remember it on this device");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled_ui(!lines.is_empty(), |ui| primary(ui, &PDF, "Put on the page")).inner.clicked() {
                            app.settings.signature = keep.then(|| lines.clone());
                            app.dialog = Dialog::None;
                            app.sign(lines);
                        }
                        if ui.button("Clear").clicked() {
                            lines.clear();
                            app.settings.signature = None;
                        }
                        close = ui.button("Cancel").clicked();
                    });
                }
                Dialog::Split(every) => {
                    let n = app.pages.len();
                    ui.heading("Split into files");
                    ui.horizontal(|ui| {
                        ui.label("Pages in each file:");
                        ui.add(egui::DragValue::new(every).range(1..=n.saturating_sub(1).max(1)));
                    });
                    ui.label(RichText::new(format!("{} become {} files.", count(n), n.div_ceil(*every))).weak());
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if primary(ui, &PDF, "Split").clicked() {
                            app.dialog = Dialog::None;
                            app.split(*every);
                        }
                        close = ui.button("Cancel").clicked();
                    });
                }
                Dialog::Words(w) => {
                    let numbers = !w.faint();
                    ui.heading(if numbers { "Page numbers" } else { "Words across the pages" });
                    ui.horizontal_wrapped(|ui| {
                        let l = ui.label("Text:");
                        ui.add(egui::TextEdit::singleline(&mut w.text).desired_width(150.0).char_limit(80)).labelled_by(l.id);
                    });
                    ui.horizontal_wrapped(|ui| {
                        let all: &[&str] = if numbers { &["#", "- # -", "Page #", "# of ##"] } else { &["DRAFT", "COPY", "PAID", "CONFIDENTIAL"] };
                        for t in all {
                            if ui.selectable_label(w.text == *t, *t).clicked() {
                                w.text = (*t).into();
                            }
                        }
                    });
                    if numbers {
                        ui.label(RichText::new("# is the number of the page, ## how many there are.").weak());
                        ui.horizontal_wrapped(|ui| {
                            for (t, y) in [("Top", 0), ("Bottom", 2)] {
                                ui.selectable_value(&mut w.place[1], y, t);
                            }
                            ui.separator();
                            for (t, x) in [("Left", 0), ("Middle", 1), ("Right", 2)] {
                                ui.selectable_value(&mut w.place[0], x, t);
                            }
                        });
                    }
                    ui.horizontal_wrapped(|ui| {
                        let l = ui.label("Size:");
                        ui.add(egui::DragValue::new(&mut w.size).range(if numbers { 6.0..=40.0 } else { 20.0..=300.0 }).max_decimals(0)).labelled_by(l.id);
                        if numbers {
                            let l = ui.label("Begin with:");
                            ui.add(egui::DragValue::new(&mut w.first).range(1..=9999)).labelled_by(l.id);
                        }
                        let l = ui.label("Colour:");
                        ui.color_edit_button_srgb(&mut w.color).labelled_by(l.id);
                    });
                    if numbers {
                        ui.checkbox(&mut w.skip, "None on the first page");
                    }
                    let n = if app.chosen.is_empty() { app.pages.len() } else { app.chosen.len() };
                    ui.label(RichText::new(if app.chosen.is_empty() { format!("On all {}.", count(n)) } else { format!("Only on the {} you chose.", count(n)) }).weak());
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled_ui(!w.text.trim().is_empty(), |ui| primary(ui, &PDF, "Add")).inner.clicked() {
                            app.dialog = Dialog::None;
                            let n = app.words(w);
                            app.say(format!("Added to {}", count(n)));
                        }
                        close = ui.button("Cancel").clicked();
                    });
                }
                Dialog::Help => {
                    ui.heading("How it works");
                    ui.label("All pages: choose pages to turn, move, copy or delete them. Add files joins other PDFs and pictures.\n\nEdit page: write, draw, highlight, sign and black out. Move lets you change it until you close the file. Click the fields of a form to fill them in; Tab goes to the next one.\n\nThe file you opened stays as it is. Saving makes a new one.");
                    ui.add_space(6.0);
                    if !hexa_ui::narrow(ui.ctx()) {
                        egui::Grid::new("help").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                            for (what, how) in [("Open, save, save as", "Ctrl+O, Ctrl+S, Ctrl+Shift+S"), ("Undo, redo", "Ctrl+Z, Ctrl+Y"), ("Choose several pages", "Ctrl or Shift and click"), ("Move, copy, delete pages", "Alt+Left, Alt+Right, Ctrl+D, Delete"), ("Next and previous page", "Page Down, Page Up"), ("Larger, smaller", "Ctrl and the mouse wheel")] {
                                ui.label(what);
                                ui.label(RichText::new(keys_text(how)).weak());
                                ui.end_row();
                            }
                        });
                    }
                    ui.label(RichText::new(format!("HexaPDF {}  ·  {}", env!("CARGO_PKG_VERSION"), app.graphics)).weak().small());
                    ui.add_space(8.0);
                    close = primary(ui, &PDF, "Close").clicked();
                }
                Dialog::None => {}
            }
        });
        // Keeps what was typed or drawn, unless a button has led somewhere else.
        if std::mem::discriminant(&app.dialog) == std::mem::discriminant(&d) && !matches!(d, Dialog::Password { wrong: false, .. } if app.dialog != d && matches!(app.dialog, Dialog::Password { wrong: true, .. })) {
            app.dialog = if close || r.should_close() { Dialog::None } else { d };
        }
    }
}

fn quad(paint: &Painter, t: egui::TextureId, c: [Pos2; 4]) {
    let mut m = egui::Mesh::with_texture(t);
    for (p, uv) in c.iter().zip([pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)]) {
        m.vertices.push(egui::epaint::Vertex { pos: *p, uv, color: Color32::WHITE });
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    paint.add(m);
}

impl eframe::App for Gui {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
