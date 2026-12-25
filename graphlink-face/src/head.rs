//! The turned head: `headrender.Head3D` of the reference. The flat face is the TEXTURE; the head is an ellipsoid turned by yaw and pitch, every screen cell is traced to it, and its front-view coordinates pick the texture cell and place the features.
use crate::face::{ch, clamp, edge_rings, smooth, soften, FaceR};
use crate::frame::{Cell, Frame, Pose};
use crate::math::{cos, radians, round_even, sin};
use std::collections::HashMap;

const LIGHT: [f64; 3] = [-0.45, -0.55, 0.70];         // proposal (the reference's): light direction, matches the baked front light
const LIGHT_GAIN: f64 = 0.55;                          // proposal: how much the turn changes the shading
const FAR_EYE_HIDE: [f64; 2] = [40.0, 60.0];           // proposal: degrees of yaw between which the far eye fades out
const TANGENT: f64 = 0.03; const SILH_Z: f64 = 0.04; const FILL_R: i64 = 2;   // proposals: how near a miss still counts as a graze, how far behind the equator a cell may still show, how far a missing texture cell looks for a neighbour
const ANGLE_STEP: f64 = 1.0;                           // proposal: yaw and pitch are quantised to this many degrees

/// One cell of a mapping: the texture cell it reads, the light factor and the front-view coordinates.
#[derive(Clone, Copy)]
struct MapCell { si: usize, sj: usize, light: f64, u: f64, v: f64 }
struct Mapping { cells: Vec<Option<MapCell>>, ears: HashMap<(usize, usize), (f64, f64)>, rings: Vec<(usize, usize, u8)> }

pub struct Head3D { f: FaceR, light: [f64; 3], cache: HashMap<(i64, i64), Mapping> }

impl Head3D {
    pub fn new(f: FaceR) -> Head3D { let n = (LIGHT[0] * LIGHT[0] + LIGHT[1] * LIGHT[1] + LIGHT[2] * LIGHT[2]).sqrt(); Head3D { f, light: [LIGHT[0] / n, LIGHT[1] / n, LIGHT[2] / n], cache: HashMap::new() } }

