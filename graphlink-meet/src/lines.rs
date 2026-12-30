//! The lists the peer keeps: captions and chat messages, each `{who, text, at}`, oldest first.
use serde_json::{json, Value as J};

#[derive(Clone, Debug, PartialEq)]
pub struct Line { pub who: String, pub text: String, pub at: f64 }

pub fn to_json(lines: &[Line], who_key: &str) -> J { J::Array(lines.iter().map(|l| json!({ who_key: l.who, "text": l.text, "at": l.at })).collect()) }

/// Captions: Meet shows a block that grows while a person speaks and keeps it a while after. A block that extends (or is a part of) the speaker's last line is that line (the longer text stays); anything else is a new line.
pub fn merge_captions(acc: &mut Vec<Line>, seen: &[(String, String)], now: f64) {
    for (who, text) in seen {
        if text.is_empty() { continue; }
        match acc.iter_mut().rev().find(|l| &l.who == who) {
            Some(l) if text.starts_with(&l.text) => l.text = text.clone(),
            Some(l) if l.text.starts_with(text.as_str()) => {}
            _ => acc.push(Line { who: who.clone(), text: text.clone(), at: now }),
        }
    }
}

/// The chat as the page shows it, all of it: the lines already known keep their `at`, the new ones get `now`.
pub fn merge_messages(acc: &mut Vec<Line>, seen: &[(String, String)], now: f64) {
    let mut out: Vec<Line> = Vec::with_capacity(seen.len());
    for (i, (who, text)) in seen.iter().enumerate() {
        let at = acc.get(i).filter(|l| &l.who == who && &l.text == text).map(|l| l.at).unwrap_or(now);
        out.push(Line { who: who.clone(), text: text.clone(), at });
    }
    *acc = out;
}

/// Only the last `keep` lines, when the owner said so.
pub fn trim(v: &mut Vec<Line>, keep: Option<usize>) { if let Some(k) = keep { if v.len() > k { v.drain(..v.len() - k); } } }

#[cfg(test)]
mod tests {
    use super::*;
    fn s(a: &str, b: &str) -> (String, String) { (a.into(), b.into()) }

    #[test]
    fn a_growing_caption_is_one_line_and_another_speaker_is_the_next() {
        let mut acc = vec![];
        merge_captions(&mut acc, &[s("Ann", "hello")], 1.0);
        merge_captions(&mut acc, &[s("Ann", "hello there")], 2.0);
        merge_captions(&mut acc, &[s("Ann", "hello there"), s("Bob", "hi")], 3.0);
        merge_captions(&mut acc, &[s("Ann", "hello there"), s("Bob", "hi")], 4.0);
        assert_eq!(acc, vec![Line { who: "Ann".into(), text: "hello there".into(), at: 1.0 }, Line { who: "Bob".into(), text: "hi".into(), at: 3.0 }]);
    }

    #[test]
    fn the_same_speaker_saying_something_else_is_a_new_line() {
        let mut acc = vec![];
        merge_captions(&mut acc, &[s("Ann", "hello")], 1.0);
        merge_captions(&mut acc, &[s("Ann", "how are you")], 2.0);
        assert_eq!(acc.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["hello", "how are you"]);
    }

    #[test]
    fn messages_keep_when_they_were_first_seen() {
        let mut acc = vec![];
        merge_messages(&mut acc, &[s("Ann", "a")], 1.0);
        merge_messages(&mut acc, &[s("Ann", "a"), s("Bob", "b")], 2.0);
        assert_eq!(acc.iter().map(|l| l.at).collect::<Vec<_>>(), [1.0, 2.0]);
    }

    #[test]
    fn keep_cuts_from_the_front_only_when_asked() {
        let mut v: Vec<Line> = (0..5).map(|i| Line { who: "a".into(), text: i.to_string(), at: 0.0 }).collect();
        trim(&mut v, None); assert_eq!(v.len(), 5);
        trim(&mut v, Some(2)); assert_eq!(v.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["3", "4"]);
    }
}
