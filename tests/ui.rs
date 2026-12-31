//! Uses the real window off-screen: with the mouse, the keys and by touch.
//! Pictures are left in target/tmp/shots.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Role, TouchDeviceId, TouchId, TouchPhase, Vec2, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexapdf::app::{App, Dialog, For, Next, Tool, View};
use hexapdf::{draw, mark::Kind, pdf::Source, ui::Gui};
use lopdf::{Document, Object, Stream, dictionary};
use std::path::{Path, PathBuf};

type H = Harness<'static, Gui>;

fn sample(words: &[&str]) -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let kids: Vec<Object> = words.iter().map(|w| {
        let c = d.add_object(Stream::new(dictionary! {}, format!("BT /F1 40 Tf 60 700 Td ({w}) Tj ET").into_bytes()));
        d.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "Contents" => c }).into()
    }).collect();
    d.objects.insert(pages, dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()], "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } } }.into());
    let root = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    d.trailer.set("Root", root);
    let mut out = vec![];
    d.save_to(&mut out).unwrap();
    out
}
fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn start(size: Vec2) -> H {
    let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(size).wgpu().build_eframe(|cc| {
        let mut app = App::new(None);
        app.settings.motion = Some(false);
        Gui::new(cc, app)
    });
    h.run_steps(4);
    h
}
fn with(d: &Path, words: &[&str], size: Vec2) -> H {
    let p = d.join("letter.pdf");
    std::fs::write(&p, sample(words)).unwrap();
    let mut h = start(size);
    app(&mut h).read(&p, For::Open);
    settle(&mut h);
    h
}
/// Until all pages are drawn.
fn settle(h: &mut H) {
    for _ in 0..25 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}
