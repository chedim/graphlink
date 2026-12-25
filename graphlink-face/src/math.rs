//! The kernel's own math: the same bits on every machine and in the wasm build, which a libm cannot promise (docs/face-renderer.md section 7).
//! `sqrt` is not here: IEEE 754 makes it correctly rounded on every target, so `f64::sqrt` is already the same everywhere.
//! `sin` and `cos` are the fdlibm kernels (the polynomials of Sun's `__kernel_sin` and `__kernel_cos`) behind a Cody-Waite reduction by pi/2.

const S1: f64 = -1.66666666666666324348e-01;
const S2: f64 = 8.33333333332248946124e-03;
const S3: f64 = -1.98412698298579493134e-04;
const S4: f64 = 2.75573137070700676789e-06;
const S5: f64 = -2.50507602534068634195e-08;
const S6: f64 = 1.58969099521155010221e-10;
const C1: f64 = 4.16666666666666019037e-02;
const C2: f64 = -1.38888888888741095749e-03;
const C3: f64 = 2.48015872894767294178e-05;
const C4: f64 = -2.75573143513906633035e-07;
const C5: f64 = 2.08757232129817482790e-09;
const C6: f64 = -1.13596475577881948265e-11;
const INVPIO2: f64 = 6.36619772367581382433e-01;
const PIO2_1: f64 = 1.57079632673412561417e+00;
const PIO2_1T: f64 = 6.07710050650619224932e-11;
const PIO2_2: f64 = 6.07710050630396597660e-11;
const PIO2_2T: f64 = 2.02226624879595063154e-21;
const PIO2_3: f64 = 2.02226624871116645580e-21;
const PIO2_3T: f64 = 8.47842766036889956997e-32;

fn hi(x: f64) -> u32 { (x.to_bits() >> 32) as u32 & 0x7fff_ffff }
fn kernel_sin(x: f64, y: f64, tail: bool) -> f64 {
    if hi(x) < 0x3e40_0000 && x as i64 == 0 { return x; }
    let z = x * x; let v = z * x; let r = S2 + z * (S3 + z * (S4 + z * (S5 + z * S6)));
    if !tail { x + v * (S1 + z * r) } else { x - ((z * (0.5 * y - v * r) - y) - v * S1) }
}
fn kernel_cos(x: f64, y: f64) -> f64 {
    let ix = hi(x);
    if ix < 0x3e40_0000 && x as i64 == 0 { return 1.0; }
    let z = x * x; let r = z * (C1 + z * (C2 + z * (C3 + z * (C4 + z * (C5 + z * C6)))));
    if ix < 0x3FD3_3333 { return 1.0 - (0.5 * z - (z * r - x * y)); }
    let qx = if ix > 0x3fe9_0000 { 0.28125 } else { f64::from_bits(((ix - 0x0020_0000) as u64) << 32) };
    let hz = 0.5 * z - qx; let a = 1.0 - qx; a - (hz - (z * r - x * y))
}
/// x reduced to y0 + y1 in about [-pi/4, pi/4] and the quadrant n (mod 4); for |x| below 2^20 (every angle the face uses is a few radians).
fn rem_pio2(x: f64) -> (i32, f64, f64) {
    let fnn = (x * INVPIO2 + if x < 0.0 { -0.5 } else { 0.5 }) as i64 as f64; let n = fnn as i64 as i32;
    let mut r = x - fnn * PIO2_1; let mut w = fnn * PIO2_1T; let j = (hi(x) >> 20) as i32; let mut y0 = r - w;
    if j - ((hi(y0) >> 20) as i32) > 16 {
        let t = r; w = fnn * PIO2_2; r = t - w; w = fnn * PIO2_2T - ((t - r) - w); y0 = r - w;
        if j - ((hi(y0) >> 20) as i32) > 49 { let t = r; w = fnn * PIO2_3; r = t - w; w = fnn * PIO2_3T - ((t - r) - w); y0 = r - w; }
    }
    (n, y0, (r - y0) - w)
}
pub fn sin(x: f64) -> f64 {
    if hi(x) <= 0x3fe9_21fb { return kernel_sin(x, 0.0, false); }
    let (n, y0, y1) = rem_pio2(x);
    match n & 3 { 0 => kernel_sin(y0, y1, true), 1 => kernel_cos(y0, y1), 2 => -kernel_sin(y0, y1, true), _ => -kernel_cos(y0, y1) }
}
pub fn cos(x: f64) -> f64 {
    if hi(x) <= 0x3fe9_21fb { return kernel_cos(x, 0.0); }
    let (n, y0, y1) = rem_pio2(x);
    match n & 3 { 0 => kernel_cos(y0, y1), 1 => -kernel_sin(y0, y1, true), 2 => -kernel_cos(y0, y1), _ => kernel_sin(y0, y1, true) }
}
/// Python's `round` to an integer: halves go to the even one (`f64::round` sends them away from zero).
pub fn round_even(x: f64) -> i64 {
    let r = x.round(); if (x - x.trunc()).abs() == 0.5 && (r as i64) % 2 != 0 { (r - x.signum()) as i64 } else { r as i64 }
}
/// Python's `math.radians`.
pub fn radians(deg: f64) -> f64 { deg * (std::f64::consts::PI / 180.0) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sin_and_cos_stay_within_one_ulp_of_the_platform_libm() {
        let mut worst = 0u64;
        for k in -20000..20000 { let x = k as f64 * 0.0173 + 0.00037;
            for (a, b) in [(sin(x), x.sin()), (cos(x), x.cos())] { worst = worst.max((a.to_bits() as i64 - b.to_bits() as i64).unsigned_abs()); } }
        assert!(worst <= 1, "{worst} ulp");
    }
    #[test]
    fn round_goes_to_the_even_half_as_python_does() {
        assert_eq!([0.5, 1.5, 2.5, -0.5, -1.5, 2.4, 2.6, -2.5].map(round_even), [0, 2, 2, 0, -2, 2, 3, -2]);
    }
}
