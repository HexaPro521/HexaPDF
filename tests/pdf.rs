//! Makes real files, changes them, and looks at the result with another reader.

use hexapdf::mark::{Kind, Mark, P, Picture};
use hexapdf::pdf::{OpenError, Page, Source, build};
use hexapdf::draw;
use image::{Rgba, RgbaImage};
use lopdf::{Document, Object, Stream, dictionary};
use std::sync::Arc;

/// A file with a word on each page, in the lower left corner of the shown part.
pub fn sample(words: &[&str], rotate: i64, media: [i64; 4]) -> Vec<u8> {
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let font = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let kids: Vec<Object> = words.iter().map(|w| {
        // It leaves a state open and moved, as some programs do.
        let c = d.add_object(Stream::new(dictionary! {}, format!("BT /F1 24 Tf {} {} Td ({w}) Tj ET q 3 0 0 3 50 50 cm", media[0] + 20, media[1] + 30).into_bytes()));
        d.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "Contents" => c }).into()
    }).collect();
    d.objects.insert(pages, dictionary! {
        "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => kids, "Rotate" => rotate,
        "MediaBox" => media.map(Object::from).to_vec(),
        "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
    }.into());
    let root = d.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
    let info = d.add_object(dictionary! { "Title" => Object::string_literal("About SECRETS") });
    d.trailer.set("Root", root);
    d.trailer.set("Info", info);
    let mut out = vec![];
    d.save_to(&mut out).unwrap();
    out
}
fn open(b: Vec<u8>) -> Arc<Source> {
    Arc::new(Source::open("a.pdf", b, "").unwrap_or_else(|e| panic!("{e:?}")))
}
fn words(b: &[u8]) -> Vec<String> {
    let d = Document::load_mem(b).unwrap();
    d.get_pages().keys().map(|n| d.extract_text(&[*n]).unwrap().trim().to_string()).collect()
}
/// The box around everything that is close to a colour, in points.
fn found(i: &RgbaImage, c: [u8; 3], scale: f32) -> Option<[f32; 4]> {
    let mut b: Option<[f32; 4]> = None;
    for (x, y, p) in i.enumerate_pixels() {
        if (0..3).all(|k| p[k].abs_diff(c[k]) < 40) {
            let (x, y) = (x as f32 / scale, y as f32 / scale);
            b = Some(b.map_or([x, y, x, y], |b| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]));
        }
    }
    b
}
const A5: [i64; 4] = [0, 0, 420, 595];
const RED: [u8; 3] = [230, 0, 0];

#[test]
fn joins_sorts_and_drops_pages() {
    let s = [open(sample(&["one", "two", "three"], 0, A5)), open(sample(&["four"], 90, A5))];
    let (a, b) = (s[0].pages(0), s[1].pages(1));
    let out = build(&s, &[a[2].clone(), b[0].clone(), a[0].clone(), a[2].clone()]).unwrap();
    assert_eq!(words(&out), ["three", "four", "one", "three"]);
    // Nothing of the page that was left out is in the file.
    assert!(!everything(&out).contains("(two)"));
    let again = open(out);
    assert_eq!(again.sizes, [[420.0, 595.0], [595.0, 420.0], [420.0, 595.0], [420.0, 595.0]]);
    // An unchanged file keeps its title.
    assert!(everything(&build(&s, &a).unwrap()).contains("About SECRETS"));
}

/// All content of a file, unpacked.
fn everything(b: &[u8]) -> String {
    let mut d = Document::load_mem(b).unwrap();
    d.decompress();
    let mut out = vec![];
    d.save_to(&mut out).unwrap();
    String::from_utf8_lossy(&out).to_string()
}

