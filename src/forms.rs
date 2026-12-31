//! Fields of forms: what there is to fill in, and how the file looks afterwards.

use crate::mark::{BASE, FACE, P, width};
use crate::pdf::{Letters, to_file, write_font};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::collections::BTreeMap;

/// What was filled in, by field. For ticks it is the name of the state.
pub type Fills = BTreeMap<ObjectId, String>;
pub const OFF: &str = "Off";

#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// With several lines, and how many letters at most (0: any).
    Text { lines: bool, most: usize },
    /// On or off.
    Tick,
    /// One out of several places on the page.
    Radio,
    /// What is stored and what is shown. Free: something else may be written.
    Choice { options: Vec<(String, String)>, free: bool, list: bool },
}

/// One place on a page. A field can have several.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub id: ObjectId,
    pub note: ObjectId,
    pub page: usize,
    /// Left, top, right, bottom, as for marks.
    pub rect: [f32; 4],
    pub name: String,
    pub ask: Ask,
    /// The state that means it is ticked.
    pub on: String,
    pub value: String,
}

/// Names in files are bytes, which need not be proper text.
fn name(b: &[u8]) -> String {
    b.iter().map(|b| *b as char).collect()
}
fn name_object(t: &str) -> Object {
    Object::Name(t.chars().map(|c| c as u8).collect())
}
fn words(o: &Object) -> Option<String> {
    match o {
        Object::Name(n) => Some(name(n)),
        _ => lopdf::decode_text_string(o).ok().map(|t| t.replace("\r\n", "\n").replace('\r', "\n")),
    }
}
/// Something of a field that it may have from the ones above it.
fn above(doc: &Document, id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut at = id;
    for _ in 0..32 {
        let d = doc.get_dictionary(at).ok()?;
        if let Ok(o) = d.get_deref(key, doc) {
            return Some(o.clone());
        }
        at = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}
fn form<'a>(doc: &'a Document) -> Option<&'a Dictionary> {
    doc.catalog().ok()?.get_deref(b"AcroForm", doc).ok()?.as_dict().ok()
}
fn numbers(doc: &Document, o: &Object) -> Vec<f32> {
    o.as_array().map(|a| a.iter().filter_map(|o| doc.dereference(o).ok()?.1.as_float().ok()).collect()).unwrap_or_default()
}
fn rect(doc: &Document, d: &Dictionary) -> Option<[f32; 4]> {
    let v = numbers(doc, d.get_deref(b"Rect", doc).ok()?);
    let [a, b, c, e] = v[..] else { return None };
    Some([a.min(c), b.min(e), a.max(c), b.max(e)])
}
/// The looks a place can have, except for "off".
fn states(doc: &Document, d: &Dictionary) -> Option<String> {
    let ap = d.get_deref(b"AP", doc).ok()?.as_dict().ok()?;
    [&b"N"[..], b"D"].iter().find_map(|k| ap.get_deref(k, doc).ok()?.as_dict().ok()?.iter().map(|(k, _)| name(k)).find(|k| k != OFF))
}

