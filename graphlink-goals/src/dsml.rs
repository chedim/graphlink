//! DeepSeek Markup Language (DSML) tool calls in a reply's text. Some backends surface them as OpenAI `tool_calls`;
//! others leave the block in the content stream. `take` removes the block and returns the calls in the same
//! `{name, arguments}` shape the tool loop runs. Copied from graphlink-react.
use serde_json::{json, Map, Value as J};

const PREFIX: &str = "<\u{FF5C}DSML\u{FF5C}";
const CLOSE_PREFIX: &str = "</\u{FF5C}DSML\u{FF5C}";

struct Tag {
    closing: bool,
    name: String,
    attrs: Map<String, J>,
}

fn tag_at(s: &str, i: usize) -> Option<(Tag, usize)> {
    let rest = s.get(i..)?;
    let (closing, after) = if rest.starts_with(CLOSE_PREFIX) {
        (true, i + CLOSE_PREFIX.len())
    } else if rest.starts_with(PREFIX) {
        (false, i + PREFIX.len())
    } else {
        return None;
    };
    let gt = after + s.get(after..)?.find('>')?;
    let body = s.get(after..gt)?.trim();
    let name = body.split_whitespace().next().unwrap_or("").to_string();
    let mut attrs = Map::new();
    let mut tail = body;
    if let Some(p) = tail.find(char::is_whitespace) { tail = &tail[p..]; } else { tail = ""; }
    while let Some(eq) = tail.find("=\"") {
        let key = tail[..eq].split_whitespace().last().unwrap_or("").to_string();
        let vstart = eq + 2;
        let Some(off) = tail[vstart..].find('"') else { break };
        attrs.insert(key, json!(tail[vstart..vstart + off].to_string()));
        tail = &tail[vstart + off + 1..];
    }
    Some((Tag { closing, name, attrs }, gt + 1))
}

fn attr_str(t: &Tag, k: &str) -> String { t.attrs.get(k).and_then(J::as_str).unwrap_or("").to_string() }

fn decode(v: &str, is_string: bool) -> J {
    let t = v.trim();
    if is_string { return J::String(t.to_string()); }
    serde_json::from_str::<J>(t).unwrap_or_else(|_| J::String(t.to_string()))
}

/// Take the DSML calls out of `text`: the clean talk and the calls, in order.
pub fn take(text: &str) -> (String, Vec<J>) {
    let mut clean = String::new();
    let mut calls: Vec<J> = Vec::new();
    let mut in_block = false;
    let mut cur: Option<(String, Map<String, J>)> = None;
    let mut param: Option<(String, bool, String)> = None;
    let mut i = 0;
    while i < text.len() {
        if text.as_bytes()[i] == b'<' {
            if let Some((tag, next)) = tag_at(text, i) {
                match (tag.closing, tag.name.as_str()) {
                    (false, "calls") | (false, "tool_calls") => { in_block = true; }
                    (true, "calls") | (true, "tool_calls") => {
                        if !in_block && cur.is_none() { clean.clear(); }
                        in_block = false;
                        cur = None;
                    }
                    (false, "invoke") => {
                        in_block = true;
                        cur = Some((attr_str(&tag, "name"), Map::new()));
                    }
                    (true, "invoke") => {
                        if let Some((name, args)) = cur.take() {
                            if !name.is_empty() { calls.push(json!({"name": name, "arguments": J::Object(args)})); }
                        } else if !in_block { clean.clear(); }
                    }
                    (false, "parameter") => {
                        let string = tag.attrs.get("string").and_then(J::as_str).map(|v| v != "false").unwrap_or(true);
                        param = Some((attr_str(&tag, "name"), string, String::new()));
                    }
                    (true, "parameter") => {
                        if let (Some((k, string, v)), Some((_, args))) = (param.take(), cur.as_mut()) {
                            args.insert(k, decode(&v, string));
                        }
                    }
                    _ => {}
                }
                i = next;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        if let Some((_, _, buf)) = param.as_mut() { buf.push(ch); }
        else if !in_block { clean.push(ch); }
        i += ch.len_utf8();
    }
    (clean, calls)
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: &str = "\u{FF5C}DSML\u{FF5C}";

    #[test]
    fn a_calls_block_is_taken_out_and_its_call_read() {
        let text = format!(
            "tail}}\n</{B} invoke>\n\n\n<{B} calls>\n<{B} invoke name=\"entity_write\">\n\
             <{B} parameter name=\"prop\" string=\"true\">run</{B} parameter>\n\
             <{B} parameter name=\"spec\" string=\"true\">Command:shell</{B} parameter>\n\
             <{B} parameter name=\"value\" string=\"false\">{{\"cmd\":\"ls -la\"}}</{B} parameter>\n\
             </{B} invoke>\n</{B} calls>"
        );
        let (clean, calls) = take(&text);
        assert!(!clean.contains("DSML"), "no markup is left: {clean:?}");
        assert!(!clean.contains("tail"), "the cut call's tail is dropped: {clean:?}");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["name"], "entity_write");
        assert_eq!(calls[0]["arguments"]["prop"], "run");
        assert_eq!(calls[0]["arguments"]["value"]["cmd"], "ls -la");
    }

    #[test]
    fn plain_text_is_unchanged() {
        let (clean, calls) = take("hello there");
        assert_eq!(clean, "hello there");
        assert!(calls.is_empty());
    }
}