#[test]
fn marks_land_where_they_were_put() {
    // Turned by the file, turned by the app, and with a corner that is not at zero.
    for rotate in [0, 90, 180, 270] {
        for turn in 0..4u8 {
            let s = [open(sample(&["page"], rotate, [100, 50, 520, 645]))];
            let size = s[0].sizes[0];
            let mut p = s[0].pages(0).remove(0);
            p.turn = turn;
            let (a, b): (P, P) = ([60.0, 40.0], [160.0, 70.0]);
            p.marks = Arc::new(vec![
                Mark::new(Kind::Frame { a, b, width: 2.0 }, RED, turn),
                Mark::new(Kind::Text { at: [200.0, 200.0], text: "Hello".into(), size: 30.0 }, [0, 0, 230], turn),
                Mark::new(Kind::Image { a: [300.0, 300.0], b: [340.0, 340.0], picture: Picture::new(RgbaImage::from_fn(20, 20, |x, y| if x < 10 && y < 10 { Rgba([0, 200, 0, 255]) } else { Rgba([255, 0, 255, 255]) })) }, RED, turn),
            ]);
            let text = p.marks[1].bounds(size);
            let out = build(&s, &[p]).unwrap();
            let d = Document::load_mem(&out).unwrap();
            assert!(d.extract_text(&[1]).unwrap().contains("Hello"));
            let i = draw::once(&out, 0, (hexapdf::mark::turned_size(size, turn)[0] * 2.0) as u32).unwrap();
            let at = |a: P, b: P| {
                let (a, b) = (hexapdf::mark::turned(a, size, turn), hexapdf::mark::turned(b, size, turn));
                [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
            };
            let near = |got: Option<[f32; 4]>, want: [f32; 4], off: f32| {
                let got = got.expect("it is drawn");
                assert!((0..4).all(|i| (got[i] - want[i]).abs() < off), "{rotate} {turn}: {got:?} is not {want:?}");
            };
            near(found(&i, RED, 2.0), at(a, b), 2.0);
            // Letters fill their box from side to side, but not up to the top. Upright, that is where they were put.
            let t = at([text[0], text[1]], [text[2], text[3]]);
            let g = found(&i, [0, 0, 230], 2.0).unwrap();
            assert!((g[0] - t[0]).abs() < 4.0 && (g[2] - t[2]).abs() < 4.0 && g[1] > t[1] && g[3] < t[3], "{g:?} {t:?}");
            // The green corner is at the top left as it was put on the page.
            let g = found(&i, [0, 200, 0], 2.0).unwrap();
            let all = at([300.0, 300.0], [340.0, 340.0]);
            assert!((g[0] - all[0]).abs() < 2.0 && (g[1] - all[1]).abs() < 2.0, "{rotate} {turn}: {g:?} {all:?}");
        }
    }
}

#[test]
fn marks_twice_and_highlights() {
    let s = [open(sample(&["page"], 0, A5))];
    let put = |s: &[Arc<Source>], t: &str, y: f32| {
        let mut p = s[0].pages(0).remove(0);
        p.marks = Arc::new(vec![
            Mark::new(Kind::Text { at: [50.0, y], text: t.into(), size: 20.0 }, RED, 0),
            Mark::new(Kind::Shade { a: [10.0, 540.0], b: [200.0, 580.0] }, [255, 230, 0], 0),
        ]);
        // The page twice, once without anything on it.
        let plain = s[0].pages(0).remove(0);
        build(s, &[p, plain]).unwrap()
    };
    let first = put(&s, "Ärger, 5 €", 100.0);
    assert_eq!(words(&first)[1], "page");
    let second = put(&[open(first)], "second", 200.0);
    let t = words(&second);
    assert!(t[0].contains("Ärger, 5 €") && t[0].contains("second"), "{t:?}");
    // The word below the highlight stays black on yellow.
    let i = draw::once(&second, 0, 420).unwrap();
    let on = image::imageops::crop_imm(&i, 10, 540, 190, 40).to_image();
    assert!(found(&on, [0, 0, 0], 1.0).is_some() && found(&on, [255, 230, 0], 1.0).is_some());
}

#[test]
fn black_removes_what_is_below() {
    let s = [open(sample(&["SECRETS", "public"], 0, A5))];
    let mut p: Vec<Page> = s[0].pages(0);
    p[0].turn = 1;
    p[0].marks = Arc::new(vec![
        Mark::new(Kind::Text { at: [15.0, 540.0], text: "HIDDEN".into(), size: 20.0 }, RED, 0),
        Mark::new(Kind::Black { a: [10.0, 530.0], b: [200.0, 580.0] }, [0; 3], 0),
    ]);
    let out = build(&s, &p).unwrap();
    let all = everything(&out);
    assert!(!all.contains("SECRETS") && !all.contains("HIDDEN"));
    assert_eq!(words(&out), ["", "public"]);
    let i = draw::once(&out, 0, 595).unwrap();
    assert_eq!((i.width(), i.height()), (595, 420));
    // Turned to the right, the bottom left corner is at the top left.
    let b = found(&i, [0; 3], 1.0).unwrap();
    assert!((b[0] - 15.0).abs() < 2.0 && (b[1] - 10.0).abs() < 2.0 && (b[2] - 65.0).abs() < 2.0 && (b[3] - 200.0).abs() < 2.0, "{b:?}");
    let inside = image::imageops::crop_imm(&i, 18, 13, 44, 184).to_image();
    assert!(inside.pixels().all(|p| p[0] < 12 && p[1] < 12 && p[2] < 12));
}

#[test]
fn passwords_pictures_and_damage() {
    let mut d = Document::load_mem(&sample(&["locked"], 0, A5)).unwrap();
    d.trailer.set("ID", vec![Object::string_literal("0123456789abcdef"), Object::string_literal("0123456789abcdef")]);
    let v = lopdf::EncryptionVersion::V2 { document: &d, owner_password: "boss", user_password: "me", key_length: 128, permissions: lopdf::Permissions::all() };
    let state = lopdf::EncryptionState::try_from(v).unwrap();
    d.encrypt(&state).unwrap();
    let mut b = vec![];
    d.save_to(&mut b).unwrap();
    assert_eq!(Source::open("x", b.clone(), "").err(), Some(OpenError::Password));
    assert_eq!(Source::open("x", b.clone(), "wrong").err(), Some(OpenError::Password));
    let s = [Arc::new(Source::open("x", b, "me").unwrap())];
    assert_eq!(words(&build(&s, &s[0].pages(0)).unwrap()), ["locked"]);

    assert!(matches!(Source::open("x", b"hello".to_vec(), ""), Err(OpenError::Other(_))));
    let cut = sample(&["page"], 0, A5);
    let _ = Source::open("x", cut[..cut.len() / 2].to_vec(), "");

    let i = RgbaImage::from_pixel(30, 20, Rgba([230, 0, 0, 255]));
    let s = Source::picture("p", Some(&i), [300.0, 200.0]).unwrap();
    assert!(found(&draw::once(&s.bytes, 0, 300).unwrap(), RED, 1.0).unwrap()[2] > 297.0);
    assert_eq!(draw::sizes(&Source::picture("empty", None, [420.0, 595.0]).unwrap().bytes).unwrap(), [[420.0, 595.0]]);
}

/// A form with one field per page: filled in fields stay, those of removed pages go.
#[test]
fn forms_stay_forms() {
    let mut d = Document::load_mem(&sample(&["a", "b"], 0, A5)).unwrap();
    let mut fields = vec![];
    for (n, p) in d.get_pages() {
        let f = d.add_object(dictionary! { "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal(format!("field{n}")), "V" => Object::string_literal(format!("value{n}")), "Rect" => vec![10.into(), 10.into(), 90.into(), 30.into()], "P" => p });
        d.get_dictionary_mut(p).unwrap().set("Annots", vec![f.into()]);
        fields.push(Object::from(f));
    }
    d.catalog_mut().unwrap().set("AcroForm", dictionary! { "Fields" => fields });
    let mut b = vec![];
    d.save_to(&mut b).unwrap();
    let s = [open(b)];
    let out = build(&s, &s[0].pages(0)[1..]).unwrap();
    let d = Document::load_mem(&out).unwrap();
    let f = d.catalog().unwrap().get_deref(b"AcroForm", &d).unwrap().as_dict().unwrap().get(b"Fields").unwrap().as_array().unwrap().len();
    assert_eq!(f, 1);
    let all = everything(&out);
    assert!(all.contains("value2") && !all.contains("value1"));
}