/// All places that can be filled in, page after page.
pub fn read(doc: &Document, sizes: &[P]) -> Vec<Field> {
    let mut out = vec![];
    if form(doc).is_none() {
        return out;
    }
    for (page, id) in doc.get_pages().into_values().enumerate() {
        let Some(size) = sizes.get(page) else { break };
        let notes = doc.get_dictionary(id).and_then(|d| d.get_deref(b"Annots", doc)).and_then(Object::as_array);
        let notes: Vec<ObjectId> = notes.map(|a| a.iter().filter_map(|o| o.as_reference().ok()).collect()).unwrap_or_default();
        let m = to_file(doc, id, *size);
        for note in notes {
            out.extend(place(doc, note, page, m));
        }
    }
    out
}
fn place(doc: &Document, note: ObjectId, page: usize, m: [f32; 6]) -> Option<Field> {
    let d = doc.get_dictionary(note).ok()?;
    if d.get(b"Subtype").and_then(Object::as_name).ok()? != b"Widget" {
        return None;
    }
    let number = |k: &[u8]| above(doc, note, k).and_then(|o| o.as_i64().ok()).unwrap_or(0);
    // Hidden places, and fields that must not be changed.
    let (look, flags) = (d.get(b"F").and_then(Object::as_i64).unwrap_or(0), number(b"Ff"));
    if look & (2 | 32) != 0 || flags & 1 != 0 {
        return None;
    }
    // Without a name of its own, it is one of several places of the field above.
    let id = if d.has(b"T") { note } else { d.get(b"Parent").and_then(Object::as_reference).unwrap_or(note) };
    let has = |bit: u32| flags >> (bit - 1) & 1 == 1;
    let kind = above(doc, note, b"FT")?;
    let ask = match kind.as_name().ok()? {
        // Passwords are not for paper.
        b"Tx" if !has(14) => Ask::Text { lines: has(13), most: number(b"MaxLen").max(0) as usize },
        b"Btn" if !has(17) => if has(16) { Ask::Radio } else { Ask::Tick },
        b"Ch" => {
            let options = above(doc, note, b"Opt")?;
            let options = options.as_array().ok()?.iter().filter_map(|o| {
                let o = doc.dereference(o).ok()?.1;
                match o.as_array() {
                    Ok(a) => Some((words(doc.dereference(a.first()?).ok()?.1)?, words(doc.dereference(a.get(1)?).ok()?.1)?)),
                    Err(_) => words(o).map(|t| (t.clone(), t)),
                }
            }).collect();
            Ask::Choice { options, free: has(18) && has(19), list: !has(18) }
        }
        _ => return None,
    };
    let r = rect(doc, d)?;
    // Back from the points of the file to those of the page as it is shown.
    let back = |x: f32, y: f32| {
        let (x, y) = (x - m[4], y - m[5]);
        let det = m[0] * m[3] - m[1] * m[2];
        [(x * m[3] - y * m[2]) / det, (y * m[0] - x * m[1]) / det]
    };
    let (a, b) = (back(r[0], r[1]), back(r[2], r[3]));
    let rect = [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])];
    if !(rect[2] - rect[0] > 1.0 && rect[3] - rect[1] > 1.0) {
        return None;
    }
    let value = above(doc, note, b"V").and_then(|v| match &v {
        Object::Array(a) => words(doc.dereference(a.first()?).ok()?.1),
        v => words(v),
    });
    let ticks = matches!(ask, Ask::Tick | Ask::Radio);
    let value = if ticks { value.or_else(|| d.get(b"AS").ok().and_then(words)).unwrap_or(OFF.into()) } else { value.unwrap_or_default() };
    // People read the description, if there is one.
    let title = above(doc, note, b"TU").as_ref().and_then(words).filter(|t| !t.trim().is_empty()).or_else(|| above(doc, note, b"T").as_ref().and_then(words)).unwrap_or_default();
    let on = if ticks { states(doc, d).unwrap_or("Yes".into()) } else { String::new() };
    Some(Field { id, note, page, rect, name: title, ask, on, value })
}

/// Writes what was filled in into the file, and how it looks.
pub fn apply(doc: &mut Document, fills: &Fills) -> Result<(), String> {
    let sizes = vec![[612.0, 792.0]; doc.get_pages().len()];
    let mut font = None;
    for f in read(doc, &sizes) {
        let Some(v) = fills.get(&f.id) else { continue };
        let old = doc.get_dictionary_mut(f.id).map_err(|e| e.to_string())?;
        for k in [&b"I"[..], b"RV"] {
            old.remove(k);
        }
        let ticks = matches!(f.ask, Ask::Tick | Ask::Radio);
        old.set("V", if ticks { name_object(v) } else { lopdf::text_string(v) });
        if ticks {
            let on = *v == f.on;
            let d = doc.get_dictionary(f.note).map_err(|e| e.to_string())?;
            let drawn = states(doc, d).is_some();
            let look = (!drawn).then(|| tick(doc, &f));
            let d = doc.get_dictionary_mut(f.note).map_err(|e| e.to_string())?;
            d.set("AS", name_object(if on { v } else { OFF }));
            if let Some(ap) = look {
                d.set("AP", ap);
            }
        } else {
            let ap = letters(doc, &f, v, &mut font);
            doc.get_dictionary_mut(f.note).map_err(|e| e.to_string())?.set("AP", ap);
        }
    }
    if let Some(f) = &font {
        write_font(doc, f);
    }
    Ok(())
}

