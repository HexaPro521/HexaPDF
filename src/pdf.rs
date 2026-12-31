//! Reads PDF files, and builds a new one out of their pages. See `draw.rs` for how pages look.

use crate::forms::{self, Field, Fills};
use crate::mark::{BASE, FACE, FAINT, FONT, Kind, LINE, Mark, P, turned, turned_size, unturned};
use image::{Rgba, RgbaImage};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, content::Content, dictionary};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub const MAX_FILE: usize = 600 << 20;
/// Blacked out pages become pictures with this many dots per inch.
const DPI: f32 = 200.0;

/// A file that pages come from. It never changes.
pub struct Source {
    pub id: u64,
    pub name: String,
    /// Without a password.
    pub bytes: Arc<Vec<u8>>,
    /// Of each page as it is shown, in points.
    pub sizes: Vec<P>,
    /// What can be filled in.
    pub fields: Vec<Field>,
    /// It had a password. It is never stored without one behind the user's back.
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub id: u64,
    /// Which source, and which page of it.
    pub source: usize,
    pub page: usize,
    /// Quarter turns to the right.
    pub turn: u8,
    pub marks: Arc<Vec<Mark>>,
    /// What was filled in. The same for all pages of one source, because a field can be on several.
    pub fills: Arc<Fills>,
}

#[derive(Debug, PartialEq)]
pub enum OpenError {
    Password,
    Other(String),
}
fn other(e: impl std::fmt::Display) -> OpenError {
    OpenError::Other(e.to_string())
}

impl Source {
    pub fn open(name: &str, bytes: Vec<u8>, password: &str) -> Result<Source, OpenError> {
        if bytes.len() > MAX_FILE {
            return Err(other("The file is too large."));
        }
        if !bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
            return Err(other("This is not a PDF file."));
        }
        let doc = if password.is_empty() { Document::load_mem(&bytes) } else { Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password(password)) };
        let mut doc = match doc {
            Ok(d) if d.is_encrypted() => return Err(OpenError::Password),
            Ok(d) => d,
            Err(lopdf::Error::InvalidPassword | lopdf::Error::Decryption(lopdf::encryption::DecryptionError::IncorrectPassword)) => return Err(OpenError::Password),
            Err(e) => return Err(other(format!("The file is damaged: {e}."))),
        };
        let count = doc.get_pages().len();
        if count == 0 {
            return Err(other("There are no pages in it."));
        }
        let mut bytes = bytes;
        let locked = doc.was_encrypted();
        if locked {
            bytes = write(&mut doc).map_err(other)?;
        }
        // Both readers must see the same pages, or marks would land on the wrong one.
        let mut sizes = crate::draw::sizes(&bytes);
        if sizes.as_ref().is_none_or(|s| s.len() != count) {
            bytes = write(&mut doc).map_err(other)?;
            sizes = crate::draw::sizes(&bytes);
        }
        let sizes = sizes.filter(|s| s.len() == count).ok_or_else(|| other("The file is damaged: its pages cannot be read."))?;
        let fields = forms::read(&doc, &sizes);
        Ok(Source { id: crate::mark::fresh(), name: name.into(), bytes: Arc::new(bytes), sizes, fields, locked })
    }

    /// One page that is a picture, or an empty page.
    pub fn picture(name: &str, picture: Option<&RgbaImage>, size: P) -> Result<Source, String> {
        let mut doc = Document::with_version("1.7");
        let id = match picture {
            Some(i) => picture_page(&mut doc, i, size)?,
            None => doc.add_object(dictionary! { "Type" => "Page", "MediaBox" => vec![0.into(), 0.into(), size[0].into(), size[1].into()], "Resources" => Dictionary::new() }),
        };
        finish(&mut doc, &[id], Dictionary::new())?;
        Ok(Source { id: crate::mark::fresh(), name: name.into(), bytes: Arc::new(write(&mut doc)?), sizes: vec![size], fields: vec![], locked: false })
    }

    pub fn pages(&self, index: usize) -> Vec<Page> {
        (0..self.sizes.len()).map(|page| Page { id: crate::mark::fresh(), source: index, page, turn: 0, marks: Arc::default(), fills: Arc::default() }).collect()
    }
}