fn shot(h: &mut H, name: &str) {
    settle(h);
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join("shots");
    std::fs::create_dir_all(&d).unwrap();
    h.render().unwrap().save(d.join(format!("{name}.png"))).unwrap();
}
fn app(h: &mut H) -> &mut App {
    &mut h.state_mut().app
}
fn press(h: &mut H, name: &str) {
    h.get_by_label(name).click();
    h.run_steps(4);
}
fn key(h: &mut H, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.run_steps(3);
}
fn drag(h: &mut H, a: Pos2, b: Pos2) {
    h.event(Event::PointerMoved(a));
    h.step();
    h.event(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    for i in 1..=6 {
        h.event(Event::PointerMoved(a + (b - a) * (i as f32 / 6.0)));
        h.step();
    }
    h.event(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
}
fn click(h: &mut H, at: Pos2) {
    drag(h, at, at);
}
/// Where a point of the first page (595 x 842) is on the screen.
fn on_page(h: &H, x: f32, y: f32) -> Pos2 {
    let r: Rect = h.get_by_label("The page").rect();
    let k = ((r.width() - 24.0) / 595.0).min((r.height() - 24.0) / 842.0);
    r.center() + vec2(x - 297.5, y - 421.0) * k
}
fn words(p: &Path) -> Vec<String> {
    let d = Document::load(p).unwrap();
    d.get_pages().keys().map(|n| d.extract_text(&[*n]).unwrap().trim().to_string()).collect()
}
fn kinds(h: &mut H) -> Vec<Kind> {
    let a = app(h);
    a.pages[a.at].marks.iter().map(|m| m.kind.clone()).collect()
}
const WIDE: Vec2 = vec2(1280.0, 800.0);

#[test]
fn pages_are_chosen_sorted_and_saved() {
    let d = dir("pages");
    let mut h = start(WIDE);
    shot(&mut h, "start");
    let mut h = with(&d, &["one", "two", "three", "four"], WIDE);
    assert!(!app(&mut h).dirty());
    press(&mut h, "Page 3");
    h.get_by_label("Page 4").click_modifiers(Modifiers::COMMAND);
    h.run_steps(3);
    shot(&mut h, "pages");
    press(&mut h, "Earlier");
    press(&mut h, "Turn right");
    press(&mut h, "Page 4");
    key(&mut h, Modifiers::NONE, Key::Delete);
    let out = d.join("out.pdf");
    assert!(app(&mut h).save_to(&out));
    assert_eq!(words(&out), ["one", "three", "four"]);
    assert_eq!(Source::open("", std::fs::read(&out).unwrap(), "").unwrap().sizes, [[595.0, 842.0], [842.0, 595.0], [842.0, 595.0]]);
    // Everything can be taken back, also after saving.
    (0..3).for_each(|_| key(&mut h, Modifiers::COMMAND, Key::Z));
    assert!(app(&mut h).pages.iter().map(|p| (p.page, p.turn)).eq((0..4).map(|i| (i, 0))) && !app(&mut h).can_undo());
    // Carried with the mouse, the first page goes to the end.
    let (a, b) = (h.get_by_label("Page 1").rect().center(), h.get_by_label("Page 4").rect());
    drag(&mut h, a, pos2(b.right() - 5.0, b.center().y));
    assert!(app(&mut h).pages.iter().map(|p| p.page).eq([1, 2, 3, 0]));
}

#[test]
fn joins_and_splits() {
    let d = dir("join");
    let mut h = with(&d, &["one", "two"], WIDE);
    let (p, i) = (d.join("b.pdf"), d.join("photo.png"));
    std::fs::write(&p, sample(&["three"])).unwrap();
    image::RgbaImage::from_pixel(400, 200, image::Rgba([200, 40, 40, 255])).save(&i).unwrap();
    app(&mut h).read(&p, For::Add);
    app(&mut h).read(&i, For::Add);
    h.run_steps(3);
    app(&mut h).add_empty();
    shot(&mut h, "joined");
    assert!(app(&mut h).dirty());
    let out = d.join("parts");
    std::fs::create_dir(&out).unwrap();
    app(&mut h).split_to(&out, 2);
    assert_eq!(words(&out.join("letter 1.pdf")), ["one", "two"]);
    assert_eq!(words(&out.join("letter 2.pdf")), ["three", ""]);
    assert!(out.join("letter 3.pdf").exists());
    // Nothing is written over.
    app(&mut h).split_to(&out, 1);
    assert!(matches!(&app(&mut h).dialog, Dialog::Message(t) if t.contains("already")) && !out.join("letter 4.pdf").exists());
}

#[test]
fn writes_draws_and_blacks_out() {
    let d = dir("marks");
    let mut h = with(&d, &["PIN 4711", "two"], WIDE);
    press(&mut h, "Edit page");
    settle(&mut h);
    press(&mut h, "Write");
    let at = on_page(&h, 100.0, 300.0);
    click(&mut h, at);
    h.event(Event::Text("Approved, Zoë".into()));
    h.run_steps(3);
    assert!(matches!(&kinds(&mut h)[0], Kind::Text { text, at, .. } if text == "Approved, Zoë" && (at[0] - 100.0).abs() < 2.0));
    press(&mut h, "Larger");
    press(&mut h, "Colour 2");
    for (tool, a, b) in [("Highlight", (60.0, 330.0), (260.0, 350.0)), ("Box", (80.0, 280.0), (300.0, 380.0)), ("Draw", (100.0, 450.0), (300.0, 500.0))] {
        press(&mut h, tool);
        let (a, b) = (on_page(&h, a.0, a.1), on_page(&h, b.0, b.1));
        drag(&mut h, a, b);
    }
    press(&mut h, "Tick");
    let at = on_page(&h, 400.0, 300.0);
    click(&mut h, at);
    let k = kinds(&mut h);
    assert_eq!(k.len(), 5);
    assert!(matches!(&k[1], Kind::Shade { a, b } if (a[0] - 60.0).abs() < 2.0 && (b[1] - 350.0).abs() < 2.0), "{:?}", k[1]);
    // Moved, made larger, and taken back in one step each.
    press(&mut h, "Move");
    let (a, b) = (on_page(&h, 200.0, 475.0), on_page(&h, 250.0, 575.0));
    drag(&mut h, a, b);
    assert!(matches!(&kinds(&mut h)[3], Kind::Ink { lines, .. } if (lines[0][0][1] - 550.0).abs() < 3.0), "{:?}", kinds(&mut h));
    let (a, b) = (on_page(&h, 350.0, 600.0), on_page(&h, 450.0, 625.0));
    drag(&mut h, a, b);
    assert!(matches!(&kinds(&mut h)[3], Kind::Ink { lines, .. } if (lines[0].last().unwrap()[0] - 450.0).abs() < 6.0), "{:?}", kinds(&mut h)[3]);
    shot(&mut h, "marks");
    key(&mut h, Modifiers::COMMAND, Key::Z);
    key(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(kinds(&mut h), k);

    press(&mut h, "Black out");
    let (a, b) = (on_page(&h, 50.0, 90.0), on_page(&h, 300.0, 160.0));
    drag(&mut h, a, b);
    shot(&mut h, "black");
    let out = d.join("out.pdf");
    assert!(app(&mut h).save_to(&out));
    assert_eq!(words(&out), ["", "two"]);
    draw::once(&std::fs::read(&out).unwrap(), 0, 900).unwrap().save(d.parent().unwrap().join("shots/black-saved.png")).unwrap();
    // The opened file is still what it was.
    assert_eq!(words(&d.join("letter.pdf"))[0], "PIN 4711");
}

#[test]
fn text_looks_the_same_in_the_file() {
    let d = dir("same");
    let mut h = with(&d, &["x"], vec2(900.0, 1100.0));
    press(&mut h, "Edit page");
    app(&mut h).put(hexapdf::mark::Mark::new(Kind::Text { at: [80.0, 300.0], text: "Wide words and lines\nfit exactly".into(), size: 40.0 }, [230, 0, 0], 0));
    app(&mut h).mark = None;
    settle(&mut h);
    let r = h.get_by_label("The page").rect();
    let k = ((r.width() - 24.0) / 595.0).min((r.height() - 24.0) / 842.0);
    let zero = on_page(&h, 0.0, 0.0);
    let screen = h.render().unwrap();
    let out = d.join("out.pdf");
    assert!(app(&mut h).save_to(&out));
    let file = draw::once(&std::fs::read(&out).unwrap(), 0, 1190).unwrap();
    let red = |i: &image::RgbaImage, zero: Pos2, k: f32| {
        let p: Vec<(f32, f32)> = i.enumerate_pixels().filter(|(x, y, p)| p[0] > 180 && p[1] < 60 && *x as f32 > zero.x && *y as f32 > zero.y && (*y as f32) < zero.y + 800.0 * k).map(|(x, y, _)| ((x as f32 - zero.x) / k, (y as f32 - zero.y) / k)).collect();
        let f = |g: fn(&(f32, f32)) -> f32| p.iter().map(g).fold((f32::MAX, f32::MIN), |a, v| (a.0.min(v), a.1.max(v)));
        (f(|p| p.0), f(|p| p.1))
    };
    let (a, b) = (red(&screen, zero, k), red(&file, Pos2::ZERO, 2.0));
    for (a, b) in [(a.0.0, b.0.0), (a.0.1, b.0.1), (a.1.0, b.1.0), (a.1.1, b.1.1)] {
        assert!((a - b).abs() < 1.5, "{a} {b}");
    }
}

#[test]
fn asks_before_work_is_lost_and_for_passwords() {
    let d = dir("ask");
    let mut h = with(&d, &["one", "two"], WIDE);
    press(&mut h, "Page 1");
    key(&mut h, Modifiers::NONE, Key::Delete);
    app(&mut h).guard(Next::Quit);
    h.run_steps(3);
    shot(&mut h, "unsaved");
    press(&mut h, "Cancel");
    assert!(!app(&mut h).quit && app(&mut h).dialog == Dialog::None);
    app(&mut h).guard(Next::Quit);
    h.run_steps(3);
    press(&mut h, "Don't save");
    assert!(app(&mut h).quit);

    let mut h = start(WIDE);
    let mut doc = Document::load_mem(&sample(&["locked"])).unwrap();
    doc.trailer.set("ID", vec![Object::string_literal("0123456789abcdef"), Object::string_literal("0123456789abcdef")]);
    let v = lopdf::EncryptionVersion::V2 { document: &doc, owner_password: "boss", user_password: "me", key_length: 128, permissions: lopdf::Permissions::all() };
    let v = lopdf::EncryptionState::try_from(v).unwrap();
    doc.encrypt(&v).unwrap();
    let p = d.join("locked.pdf");
    doc.save(&p).unwrap();
    app(&mut h).read(&p, For::Open);
    h.run_steps(4);
    h.event(Event::Text("you".into()));
    h.run_steps(2);
    h.get_all_by_label("Open").last().unwrap().click();
    h.run_steps(4);
    h.get_by_label("That is not the password.");
    shot(&mut h, "password");
    h.get_by_role_and_label(Role::TextInput, "Password").click();
    h.run_steps(3);
    key(&mut h, Modifiers::COMMAND, Key::A);
    h.event(Event::Text("me".into()));
    h.run_steps(2);
    key(&mut h, Modifiers::NONE, Key::Enter);
    h.run_steps(4);
    assert_eq!(app(&mut h).pages.len(), 1);
}

/// Everything fits on a small screen and works with fingers.
#[test]
fn phone() {
    let d = dir("phone");
    let mut h = start(vec2(390.0, 844.0));
    shot(&mut h, "phone-start");
    let mut h = with(&d, &["one", "two", "three", "four", "five"], vec2(390.0, 844.0));
    let touch = |h: &mut H, id: u64, phase, pos| {
        h.event(Event::Touch { device_id: TouchDeviceId(1), id: TouchId(id), phase, pos, force: None });
    };
    let at = h.get_by_label("Page 2").rect().center();
    touch(&mut h, 1, TouchPhase::Start, at);
    h.run_steps(2);
    touch(&mut h, 1, TouchPhase::End, at);
    h.run_steps(2);
    app(&mut h).chosen.clear();
    // Tapping chooses more and more pages.
    press(&mut h, "Page 2");
    press(&mut h, "Page 3");
    assert_eq!(app(&mut h).chosen.len(), 2);
    shot(&mut h, "phone-pages");
    press(&mut h, "Edit page");
    assert_eq!((app(&mut h).view(), app(&mut h).at), (View::Edit, 1));
    settle(&mut h);
    let small = h.get_by_label("The page").rect();
    assert!(small.width() <= 390.0 && small.height() > 400.0);

    press(&mut h, "Sign");
    let r = h.get_by_label("Signature").rect();
    let on = |x: f32, y: f32| r.min + vec2(x * r.width(), y * r.height());
    drag(&mut h, on(0.2, 0.7), on(0.5, 0.2));
    drag(&mut h, on(0.4, 0.3), on(0.8, 0.6));
    shot(&mut h, "phone-sign");
    press(&mut h, "Put on the page");
    let k = kinds(&mut h);
    assert!(matches!(&k[0], Kind::Ink { lines, .. } if lines.len() == 2 && lines[0].len() > 3), "{k:?}");
    assert_eq!(app(&mut h).settings.signature, None);
    shot(&mut h, "phone-signed");

    // Two fingers make the page larger and draw nothing.
    app(&mut h).tool = Some(Tool::Pen);
    let c = small.center();
    touch(&mut h, 1, TouchPhase::Start, c - vec2(30.0, 0.0));
    touch(&mut h, 2, TouchPhase::Start, c + vec2(30.0, 0.0));
    h.run_steps(2);
    for i in 1..8 {
        touch(&mut h, 1, TouchPhase::Move, c - vec2(30.0 + 8.0 * i as f32, 0.0));
        touch(&mut h, 2, TouchPhase::Move, c + vec2(30.0 + 8.0 * i as f32, 0.0));
        h.step();
    }
    touch(&mut h, 1, TouchPhase::End, c);
    touch(&mut h, 2, TouchPhase::End, c);
    h.run_steps(3);
    assert_eq!(kinds(&mut h).len(), 1);
    shot(&mut h, "phone-large");
}

#[test]
fn a_form_is_filled_in_with_keys_and_clicks() {
    let d = dir("form");
    let p = d.join("form.pdf");
    let mut f = Document::load_mem(&sample(&["Form"])).unwrap();
    let page = f.get_pages()[&1];
    let s = Object::string_literal;
    let at = |y: i64, w: i64| vec![Object::from(60), y.into(), (60 + w).into(), (y + 24).into()];
    let ids: Vec<Object> = [
        dictionary! { "FT" => "Tx", "T" => s("name"), "Rect" => at(600, 300) },
        dictionary! { "FT" => "Btn", "T" => s("ok"), "Rect" => at(550, 24) },
        dictionary! { "FT" => "Ch", "Ff" => 1 << 17, "T" => s("fruit"), "Opt" => vec![s("Apple"), s("Pear")], "Rect" => at(500, 200) },
    ].into_iter().map(|mut w| { w.set("Subtype", "Widget"); w.set("MK", dictionary! { "BC" => vec![0.5.into()] }); f.add_object(w).into() }).collect();
    f.get_dictionary_mut(page).unwrap().set("Annots", ids.clone());
    f.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => ids });
    f.save(&p).unwrap();

    let mut h = start(WIDE);
    app(&mut h).read(&p, For::Open);
    settle(&mut h);
    h.get_by_label_contains("This is a form");
    press(&mut h, "Edit page");
    settle(&mut h);
    let q = on_page(&h, 100.0, 842.0 - 612.0);
    click(&mut h, q);
    h.event(Event::Text("Ada Lovelace".into()));
    h.run_steps(3);
    // On with Tab, and a tick with the space bar.
    key(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(app(&mut h).field().unwrap().name, "ok");
    let q = on_page(&h, 70.0, 842.0 - 562.0);
    click(&mut h, q);
    key(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(app(&mut h).field().unwrap().name, "fruit");
    h.get_by_role(Role::ComboBox).click();
    h.run_steps(4);
    press(&mut h, "Pear");
    settle(&mut h);
    shot(&mut h, "form");
    let out = d.join("filled.pdf");
    assert!(app(&mut h).save_to(&out) && !app(&mut h).dirty());
    let read = Source::open("x", std::fs::read(&out).unwrap(), "").unwrap();
    assert_eq!(read.fields.iter().map(|f| f.value.as_str()).collect::<Vec<_>>(), ["Ada Lovelace", "Yes", "Pear"]);
    // Each answer is one step back.
    for left in [2, 1, 0] {
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(app(&mut h).pages[0].fills.len(), left);
    }
    // On a phone, by touch.
    let mut h = start(vec2(390.0, 780.0));
    app(&mut h).read(&out, For::Open);
    settle(&mut h);
    press(&mut h, "Edit page");
    settle(&mut h);
    let q = on_page(&h, 100.0, 842.0 - 612.0);
    click(&mut h, q);
    shot(&mut h, "form-phone");
    let r = h.get_by_label("Next field").rect();
    assert!(r.right() <= 390.0 && h.get_by_label("Previous field").rect().left() >= 0.0);
}

#[test]
fn numbers_and_words_on_all_pages() {
    let d = dir("numbers");
    let mut h = with(&d, &["one", "two", "three"], WIDE);
    press(&mut h, "Page 2");
    press(&mut h, "Turn right");
    press(&mut h, "Choose none");
    press(&mut h, "Edit");
    h.get_by_label_contains("Page numbers…").click();
    h.run_steps(4);
    press(&mut h, "# of ##");
    press(&mut h, "None on the first page");
    shot(&mut h, "numbers");
    press(&mut h, "Add");
    let out = d.join("out.pdf");
    assert!(app(&mut h).save_to(&out));
    let w = words(&out);
    assert!(w[0] == "one" && w[1].contains("2 of 3") && w[2].contains("3 of 3"), "{w:?}");
    // Upright at the bottom, in the middle, also on the page that lies on its side.
    for i in [1, 2] {
        let a = app(&mut h);
        let (p, size) = (&a.pages[i], a.sources[a.pages[i].source].sizes[a.pages[i].page]);
        let seen = hexapdf::mark::turned_size(size, p.turn);
        let c = p.marks[0].corners(size).map(|c| hexapdf::mark::turned(c, size, p.turn));
        assert!((c[0][0] + c[1][0] - seen[0]).abs() < 0.5 && c[2][1] < seen[1] - 20.0 && c[2][1] > seen[1] - 40.0, "{c:?} {seen:?}");
    }
    press(&mut h, "Edit");
    h.get_by_label_contains("Words across the pages…").click();
    h.run_steps(4);
    press(&mut h, "CONFIDENTIAL");
    press(&mut h, "Add");
    settle(&mut h);
    shot(&mut h, "across");
    assert!(app(&mut h).save_to(&out));
    let b = std::fs::read(&out).unwrap();
    let i = hexapdf::draw::once(&b, 0, 595).unwrap();
    // Faint: reddish, but nowhere strong.
    let red = i.pixels().map(|p| p[0].saturating_sub(p[1])).max().unwrap();
    assert!((25..60).contains(&red), "{red}");
    i.save(d.join("across.png")).unwrap();
    key(&mut h, Modifiers::COMMAND, Key::Z);
    key(&mut h, Modifiers::COMMAND, Key::Z);
    assert!(app(&mut h).pages.iter().all(|p| p.marks.is_empty()));
}
/// After a crash the pages, marks, pictures and turns are there again, and a saved file leaves nothing behind.
#[test]
fn work_survives_a_crash() {
    use hexapdf::recovery::Recovery;
    let d = dir("crash");
    let open = |data: &Path| {
        let data = data.to_path_buf();
        let mut h = Harness::builder().with_step_dt(1.0 / 60.0).with_size(vec2(1000.0, 700.0)).wgpu().build_eframe(move |cc| {
            let mut app = App::new(Some(data));
            app.settings.motion = Some(false);
            Gui::new(cc, app)
        });
        h.run_steps(3);
        h
    };
    let kept = d.join("recovery");
    let files = || std::fs::read_dir(&kept).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "work")).count();
    let letter = d.join("letter.pdf");
    std::fs::write(&letter, sample(&["one", "two"])).unwrap();
    let mut h = open(&d);
    app(&mut h).read(&letter, For::Open);
    settle(&mut h);
    let a = app(&mut h);
    a.pages.remove(0);
    a.pages[0].turn = 1;
    a.words(&hexapdf::app::Words::across());
    a.view = Some(View::Edit);
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbaImage::from_pixel(8, 6, image::Rgba([10, 200, 30, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
    a.take(Path::new("green.png"), std::sync::Arc::new(png.into_inner()), For::Picture, "");
    assert_eq!(a.pages[0].marks.len(), 2);
    a.now = 100.0;
    a.commit();
    a.autosave();
    let before = (a.pages.clone(), a.path.clone());
    assert_eq!(files(), 1);
    // A crash: nothing is tidied up, and the lock is gone with the program.
    let r = app(&mut h).recovery.take().unwrap();
    let copy = std::fs::read(&r.file).unwrap();
    let left = kept.join("1-1.work");
    drop(r);
    drop(h);
    std::fs::write(&left, copy).unwrap();
    std::fs::write(left.with_extension("lock"), "").unwrap();

    let mut h = open(&d);
    assert_eq!(app(&mut h).dialog, Dialog::Recover(vec![left.clone()]));
    shot(&mut h, "recover");
    press(&mut h, "Recover");
    settle(&mut h);
    let a = app(&mut h);
    assert_eq!((a.pages.clone(), a.path.clone()), before);
    assert!(a.dirty() && !left.exists());
    let new = hexapdf::mark::fresh();
    assert!(a.pages.iter().all(|p| p.id < new && p.marks.iter().all(|m| m.id < new)));
    a.now = 200.0;
    a.autosave();
    assert_eq!(files(), 1);
    assert!(a.save_to(&d.join("done.pdf")));
    a.autosave();
    assert_eq!(files(), 0);
    assert!(hexapdf::work::read(b"HexaPDF work 1\nnonsense").is_none());
    let _ = Recovery::time(&left);
}
