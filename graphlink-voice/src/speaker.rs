//! The speaker fingerprint (docs/voice-peer.md, "The speaker fingerprint"): the model's own features and one vector per utterance. Raw numbers: who they belong to is the seat's business.
use ort::session::Session;
use ort::value::Tensor;
use std::sync::OnceLock;

/// The mel bins of the features: what the model takes.
pub const MEL_BINS: usize = 80;
/// 25 ms at 16 kHz.
const FRAME: usize = 400;
/// 10 ms at 16 kHz.
const SHIFT: usize = 160;
/// The frame is zero-padded to the next power of two.
const NFFT: usize = 512;
const SAMPLE_RATE: f64 = 16000.0;
const PREEMPHASIS: f32 = 0.97;
const LOW_HZ: f64 = 20.0;
/// The floor of the logarithm: the float's own epsilon, as the model's training features had.
const LOG_FLOOR: f32 = f32::EPSILON;
/// The smallest run of frames the model is asked about.
const MIN_FRAMES: usize = 10;

/// How many frames of 25 ms every 10 ms a run of `n` samples (16 kHz) holds; none is cut short at the end.
pub fn frame_count(n: usize) -> usize { if n < FRAME { 0 } else { 1 + (n - FRAME) / SHIFT } }

fn mel(hz: f64) -> f64 { 1127.0 * (1.0 + hz / 700.0).ln() }

/// The triangles of the mel filter bank over the 256 bins of the spectrum (the bin of the Nyquist frequency is not used), as the model's training features had them.
fn bank() -> &'static Vec<Vec<(usize, f32)>> {
    static BANK: OnceLock<Vec<Vec<(usize, f32)>>> = OnceLock::new();
    BANK.get_or_init(|| {
        let (low, high) = (mel(LOW_HZ), mel(SAMPLE_RATE / 2.0));
        let delta = (high - low) / (MEL_BINS as f64 + 1.0);
        let width = SAMPLE_RATE / NFFT as f64;
        (0..MEL_BINS).map(|b| {
            let (left, center, right) = (low + b as f64 * delta, low + (b as f64 + 1.0) * delta, low + (b as f64 + 2.0) * delta);
            (0..NFFT / 2).filter_map(|i| {
                let m = mel(width * i as f64);
                if m > left && m < right { Some((i, (if m <= center { (m - left) / (center - left) } else { (right - m) / (right - center) }) as f32)) } else { None }
            }).collect()
        }).collect()
    })
}

fn window() -> &'static Vec<f32> {
    static W: OnceLock<Vec<f32>> = OnceLock::new();
    W.get_or_init(|| (0..FRAME).map(|i| (0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / (FRAME as f64 - 1.0)).cos()) as f32).collect())
}

/// The power spectrum (bins 0 to 255) of a frame zero-padded to 512 points: a radix-2 transform.
fn power(frame: &[f32; NFFT]) -> [f32; NFFT / 2] {
    let mut re: Vec<f64> = frame.iter().map(|x| *x as f64).collect();
    let mut im = vec![0.0f64; NFFT];
    let bits = NFFT.trailing_zeros();
    for i in 0..NFFT { let j = (i.reverse_bits() >> (usize::BITS - bits)) as usize; if j > i { re.swap(i, j); } }
    let mut len = 2;
    while len <= NFFT {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        for start in (0..NFFT).step_by(len) {
            for k in 0..len / 2 {
                let (wr, wi) = ((ang * k as f64).cos(), (ang * k as f64).sin());
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                re[b] = re[a] - tr; im[b] = im[a] - ti;
                re[a] += tr; im[a] += ti;
            }
        }
        len <<= 1;
    }
    let mut out = [0.0f32; NFFT / 2];
    for i in 0..NFFT / 2 { out[i] = (re[i] * re[i] + im[i] * im[i]) as f32; }
    out
}

/// The model's features of an utterance (mono, 16 kHz, -1 to 1): `frame_count * MEL_BINS` numbers, row by row, the mean of every bin removed.
pub fn features(samples: &[f32]) -> Vec<f32> {
    let frames = frame_count(samples.len());
    let (bank, win) = (bank(), window());
    let mut out = Vec::with_capacity(frames * MEL_BINS);
    for t in 0..frames {
        let mut x: Vec<f32> = samples[t * SHIFT..t * SHIFT + FRAME].iter().map(|s| s * 32768.0).collect();   // 16-bit units
        let mean = x.iter().sum::<f32>() / FRAME as f32;
        for v in x.iter_mut() { *v -= mean; }
        for i in (1..FRAME).rev() { x[i] -= PREEMPHASIS * x[i - 1]; }
        x[0] -= PREEMPHASIS * x[0];
        let mut padded = [0.0f32; NFFT];
        for i in 0..FRAME { padded[i] = x[i] * win[i]; }
        let p = power(&padded);
        for filter in bank { out.push(filter.iter().map(|(i, w)| p[*i] * w).sum::<f32>().max(LOG_FLOOR).ln()); }
    }
    for b in 0..MEL_BINS {
        let mean = (0..frames).map(|t| out[t * MEL_BINS + b]).sum::<f32>() / frames.max(1) as f32;
        for t in 0..frames { out[t * MEL_BINS + b] -= mean; }
    }
    out
}

