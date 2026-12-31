//! What is put on pages: text, lines, pictures and boxes.
//!
//! Places are in points from the top left corner of the page as the file shows it. When a page is
//! turned in the app, its marks stay as they are and turn along.

use std::sync::{Arc, LazyLock, atomic::{AtomicU64, Ordering}};

pub type P = [f32; 2];

/// A picture. Two are the same if they were made as one.
#[derive(Clone, Debug)]
pub struct Picture {
    pub id: u64,
    pub rgba: Arc<image::RgbaImage>,
}
impl Picture {
    pub fn new(i: image::RgbaImage) -> Self {
        Self { id: fresh(), rgba: Arc::new(i) }
    }
}
impl PartialEq for Picture {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id
    }
}

/// A number that was not used before.
pub fn fresh() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}
/// Work from another session brings its numbers with it. New ones come after them.
pub fn after(last: u64) {
    NEXT.fetch_max(last + 1, Ordering::Relaxed);
}
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// The place is the top left corner of the text as it is read.
    Text { at: P, text: String, size: f32 },
    /// Lines drawn by hand.
    Ink { lines: Vec<Vec<P>>, width: f32 },
    /// A marker pen: what is below stays readable.
    Shade { a: P, b: P },
    /// An empty box.
    Frame { a: P, b: P, width: f32 },
    Image { a: P, b: P, picture: Picture },
    /// Removes what is below when the file is saved.
    Black { a: P, b: P },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub id: u64,
    pub kind: Kind,
    pub color: [u8; 3],
    /// How far the page was turned when text or a picture was put on it, so that it was upright.
    pub turn: u8,
    /// Lets the page show through, such as large words across it.
    pub faint: bool,
}
/// How strong faint marks are.
pub const FAINT: f32 = 0.22;

/// From the page to how it looks after `turn` quarter turns to the right. `size` is that of the unturned page.
pub fn turned(p: P, size: P, turn: u8) -> P {
    match turn % 4 {
        0 => p,
        1 => [size[1] - p[1], p[0]],
        2 => [size[0] - p[0], size[1] - p[1]],
        _ => [p[1], size[0] - p[0]],
    }
}
/// The way back from [`turned`].
pub fn unturned(p: P, size: P, turn: u8) -> P {
    match turn % 4 {
        0 => p,
        1 => [p[1], size[1] - p[0]],
        2 => [size[0] - p[0], size[1] - p[1]],
        _ => [size[0] - p[1], p[0]],
    }
}
pub fn turned_size(size: P, turn: u8) -> P {
    if turn % 2 == 1 { [size[1], size[0]] } else { size }
}

/// The font of all text that is put on pages.
pub static FONT: &[u8] = include_bytes!("../vendor/hexa-ui/fonts/Inter-Regular.ttf");
pub static FACE: LazyLock<ttf_parser::Face<'static>> = LazyLock::new(|| ttf_parser::Face::parse(FONT, 0).expect("the font is part of the program"));
/// From one line to the next, and from the top of a line to where its letters stand. Times the size.
pub const LINE: f32 = 1.25;
pub const BASE: f32 = 0.98;

pub fn width(line: &str, size: f32) -> f32 {
    let units: f32 = line.chars().map(|c| FACE.glyph_hor_advance(FACE.glyph_index(c).unwrap_or_default()).unwrap_or(0) as f32).sum();
    units / FACE.units_per_em() as f32 * size
}

