//! A character's constants: golden/base.json (every constant at the default, the reference's `_BASE`) with the character's entry of characters.json laid over it.
//! Only the constants the ported parts read are fields; a character that sets any other constant away from its default is refused by name, so no character is drawn with a feature the kernel does not have yet (the slices of docs/face-renderer.md add them).
use serde_json::{Map, Value};

/// The keys of a characters.json entry that are the player's data, not renderer constants (the reference's `DATA_KEYS`).
const DATA_KEYS: [&str; 10] = ["cues", "flip_lines", "boops", "roll_lines", "battery", "meow_lines", "chomp_lines", "done_line", "rear", "bored"];
/// The constants of features not ported yet: a character must leave them at the default.
const NOT_YET: [&str; 38] = [
    "SQUARENESS", "WOOL", "BITE", "RIM", "FACET_SEEDS", "BEAK", "BEAK_X", "TUFTS", "PATCH", "CROWN_V", "MANTLE_SPOTS", "EAR_POINT", "EAR_BLUNT", "EAR_INNER", "EYE_SLANT", "EYE_ARCH", "EYE_DROOP", "EYE_SHAPE", "SLIT_HALF", "EYE_LID", "MISSING_EYE", "MOUTH_DOUBLE",
    "LOCK_PTS", "MUS_PTS", "ARMS", "GLOW", "RAYS", "ORBITS", "PUFFS", "LOBES", "SPARKLE_PTS", "SCALE", "HEAD_C", "EAR_K", "PATCH_B", "TUFT_B", "BEAK_ACC", "BEAK_CURVE",
];

#[derive(Clone, Debug)]
pub struct Params {
    pub head_a: f64, pub head_b: f64, pub head_cy: f64, pub head_c: f64,
    pub jaw_taper: f64, pub jaw_from: f64, pub jaw_to: f64,
    pub hair_v: f64, pub hair_side_v: f64, pub hair_side_frac: f64, pub hair_arch: f64, pub fringe_jag: f64, pub fringe_fade: f64,
    pub ear_v0: f64, pub ear_v1: f64, pub ear_w: f64, pub ear_lean: f64, pub ear_z: f64,
    pub brow_v: f64, pub brow_slant: f64, pub brow_arch: f64, pub brow_thick: f64, pub brow_reach: f64,
    pub mouth_w: f64, pub mouth_v: f64, pub mouth_amp: f64, pub mouth_smile: f64, pub mouth_b: f64, pub lip0: f64,
    pub edge_fade: [f64; 3], pub edge_drop: [f64; 3], pub edge_bucket_deg: f64,
    pub eye_u: f64, pub eye_v: f64, pub eye_rx: f64, pub eye_ryk: f64, pub eye_prx: f64, pub eye_pry: f64, pub eye_white: f64, pub eye_sock: f64, pub eye_ring: f64, pub eye_line: f64, pub glint: [f64; 3],
    pub body_b: f64, pub body_shade: f64, pub cheekbone: f64,
    pub nose_bump: [f64; 4], pub nostril: [f64; 3],
    pub accent: Vec<[f64; 5]>, pub curl: [f64; 4],
    pub up_box: [f64; 4], pub lo_box: [f64; 4],
}

fn num(m: &Map<String, Value>, k: &str) -> Result<f64, String> { m.get(k).and_then(Value::as_f64).ok_or_else(|| format!("{k}: not a number")) }
fn arr<const N: usize>(m: &Map<String, Value>, k: &str) -> Result<[f64; N], String> {
    let a = m.get(k).and_then(Value::as_array).ok_or_else(|| format!("{k}: not a list"))?;
    if a.len() != N { return Err(format!("{k}: {} numbers, not {N}", a.len())); }
    let mut out = [0.0; N]; for (o, v) in out.iter_mut().zip(a) { *o = v.as_f64().ok_or_else(|| format!("{k}: not a number"))?; } Ok(out)
}

