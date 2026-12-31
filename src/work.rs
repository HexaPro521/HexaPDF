//! Unfinished work as one block of bytes, to come back to after a crash. Only this version of the app reads it.

use crate::mark::{self, Kind, Mark, P, Picture};
use crate::pdf::{Page, Source};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

const HEAD: &[u8] = b"HexaPDF work 1\n";

#[derive(Serialize, Deserialize)]
struct List {
    path: Option<PathBuf>,
    /// Name and length. The files follow, and then the pictures.
    sources: Vec<(String, usize)>,
    pictures: Vec<(u64, usize)>,
    pages: Vec<Sheet>,
}
#[derive(Serialize, Deserialize)]
struct Sheet {
    id: u64,
    source: usize,
    page: usize,
    turn: u8,
    marks: Vec<Item>,
    fills: Vec<((u32, u16), String)>,
}
#[derive(Serialize, Deserialize)]
struct Item {
    id: u64,
    shape: Shape,
    color: [u8; 3],
    turn: u8,
    faint: bool,
}
#[derive(Serialize, Deserialize)]
enum Shape {
    Text(P, String, f32),
    Ink(Vec<Vec<P>>, f32),
    Shade(P, P),
    Frame(P, P, f32),
    Image(P, P, u64),
    Black(P, P),
}

pub fn write(path: &Option<PathBuf>, sources: &[Arc<Source>], pages: &[Page]) -> Option<Vec<u8>> {
    // Sources that no page needs any more are left out.
    let mut place = BTreeMap::new();
    let mut used = vec![];
    let mut pictures: BTreeMap<u64, Vec<u8>> = BTreeMap::new();
    let mut sheets = vec![];
    for p in pages {
        let source = *place.entry(p.source).or_insert_with(|| {
            used.push(&sources[p.source]);
            used.len() - 1
        });
        let mut marks = vec![];
        for m in p.marks.iter() {
            let shape = match &m.kind {
                Kind::Text { at, text, size } => Shape::Text(*at, text.clone(), *size),
                Kind::Ink { lines, width } => Shape::Ink(lines.clone(), *width),
                Kind::Shade { a, b } => Shape::Shade(*a, *b),
                Kind::Frame { a, b, width } => Shape::Frame(*a, *b, *width),
                Kind::Black { a, b } => Shape::Black(*a, *b),
                Kind::Image { a, b, picture } => {
                    if !pictures.contains_key(&picture.id) {
                        let mut out = vec![];
                        picture.rgba.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).ok()?;
                        pictures.insert(picture.id, out);
                    }
                    Shape::Image(*a, *b, picture.id)
                }
            };
            marks.push(Item { id: m.id, shape, color: m.color, turn: m.turn, faint: m.faint });
        }
        sheets.push(Sheet { id: p.id, source, page: p.page, turn: p.turn, marks, fills: p.fills.iter().map(|(k, v)| (*k, v.clone())).collect() });
    }
    let list = List {
        path: path.clone(),
        sources: used.iter().map(|s| (s.name.clone(), s.bytes.len())).collect(),
        pictures: pictures.iter().map(|(k, b)| (*k, b.len())).collect(),
        pages: sheets,
    };
    let list = serde_json::to_vec(&list).ok()?;
    let mut out = [HEAD, &(list.len() as u64).to_le_bytes(), &list].concat();
    used.iter().for_each(|s| out.extend(s.bytes.iter()));
    pictures.values().for_each(|b| out.extend(b));
    Some(out)
}

pub struct Work {
    pub path: Option<PathBuf>,
    pub sources: Vec<Arc<Source>>,
    pub pages: Vec<Page>,
}
pub fn read(b: &[u8]) -> Option<Work> {
    let mut rest = b.strip_prefix(HEAD)?;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (a, b) = rest.split_at_checked(n)?;
        rest = b;
        Some(a)
    };
    let n = u64::from_le_bytes(take(8)?.try_into().ok()?);
    let list: List = serde_json::from_slice(take(usize::try_from(n).ok()?)?).ok()?;
    let mut sources = vec![];
    for (name, n) in &list.sources {
        sources.push(Arc::new(Source::open(name, take(*n)?.to_vec(), "").ok()?));
    }
    let mut pictures = BTreeMap::new();
    for (id, n) in &list.pictures {
        let i = image::load_from_memory(take(*n)?).ok()?.to_rgba8();
        pictures.insert(*id, Picture { id: *id, rgba: Arc::new(i) });
    }
    let mut last = list.pictures.iter().map(|p| p.0).max().unwrap_or(0);
    let mut pages = vec![];
    for s in list.pages {
        if sources.get(s.source)?.sizes.len() <= s.page {
            return None;
        }
        last = last.max(s.id);
        let mut marks = vec![];
        for m in s.marks {
            last = last.max(m.id);
            let kind = match m.shape {
                Shape::Text(at, text, size) => Kind::Text { at, text, size },
                Shape::Ink(lines, width) => Kind::Ink { lines, width },
                Shape::Shade(a, b) => Kind::Shade { a, b },
                Shape::Frame(a, b, width) => Kind::Frame { a, b, width },
                Shape::Black(a, b) => Kind::Black { a, b },
                Shape::Image(a, b, id) => Kind::Image { a, b, picture: pictures.get(&id)?.clone() },
            };
            marks.push(Mark { id: m.id, kind, color: m.color, turn: m.turn, faint: m.faint });
        }
        pages.push(Page { id: s.id, source: s.source, page: s.page, turn: s.turn, marks: Arc::new(marks), fills: Arc::new(s.fills.into_iter().collect()) });
    }
    mark::after(last);
    Some(Work { path: list.path, sources, pages })
}
