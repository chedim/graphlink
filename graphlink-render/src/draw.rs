//! The mapping onto the renderer library (euc, a CPU rasterizer with a depth buffer): a scene of items and a camera in, the pixels, the PNG and an id buffer out.
//! The library does the triangles and the depth test; this file is the camera matrices, the faces of a box and a quad, and the shading (docs/graphlink-render.md, "Proposals, not approved").
use euc::{buffer::Buffer2d, rasterizer, DepthStrategy, Pipeline};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Box, Quad }

/// one drawable node with its world centre
#[derive(Clone, Debug)]
pub struct Item { pub id: String, pub kind: Kind, pub at: [f64; 3], pub size: [f64; 3], pub rgb: [u8; 3] }

#[derive(Clone, Debug)]
pub enum Camera {
    /// orbit round a target: the page's camera; `fov` is the vertical angle in radians
    Persp { yaw: f64, pitch: f64, dist: f64, fov: f64, t: [f64; 3], near: f64, far: f64 },
    /// looking down -z: x right, y down, one unit is `zoom` pixels, `(tx, ty)` is the centre of the surface; a larger z is on top, drawn for z between `near` and `far`
    Flat { tx: f64, ty: f64, zoom: f64, near: f64, far: f64 },
}

pub struct Scene { pub w: usize, pub h: usize, pub background: [u8; 3], pub camera: Camera, pub items: Vec<Item> }

pub struct Drawn { pub rgba: Vec<u8>, /// per pixel, the index into `Scene.items` plus one (0: nothing); only when asked
    pub ids: Option<Vec<u32>> }

/// the proposal light, normalised: [-0.4, 0.8, 0.45]
const LIGHT: [f64; 3] = [-0.4 / 1.001249, 0.8 / 1.001249, 0.45 / 1.001249];
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn unit(a: [f64; 3]) -> [f64; 3] { let m = dot(a, a).sqrt(); if m == 0.0 { a } else { [a[0] / m, a[1] / m, a[2] / m] } }

impl Camera {
    /// a world point to clip coordinates (x, y, z, w); the viewport is `w` by `h`
    fn clip(&self, p: [f64; 3], w: usize, h: usize) -> [f32; 4] {
        match *self {
            Camera::Persp { yaw, pitch, dist, fov, t, near, far } => {
                let (cp, sp) = (pitch.cos(), pitch.sin());
                let eye = [t[0] + dist * cp * yaw.sin(), t[1] + dist * sp, t[2] + dist * cp * yaw.cos()];
                let f = unit(sub(t, eye));
                let r = unit(cross(f, [0.0, 1.0, 0.0]));
                let u = cross(r, f);
                let q = sub(p, eye);
                let (x, y, z) = (dot(q, r), dot(q, u), dot(q, f));
                let k = 1.0 / (fov / 2.0).tan();
                let (a, b) = ((far + near) / (far - near), -2.0 * far * near / (far - near));
                [(x * k / (w as f64 / h as f64)) as f32, (y * k) as f32, (a * z + b) as f32, z as f32]
            }
            Camera::Flat { tx, ty, zoom, near, far } => {
                let (x, y) = ((p[0] - tx) * zoom / (w as f64 / 2.0), -(p[1] - ty) * zoom / (h as f64 / 2.0));
                [x as f32, y as f32, (1.0 - 2.0 * (p[2] - near) / (far - near)) as f32, 1.0]
            }
        }
    }
    fn shaded(&self) -> bool { matches!(self, Camera::Persp { .. }) }
}

/// the faces of an item: four corners and the normal
fn faces(it: &Item) -> Vec<([[f64; 3]; 4], [f64; 3])> {
    let (c, h) = (it.at, [it.size[0] / 2.0, it.size[1] / 2.0, it.size[2] / 2.0]);
    let p = |s: [f64; 3]| [c[0] + s[0] * h[0], c[1] + s[1] * h[1], c[2] + s[2] * h[2]];
    match it.kind {
        Kind::Quad => vec![([p([-1., -1., 0.]), p([1., -1., 0.]), p([1., 1., 0.]), p([-1., 1., 0.])], [0., 0., 1.])],
        Kind::Box => {
            let mut v = Vec::new();
            for axis in 0..3 {
                for sign in [-1.0, 1.0] {
                    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                    let corner = |i: f64, j: f64| { let mut s = [0.0; 3]; s[axis] = sign; s[a] = i; s[b] = j; p(s) };
                    let mut n = [0.0; 3]; n[axis] = sign;
                    v.push(([corner(-1., -1.), corner(1., -1.), corner(1., 1.), corner(-1., 1.)], n));
                }
            }
            v
        }
    }
}

/// one draw call of the library: a flat colour (or an id) per face, with the depth buffer
struct Flat(u32);
impl Pipeline for Flat {
    type Vertex = [f32; 4];
    type VsOut = ();
    type Pixel = u32;
    fn vert(&self, v: &[f32; 4]) -> ([f32; 4], ()) { (*v, ()) }
    fn get_depth_strategy(&self) -> DepthStrategy { DepthStrategy::IfLessWrite }
    fn frag(&self, _: &()) -> u32 { self.0 }
}

fn pack(rgb: [u8; 3]) -> u32 { 0xff00_0000 | (rgb[0] as u32) << 16 | (rgb[1] as u32) << 8 | rgb[2] as u32 }

/// Draws the scene. `ids`: also draw the id buffer (the picking pass).
pub fn draw(s: &Scene, ids: bool) -> Drawn {
    let (w, h) = (s.w, s.h);
    let mut color = Buffer2d::new([w, h], pack(s.background));
    let mut depth = Buffer2d::new([w, h], 1.0f32);
    let mut idbuf = Buffer2d::new([w, h], 0u32);
    let mut idepth = Buffer2d::new([w, h], 1.0f32);
    for (n, it) in s.items.iter().enumerate() {
        for (q, normal) in faces(it) {
            let shade = if s.camera.shaded() { 0.45 + 0.55 * dot(normal, LIGHT).abs() } else { 1.0 };
            let rgb = [0, 1, 2].map(|i| (it.rgb[i] as f64 * shade).round().min(255.0) as u8);
            let c: Vec<[f32; 4]> = q.iter().map(|p| s.camera.clip(*p, w, h)).collect();
            if c.iter().any(|v| v[3] <= 0.0) { continue; }   // a corner behind the camera: the face is not drawn (no clipping yet)
            let tris = [c[0], c[1], c[2], c[0], c[2], c[3]];
            Flat(pack(rgb)).draw::<rasterizer::Triangles<_, rasterizer::BackfaceCullingDisabled>, _>(&tris, &mut color, Some(&mut depth));
            if ids { Flat(n as u32 + 1).draw::<rasterizer::Triangles<_, rasterizer::BackfaceCullingDisabled>, _>(&tris, &mut idbuf, Some(&mut idepth)); }
        }
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in color.as_ref() { rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]); }
    Drawn { rgba, ids: ids.then(|| idbuf.as_ref().to_vec()) }
}

pub fn png(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().and_then(|mut wr| wr.write_image_data(rgba)).map_err(|e| format!("png: {e}"))?;
    Ok(out)
}
