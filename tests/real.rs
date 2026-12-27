//! Changes real files and looks whether the rest of each page stays the same. Give it a list of files:
//! HEXAPDF_FILES=list.txt cargo test --release --test real -- --ignored --nocapture

use hexapdf::{draw, mark::{Kind, Mark}, pdf::{Source, build}};
use std::sync::Arc;

#[test]
#[ignore]
fn real_files_survive() {
    let list = std::fs::read_to_string(std::env::var("HEXAPDF_FILES").unwrap()).unwrap();
    let mut bad = vec![];
    for f in list.lines() {
        let b = std::fs::read(f).unwrap();
        let s = match Source::open("a", b, "") {
            Ok(s) => Arc::new(s),
            Err(e) => {
                println!("not opened: {e:?} {f}");
                continue;
            }
        };
        let n = s.sizes.len();
        let mut p = s.pages(0);
        p.truncate(3);
        let k = p.len();
        p.reverse();
        let old: Vec<_> = p.iter().map(|q| draw::once(&s.bytes, q.page, 500).unwrap()).collect();
        for q in &mut p {
            let z = s.sizes[q.page];
            q.marks = Arc::new(vec![Mark::new(Kind::Frame { a: [z[0] * 0.4, z[1] * 0.4], b: [z[0] * 0.6, z[1] * 0.6], width: z[0] * 0.01 }, [255, 0, 0], 0)]);
        }
        let out = match build(&[s.clone()], &p) {
            Ok(o) => o,
            Err(e) => { bad.push(format!("not saved: {e} {f}")); continue }
        };
        let again = Source::open("b", out.clone(), "").unwrap();
        assert_eq!(again.sizes.len(), k);
        for (i, o) in old.iter().enumerate() {
            let new = draw::once(&out, i, 500).unwrap();
            // Outside of the box, nothing may have changed.
            let (w, h) = (o.width() as f32, o.height() as f32);
            let off = o.enumerate_pixels().filter(|(px, py, a)| {
                let (x, y) = (*px as f32 / w, *py as f32 / h);
                !(x > 0.38 && x < 0.62 && y > 0.38 && y < 0.62) && new.get_pixel_checked(*px, *py).is_none_or(|b| (0..3).any(|c| a[c].abs_diff(b[c]) > 40))
            }).count();
            let red = new.enumerate_pixels().any(|(x, y, p)| (x as f32 / w - 0.4).abs() < 0.02 && (y as f32 / h - 0.5).abs() < 0.02 && p[0] > 200 && p[1] < 80);
            if off > 60 || !red {
                bad.push(format!("page {i}: {off} dots differ, box {red}: {f}"));
            }
        }
        println!("ok: {n} pages, {} -> {} KB: {f}", s.bytes.len() / 1024, out.len() / 1024);
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