impl Params {
    /// `base` is golden/base.json, `characters` is characters.json, `name` a character of it (`vulcan` is the base itself).
    pub fn load(base: &str, characters: &str, name: &str) -> Result<Params, String> {
        let base: Value = serde_json::from_str(base).map_err(|e| format!("base: {e}"))?;
        let base = base.as_object().ok_or("base: not an object")?;
        let chars: Value = serde_json::from_str(characters).map_err(|e| format!("characters: {e}"))?;
        let mut m = base.clone();
        if name != "vulcan" {
            let spec = chars.get(name).and_then(Value::as_object).ok_or_else(|| format!("no character {name}"))?;
            for (k, v) in spec { if DATA_KEYS.contains(&k.as_str()) { continue; } if !base.contains_key(k) { return Err(format!("unknown constant {k} in character {name}")); } m.insert(k.clone(), v.clone()); }
        }
        for k in NOT_YET { if m.get(k) != base.get(k) { return Err(format!("{name}: {k} is not ported yet")); } }
        if num(&m, "EAR_ROUND")? != 1.0 && num(&m, "EAR_W")? > 0.0 { return Err(format!("{name}: the leaf ear (EAR_ROUND 0) is not ported yet")); }
        let accent = m.get("ACCENT").and_then(Value::as_array).ok_or("ACCENT: not a list")?.iter().map(|a| {
            let a = a.as_array().ok_or("ACCENT: not a list")?; if a.len() != 5 { return Err("ACCENT: five numbers each".to_string()); }
            let mut o = [0.0; 5]; for (x, v) in o.iter_mut().zip(a) { *x = v.as_f64().ok_or("ACCENT: not a number")?; } Ok(o) }).collect::<Result<Vec<_>, String>>()?;
        let n = |k: &str| num(&m, k);
        Ok(Params {
            head_a: n("HEAD_A")?, head_b: n("HEAD_B")?, head_cy: n("HEAD_CY")?, head_c: n("HEAD_C")?,
            jaw_taper: n("JAW_TAPER")?, jaw_from: n("JAW_FROM")?, jaw_to: n("JAW_TO")?,
            hair_v: n("HAIR_V")?, hair_side_v: n("HAIR_SIDE_V")?, hair_side_frac: n("HAIR_SIDE_FRAC")?, hair_arch: n("HAIR_ARCH")?, fringe_jag: n("FRINGE_JAG")?, fringe_fade: n("FRINGE_FADE")?,
            ear_v0: n("EAR_V0")?, ear_v1: n("EAR_V1")?, ear_w: n("EAR_W")?, ear_lean: n("EAR_LEAN")?, ear_z: n("EAR_Z")?,
            brow_v: n("BROW_V")?, brow_slant: n("BROW_SLANT")?, brow_arch: n("BROW_ARCH")?, brow_thick: n("BROW_THICK")?, brow_reach: n("BROW_REACH")?,
            mouth_w: n("MOUTH_W")?, mouth_v: n("MOUTH_V")?, mouth_amp: n("MOUTH_AMP")?, mouth_smile: n("MOUTH_SMILE")?, mouth_b: n("MOUTH_B")?, lip0: n("LIP0")?,
            edge_fade: arr(&m, "EDGE_FADE")?, edge_drop: arr(&m, "EDGE_DROP")?, edge_bucket_deg: n("EDGE_BUCKET_DEG")?,
            eye_u: n("EYE_U")?, eye_v: n("EYE_V")?, eye_rx: n("EYE_RX")?, eye_ryk: n("EYE_RYK")?, eye_prx: n("EYE_PRX")?, eye_pry: n("EYE_PRY")?, eye_white: n("EYE_WHITE")?, eye_sock: n("EYE_SOCK")?, eye_ring: n("EYE_RING")?, eye_line: n("EYE_LINE")?, glint: arr(&m, "GLINT")?,
            body_b: n("BODY_B")?, body_shade: n("BODY_SHADE")?, cheekbone: n("CHEEKBONE")?,
            nose_bump: arr(&m, "NOSE_BUMP")?, nostril: arr(&m, "NOSTRIL")?,
            accent, curl: arr(&m, "CURL")?,
            up_box: arr(&m, "UP_BOX")?, lo_box: arr(&m, "LO_BOX")?,
        })
    }
}
