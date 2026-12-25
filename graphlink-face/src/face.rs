//! The flat face: `faceparam.FaceR` of the reference. The head, nose, cheeks and fringe are computed once per size; a pose repaints only the small boxes that move (brows and eyes, mouth).
use crate::frame::{Cell, Frame, Pose};
use crate::math::sin;
use crate::Params;

pub(crate) fn clamp(x: f64, a: f64, b: f64) -> f64 { x.max(a).min(b) }
pub(crate) fn smooth(e0: f64, e1: f64, x: f64) -> f64 { let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0); t * t * (3.0 - 2.0 * t) }
/// A fixed pseudo-random number in 0..1 from the cell and the pose bucket: the same everywhere, never from the time.
pub(crate) fn rnd(i: i64, j: i64, bx: i64, by: i64) -> f64 {
    let (i, j, bx, by) = (i as i128, j as i128, bx as i128, by as i128);
    let mut h = (i * 73856093) ^ (j * 19349663) ^ (bx * 83492791) ^ ((by * 2654435761) & 0xFFFF_FFFF);
    h = ((h ^ (h >> 13)) * 1274126177) & 0xFFFF_FFFF;
    (((h ^ (h >> 16)) & 0xFFFF) as f64) / 65536.0
}
fn blob(u: f64, v: f64, cu: f64, cv: f64, rx: f64, ry: f64) -> f64 { let (a, b) = ((u - cu) / rx, (v - cv) / ry); a * a + b * b }
/// A ramp cell from a brightness: the row's own shading (the lower face and every second row are a little darker).
pub(crate) fn ch(j: usize, v: f64, mut b: f64, accent: bool) -> Cell {
    if v > 0.62 { b *= 0.8; }
    if j % 2 == 1 { b *= 0.88; }
    Cell { glyph: (clamp(b, 0.0, 1.0) * 15.0) as u8, accent }
}

impl Params {
    pub(crate) fn jaw_w(&self, v: f64) -> f64 { 1.0 - self.jaw_taper * smooth(0.0, 1.0, (v - self.jaw_from) / (self.jaw_to - self.jaw_from)) }
    /// The head's half width (u) at row v: the tapered ellipse; 0 outside it.
    fn head_edge(&self, v: f64) -> f64 { let hy = (v - self.head_cy) / self.head_b; if hy.abs() >= 1.0 { 0.0 } else { self.head_a * self.jaw_w(v) * (1.0 - hy * hy).sqrt() } }
    /// The brightness of the round ear at (u, v) outside the head, or None.
    pub(crate) fn ear_b(&self, u: f64, v: f64) -> Option<f64> {
        if self.ear_w <= 0.0 || !(self.ear_v0 <= v && v <= self.ear_v1) { return None; }
        let t = (self.ear_v1 - v) / (self.ear_v1 - self.ear_v0);
        let e = self.head_edge(v); let au = u.abs(); let lo = e + self.ear_lean * (t * t.sqrt()); let hi = lo + self.ear_w * (1.0 - (2.0 * t - 1.0) * (2.0 * t - 1.0)).sqrt();
        if au <= e || !(lo <= au && au <= hi) { return None; }
        Some(if au < lo + 0.012 || au > hi - 0.012 { 0.28 } else { 0.62 - 0.14 * t })
    }
    fn brow_hit(&self, u: f64, v: f64, s: f64, browr: f64, brows: f64) -> bool {
        let bx = u - s * self.eye_u; let bs = bx * s; let q = bs / self.brow_reach;
        let line = self.brow_v - 0.05 * browr + 0.45 * brows * bs - self.brow_slant * bs - self.brow_arch * (1.0 - (q * q).min(1.0));
        bx.abs() < self.brow_reach && (v - line).abs() < self.brow_thick
    }
    /// The brightness at (u, v) in the upper box after the brows and the eyes (not the eye on side `skip`: the far eye of a turned head).
    pub(crate) fn paint_up(&self, u: f64, v: f64, mut b: f64, p: &Pose, ew: f64, skip: i32) -> f64 {
        for s in [-1.0, 1.0] { if self.brow_hit(u, v, s, p.browr, p.brows) { b = 0.12; } }
        for s in [-1.0, 1.0] {
            if s as i32 == skip { continue; }
            let ex = (u - s * self.eye_u) / self.eye_rx; let ey = (v - self.eye_v) / ew;
            if ex * ex + ey * ey < 1.0 {
                b = if p.eyes > 0.25 { self.eye_white } else { 0.15 };
                if p.eyes > 0.25 {
                    let cx = u - s * self.eye_u - p.look * 0.05 + s * p.cross * 0.07; let cy = v - self.eye_v - 0.02 * p.lookv; let (qx, qy) = (cx / self.eye_prx, cy / self.eye_pry);
                    if qx * qx + qy * qy < 1.0 {
                        b = 0.05;
                        let g = &self.glint;
                        if g[2] > 0.0 { let (gx, gy) = ((cx - g[0] * self.eye_prx) / g[2], (cy - g[1] * self.eye_pry) / g[2]); if gx * gx + gy * gy < 1.0 { b = 0.98; } }
                    }
                }
            } else if p.eyes > 0.25 && self.eye_sock > 0.0 && { let q = (v - self.eye_v) / self.eye_sock; ex * ex + q * q < 1.6 } { b = b.min(0.18);
            } else if p.eyes > 0.25 && self.eye_ring > 0.0 && ex * ex + ey * ey < (1.0 + self.eye_ring) * (1.0 + self.eye_ring) { b = b.min(0.15); }
            if p.eyes <= 0.25 && ex.abs() < 1.0 && (v - self.eye_v).abs() < self.eye_line { b = 0.1; }
        }
        b
    }
    /// The brightness at (u, v) in the lower box after the mouth.
    pub(crate) fn paint_lo(&self, u: f64, v: f64, mut b: f64, curve: f64, mopen: f64) -> f64 {
        if u.abs() < self.mouth_w {
            let q = u / self.mouth_w; let k = 1.0 - q * q;
            let y = self.mouth_v + self.mouth_amp * clamp(curve + self.mouth_smile, -1.0, 1.0) * k;
            if (v - y).abs() < self.lip0 + self.mouth_amp * mopen * k { b = self.mouth_b; }
        }
        b
    }
}

