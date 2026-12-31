//! The open document and everything that can be done with it.

use crate::forms::{Ask, Field, Fills, OFF};
use crate::mark::{Kind, LINE, Mark, P, Picture, turned, turned_size, unturned, width};
use crate::pdf::{self, OpenError, Page, Source};
#[cfg(not(target_arch = "wasm32"))]
use crate::recovery::Recovery;
#[cfg(target_arch = "wasm32")]
use crate::web::Recovery;
use crate::work;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// None: like the system.
    pub dark: Option<bool>,
    pub motion: Option<bool>,
    pub color: [u8; 3],
    pub size: f32,
    pub width: f32,
    /// Only kept if wanted. From 0 to 1 across.
    pub signature: Option<Vec<Vec<P>>>,
}
impl Default for Settings {
    fn default() -> Self {
        Self { dark: Some(true), motion: None, color: INKS[0], size: 14.0, width: 2.0, signature: None }
    }
}
pub const INKS: [[u8; 3]; 5] = [[20, 20, 24], [22, 72, 190], [205, 30, 45], [20, 130, 70], [235, 120, 20]];
/// For highlighting.
pub const SHADES: [[u8; 3]; 4] = [[255, 236, 90], [165, 240, 150], [150, 215, 255], [255, 180, 215]];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Pages,
    Edit,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Move,
    Write,
    Pen,
    Shade,
    Frame,
    Tick,
    Black,
}
/// What a file is wanted for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum For {
    Open,
    Add,
    Picture,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Next {
    Ask,
    Open(PathBuf, Arc<Vec<u8>>),
    Quit,
}
#[derive(Clone, PartialEq, Debug, Default)]
pub enum Dialog {
    #[default]
    None,
    Message(String),
    Unsaved(Next),
    Password { path: PathBuf, bytes: Arc<Vec<u8>>, what: For, text: String, wrong: bool },
    Sign { lines: Vec<Vec<P>>, keep: bool },
    Split(usize),
    Words(Words),
    /// Work that a crash left behind.
    Recover(Vec<PathBuf>),
    Help,
}

/// Words for many pages at once, such as numbers.
#[derive(Clone, PartialEq, Debug)]
pub struct Words {
    /// `#` becomes the number of the page, `##` how many there are.
    pub text: String,
    /// From the left and from the top: 0, 1 or 2.
    pub place: [u8; 2],
    pub size: f32,
    pub color: [u8; 3],
    /// The number of the first page.
    pub first: usize,
    /// The first page gets none.
    pub skip: bool,
}
impl Words {
    pub fn numbers() -> Self {
        Self { text: "#".into(), place: [1, 2], size: 11.0, color: [0; 3], first: 1, skip: false }
    }
    pub fn across() -> Self {
        Self { text: "DRAFT".into(), place: [1, 1], size: 120.0, color: [200, 30, 30], first: 1, skip: false }
    }
    /// Large words in the middle, through which the page can be read.
    pub fn faint(&self) -> bool {
        self.place[1] == 1
    }
    pub fn on(&self, n: usize, all: usize) -> String {
        self.text.trim().replace("##", "\0").replace('#', &n.to_string()).replace('\0', &all.to_string())
    }
}

/// A file as it looks with what was filled in.
pub struct Look {
    fills: Arc<Fills>,
    pub id: u64,
    /// What to show until it is drawn.
    pub old: u64,
    pub bytes: Arc<Vec<u8>>,
}

#[derive(Default)]
pub struct App {
    pub settings: Settings,
    pub stored: Settings,
    pub dir: Option<PathBuf>,
    pub sources: Vec<Arc<Source>>,
    pub pages: Vec<Page>,
    prev: Vec<Page>,
    saved: Vec<Page>,
    undo: Vec<Vec<Page>>,
    redo: Vec<Vec<Page>>,
    /// Where it came from, and whether saving may write there.
    pub path: Option<PathBuf>,
    pub own: bool,
    /// Chosen pages, by their id.
    pub chosen: BTreeSet<u64>,
    pub last: Option<u64>,
    /// The page that is edited, by its place.
    pub at: usize,
    pub view: Option<View>,
    pub tool: Option<Tool>,
    /// The mark that is selected.
    pub mark: Option<u64>,
    pub write: bool,
    /// The place of a form that is selected, by its source and its number there.
    pub field: Option<(usize, usize)>,
    looks: std::collections::HashMap<usize, Look>,
    filled_at: f64,
    pub dialog: Dialog,
    pub toast: Option<(String, f64)>,
    pub now: f64,
    pub quit: bool,
    pub graphics: String,
    pub pick: Option<For>,
    pub recovery: Option<Recovery>,
}