/// Reads a picture file, upright, and not larger than a page needs.
pub fn read_picture(bytes: &[u8]) -> Result<RgbaImage, String> {
    use image::ImageDecoder;
    let r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut d = r.into_decoder().map_err(|_| "This kind of picture cannot be read.".to_string())?;
    let turn = d.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let (w, h) = d.dimensions();
    if w as u64 * h as u64 > 150_000_000 {
        return Err("The picture is too large.".into());
    }
    let mut i = image::DynamicImage::from_decoder(d).map_err(|e| e.to_string())?;
    i.apply_orientation(turn);
    if i.width().max(i.height()) > 3500 {
        i = i.resize(3500, 3500, image::imageops::FilterType::Triangle);
    }
    Ok(i.into_rgba8())
}

fn write(doc: &mut Document) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    doc.save_to(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}
fn text(e: lopdf::Error) -> String {
    e.to_string()
}

/// Something of a page that it may also have from the groups of pages it is in.
fn inherited(doc: &Document, page: ObjectId, key: &[u8]) -> Option<Object> {
    let mut at = page;
    for _ in 0..64 {
        let d = doc.get_dictionary(at).ok()?;
        if let Ok(o) = d.get_deref(key, doc) {
            return Some(o.clone());
        }
        at = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}
fn rect(doc: &Document, page: ObjectId, key: &[u8]) -> Option<[f32; 4]> {
    let o = inherited(doc, page, key)?;
    let v: Vec<f32> = o.as_array().ok()?.iter().filter_map(|o| doc.dereference(o).ok()?.1.as_float().ok()).collect();
    let [a, b, c, d] = v[..] else { return None };
    Some([a.min(c), b.min(d), a.max(c), b.max(d)])
}
/// The part of the page that is shown.
pub fn shown(doc: &Document, page: ObjectId) -> [f32; 4] {
    let m = rect(doc, page, b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let Some(c) = rect(doc, page, b"CropBox") else { return m };
    let r = [m[0].max(c[0]), m[1].max(c[1]), m[2].min(c[2]), m[3].min(c[3])];
    if r[2] > r[0] && r[3] > r[1] { r } else { m }
}
fn rotation(doc: &Document, page: ObjectId) -> i64 {
    let r = inherited(doc, page, b"Rotate").and_then(|o| o.as_float().ok()).unwrap_or(0.0);
    ((r / 90.0).round() as i64).rem_euclid(4)
}

/// The file with its fields filled in, to be drawn.
pub fn filled(s: &Source, fills: &Fills) -> Result<Vec<u8>, String> {
    let mut doc = Document::load_mem(&s.bytes).map_err(text)?;
    forms::apply(&mut doc, fills)?;
    write(&mut doc)
}

/// Makes one PDF file out of pages.
pub fn build(sources: &[Arc<Source>], pages: &[Page]) -> Result<Vec<u8>, String> {
    if pages.is_empty() {
        return Err("There are no pages to save.".into());
    }
    let used: BTreeSet<usize> = pages.iter().map(|p| p.source).collect();
    let mut out = Document::with_version("1.7");
    let mut ids: HashMap<usize, Vec<ObjectId>> = HashMap::new();
    let mut whole = None;
    let mut fields = vec![];
    let mut form = Dictionary::new();
    for &s in &used {
        let src = sources.get(s).ok_or("A file is missing.")?;
        let mut doc = Document::load_mem(&src.bytes).map_err(text)?;
        if let Some(p) = pages.iter().find(|p| p.source == s && !p.fills.is_empty()) {
            forms::apply(&mut doc, &p.fills)?;
        }
        doc.renumber_objects_with(out.max_id + 1);
        let all: Vec<ObjectId> = doc.get_pages().into_values().collect();
        for &p in &all {
            let own: Vec<(&[u8], Option<Object>)> = [&b"Resources"[..], b"MediaBox", b"CropBox", b"Rotate"].map(|k| (k, inherited(&doc, p, k))).into();
            let d = doc.get_dictionary_mut(p).map_err(text)?;
            for (k, v) in own {
                if let (false, Some(v)) = (d.has(k), v) {
                    d.set(k, v);
                }
            }
        }
        if let Ok(f) = doc.catalog().and_then(|c| c.get_deref(b"AcroForm", &doc)).and_then(Object::as_dict) {
            if let Ok(a) = f.get_deref(b"Fields", &doc).and_then(Object::as_array) {
                fields.extend(a.clone());
            }
            // Signatures do not survive changes, and XFA describes pages that may be gone.
            for (k, v) in f.iter().filter(|(k, _)| !matches!(k.as_slice(), b"Fields" | b"XFA" | b"SigFlags" | b"CO")) {
                if !form.has(k) {
                    form.set(k.clone(), v.clone());
                }
            }
        }
        // Title, bookmarks and so on only make sense if everything they are about is still there.
        let kept: HashSet<usize> = pages.iter().filter(|p| p.source == s).map(|p| p.page).collect();
        if used.len() == 1 && kept.len() == all.len() && !pages.iter().any(blacked) {
            whole = Some((doc.catalog().map_err(text)?.clone(), doc.trailer.get(b"Info").ok().cloned()));
        }
        out.max_id = doc.max_id;
        out.objects.append(&mut doc.objects);
        ids.insert(s, all);
    }

    let mut font = None;
    let mut taken = HashSet::new();
    let mut kids = vec![];
    // A page may be there twice. The second one is made from what the page was before it got marks.
    let mut clean = HashMap::new();
    for p in pages {
        let id = *ids[&p.source].get(p.page).ok_or("A page is missing.")?;
        clean.insert(id, out.get_dictionary(id).map_err(text)?.clone());
    }
    for p in pages {
        let from = *ids[&p.source].get(p.page).ok_or("A page is missing.")?;
        let size = sources[p.source].sizes[p.page];
        if blacked(p) {
            let id = black_out(&mut out, sources, p, size)?;
            out.get_dictionary_mut(id).map_err(text)?.set("Rotate", p.turn as i64 % 4 * 90);
            kids.push(id);
            continue;
        }
        let id = if taken.insert(from) {
            from
        } else {
            let mut d: Dictionary = clean[&from].clone();
            // The fields of a form cannot be on two pages.
            let notes = d.remove(b"Annots");
            d.remove(b"StructParents");
            let id = out.add_object(d);
            let notes = notes.and_then(|n| out.dereference(&n).ok()?.1.as_array().ok().cloned()).unwrap_or_default();
            // So they become part of the page and stay as they are.
            let notes = forms::flat(&out, &notes);
            paint_notes(&mut out, id, &notes)?;
            id
        };
        kids.push(id);
        if p.marks.is_empty() && p.turn.is_multiple_of(4) {
            continue;
        }
        let own = rotation(&out, id);
        if !p.marks.is_empty() {
            put_marks(&mut out, id, size, &p.marks, &mut font)?;
        }
        out.get_dictionary_mut(id).map_err(text)?.set("Rotate", (own + p.turn as i64) % 4 * 90);
    }
    drop_pages(&mut out, &ids, &kids);

    let mut root = whole.as_ref().map(|w| w.0.clone()).unwrap_or_default();
    root.remove(b"AcroForm");
    root.remove(b"Perms");
    fields.retain(|f| f.as_reference().is_ok_and(|id| out.has_object(id)));
    if !fields.is_empty() {
        form.set("Fields", fields);
        root.set("AcroForm", form);
    }
    if let Some((_, Some(info))) = whole {
        out.trailer.set("Info", info);
    }
    finish(&mut out, &kids, root)?;
    write(&mut out)
}

fn blacked(p: &Page) -> bool {
    p.marks.iter().any(|m| matches!(m.kind, Kind::Black { .. }))
}

/// Takes out pages that are not wanted, with the fields and notes on them.
fn drop_pages(out: &mut Document, ids: &HashMap<usize, Vec<ObjectId>>, kids: &[ObjectId]) {
    let keep: HashSet<ObjectId> = kids.iter().copied().collect();
    let mut stay = HashSet::new();
    let mut gone = HashSet::new();
    for &p in ids.values().flatten() {
        let notes = out.get_dictionary(p).and_then(|d| d.get_deref(b"Annots", out)).and_then(Object::as_array);
        let notes: Vec<ObjectId> = notes.map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect()).unwrap_or_default();
        if keep.contains(&p) {
            stay.extend(notes);
        } else {
            gone.insert(p);
            gone.extend(notes);
        }
    }
    // A field that shows up on several pages stays while one of them does.
    let mut parents: Vec<ObjectId> = vec![];
    for id in gone.difference(&stay) {
        if let Some(Object::Dictionary(d)) = out.objects.remove(id)
            && let Ok(Object::Reference(p)) = d.get(b"Parent")
        {
            parents.push(*p);
        }
    }
    while let Some(p) = parents.pop() {
        let Some(Object::Dictionary(d)) = out.objects.get(&p) else { continue };
        let Ok(k) = d.get_deref(b"Kids", out).and_then(Object::as_array) else { continue };
        let left: Vec<Object> = k.iter().filter(|o| o.as_reference().is_ok_and(|id| out.has_object(id))).cloned().collect();
        if !left.is_empty() {
            if let Ok(d) = out.get_dictionary_mut(p) {
                d.set("Kids", left);
            }
        } else if let Some(Object::Dictionary(d)) = out.objects.remove(&p)
            && let Ok(Object::Reference(p)) = d.get(b"Parent")
        {
            parents.push(*p);
        }
    }
}

/// Makes the list of pages, and throws away what nothing uses.
fn finish(out: &mut Document, kids: &[ObjectId], mut root: Dictionary) -> Result<(), String> {
    let pages = out.new_object_id();
    for id in kids {
        out.get_dictionary_mut(*id).map_err(text)?.set("Parent", pages);
    }
    let list: Vec<Object> = kids.iter().map(|k| (*k).into()).collect();
    out.objects.insert(pages, dictionary! { "Type" => "Pages", "Count" => kids.len() as i64, "Kids" => list }.into());
    root.set("Type", "Catalog");
    root.set("Pages", pages);
    let root = out.add_object(root);
    out.trailer.set("Root", root);
    out.prune_objects();
    out.compress();
    Ok(())
}

// ---------------------------------------------------------------- marks

/// A page that is only a picture.
fn picture_page(doc: &mut Document, i: &RgbaImage, size: P) -> Result<ObjectId, String> {
    let flat = image::DynamicImage::ImageRgba8(on_white(i)).into_rgb8();
    let mut jpg = vec![];
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 90).encode_image(&flat).map_err(|e| e.to_string())?;
    let d = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => flat.width() as i64, "Height" => flat.height() as i64, "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "DCTDecode" };
    let img = doc.add_object(Stream::new(d, jpg).with_compression(false));
    let ops = doc.add_object(Stream::new(Dictionary::new(), format!("q {} 0 0 {} 0 0 cm /Im Do Q", size[0], size[1]).into_bytes()));
    Ok(doc.add_object(dictionary! {
        "Type" => "Page",
        "MediaBox" => vec![0.into(), 0.into(), size[0].into(), size[1].into()],
        "Resources" => dictionary! { "XObject" => dictionary! { "Im" => img } },
        "Contents" => ops,
    }))
}
fn on_white(i: &RgbaImage) -> RgbaImage {
    let mut o = RgbaImage::from_pixel(i.width(), i.height(), Rgba([255; 4]));
    image::imageops::overlay(&mut o, i, 0, 0);
    o
}