    /// Per cell: the texture cell, the light and the front-view point, for a quantised angle pair; built once.
    fn build(&self, ky: i64, kp: i64) -> Mapping {
        let p = &self.f.p; let (w, h) = (self.f.w, self.f.h); let (wf, hf) = (w as f64, h as f64);
        let yaw = radians(ky as f64 * ANGLE_STEP); let pitch = radians(kp as f64 * ANGLE_STEP);
        let (cy, sy, cp, sp) = (cos(yaw), sin(yaw), cos(pitch), sin(pitch));
        let inv = |x: f64, y: f64, z: f64| { let y1 = cp * y + sp * z; let z1 = -sp * y + cp * z; [cy * x - sy * z1, y1, sy * x + cy * z1] };
        let fwd = |x: f64, y: f64, z: f64| { let x1 = cy * x + sy * z; let z1 = -sy * x + cy * z; [x1, cp * y - sp * z1, sp * y + cp * z1] };
        let (a, b, c) = (p.head_a, p.head_b, p.head_c);
        let bb = inv(0.0, 0.0, 1.0);
        let al = (bb[0] / a) * (bb[0] / a) + (bb[1] / b) * (bb[1] / b) + (bb[2] / c) * (bb[2] / c);
        let turned = ky != 0 || kp != 0;
        let mut out: Vec<Option<MapCell>> = vec![None; w * h]; let mut ears = HashMap::new();
        for j in 0..h {
            let v = (j as f64 + 0.5 - hf / 2.0) / (hf / 2.0) - p.head_cy;
            for i in 0..w {
                let u = (i as f64 + 0.5 - wf / 2.0) / (wf / 2.0);
                if u > 0.70 || u < -0.70 { continue; }
                let aa = inv(u, v, 0.0);
                let zh = (|| -> Option<f64> {
                    let be = 2.0 * (aa[0] * bb[0] / (a * a) + aa[1] * bb[1] / (b * b) + aa[2] * bb[2] / (c * c));
                    let ga = (aa[0] / a) * (aa[0] / a) + (aa[1] / b) * (aa[1] / b) + (aa[2] / c) * (aa[2] / c) - 1.0;
                    let mut disc = be * be - 4.0 * al * ga;
                    if disc < 0.0 && !turned { return None; }
                    if disc < 0.0 && !(disc > -TANGENT * be * be) { return None; }
                    if disc < 0.0 { disc = 0.0; }
                    let mut z = (-be + disc.sqrt()) / (2.0 * al);
                    let (mut qx, mut qy, mut qz) = (aa[0] + z * bb[0], aa[1] + z * bb[1], aa[2] + z * bb[2]);
                    if qz < 0.0 { return None; }
                    let (mut a2, mut c2) = (1.0, 1.0);
                    let mut jw = p.jaw_w(qy + p.head_cy);
                    if jw < 0.9999 {
                        let mut ok = false;
                        for _ in 0..(if turned { 3 } else { 1 }) {
                            a2 = a * jw; c2 = c * jw;
                            let al2 = (bb[0] / a2) * (bb[0] / a2) + (bb[1] / b) * (bb[1] / b) + (bb[2] / c2) * (bb[2] / c2);
                            let be2 = 2.0 * (aa[0] * bb[0] / (a2 * a2) + aa[1] * bb[1] / (b * b) + aa[2] * bb[2] / (c2 * c2));
                            let ga2 = (aa[0] / a2) * (aa[0] / a2) + (aa[1] / b) * (aa[1] / b) + (aa[2] / c2) * (aa[2] / c2) - 1.0;
                            let mut disc2 = be2 * be2 - 4.0 * al2 * ga2;
                            if disc2 < 0.0 && turned && disc2 > -TANGENT * be2 * be2 { disc2 = 0.0; }
                            if disc2 < 0.0 { break; }
                            z = (-be2 + disc2.sqrt()) / (2.0 * al2);
                            qx = aa[0] + z * bb[0]; qy = aa[1] + z * bb[1]; qz = aa[2] + z * bb[2]; ok = true;
                            if !turned { break; }
                            jw = p.jaw_w(qy + p.head_cy);
                        }
                        if !ok { return None; }
                        if qz < 0.0 && !(turned && qz > -SILH_Z) { return None; }
                    } else { a2 = a; c2 = c; }
                    let (tu, tv) = (qx, qy + p.head_cy);
                    let mut si = (tu * wf / 2.0 + wf / 2.0) as i64; let mut sj = (tv * hf / 2.0 + hf / 2.0) as i64;
                    let has = |si: i64, sj: i64| si >= 0 && sj >= 0 && (si as usize) < w && (sj as usize) < h && self.f.pre[sj as usize * w + si as usize].is_some();
                    if !has(si, sj) {
                        if !turned { return None; }
                        let mut best = None;
                        'near: for d in 1..=FILL_R { for dj in -d..=d { for di in -d..=d {
                            if dj.abs().max(di.abs()) != d { continue; }
                            if has(si + di, sj + dj) { best = Some((si + di, sj + dj)); break 'near; }
                        } } }
                        let (bi, bj) = best?; si = bi; sj = bj;
                    }
                    let n0 = [qx / (a2 * a2), qy / (b * b), qz / (c2 * c2)]; let nl = (n0[0] * n0[0] + n0[1] * n0[1] + n0[2] * n0[2]).sqrt();
                    let n0 = [n0[0] / nl, n0[1] / nl, n0[2] / nl]; let n1 = fwd(n0[0], n0[1], n0[2]); let l = &self.light;
                    let light = 1.0 + LIGHT_GAIN * ((n1[0] * l[0] + n1[1] * l[1] + n1[2] * l[2]) - (n0[0] * l[0] + n0[1] * l[1] + n0[2] * l[2]));
                    out[j * w + i] = Some(MapCell { si: si as usize, sj: sj as usize, light, u: tu, v: tv });
                    Some(z)
                })();
                if 0.10 < u.abs() && u.abs() < 0.80 && -1.0 < v && v < 0.35 && bb[2].abs() > 1e-6 {
                    let ze = (p.ear_z - aa[2]) / bb[2];
                    if zh.map_or(true, |z| ze > z) {
                        let (qx, qy) = (aa[0] + ze * bb[0], aa[1] + ze * bb[1]);
                        if let Some(eb) = p.ear_b(qx, qy + p.head_cy) { ears.insert((j, i), (qx, qy + p.head_cy, eb)); }
                    }
                }
            }
        }
        let mask: Vec<bool> = (0..w * h).map(|k| out[k].is_some() || ears.contains_key(&(k / w, k % w))).collect();
        let rings = edge_rings(&mask, w, h, &|j, i| ears.contains_key(&(j, i)));
        Mapping { cells: out, ears: ears.into_iter().map(|(k, (_, tv, eb))| (k, (tv, eb))).collect(), rings }
    }

    /// The head turned by `yaw_deg` and `pitch_deg`; below half a degree each it is the flat face itself.
    pub fn render(&mut self, pose: &Pose, yaw_deg: f64, pitch_deg: f64) -> Frame {
        if yaw_deg.abs() < 0.5 && pitch_deg.abs() < 0.5 { return self.f.render(pose, 0.0); }
        let ak = (round_even(yaw_deg / ANGLE_STEP), round_even(pitch_deg / ANGLE_STEP));
        if !self.cache.contains_key(&ak) { let m = self.build(ak.0, ak.1); self.cache.insert(ak, m); }
        let m = &self.cache[&ak]; let f = &self.f; let p = &f.p; let (w, h) = (f.w, f.h);
        let ew = (p.eye_ryk * pose.eyes).max(0.012);
        let hide = smooth(FAR_EYE_HIDE[0], FAR_EYE_HIDE[1], yaw_deg.abs()); let far = if yaw_deg > 0.0 { 1 } else { -1 }; let skip = if hide > 0.5 { far } else { 0 };
        let (up, lo) = (&p.up_box, &p.lo_box);
        let mut rows = vec![Cell::EMPTY; w * h];
        for j in 0..h { for i in 0..w {
            let Some(s) = m.cells[j * w + i] else { continue };
            let mut b = f.pre[s.sj * w + s.si].unwrap(); let (u, v) = (s.u, s.v); let au = u.abs();
            if up[0] <= au && au <= up[1] && up[2] <= v && v <= up[3] { b = p.paint_up(u, v, b, pose, ew, skip); }
            else if lo[0] <= au && au <= lo[1] && lo[2] <= v && v <= lo[3] && au < p.mouth_w { b = p.paint_lo(u, v, b, pose.curve, pose.mopen); }
            rows[j * w + i] = ch(j, v, clamp(b * s.light, 0.0, 1.0), f.acc[s.sj * w + s.si]);
        } }
        for (&(j, i), &(tv, eb)) in &m.ears { rows[j * w + i] = ch(j, tv, clamp(eb, 0.0, 1.0), false); }
        let bk = (round_even(yaw_deg / p.edge_bucket_deg), round_even(pitch_deg / p.edge_bucket_deg));
        soften(p, &mut rows, w, &m.rings, bk.0, bk.1);
        Frame { cols: w, rows: h, cells: rows }
    }
}