impl App {
    pub fn new(dir: Option<PathBuf>) -> App {
        let settings: Settings = dir.as_ref().and_then(|d| std::fs::read(d.join("settings.json")).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        #[allow(unused_mut)]
        let mut app = App { stored: settings.clone(), settings, dir, ..Default::default() };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(d) = app.dir.as_ref().map(|d| d.join("recovery")) {
            let left = Recovery::orphans(&d);
            if !left.is_empty() {
                app.dialog = Dialog::Recover(left);
            }
            app.recovery = Recovery::new(&d);
        }
        app
    }
    /// Stores unsaved work from time to time. Large files less often.
    pub fn autosave(&mut self) {
        let (dirty, now) = (self.dirty(), self.now);
        let safe = !self.pages.iter().any(|p| self.sources[p.source].locked);
        let Some(r) = &mut self.recovery else { return };
        if !dirty || !safe {
            if !r.pages.is_empty() {
                r.clear();
                r.pages.clear();
            }
            return;
        }
        let size: usize = self.sources.iter().map(|s| s.bytes.len() >> 20).sum();
        if r.pages == self.pages || now - r.at < 20.0 + size as f64 {
            return;
        }
        r.at = now;
        if work::write(&self.path, &self.sources, &self.pages).is_some_and(|b| r.store(&b)) {
            r.pages = self.pages.clone();
        }
    }
    pub fn recover(&mut self, file: &Path) {
        self.dialog = Dialog::None;
        match Recovery::read(file).ok().and_then(|b| work::read(&b)) {
            Some(w) => {
                self.renew();
                (self.path, self.sources, self.prev, self.pages) = (w.path, w.sources, w.pages.clone(), w.pages);
                self.say("This is your work from before. Save it to keep it.");
                Recovery::discard(file);
            }
            None => self.error("This work cannot be recovered: what was stored is damaged."),
        }
    }
    /// Closes the document. The rest of the app stays as it is.
    fn renew(&mut self) {
        *self = App { settings: self.settings.clone(), stored: self.stored.clone(), dir: self.dir.clone(), now: self.now, graphics: std::mem::take(&mut self.graphics), recovery: self.recovery.take(), ..Default::default() };
    }
    pub fn animated(&self) -> bool {
        self.settings.motion.unwrap_or(!crate::motion::reduced())
    }
    pub fn view(&self) -> View {
        self.view.unwrap_or(View::Pages)
    }
    pub fn tool(&self) -> Tool {
        self.tool.unwrap_or(Tool::Move)
    }
    pub fn store_settings(&mut self) {
        if self.settings == self.stored {
            return;
        }
        self.stored = self.settings.clone();
        let Ok(t) = serde_json::to_string(&self.settings) else { return };
        #[cfg(target_arch = "wasm32")]
        crate::web::save_settings(&t);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(d) = &self.dir {
            let _ = std::fs::create_dir_all(d);
            let _ = write_file(&d.join("settings.json"), t.as_bytes());
        }
    }
    pub fn say(&mut self, t: impl Into<String>) {
        self.toast = Some((t.into(), self.now + 6.0));
    }
    pub fn error(&mut self, t: impl Into<String>) {
        self.dialog = Dialog::Message(t.into());
    }

    // ---------- changes ----------
    pub fn dirty(&self) -> bool {
        self.pages != self.saved
    }
    /// Remembers a change as one step. Called when nothing is being dragged or typed.
    pub fn commit(&mut self) {
        if self.pages != self.prev {
            self.undo.push(std::mem::replace(&mut self.prev, self.pages.clone()));
            self.redo.clear();
            if self.undo.len() > 300 {
                self.undo.remove(0);
            }
        }
        self.tidy();
    }
    fn tidy(&mut self) {
        self.at = self.at.min(self.pages.len().saturating_sub(1));
        let ids: BTreeSet<u64> = self.pages.iter().map(|p| p.id).collect();
        self.chosen.retain(|i| ids.contains(i));
        if self.pages.is_empty() {
            self.view = None;
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.pages != self.prev
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn step(&mut self, back: bool) {
        self.commit();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(p) = from.pop() {
            to.push(std::mem::replace(&mut self.pages, p));
            self.prev = self.pages.clone();
            self.mark = None;
            self.tidy();
        }
    }

    // ---------- files ----------
    pub fn guard(&mut self, next: Next) {
        self.drop_empty();
        if self.dirty() { self.dialog = Dialog::Unsaved(next) } else { self.go(next) }
    }
    pub fn go(&mut self, next: Next) {
        self.dialog = Dialog::None;
        match next {
            Next::Ask => self.ask(For::Open),
            Next::Open(p, b) => self.take(&p, b, For::Open, ""),
            Next::Quit => self.quit = true,
        }
    }
    pub fn ask(&mut self, what: For) {
        #[cfg(target_arch = "wasm32")]
        {
            self.pick = Some(what);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let pictures = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
            let d = rfd::FileDialog::new();
            let d = if what == For::Picture { d } else { d.add_filter("PDF files and pictures", &[&["pdf"][..], &pictures].concat()) };
            let d = d.add_filter("Pictures", &pictures);
            let files = if what == For::Add { d.pick_files() } else { d.pick_file().map(|p| vec![p]) };
            for p in files.unwrap_or_default() {
                self.read(&p, what);
            }
        }
    }
    /// Reads a file from disk.
    pub fn read(&mut self, p: &Path, what: For) {
        match std::fs::read(p) {
            Ok(b) => self.take(p, Arc::new(b), what, ""),
            Err(e) => self.error(format!("Cannot open {}.\n{e}", file_name(p))),
        }
    }
    /// A file that was dropped on the window: opened if nothing is open, otherwise added.
    pub fn dropped(&mut self, p: &Path, bytes: Vec<u8>) {
        let what = if self.pages.is_empty() { For::Open } else { For::Add };
        self.take(p, Arc::new(bytes), what, "");
    }
    pub fn take(&mut self, p: &Path, bytes: Arc<Vec<u8>>, what: For, password: &str) {
        let name = file_name(p);
        let is_pdf = bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-");
        if !is_pdf {
            let r = pdf::read_picture(&bytes).and_then(|i| {
                if what == For::Picture {
                    self.put_picture(i);
                    return Ok(None);
                }
                let long = 842.0 / i.width().max(i.height()) as f32;
                Source::picture(&name, Some(&i), [i.width() as f32 * long, i.height() as f32 * long]).map(Some)
            });
            match r {
                Ok(Some(s)) => self.include(p, s, what),
                Ok(None) => {}
                Err(_) => self.error(format!("Cannot open {name}.\nHexaPDF opens PDF files and pictures (PNG, JPEG, WebP, BMP, GIF).")),
            }
            return;
        }
        if what == For::Picture {
            return self.error("Choose a picture here. To add the pages of a PDF, use Add files.");
        }
        match Source::open(&name, bytes.to_vec(), password) {
            Ok(s) => self.include(p, s, what),
            Err(OpenError::Password) => self.dialog = Dialog::Password { path: p.into(), bytes, what, text: String::new(), wrong: !password.is_empty() },
            Err(OpenError::Other(e)) => self.error(format!("Cannot open {name}.\n{e}")),
        }
    }
    fn include(&mut self, p: &Path, s: Source, what: For) {
        let fresh = what == For::Open;
        if fresh {
            self.renew();
            self.path = Some(p.into());
        } else if self.path.is_none() {
            self.path = Some(p.into());
        }
        let form = !s.fields.is_empty();
        let new = s.pages(self.sources.len());
        self.sources.push(Arc::new(s));
        let n = new.len();
        let to = if fresh { 0 } else { self.after() };
        self.pages.splice(to..to, new.iter().cloned());
        if fresh {
            (self.prev, self.saved) = (self.pages.clone(), self.pages.clone());
            // A picture is not a PDF file yet.
            if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                self.saved = vec![];
            }
        } else {
            self.chosen = new.iter().map(|p| p.id).collect();
            self.say(if n == 1 { "Added 1 page.".into() } else { format!("Added {n} pages.") });
        }
        if form && fresh {
            self.say("This is a form. Open a page and click its fields to fill them in.");
        }
    }
    /// Where new pages go: after the last chosen one, or at the end.
    fn after(&self) -> usize {
        if self.view() == View::Edit {
            return (self.at + 1).min(self.pages.len());
        }
        self.pages.iter().rposition(|p| self.chosen.contains(&p.id)).map_or(self.pages.len(), |i| i + 1)
    }
    pub fn stem(&self) -> String {
        self.path.as_ref().and_then(|p| p.file_stem()).map_or("Untitled".into(), |n| n.to_string_lossy().to_string())
    }
    pub fn title(&self) -> String {
        if self.pages.is_empty() {
            return "HexaPDF".into();
        }
        format!("{}{} - HexaPDF", if self.dirty() { "*" } else { "" }, self.stem())
    }
    /// Saves under the name it was saved with before. The file that was opened is never replaced without asking.
    pub fn save(&mut self, elsewhere: bool) -> bool {
        self.drop_empty();
        self.commit();
        if self.pages.is_empty() {
            return false;
        }
        let p = match &self.path {
            Some(p) if self.own && !elsewhere => p.clone(),
            _ => {
                let name = if self.own { self.stem() } else { format!("{} edited", self.stem()) };
                let Some(p) = self.ask_name(&name) else { return false };
                p
            }
        };
        self.save_to(&p)
    }
    fn ask_name(&self, name: &str) -> Option<PathBuf> {
        let name = format!("{name}.pdf");
        #[cfg(target_arch = "wasm32")]
        return Some(name.into());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut d = rfd::FileDialog::new().add_filter("PDF files", &["pdf"]).set_file_name(name);
            if let Some(f) = self.path.as_ref().and_then(|p| p.parent()).filter(|f| f.is_dir()) {
                d = d.set_directory(f);
            }
            let p = d.save_file()?;
            Some(if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) { p } else { PathBuf::from(format!("{}.pdf", p.display())) })
        }
    }
    pub fn save_to(&mut self, p: &Path) -> bool {
        match pdf::build(&self.sources, &self.pages).and_then(|b| write_file(p, &b)) {
            Ok(()) => {
                self.saved = self.pages.clone();
                self.path = Some(p.into());
                self.own = true;
                let black = self.pages.iter().any(|p| p.marks.iter().any(|m| matches!(m.kind, Kind::Black { .. })));
                self.say(format!("Saved {}.{}", file_name(p), if black { " Blacked out pages are pictures in it, with nothing left under the boxes." } else { "" }));
                true
            }
            Err(e) => {
                self.error(format!("Cannot save the file.\n{e}"));
                false
            }
        }
    }
    pub fn picked(&self) -> Vec<Page> {
        self.pages.iter().filter(|p| self.chosen.contains(&p.id)).cloned().collect()
    }
    /// Puts words on the chosen pages, or on all if none is chosen. They can be changed on each page afterwards.
    pub fn words(&mut self, w: &Words) -> usize {
        let all = self.pages.len() + w.first - 1;
        let mut done = 0;
        for (i, p) in self.pages.iter_mut().enumerate() {
            if i == 0 && w.skip || !self.chosen.is_empty() && !self.chosen.contains(&p.id) {
                continue;
            }
            let page = self.sources[p.source].sizes[p.page];
            let seen = turned_size(page, p.turn);
            let text = w.on(i + w.first, all);
            // Never wider than the page, with an edge that printers can print.
            let edge = (seen[0].min(seen[1]) * 0.05).min(28.0);
            let one = width(&text, 1.0).max(0.1);
            let size = w.size.min((seen[0] - 2.0 * edge) / one).min((seen[1] - 2.0 * edge) / LINE).max(1.0);
            let part = |k: u8, room: f32| edge + (room - 2.0 * edge).max(0.0) * k as f32 / 2.0;
            let at = [part(w.place[0], seen[0] - one * size), part(w.place[1], seen[1] - LINE * size)];
            let mut m = Mark::new(Kind::Text { at: unturned(at, page, p.turn), text, size }, w.color, p.turn);
            m.faint = w.faint();
            Arc::make_mut(&mut p.marks).push(m);
            done += 1;
        }
        done
    }
    /// Saves the chosen pages as a file of their own.
    pub fn save_chosen(&mut self) {
        let pages = self.picked();
        let Some(p) = self.ask_name(&format!("{} pages", self.stem())) else { return };
        match pdf::build(&self.sources, &pages).and_then(|b| write_file(&p, &b)) {
            Ok(()) => self.say(format!("Saved {} as {}.", count(pages.len()), file_name(&p))),
            Err(e) => self.error(format!("Cannot save the pages.\n{e}")),
        }
    }
    /// Asks for a folder, and writes files with `every` pages each into it.
    pub fn split(&mut self, every: usize) {
        #[cfg(target_arch = "wasm32")]
        let dir = Some(PathBuf::new());
        #[cfg(not(target_arch = "wasm32"))]
        let dir = rfd::FileDialog::new().set_title("A folder for the files").pick_folder();
        if let Some(d) = dir {
            self.split_to(&d, every);
        }
    }
    pub fn split_to(&mut self, dir: &Path, every: usize) {
        let parts: Vec<Vec<Page>> = self.pages.chunks(every.max(1)).map(<[Page]>::to_vec).collect();
        let digits = parts.len().to_string().len();
        let names: Vec<PathBuf> = (1..=parts.len()).map(|n| dir.join(format!("{} {n:0digits$}.pdf", self.stem()))).collect();
        if cfg!(not(target_arch = "wasm32")) && let Some(p) = names.iter().find(|p| p.exists()) {
            return self.error(format!("{} is already in this folder. Choose another one; nothing was written.", file_name(p)));
        }
        for (part, p) in parts.iter().zip(&names) {
            if let Err(e) = pdf::build(&self.sources, part).and_then(|b| write_file(p, &b)) {
                return self.error(format!("Cannot write {}.\n{e}", file_name(p)));
            }
        }
        self.say(format!("Made {} files.", parts.len()));
    }