/// The cells at Chebyshev distance 1..3 from the outside: `(j, i, ring)`. `mask` is rows of columns; a thin part (an ear) fades only at its own outline.
pub(crate) fn edge_rings(mask: &[bool], w: usize, h: usize, thin: &dyn Fn(usize, usize) -> bool) -> Vec<(usize, usize, u8)> {
    let at = |m: &[bool], j: isize, i: isize| -> bool { j >= 0 && i >= 0 && (j as usize) < h && (i as usize) < w && m[j as usize * w + i as usize] };
    let mut cur = mask.to_vec(); let mut res = vec![];
    for ring in 1..=3u8 {
        let mut nxt = vec![false; w * h];
        for j in 0..h as isize { for i in 0..w as isize {
            let col = |ii: isize| at(&cur, j - 1, ii) && at(&cur, j, ii) && at(&cur, j + 1, ii);
            nxt[j as usize * w + i as usize] = col(i - 1) && col(i) && col(i + 1);
        } }
        for j in 0..h { for i in 0..w { if cur[j * w + i] && !nxt[j * w + i] && (ring == 1 || !thin(j, i)) { res.push((j, i, ring)); } } }
        cur = nxt;
    }
    res
}
/// The silhouette is not a hard line: the outer rings step lighter on the ramp and a fixed dither leaves some of their cells empty.
pub(crate) fn soften(p: &Params, rows: &mut [Cell], w: usize, rings: &[(usize, usize, u8)], bx: i64, by: i64) {
    for &(j, i, ring) in rings {
        let c = rows[j * w + i];
        if c == Cell::EMPTY { continue; }
        rows[j * w + i] = if rnd(i as i64, j as i64, bx, by) < p.edge_drop[ring as usize - 1] { Cell::EMPTY } else { Cell { glyph: (c.glyph as f64 * p.edge_fade[ring as usize - 1]) as u8, accent: c.accent } };
    }
}