/// Size, turn, the way it is painted below the letters, and the width of its edge.
fn ground(doc: &Document, note: ObjectId) -> (f32, f32, i64, String, f32) {
    let empty = Dictionary::new();
    let d = doc.get_dictionary(note).unwrap_or(&empty);
    let r = rect(doc, d).unwrap_or([0.0, 0.0, 10.0, 10.0]);
    let mk = d.get_deref(b"MK", doc).and_then(Object::as_dict).unwrap_or(&empty);
    let turn = mk.get(b"R").and_then(Object::as_i64).unwrap_or(0).rem_euclid(360) / 90;
    let (mut w, mut h) = (r[2] - r[0], r[3] - r[1]);
    if turn % 2 == 1 {
        (w, h) = (h, w);
    }
    let color = |k: &[u8], ops: [&str; 3]| {
        let v = numbers(doc, mk.get_deref(k, doc).ok()?);
        let op = match v.len() { 1 => ops[0], 3 => ops[1], 4 => ops[2], _ => return None };
        Some(format!("{} {op}", v.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ")))
    };
    let mut o = String::new();
    if let Some(c) = color(b"BG", ["g", "rg", "k"]) {
        o += &format!("q {c} 0 0 {w} {h} re f Q\n");
    }
    let mut edge = 0.0;
    if let Some(c) = color(b"BC", ["G", "RG", "K"]) {
        edge = d.get_deref(b"BS", doc).and_then(Object::as_dict).and_then(|b| b.get(b"W")).and_then(Object::as_float).unwrap_or(1.0);
        if edge > 0.0 {
            o += &format!("q {c} {edge} w {} {} {} {} re S Q\n", edge / 2.0, edge / 2.0, w - edge, h - edge);
        }
    }
    (w, h, turn, o, edge)
}
fn drawing(doc: &mut Document, w: f32, h: f32, turn: i64, res: Dictionary, ops: String) -> ObjectId {
    let m: [i64; 6] = match turn { 1 => [0, 1, -1, 0, 0, 0], 2 => [-1, 0, 0, -1, 0, 0], 3 => [0, -1, 1, 0, 0, 0], _ => [1, 0, 0, 1, 0, 0] };
    let d = dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), w.into(), h.into()], "Matrix" => m.map(Object::from).to_vec(), "Resources" => res };
    doc.add_object(Stream::new(d, ops.into_bytes()))
}

/// For files that do not say how a tick looks.
fn tick(doc: &mut Document, f: &Field) -> Dictionary {
    let (w, h, turn, below, _) = ground(doc, f.note);
    let s = w.min(h);
    let (x, y) = (w / 2.0, h / 2.0);
    let sign = if f.ask == Ask::Radio {
        format!("q 1 J {} w {x} {y} m {x} {y} l S Q", s * 0.5)
    } else {
        let d = s * 0.28;
        format!("q 1 J {} w {} {} m {} {} l {} {} m {} {} l S Q", s * 0.1, x - d, y - d, x + d, y + d, x - d, y + d, x + d, y - d)
    };
    let off = drawing(doc, w, h, turn, Dictionary::new(), below.clone());
    let on = drawing(doc, w, h, turn, Dictionary::new(), below + &sign);
    let mut n = dictionary! { "Off" => off };
    n.set(f.on.chars().map(|c| c as u8).collect::<Vec<u8>>(), on);
    dictionary! { "N" => n }
}