    // ---------- pages ----------
    pub fn choose_all(&mut self) {
        self.chosen = self.pages.iter().map(|p| p.id).collect();
    }
    pub fn turn(&mut self, by: u8) {
        for p in self.pages.iter_mut().filter(|p| self.chosen.contains(&p.id)) {
            p.turn = (p.turn + by) % 4;
        }
    }
    pub fn delete(&mut self) {
        self.pages.retain(|p| !self.chosen.contains(&p.id));
    }
    pub fn duplicate(&mut self) {
        let mut new = self.picked();
        new.iter_mut().for_each(|p| p.id = crate::mark::fresh());
        let to = self.after();
        self.chosen = new.iter().map(|p| p.id).collect();
        self.pages.splice(to..to, new);
    }
    /// Moves the chosen pages by one place.
    pub fn nudge(&mut self, on: bool) {
        let n = self.pages.len();
        for i in 1..n {
            // Seen from the end they move to.
            let (a, b) = if on { (n - 1 - i, n - i) } else { (i, i - 1) };
            if self.chosen.contains(&self.pages[a].id) && !self.chosen.contains(&self.pages[b].id) {
                self.pages.swap(a, b);
            }
        }
    }
    /// Moves the chosen pages to where page `to` is now.
    pub fn bring(&mut self, to: usize) {
        let new = self.picked();
        let before = self.pages[..to.min(self.pages.len())].iter().filter(|p| !self.chosen.contains(&p.id)).count();
        self.pages.retain(|p| !self.chosen.contains(&p.id));
        self.pages.splice(before..before, new);
    }
    pub fn add_empty(&mut self) {
        let near = self.pages.get(if self.view() == View::Edit { self.at } else { self.after().max(1) - 1 });
        let size = near.map_or([595.0, 842.0], |p| pdf::size_of(&self.sources, p));
        match Source::picture("Empty page", None, size) {
            Ok(s) => self.include(Path::new("Untitled.pdf"), s, For::Add),
            Err(e) => self.error(e),
        }
    }
    pub fn edit(&mut self, at: usize) {
        (self.at, self.view, self.mark, self.field) = (at, Some(View::Edit), None, None);
        self.tidy();
    }

