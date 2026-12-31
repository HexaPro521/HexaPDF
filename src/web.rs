//! The web version: files through the browser. The browser side is in `web/bridge.js`.

use crate::app::{App, Dialog, For, Next, file_name};
use crate::{gpu, ui::Gui};
use eframe::egui::Context;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/web/bridge.js")]
extern "C" {
    fn pick_file(kinds: &str, several: bool, done: JsValue);
    fn download(name: &str, bytes: &[u8]);
    fn is_mac() -> bool;
    pub fn less_motion() -> bool;
    fn get_setting(key: &str) -> Option<String>;
    fn set_setting(key: &str, value: &str);
    fn set_state(title: &str, unsaved: bool);
    fn store_work(bytes: js_sys::Uint8Array);
    fn clear_work();
    fn discard_work(key: &str);
    async fn left_work() -> JsValue;
}
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_name = hexapdfReady)]
    fn ready();
    #[wasm_bindgen(js_name = hexapdfFailed)]
    fn failed(why: &str);
}

thread_local! {
    /// Files come later; the next picture handles them. None: dropped on the page.
    static INBOX: RefCell<Vec<(String, Option<Vec<u8>>, Option<For>)>> = const { RefCell::new(vec![]) };
    static MAC: bool = is_mac();
    /// Work left by closed tabs: time and content.
    static LEFT: RefCell<HashMap<PathBuf, (String, Vec<u8>)>> = RefCell::new(HashMap::new());
}
fn arrive(ctx: &Context, name: String, bytes: Option<Vec<u8>>, what: Option<For>) {
    INBOX.with_borrow_mut(|i| i.push((name, bytes, what)));
    ctx.request_repaint();
}

pub fn on_mac() -> bool {
    MAC.with(|m| *m)
}
pub fn pick(ctx: &Context, what: For) {
    let ctx = ctx.clone();
    let kinds = if what == For::Picture { "image/*" } else { ".pdf,application/pdf,image/*" };
    let done = Closure::<dyn FnMut(String, Option<Vec<u8>>)>::new(move |name, bytes| arrive(&ctx, name, bytes, Some(what)));
    pick_file(kinds, what == For::Add, done.into_js_value());
}
pub fn save_file(name: &str, bytes: &[u8]) {
    download(name, bytes);
}
pub fn save_settings(json: &str) {
    set_setting("hexapdf-settings", json);
}
/// Tells the Android app whether its back button has something to close here.
pub fn can_go_back(on: bool) {
    let _ = js_sys::Reflect::set(&js_sys::global(), &"hexaCanBack".into(), &on.into());
}
pub fn state(title: &str, unsaved: bool) {
    set_state(title, unsaved);
}

pub fn update(app: &mut App, ctx: &Context) {
    for f in ctx.input(|i| i.raw.dropped_files.clone()) {
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let name = f.path().to_string_lossy().to_string();
            let b = f.bytes_async().await.ok().map(|b| b.to_vec());
            arrive(&ctx, name, b, None);
        });
    }
    for (name, bytes, what) in INBOX.take() {
        let p = Path::new(&name);
        match (bytes, what) {
            (None, _) => app.error(format!("Cannot open {}. The browser cannot read this file.", file_name(p))),
            (Some(b), None) => app.dropped(p, b),
            // Work may have been started while the file was chosen.
            (Some(b), Some(For::Open)) => app.guard(Next::Open(p.into(), Arc::new(b))),
            (Some(b), Some(w)) => app.take(p, Arc::new(b), w, ""),
        }
    }
}

/// Unsaved work is stored in the browser from time to time.
#[derive(Default)]
pub struct Recovery {
    pub pages: Vec<crate::pdf::Page>,
    pub at: f64,
}
impl Recovery {
    pub fn store(&self, bytes: &[u8]) -> bool {
        store_work(bytes.into());
        true
    }
    pub fn clear(&self) {
        clear_work();
    }
    pub fn read(doc: &Path) -> Result<Vec<u8>, String> {
        LEFT.with_borrow(|l| l.get(doc).map(|w| w.1.clone())).ok_or_else(|| "it is gone".into())
    }
    pub fn time(doc: &Path) -> Option<String> {
        LEFT.with_borrow(|l| l.get(doc).map(|w| w.0.clone()))
    }
    pub fn discard(doc: &Path) {
        LEFT.with_borrow_mut(|l| l.remove(doc));
        discard_work(&doc.to_string_lossy());
    }
}

pub fn start() {
    crate::motion::detect();
    wasm_bindgen_futures::spawn_local(async {
        let mut app = App::new(None);
        app.settings = get_setting("hexapdf-settings").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        app.stored = app.settings.clone();
        app.recovery = Some(Recovery::default());
        let list = js_sys::Array::from(&left_work().await).to_vec();
        for w in list.chunks_exact(3) {
            let (key, time) = (w[0].as_string().unwrap_or_default(), w[1].as_string().unwrap_or_default());
            LEFT.with_borrow_mut(|l| l.insert(key.into(), (time, js_sys::Uint8Array::new(&w[2]).to_vec())));
        }
        let mut left: Vec<PathBuf> = LEFT.with_borrow(|l| l.keys().cloned().collect());
        if !left.is_empty() {
            left.sort();
            app.dialog = Dialog::Recover(left);
        }
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("app"))
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
            .expect("the page has a canvas");
        let options = eframe::WebOptions { wgpu_options: gpu::modest(), ..Default::default() };
        let r = eframe::WebRunner::new()
            .start(canvas, options, Box::new(|cc| {
                app.graphics = cc.wgpu_render_state.as_ref().map(|r| gpu::describe(&r.adapter.get_info())).unwrap_or_default();
                Ok(Box::new(Gui::new(cc, app)))
            }))
            .await;
        match r {
            Ok(()) => ready(),
            Err(e) => {
                web_sys::console::error_1(&e);
                failed("HexaPDF cannot draw here. It needs WebGPU or WebGL 2; turn on hardware acceleration in the browser's settings.");
            }
        }
    });
}