pub struct FaceR {
    pub(crate) p: Params, pub(crate) w: usize, pub(crate) h: usize,
    pub(crate) pre: Vec<Option<f64>>, pub(crate) acc: Vec<bool>, base: Vec<Cell>, pub(crate) ear: Vec<Option<f64>>,
    up: Vec<(usize, usize, f64, f64)>, lo: Vec<(usize, usize, f64, f64)>, rings: Vec<(usize, usize, u8)>,
}
impl FaceR {
    pub fn new(p: &Params, w: usize, h: usize) -> FaceR {
        let p = p.clone(); let n = w * h; let (wf, hf) = (w as f64, h as f64);
        let mut f = FaceR { p: p.clone(), w, h, pre: vec![None; n], acc: vec![false; n], base: vec![Cell::EMPTY; n], ear: vec![None; n], up: vec![], lo: vec![], rings: vec![] };
        for j in 0..h {
            let v = (j as f64 + 0.5 - hf / 2.0) / (hf / 2.0);
            for i in 0..w {
                let u = (i as f64 + 0.5 - wf / 2.0) / (wf / 2.0); let k = j * w + i;
                let jaw = p.jaw_w(v); let hx = u / (p.head_a * jaw); let hy = (v - p.head_cy) / p.head_b; let d = hx * hx + hy * hy;
                if d > 1.0 { if let Some(eb) = p.ear_b(u, v) { f.ear[k] = Some(eb); f.base[k] = ch(j, v, eb, false); } continue; }
                let mut b = p.body_b + p.body_shade * (0.30 * (-hx * 0.7 - hy * 0.5) + 0.25 * (1.0 - d));
                let au = u.abs(); let mut acc = false;
                let hv = p.hair_v - p.hair_arch * u * u + p.fringe_jag * (rnd(i as i64, 0, 0, 0) - 0.5);
                let hair = 0.16 + 0.05 * sin(i as f64 * 1.3 + j as f64 * 0.7) + 0.08 * (1.0 - d);
                if v < hv || (v < p.hair_side_v && au > p.hair_side_frac * p.head_edge(v)) { b = hair; } else if v < hv + p.fringe_fade { b = hair + (b - hair) * smooth(hv, hv + p.fringe_fade, v); }
                if v >= hv + p.fringe_fade && -0.02 < v && v < 0.14 && 0.20 < au && au < 0.34 { b = (b + p.cheekbone).min(1.0); }
                else if v >= hv + p.fringe_fade && 0.14 <= v && v < 0.24 && au > 0.17 { b = (b - p.cheekbone).max(0.0); }
                let nb = &p.nose_bump; if au < nb[3] && nb[0] < v && v < nb[1] { b = (b + nb[2]).min(1.0); }
                let ns = &p.nostril; if ns[1] > 0.0 && (u + 0.025).abs() < ns[1] && (v - ns[0]).abs() < ns[2] && au > 0.028 { b = 0.12; }
                for a in &p.accent { if blob(u, v, a[0], a[1], a[2], a[3]) < 1.0 { b = a[4]; acc = true; } }
                let c = &p.curl;
                if c[2] > 0.0 { let (dx, dy) = (u - c[0], v - c[1]); let rr = (dx * dx + dy * dy).sqrt(); if (rr - c[2]).abs() < c[3] / 2.0 && !(dx > 0.0 && dy > 0.0 && dy < dx * 0.9) { b = 0.12; acc = false; } }
                f.pre[k] = Some(b); f.acc[k] = acc; f.base[k] = ch(j, v, b, acc);
            }
        }
        f.up = f.cells(&p.up_box); f.lo = f.cells(&p.lo_box);
        let mask: Vec<bool> = (0..n).map(|k| f.pre[k].is_some() || f.ear[k].is_some()).collect();
        f.rings = edge_rings(&mask, w, h, &|j, i| f.ear[j * w + i].is_some());
        f
    }
    fn cells(&self, bx: &[f64; 4]) -> Vec<(usize, usize, f64, f64)> {
        let (wf, hf) = (self.w as f64, self.h as f64); let mut out = vec![];
        for j in 0..self.h {
            let v = (j as f64 + 0.5 - hf / 2.0) / (hf / 2.0);
            if !(bx[2] <= v && v <= bx[3]) { continue; }
            for i in 0..self.w { let u = (i as f64 + 0.5 - wf / 2.0) / (wf / 2.0); if bx[0] <= u.abs() && u.abs() <= bx[1] && self.pre[j * self.w + i].is_some() { out.push((j, i, u, v)); } }
        }
        out
    }
    pub fn render(&self, pose: &Pose, _tm: f64) -> Frame {
        let mut rows = self.base.clone(); let w = self.w; let ew = (self.p.eye_ryk * pose.eyes).max(0.012);
        for &(j, i, u, v) in &self.up { let k = j * w + i; rows[k] = ch(j, v, self.p.paint_up(u, v, self.pre[k].unwrap(), pose, ew, 0), self.acc[k]); }
        for &(j, i, u, v) in &self.lo { let k = j * w + i; rows[k] = ch(j, v, self.p.paint_lo(u, v, self.pre[k].unwrap(), pose.curve, pose.mopen), self.acc[k]); }
        soften(&self.p, &mut rows, w, &self.rings, 0, 0);
        Frame { cols: w, rows: self.h, cells: rows }
    }
}