    // ---------- forms ----------
    /// The places of this page that can be filled in, by their number in the source.
    pub fn fields(&self) -> Vec<usize> {
        let Some(p) = self.pages.get(self.at) else { return vec![] };
        self.sources[p.source].fields.iter().enumerate().filter(|(_, f)| f.page == p.page).map(|(i, _)| i).collect()
    }
    pub fn field(&self) -> Option<&Field> {
        let (s, i) = self.field?;
        self.sources.get(s)?.fields.get(i)
    }
    pub fn value(&self, source: usize, f: &Field) -> String {
        self.pages.iter().find(|p| p.source == source).and_then(|p| p.fills.get(&f.id)).unwrap_or(&f.value).clone()
    }
    /// Fills in the selected field.
    pub fn fill(&mut self, v: String) {
        let (Some((s, _)), Some(f)) = (self.field, self.field().cloned()) else { return };
        for p in self.pages.iter_mut().filter(|p| p.source == s) {
            let all = Arc::make_mut(&mut p.fills);
            if v == f.value { all.remove(&f.id) } else { all.insert(f.id, v.clone()) };
        }
        self.filled_at = self.now;
    }
    /// Selects a place, and turns it on or off if that is all it can do.
    pub fn touch_field(&mut self, i: usize) {
        self.choose_field(i);
        self.flip();
    }
    pub fn choose_field(&mut self, i: usize) {
        let Some(p) = self.pages.get(self.at) else { return };
        (self.field, self.mark, self.write) = (Some((p.source, i)), None, true);
    }
    pub fn flip(&mut self) {
        let (Some((s, _)), Some(f)) = (self.field, self.field().cloned()) else { return };
        let on = self.value(s, &f) == f.on;
        match f.ask {
            Ask::Tick => self.fill(if on { OFF.into() } else { f.on }),
            Ask::Radio => self.fill(f.on),
            _ => {}
        }
    }
    /// The next place on this page, or on the following ones.
    pub fn next_field(&mut self, back: bool) {
        let all = self.fields();
        let at = self.field.and_then(|f| all.iter().position(|i| *i == f.1));
        let to = match at {
            Some(k) if back => k.checked_sub(1),
            Some(k) => Some(k + 1).filter(|k| *k < all.len()),
            None => (!all.is_empty()).then_some(0),
        };
        if let Some(k) = to {
            return self.choose_field(all[k]);
        }
        let has = |p: &Page| self.sources[p.source].fields.iter().any(|f| f.page == p.page);
        let to = if back { (0..self.at).rev().find(|i| has(&self.pages[*i])) } else { (self.at + 1..self.pages.len()).find(|i| has(&self.pages[*i])) };
        if let Some(i) = to {
            self.edit(i);
            let all = self.fields();
            self.choose_field(if back { all[all.len() - 1] } else { all[0] });
        }
    }
    /// What pages are drawn from.
    pub fn look(&self, source: usize) -> (u64, u64, &Arc<Vec<u8>>) {
        match self.looks.get(&source) {
            Some(l) => (l.id, l.old, &l.bytes),
            None => (self.sources[source].id, 0, &self.sources[source].bytes),
        }
    }
    /// Makes the files anew that were filled in. False: it waits until nothing is typed.
    pub fn refresh(&mut self) -> bool {
        for (s, src) in self.sources.iter().enumerate().filter(|(_, s)| !s.fields.is_empty()) {
            let Some(p) = self.pages.iter().find(|p| p.source == s) else { continue };
            let same = self.looks.get(&s).map_or(p.fills.is_empty(), |l| Arc::ptr_eq(&l.fills, &p.fills) || l.fills == p.fills);
            if same {
                continue;
            }
            if self.now - self.filled_at < 0.25 {
                return false;
            }
            let old = self.looks.get(&s).map_or(src.id, |l| l.id);
            if p.fills.is_empty() {
                self.looks.remove(&s);
            } else if let Ok(b) = pdf::filled(src, &p.fills) {
                self.looks.insert(s, Look { fills: p.fills.clone(), id: crate::mark::fresh(), old, bytes: Arc::new(b) });
            }
        }
        true
    }

