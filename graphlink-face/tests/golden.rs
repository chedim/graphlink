//! The kernel equals the reference renderer (reference/*.py) cell for cell: golden/golden.json (the flat face at 11 sizes) and golden/golden3d.json (the turned head).
//! A frame is two layers of rows: `g` (the head's cells; an accent cell is a space) and `a` (the accent cells; every other cell is a space).
use graphlink_face::{FaceR, Frame, Head3D, Params, Pose};
use serde_json::Value;
use std::fs;

fn read(path: &str) -> Value { serde_json::from_str(&fs::read_to_string(format!("{}/{}", env!("CARGO_MANIFEST_DIR"), path)).unwrap()).unwrap() }
fn text(path: &str) -> String { fs::read_to_string(format!("{}/{}", env!("CARGO_MANIFEST_DIR"), path)).unwrap() }
fn pose(v: &Value) -> Pose { let a: Vec<f64> = v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect(); Pose { eyes: a[0], look: a[1], lookv: a[2], browr: a[3], brows: a[4], curve: a[5], mopen: a[6], cross: 0.0 } }
fn layers(f: &Frame, ramp: &[char]) -> (Vec<String>, Vec<String>) {
    let (mut g, mut a) = (vec![], vec![]);
    for j in 0..f.rows { let (mut gr, mut ar) = (String::new(), String::new()); for i in 0..f.cols { let c = f.cell(j, i); if c.accent { gr.push(' '); ar.push(ramp[c.glyph as usize]) } else { gr.push(ramp[c.glyph as usize]); ar.push(' ') } } g.push(gr); a.push(ar) }
    (g, a)
}
/// (cells that differ, cells compared, the largest glyph step between two cells that differ)
fn compare(got: &(Vec<String>, Vec<String>), want: &Value, ramp: &[char]) -> (usize, usize, usize) {
    let (mut bad, mut all, mut worst) = (0, 0, 0);
    for (layer, rows) in [("g", &got.0), ("a", &got.1)] {
        let wrows: Vec<&str> = want[layer].as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
        assert_eq!(rows.len(), wrows.len(), "row count");
        for (r, w) in rows.iter().zip(wrows) {
            let (r, w): (Vec<char>, Vec<char>) = (r.chars().collect(), w.chars().collect());
            assert_eq!(r.len(), w.len(), "column count");
            for (x, y) in r.iter().zip(&w) { all += 1; if x != y { bad += 1; let (p, q) = (ramp.iter().position(|c| c == x).unwrap() as i64, ramp.iter().position(|c| c == y).unwrap() as i64); worst = worst.max((p - q).unsigned_abs() as usize) } }
        }
    }
    (bad, all, worst)
}
fn baby() -> Params { Params::load(&text("golden/base.json"), &text("reference/characters.json"), "baby").unwrap() }

#[test]
fn the_flat_face_equals_golden_json() {
    let g = read("golden/golden.json"); let ramp: Vec<char> = g["ramp"].as_str().unwrap().chars().collect(); let p = baby();
    let (mut bad, mut all, mut worst, mut frames) = (0, 0, 0, 0);
    for (key, want) in g["frames"]["baby"].as_object().unwrap() {
        let (h, pn) = key.split_once(':').unwrap(); let h: usize = h.parse().unwrap();
        let f = FaceR::new(&p, 2 * h, h).render(&pose(&g["poses"][pn]), 0.0);
        let (b, a, w) = compare(&layers(&f, &ramp), want, &ramp); if b > 0 { eprintln!("{key}: {b} of {a} cells differ (largest step {w})") } bad += b; all += a; worst = worst.max(w); frames += 1;
    }
    eprintln!("flat: {frames} frames, {} of {all} cells equal, largest step {worst}", all - bad);
    assert_eq!(bad, 0, "{bad} of {all} cells differ");
}

#[test]
fn the_turned_head_equals_golden3d_json() {
    let g = read("golden/golden3d.json"); let ramp: Vec<char> = g["ramp"].as_str().unwrap().chars().collect(); let p = baby();
    let (mut bad, mut all, mut worst, mut frames) = (0, 0, 0, 0);
    for size in [28usize, 60] {
        let mut head = Head3D::new(FaceR::new(&p, 2 * size, size));
        for (key, want) in g["frames"]["baby"].as_object().unwrap() {
            let k: Vec<&str> = key.split(':').collect(); if k[0].parse::<usize>().unwrap() != size { continue }
            let f = head.render(&pose(&g["poses"][k[1]]), k[2].parse().unwrap(), k[3].parse().unwrap());
            let (b, a, w) = compare(&layers(&f, &ramp), want, &ramp); if b > 0 { eprintln!("{key}: {b} of {a} cells differ (largest step {w})") } bad += b; all += a; worst = worst.max(w); frames += 1;
        }
    }
    eprintln!("turned: {frames} frames, {} of {all} cells equal, largest step {worst}", all - bad);
    assert_eq!(bad, 0, "{bad} of {all} cells differ");
}