impl Mark {
    pub fn new(kind: Kind, color: [u8; 3], turn: u8) -> Self {
        Self { id: fresh(), kind, color, turn, faint: false }
    }
    /// Its four corners on the page, starting with the top left one as it was put there.
    pub fn corners(&self, page: P) -> [P; 4] {
        let (a, b) = match &self.kind {
            Kind::Text { at, text, size } => {
                let w = text.split('\n').map(|l| width(l, *size)).fold(size * 0.5, f32::max);
                let h = text.split('\n').count() as f32 * size * LINE;
                let a = turned(*at, page, self.turn);
                let up = |x, y| unturned([a[0] + x, a[1] + y], page, self.turn);
                return [*at, up(w, 0.0), up(w, h), up(0.0, h)];
            }
            Kind::Ink { lines, .. } => {
                let all = || lines.iter().flatten();
                let f = |i: usize, start: f32, pick: fn(f32, f32) -> f32| all().map(|p| p[i]).fold(start, pick);
                ([f(0, f32::MAX, f32::min), f(1, f32::MAX, f32::min)], [f(0, f32::MIN, f32::max), f(1, f32::MIN, f32::max)])
            }
            Kind::Shade { a, b } | Kind::Frame { a, b, .. } | Kind::Image { a, b, .. } | Kind::Black { a, b } => (*a, *b),
        };
        let (a, b) = (turned(a, page, self.turn), turned(b, page, self.turn));
        let (l, t, r, d) = (a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1]));
        [[l, t], [r, t], [r, d], [l, d]].map(|p| unturned(p, page, self.turn))
    }
    /// The smallest box around it: left, top, right, bottom.
    pub fn bounds(&self, page: P) -> [f32; 4] {
        let c = self.corners(page);
        let f = |i: usize, pick: fn(f32, f32) -> f32| c.iter().map(|p| p[i]).reduce(pick).unwrap_or(0.0);
        [f(0, f32::min), f(1, f32::min), f(0, f32::max), f(1, f32::max)]
    }
    fn points(&mut self) -> Vec<&mut P> {
        match &mut self.kind {
            Kind::Text { at, .. } => vec![at],
            Kind::Ink { lines, .. } => lines.iter_mut().flatten().collect(),
            Kind::Shade { a, b } | Kind::Frame { a, b, .. } | Kind::Image { a, b, .. } | Kind::Black { a, b } => vec![a, b],
        }
    }
    pub fn shift(&mut self, by: P) {
        for p in self.points() {
            *p = [p[0] + by[0], p[1] + by[1]];
        }
    }
    /// Makes it larger or smaller; `from`, a corner of it, stays where it is.
    pub fn scale(&mut self, from: P, x: f32, y: f32) {
        // Letters and pictures keep their shape.
        let both = x.max(y);
        let (x, y) = if matches!(self.kind, Kind::Text { .. } | Kind::Image { .. } | Kind::Ink { .. }) { (both, both) } else { (x, y) };
        for p in self.points() {
            *p = [from[0] + (p[0] - from[0]) * x, from[1] + (p[1] - from[1]) * y];
        }
        if let Kind::Text { size, .. } = &mut self.kind {
            *size = (*size * both).clamp(4.0, 400.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turning_goes_there_and_back() {
        for t in 0..4 {
            let v = turned([10.0, 20.0], [200.0, 300.0], t);
            let s = turned_size([200.0, 300.0], t);
            assert!(v[0] <= s[0] && v[1] <= s[1]);
            assert_eq!(unturned(v, [200.0, 300.0], t), [10.0, 20.0]);
        }
        // A quarter turn to the right brings the top left corner to the top right.
        assert_eq!(turned([0.0, 0.0], [200.0, 300.0], 1), [300.0, 0.0]);
    }

    #[test]
    fn text_has_a_size() {
        let page = [200.0, 300.0];
        let m = Mark::new(Kind::Text { at: [10.0, 10.0], text: "Hi\nthere".into(), size: 10.0 }, [0; 3], 0);
        let b = m.bounds(page);
        assert!(b[2] > 25.0 && b[2] < 50.0 && b[3] == 35.0, "{b:?}");
        // On a page that lies on its side, text goes along the other way.
        let m = Mark { turn: 1, ..m };
        let b = m.bounds(page);
        assert!(b[2] - b[0] == 25.0 && b[3] - b[1] < 40.0 && b[1] < 10.0, "{b:?}");
    }
}