    // ---------- marks ----------
    pub fn size(&self) -> P {
        self.pages.get(self.at).map_or([1.0, 1.0], |p| self.sources[p.source].sizes[p.page])
    }
    pub fn marks(&mut self) -> Option<&mut Vec<Mark>> {
        self.pages.get_mut(self.at).map(|p| Arc::make_mut(&mut p.marks))
    }
    pub fn selected(&self) -> Option<&Mark> {
        self.pages.get(self.at)?.marks.iter().find(|m| Some(m.id) == self.mark)
    }
    pub fn change(&mut self, f: impl FnOnce(&mut Mark)) {
        let id = self.mark;
        if let Some(m) = self.marks().and_then(|m| m.iter_mut().find(|m| Some(m.id) == id)) {
            f(m);
        }
    }
    pub fn put(&mut self, m: Mark) {
        let id = m.id;
        if let Some(all) = self.marks() {
            all.push(m);
            self.mark = Some(id);
            self.field = None;
        }
    }
    pub fn remove_mark(&mut self) {
        let id = self.mark.take();
        if let Some(m) = self.marks() {
            m.retain(|m| Some(m.id) != id);
        }
    }
    /// Text without any letters is not worth keeping.
    pub fn drop_empty(&mut self) {
        let empty = |m: &Mark| matches!(&m.kind, Kind::Text { text, .. } if text.trim().is_empty());
        for p in &mut self.pages {
            if p.marks.iter().any(empty) {
                Arc::make_mut(&mut p.marks).retain(|m| !empty(m));
            }
        }
        if self.selected().is_none() {
            self.mark = None;
        }
    }
    /// A box in the middle of the page as it is seen now, `wide` of its width at most.
    fn middle(&self, shape: f32, wide: f32) -> (P, P, u8) {
        let (size, turn) = (self.size(), self.pages.get(self.at).map_or(0, |p| p.turn));
        let v = turned_size(size, turn);
        let w = (v[0] * wide).min(v[1] * 0.6 * shape);
        let h = w / shape;
        let a = [(v[0] - w) / 2.0, (v[1] - h) / 2.0];
        (unturned(a, size, turn), unturned([a[0] + w, a[1] + h], size, turn), turn)
    }
    fn put_picture(&mut self, i: image::RgbaImage) {
        if self.pages.is_empty() {
            return;
        }
        self.view = Some(View::Edit);
        let (a, b, turn) = self.middle(i.width() as f32 / i.height().max(1) as f32, 0.4);
        self.put(Mark::new(Kind::Image { a, b, picture: Picture::new(i) }, INKS[0], turn));
        self.tool = Some(Tool::Move);
    }
    /// Puts a signature on the page. Its lines go from 0 to 1 across the field it was drawn in.
    pub fn sign(&mut self, lines: &[Vec<P>]) {
        let all = || lines.iter().flatten();
        let low = |i: usize| all().map(|p| p[i]).fold(f32::MAX, f32::min);
        let high = |i: usize| all().map(|p| p[i]).fold(f32::MIN, f32::max);
        if all().next().is_none() || self.pages.is_empty() {
            return;
        }
        let (l, t, w, h) = (low(0), low(1), (high(0) - low(0)).max(0.02), (high(1) - low(1)).max(0.02));
        let (a, _, turn) = self.middle(w / h, 0.35);
        let size = self.size();
        let from = turned(a, size, turn);
        let v = turned_size(size, turn);
        let k = (v[0] * 0.35).min(v[1] * 0.6 * w / h) / w;
        let lines = lines.iter().map(|s| s.iter().map(|p| unturned([from[0] + (p[0] - l) * k, from[1] + (p[1] - t) * k], size, turn)).collect()).collect();
        let color = self.settings.color;
        self.put(Mark::new(Kind::Ink { lines, width: 1.6 }, color, turn));
        self.view = Some(View::Edit);
        self.tool = Some(Tool::Move);
    }
}

pub fn count(n: usize) -> String {
    if n == 1 { "1 page".into() } else { format!("{n} pages") }
}
pub fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().to_string()
}
/// Writes next to the place first, so that a failure leaves the old file whole.
pub fn write_file(p: &Path, b: &[u8]) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        crate::web::save_file(&file_name(p), b);
        Ok(())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Write;
        let t = p.with_file_name(format!(".{}.{}.tmp", file_name(p), std::process::id()));
        let r = std::fs::File::create(&t).and_then(|mut f| f.write_all(b).and_then(|_| f.sync_all())).and_then(|_| std::fs::rename(&t, p));
        if r.is_err() {
            let _ = std::fs::remove_file(&t);
        }
        r.map_err(|e| e.to_string())
    }
}