/// The size (0: whatever fits) and the colour that a field asks for.
fn style(doc: &Document, note: ObjectId) -> (f32, String) {
    let da = above(doc, note, b"DA").or_else(|| form(doc)?.get_deref(b"DA", doc).ok().cloned());
    let da = da.and_then(|o| o.as_str().ok().map(name)).unwrap_or_default();
    let t: Vec<&str> = da.split_whitespace().collect();
    let (mut size, mut color) = (0.0, "0 g".to_string());
    for (i, w) in t.iter().enumerate() {
        let n = match *w { "Tf" => 1, "g" => 1, "rg" => 3, "k" => 4, _ => continue };
        let Some(v) = i.checked_sub(n).map(|s| &t[s..i]).filter(|v| v.iter().all(|v| v.parse::<f32>().is_ok())) else { continue };
        if *w == "Tf" { size = v[0].parse::<f32>().unwrap_or(0.0).clamp(0.0, 200.0) } else { color = format!("{} {w}", v.join(" ")) }
    }
    (size, color)
}
/// Breaks lines between words, and words that are too long for a line.
fn wrap(text: &str, size: f32, room: f32) -> Vec<String> {
    let mut out = vec![];
    for line in text.split('\n') {
        let mut now = String::new();
        for word in line.split_inclusive(' ') {
            if !now.is_empty() && width((now.clone() + word).trim_end(), size) > room {
                out.push(std::mem::take(&mut now));
            }
            for c in word.chars() {
                if c != ' ' && !now.is_empty() && width(&format!("{now}{c}"), size) > room {
                    out.push(std::mem::take(&mut now));
                }
                now.push(c);
            }
        }
        out.push(now);
    }
    out
}

fn letters(doc: &mut Document, f: &Field, v: &str, font: &mut Option<Letters>) -> Dictionary {
    let (w, h, turn, mut o, edge) = ground(doc, f.note);
    let (asked, color) = style(doc, f.note);
    let number = |k: &[u8]| above(doc, f.note, k).and_then(|o| o.as_i64().ok()).unwrap_or(0);
    let (side, comb) = (number(b"Q"), number(b"Ff") >> 24 & 1 == 1);
    let pad = 2.0 + edge;
    let room = (w - pad * 2.0).max(1.0);
    const STEP: f32 = 1.2;
    // Each line with its place and its size.
    let mut lines: Vec<(String, f32, f32)> = vec![];
    let along = |t: &str, s: f32| match side { 1 => (w - width(t, s)) / 2.0, 2 => w - pad - width(t, s), _ => pad };
    let mut size = asked;
    match &f.ask {
        Ask::Text { lines: true, .. } => {
            if size == 0.0 {
                size = 12.0;
                while size > 4.0 && wrap(v, size, room).len() as f32 * size * STEP > h - pad * 2.0 {
                    size -= 0.5;
                }
            }
            for (i, l) in wrap(v, size, room).into_iter().enumerate() {
                lines.push((l.clone(), along(l.trim_end(), size), h - pad - size * (BASE + STEP * i as f32)));
            }
        }
        Ask::Choice { options, list: true, .. } => {
            size = if size == 0.0 { 12.0 } else { size };
            let at = options.iter().position(|p| p.0 == v);
            let fit = (((h - pad * 2.0) / (size * STEP)) as usize).max(1);
            let first = at.map_or(0, |a| (a + 1).saturating_sub(fit));
            for (i, p) in options.iter().enumerate().skip(first).take(fit) {
                let top = h - pad - size * STEP * (i - first) as f32;
                if Some(i) == at {
                    o += &format!("q 0.6 0.75 0.85 rg {edge} {} {} {} re f Q\n", top - size * STEP, w - edge * 2.0, size * STEP);
                }
                lines.push((p.1.clone(), pad, top - size * BASE));
            }
        }
        ask => {
            let t = match ask {
                Ask::Choice { options, .. } => options.iter().find(|p| p.0 == v).map_or(v, |p| &p.1),
                _ => v,
            };
            let t = t.replace('\n', " ");
            if size == 0.0 {
                size = (h * 0.7).clamp(4.0, 12.0);
                size = (size * room / width(&t, size).max(0.1)).clamp(4.0, size);
            }
            let y = h / 2.0 - size * 0.36;
            match ask {
                // One letter in each part.
                Ask::Text { most, .. } if comb && *most > 0 => {
                    let part = w / *most as f32;
                    lines.extend(t.chars().enumerate().map(|(i, c)| (c.to_string(), part * (i as f32 + 0.5) - width(&c.to_string(), size) / 2.0, y)));
                }
                _ => lines.push((t.clone(), along(&t, size), y)),
            }
        }
    }
    let font = font.get_or_insert_with(|| (doc.new_object_id(), doc.new_object_id(), doc.new_object_id(), BTreeMap::new()));
    o += &format!("/Tx BMC q {edge} {edge} {} {} re W n BT {color} /HexaF {size} Tf\n", w - edge * 2.0, h - edge * 2.0);
    for (t, x, y) in lines {
        o += &format!("1 0 0 1 {x} {y} Tm <");
        for ch in t.chars() {
            let g = FACE.glyph_index(ch).unwrap_or_default().0;
            font.3.entry(g).or_insert(ch);
            o += &format!("{g:04X}");
        }
        o += "> Tj\n";
    }
    o += "ET Q EMC";
    let res = dictionary! { "Font" => dictionary! { "HexaF" => font.0 } };
    dictionary! { "N" => drawing(doc, w, h, turn, res, o) }
}

