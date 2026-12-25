//! The pure parts of the engines (docs/speech-peer.md, "The engines"): the clauses of a text, and the ids of phonemes for Piper and for Kokoro.
use std::collections::HashMap;

/// The marks that end a clause; the mark is kept as a phoneme of its own.
pub const MARKS: [char; 6] = ['.', ',', ';', ':', '!', '?'];

/// The text cut into clauses at its marks: each clause with the mark that ended it. Empty clauses are dropped.
pub fn clauses(text: &str) -> Vec<(String, Option<char>)> {
    let mut out = vec![];
    let mut cur = String::new();
    for c in text.chars() {
        if MARKS.contains(&c) {
            if !cur.trim().is_empty() { out.push((cur.trim().to_string(), Some(c))); }
            cur.clear();
        } else { cur.push(if c.is_control() { ' ' } else { c }); }
    }
    if !cur.trim().is_empty() { out.push((cur.trim().to_string(), None)); }
    out
}

fn ids_of(map: &HashMap<String, Vec<i64>>, s: &str, out: &mut Vec<i64>, pad: &[i64]) {
    for c in s.chars() {
        if let Some(ids) = map.get(&c.to_string()) { out.extend(ids); out.extend(pad); }
    }
}

/// Piper's ids of phonemized clauses: the begin, then each phoneme followed by the pad, then the end. A clause's mark is a phoneme; a space stands between clauses. A phoneme the voice has no id for is dropped.
pub fn piper_ids(map: &HashMap<String, Vec<i64>>, phonemized: &[(String, Option<char>)]) -> Vec<i64> {
    let pad = map.get("_").cloned().unwrap_or_default();
    let mut out: Vec<i64> = map.get("^").cloned().unwrap_or_default();
    for (i, (ph, mark)) in phonemized.iter().enumerate() {
        if i > 0 { ids_of(map, " ", &mut out, &pad); }
        ids_of(map, ph, &mut out, &pad);
        if let Some(m) = mark { ids_of(map, &m.to_string(), &mut out, &pad); }
    }
    out.extend(map.get("$").cloned().unwrap_or_default());
    out
}

/// The symbols Kokoro's vocabulary has for the two-letter phonemes of espeak (as misaki writes them).
const KOKORO_SYMBOLS: [(&str, &str); 10] = [("eɪ", "A"), ("aɪ", "I"), ("ɔɪ", "Y"), ("aʊ", "W"), ("oʊ", "O"), ("əʊ", "Q"), ("dʒ", "ʤ"), ("tʃ", "ʧ"), ("ɜːɹ", "ɜɹ"), ("ː", "")];

/// Kokoro's token ids of phonemes: the two-letter ones become the model's own symbols, each symbol is its id in the vocabulary (one it has no id for is dropped), and 0 stands at both ends.
pub fn kokoro_tokens(vocab: &HashMap<char, i64>, phonemes: &str) -> Vec<i64> {
    let mut s = phonemes.replace(['\u{200d}', '\u{361}', '_'], "");
    for (from, to) in KOKORO_SYMBOLS { s = s.replace(from, to); }
    let mut out = vec![0];
    out.extend(s.chars().filter_map(|c| vocab.get(&c).copied()));
    out.push(0);
    out
}