/// Divides by the length, so that the cosine of two vectors is their dot product.
pub fn l2_normalise(v: &mut [f32]) {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len > 0.0 { for x in v.iter_mut() { *x /= len; } }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (dot, la, lb) = (a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>(), a.iter().map(|x| x * x).sum::<f32>().sqrt(), b.iter().map(|x| x * x).sum::<f32>().sqrt());
    if la == 0.0 || lb == 0.0 { 0.0 } else { dot / (la * lb) }
}

/// The loudness of the speech: the root mean square of the samples, 0 to 1.
pub fn level(samples: &[f32]) -> f64 {
    if samples.is_empty() { return 0.0; }
    (samples.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
}

fn err<E: std::fmt::Display>(what: &str) -> impl FnOnce(E) -> String + '_ { move |e| format!("{what}: {e}") }

/// The speaker model (an ONNX file): features in, 256 numbers out.
pub struct Embedder { _env: ort::environment::Environment, session: Session, input: String, output: String }

impl Embedder {
    pub fn load(path: &str) -> Result<Embedder, String> {
        let env = crate::vad::env()?;
        let session = Session::builder(&env).map_err(err("onnx runtime"))?.with_intra_threads(2).map_err(err("onnx runtime"))?.commit_from_file(path).map_err(err(&format!("cannot load {path}")))?;
        let input = session.inputs().first().ok_or("the speaker model has no input")?.name().to_string();
        let output = session.outputs().first().ok_or("the speaker model has no output")?.name().to_string();
        Ok(Embedder { _env: env, session, input, output })
    }

    /// The fingerprint of an utterance: 256 numbers of length 1.
    pub fn embed(&mut self, samples: &[f32]) -> Result<Vec<f32>, String> {
        let frames = frame_count(samples.len());
        if frames < MIN_FRAMES { return Err(format!("{} samples are too few for a fingerprint", samples.len())); }
        let feats = features(samples);
        let outputs = self.session.run(ort::inputs![self.input.as_str() => Tensor::from_array(([1i64, frames as i64, MEL_BINS as i64], feats)).map_err(err("features"))?]).map_err(err("the speaker model"))?;
        let (_, v) = outputs[self.output.as_str()].try_extract_tensor::<f32>().map_err(err("the speaker model's output"))?;
        let mut v = v.to_vec();
        l2_normalise(&mut v);
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, n: usize) -> Vec<f32> { (0..n).map(|i| 0.5 * (2.0 * std::f32::consts::PI * hz * i as f32 / 16000.0).sin()).collect() }

    #[test]
    fn the_frames_follow_the_25_ms_every_10_ms_rule_and_none_is_cut_short() {
        assert_eq!(frame_count(0), 0);
        assert_eq!(frame_count(399), 0, "less than one frame of 400 samples");
        assert_eq!(frame_count(400), 1);
        assert_eq!(frame_count(559), 1);
        assert_eq!(frame_count(560), 2, "the second frame starts 160 samples after the first");
        assert_eq!(frame_count(16000), 98);
    }

    #[test]
    fn the_features_have_the_shape_and_every_bin_has_no_mean() {
        let xs = tone(440.0, 16000);
        let f = features(&xs);
        assert_eq!(f.len(), frame_count(xs.len()) * MEL_BINS);
        for b in 0..MEL_BINS {
            let mean: f32 = (0..frame_count(xs.len())).map(|t| f[t * MEL_BINS + b]).sum::<f32>() / frame_count(xs.len()) as f32;
            assert!(mean.abs() < 1.0e-3, "bin {b} has the mean {mean}");
        }
        assert!(features(&xs[..300]).is_empty(), "less than a frame gives no features");
    }

    #[test]
    fn a_tone_lights_the_mel_bin_of_its_frequency_and_a_higher_tone_a_higher_bin() {
        let strongest = |hz: f32| -> usize {
            let xs = tone(hz, 16000 + 400);
            // a second tone after the first, so that the mean removed leaves the first standing out
            let mut ys = xs.clone(); ys.extend(tone(hz * 3.0, 16000));
            let f = features(&ys);
            let t = 10; // inside the first tone
            (0..MEL_BINS).max_by(|a, b| f[t * MEL_BINS + a].partial_cmp(&f[t * MEL_BINS + b]).unwrap()).unwrap()
        };
        let (low, high) = (strongest(300.0), strongest(1200.0));
        assert!(low < high, "300 Hz lights bin {low}, 1200 Hz lights bin {high}");
        assert!(high < MEL_BINS && low > 0);
    }

    #[test]
    fn a_vector_is_divided_by_its_length_and_the_cosine_of_a_vector_with_itself_is_one() {
        let mut v: Vec<f32> = (0..256).map(|i| (i as f32 * 0.37).sin() + 0.1).collect();
        l2_normalise(&mut v);
        let len: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((len - 1.0).abs() < 1.0e-5, "length {len}");
        assert!((cosine(&v, &v) - 1.0).abs() < 1.0e-5);
        let mut w: Vec<f32> = v.iter().map(|x| -x).collect(); l2_normalise(&mut w);
        assert!((cosine(&v, &w) + 1.0).abs() < 1.0e-5, "the opposite vector is -1");
    }

    #[test]
    fn the_level_is_the_root_mean_square() {
        assert!((level(&vec![0.5; 100]) - 0.5).abs() < 1.0e-6);
        assert_eq!(level(&[]), 0.0);
        assert!((level(&tone(440.0, 16000)) - 0.5 / 2.0f64.sqrt()).abs() < 1.0e-3);
    }
}
