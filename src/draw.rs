//! Draws pages with hayro, on a thread of their own where there are threads.

use hayro::{PixmapSettings, RenderCache, RenderSettings, hayro_interpret::InterpreterSettings, hayro_syntax::Pdf, vello_cpu::color::palette::css::WHITE};
use image::RgbaImage;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

fn parse(bytes: &[u8]) -> Option<Pdf> {
    catch_unwind(AssertUnwindSafe(|| Pdf::new(bytes.to_vec()).ok())).ok().flatten()
}
/// The size of each page as it is shown, in points.
pub fn sizes(bytes: &[u8]) -> Option<Vec<[f32; 2]>> {
    let doc = parse(bytes)?;
    Some(doc.pages().iter().map(|p| p.render_dimensions()).map(|(w, h)| [w.max(1.0), h.max(1.0)]).collect())
}
fn page(doc: &Pdf, page: usize, width: u32) -> Result<RgbaImage, String> {
    let r = catch_unwind(AssertUnwindSafe(|| {
        let p = doc.pages().get(page)?;
        let (pw, ph) = p.render_dimensions();
        let (pw, ph) = (pw.max(1.0), ph.max(1.0));
        let w = (width.max(1) as f32).min(8000.0).min(8000.0 * pw / ph);
        let h = (w * ph / pw).round().max(1.0);
        // The renderer cuts off fractions, so stay a little above the wanted size.
        let size = PixmapSettings { x_scale: (w + 0.02) / pw, y_scale: (h + 0.02) / ph, bg_color: WHITE };
        let m = hayro::render(p, &RenderCache::new(), &InterpreterSettings::default(), &RenderSettings::default(), &size);
        RgbaImage::from_raw(m.width() as u32, m.height() as u32, m.data_as_u8_slice().to_vec())
    }));
    r.ok().flatten().ok_or_else(|| "This page cannot be drawn.".into())
}
/// Draws one page of a file.
pub fn once(bytes: &[u8], n: usize, width: u32) -> Result<RgbaImage, String> {
    page(&parse(bytes).ok_or("The page cannot be read.")?, n, width)
}

/// What to draw: the id of the source, its page, and how wide.
pub type Key = (u64, usize, u32);
type Done = (Key, Result<RgbaImage, String>);

/// The files that were drawn from last. Reading a file takes longer than drawing a page.
#[derive(Default)]
struct Files(Vec<(u64, Option<Pdf>)>);
impl Files {
    fn draw(&mut self, key: Key, bytes: &[u8]) -> Done {
        let at = self.0.iter().position(|f| f.0 == key.0).unwrap_or_else(|| {
            if self.0.len() >= 6 {
                self.0.remove(0);
            }
            self.0.push((key.0, parse(bytes)));
            self.0.len() - 1
        });
        let r = match &self.0[at].1 {
            Some(d) => page(d, key.1, key.2),
            None => Err("This file cannot be read.".into()),
        };
        (key, r)
    }
}

/// Draws one page at a time, so that what is on the screen now always comes next.
#[cfg(not(target_arch = "wasm32"))]
pub struct Drawer {
    ask: std::sync::mpsc::Sender<(Key, Arc<Vec<u8>>)>,
    got: std::sync::mpsc::Receiver<Done>,
    busy: bool,
}
#[cfg(not(target_arch = "wasm32"))]
impl Drawer {
    pub fn new(ctx: &eframe::egui::Context) -> Self {
        let (ask, todo) = std::sync::mpsc::channel::<(Key, Arc<Vec<u8>>)>();
        let (tx, got) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::Builder::new().stack_size(16 << 20).spawn(move || {
            let mut files = Files::default();
            while let Ok((k, b)) = todo.recv() {
                if tx.send(files.draw(k, &b)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        }).expect("a thread can be started");
        Self { ask, got, busy: false }
    }
    pub fn take(&mut self) -> Option<Done> {
        let d = self.got.try_recv().ok()?;
        self.busy = false;
        Some(d)
    }
    pub fn ask(&mut self, key: Key, bytes: &Arc<Vec<u8>>) {
        if !self.busy {
            self.busy = self.ask.send((key, bytes.clone())).is_ok();
        }
    }
}

/// Browsers draw between two pictures of the screen.
#[cfg(target_arch = "wasm32")]
pub struct Drawer {
    files: Files,
    todo: Option<(Key, Arc<Vec<u8>>)>,
    ctx: eframe::egui::Context,
}
#[cfg(target_arch = "wasm32")]
impl Drawer {
    pub fn new(ctx: &eframe::egui::Context) -> Self {
        Self { files: Files::default(), todo: None, ctx: ctx.clone() }
    }
    pub fn take(&mut self) -> Option<Done> {
        let (k, b) = self.todo.take()?;
        self.ctx.request_repaint();
        Some(self.files.draw(k, &b))
    }
    pub fn ask(&mut self, key: Key, bytes: &Arc<Vec<u8>>) {
        if self.todo.is_none() {
            self.todo = Some((key, bytes.clone()));
            self.ctx.request_repaint();
        }
    }
}