/// How notes and fields look, as something to paint on the page: the drawings and where they go.
pub fn flat(doc: &Document, notes: &[Object]) -> Vec<(ObjectId, [f32; 6])> {
    let one = |o: &Object| {
        let d = doc.dereference(o).ok()?.1.as_dict().ok()?;
        if d.get(b"F").and_then(Object::as_i64).unwrap_or(0) & (2 | 32) != 0 || matches!(d.get(b"Subtype").and_then(Object::as_name), Ok(b"Popup")) {
            return None;
        }
        let ap = d.get_deref(b"AP", doc).ok()?.as_dict().ok()?;
        let mut n = ap.get(b"N").ok()?;
        if let Ok(all) = ap.get_deref(b"N", doc).and_then(Object::as_dict) {
            n = all.get(d.get(b"AS").ok()?.as_name().ok()?).ok()?;
        }
        let id = n.as_reference().ok()?;
        let s = &doc.get_object(id).ok()?.as_stream().ok()?.dict;
        let b = numbers(doc, s.get_deref(b"BBox", doc).ok()?);
        let [x0, y0, x1, y1] = b[..] else { return None };
        let m = s.get_deref(b"Matrix", doc).map(|m| numbers(doc, m)).ok().filter(|m| m.len() == 6).unwrap_or(vec![1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let c = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|p| [p[0] * m[0] + p[1] * m[2] + m[4], p[0] * m[1] + p[1] * m[3] + m[5]]);
        let low = |i: usize| c.iter().map(|p| p[i]).fold(f32::MAX, f32::min);
        let high = |i: usize| c.iter().map(|p| p[i]).fold(f32::MIN, f32::max);
        let r = rect(doc, d)?;
        let (w, h) = (high(0) - low(0), high(1) - low(1));
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let (kx, ky) = ((r[2] - r[0]) / w, (r[3] - r[1]) / h);
        Some((id, [kx, 0.0, 0.0, ky, r[0] - low(0) * kx, r[1] - low(1) * ky]))
    };
    notes.iter().filter_map(one).collect()
}