/// Draws the page as it is with its marks, paints the boxes into that picture, and makes a page of it.
fn black_out(out: &mut Document, sources: &[Arc<Source>], p: &Page, size: P) -> Result<ObjectId, String> {
    let rest: Vec<Mark> = p.marks.iter().filter(|m| !matches!(m.kind, Kind::Black { .. })).cloned().collect();
    let plain = Page { turn: 0, marks: Arc::new(rest), ..p.clone() };
    let bytes = build(sources, &[plain])?;
    // Very large pages get fewer dots, so that the picture stays usable.
    let scale = (DPI / 72.0).min(6000.0 / size[0].max(size[1]));
    let mut i = crate::draw::once(&bytes, 0, (size[0] * scale).round().max(1.0) as u32)?;
    let (kx, ky) = (i.width() as f32 / size[0], i.height() as f32 / size[1]);
    for m in p.marks.iter().filter(|m| matches!(m.kind, Kind::Black { .. })) {
        let b = m.bounds(size);
        // Outwards, so that no edge of a letter is left.
        let (l, t) = ((b[0] * kx).floor().max(0.0) as u32, (b[1] * ky).floor().max(0.0) as u32);
        let (r, d) = ((b[2] * kx).ceil().max(0.0) as u32, (b[3] * ky).ceil().max(0.0) as u32);
        for y in t..d.min(i.height()) {
            for x in l..r.min(i.width()) {
                i.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
    }
    picture_page(out, &i, size)
}

/// How many states the page leaves open, and how many it closes that it never opened.
fn open_states(doc: &Document, page: ObjectId) -> (usize, usize) {
    let (mut now, mut low) = (0i64, 0i64);
    if let Ok(c) = Content::decode(&doc.get_page_content(page)) {
        for o in &c.operations {
            match o.operator.as_str() {
                "q" => now += 1,
                "Q" => now -= 1,
                _ => {}
            }
            low = low.min(now);
        }
    }
    ((now - low) as usize, -low as usize)
}

/// The font, its file, the list of its letters, and the letters that were used.
pub type Letters = (ObjectId, ObjectId, ObjectId, BTreeMap<u16, char>);

/// Gives something a name on a page.
fn add_to(res: &mut Dictionary, doc: &Document, group: &str, start: &str, id: ObjectId) -> String {
    let mut d = res.get_deref(group.as_bytes(), doc).and_then(Object::as_dict).cloned().unwrap_or_default();
    // A file that was marked before already has such names.
    let name = (0..).map(|n| format!("{start}{n}")).find(|n| !d.has(n.as_bytes())).expect("there is always a free number");
    d.set(name.clone(), id);
    res.set(group, d);
    name
}
/// Paints on top of a page.
fn paint_on(doc: &mut Document, page: ObjectId, res: Dictionary, o: &str) -> Result<(), String> {
    let (open, missing) = open_states(doc, page);
    let before = doc.add_object(Stream::new(Dictionary::new(), "q ".repeat(missing + 1).into_bytes()));
    let after = doc.add_object(Stream::new(Dictionary::new(), format!("\n{}{o}", "Q ".repeat(open + 1)).into_bytes()));
    let old = doc.get_page_contents(page);
    let d = doc.get_dictionary_mut(page).map_err(text)?;
    d.set("Resources", res);
    d.set("Contents", [before].into_iter().chain(old).chain([after]).map(Object::from).collect::<Vec<_>>());
    Ok(())
}
fn paint_notes(doc: &mut Document, page: ObjectId, notes: &[(ObjectId, [f32; 6])]) -> Result<(), String> {
    if notes.is_empty() {
        return Ok(());
    }
    let mut res = inherited(doc, page, b"Resources").and_then(|o| o.as_dict().ok().cloned()).unwrap_or_default();
    let mut o = String::new();
    for (id, m) in notes {
        if let Ok(s) = doc.get_object_mut(*id).and_then(Object::as_stream_mut) {
            s.dict.set("Type", "XObject");
            s.dict.set("Subtype", "Form");
        }
        let name = add_to(&mut res, doc, "XObject", "HexaN", *id);
        o += &format!("q {} {} {} {} {} {} cm /{name} Do Q\n", m[0], m[1], m[2], m[3], m[4], m[5]);
    }
    paint_on(doc, page, res, &o)
}
/// From points of the page as it is shown to those of the file, which count from the bottom.
pub fn to_file(doc: &Document, page: ObjectId, size: P) -> [f32; 6] {
    let own = rotation(doc, page);
    let [x0, y0, x1, y1] = shown(doc, page);
    let k = (if own % 2 == 1 { y1 - y0 } else { x1 - x0 }) / size[0];
    match own {
        0 => [k, 0.0, 0.0, -k, x0, y1],
        1 => [0.0, k, k, 0.0, x0, y0],
        2 => [-k, 0.0, 0.0, k, x1, y0],
        _ => [0.0, -k, -k, 0.0, x1, y1],
    }
}

fn put_marks(doc: &mut Document, page: ObjectId, size: P, marks: &[Mark], font: &mut Option<Letters>) -> Result<(), String> {
    let mut res = inherited(doc, page, b"Resources").and_then(|o| o.as_dict().ok().cloned()).unwrap_or_default();
    let mut add = |doc: &Document, group: &str, start: &str, id: ObjectId| add_to(&mut res, doc, group, start, id);
    let m = to_file(doc, page, size);
    let mut o = format!("{} {} {} {} {} {} cm\n", m[0], m[1], m[2], m[3], m[4], m[5]);
    let mut letters = None;
    for m in marks {
        let c = m.color.map(|c| c as f32 / 255.0);
        let paint = format!("{0:.3} {1:.3} {2:.3} rg {0:.3} {1:.3} {2:.3} RG", c[0], c[1], c[2]);
        o += "q ";
        if m.faint {
            let g = doc.add_object(dictionary! { "Type" => "ExtGState", "ca" => FAINT, "CA" => FAINT });
            let name = add(doc, "ExtGState", "HexaA", g);
            o += &format!("/{name} gs ");
        }
        match &m.kind {
            Kind::Text { at, text, size: s } => {
                let f = font.get_or_insert_with(|| (doc.new_object_id(), doc.new_object_id(), doc.new_object_id(), BTreeMap::new()));
                let name = letters.get_or_insert_with(|| add(doc, "Font", "HexaF", f.0)).clone();
                let start = turned(*at, size, m.turn);
                let zero = unturned([0.0, 0.0], size, m.turn);
                let way = |p: P| { let q = unturned(p, size, m.turn); [q[0] - zero[0], q[1] - zero[1]] };
                let (right, down) = (way([1.0, 0.0]), way([0.0, 1.0]));
                o += &format!("{paint} BT /{name} {s} Tf\n");
                for (i, line) in text.split('\n').enumerate() {
                    let p = unturned([start[0], start[1] + s * (BASE + LINE * i as f32)], size, m.turn);
                    o += &format!("{} {} {} {} {} {} Tm <", right[0], right[1], -down[0], -down[1], p[0], p[1]);
                    for ch in line.chars() {
                        let g = FACE.glyph_index(ch).unwrap_or_default().0;
                        f.3.entry(g).or_insert(ch);
                        o += &format!("{g:04X}");
                    }
                    o += "> Tj\n";
                }
                o += "ET ";
            }
            Kind::Ink { lines, width } => {
                o += &format!("{paint} {width} w 1 J 1 j\n");
                for l in lines.iter().filter(|l| !l.is_empty()) {
                    o += &format!("{:.2} {:.2} m ", l[0][0], l[0][1]);
                    // A dot is a line to where it started.
                    for p in if l.len() == 1 { &l[..] } else { &l[1..] } {
                        o += &format!("{:.2} {:.2} l ", p[0], p[1]);
                    }
                    o += "S\n";
                }
            }
            Kind::Shade { a, b } => {
                let g = doc.add_object(dictionary! { "Type" => "ExtGState", "BM" => "Multiply" });
                let name = add(doc, "ExtGState", "HexaG", g);
                o += &format!("{paint} /{name} gs {} {} {} {} re f ", a[0], a[1], b[0] - a[0], b[1] - a[1]);
            }
            Kind::Frame { a, b, width } => o += &format!("{paint} {width} w {} {} {} {} re S ", a[0], a[1], b[0] - a[0], b[1] - a[1]),
            Kind::Image { picture, .. } => {
                let id = image_object(doc, &picture.rgba);
                let name = add(doc, "XObject", "HexaP", id);
                let c = m.corners(size);
                let from = c[3];
                o += &format!("{} {} {} {} {} {} cm /{name} Do ", c[2][0] - from[0], c[2][1] - from[1], c[0][0] - from[0], c[0][1] - from[1], from[0], from[1]);
            }
            Kind::Black { .. } => {}
        }
        o += "Q\n";
    }
    if let Some(f) = font {
        write_font(doc, f);
    }
    paint_on(doc, page, res, &o)
}

fn image_object(doc: &mut Document, i: &RgbaImage) -> ObjectId {
    let base = |space: &str| dictionary! { "Type" => "XObject", "Subtype" => "Image", "Width" => i.width() as i64, "Height" => i.height() as i64, "ColorSpace" => space, "BitsPerComponent" => 8 };
    let mut d = base("DeviceRGB");
    if i.pixels().any(|p| p[3] < 255) {
        let m = doc.add_object(Stream::new(base("DeviceGray"), i.pixels().map(|p| p[3]).collect()));
        d.set("SMask", m);
    }
    doc.add_object(Stream::new(d, i.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect()))
}

/// Puts the font into the file, with the letters that were used so far, so that text can be searched and copied.
pub fn write_font(doc: &mut Document, (id, file, words, used): &Letters) {
    let k = 1000.0 / FACE.units_per_em() as f32;
    let n = |v: i16| Object::from((v as f32 * k).round() as i64);
    if !doc.has_object(*file) {
        doc.objects.insert(*file, Stream::new(dictionary! { "Length1" => FONT.len() as i64 }, FONT.to_vec()).into());
    }
    let b = FACE.global_bounding_box();
    let about = dictionary! {
        "Type" => "FontDescriptor", "FontName" => "Inter-Regular", "Flags" => 4, "ItalicAngle" => 0, "StemV" => 80,
        "FontBBox" => vec![n(b.x_min), n(b.y_min), n(b.x_max), n(b.y_max)],
        "Ascent" => n(FACE.ascender()), "Descent" => n(FACE.descender()), "CapHeight" => n(FACE.capital_height().unwrap_or(FACE.ascender())),
        "FontFile2" => *file,
    };
    let widths: Vec<Object> = used.keys().flat_map(|g| {
        let w = FACE.glyph_hor_advance(ttf_parser::GlyphId(*g)).unwrap_or(0) as f32 * k;
        [(*g as i64).into(), vec![Object::from(w)].into()]
    }).collect();
    let inner = dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => "Inter-Regular", "CIDToGIDMap" => "Identity", "DW" => 600, "W" => widths,
        "CIDSystemInfo" => dictionary! { "Registry" => Object::string_literal("Adobe"), "Ordering" => Object::string_literal("Identity"), "Supplement" => 0 },
        "FontDescriptor" => doc.add_object(about),
    };
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    for part in used.iter().collect::<Vec<_>>().chunks(100) {
        map += &format!("{} beginbfchar\n", part.len());
        for (g, c) in part {
            map += &format!("<{g:04X}> <{}>\n", c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect::<String>());
        }
        map += "endbfchar\n";
    }
    map += "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n";
    doc.objects.insert(*words, Stream::new(Dictionary::new(), map.into_bytes()).into());
    let inner = doc.add_object(inner);
    doc.objects.insert(*id, dictionary! { "Type" => "Font", "Subtype" => "Type0", "BaseFont" => "Inter-Regular", "Encoding" => "Identity-H", "DescendantFonts" => vec![inner.into()], "ToUnicode" => *words }.into());
}

/// The size of a page as it is shown now.
pub fn size_of(sources: &[Arc<Source>], p: &Page) -> P {
    turned_size(sources[p.source].sizes[p.page], p.turn)
}
